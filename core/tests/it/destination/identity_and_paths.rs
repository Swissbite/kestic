// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination types, local paths, addresses, folder dialog start, and repo version unit tests.

use kestic_core::config::parse_config_str;
use kestic_core::destination::local::{
    NotALocalPath, connection_notes, folder_dialog_start, local_path_from_dialog_url,
};
use kestic_core::destination::repo_identity::RepositoryId;
use kestic_core::destination::sftp;
use kestic_core::destination::types::{
    DestinationTypeCard, DestinationTypeStatus, RequiredProgram, cards_ready_first,
    destination_types,
};
use kestic_core::migrations::{history_migrations, run_migrations};
use kestic_core::model::{Destination, DestinationId, DestinationKind, ModelError};
use kestic_core::mount::{FakeMountInspector, FakeMountState};
use kestic_core::run::history::RunHistory;
use kestic_i18n::codes::{ConnectionNoteCode, ConnectionTestCode, DestinationTypeCode};
use kestic_i18n::messages::{REST_ADDRESS_WITH_LOGIN, SFTP_PATH_WITH_PARENT, UiText};
use kestic_test_support::password::s3_key;
use kestic_test_support::tools::write_executable;
use rusqlite::Connection;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

// --- m5_s04_destination_types.rs ---

/// A `PATH` of an empty directory plus an empty entry (current directory) and a missing
/// directory, which the check must both skip.
fn fake_path(dir: &Path) -> OsString {
    std::env::join_paths([dir.to_path_buf(), "".into(), dir.join("missing")]).expect("join PATH")
}

/// `dir` as a path relative to the working directory of the test (`../../tmp/...`).
fn relative_to_cwd(dir: &Path) -> PathBuf {
    let cwd = std::env::current_dir().expect("cwd");
    let mut rel = PathBuf::new();
    for _ in cwd.components().skip(1) {
        rel.push("..");
    }
    rel.push(dir.strip_prefix("/").expect("absolute temp dir"));
    rel
}

fn install(dir: &Path, program: &str) {
    write_executable(&dir.join(program), "#!/bin/sh\nexit 0\n");
}

fn status(types: &[DestinationTypeStatus], kind: DestinationTypeCode) -> &DestinationTypeStatus {
    types
        .iter()
        .find(|t| t.kind == kind)
        .unwrap_or_else(|| panic!("{} missing in {types:?}", kind.as_str()))
}

/// AC-M5-04-1: with `ssh` in `PATH` and no `rclone`, (a) drive, folder, SFTP, REST and the cloud
/// kinds (S3, B2, Azure, Google Cloud, Swift) are ready, (b) rclone needs an installation and
/// (c) every ready card comes before it.
#[test]
fn ac_m5_04_1_ssh_present_rclone_missing_ready_types_first() {
    let dir = TempDir::new().expect("tempdir");
    install(dir.path(), "ssh");
    let types = destination_types(Some(&fake_path(dir.path())));

    assert_eq!(
        types.iter().map(|t| t.kind).collect::<Vec<_>>(),
        DestinationTypeCode::ALL.to_vec(),
        "the daemon lists every type in card order"
    );
    for kind in [
        DestinationTypeCode::Drive,
        DestinationTypeCode::Folder,
        DestinationTypeCode::Sftp,
        DestinationTypeCode::Rest,
        DestinationTypeCode::S3,
        DestinationTypeCode::B2,
        DestinationTypeCode::Azure,
        DestinationTypeCode::Gs,
        DestinationTypeCode::Swift,
    ] {
        let t = status(&types, kind);
        // (a)
        assert!(t.ready, "(a) {} must be ready: {t:?}", kind.as_str());
        assert_eq!(t.missing_program, None, "(a) {}", kind.as_str());
    }

    // (b)
    let rclone = status(&types, DestinationTypeCode::Rclone);
    assert!(!rclone.ready, "(b) rclone must need installation");
    assert_eq!(rclone.missing_program, Some(RequiredProgram::Rclone));
    assert_eq!(rclone.package.as_deref(), Some("rclone"));
    assert_eq!(
        rclone.appstream_url, None,
        "rclone has no AppStream component"
    );

    // (c)
    let cards = cards_ready_first(&types);
    assert_eq!(
        cards.iter().map(|c| c.card).collect::<Vec<_>>(),
        vec![
            DestinationTypeCard::Drive,
            DestinationTypeCard::Folder,
            DestinationTypeCard::Sftp,
            DestinationTypeCard::Rest,
            DestinationTypeCard::Cloud,
            DestinationTypeCard::Rclone,
        ],
        "(c) ready cards first, rclone last"
    );
    let first_not_ready = cards.iter().position(|c| !c.ready).expect("rclone card");
    assert!(
        cards[first_not_ready..].iter().all(|c| !c.ready),
        "(c) no ready card after the first card that needs installation: {cards:?}"
    );
    assert_eq!(
        cards[4].kinds,
        vec![
            DestinationTypeCode::S3,
            DestinationTypeCode::B2,
            DestinationTypeCode::Azure,
            DestinationTypeCode::Gs,
            DestinationTypeCode::Swift,
        ],
        "the cloud card groups the five cloud kinds"
    );
}

