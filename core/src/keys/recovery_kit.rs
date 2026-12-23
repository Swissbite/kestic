// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The passphrase of the recovery kit and the check every password must pass before it becomes
//! a restic key.
//!
//! The passphrase has 28 characters from an alphabet of 32 without look-alikes, shown in seven
//! groups of four joined by `-` (the dashes are part of it). Each character carries 5 bits, so
//! the passphrase has 140 bits. The characters come only from the operating system's random
//! generator (`getrandom`).

use crate::destination::credentials::BackendCredentials;
use crate::keys::files::{KeyFilesError, KeyRuntimeDir};
use crate::keys::flow::key_list_args;
use crate::keys::flow_types::{ExpectedRole, RemovalRefusal, recovery_key_removable};
use crate::keys::list::{KeyId, KeyList, KeyOwner};
use crate::keys::password::{
    MAX_PASSWORD_BYTES, PasswordProblem as EntryPasswordProblem, check_password,
};
use crate::keys::runner::{StepAccess, StepOutput, run_step};
use crate::keys::secret_text::SecretText;
use crate::model::{Destination, DestinationKind, PendingKeyRemoval, recorded_kit_key};
use crate::provider::ResolvedRestic;
use crate::restic::command_kinds::{redact_option_secrets, redact_url_passwords};
use crate::restic::{ResticCommandSpec, Transport, classify_exit_for, redact_secrets};
use crate::snapshot::ResticSnapshot;
use kestic_i18n::codes::ErrorKind;
use kestic_i18n::messages::{self, Message};
use rustix::fs::{Mode, OFlags, open as rustix_open};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use zeroize::Zeroizing;

/// The 32 characters: digits 2–9 and lower-case letters without `l` and `o`, so none of
/// `0 O 1 l I` can be misread.
const PASSPHRASE_ALPHABET: &[u8; 32] = b"23456789abcdefghijkmnpqrstuvwxyz";
/// Number of groups and characters per group.
const PASSPHRASE_GROUPS: usize = 7;
const PASSPHRASE_GROUP_LEN: usize = 4;

/// Bits of a passphrase: characters × log2(alphabet size).
#[cfg(test)]
fn passphrase_bits() -> u32 {
    let characters =
        u32::try_from(PASSPHRASE_GROUPS * PASSPHRASE_GROUP_LEN).expect("a small constant");
    characters * PASSPHRASE_ALPHABET.len().ilog2()
}

/// The alphabet character for a random byte: the low 5 bits select it, so each of the 32
/// characters belongs to exactly 8 of the 256 byte values and none is more likely.
fn passphrase_char(byte: u8) -> u8 {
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
    let Ok(text) = std::str::from_utf8(bytes) else {
        return if bytes.len() > MAX_PASSWORD_BYTES {
            Some(PasswordProblem::TooLong)
        } else {
            Some(PasswordProblem::NotUtf8)
        };
    };
    match check_password(text) {
        Ok(()) => None,
        Err(EntryPasswordProblem::TooLong) => Some(PasswordProblem::TooLong),
        Err(EntryPasswordProblem::ControlCharacter) => Some(PasswordProblem::ControlCharacter),
        Err(EntryPasswordProblem::EdgeWhitespace) => Some(PasswordProblem::BlankAtEdge),
    }
}

