// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::keys::password;
use std::collections::BTreeSet;
use std::os::unix::fs::symlink;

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
    let source = include_str!("../recovery_kit.rs");
    // The generator is the code before the password check.
    let code = source
        .split("pub fn password_problem")
        .next()
        .expect("generator part");
    assert!(
        code.contains("pub fn generate_passphrase"),
        "(b) the generator is scanned"
    );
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
    let manifest = include_str!("../../../Cargo.toml");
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

/// AC-M6-02-6 (a), (b): a query secret holding `:` and a quoted connection string secret holding
/// `,` are hidden whole; a folder name that looks like an option and a `key_file` path stay, as
/// restic needs them to open the repository.
#[test]
fn ac_m6_02_6_kit_address_hides_whole_secret_values_and_keeps_paths() {
    let query = DestinationKind::Generic {
        url: "rest:https://host/repo?token=ab:PLANTEDtail&mode=x".into(),
        env: Vec::new(),
    };
    let address = kit_address(&query);
    assert!(
        !address.contains("PLANTEDtail"),
        "(b) query value with ':': {address}"
    );
    assert!(
        address.contains("&mode=x"),
        "(a) the next query option stays: {address}"
    );
    let quoted = DestinationKind::Generic {
        url: r#"rclone::sftp,pass="a,PLANTED""q",user=me:/srv/repo"#.into(),
        env: Vec::new(),
    };
    let address = kit_address(&quoted);
    assert!(
        !address.contains("PLANTED"),
        "(b) quoted value with ',': {address}"
    );
    assert!(
        address.ends_with(",user=me:/srv/repo"),
        "(a) the rest of the address stays: {address}"
    );
    let key_file = DestinationKind::Generic {
        url: "rclone::sftp,key_file=/home/me/.ssh/id:/srv/repo".into(),
        env: Vec::new(),
    };
    assert_eq!(
        kit_address(&key_file),
        "rclone::sftp,key_file=/home/me/.ssh/id:/srv/repo",
        "(a) a key file path stays"
    );
    let folder = DestinationKind::Local {
        path: "/media/disk/backup,pass=1".into(),
    };
    assert_eq!(
        kit_address(&folder),
        "/media/disk/backup,pass=1",
        "(a) a folder name stays as is"
    );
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
    let day = crate::time_text::Date::new(2026, 11, 1).ok();
    assert_eq!(kit_created_date("2026-11-01 23:59:59"), day);
    assert_eq!(kit_created_date("2026-11-01T00:00:01+14:00"), day);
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
    symlink(outside.join("target.txt"), &link).expect("link");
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
    symlink(&source, &linked).expect("folder link");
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

/// AC-M6-03-8: (a) under umask 022 the new kit file has mode 0600, also under umask 0277; (b) an
/// existing file of that name with mode 0644 is not overwritten, and its content and mode stay
/// as they were. The umask belongs to the whole process: the test runs in a child process of its
/// own, so the other tests of this binary never create files under these umasks.
#[test]
fn ac_m6_03_8_kit_file_mode_0600_and_existing_file_kept() {
    kestic_test_support::gui::run_with_temp_home(
        "keys::recovery_kit::tests::ac_m6_03_8_kit_file_mode_0600_and_existing_file_kept",
        "KESTIC_CORE_M6_03_8_UMASK_INNER",
        |_| kit_file_under_umask(),
    );
}

fn kit_file_under_umask() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("tempdir");
    let kit = dir.path().join("kit.txt");
    let narrow = dir.path().join("narrow.txt");
    let existing = dir.path().join("existing.txt");
    std::fs::write(&existing, "earlier text").expect("existing file");
    std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(0o644)).expect("0644");

    let previous = rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o022));
    let written = write_kit_file(&kit, "kit text", &[]);
    let refused = write_kit_file(&existing, "kit text", &[]);
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o277));
    let narrow_written = write_kit_file(&narrow, "kit text", &[]);
    rustix::process::umask(previous);

    assert_eq!(written, Ok(()), "(a) written");
    assert_eq!(file_mode(&kit), 0o600, "(a) mode 0600 under umask 022");
    assert_eq!(narrow_written, Ok(()), "(a) written under umask 0277");
    assert_eq!(file_mode(&narrow), 0o600, "(a) mode 0600 under umask 0277");
    assert_eq!(
        refused,
        Err(KitFileError::Exists),
        "(b) existing file refused"
    );
    assert_eq!(
        std::fs::read_to_string(&existing).expect("read"),
        "earlier text",
        "(b) existing content kept"
    );
    assert_eq!(file_mode(&existing), 0o644, "(b) existing mode kept");
}