/// AC-M5-04-1 (c), the other way round: when `ssh` is missing, the ready cards that came after
/// SFTP in the daemon's list move before it.
#[test]
fn ac_m5_04_1_ready_cards_move_before_a_card_that_needs_installation() {
    let dir = TempDir::new().expect("tempdir");
    let types = destination_types(Some(&fake_path(dir.path())));
    let cards = cards_ready_first(&types);
    assert_eq!(
        cards.iter().map(|c| c.card).collect::<Vec<_>>(),
        vec![
            DestinationTypeCard::Drive,
            DestinationTypeCard::Folder,
            DestinationTypeCard::Rest,
            DestinationTypeCard::Cloud,
            DestinationTypeCard::Sftp,
            DestinationTypeCard::Rclone,
        ]
    );
}

/// AC-M5-04-2: without `ssh` in `PATH`, (a) «NAS / Server via SSH» needs an installation of
/// `openssh-client`.
#[test]
fn ac_m5_04_2_ssh_missing_sftp_needs_installation() {
    let dir = TempDir::new().expect("tempdir");
    install(dir.path(), "rclone");
    // A non-executable `ssh` does not count.
    fs::write(dir.path().join("ssh"), "#!/bin/sh\n").expect("write ssh");
    fs::set_permissions(dir.path().join("ssh"), fs::Permissions::from_mode(0o644)).expect("chmod");
    let types = destination_types(Some(&fake_path(dir.path())));

    let sftp = status(&types, DestinationTypeCode::Sftp);
    // (a)
    assert!(!sftp.ready, "(a) SFTP must need installation: {sftp:?}");
    assert_eq!(sftp.missing_program, Some(RequiredProgram::Ssh));
    assert_eq!(sftp.package.as_deref(), Some("openssh-client"));
    assert!(
        status(&types, DestinationTypeCode::Rclone).ready,
        "rclone is in PATH"
    );
    let card = cards_ready_first(&types)
        .into_iter()
        .find(|c| c.card == DestinationTypeCard::Sftp)
        .expect("SFTP card");
    assert_eq!(
        card.install_command.as_deref(),
        Some("sudo apt install openssh-client")
    );
}

