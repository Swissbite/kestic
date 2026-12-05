// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The passphrase of the recovery kit and the check every password must pass before it becomes
//! a restic key.
//!
//! The passphrase has 28 characters from an alphabet of 32 without look-alikes, shown in seven
//! groups of four joined by `-` (the dashes are part of it). Each character carries 5 bits, so
//! the passphrase has 140 bits. The characters come only from the operating system's random
//! generator (`getrandom`).

use crate::keys::secret_text::SecretText;
use crate::model::DestinationKind;
use crate::restic::command_kinds::{PASSWORD_PLACEHOLDER, redact_url_passwords};
use kestic_i18n::messages::{self, Message};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// The 32 characters: digits 2–9 and lower-case letters without `l` and `o`, so none of
/// `0 O 1 l I` can be misread.
pub const PASSPHRASE_ALPHABET: &[u8; 32] = b"23456789abcdefghijkmnpqrstuvwxyz";
/// Number of groups and characters per group.
pub const PASSPHRASE_GROUPS: usize = 7;
pub const PASSPHRASE_GROUP_LEN: usize = 4;
/// Longest password Kestic hands to restic.
const MAX_PASSWORD_BYTES: usize = 1024;

/// Bits of a passphrase: characters × log2(alphabet size).
pub fn passphrase_bits() -> u32 {
    let characters =
        u32::try_from(PASSPHRASE_GROUPS * PASSPHRASE_GROUP_LEN).expect("a small constant");
    characters * PASSPHRASE_ALPHABET.len().ilog2()
}

/// The alphabet character for a random byte: the low 5 bits select it, so each of the 32
/// characters belongs to exactly 8 of the 256 byte values and none is more likely.
pub fn passphrase_char(byte: u8) -> u8 {
    PASSPHRASE_ALPHABET[usize::from(byte & 0x1f)]
}

/// The operating system's random generator failed; no passphrase is made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the system random generator failed: {0}")]
pub struct RandomUnavailable(pub String);

/// A new passphrase from the operating system's random generator.
pub fn generate_passphrase() -> Result<SecretText, RandomUnavailable> {
    let count = PASSPHRASE_GROUPS * PASSPHRASE_GROUP_LEN;
    let mut random = Zeroizing::new(vec![0u8; count]);
    getrandom::fill(random.as_mut_slice()).map_err(|e| RandomUnavailable(e.to_string()))?;
    let mut text = Vec::with_capacity(count + PASSPHRASE_GROUPS - 1);
    for (i, byte) in random.iter().enumerate() {
        if i > 0 && i % PASSPHRASE_GROUP_LEN == 0 {
            text.push(b'-');
        }
        text.push(passphrase_char(*byte));
    }
    Ok(SecretText::from_bytes(text))
}

/// A new passphrase as text, for the kit the user is shown and the call that activates it.
pub fn new_kit_passphrase() -> Result<Zeroizing<String>, RandomUnavailable> {
    let passphrase = generate_passphrase()?;
    Ok(Zeroizing::new(
        String::from_utf8_lossy(passphrase.expose()).into_owned(),
    ))
}

/// Why a password cannot become a restic key as typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordProblem {
    Empty,
    TooLong,
    /// Blank characters at the start or end, or a byte order mark at the start: restic would
    /// drop them, so the key would have another password than the one the user wrote down.
    BlankAtEdge,
    /// A control character (C0, DEL or C1).
    ControlCharacter,
    NotUtf8,
}

/// Checks a password before it reaches restic: not empty, at most `MAX_PASSWORD_BYTES`,
/// valid UTF-8, no blank at either edge (Unicode white space, as restic trims it), no leading
/// byte order mark (restic strips it from a password file), no control character.
pub fn password_problem(password: &SecretText) -> Option<PasswordProblem> {
    let bytes = password.expose();
    if bytes.is_empty() {
        return Some(PasswordProblem::Empty);
    }
    if bytes.len() > MAX_PASSWORD_BYTES {
        return Some(PasswordProblem::TooLong);
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Some(PasswordProblem::NotUtf8);
    };
    if text.chars().any(char::is_control) {
        return Some(PasswordProblem::ControlCharacter);
    }
    if text.trim() != text || text.starts_with('\u{feff}') {
        return Some(PasswordProblem::BlankAtEdge);
    }
    None
}

