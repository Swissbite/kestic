// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_core::model::{ActiveRecoveryKit, KeyId, KeyOwner, PendingKeyRemoval, RecoveryKitState};

/// AC-M5-05-7 (a), (b): an `UpdateDestination` that found another repository after a passed
/// test is not «saved» but shown as another backup destination.
#[test]
fn ac_m5_05_7_refused_update_is_shown_as_other_repository() {
    assert_eq!(update_refusal(DestinationUpdateOutcome::Saved), None);
    assert_eq!(
        update_refusal(DestinationUpdateOutcome::OtherRepository),
        Some(ConnectionTestCode::OtherRepository)
    );
}

/// M6-S10: the kit page and the «Security» row count a destination without an active kit as no
/// kit, as the overview and the tray do.
#[test]
fn m6_s10_empty_kit_key_is_no_kit_on_the_kit_page() {
    let mut dest = Destination::new(
        "NAS",
        DestinationKind::Local {
            path: "/srv/repo".into(),
        },
    )
    .expect("destination");
    let pending_id = KeyId::parse("1".repeat(64)).expect("key id");
    dest.recovery_kit = Some(RecoveryKitState::pending_only(PendingKeyRemoval {
        key_id: pending_id,
        created: String::new(),
        owner: KeyOwner::new("alice", "laptop").expect("owner"),
    }));
    assert_eq!(
        kit_status_json(&dest)["has_kit"],
        serde_json::json!(false),
        "pending removal without an active key ID is no kit"
    );
    let active_id = KeyId::parse(format!("4f2a9c0b{}", "0".repeat(56))).expect("key id");
    dest.set_active_recovery_kit(
        ActiveRecoveryKit {
            key_id: active_id,
            created: None,
            owner: None,
        },
        None,
    );
    assert_eq!(
        kit_status_json(&dest)["has_kit"],
        serde_json::json!(true),
        "a recorded key ID is a kit"
    );
    assert_eq!(
        kit_status_json(&dest)["key_id"],
        serde_json::json!("4f2a9c0b…"),
        "short key ID shows the first 8 hex characters"
    );
}

/// The kit page hands the full ID of the kit it shows to `ActivateRecoveryKit` as the kit it
/// replaces, so the daemon can refuse a renewal of a kit the page never showed; without a kit
/// it hands an empty ID.
#[test]
fn kit_page_knows_the_full_id_of_the_shown_kit() {
    let mut dest = Destination::new(
        "NAS",
        DestinationKind::Local {
            path: "/srv/repo".into(),
        },
    )
    .expect("destination");
    assert_eq!(
        kit_status_json(&dest)["full_key_id"],
        serde_json::json!(""),
        "no kit: empty ID"
    );
    let full = "4f2a9c0b".repeat(8);
    dest.set_active_recovery_kit(
        ActiveRecoveryKit {
            key_id: KeyId::parse(full.clone()).expect("key id"),
            created: None,
            owner: None,
        },
        None,
    );
    assert_eq!(
        kit_status_json(&dest)["full_key_id"],
        serde_json::json!(full),
        "the full recorded ID"
    );
}

/// AC-M6-03-5 (a), (b), (c): `save_kit_file_reply` returns structured JSON for `saved`,
/// `saved_in_source` (incl. percent-encoded `%2e%2e` and `file://localhost`), and `error`
/// (unknown sources, non-local URLs, empty URLs, and existing files).
#[test]
fn ac_m6_03_5_save_kit_file_reply_outcomes() {
    let dir = kestic_test_support::tools::short_tempdir("kestic-kit-save");
    let root = dir.path().canonicalize().expect("canonical");
    let home = root.join("home");
    let usb = root.join("usb");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(&usb).expect("usb");
    let sources = vec![home.clone()];

    // Unknown daemon state refuses safely as JSON error.
    let unknown = save_kit_file_reply(&format!("file://{}/kit.txt", usb.display()), "kit", None);
    assert_eq!(unknown["status"], "error", "unknown sources -> error");
    assert!(
        !unknown["message"].as_str().unwrap_or("").is_empty(),
        "unknown sources has message"
    );

    // Non-local URLs return localized error JSON (never raw `not a local path:`).
    for remote in [
        "smb://user:pw@nas/share/kit.txt",
        "file://nas/share/kit.txt",
    ] {
        let err = save_kit_file_reply(remote, "kit", Some(&sources));
        assert_eq!(err["status"], "error", "{remote} -> error");
        let msg = err["message"].as_str().unwrap_or("");
        assert!(!msg.is_empty(), "{remote} has message");
        assert!(
            !msg.starts_with("not a local path:"),
            "{remote} must be localized, got {msg:?}"
        );
        assert!(!msg.contains("pw"), "{remote} must not leak URL password");
    }

    // Empty URLs return error JSON.
    for empty in ["", "file://"] {
        let err = save_kit_file_reply(empty, "kit", Some(&sources));
        assert_eq!(err["status"], "error", "{empty:?} -> error");
        assert!(!err["message"].as_str().unwrap_or("").is_empty());
    }

    // Outside all sources -> `saved` with empty message.
    let out_path = usb.join("kit.txt");
    let saved = save_kit_file_reply(
        &format!("file://{}", out_path.display()),
        "kit outside",
        Some(&sources),
    );
    assert_eq!(saved["status"], "saved", "(b) outside -> saved");
    assert_eq!(saved["message"], "", "(b) outside has no warning");
    assert_eq!(
        std::fs::read_to_string(&out_path).expect("read"),
        "kit outside"
    );

    // Inside source via percent-encoded `%2e%2e` -> `saved_in_source` with warning.
    let encoded_url = format!("file://{}/%2e%2e/home/kit-enc.txt", usb.display());
    let warn = save_kit_file_reply(&encoded_url, "kit enc", Some(&sources));
    assert_eq!(
        warn["status"], "saved_in_source",
        "(a) %2e%2e traversal -> saved_in_source"
    );
    assert!(
        !warn["message"].as_str().unwrap_or("").is_empty(),
        "(a) warning message present"
    );
    assert_eq!(
        std::fs::read_to_string(home.join("kit-enc.txt")).expect("read"),
        "kit enc"
    );

    // `file://localhost/...` inside source -> `saved_in_source`.
    let localhost_url = format!("file://localhost{}/kit-local.txt", home.display());
    let warn2 = save_kit_file_reply(&localhost_url, "kit local", Some(&sources));
    assert_eq!(
        warn2["status"], "saved_in_source",
        "(a) file://localhost -> saved_in_source"
    );

    // Overwriting existing file inside source -> `error`.
    let exists = save_kit_file_reply(&localhost_url, "overwrite", Some(&sources));
    assert_eq!(exists["status"], "error", "existing file -> error");
    assert_eq!(
        std::fs::read_to_string(home.join("kit-local.txt")).expect("read"),
        "kit local"
    );
}