/// What opens the storage of a destination besides the passphrase. The kit names it, never with
/// a value: user names and variable names only.
#[derive(Debug, Clone, PartialEq, Eq)]
enum BackendAccess {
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
fn backend_access(kind: &DestinationKind) -> BackendAccess {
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
fn kit_address(kind: &DestinationKind) -> String {
    let address = kind.repository_uri();
    match kind {
        // A folder name is never an option list; it stays as restic needs it.
        DestinationKind::Local { .. } => address,
        _ => redact_option_secrets(&redact_url_passwords(&address)),
    }
}

/// Replaces any 7-group-of-4 recovery passphrase generated from [`PASSPHRASE_ALPHABET`] in
/// `text` with `replacement`.
pub(crate) fn redact_recovery_passphrases(text: &str, replacement: &str) -> String {
    let group_span = PASSPHRASE_GROUP_LEN;
    let total_len = PASSPHRASE_GROUPS * group_span + (PASSPHRASE_GROUPS - 1);
    let bytes = text.as_bytes();
    if bytes.len() < total_len {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + total_len <= bytes.len()
            && is_passphrase_boundary(text, i, total_len)
            && is_recovery_passphrase(&bytes[i..i + total_len])
        {
            out.push_str(replacement);
            i += total_len;
        } else {
            let ch = text[i..].chars().next().expect("valid utf8");
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn is_passphrase_boundary(text: &str, start: usize, len: usize) -> bool {
    let bytes = text.as_bytes();
    let before_ok = start == 0
        || (!bytes[start - 1].is_ascii_alphanumeric() && bytes[start - 1] != b'-')
        || crate::diagnostic_redaction::ends_with_escaped_delimiter(&text[..start]);
    let end = start + len;
    let after_ok =
        end == bytes.len() || (!bytes[end].is_ascii_alphanumeric() && bytes[end] != b'-');
    before_ok && after_ok
}

fn is_recovery_passphrase(slice: &[u8]) -> bool {
    for group in 0..PASSPHRASE_GROUPS {
        let base = group * (PASSPHRASE_GROUP_LEN + 1);
        if group > 0 && slice[base - 1] != b'-' {
            return false;
        }
        if !slice[base..base + PASSPHRASE_GROUP_LEN]
            .iter()
            .all(|b| PASSPHRASE_ALPHABET.contains(b))
        {
            return false;
        }
    }
    true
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
pub fn kit_created_date(created: &str) -> Option<crate::time_text::Date> {
    let day = created.trim().get(..10)?;
    let mut parts = day.split('-');
    let (Some(year), Some(month), Some(dd), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    if year.len() != 4 || month.len() != 2 || dd.len() != 2 {
        return None;
    }
    crate::time_text::Date::new(year.parse().ok()?, month.parse().ok()?, dd.parse().ok()?).ok()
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

/// Outcome of writing a recovery kit file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KitFileWrite {
    /// Written outside every known backup source.
    Saved,
    /// Written with mode 0600, but inside a backed-up folder; the caller must warn the user.
    SavedInsideBackupSource,
}

impl KitFileWrite {
    /// Warning text when the file landed inside a backup source; `None` for a normal save.
    pub fn warning(&self) -> Option<Message> {
        match self {
            Self::Saved => None,
            Self::SavedInsideBackupSource => Some(Message::new(messages::KIT_FILE_IN_SOURCE)),
        }
    }
}

/// Default file name when saving a recovery kit directly to a mounted removable drive.
pub const REMOVABLE_KIT_FILENAME: &str = "kestic-recovery-kit.txt";

/// Verifies that `path` is a regular file (opened with `O_NOFOLLOW`, never following symlinks)
/// whose bytes match `expected`.
pub fn verify_kit_file_contents(path: &Path, expected: &str) -> Result<(), KitFileError> {
    let fd = rustix_open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| KitFileError::ReadBackIo(e.to_string()))?;
    let mut file = std::fs::File::from(fd);
    let meta = file
        .metadata()
        .map_err(|e| KitFileError::ReadBackIo(e.to_string()))?;
    if !meta.file_type().is_file() {
        return Err(KitFileError::ReadBackNotRegularFile);
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| KitFileError::ReadBackIo(e.to_string()))?;
    if bytes != expected.as_bytes() {
        return Err(KitFileError::ReadBackMismatch);
    }
    Ok(())
}

/// Writes the kit text to `REMOVABLE_KIT_FILENAME` on a mounted removable drive's `mount_point`
/// with mode 0600, no overwrite, and read-back verification.
pub fn write_kit_to_removable_drive(
    mount_point: &Path,
    text: &str,
    sources: &[PathBuf],
) -> Result<(PathBuf, KitFileWrite), KitFileError> {
    if mount_point.as_os_str().is_empty() || !mount_point.is_dir() {
        return Err(KitFileError::MountPointUnavailable);
    }
    let path = mount_point.join(REMOVABLE_KIT_FILENAME);
    let outcome = write_kit_file(&path, text, sources)?;
    Ok((path, outcome))
}

/// Why a kit file was not written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KitFileError {
    /// A file or link of that name exists; the kit never replaces one.
    #[error("the file exists")]
    Exists,
    /// The chosen kit text is empty.
    #[error("the kit text is empty")]
    EmptyText,
    /// The chosen removable drive mount point is missing or not a directory.
    #[error("the removable drive is not available")]
    MountPointUnavailable,
    /// Reading back the written kit file failed due to an I/O error.
    #[error("read-back verification failed: {0}")]
    ReadBackIo(String),
    /// The written kit path was not a regular file when reading it back.
    #[error("read-back target is not a regular file")]
    ReadBackNotRegularFile,
    /// Reading back the written kit file found mismatched bytes.
    #[error("read-back contents did not match")]
    ReadBackMismatch,
    #[error("{0}")]
    Failed(String),
}

impl KitFileError {
    /// The text the user reads.
    pub fn message(&self) -> Message {
        match self {
            Self::Exists => Message::new(messages::KIT_FILE_EXISTS),
            Self::EmptyText => Message::new(messages::KIT_TEXT_EMPTY),
            Self::MountPointUnavailable => Message::new(messages::KIT_DRIVE_UNAVAILABLE),
            Self::ReadBackIo(reason) => {
                Message::with_args(messages::KIT_FILE_READ_BACK_FAILED, &[reason])
            }
            Self::ReadBackNotRegularFile => Message::new(messages::KIT_FILE_READ_BACK_NOT_FILE),
            Self::ReadBackMismatch => Message::new(messages::KIT_FILE_READ_BACK_MISMATCH),
            Self::Failed(reason) => Message::with_args(messages::KIT_FILE_FAILED, &[reason]),
        }
    }
}

/// Resolves symbolic links along the existing prefix of `path` and lexically normalises `.` and
/// `..` across any missing tail, so uncreated paths with `..` still match their real parent.
fn resolved(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
    };
    let mut out = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if let Ok(real) = out.canonicalize() {
                    out = real;
                }
                out.pop();
            }
            Component::Normal(seg) => {
                out.push(seg);
                if let Ok(real) = out.canonicalize() {
                    out = real;
                }
            }
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
        }
    }
    out
}

/// The folders a kit file is checked against: the source of every saved backup and the source a
/// wizard has chosen for a backup that is not saved yet (`chosen`, empty when there is none).
pub fn kit_file_sources(backups: &[crate::model::Backup], chosen: &str) -> Vec<PathBuf> {
    let mut sources: Vec<PathBuf> = backups.iter().map(|b| b.source.path.clone()).collect();
    let chosen = chosen.trim();
    if !chosen.is_empty() {
        sources.push(PathBuf::from(chosen));
    }
    sources
}

/// Writes the kit text to a new file only the user can read (mode 0600, whatever the umask). The
/// file must not exist yet (no link is followed, nothing is replaced). Returns
/// [`KitFileWrite::SavedInsideBackupSource`] when the written file lies inside one of `sources`.
pub fn write_kit_file(
    path: &Path,
    text: &str,
    sources: &[PathBuf],
) -> Result<KitFileWrite, KitFileError> {
    write_kit_file_with(path, text, sources, verify_kit_file_contents)
}

fn write_kit_file_with(
    path: &Path,
    text: &str,
    sources: &[PathBuf],
    verify: impl FnOnce(&Path, &str) -> Result<(), KitFileError>,
) -> Result<KitFileWrite, KitFileError> {
    if text.trim().is_empty() {
        return Err(KitFileError::EmptyText);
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
    // The umask can take bits away from the mode at creation; set it again so the user can
    // always read and write the kit, and nobody else can.
    let written = file
        .set_permissions(std::fs::Permissions::from_mode(0o600))
        .and_then(|()| file.write_all(text.as_bytes()))
        .and_then(|()| file.sync_all());
    drop(file);
    written.map_err(|e| {
        // A half-written kit would look valid; the file is removed so nothing is relied on.
        std::fs::remove_file(path).ok();
        KitFileError::Failed(e.to_string())
    })?;
    verify(path, text).inspect_err(|_| {
        std::fs::remove_file(path).ok();
    })?;
    let target = resolved(path);
    let inside_source = sources
        .iter()
        .filter(|source| !source.as_os_str().is_empty())
        .any(|source| target.starts_with(resolved(source)));
    Ok(if inside_source {
        KitFileWrite::SavedInsideBackupSource
    } else {
        KitFileWrite::Saved
    })
}

/// Why «Create Kit…» cannot start for a destination without a kit: creating it needs the
/// repository opened with the stored password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KitBlock {
    /// The destination is not reachable.
    Unreachable,
    /// The password store is locked, so the stored password cannot be read.
    SecretStoreLocked,
    /// The stored password does not open the repository (restic exit 12).
    PasswordRejected,
}

impl KitBlock {
    #[cfg(test)]
    fn as_str(self) -> &'static str {
        match self {
            Self::Unreachable => "unreachable",
            Self::SecretStoreLocked => "secret_store_locked",
            Self::PasswordRejected => "password_rejected",
        }
    }