/// What opens the storage of a destination besides the passphrase. The kit names it, never with
/// a value: user names and variable names only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendAccess {
    /// A local directory or drive: nothing else is needed.
    None,
    /// A REST server with a login: the user name and the server password.
    Login { user: String },
    /// An SFTP server: the user and the SSH key.
    SshKey { user: String },
    /// S3 storage: the access key ID and the secret access key.
    AccessKeys,
    /// A generic backend: the variables restic needs, by name.
    Variables { names: Vec<String> },
}

/// The access hint of a destination for its recovery kit.
pub fn backend_access(kind: &DestinationKind) -> BackendAccess {
    match kind {
        DestinationKind::Local { .. } => BackendAccess::None,
        DestinationKind::Rest { username, .. } => match username.as_deref().map(str::trim) {
            Some(user) if !user.is_empty() => BackendAccess::Login {
                user: user.to_owned(),
            },
            _ => BackendAccess::None,
        },
        DestinationKind::Sftp { user, .. } => BackendAccess::SshKey { user: user.clone() },
        DestinationKind::S3 { .. } => BackendAccess::AccessKeys,
        DestinationKind::Generic { env, .. } if env.is_empty() => BackendAccess::None,
        DestinationKind::Generic { env, .. } => BackendAccess::Variables {
            names: env.iter().map(|var| var.name.clone()).collect(),
        },
    }
}

/// The repository address on the kit: the address restic opens, with a password in a URL
/// replaced.
pub fn kit_address(kind: &DestinationKind) -> String {
    redact_option_secrets(&redact_url_passwords(&kind.repository_uri()))
}

/// Option names whose value is secret in an address such as `rclone::sftp,pass=…:/path` or
/// `https://host/path?sig=…`.
const SECRET_OPTION_PARTS: [&str; 8] = [
    "pass",
    "secret",
    "token",
    "key",
    "sig",
    "sas",
    "auth",
    "credential",
];