/// AC-M6-02-6 (b): option names for passwords, pre-shared keys, bearer tokens and cookies hide
/// their value, one option name at a time; the path after the options stays.
#[test]
fn ac_m6_02_6_kit_address_hides_short_secret_option_names() {
    for name in ["pw", "pwd", "psk", "bearer", "cookie"] {
        let kind = DestinationKind::Generic {
            url: format!("rclone::webdav,url=https://dav.example,{name}=PLANTED:/srv/repo"),
            env: Vec::new(),
        };
        let address = kit_address(&kind);
        assert!(
            !address.contains("PLANTED"),
            "(b) the value of `{name}` is hidden: {address}"
        );
        assert!(
            address.ends_with(":/srv/repo"),
            "(a) the path stays after `{name}`: {address}"
        );
    }
}

/// A kit file saved while a backup is being set up stays out of that backup's chosen source as
/// well as out of the sources of saved backups, and nothing is written there.
#[test]
fn kit_file_is_refused_inside_the_source_of_a_backup_being_set_up() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("canonical");
    let saved_source = root.join("photos");
    let chosen = root.join("home");
    std::fs::create_dir_all(chosen.join("Documents")).expect("chosen source");
    let destination = crate::model::DestinationId::generate().expect("destination id");
    let saved = crate::model::Backup::new(
        "Photos",
        crate::model::Source::folder(saved_source.clone()),
        destination,
    )
    .expect("backup");

    let sources = kit_file_sources(std::slice::from_ref(&saved), &chosen.to_string_lossy());
    assert_eq!(
        sources,
        vec![saved_source.clone(), chosen.clone()],
        "the saved source and the chosen source"
    );
    let kit = chosen.join("Documents").join("kit.txt");
    assert_eq!(
        write_kit_file(&kit, "kit text", &sources),
        Err(KitFileError::InsideBackupSource),
        "refused inside the chosen source"
    );
    assert!(!kit.exists(), "nothing written in the chosen source");
    let padded = format!("  {}  ", chosen.to_string_lossy());
    assert_eq!(
        write_kit_file(&kit, "kit text", &kit_file_sources(&[], &padded)),
        Err(KitFileError::InsideBackupSource),
        "refused inside the chosen source written with spaces around it"
    );
    assert!(
        !kit.exists(),
        "nothing written with spaces around the source"
    );
    assert_eq!(
        kit_file_sources(std::slice::from_ref(&saved), " "),
        vec![saved_source],
        "no chosen source adds nothing"
    );
}