    /// The reason beside the disabled action, the same in the overview and the tray.
    pub fn message(self) -> Message {
        Message::new(match self {
            Self::Unreachable => messages::KIT_BLOCK_UNREACHABLE,
            Self::SecretStoreLocked => messages::KIT_BLOCK_SECRET_STORE_LOCKED,
            Self::PasswordRejected => messages::KIT_BLOCK_PASSWORD_REJECTED,
        })
    }
}

/// What Kestic knows about a destination when it decides whether to offer «Create Kit…».
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KitHintInput<'a> {
    /// The recorded key ID of the recovery kit, if any.
    pub recovery_kit_key_id: Option<&'a str>,
    pub read_only: bool,
    pub reachable: bool,
    pub secret_store_locked: bool,
    pub password_rejected: bool,
}

/// Whether a destination needs the «kit missing» hint and whether «Create Kit…» can start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KitHint {
    /// The destination has a kit.
    HasKit,
    /// No kit, and the kit can be created now.
    Missing,
    /// No kit, and creating it is blocked for the given reason.
    Blocked(KitBlock),
}

/// The hint for one destination. With several reasons the first one the user has to fix is
/// named: reach the destination, then unlock the password store, then update the password.
pub fn kit_hint(input: &KitHintInput<'_>) -> KitHint {
    if input.read_only || recorded_kit_key(input.recovery_kit_key_id).is_some() {
        return KitHint::HasKit;
    }
    if !input.reachable {
        KitHint::Blocked(KitBlock::Unreachable)
    } else if input.secret_store_locked {
        KitHint::Blocked(KitBlock::SecretStoreLocked)
    } else if input.password_rejected {
        KitHint::Blocked(KitBlock::PasswordRejected)
    } else {
        KitHint::Missing
    }
}