/// AC-M5-04-2 with programs restic could not start: (a) an `ssh` only others may execute
/// (mode 0o011) and an `ssh` found through a relative `PATH` entry both leave SFTP needing
/// installation.
#[test]
fn ac_m5_04_2_ssh_not_executable_by_user_or_relative_is_missing() {
    let dir = TempDir::new().expect("tempdir");
    write_executable(&dir.path().join("ssh"), "#!/bin/sh\nexit 0\n");
    fs::set_permissions(dir.path().join("ssh"), fs::Permissions::from_mode(0o011)).expect("chmod");
    let types = destination_types(Some(&fake_path(dir.path())));
    // (a)
    assert!(
        !status(&types, DestinationTypeCode::Sftp).ready,
        "(a) an ssh this user may not execute must not count"
    );

    let rel_dir = TempDir::new().expect("tempdir");
    install(rel_dir.path(), "ssh");
    let relative = relative_to_cwd(rel_dir.path());
    assert!(
        relative.join("ssh").is_file(),
        "precondition: the relative entry reaches ssh"
    );
    let types = destination_types(Some(relative.as_os_str()));
    // (a)
    assert!(
        !status(&types, DestinationTypeCode::Sftp).ready,
        "(a) an ssh found through a relative PATH entry must not count"
    );
    let absolute = rel_dir.path().as_os_str();
    assert!(
        status(
            &destination_types(Some(absolute)),
            DestinationTypeCode::Sftp
        )
        .ready,
        "the same ssh counts through its absolute directory"
    );
}

/// AC-M5-04-2 without any `PATH`: nothing can be found, so SFTP and rclone need installation.
#[test]
fn ac_m5_04_2_no_path_means_programs_missing() {
    let types = destination_types(None);
    assert!(!status(&types, DestinationTypeCode::Sftp).ready);
    assert!(!status(&types, DestinationTypeCode::Rclone).ready);
}

/// AC-M5-04-3 (data of the entry): the rclone card names (a) the package `rclone`, (b) no
/// Discover link, as neither `rclone` nor `openssh-client` has an AppStream component, and
/// (c) the command `sudo apt install rclone`. The GUI smoke shows them.
#[test]
fn ac_m5_04_3_rclone_card_carries_package_and_command_without_discover_link() {
    let dir = TempDir::new().expect("tempdir");
    install(dir.path(), "ssh");
    let card = cards_ready_first(&destination_types(Some(&fake_path(dir.path()))))
        .into_iter()
        .find(|c| c.card == DestinationTypeCard::Rclone)
        .expect("rclone card");
    // (a)
    assert_eq!(card.package.as_deref(), Some("rclone"));
    // (b)
    assert_eq!(card.appstream_url, None);
    assert_eq!(RequiredProgram::Rclone.appstream_url(), None);
    assert_eq!(RequiredProgram::Ssh.appstream_url(), None);
    // (c)
    assert_eq!(
        card.install_command.as_deref(),
        Some("sudo apt install rclone")
    );
}

/// AC-M5-04-4: rclone put into `PATH` afterwards; (a) the next check reports it ready.
#[test]
fn ac_m5_04_4_check_again_finds_rclone_added_later() {
    let dir = TempDir::new().expect("tempdir");
    install(dir.path(), "ssh");
    let path = fake_path(dir.path());
    assert!(
        !status(&destination_types(Some(&path)), DestinationTypeCode::Rclone).ready,
        "precondition: rclone missing"
    );

    install(dir.path(), "rclone");
    let again = destination_types(Some(&path));
    let rclone = status(&again, DestinationTypeCode::Rclone);
    // (a)
    assert!(rclone.ready, "(a) rclone must be ready after it was added");
    assert_eq!(rclone.missing_program, None);
    assert_eq!(rclone.package, None);
    assert!(
        cards_ready_first(&again).iter().all(|c| c.ready),
        "every card is ready now"
    );
}

// --- m5_s05_local_paths.rs ---

const MOUNTINFO: &str = "\
22 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw
110 22 0:45 / /mnt/nas rw,relatime - cifs //nas/backups rw,vers=3.1.1
111 22 0:46 / /mnt/nas3 rw,relatime - smb3 //nas/other rw
120 22 0:50 / /run/user/1000/kio-fuse-AbCdEf rw,nosuid - fuse.kio-fuse kio-fuse rw
121 22 0:51 / /run/user/1000/gvfs rw,nosuid - fuse.gvfsd-fuse gvfsd-fuse rw
";

fn local(path: &str) -> Destination {
    Destination::new(
        "Destination",
        DestinationKind::Local {
            path: PathBuf::from(path),
        },
    )
    .expect("local destination")
}