/// AC-M6-03-5: with a backup of `$HOME`, (a) a kit file in `$HOME/Dokumente/kit.txt` is refused
/// and nothing is written, also when `$HOME` is the source of the second of two backups; (b) a
/// path outside every source is written.
#[test]
fn ac_m6_03_5_kit_file_outside_the_sources() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("canonical");
    let home = root.join("home/user");
    let photos = root.join("photos");
    let usb = root.join("media/usb");
    for folder in [home.join("Dokumente"), photos.clone(), usb.clone()] {
        std::fs::create_dir_all(folder).expect("folder");
    }
    let destination = crate::model::DestinationId::generate().expect("destination id");
    let backup = |name: &str, source: &Path| {
        crate::model::Backup::new(
            name,
            crate::model::Source::folder(source.to_path_buf()),
            destination.clone(),
        )
        .expect("backup")
    };
    let backups = [backup("Photos", &photos), backup("Home", &home)];
    let sources = kit_file_sources(&backups, "");

    let kit = home.join("Dokumente/kit.txt");
    assert_eq!(
        write_kit_file(&kit, "kit text", &sources),
        Err(KitFileError::InsideBackupSource),
        "(a) refused inside the backed-up home folder"
    );
    assert!(!kit.exists(), "(a) nothing written");

    let outside = usb.join("kit.txt");
    assert_eq!(
        write_kit_file(&outside, "kit text", &sources),
        Ok(()),
        "(b) a path outside all sources is accepted"
    );
    assert_eq!(
        std::fs::read_to_string(&outside).expect("read"),
        "kit text",
        "(b) the kit text is written"
    );
}

/// AC-M6-03-5: with a backup whose source is the home folder, (a) a kit file below
/// `Dokumente/` in it is refused and nothing is written, and (b) a path outside all sources is
/// accepted.
#[test]
fn ac_m6_03_5_kit_export_refused_inside_the_home_source() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().canonicalize().expect("canonical");
    let home = root.join("home");
    let outside = root.join("usb");
    std::fs::create_dir_all(home.join("Dokumente")).expect("home");
    std::fs::create_dir_all(&outside).expect("outside");

    let inside = home.join("Dokumente/kit.txt");
    assert_eq!(
        write_kit_file(&inside, "kit", std::slice::from_ref(&home)),
        Err(KitFileError::InsideBackupSource),
        "(a) refused inside the home source"
    );
    assert!(!inside.exists(), "(a) nothing written");
    let kit = outside.join("kit.txt");
    assert_eq!(
        write_kit_file(&kit, "kit", std::slice::from_ref(&home)),
        Ok(()),
        "(b) accepted outside all sources"
    );
}

fn hint(key: Option<&str>, reachable: bool, locked: bool, rejected: bool) -> KitHint {
    kit_hint(&KitHintInput {
        recovery_kit_key_id: key,
        read_only: false,
        reachable,
        secret_store_locked: locked,
        password_rejected: rejected,
    })
}

/// AC-M6-10-1 (a): a destination without a recorded recovery key ID needs the hint, and «Create
/// Kit…» can start when nothing blocks it; a recorded key ID needs no hint, an empty one counts
/// as none.
#[test]
fn ac_m6_10_1_missing_kit_is_offered() {
    assert_eq!(
        hint(None, true, false, false),
        KitHint::Missing,
        "(a) no key ID"
    );
    assert_eq!(
        hint(Some(" "), true, false, false),
        KitHint::Missing,
        "(a) an empty key ID is no kit"
    );
    assert_eq!(
        hint(Some("4f2a9c"), false, true, true),
        KitHint::HasKit,
        "(a) a recorded kit needs no hint, whatever else holds"
    );
}

/// M6-S10: the overview and tray hint and the kit page decide «has a kit» the same way; an
/// empty or blank recorded key ID is no kit on both sides.
#[test]
fn m6_s10_one_definition_of_has_a_kit() {
    let mut dest = crate::model::Destination::new(
        "NAS",
        DestinationKind::Local {
            path: "/srv/repo".into(),
        },
    )
    .expect("destination");
    for (key, has_kit) in [
        (None, false),
        (Some(""), false),
        (Some("  "), false),
        (Some("4f2a9c"), true),
    ] {
        dest.recovery_kit_key_id = key.map(str::to_owned);
        assert_eq!(
            dest.has_recovery_kit(),
            has_kit,
            "kit page and «Security» row for {key:?}"
        );
        assert_eq!(
            hint(dest.recovery_kit_key_id.as_deref(), true, false, false) == KitHint::HasKit,
            has_kit,
            "overview and tray for {key:?}"
        );
    }
}