/// The one «Create Recovery Kit…» entry of the tray over all destinations: enabled when any
/// destination without a kit can get one now (`Missing`); otherwise the first blocked
/// destination gives the reason; with no destination lacking a kit it is `HasKit` (disabled,
/// without a reason).
pub fn combined_kit_hint(hints: impl IntoIterator<Item = KitHint>) -> KitHint {
    let mut first_block = None;
    for hint in hints {
        match hint {
            KitHint::Missing => return KitHint::Missing,
            KitHint::Blocked(block) => {
                first_block.get_or_insert(block);
            }
            KitHint::HasKit => {}
        }
    }
    first_block.map_or(KitHint::HasKit, KitHint::Blocked)
}

/// How long «Later» or × hides the overview hint of one destination without a kit.
const KIT_HINT_LATER: time::Duration = time::Duration::days(7);

/// Upper bound for the file read by [`load_kit_hint_snoozes`].
const MAX_SNOOZE_FILE_BYTES: u64 = 64 * 1024;

/// When the overview hint was put off, per destination ID.
pub type KitHintSnoozes = BTreeMap<String, OffsetDateTime>;

/// The file in the state directory that keeps [`KitHintSnoozes`] between starts.
pub fn kit_hint_snooze_path(state_dir: &Path) -> PathBuf {
    state_dir.join("kit-hint-later.json")
}

/// The kept [`KitHintSnoozes`]; a missing, oversized or unreadable file puts nothing off.
pub fn load_kit_hint_snoozes(state_dir: &Path) -> KitHintSnoozes {
    let path = kit_hint_snooze_path(state_dir);
    let fits = std::fs::metadata(&path).is_ok_and(|m| m.len() <= MAX_SNOOZE_FILE_BYTES);
    let Some(text) = fits.then(|| std::fs::read_to_string(&path).ok()).flatten() else {
        return KitHintSnoozes::new();
    };
    let Ok(raw) = serde_json::from_str::<BTreeMap<String, String>>(&text) else {
        return KitHintSnoozes::new();
    };
    raw.into_iter()
        .filter_map(|(id, at)| OffsetDateTime::parse(&at, &Rfc3339).ok().map(|at| (id, at)))
        .collect()
}

/// Whether the hint for `dest_id` is still put off at `now`: from the moment of «Later» for
/// `KIT_HINT_LATER`. A moment after `now` (the clock was set back) puts nothing off.
pub fn kit_hint_snoozed(snoozes: &KitHintSnoozes, dest_id: &str, now: OffsetDateTime) -> bool {
    snoozes
        .get(dest_id)
        .is_some_and(|at| *at <= now && now < *at + KIT_HINT_LATER)
}

/// Drops «Later» for every destination not in `without_kit`: one that has a kit now or no
/// longer exists. A kit that is lost later then shows the hint again at once. True when
/// something was dropped, so the file needs writing.
pub fn prune_kit_hint_snoozes(snoozes: &mut KitHintSnoozes, without_kit: &[&str]) -> bool {
    let before = snoozes.len();
    snoozes.retain(|id, _| without_kit.contains(&id.as_str()));
    snoozes.len() != before
}