/// AC-M5-05-2 (a), unit part (mountinfo fake): a folder below a `cifs` or `smb3` mount, or on an
/// SMB share shown by the FUSE mount of KIO or GVfs, gets the note `cifs_share`; a folder on the ext4 root and a REST destination do not. The D-Bus and
/// GUI tests of this AC show that adding stays possible after the confirmation (b).
#[test]
fn ac_m5_05_2_folder_on_cifs_mount_gets_cifs_note() {
    let mounts = FakeMountInspector::new(FakeMountState {
        mountinfo: MOUNTINFO.to_string(),
        ..FakeMountState::default()
    });

    assert_eq!(
        connection_notes(&local("/mnt/nas/kestic"), &mounts),
        vec![ConnectionNoteCode::CifsShare],
        "(a) cifs mount"
    );
    assert_eq!(
        connection_notes(&local("/mnt/nas3"), &mounts),
        vec![ConnectionNoteCode::CifsShare],
        "(a) smb3 mount"
    );
    assert_eq!(
        connection_notes(
            &local("/run/user/1000/kio-fuse-AbCdEf/smb/nas/share/kestic"),
            &mounts
        ),
        vec![ConnectionNoteCode::CifsShare],
        "(a) SMB share through the FUSE mount of KIO"
    );
    assert_eq!(
        connection_notes(
            &local("/run/user/1000/gvfs/smb-share:server=nas,share=backups/kestic"),
            &mounts
        ),
        vec![ConnectionNoteCode::CifsShare],
        "(a) SMB share through the FUSE mount of GVfs"
    );
    assert_eq!(
        connection_notes(
            &local("/run/user/1000/kio-fuse-AbCdEf/sftp/nas/kestic"),
            &mounts
        ),
        Vec::new(),
        "an SFTP folder through KIO is no SMB share"
    );
    assert_eq!(
        connection_notes(&local("/mnt/nasa/kestic"), &mounts),
        Vec::new(),
        "a sibling path of the share is on ext4"
    );
    let rest = Destination::new(
        "NAS",
        DestinationKind::Rest {
            url: "https://nas:8000/".to_string(),
            username: None,
        },
    )
    .expect("rest destination");
    assert_eq!(connection_notes(&rest, &mounts), Vec::new(), "REST");
}

/// AC-M5-05-3 (§9.1): the folder dialog returns `smb://nas/backups` instead of a local path;
/// (a) Kestic rejects it with a hint: the dialog result is no local folder, a destination with
/// it does not validate, and the hint names the address (without the password in it).
#[test]
fn ac_m5_05_3_kio_address_is_rejected_with_hint() {
    // (a) the dialog result
    assert_eq!(
        local_path_from_dialog_url("smb://david:geheim@nas/backups"),
        Err(NotALocalPath("smb://nas/backups".to_string())),
        "(a) smb:// is not a local folder"
    );
    assert_eq!(
        local_path_from_dialog_url("file:///media/user/USB-Disk/Kestic%20Backup"),
        Ok(PathBuf::from("/media/user/USB-Disk/Kestic Backup")),
        "a file:// URL becomes its path"
    );

    // (a) the destination itself
    let err = Destination::new(
        "NAS",
        DestinationKind::Local {
            path: PathBuf::from("sftp://nas/backups"),
        },
    )
    .expect_err("(a) sftp:// as a local path");
    assert!(
        matches!(&err, ModelError::NotALocalPath(NotALocalPath(a)) if a == "sftp://nas/backups"),
        "(a) rejected as not a local path"
    );

    // (a) the hint
    let UiText::Message(hint) = ConnectionTestCode::NotALocalPath.text("smb://nas/backups") else {
        panic!("(a) the hint is a translated message");
    };
    assert_eq!(
        hint.msgid,
        "‘%1’ is a network address, not a folder on this computer. restic cannot use it; choose a local or mounted folder.",
        "(a) hint text"
    );
    assert_eq!(
        hint.args,
        vec![kestic_i18n::messages::MessageArg::Text(
            "smb://nas/backups".to_string()
        )],
        "(a) address"
    );
}