/// `address` with the value of every `name=value` option whose name looks secret replaced. An
/// option starts after `,`, `?`, `&` or `;` and its value runs to the next one of these or `:`.
fn redact_option_secrets(address: &str) -> String {
    const STARTS: [char; 4] = [',', '?', '&', ';'];
    let mut out = String::with_capacity(address.len());
    let mut rest = address;
    while let Some(pos) = rest.find(STARTS) {
        let (head, tail) = rest.split_at(pos + 1);
        out.push_str(head);
        let (option, after) = match tail.find(|c| STARTS.contains(&c) || c == ':') {
            Some(end) => tail.split_at(end),
            None => (tail, ""),
        };
        match option.split_once('=') {
            Some((name, _)) if is_secret_option(name) => {
                out.push_str(name);
                out.push('=');
                out.push_str(PASSWORD_PLACEHOLDER);
            }
            _ => out.push_str(option),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

fn is_secret_option(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    SECRET_OPTION_PARTS.iter().any(|part| name.contains(part))
}

/// The key ID as the kit page shows it: the first 8 characters and «…».
pub fn short_key_id(key_id: &str) -> String {
    let id = key_id.trim();
    match id.char_indices().nth(8) {
        Some(_) => format!("{}…", id.chars().take(8).collect::<String>()),
        None => id.to_owned(),
    }
}

/// The day a recovery key was made, read from `created` as `key list` prints it
/// (`2026-11-01 10:22:33`, local time without zone): the date as written, without conversion.
pub fn kit_created_date(created: &str) -> Option<time::Date> {
    let day = created.trim().get(..10)?;
    time::Date::parse(
        day,
        time::macros::format_description!("[year]-[month]-[day]"),
    )
    .ok()
}

/// The lines of a recovery kit, the same for the sheet on screen and the saved file: title,
/// address, passphrase, access hint, use with restic and the plain-text warning.
pub fn kit_lines(destination_name: &str, kind: &DestinationKind, passphrase: &str) -> Vec<Message> {
    let address = kit_address(kind);
    let mut lines = vec![
        Message::with_args(messages::KIT_TITLE, &[destination_name]),
        Message::with_args(messages::KIT_ADDRESS, &[&address]),
        Message::with_args(messages::KIT_PASSPHRASE, &[passphrase]),
    ];
    match backend_access(kind) {
        BackendAccess::None => {}
        BackendAccess::Login { user } => {
            lines.push(Message::with_args(messages::KIT_ACCESS_LOGIN, &[&user]));
        }
        BackendAccess::SshKey { user } => {
            lines.push(Message::with_args(messages::KIT_ACCESS_SSH_KEY, &[&user]));
        }
        BackendAccess::AccessKeys => lines.push(Message::new(messages::KIT_ACCESS_KEYS)),
        BackendAccess::Variables { names } => lines.push(Message::with_args(
            messages::KIT_ACCESS_VARIABLES,
            &[&names.join(", ")],
        )),
    }
    lines.push(Message::with_args(messages::KIT_USAGE, &[&address]));
    lines.push(Message::new(messages::KIT_PLAIN_TEXT));
    lines
}

/// Why a kit file was not written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KitFileError {
    /// The file would lie inside the source of a backup, so the passphrase would end up in the
    /// repository it opens.
    #[error("the file lies inside a backup source")]
    InsideBackupSource,
    /// A file or link of that name exists; the kit never replaces one.
    #[error("the file exists")]
    Exists,
    #[error("{0}")]
    Failed(String),
}

impl KitFileError {
    /// The text the user reads.
    pub fn message(&self) -> Message {
        match self {
            Self::InsideBackupSource => Message::new(messages::KIT_FILE_IN_SOURCE),
            Self::Exists => Message::new(messages::KIT_FILE_EXISTS),
            Self::Failed(reason) => Message::with_args(messages::KIT_FILE_FAILED, &[reason]),
        }
    }
}

/// The path with symbolic links of its existing part resolved; a missing rest is appended as is.
fn resolved(path: &Path) -> PathBuf {
    if let Ok(real) = path.canonicalize() {
        return real;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if parent != path => resolved(parent).join(name),
        _ => path.to_path_buf(),
    }
}

/// Writes the kit text to a new file only the user can read (mode 0600). The file must not exist
/// yet (no link is followed, nothing is replaced) and must not lie inside one of `sources`.
pub fn write_kit_file(path: &Path, text: &str, sources: &[PathBuf]) -> Result<(), KitFileError> {
    let target = resolved(path);
    if sources
        .iter()
        .any(|source| target.starts_with(resolved(source)))
    {
        return Err(KitFileError::InsideBackupSource);
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => KitFileError::Exists,
            _ => KitFileError::Failed(e.to_string()),
        })?;
    let written = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    written.map_err(|e| {
        // A half-written kit would look valid; the file is removed so nothing is relied on.
        std::fs::remove_file(path).ok();
        KitFileError::Failed(e.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::password;
    use std::collections::BTreeSet;

    fn text(s: &str) -> SecretText {
        SecretText::from_string(s.to_owned())
    }

    /// AC-M6-02-5 (a): length × log2(alphabet) ≥ 128 bits over a real alphabet: 32 distinct
    /// characters without look-alikes, and a mapping that favours none of them.
    #[test]
    fn ac_m6_02_5_a_entropy_is_at_least_128_bits() {
        let distinct: BTreeSet<u8> = PASSPHRASE_ALPHABET.iter().copied().collect();
        assert_eq!(distinct.len(), 32, "(a) 32 distinct characters");
        for look_alike in b"0O1lI" {
            assert!(
                !distinct.contains(look_alike),
                "(a) look-alike {} in the alphabet",
                char::from(*look_alike)
            );
        }
        assert!(passphrase_bits() >= 128, "(a) at least 128 bits");
        let mut hits = std::collections::BTreeMap::new();
        for byte in 0..=u8::MAX {
            *hits.entry(passphrase_char(byte)).or_insert(0u32) += 1;
        }
        assert_eq!(hits.len(), 32, "(a) every character reachable");
        assert!(hits.values().all(|&n| n == 8), "(a) unbiased");
    }

    /// AC-M6-02-5 (b): the characters come from the operating system's random generator; its
    /// error is passed on, never replaced by a default, and no seedable generator is used.
    #[test]
    fn ac_m6_02_5_b_only_the_os_random_generator() {
        let source = include_str!("recovery_kit.rs");
        let code = source.split("#[cfg(test)]").next().expect("code part");
        assert!(
            code.contains("getrandom::fill(random.as_mut_slice()).map_err("),
            "(b) getrandom::fill with its error passed on"
        );
        for forbidden in [
            "rand::",
            "fastrand",
            "SmallRng",
            "StdRng",
            "oorandom",
            "unwrap_or(",
        ] {
            assert!(
                !code.contains(forbidden),
                "(b) {forbidden} in the generator"
            );
        }
        let manifest = include_str!("../../Cargo.toml");
        assert!(
            !manifest
                .lines()
                .any(|l| l.starts_with("rand ") || l.starts_with("rand=")),
            "(b) no seedable generator crate"
        );
    }

    /// AC-M6-02-5 (c): two passphrases differ; 1000 of them all have the format, are distinct and
    /// together use every character, and every one passes the password check.
    #[test]
    fn ac_m6_02_5_c_passphrases_differ() {
        let first = generate_passphrase().expect("passphrase");
        let second = generate_passphrase().expect("passphrase");
        assert!(!first.same_as(&second), "(c) two passphrases differ");

        let mut seen = BTreeSet::new();
        let mut used = BTreeSet::new();
        for i in 0..1000 {
            let p = generate_passphrase().expect("passphrase");
            let s = std::str::from_utf8(p.expose()).expect("ASCII").to_owned();
            let groups: Vec<&str> = s.split('-').collect();
            assert_eq!(groups.len(), PASSPHRASE_GROUPS, "passphrase {i}: groups");
            assert!(
                groups.iter().all(|g| g.len() == PASSPHRASE_GROUP_LEN),
                "passphrase {i}: group length"
            );
            assert!(
                s.bytes()
                    .filter(|b| *b != b'-')
                    .all(|b| PASSPHRASE_ALPHABET.contains(&b)),
                "passphrase {i}: alphabet"
            );
            used.extend(s.bytes().filter(|b| *b != b'-'));
            assert_eq!(
                password_problem(&p),
                None,
                "passphrase {i} passes the check"
            );
            seen.insert(s);
        }
        assert_eq!(seen.len(), 1000, "(c) all distinct");
        assert_eq!(used.len(), 32, "every character appears");
    }

    /// AC-M6-38-1: the passphrase of the kit generator always passes the check of entered
    /// passwords, so the GUI never blocks a passphrase Kestic made itself.
    #[test]
    fn ac_m6_38_1_generated_passphrases_pass_the_password_check() {
        for i in 0..1000 {
            let p = generate_passphrase().expect("passphrase");
            let s = std::str::from_utf8(p.expose()).expect("ASCII");
            assert_eq!(
                password::check_password(s),
                Ok(()),
                "AC-M6-38-1: passphrase {i} passes the check"
            );
        }
    }

    /// A password with an edge blank, a control character, too many bytes or none at all never
    /// reaches restic.
    #[test]
    fn unusable_passwords_are_named() {
        assert_eq!(password_problem(&text("")), Some(PasswordProblem::Empty));
        assert_eq!(
            password_problem(&text(" x")),
            Some(PasswordProblem::BlankAtEdge)
        );
        assert_eq!(
            password_problem(&text("x ")),
            Some(PasswordProblem::BlankAtEdge)
        );
        assert_eq!(
            password_problem(&text("x\u{3000}")),
            Some(PasswordProblem::BlankAtEdge)
        );
        assert_eq!(
            password_problem(&text("\u{feff}abc def")),
            Some(PasswordProblem::BlankAtEdge),
            "restic strips a leading byte order mark from a password file"
        );
        assert_eq!(
            password_problem(&text("a\nb")),
            Some(PasswordProblem::ControlCharacter)
        );
        assert_eq!(
            password_problem(&text("a\0b")),
            Some(PasswordProblem::ControlCharacter)
        );
        assert_eq!(
            password_problem(&text("a\tb")),
            Some(PasswordProblem::ControlCharacter)
        );
        assert_eq!(
            password_problem(&text("a\u{85}b")),
            Some(PasswordProblem::ControlCharacter)
        );
        assert_eq!(
            password_problem(&text(&"x".repeat(MAX_PASSWORD_BYTES + 1))),
            Some(PasswordProblem::TooLong)
        );
        assert_eq!(
            password_problem(&SecretText::from_bytes(vec![0xff, 0x41])),
            Some(PasswordProblem::NotUtf8)
        );
        assert_eq!(password_problem(&text("a b-ü")), None);
    }
    fn kit_text(name: &str, kind: &DestinationKind, passphrase: &str) -> String {
        kit_lines(name, kind, passphrase)
            .iter()
            .map(Message::english)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// AC-M6-02-6 (a), (b): every kind of destination: the kit holds the repository address and
    /// the passphrase, and for the backend only a hint, never a secret value nor the value of a
    /// plain variable.
    #[test]
    fn ac_m6_02_6_kit_text_has_address_passphrase_and_access_hint() {
        use crate::destination::generic::EnvVar;
        use kestic_test_support::password::{assert_no_secret, s3_key, strong_password};

        let passphrase = generate_passphrase().expect("passphrase");
        let passphrase = std::str::from_utf8(passphrase.expose())
            .expect("ASCII")
            .to_owned();
        // An address holds only URL-safe characters, so the planted values do as well.
        let url_password = s3_key(24);
        let option_secret = s3_key(24);
        let env_secret = strong_password();
        let plain_value = strong_password();

        let local = DestinationKind::Local {
            path: PathBuf::from("/media/disk/backup"),
        };
        let text = kit_text("Disk", &local, &passphrase);
        assert!(text.contains("/media/disk/backup"), "(a) local address");
        assert!(text.contains(&passphrase), "(a) local passphrase");
        assert!(!text.contains("access:"), "(b) local needs no access hint");

        let rest = DestinationKind::Rest {
            url: format!("https://anna:{url_password}@backup.example.org:8000/anna/"),
            username: Some("anna".into()),
        };
        let text = kit_text("Server", &rest, &passphrase);
        assert!(
            text.contains("rest:https://anna:<password>@backup.example.org:8000/anna/"),
            "(a) REST address with its password replaced: {text}"
        );
        assert!(text.contains(&passphrase), "(a) REST passphrase");
        assert!(
            text.contains("user name anna and the server password"),
            "(b) REST hint names the user"
        );
        assert!(
            !text.contains(&url_password),
            "(b) REST kit holds the URL password"
        );

        let sftp = DestinationKind::Sftp {
            host: "nas.local".into(),
            port: 22,
            user: "berta".into(),
            path: "/volume1/backup".into(),
        };
        let text = kit_text("NAS", &sftp, &passphrase);
        assert!(text.contains("sftp:"), "(a) SFTP address: {text}");
        assert!(text.contains("nas.local"), "(a) SFTP host");
        assert!(text.contains(&passphrase), "(a) SFTP passphrase");
        assert!(
            text.contains("user berta with your SSH key"),
            "(b) SFTP hint names user and SSH key"
        );

        let s3 = DestinationKind::S3 {
            endpoint: "https://s3.example.com".into(),
            bucket: "kestic".into(),
            path: Some("laptop".into()),
            region: None,
        };
        let text = kit_text("Cloud", &s3, &passphrase);
        assert!(
            text.contains("s3:https://s3.example.com/kestic/laptop"),
            "(a) S3 address: {text}"
        );
        assert!(text.contains(&passphrase), "(a) S3 passphrase");
        assert!(
            text.contains("S3 access key ID and secret access key"),
            "(b) S3 hint names the access keys"
        );

        let generic = DestinationKind::Generic {
            url: format!("rclone::sftp,host=h,user=u,pass={option_secret}:/backup"),
            env: vec![
                EnvVar {
                    name: "B2_ACCOUNT_KEY".into(),
                    secret: true,
                    value: Some(env_secret.clone()),
                },
                EnvVar {
                    name: "RCLONE_CONFIG_DIR".into(),
                    secret: false,
                    value: Some(plain_value.clone()),
                },
            ],
        };
        let text = kit_text("Other", &generic, &passphrase);
        assert!(
            text.contains("rclone::sftp,host=h,user=u,pass=<password>:/backup"),
            "(a) generic address with its option secret replaced: {text}"
        );
        assert!(text.contains(&passphrase), "(a) generic passphrase");
        assert!(
            text.contains("these variables: B2_ACCOUNT_KEY, RCLONE_CONFIG_DIR"),
            "(b) generic hint names the variables"
        );
        assert!(
            !text.contains(&option_secret),
            "(b) generic kit holds the address option secret"
        );
        assert_no_secret(&text, &env_secret, "(b) generic secret variable");
        assert_no_secret(&text, &plain_value, "(b) generic plain variable");
    }

    /// AC-M6-02-6 (a): a secret in a query string of an address, and a URL password with `@`
    /// in it, never reach the kit.
    #[test]
    fn ac_m6_02_6_kit_address_hides_query_secrets_and_url_passwords() {
        let token = "PLANTEDtoken1234";
        let generic = DestinationKind::Generic {
            url: format!("rest:https://host/repo?token={token}&mode=x"),
            env: Vec::new(),
        };
        let address = kit_address(&generic);
        assert!(!address.contains(token), "(a) query token: {address}");
        assert!(address.contains("mode=x"), "(a) plain options stay");
        let rest = DestinationKind::Rest {
            url: "https://u:p@ss@host/repo".into(),
            username: Some("u".into()),
        };
        let address = kit_address(&rest);
        assert!(!address.contains("p@ss"), "(a) password with @: {address}");
    }

    /// The kit page shows the first 8 characters of the key ID and «…», and a short ID as is.
    #[test]
    fn kit_page_key_id_is_shortened() {
        assert_eq!(short_key_id("4f2a9c0d1e2f3a4b"), "4f2a9c0d…");
        assert_eq!(short_key_id("4f2a9c0d"), "4f2a9c0d");
        assert_eq!(short_key_id("4f2a"), "4f2a");
        assert_eq!(short_key_id(""), "");
    }

    /// The creation day comes from `key list`'s local time as written, for both formats restic
    /// prints; a malformed value gives no date.
    #[test]
    fn kit_page_creation_day_is_read_as_written() {
        let day = time::macros::date!(2026 - 11 - 01);
        assert_eq!(kit_created_date("2026-11-01 23:59:59"), Some(day));
        assert_eq!(kit_created_date("2026-11-01T00:00:01+14:00"), Some(day));
        assert_eq!(kit_created_date(""), None);
        assert_eq!(kit_created_date("01.11.2026"), None);
        assert_eq!(kit_created_date("2026-13-01 10:00:00"), None);
    }

    fn file_mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777
    }

    /// The kit file: (a) mode 0600 whatever the umask; (b) an existing file or a dangling link
    /// is refused and left as it is; (c) a file inside a backup source, also through `..` or a
    /// linked folder, is refused and nothing is written.
    #[test]
    fn kit_file_is_private_new_and_outside_the_sources() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical");
        let source = root.join("home");
        let outside = root.join("usb");
        std::fs::create_dir_all(source.join("docs")).expect("source");
        std::fs::create_dir_all(&outside).expect("outside");

        let previous = rustix::process::umask(rustix::fs::Mode::empty());
        let kit = outside.join("kit.txt");
        let written = write_kit_file(&kit, "kit text", std::slice::from_ref(&source));
        rustix::process::umask(previous);
        assert_eq!(written, Ok(()), "(a) written");
        assert_eq!(file_mode(&kit), 0o600, "(a) mode 0600 under umask 000");
        assert_eq!(std::fs::read_to_string(&kit).expect("read"), "kit text");

        assert_eq!(
            write_kit_file(&kit, "other", &[]),
            Err(KitFileError::Exists),
            "(b) existing file refused"
        );
        assert_eq!(std::fs::read_to_string(&kit).expect("read"), "kit text");
        let link = outside.join("link.txt");
        std::os::unix::fs::symlink(outside.join("target.txt"), &link).expect("link");
        assert_eq!(
            write_kit_file(&link, "other", &[]),
            Err(KitFileError::Exists),
            "(b) dangling link refused"
        );
        assert!(
            !outside.join("target.txt").exists(),
            "(b) link not followed"
        );

        let inside = source.join("docs/kit.txt");
        assert_eq!(
            write_kit_file(&inside, "kit", std::slice::from_ref(&source)),
            Err(KitFileError::InsideBackupSource),
            "(c) inside a source"
        );
        assert!(!inside.exists(), "(c) nothing written");
        let dotted = outside.join("../home/docs/kit2.txt");
        assert_eq!(
            write_kit_file(&dotted, "kit", std::slice::from_ref(&source)),
            Err(KitFileError::InsideBackupSource),
            "(c) inside a source through .."
        );
        let linked = root.join("linked");
        std::os::unix::fs::symlink(&source, &linked).expect("folder link");
        assert_eq!(
            write_kit_file(
                &linked.join("kit3.txt"),
                "kit",
                std::slice::from_ref(&source)
            ),
            Err(KitFileError::InsideBackupSource),
            "(c) inside a source through a linked folder"
        );
        assert_eq!(
            write_kit_file(&outside.join("kit4.txt"), "kit", &[PathBuf::from("/")]),
            Err(KitFileError::InsideBackupSource),
            "(c) a source of / covers everything"
        );
    }
}