/// AC-M6-10-3 (a, b): an unreachable destination, a locked password store and a rejected stored
/// password each block «Create Kit…» with their own reason; with several, the first to fix is
/// named (reach the destination, unlock the store, update the password).
#[test]
fn ac_m6_10_3_kit_hint_blocked_reasons() {
    assert_eq!(
        hint(None, false, false, false),
        KitHint::Blocked(KitBlock::Unreachable),
        "(a) unreachable"
    );
    assert_eq!(
        hint(None, true, true, false),
        KitHint::Blocked(KitBlock::SecretStoreLocked),
        "(a) password store locked"
    );
    assert_eq!(
        hint(None, true, false, true),
        KitHint::Blocked(KitBlock::PasswordRejected),
        "(a) stored password rejected"
    );
    assert_eq!(
        hint(None, false, true, true),
        KitHint::Blocked(KitBlock::Unreachable),
        "(b) unreachable comes first"
    );
    assert_eq!(
        hint(None, true, true, true),
        KitHint::Blocked(KitBlock::SecretStoreLocked),
        "(b) a locked store comes before the password"
    );
    assert_eq!(
        KitBlock::PasswordRejected.as_str(),
        "password_rejected",
        "(b) the reason code"
    );
    assert_eq!(
        KitBlock::PasswordRejected.message().msgid,
        "First update the stored password",
        "(b) the visible reason"
    );
}

/// AC-M6-10-3: the single tray entry over several destinations is enabled when any destination
/// can get its kit now, otherwise names the first blocked destination's reason, and is disabled
/// without a reason when no kit is missing.
#[test]
fn ac_m6_10_3_tray_entry_over_several_destinations() {
    let blocked = KitHint::Blocked(KitBlock::Unreachable);
    let rejected = KitHint::Blocked(KitBlock::PasswordRejected);
    assert_eq!(
        combined_kit_hint([KitHint::HasKit, blocked, KitHint::Missing]),
        KitHint::Missing,
        "(a) one destination can get its kit: enabled"
    );
    assert_eq!(
        combined_kit_hint([KitHint::HasKit, rejected, blocked]),
        rejected,
        "(b) all blocked: the first blocked destination's reason"
    );
    assert_eq!(
        combined_kit_hint([KitHint::HasKit, KitHint::HasKit]),
        KitHint::HasKit,
        "(a) no kit missing: no entry to enable"
    );
    assert_eq!(combined_kit_hint([]), KitHint::HasKit, "(a) no destination");
}

/// M6-S10, UI spec §7 overview: «Later» and × hide the hint of one destination for 7 days,
/// kept across starts in the state directory; after that, or for another destination, it shows
/// again. A missing, broken or future entry hides nothing.
#[test]
fn m6_s10_kit_hint_later_hides_for_seven_days() {
    let dir = tempfile::tempdir().expect("tempdir");
    let now = time::macros::datetime!(2026-12-01 13:00:00 UTC);
    let snoozes = load_kit_hint_snoozes(dir.path());
    assert!(
        !kit_hint_snoozed(&snoozes, "nas", now),
        "nothing hidden without the file"
    );

    let mut kept = KitHintSnoozes::new();
    kept.insert("nas".to_owned(), now);
    save_kit_hint_snoozes(dir.path(), &kept).expect("save");
    let snoozes = load_kit_hint_snoozes(dir.path());
    assert!(
        kit_hint_snoozed(&snoozes, "nas", now + time::Duration::days(6)),
        "hidden within 7 days after a new start"
    );
    assert!(
        !kit_hint_snoozed(&snoozes, "nas", now + time::Duration::days(7)),
        "shown again after 7 days"
    );
    assert!(
        !kit_hint_snoozed(&snoozes, "usb", now),
        "another destination stays shown"
    );
    assert!(
        !kit_hint_snoozed(&snoozes, "nas", now - time::Duration::hours(1)),
        "an entry in the future (clock set back) hides nothing"
    );

    kept.insert("usb".to_owned(), now);
    save_kit_hint_snoozes(dir.path(), &kept).expect("save a second one");
    let snoozes = load_kit_hint_snoozes(dir.path());
    assert!(
        kit_hint_snoozed(&snoozes, "nas", now),
        "the first entry is kept"
    );
    assert!(kit_hint_snoozed(&snoozes, "usb", now), "the second entry");

    std::fs::write(kit_hint_snooze_path(dir.path()), "{not json").expect("break the file");
    let snoozes = load_kit_hint_snoozes(dir.path());
    assert!(
        !kit_hint_snoozed(&snoozes, "nas", now),
        "a broken file hides nothing"
    );
}