/// M5-S05: restic gets a local path as text, so a path that is not valid UTF-8 or holds a NUL
/// character (possible from the folder dialog's URL) is refused instead of becoming another
/// path.
#[test]
fn m5_05_local_path_that_is_no_text_is_refused() {
    use std::os::unix::ffi::OsStringExt;
    for bytes in [b"/tmp/\xff".to_vec(), b"/tmp/a\0b".to_vec()] {
        let path = PathBuf::from(std::ffi::OsString::from_vec(bytes));
        let result = Destination::new("Disk", DestinationKind::Local { path: path.clone() });
        assert!(
            matches!(result, Err(ModelError::InvalidDestination(_))),
            "{path:?}: {result:?}"
        );
    }
    assert!(
        Destination::new(
            "Disk",
            DestinationKind::Local {
                path: PathBuf::from("/media/anna/Sicherung ü")
            }
        )
        .is_ok()
    );
}

// --- m6_s18_rest_address.rs ---

fn rest(url: &str) -> Destination {
    Destination::new(
        "NAS",
        DestinationKind::Rest {
            url: url.to_string(),
            username: None,
        },
    )
    .expect("a REST destination passes the load-time rules")
}

/// The fixture config with a generated `user:password` in its REST address.
fn config_with_login() -> (String, String) {
    let login = format!("{}:{}", s3_key(12), s3_key(24));
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/m6/config_rest_login.toml");
    let raw = std::fs::read_to_string(fixture).expect("read fixture");
    (raw.replace("@LOGIN@", &login), login)
}

/// AC-M6-18-1 (a), in `core`: an address with a login, or with a user name alone, fails the input
/// rules with the message that points to the fields «Username» and «Server password».
#[test]
fn ac_m6_18_1_login_in_rest_address_fails_the_input_rules() {
    let user = s3_key(12);
    let password = s3_key(24);
    for url in [
        format!("https://{user}:{password}@backup.example.org:8000/"),
        format!("http://{user}@127.0.0.1:8000/repo"),
    ] {
        let err = rest(&url).validate_input().expect_err("login refused");
        assert_eq!(err, ModelError::LoginInRestAddress, "(a) refusal");
        assert_eq!(err.to_string(), REST_ADDRESS_WITH_LOGIN, "(a) message");
    }
    assert!(
        REST_ADDRESS_WITH_LOGIN.contains("‘Username’")
            && REST_ADDRESS_WITH_LOGIN.contains("‘Server password’"),
        "(a) the message names both fields"
    );
}

/// AC-M6-18-3: (a) a REST address without a login passes the input rules, and (b) a config file
/// whose REST address carries a login still loads, with the address as it was saved.
#[test]
fn ac_m6_18_3_address_without_login_and_old_config_load() {
    for url in [
        "https://backup.example.org:8000/",
        "http://127.0.0.1:8000/repo",
        "https://nas.example.org/kestic/user@home",
    ] {
        assert_eq!(rest(url).validate_input(), Ok(()), "(a) accepted: {url}");
    }

    let (raw, login) = config_with_login();
    let config = parse_config_str(&raw).expect("(b) the config loads");
    let id = DestinationId::parse("rstlogin").expect("id");
    let dest = config
        .destination(&id)
        .expect("(b) the destination is there");
    assert_eq!(
        dest.kind,
        DestinationKind::Rest {
            url: format!("http://{login}@127.0.0.1:9/kestic"),
            username: None,
        },
        "(b) the address as saved"
    );
}

// --- m6_s19_sftp_path.rs ---

fn sftp_dest(path: &str) -> Destination {
    Destination::new(
        "Server",
        DestinationKind::Sftp {
            host: "backup.example.org".to_string(),
            port: 22,
            user: "anna".to_string(),
            path: path.to_string(),
        },
    )
    .expect("an SFTP destination passes the load-time rules")
}