/// Keeps `snoozes` in the state directory, replacing the file as a whole.
pub fn save_kit_hint_snoozes(state_dir: &Path, snoozes: &KitHintSnoozes) -> std::io::Result<()> {
    let raw: BTreeMap<&str, String> = snoozes
        .iter()
        .filter_map(|(id, at)| at.format(&Rfc3339).ok().map(|at| (id.as_str(), at)))
        .collect();
    let text = serde_json::to_string(&raw).map_err(std::io::Error::other)?;
    crate::window_state::write_replacing(&kit_hint_snooze_path(state_dir), text.as_bytes())
}

/// How long «Later» or × hides the periodic recovery kit test reminder.
pub const KIT_TEST_REMINDER_LATER_DAYS: i64 = 30;

/// Inputs for deciding whether a destination's periodic recovery kit test reminder is due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KitTestReminderInput<'a> {
    pub interval_months: u32,
    pub has_active_kit: bool,
    pub read_only: bool,
    pub kit_created: Option<&'a str>,
    pub last_tested_at: Option<OffsetDateTime>,
}

/// Returns the UTC calendar date from which the next reminder interval counts:
/// `last_tested_at` if present, otherwise `kit_created_date(kit_created)`.
pub fn kit_test_reminder_anchor_date(
    kit_created: Option<&str>,
    last_tested_at: Option<OffsetDateTime>,
) -> Option<crate::time_text::Date> {
    if let Some(tested) = last_tested_at {
        let utc = tested.to_offset(time::UtcOffset::UTC);
        let month = i8::try_from(u8::from(utc.month())).ok()?;
        let day = i8::try_from(utc.day()).ok()?;
        return crate::time_text::Date::new(i16::try_from(utc.year()).ok()?, month, day).ok();
    }
    kit_created.and_then(kit_created_date)
}

/// Returns whether a periodic recovery kit test reminder is due at `now` (UTC calendar date).
/// Fails calm (`false`) for disabled/invalid intervals, missing kits, read-only destinations,
/// or unparseable/missing creation dates when untested.
pub fn is_kit_test_reminder_due(input: &KitTestReminderInput<'_>, now: OffsetDateTime) -> bool {
    if !matches!(input.interval_months, 6 | 12) || !input.has_active_kit || input.read_only {
        return false;
    }
    let Some(anchor) = kit_test_reminder_anchor_date(input.kit_created, input.last_tested_at)
    else {
        return false;
    };
    let Some(today) = kit_test_reminder_anchor_date(None, Some(now)) else {
        return false;
    };
    if today < anchor {
        return false;
    }
    let Ok(due) = anchor.checked_add(jiff::Span::new().months(i64::from(input.interval_months)))
    else {
        return false;
    };
    today >= due
}

/// Saved snooze entry for one destination's recovery kit test reminder, bound to `key_id` so a
/// kit renewal `K1 → K2` while the GUI was closed never inherits `K1`'s snooze.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KitTestReminderSnooze {
    pub key_id: String,
    pub at: OffsetDateTime,
}

/// Per-destination snooze records for periodic recovery kit test reminders.
pub type KitTestReminderSnoozes = BTreeMap<String, KitTestReminderSnooze>;

/// The file in the state directory keeping [`KitTestReminderSnoozes`] between starts.
pub fn kit_test_reminder_snooze_path(state_dir: &Path) -> PathBuf {
    state_dir.join("kit-test-reminder-later.json")
}

#[derive(serde::Serialize, serde::Deserialize)]
struct RawKitTestReminderSnooze {
    key_id: String,
    at: String,
}