/// M6-S10: «Later» is dropped for a destination whose kit is recorded and for a removed one, so
/// a kit lost later (RemoveKey) shows the hint again; «Later» of a destination still without a
/// kit stays.
#[test]
fn m6_s10_later_is_dropped_once_the_kit_is_recorded() {
    let dir = tempfile::tempdir().expect("tempdir");
    let now = time::macros::datetime!(2026-12-01 13:00:00 UTC);
    let mut snoozes: KitHintSnoozes = ["nas", "usb", "gone"]
        .into_iter()
        .map(|id| (id.to_owned(), now))
        .collect();

    // The kit of «nas» is recorded and «gone» was removed; only «usb» still lacks a kit.
    assert!(
        prune_kit_hint_snoozes(&mut snoozes, &["usb"]),
        "dropping entries asks for the file to be written"
    );
    assert!(
        kit_hint_snoozed(&snoozes, "usb", now),
        "a destination still without a kit stays put off"
    );
    assert!(
        !snoozes.contains_key("nas"),
        "dropped once its kit is recorded"
    );
    assert!(
        !snoozes.contains_key("gone"),
        "dropped once the destination is removed"
    );
    save_kit_hint_snoozes(dir.path(), &snoozes).expect("save");
    let stored = load_kit_hint_snoozes(dir.path());
    assert!(
        !stored.contains_key("nas"),
        "the file no longer puts off a destination with a kit"
    );
    assert!(
        stored.contains_key("usb"),
        "the file keeps a destination still without a kit"
    );
    assert!(
        !prune_kit_hint_snoozes(&mut snoozes, &["usb"]),
        "nothing dropped, nothing to write"
    );

    // RemoveKey later takes the kit away again: the hint shows at once, within the seven days.
    prune_kit_hint_snoozes(&mut snoozes, &["usb", "nas"]);
    assert!(
        !kit_hint_snoozed(&snoozes, "nas", now + time::Duration::days(1)),
        "a kit lost later shows the hint again"
    );
}

/// AC-M6-06-10 (a): a read-only destination without a recorded recovery kit suppresses the
/// «missing recovery kit» hint in overview and tray (`KitHint::HasKit`), even when unreachable,
/// with a locked password store, or with a rejected password.
#[test]
fn ac_m6_06_10_read_only_hides_kit_hint() {
    for (reachable, locked, rejected) in [
        (true, false, false),
        (false, false, false),
        (true, true, false),
        (true, false, true),
        (false, true, true),
    ] {
        assert_eq!(
            kit_hint(&KitHintInput {
                recovery_kit_key_id: None,
                read_only: true,
                reachable,
                secret_store_locked: locked,
                password_rejected: rejected,
            }),
            KitHint::HasKit,
            "AC-M6-06-10 (a): read-only hides missing-kit hint (reachable={reachable}, locked={locked}, rejected={rejected})"
        );
    }
    assert_eq!(
        combined_kit_hint([kit_hint(&KitHintInput {
            recovery_kit_key_id: None,
            read_only: true,
            reachable: false,
            secret_store_locked: true,
            password_rejected: true,
        })]),
        KitHint::HasKit,
        "AC-M6-06-10 (a): tray hides Create Recovery Kit when only read-only destinations exist"
    );
}