/// AC-M6-19-1 (a), in `core`: a path with a whole `..` folder fails the input rules with the
/// message.
#[test]
fn ac_m6_19_1_parent_segment_fails_the_input_rules() {
    for path in [
        "/srv/x/../repo",
        "../repo",
        "backups/..",
        " /srv/../repo ",
        "/srv//../repo",
    ] {
        let err = sftp_dest(path)
            .validate_input()
            .expect_err("`..` folder refused");
        assert_eq!(
            err,
            ModelError::ParentSegmentInSftpPath,
            "(a) refusal: {path}"
        );
        assert_eq!(
            err.to_string(),
            SFTP_PATH_WITH_PARENT,
            "(a) message: {path}"
        );
    }
}

/// AC-M6-19-2, the rule behind the form: only a whole `..` folder is refused; a name with two dots
/// in it, or a `.` folder, stays allowed.
#[test]
fn ac_m6_19_2_only_a_whole_parent_segment_is_refused() {
    assert_eq!(
        sftp::refuse_parent_segments("/srv/x/../repo"),
        Err(ModelError::ParentSegmentInSftpPath),
        "whole `..` folder"
    );
    for path in [
        "/srv/a..b/repo",
        "/srv/..repo",
        "backups../x",
        "/srv/./repo",
        "/srv/.../repo",
    ] {
        assert_eq!(
            sftp::refuse_parent_segments(path),
            Ok(()),
            "allowed: {path}"
        );
        assert_eq!(
            sftp_dest(path).validate_input(),
            Ok(()),
            "input rules allow: {path}"
        );
    }
}

/// AC-M6-19-3 (a): a config file whose SFTP path has a `..` folder loads without error, with the
/// path as it was saved.
#[test]
fn ac_m6_19_3_config_with_parent_segment_loads() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/m6/config_sftp_parent.toml");
    let raw = std::fs::read_to_string(fixture).expect("read fixture");
    let config = parse_config_str(&raw).expect("(a) the config loads");
    let id = DestinationId::parse("sftpdots").expect("id");
    let dest = config
        .destination(&id)
        .expect("(a) the destination is there");
    assert_eq!(
        dest.kind,
        DestinationKind::Sftp {
            host: "backup.invalid".to_string(),
            port: 22,
            user: "anna".to_string(),
            path: "/srv/x/../repo".to_string(),
        },
        "(a) the path as saved"
    );
}

// --- m6_s31_folder_dialog_start.rs ---

/// AC-M6-31-1 (a) and AC-M6-31-2 (a): an existing folder, e.g. the mount point of the chosen
/// drive, is where the dialog starts; blanks around the field value do not count.
#[test]
fn ac_m6_31_1_existing_folder_is_the_start() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mount = tmp.path().join("media").join("USB-Disk");
    fs::create_dir_all(&mount).expect("mkdir");
    let home = tmp.path().join("home");
    let expected = format!("file://{}", mount.display());
    assert_eq!(
        folder_dialog_start(&mount.to_string_lossy(), &home),
        expected
    );
    assert_eq!(
        folder_dialog_start(&format!("  {}  ", mount.display()), &home),
        expected,
        "blanks around the value"
    );
}

/// AC-M6-31-2 (a): without a value (empty or only blanks) or with a relative one, the dialog
/// starts in the home folder.
#[test]
fn ac_m6_31_2_no_value_starts_at_home() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).expect("mkdir");
    let expected = format!("file://{}", home.display());
    assert_eq!(folder_dialog_start("", &home), expected, "empty value");
    assert_eq!(folder_dialog_start("   ", &home), expected, "only blanks");
    assert_eq!(
        folder_dialog_start("backups/kestic", &home),
        expected,
        "relative value"
    );
}

/// AC-M6-31-2 (a): a home folder that is no absolute path would turn into a host name in the
/// URL (`file://home`); the dialog starts at the root folder instead.
#[test]
fn ac_m6_31_2_relative_home_starts_at_root() {
    assert_eq!(folder_dialog_start("", Path::new("home")), "file:///");
}