/// Reads a bounded regular (non-symlink) JSON file from `path`; returns `None` otherwise.
fn read_regular_snooze_file(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_SNOOZE_FILE_BYTES {
        return None;
    }
    let fd = rustix_open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let file = std::fs::File::from(fd);
    let mut buf = String::new();
    file.take(MAX_SNOOZE_FILE_BYTES + 1)
        .read_to_string(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_SNOOZE_FILE_BYTES {
        return None;
    }
    Some(buf)
}

/// Loads [`KitTestReminderSnoozes`]; missing, oversized, symlinked, or unreadable files fail calm.
pub fn load_kit_test_reminder_snoozes(state_dir: &Path) -> KitTestReminderSnoozes {
    let Some(text) = read_regular_snooze_file(&kit_test_reminder_snooze_path(state_dir)) else {
        return KitTestReminderSnoozes::new();
    };
    let Ok(raw) = serde_json::from_str::<BTreeMap<String, RawKitTestReminderSnooze>>(&text) else {
        return KitTestReminderSnoozes::new();
    };
    raw.into_iter()
        .filter_map(|(dest_id, entry)| {
            if entry.key_id.is_empty() {
                return None;
            }
            let at = OffsetDateTime::parse(&entry.at, &Rfc3339).ok()?;
            Some((
                dest_id,
                KitTestReminderSnooze {
                    key_id: entry.key_id,
                    at,
                },
            ))
        })
        .collect()
}

/// Whether the reminder for `(dest_id, active_key_id)` is still snoozed at `now`.
pub fn kit_test_reminder_snoozed(
    snoozes: &KitTestReminderSnoozes,
    dest_id: &str,
    active_key_id: &str,
    now: OffsetDateTime,
) -> bool {
    if active_key_id.is_empty() {
        return false;
    }
    snoozes.get(dest_id).is_some_and(|entry| {
        entry.key_id == active_key_id
            && entry.at <= now
            && now < entry.at + time::Duration::days(KIT_TEST_REMINDER_LATER_DAYS)
    })
}

/// Keeps only entries whose `(dest_id, key_id)` still appears in `due_keys`.
/// Returns `true` if any entry was removed.
pub fn prune_kit_test_reminder_snoozes(
    snoozes: &mut KitTestReminderSnoozes,
    due_keys: &[(&str, &str)],
) -> bool {
    let before = snoozes.len();
    snoozes.retain(|dest_id, entry| {
        due_keys
            .iter()
            .any(|(d, k)| *d == dest_id.as_str() && *k == entry.key_id.as_str())
    });
    snoozes.len() != before
}

/// Saves `snoozes` to `$XDG_STATE_HOME/kestic/kit-test-reminder-later.json` atomically.
pub fn save_kit_test_reminder_snoozes(
    state_dir: &Path,
    snoozes: &KitTestReminderSnoozes,
) -> std::io::Result<()> {
    let raw: BTreeMap<&str, RawKitTestReminderSnooze> = snoozes
        .iter()
        .filter_map(|(dest_id, entry)| {
            let at = entry.at.format(&Rfc3339).ok()?;
            Some((
                dest_id.as_str(),
                RawKitTestReminderSnooze {
                    key_id: entry.key_id.clone(),
                    at,
                },
            ))
        })
        .collect();
    let text = serde_json::to_string(&raw).map_err(std::io::Error::other)?;
    crate::window_state::write_replacing(&kit_test_reminder_snooze_path(state_dir), text.as_bytes())
}

/// The recorded recovery key a renewal replaces, with the role it is checked against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldKit {
    pub id: KeyId,
    pub owner: KeyOwner,
    pub created: String,
}

impl OldKit {
    /// Expected role of this key for `key remove`.
    pub fn role(&self) -> ExpectedRole<'_> {
        ExpectedRole::RecoveryKey {
            owner: &self.owner,
            created: &self.created,
        }
    }

    /// Pending removal record persisted if the old key stays behind after renewal.
    pub fn pending(&self) -> PendingKeyRemoval {
        PendingKeyRemoval {
            key_id: self.id.clone(),
            owner: self.owner.clone(),
            created: self.created.clone(),
        }
    }
}

/// Why a recorded recovery kit cannot be replaced right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KitReplaceError {
    /// Another old recovery key is still marked as due for removal.
    OldKitPending(KeyId),
    /// The recorded kit is missing user, host, or creation time metadata.
    MissingKitMetadata,
    /// `recovery_key_removable` refused the recorded key.
    RemovalRefused(RemovalRefusal),
}

/// The caller named another recovery kit than the one currently recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnseenKitError {
    pub expected: String,
    pub recorded: String,
}

/// Whether the key created for `original` may still be recorded: the destination exists and
/// points at the same repository as when the flow started (including a removable local
/// destination whose mountpoint shifted while keeping the same non-empty `fs_uuid` and
/// `mount_relative_path`).
pub fn kit_still_applies(original: &Destination, current: Option<&Destination>) -> bool {
    current.is_some_and(|d| {
        if d.kind == original.kind {
            return true;
        }
        if original.is_removable
            && d.is_removable
            && matches!(
                (&d.kind, &original.kind),
                (DestinationKind::Local { .. }, DestinationKind::Local { .. })
            )
            && let (Some(orig_uuid), Some(curr_uuid)) = (
                original
                    .fs_uuid
                    .as_deref()
                    .map(str::trim)
                    .filter(|u| !u.is_empty()),
                d.fs_uuid
                    .as_deref()
                    .map(str::trim)
                    .filter(|u| !u.is_empty()),
            )
            && let (Some(orig_rel), Some(curr_rel)) = (
                original.mount_relative_path.as_ref(),
                d.mount_relative_path.as_ref(),
            )
        {
            return orig_uuid == curr_uuid && orig_rel == curr_rel;
        }
        false
    })
}