/// Issue #388 (AC-M7-388-2): `save_kit_to_drive_reply` writes `kestic-recovery-kit.txt` to the
/// removable drive mount point, verifies read-back, suggests unmounting on success, warns when
/// inside a backup source, and rejects missing mount points or existing files.
#[test]
fn issue_388_save_kit_to_drive_reply_outcomes() {
    let dir = kestic_test_support::tools::short_tempdir("kestic-kit-drive");
    let root = dir.path().canonicalize().expect("canonical");
    let home = root.join("home");
    let usb = root.join("usb");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(&usb).expect("usb");
    let sources = vec![home.clone()];

    let missing = save_kit_to_drive_reply(
        &root.join("missing").to_string_lossy(),
        "USB-Disk",
        "kit",
        Some(&sources),
    );
    assert_eq!(missing["status"], "error", "missing mount point -> error");

    let saved = save_kit_to_drive_reply(
        &usb.to_string_lossy(),
        "USB-Disk",
        "kit usb",
        Some(&sources),
    );
    assert_eq!(saved["status"], "saved", "outside source -> saved");
    let msg = saved["message"].as_str().unwrap_or("");
    assert!(msg.contains("USB-Disk"), "message names the drive: {msg}");
    assert!(
        msg.to_lowercase().contains("eject"),
        "message suggests ejecting/unmounting: {msg}"
    );
    assert_eq!(
        std::fs::read_to_string(usb.join("kestic-recovery-kit.txt")).expect("read"),
        "kit usb"
    );

    let exists = save_kit_to_drive_reply(
        &usb.to_string_lossy(),
        "USB-Disk",
        "overwrite",
        Some(&sources),
    );
    assert_eq!(exists["status"], "error", "existing file -> error");

    let in_source = save_kit_to_drive_reply(
        &home.to_string_lossy(),
        "Home-Disk",
        "kit home",
        Some(&sources),
    );
    assert_eq!(
        in_source["status"], "saved_in_source",
        "inside source -> saved_in_source"
    );
    let warn_msg = in_source["message"].as_str().unwrap_or("");
    assert!(
        warn_msg.contains("Home-Disk") && warn_msg.to_lowercase().contains("eject"),
        "in-source warning names the drive and suggests ejecting: {warn_msg}"
    );

    let space_usb = root.join("usb ");
    std::fs::create_dir_all(&space_usb).expect("space usb");
    let space_saved = save_kit_to_drive_reply(
        &space_usb.to_string_lossy(),
        "USB ",
        "kit space",
        Some(&sources),
    );
    assert_eq!(
        space_saved["status"], "saved",
        "mount point ending with space must not be trimmed"
    );
    assert!(
        space_usb.join("kestic-recovery-kit.txt").exists(),
        "kit written to mount point ending with space"
    );

    let empty_kit =
        save_kit_to_drive_reply(&space_usb.to_string_lossy(), "USB", "   ", Some(&sources));
    assert_eq!(empty_kit["status"], "error", "empty kit text -> error");
}

/// Issue #784 (2c): `recovery_kit_last_tested_at_unix` formats in the local timezone rather than
/// UTC (2026-12-06T23:30:00Z is 2026-12-07 in `Europe/Zurich`, not 2026-12-06).
#[test]
fn issue_784_recovery_kit_last_tested_uses_local_timezone() {
    const CHILD: &str = "KESTIC_TEST_KIT_LAST_TESTED_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let exe = std::env::current_exe().expect("test binary");
        let output = std::process::Command::new(exe)
            .args([
                "--exact",
                "backend::destinations::tests::issue_784_recovery_kit_last_tested_uses_local_timezone",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD, "1")
            .env("LC_ALL", "de_CH.UTF-8")
            .env("LANGUAGE", "en")
            .env("TZ", "Europe/Zurich")
            .output()
            .expect("child test");
        assert!(
            output.status.success(),
            "child test failed:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    assert_eq!(format_last_tested_date(None), "", "untested -> empty");
    let ts_utc_late = time::macros::datetime!(2026-12-06 23:30:00 UTC).unix_timestamp();
    assert_eq!(
        format_last_tested_date(Some(ts_utc_late)),
        "07.12.26",
        "23:30 UTC must render as local 07.12.26 in Europe/Zurich (+01:00), not UTC 06.12.26"
    );
}