/// AC-M6-31-1 (a): a path that does not exist (yet), e.g. a repository folder still to be
/// created on the chosen drive, starts at its nearest existing parent folder, the drive.
#[test]
fn ac_m6_31_1_missing_folder_starts_at_existing_parent() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mount = tmp.path().join("USB-Disk");
    fs::create_dir_all(&mount).expect("mkdir");
    let missing = mount.join("Kestic").join("repo");
    assert_eq!(
        folder_dialog_start(&missing.to_string_lossy(), tmp.path()),
        format!("file://{}", mount.display())
    );
}

/// AC-M6-31-2 (a): a file is no folder; the dialog starts in the folder that holds it.
#[test]
fn ac_m6_31_2_file_starts_at_its_folder() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let file = tmp.path().join("notes.txt");
    fs::write(&file, "x").expect("write");
    assert_eq!(
        folder_dialog_start(&file.to_string_lossy(), &tmp.path().join("home")),
        format!("file://{}", tmp.path().display())
    );
}

/// AC-M6-31-2 (a): characters with a meaning in URLs (blank, `#`, `%`, `?`) and non-ASCII names
/// are percent-encoded, so the URL leads to the same folder.
#[test]
fn ac_m6_31_2_url_is_percent_encoded() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let folder = tmp.path().join("Fotos #1 100% ?ä");
    fs::create_dir_all(&folder).expect("mkdir");
    let url = folder_dialog_start(&folder.to_string_lossy(), tmp.path());
    assert_eq!(
        url,
        format!(
            "file://{}/Fotos%20%231%20100%25%20%3F%C3%A4",
            tmp.path().display()
        )
    );
}

// --- m6_s51_repo_version.rs ---

const ID: &str = "f9af3b260d9f251571b1074e58c999b6da2de7fa3ab782d66ce1cce5340361d3";

fn config(extra: &str) -> String {
    format!("{{\"version\":2,\"id\":\"{ID}\",\"chunker_polynomial\":\"3d3a4b5c6d7e8f\"{extra}}}")
}

/// AC-M6-51-1 (b): `restic cat config` names the format version, 1 or 2.
#[test]
fn ac_m6_51_1_version_is_read_from_cat_config() {
    let v2 = RepositoryId::from_cat_config(&config("")).expect("config");
    assert_eq!(v2.format_version(), Some(2), "(b) version 2");
    let v1 = RepositoryId::from_cat_config(&config("").replace("\"version\":2", "\"version\":1"))
        .expect("config");
    assert_eq!(v1.format_version(), Some(1), "(b) version 1");
}

/// AC-M6-51-1 (b): a missing or unusable `version` stores no version and does not refuse the
/// repository.
#[test]
fn ac_m6_51_1_odd_version_is_none_not_an_error() {
    let cases = [
        (config("").replace("\"version\":2,", ""), "no field"),
        (
            config("").replace("\"version\":2", "\"version\":\"2\""),
            "text",
        ),
        (
            config("").replace("\"version\":2", "\"version\":300"),
            "too large",
        ),
        (
            config("").replace("\"version\":2", "\"version\":-1"),
            "negative",
        ),
        (
            config("").replace("\"version\":2", "\"version\":null"),
            "null",
        ),
        (
            config("").replace("\"version\":2", "\"version\":2.5"),
            "fraction",
        ),
        (config("").replace("\"version\":2", "\"version\":0"), "zero"),
    ];
    for (text, what) in cases {
        let id = RepositoryId::from_cat_config(&text).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(id.as_str(), ID, "{what}: the ID is still read");
        assert_eq!(id.format_version(), None, "(b) {what}: no version");
    }
}