/// Refuses a kit request made for another kit than the recorded one.
pub fn refuse_unseen_kit(dest: &Destination, replaces_key_id: &str) -> Result<(), UnseenKitError> {
    let recorded = dest.recovery_kit_key().unwrap_or_default();
    if recorded == replaces_key_id {
        return Ok(());
    }
    Err(UnseenKitError {
        expected: replaces_key_id.to_owned(),
        recorded: recorded.to_owned(),
    })
}

/// The recovery key a new kit replaces: the recorded kit when it is listed in `keys`, else
/// `None` (a new kit is then created as the first one). Refused before any key is added when a
/// key is still due for removal, or when the recorded key could not be removed afterwards.
pub fn kit_to_replace(
    dest: &Destination,
    keys: &KeyList,
    pending_removal: Option<&PendingKeyRemoval>,
) -> Result<Option<OldKit>, KitReplaceError> {
    let Some(active) = dest.active_recovery_kit() else {
        return Ok(None);
    };
    let kit = &active.key_id;
    if keys.get(kit.as_str()).is_none() {
        return Ok(None);
    }
    if let Some(pending) = pending_removal {
        return Err(KitReplaceError::OldKitPending(pending.key_id.clone()));
    }
    let (Some(owner), Some(created)) = (active.owner.as_ref(), active.created.as_deref()) else {
        return Err(KitReplaceError::MissingKitMetadata);
    };
    recovery_key_removable(keys, kit, owner, created).map_err(KitReplaceError::RemovalRefused)?;
    Ok(Some(OldKit {
        id: kit.clone(),
        owner: owner.clone(),
        created: created.to_owned(),
    }))
}

/// Why an entered recovery kit test passphrase was rejected before running restic.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TestKitInputError {
    #[error("the recovery kit passphrase cannot be used: {0:?}")]
    InvalidPassphrase(PasswordProblem),
    #[error("the destination has no active recovery kit")]
    NoActiveKit,
}

/// Validates a passphrase entered for `TestRecoveryKit` using [`password_problem`].
pub fn validate_test_kit_passphrase(passphrase: &SecretText) -> Result<(), TestKitInputError> {
    if let Some(problem) = password_problem(passphrase) {
        return Err(TestKitInputError::InvalidPassphrase(problem));
    }
    Ok(())
}

/// Dependencies for [`run_test_recovery_kit`].
pub struct TestRecoveryKitDeps<'a> {
    pub resolved: &'a ResolvedRestic,
    pub kestic_binary: &'a Path,
    pub runtime_dir: &'a KeyRuntimeDir,
    pub ssh_config: Option<&'a Path>,
    pub limit: Duration,
    pub kill_grace: Duration,
}

/// Outcome of verifying a recovery kit passphrase against the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestKitOutcome {
    /// The passphrase opened the exact recorded recovery key and `snapshots --latest 1` succeeded.
    Matched { matched_key_id: KeyId },
    /// The passphrase opened the repository using a different key (for example, the backup password).
    OtherKey { matched_key_id: KeyId },
    /// restic rejected the passphrase with exit code 12.
    WrongPassword,
    /// The verification could not complete (network/repo error, malformed JSON, timeout).
    Error {
        error_kind: ErrorKind,
        detail: String,
    },
    /// The runtime directory could not hold the temporary password file (fail-closed).
    RuntimeDir(KeyFilesError),
}

fn redact_test_kit_detail(
    raw: &str,
    backend: &BackendCredentials,
    passphrase: &SecretText,
) -> String {
    let mut secrets = backend.redaction_values();
    let pw_str = passphrase.with_str(|s| Zeroizing::new(s.to_owned())).ok();
    if let Some(ref pw) = pw_str
        && !pw.is_empty()
    {
        secrets.push(pw.as_str());
    }
    let redacted = redact_secrets(raw, &secrets);
    redact_recovery_passphrases(&redacted, "***REDACTED***")
}

fn classify_test_kit_step_error(
    destination: &Destination,
    out: &StepOutput,
    backend: &BackendCredentials,
    passphrase: &SecretText,
) -> TestKitOutcome {
    if out.timed_out {
        return TestKitOutcome::Error {
            error_kind: ErrorKind::DestinationUnreachable,
            detail: "restic did not finish within the time limit".to_owned(),
        };
    }
    let code = out.exit_code.unwrap_or(1);
    let raw = out
        .stderr
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("restic failed without a message");
    let safe_stderr = redact_test_kit_detail(&out.stderr, backend, passphrase);
    let presentation = classify_exit_for(
        Transport::of(&destination.kind),
        code,
        None,
        Vec::new(),
        &safe_stderr,
    );
    let detail = redact_test_kit_detail(
        presentation.raw_detail.as_deref().unwrap_or(raw),
        backend,
        passphrase,
    );
    TestKitOutcome::Error {
        error_kind: presentation.kind.error_kind(),
        detail,
    }
}

fn make_test_kit_spec(
    deps: &TestRecoveryKitDeps<'_>,
    destination: &Destination,
    args: Vec<String>,
) -> ResticCommandSpec {
    let mut spec = ResticCommandSpec::for_destination(
        deps.resolved.binary.clone(),
        deps.kestic_binary,
        destination,
        args,
    )
    .with_ssh_config(deps.ssh_config);
    spec.json_output = false;
    spec.low_priority = false;
    spec
}

/// Runs the two-step recovery kit verification against `destination` using `passphrase`.
/// Never touches `SecretStore`; callers supply only the backend credentials required by `destination`.
pub fn run_test_recovery_kit(
    deps: &TestRecoveryKitDeps<'_>,
    destination: &Destination,
    backend: &BackendCredentials,
    expected_kit_id: &str,
    passphrase: &SecretText,
) -> TestKitOutcome {
    let pw_file = match deps.runtime_dir.write_password(passphrase) {
        Ok(file) => file,
        Err(err) => return TestKitOutcome::RuntimeDir(err),
    };
    let access = StepAccess::File(pw_file.path());

    // Step 1: confirm decryption and exact current key ID via `key list`.
    let key_spec = make_test_kit_spec(deps, destination, key_list_args(Some(expected_kit_id)));
    let key_out = match run_step(&key_spec, access, backend, deps.limit, deps.kill_grace) {
        Ok(out) => out,
        Err(err) => {
            return TestKitOutcome::Error {
                error_kind: ErrorKind::Unknown,
                detail: redact_test_kit_detail(&err.to_string(), backend, passphrase),
            };
        }
    };
    if key_out.wrong_password() {
        return TestKitOutcome::WrongPassword;
    }
    if !key_out.succeeded() {
        return classify_test_kit_step_error(destination, &key_out, backend, passphrase);
    }
    let key_list = match KeyList::parse(&key_out.stdout) {
        Ok(list) => list,
        Err(err) => {
            return TestKitOutcome::Error {
                error_kind: ErrorKind::Unknown,
                detail: redact_test_kit_detail(&err.to_string(), backend, passphrase),
            };
        }
    };
    let current_id = key_list.current().id.clone();
    if current_id.as_str() != expected_kit_id {
        return TestKitOutcome::OtherKey {
            matched_key_id: current_id,
        };
    }

    // Step 2: only after exact key match, verify snapshot metadata readability.
    let snap_args = [
        "snapshots",
        "--json",
        "--no-lock",
        "--latest",
        "1",
        "--key-hint",
        expected_kit_id,
    ]
    .map(str::to_owned)
    .to_vec();
    let snap_spec = make_test_kit_spec(deps, destination, snap_args);
    let snap_out = match run_step(&snap_spec, access, backend, deps.limit, deps.kill_grace) {
        Ok(out) => out,
        Err(err) => {
            return TestKitOutcome::Error {
                error_kind: ErrorKind::Unknown,
                detail: redact_test_kit_detail(&err.to_string(), backend, passphrase),
            };
        }
    };
    if snap_out.wrong_password() {
        return TestKitOutcome::WrongPassword;
    }
    if !snap_out.succeeded() {
        return classify_test_kit_step_error(destination, &snap_out, backend, passphrase);
    }
    let trimmed = snap_out.stdout.trim();
    if serde_json::from_str::<Option<Vec<ResticSnapshot>>>(trimmed).is_err() {
        return TestKitOutcome::Error {
            error_kind: ErrorKind::Unknown,
            detail: "restic snapshots returned invalid JSON".to_owned(),
        };
    }

    TestKitOutcome::Matched {
        matched_key_id: current_id,
    }
}

#[cfg(test)]
mod tests;