/// AC-M6-51-1 (b): the version is stored with the ID and read back; the version does not make
/// two IDs unequal.
#[test]
fn ac_m6_51_1_version_is_stored_with_the_id() {
    let dir = tempfile::tempdir().expect("tempdir");
    let history = RunHistory::open(dir.path()).expect("history");
    let dest = DestinationId::parse("abcd2345").expect("id");
    let id = RepositoryId::from_cat_config(&config("")).expect("config");
    history.set_repository_id(&dest, &id).expect("store");
    let stored = history.repository_id(&dest).expect("read").expect("stored");
    assert_eq!(stored.format_version(), Some(2), "(b) version stored");
    assert_eq!(stored.as_str(), ID, "(a) ID stored");
    let plain = RepositoryId::parse(ID).expect("id");
    assert_eq!(stored, plain, "the version is no part of the comparison");
    history.set_repository_id(&dest, &plain).expect("store");
    let again = history.repository_id(&dest).expect("read").expect("stored");
    assert_eq!(
        again.format_version(),
        None,
        "(b) a later ID without version clears it"
    );
    history.forget_repository_id(&dest).expect("forget");
    assert!(
        history.repository_id(&dest).expect("read").is_none(),
        "forgotten"
    );
}

/// AC-M6-51-1: a database from before the column (schema version 5, a stored ID) is migrated:
/// (a) the column `repo_version` is added, (b) the other data stays, and (c) the ID reads back
/// without a version.
#[test]
fn ac_m6_51_1_old_database_gets_the_column() {
    let dir = tempfile::tempdir().expect("tempdir");
    let dest = "abcd2345";
    {
        let mut conn = Connection::open(dir.path().join("history.db")).expect("open");
        let old = &history_migrations()[..5];
        run_migrations(&mut conn, old).expect("old schema");
        let has_column = |conn: &Connection| {
            conn.prepare("PRAGMA table_info(destination_state)")
                .expect("pragma")
                .query_map([], |r| r.get::<_, String>(1))
                .expect("rows")
                .any(|c| c.expect("name") == "repo_version")
        };
        assert!(!has_column(&conn), "the old schema has no repo_version");
        conn.execute(
            "INSERT INTO destination_state (destination_id, last_prune_at_unix, repo_id)
             VALUES (?1, 1234, ?2)",
            rusqlite::params![dest, ID],
        )
        .expect("old row");
    }
    let history = RunHistory::open(dir.path()).expect("migrate");
    let conn = Connection::open(dir.path().join("history.db")).expect("open");
    let columns: Vec<String> = conn
        .prepare("PRAGMA table_info(destination_state)")
        .expect("pragma")
        .query_map([], |r| r.get(1))
        .expect("rows")
        .map(|c| c.expect("name"))
        .collect();
    assert!(
        columns.contains(&"repo_version".to_string()),
        "(a) column added: {columns:?}"
    );
    let (prune, version): (i64, Option<i64>) = conn
        .query_row(
            "SELECT last_prune_at_unix, repo_version FROM destination_state WHERE destination_id = ?1",
            [dest],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("row");
    assert_eq!(prune, 1234, "(b) the other data stays");
    assert_eq!(version, None, "(c) no version yet");
    let id = history
        .repository_id(&DestinationId::parse(dest).expect("id"))
        .expect("read")
        .expect("ID kept");
    assert_eq!(id.as_str(), ID, "(b) the ID stays");
    assert_eq!(id.format_version(), None, "(c) read back without version");
}

/// AC-M6-51-1 (a): a `repo_version` that is no usable integer does not hide the stored ID.
#[test]
fn ac_m6_51_1_odd_stored_version_keeps_the_id() {
    let dir = tempfile::tempdir().expect("tempdir");
    let history = RunHistory::open(dir.path()).expect("history");
    let dest = DestinationId::parse("abcd2345").expect("id");
    let id = RepositoryId::parse(ID).expect("id");
    history.set_repository_id(&dest, &id).expect("store");
    let conn = Connection::open(dir.path().join("history.db")).expect("open");
    for odd in ["'abc'", "2.5", "0", "-3", "300"] {
        conn.execute(
            &format!("UPDATE destination_state SET repo_version = {odd}"),
            [],
        )
        .expect("odd value");
        let stored = history
            .repository_id(&dest)
            .unwrap_or_else(|e| panic!("{odd}: {e}"))
            .unwrap_or_else(|| panic!("{odd}: the ID is kept"));
        assert_eq!(stored.as_str(), ID, "(a) {odd}: ID kept");
        assert_eq!(stored.format_version(), None, "(b) {odd}: no version");
    }
}
