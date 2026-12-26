// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Integration tests for #706: USB plug-in backup (1/3) — removable destination identity,
//! `Schedule::OnConnect`, cooldown, calm offline drives, unplugged reminders, mountpoint shifts,
//! UUID mismatch refusal, preconditions, cancel disarming, and daemon restart (`AC-M9-706-1` …
//! `AC-M9-706-6`).

use crate::common;

use common::fakes::{FakeLogindHandle, FakeUDisks2Filesystem, FakeUDisks2Handle};
use common::m3::{
    M3Rig, StdFakes, backup_summary, daemon_paths, latest_variant, settle, wait_for_notifications,
    wait_for_state, write_incompressible_dataset,
};
use common::run_isolated_test;
use kestic_core::clock::Clock;
use kestic_core::config::parse_config_str;
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, RunStatus, Schedule, Source,
    TimeOfDay,
};
use kestic_core::schedule::scheduler::PauseDuration;
use kestic_daemon::dbus_api::{BackendSecrets, DaemonStateDto, DestinationSummaryDto};
use kestic_i18n::codes::{DestinationUpdateOutcome, PendingReasonCode};
use kestic_test_support::password::strong_password;
use std::fs;
use std::path::Path;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const T0: OffsetDateTime = datetime!(2026-12-01 12:00:00 UTC);

fn usb_fs(device: &str, uuid: &str, label: &str, mount_point: &Path) -> FakeUDisks2Filesystem {
    FakeUDisks2Filesystem {
        device_name: device.to_string(),
        label: label.to_string(),
        uuid: uuid.to_string(),
        mount_points: vec![mount_point.to_string_lossy().into_owned()],
        drive_name: format!("drive_{device}"),
        size_bytes: 128 * 1024 * 1024 * 1024,
        removable: true,
        connection_bus: "usb".to_string(),
    }
}

fn dest_summary<'a>(state: &'a DaemonStateDto, id: &DestinationId) -> &'a DestinationSummaryDto {
    state
        .destinations
        .iter()
        .find(|d| &d.destination.id == id)
        .unwrap_or_else(|| panic!("destination {id} missing from state"))
}

fn unmount_and_wait(
    rig: &M3Rig,
    udisks: &FakeUDisks2Handle,
    device: &str,
    dest_id: &DestinationId,
    label: &str,
) {
    udisks.unmount_filesystem(device);
    wait_for_state(&rig.daemon.client, Duration::from_secs(10), label, |s| {
        !dest_summary(s, dest_id).availability.reachable
    });
}

fn finished_runs_for(rig: &M3Rig, backup_id: &BackupId) -> usize {
    rig.daemon
        .client
        .get_state()
        .expect("GetState")
        .recent_runs
        .iter()
        .filter(|r| r.backup_id() == Some(backup_id))
        .filter(|r| !matches!(r.status(), RunStatus::Pending | RunStatus::Running))
        .count()
}

fn add_usb_destination(rig: &M3Rig, name: &str, repo_path: &Path) -> DestinationId {
    fs::create_dir_all(repo_path).expect("mkdir repo");
    let pw = strong_password();
    let dest = Destination::new(
        name,
        DestinationKind::Local {
            path: repo_path.to_path_buf(),
        },
    )
    .expect("valid dest");
    let id = rig
        .daemon
        .client
        .add_destination(&dest, "init", &pw, &BackendSecrets::default())
        .expect("AddDestination");
    DestinationId::parse(id).expect("dest id")
}

fn add_backup_for(
    rig: &M3Rig,
    name: &str,
    src_dir: &Path,
    dest_id: &DestinationId,
    schedule: Schedule,
    unplugged_reminder_days: Option<u32>,
) -> BackupId {
    fs::create_dir_all(src_dir).expect("mkdir src");
    fs::write(src_dir.join("data.txt"), b"hello usb").expect("write data");
    let mut backup =
        Backup::new(name, Source::folder(src_dir), dest_id.clone()).expect("valid backup");
    backup.schedule = schedule;
    backup.unplugged_reminder_days = unplugged_reminder_days;
    let id = rig.daemon.client.add_backup(&backup).expect("AddBackup");
    BackupId::parse(id).expect("backup id")
}

/// AC-M9-706-1 (a): `AddDestination` on a mounted UDisks2 removable drive persists `is_removable`,
/// `fs_uuid`, `drive_label`, and `mount_relative_path` without bumping `config_version`, records
/// `last_connected_at_unix`, and clears removable metadata when edited to a non-removable path.
#[test]
fn ac_m9_706_1_persists_removable_metadata_and_clears_on_edit() {
    run_isolated_test(
        "ac_m9_706_1_persists_removable_metadata_and_clears_on_edit",
        "KESTIC_M9_706_1_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S706A", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("Drive");
            let repo_dir = mount_dir.join("kestic-repo");
            let fixed_dir = root.join(&rig.sub).join("fixed-repo");
            fs::create_dir_all(&fixed_dir).expect("mkdir fixed");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-usb-706", "BackupUSB", &mount_dir));

            let dest_id = add_usb_destination(&rig, "UsbDest", &repo_dir);
            let state = rig.daemon.client.get_state().expect("GetState");
            let summary = dest_summary(&state, &dest_id);
            assert!(
                summary.destination.is_removable,
                "(a) is_removable persisted"
            );
            assert_eq!(
                summary.destination.fs_uuid.as_deref(),
                Some("uuid-usb-706"),
                "(a) fs_uuid persisted"
            );
            assert_eq!(
                summary.destination.drive_label.as_deref(),
                Some("BackupUSB"),
                "(a) drive_label persisted"
            );
            assert_eq!(
                summary.destination.mount_relative_path.as_deref(),
                Some(Path::new("kestic-repo")),
                "(a) mount_relative_path persisted"
            );
            assert_eq!(
                summary.last_connected_at_unix,
                Some(T0.unix_timestamp()),
                "(a) last_connected_at_unix initialized"
            );

            let (cfg_path, _) = daemon_paths(root, &rig.sub);
            let cfg_text = fs::read_to_string(&cfg_path).expect("read config");
            let cfg = parse_config_str(&cfg_text).expect("parse config");
            assert_eq!(cfg.config_version, 4, "(a) config_version stays 4");
            let cfg_dest = &cfg.destinations[0];
            assert!(
                cfg_dest.is_removable,
                "(a) config.toml persists is_removable"
            );
            assert_eq!(
                cfg_dest.fs_uuid.as_deref(),
                Some("uuid-usb-706"),
                "(a) config.toml persists fs_uuid"
            );
            assert_eq!(
                cfg_dest.drive_label.as_deref(),
                Some("BackupUSB"),
                "(a) config.toml persists drive_label"
            );
            assert_eq!(
                cfg_dest.mount_relative_path.as_deref(),
                Some(Path::new("kestic-repo")),
                "(a) config.toml persists mount_relative_path"
            );

            // Editing to a non-removable path clears removable metadata.
            fs::remove_dir_all(&fixed_dir).expect("rm empty fixed");
            fs::rename(&repo_dir, &fixed_dir).expect("move repo to fixed path");
            let edited_dest = Destination::with_id(
                dest_id.clone(),
                "FixedDest",
                DestinationKind::Local { path: fixed_dir },
            )
            .expect("valid edited dest");
            let update_res = rig
                .daemon
                .client
                .update_destination(
                    &edited_dest,
                    "connect",
                    "",
                    &BackendSecrets::default(),
                    false,
                    &summary.revision,
                )
                .expect("UpdateDestination");
            assert_eq!(
                update_res.outcome,
                DestinationUpdateOutcome::Saved,
                "(a) edit to non-removable path saved"
            );
            let state_after = rig.daemon.client.get_state().expect("GetState after edit");
            let edited = dest_summary(&state_after, &dest_id);
            assert!(!edited.destination.is_removable, "(a) is_removable cleared");
            assert_eq!(edited.destination.fs_uuid, None, "(a) fs_uuid cleared");
            assert_eq!(
                edited.destination.drive_label, None,
                "(a) drive_label cleared"
            );
            assert_eq!(
                edited.destination.mount_relative_path, None,
                "(a) mount_relative_path cleared"
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-1 (a): changing a removable destination's local path while UDisks2 is unavailable
/// clears the previous removable metadata instead of carrying the old `fs_uuid` and
/// `mount_relative_path` onto the new path (which would silently revert it when UDisks2 returns).
#[test]
fn ac_m9_706_1_path_change_without_udisks2_clears_metadata() {
    run_isolated_test(
        "ac_m9_706_1_path_change_without_udisks2_clears_metadata",
        "KESTIC_M9_706_1_OFFLINE_EDIT_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S706H", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("Drive");
            let old_repo = mount_dir.join("old");
            let new_repo = mount_dir.join("new");
            udisks.add_filesystem(usb_fs("sdi1", "uuid-edit-offline-1", "Drive", &mount_dir));

            let dest_id = add_usb_destination(&rig, "OfflineEditUsb", &old_repo);
            let before = rig.daemon.client.get_state().expect("GetState before");
            let before_dest = dest_summary(&before, &dest_id);
            assert_eq!(
                before_dest.destination.fs_uuid.as_deref(),
                Some("uuid-edit-offline-1")
            );
            assert_eq!(
                before_dest.destination.mount_relative_path.as_deref(),
                Some(Path::new("old"))
            );

            // Stop UDisks2 before changing the local path.
            drop(udisks);
            fs::rename(&old_repo, &new_repo).expect("move repo to new path");
            let edited_dest = Destination::with_id(
                dest_id.clone(),
                "OfflineEditUsb",
                DestinationKind::Local {
                    path: new_repo.clone(),
                },
            )
            .expect("valid edited dest");
            let update_res = rig
                .daemon
                .client
                .update_destination(
                    &edited_dest,
                    "connect",
                    "",
                    &BackendSecrets::default(),
                    false,
                    &before_dest.revision,
                )
                .expect("UpdateDestination");
            assert_eq!(
                update_res.outcome,
                DestinationUpdateOutcome::Saved,
                "(a) path edit saved while UDisks2 unavailable"
            );

            let after_edit = rig.daemon.client.get_state().expect("GetState after edit");
            let edited = dest_summary(&after_edit, &dest_id);
            assert!(
                !edited.destination.is_removable,
                "(a) is_removable cleared on path change when UDisks2 unavailable"
            );
            assert_eq!(edited.destination.fs_uuid, None, "(a) fs_uuid cleared");
            assert_eq!(
                edited.destination.mount_relative_path, None,
                "(a) mount_relative_path cleared"
            );

            // Restart UDisks2 and emit mount signal: saved path must NOT revert to /old.
            let udisks2 = FakeUDisks2Handle::start();
            udisks2.add_filesystem(usb_fs("sdi1", "uuid-edit-offline-1", "Drive", &mount_dir));
            udisks2.emit_mount_added("sdi1", "uuid-edit-offline-1", &mount_dir.to_string_lossy());
            settle();
            let after_remount = rig.daemon.client.get_state().expect("GetState remount");
            assert_eq!(
                dest_summary(&after_remount, &dest_id).destination.kind,
                DestinationKind::Local { path: new_repo },
                "(a) path did not revert to /old when UDisks2 returned"
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-3 (a), (b), (c): disconnected removable destination stays calm (`has_problem=false`,
/// `destinations_have_attention=false`, `is_overdue=false`, no `BackupOverdue` notification),
/// persists `last_connected_at_unix`, and sends a calm reminder after 14 days at most once per
/// 7 days via `Clock`.
#[test]
fn ac_m9_706_3_calm_offline_drive_and_14d_7d_unplugged_reminder() {
    run_isolated_test(
        "ac_m9_706_3_calm_offline_drive_and_14d_7d_unplugged_reminder",
        "KESTIC_M9_706_3_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S706C", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("Vault");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdc1", "uuid-calm-1", "Vault", &mount_dir));

            let dest_id = add_usb_destination(&rig, "Vault", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "DailyVault",
                &src_dir,
                &dest_id,
                Schedule::Daily {
                    time: TimeOfDay::NOON,
                },
                None,
            );

            // Unmount drive.
            udisks.unmount_filesystem("sdc1");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "unplugged",
                |s| !dest_summary(s, &dest_id).availability.reachable,
            );

            // Advance 5 days (misses multiple daily slots, below 14d reminder threshold).
            rig.clock.set(T0 + time::Duration::days(5));
            settle();
            let state_5d = rig.daemon.client.get_state().expect("GetState 5d");
            let d5 = dest_summary(&state_5d, &dest_id);
            let b5 = backup_summary(&state_5d, &backup_id);
            assert!(
                !d5.has_problem,
                "(a) disconnected removable drive stays calm"
            );
            assert!(
                !state_5d.overall.destinations_have_attention,
                "(a) no attention badge for disconnected removable drive"
            );
            assert!(
                !b5.is_overdue,
                "(a) never marked red overdue while unplugged"
            );
            assert_eq!(
                d5.last_connected_at_unix,
                Some(T0.unix_timestamp()),
                "(b) persisted"
            );
            assert_eq!(
                fakes.notif.snapshot().len(),
                0,
                "(a) no overdue/reminder notification at 5d: {:?}",
                fakes.notif.snapshot()
            );

            // Advance to 14 days: sends first transient unplugged reminder.
            rig.clock.set(T0 + time::Duration::days(14));
            wait_for_notifications(&fakes.notif, "BackupOverdue", 1, Duration::from_secs(10));
            let n1 = fakes.notif.snapshot();
            assert!(
                n1[0].summary.contains("Drive not connected"),
                "(c) reminder summary: {}",
                n1[0].summary
            );
            assert_ne!(
                n1[0].resident,
                Some(true),
                "(c) unplugged reminder must be transient, not resident"
            );

            // Restart daemon at +14d: last_unplugged_reminded_at_unix must survive restart.
            let sub = rig.sub.clone();
            let bus_name = rig.daemon.bus_name.clone();
            let restart_at = rig.clock.now_utc();
            rig.daemon.stop();
            let restarted = M3Rig::start_on(
                root,
                &latest_variant(),
                &sub,
                &bus_name,
                restart_at,
                |opts| {
                    opts.set_restic_provider = false;
                },
            );

            // Advance to 20 days (+6d): still suppressed after restart.
            restarted.clock.set(T0 + time::Duration::days(20));
            settle();
            assert_eq!(
                fakes.notif.snapshot().len(),
                1,
                "(c) suppressed within 7d across daemon restart"
            );

            // Advance to 21 days (+7d): repeats once.
            restarted.clock.set(T0 + time::Duration::days(21));
            wait_for_notifications(&fakes.notif, "BackupOverdue", 2, Duration::from_secs(10));
            assert_eq!(fakes.notif.snapshot().len(), 2, "(c) repeated after 7d");

            restarted.daemon.stop();
        },
    );
}

/// AC-M9-706-4 (a), (b): `OnConnect` triggers strictly on `disconnected -> connected` transitions
/// without double-triggering on signal bursts, respects `min_interval_hours` cooldown, follows
/// shifted mountpoints (`/Drive` -> `/Drive1`), and refuses UUID mismatches with `has_problem=true`.
#[test]
fn ac_m9_706_4_trigger_cooldown_shift_and_uuid_mismatch() {
    run_isolated_test(
        "ac_m9_706_4_trigger_cooldown_shift_and_uuid_mismatch",
        "KESTIC_M9_706_4_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S706D", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("Drive");
            let shifted_dir = root.join(&rig.sub).join("media").join("Drive1");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdd1", "uuid-shift-1", "Drive", &mount_dir));

            let dest_id = add_usb_destination(&rig, "ShiftUsb", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "OnPlug",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 24,
                },
                None,
            );

            // Already mounted during setup: must NOT trigger immediately.
            settle();
            assert_eq!(
                finished_runs_for(&rig, &backup_id),
                0,
                "no trigger while already mounted"
            );

            // Unmount -> remount with signal burst: triggers exactly once.
            unmount_and_wait(&rig, &udisks, "sdd1", &dest_id, "unmounted");

            udisks.mount_filesystem(usb_fs("sdd1", "uuid-shift-1", "Drive", &mount_dir));
            udisks.emit_mount_burst("sdd1", "uuid-shift-1", &mount_dir.to_string_lossy(), 4);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "first run ok",
                |s| {
                    backup_summary(s, &backup_id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                },
            );
            settle();
            assert_eq!(
                finished_runs_for(&rig, &backup_id),
                1,
                "(a) burst triggers exactly one run"
            );

            // Unmount -> remount within cooldown (1h later): must NOT run.
            rig.clock.set(T0 + time::Duration::hours(1));
            unmount_and_wait(&rig, &udisks, "sdd1", &dest_id, "unmounted 2");
            udisks.mount_filesystem(usb_fs("sdd1", "uuid-shift-1", "Drive", &mount_dir));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "remounted 2",
                |s| dest_summary(s, &dest_id).availability.reachable,
            );
            settle();
            assert_eq!(
                finished_runs_for(&rig, &backup_id),
                1,
                "(b) cooldown suppresses immediate re-run"
            );

            // Move repo to shifted mountpoint /Drive1, advance past cooldown, remount: follows shift.
            rig.clock.set(T0 + time::Duration::hours(25));
            unmount_and_wait(&rig, &udisks, "sdd1", &dest_id, "unmounted 3");
            fs::rename(&mount_dir, &shifted_dir).expect("shift mountpoint dir");
            udisks.mount_filesystem(usb_fs("sdd1", "uuid-shift-1", "Drive", &shifted_dir));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "shifted run ok",
                |s| {
                    s.recent_runs
                        .iter()
                        .filter(|r| {
                            r.backup_id() == Some(&backup_id) && r.status() == RunStatus::Ok
                        })
                        .count()
                        >= 2
                },
            );
            let shifted_state = rig.daemon.client.get_state().expect("GetState shifted");
            let shifted_dest = dest_summary(&shifted_state, &dest_id);
            assert_eq!(
                shifted_dest.destination.kind,
                DestinationKind::Local {
                    path: shifted_dir.join("repo"),
                },
                "(a) persisted path followed shifted mountpoint"
            );

            // Mount a different UUID at the current mountpoint past cooldown: refuses & alerts.
            rig.clock.set(T0 + time::Duration::hours(50));
            unmount_and_wait(&rig, &udisks, "sdd1", &dest_id, "unmounted 4");
            udisks.mount_filesystem(usb_fs(
                "sde1",
                "uuid-replaced-999",
                "WrongDrive",
                &shifted_dir,
            ));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "uuid mismatch",
                |s| dest_summary(s, &dest_id).has_problem,
            );
            let mismatch_state = rig.daemon.client.get_state().expect("GetState mismatch");
            assert!(
                mismatch_state.overall.destinations_have_attention,
                "(b) mismatch raises destinations_have_attention"
            );
            assert_eq!(
                finished_runs_for(&rig, &backup_id),
                2,
                "(b) UUID mismatch does not back up"
            );
            wait_for_notifications(&fakes.notif, "BackupFailed", 1, Duration::from_secs(10));
            assert!(
                fakes
                    .notif
                    .snapshot()
                    .iter()
                    .any(|n| n.summary.contains("Different drive connected")),
                "(b) mismatch notification sent: {:?}",
                fakes.notif.snapshot()
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-5 (a), (c): unmet precondition keeps armed `OnConnect` `Pending` while connected and
/// clears on unmount; starts when condition clears; restart preserves `last_connected_at_unix`
/// without spuriously arming an already-mounted drive.
#[test]
fn ac_m9_706_5_preconditions_unmount_clears_pending_and_restart() {
    run_isolated_test(
        "ac_m9_706_5_preconditions_unmount_clears_pending_and_restart",
        "KESTIC_M9_706_5_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            fakes.upower.set_on_battery(true, 55.0);
            let variant = latest_variant();
            let rig = M3Rig::start(root, &variant, "M9S706E", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("BattUsb");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdf1", "uuid-batt-1", "BattUsb", &mount_dir));

            let dest_id = add_usb_destination(&rig, "BattUsb", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "BattPlug",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 24,
                },
                None,
            );

            // Unmount -> remount while on battery: stays Pending(on_battery).
            udisks.unmount_filesystem("sdf1");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "unmounted",
                |s| !dest_summary(s, &dest_id).availability.reachable,
            );
            udisks.mount_filesystem(usb_fs("sdf1", "uuid-batt-1", "BattUsb", &mount_dir));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "pending battery",
                |s| {
                    backup_summary(s, &backup_id).pending_primary_code
                        == Some(PendingReasonCode::OnBattery)
                },
            );

            // Unmount clears pending.
            udisks.unmount_filesystem("sdf1");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "pending cleared",
                |s| backup_summary(s, &backup_id).pending_primary_code.is_none(),
            );

            // Remount on battery -> switch to AC -> starts and finishes Ok.
            udisks.mount_filesystem(usb_fs("sdf1", "uuid-batt-1", "BattUsb", &mount_dir));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "pending battery 2",
                |s| {
                    backup_summary(s, &backup_id).pending_primary_code
                        == Some(PendingReasonCode::OnBattery)
                },
            );
            fakes.upower.set_on_battery(false, 100.0);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "runs on AC",
                |s| {
                    backup_summary(s, &backup_id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                },
            );

            let saved_last_connected =
                dest_summary(&rig.daemon.client.get_state().expect("GetState"), &dest_id)
                    .last_connected_at_unix;
            assert!(saved_last_connected.is_some());
            let sub = rig.sub.clone();
            let bus_name = rig.daemon.bus_name.clone();
            let clock = rig.clock.clone();
            rig.daemon.stop();

            // Restart with drive still mounted: preserves last_connected_at_unix, does NOT arm.
            let restarted =
                M3Rig::start_on(root, &variant, &sub, &bus_name, clock.now_utc(), |opts| {
                    opts.set_restic_provider = false;
                });
            let r_state = restarted
                .daemon
                .client
                .get_state()
                .expect("GetState restarted");
            assert_eq!(
                dest_summary(&r_state, &dest_id).last_connected_at_unix,
                saved_last_connected,
                "(c) last_connected_at_unix preserved across restart"
            );
            settle();
            assert_eq!(
                finished_runs_for(&restarted, &backup_id),
                1,
                "(c) restart does not spuriously arm already-mounted drive"
            );

            restarted.daemon.stop();
        },
    );
}

/// AC-M9-706-5 (b): cancelling an armed `OnConnect` backup run disarms the current mount session
/// so it does not restart on the next scheduler tick until unmount -> remount.
#[test]
fn ac_m9_706_5_cancel_disarms_until_remount() {
    run_isolated_test(
        "ac_m9_706_5_cancel_disarms_until_remount",
        "KESTIC_M9_706_5_CANCEL_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S706F", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("CancelUsb");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("large-src");
            udisks.add_filesystem(usb_fs("sdg1", "uuid-cancel-1", "CancelUsb", &mount_dir));
            write_incompressible_dataset(&src_dir, 96, 4 * 1024 * 1024);

            let dest_id = add_usb_destination(&rig, "CancelUsb", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "CancelPlug",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 24,
                },
                None,
            );

            // Unmount -> remount to arm and start.
            udisks.unmount_filesystem("sdg1");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "unmounted",
                |s| !dest_summary(s, &dest_id).availability.reachable,
            );
            udisks.mount_filesystem(usb_fs("sdg1", "uuid-cancel-1", "CancelUsb", &mount_dir));

            // Wait for run to become active and cancel it.
            let run_id = wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "active run started",
                |s| backup_summary(s, &backup_id).active_run.is_some(),
            );
            let active_id = backup_summary(&run_id, &backup_id)
                .active_run
                .as_ref()
                .expect("active run")
                .id()
                .as_str()
                .to_string();
            rig.daemon.client.cancel_run(&active_id).expect("CancelRun");

            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "cancelled",
                |s| {
                    backup_summary(s, &backup_id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Cancelled)
                },
            );

            // Must stay disarmed on subsequent scheduler ticks while still mounted.
            settle();
            assert_eq!(
                finished_runs_for(&rig, &backup_id),
                1,
                "(b) cancelled OnConnect backup does not restart on the same mount session"
            );

            // Unmount -> remount starts a new mount session and triggers again (cooldown still
            // elapsed because the previous run was cancelled, not successful).
            udisks.unmount_filesystem("sdg1");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "unmounted after cancel",
                |s| !dest_summary(s, &dest_id).availability.reachable,
            );
            udisks.mount_filesystem(usb_fs("sdg1", "uuid-cancel-1", "CancelUsb", &mount_dir));
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "re-armed after remount",
                |s| {
                    backup_summary(s, &backup_id).active_run.is_some()
                        || finished_runs_for(&rig, &backup_id) >= 2
                },
            );
            let remount_state = rig.daemon.client.get_state().expect("GetState remount");
            if let Some(active) = backup_summary(&remount_state, &backup_id)
                .active_run
                .as_ref()
            {
                rig.daemon
                    .client
                    .cancel_run(active.id().as_str())
                    .expect("CancelRun remount");
            }
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "remount run finished",
                |s| {
                    s.recent_runs
                        .iter()
                        .filter(|r| {
                            r.backup_id() == Some(&backup_id)
                                && !matches!(r.status(), RunStatus::Pending | RunStatus::Running)
                        })
                        .count()
                        >= 2
                },
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-5 (c): restarting while a removable drive is unplugged keeps it calm and
/// un-armed; global pause suppresses arming on reconnect; after resume, unmount -> remount arms
/// and completes `Ok`.
#[test]
fn ac_m9_706_5_restart_while_unplugged_arms_on_first_plugin_and_pause_suppresses() {
    run_isolated_test(
        "ac_m9_706_5_restart_while_unplugged_arms_on_first_plugin_and_pause_suppresses",
        "KESTIC_M9_706_5_UNPLUGGED_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let rig = M3Rig::start(root, &variant, "M9S706G", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("UnplugUsb");
            let repo_dir = mount_dir.join("repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdh1", "uuid-unplug-1", "UnplugUsb", &mount_dir));

            let dest_id = add_usb_destination(&rig, "UnplugUsb", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "UnplugPlug",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 24,
                },
                None,
            );

            unmount_and_wait(&rig, &udisks, "sdh1", &dest_id, "unmounted before restart");
            let sub = rig.sub.clone();
            let bus_name = rig.daemon.bus_name.clone();
            let restart_at = rig.clock.now_utc();
            rig.daemon.stop();

            // Restart while drive is unplugged.
            let restarted = M3Rig::start_on(root, &variant, &sub, &bus_name, restart_at, |opts| {
                opts.set_restic_provider = false;
            });
            let initial = restarted.daemon.client.get_state().expect("GetState");
            assert!(
                !dest_summary(&initial, &dest_id).availability.reachable,
                "(c) unplugged drive remains disconnected after restart"
            );
            assert!(
                !dest_summary(&initial, &dest_id).has_problem,
                "(c) unplugged drive stays calm after restart"
            );

            // Pause globally: plugging in must NOT arm or run.
            restarted
                .daemon
                .client
                .pause_global(&PauseDuration::Indefinite)
                .expect("PauseGlobal");
            udisks.mount_filesystem(usb_fs("sdh1", "uuid-unplug-1", "UnplugUsb", &mount_dir));
            wait_for_state(
                &restarted.daemon.client,
                Duration::from_secs(10),
                "reconnected while paused",
                |s| dest_summary(s, &dest_id).availability.reachable,
            );
            settle();
            assert_eq!(
                finished_runs_for(&restarted, &backup_id),
                0,
                "(c) global pause suppresses OnConnect run on reconnect"
            );

            // Resume -> unmount -> remount arms and completes Ok.
            restarted
                .daemon
                .client
                .resume_global()
                .expect("ResumeGlobal");
            unmount_and_wait(
                &restarted,
                &udisks,
                "sdh1",
                &dest_id,
                "unmounted after resume",
            );
            udisks.mount_filesystem(usb_fs("sdh1", "uuid-unplug-1", "UnplugUsb", &mount_dir));
            wait_for_state(
                &restarted.daemon.client,
                Duration::from_secs(30),
                "first plugin after resume runs ok",
                |s| {
                    backup_summary(s, &backup_id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                },
            );

            restarted.daemon.stop();
        },
    );
}

fn wait_for_run_terminal(
    client: &kestic_daemon::dbus_api::KesticClient,
    run_id: &str,
    label: &str,
) -> kestic_daemon::dbus_api::RunDetailDto {
    kestic_test_support::wait::try_poll_every(
        Duration::from_secs(30),
        Duration::from_millis(50),
        || {
            client.get_run_detail(run_id).ok().filter(|detail| {
                !matches!(detail.run.status(), RunStatus::Pending | RunStatus::Running)
            })
        },
    )
    .unwrap_or_else(|| panic!("timed out waiting for run {run_id}: {label}"))
}

fn start_and_wait_restore(
    client: &kestic_daemon::dbus_api::KesticClient,
    dest_id: &DestinationId,
    snap_id: &str,
    selection_path: &Path,
    target_dir: &Path,
    label: &str,
) -> kestic_daemon::dbus_api::RunDetailDto {
    fs::create_dir_all(target_dir).expect("mkdir restore target");
    let req = kestic_daemon::dbus_api::RestoreRequest {
        destination_id: dest_id.to_string(),
        snapshot_id: snap_id.to_string(),
        selection: vec![selection_path.to_string_lossy().into_owned()],
        target: kestic_core::restore::RestoreTarget::NewFolder {
            dir: target_dir.to_string_lossy().into_owned(),
        },
        overwrite: kestic_i18n::codes::RestoreOverwrite::Never,
        preview_id: None,
    };
    let run_id = client.start_restore(&req).expect("StartRestore");
    wait_for_run_terminal(client, &run_id, label)
}

fn assert_restore_unreachable_no_restic(
    detail: &kestic_daemon::dbus_api::RunDetailDto,
    label: &str,
) {
    assert_eq!(detail.run.status(), RunStatus::Error, "{label}");
    assert_eq!(
        detail.run.error_kind(),
        Some(kestic_i18n::codes::ErrorKind::DestinationUnreachable),
        "{label}"
    );
    assert!(
        detail.run.commands().is_empty(),
        "restic must not run ({label}): {:?}",
        detail.run.commands()
    );
}

fn meta_run_ids(state: &DaemonStateDto) -> std::collections::HashSet<kestic_core::model::RunId> {
    state
        .recent_runs
        .iter()
        .filter(|r| matches!(r.kind(), kestic_core::model::RunKind::Meta { .. }))
        .map(|r| r.id().clone())
        .collect()
}

fn wait_for_new_meta_run(
    client: &kestic_daemon::dbus_api::KesticClient,
    before_ids: &std::collections::HashSet<kestic_core::model::RunId>,
    label: &str,
) -> (DaemonStateDto, kestic_core::model::Run) {
    let st = wait_for_state(client, Duration::from_secs(30), label, |s| {
        let new_metas: Vec<_> = s
            .recent_runs
            .iter()
            .filter(|r| {
                matches!(r.kind(), kestic_core::model::RunKind::Meta { .. })
                    && !before_ids.contains(r.id())
            })
            .collect();
        !new_metas.is_empty()
            && new_metas
                .iter()
                .all(|r| !matches!(r.status(), RunStatus::Pending | RunStatus::Running))
    });
    let run = st
        .recent_runs
        .iter()
        .find(|r| {
            matches!(r.kind(), kestic_core::model::RunKind::Meta { .. })
                && !before_ids.contains(r.id())
        })
        .cloned()
        .expect("new meta run");
    (st, run)
}

/// AC-M9-706-3: `restore_worker` probes the removable destination directly, follows shifted
/// mountpoints (and updates `RestoreContext::repositories` so restoring into the shifted live repo
/// is refused), and aborts without running `restic` on UUID mismatch or disconnect.
#[test]
fn ac_m9_706_3_restore_follows_shifted_mountpoint_and_refuses_uuid_mismatch() {
    run_isolated_test(
        "ac_m9_706_3_restore_follows_shifted_mountpoint_and_refuses_uuid_mismatch",
        "KESTIC_M9_706_3_RESTORE_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S706R", T0, |o| {
                o.enable_monitors = false;
            });

            let mount_dir = root.join(&rig.sub).join("media").join("RestoreUsb");
            let shifted_dir = root.join(&rig.sub).join("media").join("RestoreUsb1");
            let src_dir = root.join(&rig.sub).join("src");
            let sel = src_dir.join("data.txt");
            udisks.add_filesystem(usb_fs("sdi1", "uuid-restore-1", "RestoreUsb", &mount_dir));

            let dest_id = add_usb_destination(&rig, "RestoreUsb", &mount_dir.join("repo"));
            let backup_id = add_backup_for(
                &rig,
                "RestoreBk",
                &src_dir,
                &dest_id,
                Schedule::ManualOnly,
                None,
            );
            rig.daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("StartBackup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "initial backup ok",
                |s| {
                    backup_summary(s, &backup_id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                },
            );
            let snap_id = rig
                .daemon
                .client
                .list_backup_snapshots(backup_id.as_str())
                .expect("list snapshots")
                .current_snapshots[0]
                .id
                .clone();

            // (a) Shift mountpoint while system monitors are off so config retains the old path.
            fs::rename(&mount_dir, &shifted_dir).expect("rename to shifted dir");
            udisks.unmount_filesystem("sdi1");
            udisks.mount_filesystem(usb_fs("sdi1", "uuid-restore-1", "RestoreUsb", &shifted_dir));

            // (a1) Before any shifted run updates config.toml, a direct StartRestore into a new
            // folder inside the shifted live repo must be refused by `restore_worker` via
            // `replace_repository_path` (zero restic calls, created folder cleaned up).
            let into_repo_dir = shifted_dir.join("repo").join("restore-into-shifted-repo");
            let into_repo_req = kestic_daemon::dbus_api::RestoreRequest {
                destination_id: dest_id.to_string(),
                snapshot_id: snap_id.clone(),
                selection: vec![sel.to_string_lossy().into_owned()],
                target: kestic_core::restore::RestoreTarget::NewFolder {
                    dir: into_repo_dir.to_string_lossy().into_owned(),
                },
                overwrite: kestic_i18n::codes::RestoreOverwrite::Never,
                preview_id: None,
            };
            let into_repo_run = rig
                .daemon
                .client
                .start_restore(&into_repo_req)
                .expect("StartRestore into shifted live repo");
            let detail_into_repo = wait_for_run_terminal(
                &rig.daemon.client,
                &into_repo_run,
                "restore into shifted live repo",
            );
            assert_eq!(detail_into_repo.run.status(), RunStatus::Error);
            assert_eq!(
                detail_into_repo.run.error_kind(),
                Some(kestic_i18n::codes::ErrorKind::InvalidTarget)
            );
            assert!(
                detail_into_repo.run.commands().is_empty(),
                "restic must not run when targeting shifted live repo: {:?}",
                detail_into_repo.run.commands()
            );
            assert!(
                !into_repo_dir.exists(),
                "empty folder created inside shifted live repo must be cleaned up"
            );

            // (a2) Restore into a separate temp folder succeeds on the shifted mountpoint.
            let target_ok = root.join(&rig.sub).join("restore-out");
            let detail_ok = start_and_wait_restore(
                &rig.daemon.client,
                &dest_id,
                &snap_id,
                &sel,
                &target_ok,
                "shifted restore",
            );
            assert_eq!(detail_ok.run.status(), RunStatus::Ok);
            assert_eq!(
                fs::read_to_string(target_ok.join("data.txt")).expect("read restored file"),
                "hello usb"
            );

            // (b) Replace with foreign UUID decoy at shifted mountpoint: abort before restic.
            let decoy_sentinel = shifted_dir.join("foreign-sentinel.txt");
            fs::write(&decoy_sentinel, b"untouched").expect("write sentinel");
            udisks.unmount_filesystem("sdi1");
            udisks.mount_filesystem(usb_fs(
                "sdj1",
                "uuid-foreign-restore",
                "ForeignUsb",
                &shifted_dir,
            ));
            let detail_mm = start_and_wait_restore(
                &rig.daemon.client,
                &dest_id,
                &snap_id,
                &sel,
                &root.join(&rig.sub).join("restore-mismatch"),
                "uuid mismatch restore",
            );
            assert_restore_unreachable_no_restic(&detail_mm, "uuid mismatch");
            assert_eq!(
                fs::read_to_string(&decoy_sentinel).expect("read sentinel"),
                "untouched"
            );
            let mm_state = rig.daemon.client.get_state().expect("GetState mismatch");
            assert!(dest_summary(&mm_state, &dest_id).has_problem);
            wait_for_notifications(&fakes.notif, "BackupFailed", 1, Duration::from_secs(10));

            // (c) Unmounted/disconnected drive also aborts before restic.
            udisks.unmount_filesystem("sdj1");
            let detail_disc = start_and_wait_restore(
                &rig.daemon.client,
                &dest_id,
                &snap_id,
                &sel,
                &root.join(&rig.sub).join("restore-disconnected"),
                "disconnected restore",
            );
            assert_restore_unreachable_no_restic(&detail_disc, "disconnected");

            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-3: `execute_meta_run` and `recheck_listing` honor `probe_removable_for_run`, follow
/// shifted mountpoints, refuse UUID mismatches/disconnects without running `restic`, and preserve
/// the mismatch `DestinationAvailabilityDto` detail.
#[test]
fn ac_m9_706_3_meta_run_follows_shifted_mountpoint_and_refuses_uuid_mismatch() {
    run_isolated_test(
        "ac_m9_706_3_meta_run_follows_shifted_mountpoint_and_refuses_uuid_mismatch",
        "KESTIC_M9_706_3_META_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S706M", T0, |o| {
                o.enable_monitors = false;
                o.enable_meta_snapshots = true;
            });

            let mount_dir = root.join(&rig.sub).join("media").join("MetaUsb");
            let shifted_dir = root.join(&rig.sub).join("media").join("MetaUsb1");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdk1", "uuid-meta-1", "MetaUsb", &mount_dir));

            let dest_id = add_usb_destination(&rig, "MetaUsb", &mount_dir.join("repo"));
            let backup_id = add_backup_for(
                &rig,
                "MetaBk",
                &src_dir,
                &dest_id,
                Schedule::ManualOnly,
                None,
            );
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "initial meta written",
                |s| !backup_summary(s, &backup_id).meta_pending,
            );

            // (a) Shift mountpoint on disk + UDisks2 (monitors off, config still has old path).
            fs::rename(&mount_dir, &shifted_dir).expect("rename meta mount");
            udisks.unmount_filesystem("sdk1");
            udisks.mount_filesystem(usb_fs("sdk1", "uuid-meta-1", "MetaUsb", &shifted_dir));
            let st_before = rig.daemon.client.get_state().expect("GetState");
            let before_shift_ids = meta_run_ids(&st_before);
            let entry = st_before
                .backups
                .into_iter()
                .find(|b| b.backup.id == backup_id)
                .expect("backup");
            let mut edited = entry.backup;
            edited.name = "MetaBkRenamed".to_string();
            rig.daemon
                .client
                .update_backup(&edited, &entry.revision)
                .expect("UpdateBackup triggers meta write");
            let (st_ok, shifted_run) =
                wait_for_new_meta_run(&rig.daemon.client, &before_shift_ids, "shifted meta run ok");
            assert_eq!(shifted_run.status(), RunStatus::Ok);
            assert!(!backup_summary(&st_ok, &backup_id).meta_pending);

            // (b) Mount a foreign drive UUID at the shifted mountpoint (decoy repo untouched).
            let orig_repo = shifted_dir.join("repo");
            let saved_repo = root.join(&rig.sub).join("saved-repo");
            fs::rename(&orig_repo, &saved_repo).expect("move orig repo aside");
            fs::create_dir_all(&orig_repo).expect("mkdir decoy");
            udisks.unmount_filesystem("sdk1");
            udisks.mount_filesystem(usb_fs(
                "sdl1",
                "uuid-foreign-meta",
                "WrongMeta",
                &shifted_dir,
            ));

            let before_mm_ids = meta_run_ids(&st_ok);
            let rev_mm = st_ok
                .backups
                .iter()
                .find(|b| b.backup.id == backup_id)
                .expect("backup before mm")
                .revision
                .clone();
            edited.name = "MetaBkMismatch".to_string();
            rig.daemon
                .client
                .update_backup(&edited, &rev_mm)
                .expect("UpdateBackup triggers mismatch meta write");
            let (st_mm, mm_run) = wait_for_new_meta_run(
                &rig.daemon.client,
                &before_mm_ids,
                "mismatch meta run finishes with error",
            );
            assert_eq!(mm_run.status(), RunStatus::Error);
            assert_eq!(
                mm_run.error_kind(),
                Some(kestic_i18n::codes::ErrorKind::DestinationUnreachable)
            );
            let mm_detail = rig
                .daemon
                .client
                .get_run_detail(mm_run.id().as_str())
                .expect("meta detail");
            assert!(
                mm_detail.run.commands().is_empty(),
                "restic must not run on UUID mismatch meta write: {:?}",
                mm_detail.run.commands()
            );
            let dest_mm = dest_summary(&st_mm, &dest_id);
            assert!(dest_mm.has_problem, "mismatch must set has_problem");
            let detail = dest_mm
                .availability
                .detail
                .as_deref()
                .expect("mismatch detail must be set");
            assert!(
                detail.contains("different drive mounted at"),
                "mismatch detail must be preserved by finalize_meta_run: {detail:?}"
            );
            assert!(
                detail.contains("uuid-foreign-meta"),
                "mismatch detail must name found UUID: {detail:?}"
            );
            wait_for_notifications(&fakes.notif, "BackupFailed", 1, Duration::from_secs(10));

            rig.daemon.stop();
        },
    );
}

/// AC-M9-706-2 & AC-M3-09-3 (#771-1.5): `PrepareForSleep(true)` during an `OnConnect` backup,
/// followed by USB unmount and `PrepareForSleep(false)`, clears `sleep_interrupted_backups` and
/// leaves no `Pending` (`DestinationUnreachable`) run.
#[test]
fn ac_m9_706_sleep_and_unplug_on_connect_leaves_no_pending_run() {
    run_isolated_test(
        "ac_m9_706_sleep_and_unplug_on_connect_leaves_no_pending_run",
        "KESTIC_M9_706_SLEEP_UNPLUG_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let logind = FakeLogindHandle::start();
            let _fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S706SL", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("SleepUsb");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs("sdb1", "uuid-sleep-unplug", "SleepUSB", &mount_dir));

            let dest_id = add_usb_destination(&rig, "UsbSleep", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "OnConnectSleep",
                &src_dir,
                &dest_id,
                Schedule::OnConnect {
                    min_interval_hours: 1,
                },
                None,
            );

            // Start the OnConnect backup and hold it while emitting PrepareForSleep(true).
            rig.wrapper.hold("backup");
            let _run_id = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("StartBackup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "OnConnect backup running",
                |s| backup_summary(s, &backup_id).active_run.is_some(),
            );
            rig.wrapper
                .wait_for('S', "backup", 1, Duration::from_secs(5));

            logind.emit_prepare_for_sleep(true);
            rig.wrapper.release("backup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "interrupted by sleep",
                |s| {
                    let b = backup_summary(s, &backup_id);
                    b.active_run.is_none()
                        && b.last_run
                            .as_ref()
                            .is_some_and(|r| r.status() == RunStatus::Interrupted)
                },
            );

            // Unplug USB drive while asleep, then wake up.
            unmount_and_wait(&rig, &udisks, "sdb1", &dest_id, "unplugged while asleep");
            let unplug_checked_at = dest_summary(
                &rig.daemon.client.get_state().expect("GetState before wake"),
                &dest_id,
            )
            .availability
            .checked_at_unix;
            rig.clock.advance(Duration::from_secs(1));
            logind.emit_prepare_for_sleep(false);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "wake availability refresh completed",
                |s| dest_summary(s, &dest_id).availability.checked_at_unix > unplug_checked_at,
            );
            rig.clock.wait_ticks(10);

            let state = rig.daemon.client.get_state().expect("GetState after wake");
            assert!(
                !dest_summary(&state, &dest_id).availability.reachable,
                "USB destination remains disconnected after wake"
            );
            let has_pending = state
                .recent_runs
                .iter()
                .any(|r| r.backup_id() == Some(&backup_id) && r.status() == RunStatus::Pending);
            assert!(
                !has_pending,
                "unplugged OnConnect backup after sleep must not be forced into Pending: {:?}",
                state.recent_runs
            );
            assert!(
                backup_summary(&state, &backup_id)
                    .pending_primary_code
                    .is_none(),
                "unplugged OnConnect backup must have no pending_primary_code: {:?}",
                backup_summary(&state, &backup_id)
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M3-09-3 & AC-M9-706-3: a sleep-interrupted `ManualOnly` backup on a removable USB
/// destination that is unplugged before wake/precheck runs stays calm without persisting a
/// `Pending (DestinationUnreachable)` run.
#[test]
fn ac_m3_09_3_manual_backup_sleep_unplug_precheck_leaves_no_pending_run() {
    run_isolated_test(
        "ac_m3_09_3_manual_backup_sleep_unplug_precheck_leaves_no_pending_run",
        "KESTIC_M3_09_3_MANUAL_SLEEP_UNPLUG_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let logind = FakeLogindHandle::start();
            let _fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "M9S706MS", T0, |_| {});

            let mount_dir = root.join(&rig.sub).join("media").join("ManualSleepUsb");
            let repo_dir = mount_dir.join("kestic-repo");
            let src_dir = root.join(&rig.sub).join("src");
            udisks.add_filesystem(usb_fs(
                "sdb1",
                "uuid-manual-sleep-unplug",
                "ManualSleepUsb",
                &mount_dir,
            ));

            let dest_id = add_usb_destination(&rig, "ManualSleepUsb", &repo_dir);
            let backup_id = add_backup_for(
                &rig,
                "ManualSleepBk",
                &src_dir,
                &dest_id,
                Schedule::ManualOnly,
                None,
            );

            rig.wrapper.hold("backup");
            let _run_id = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("StartBackup");
            rig.wrapper
                .wait_for('S', "backup", 1, Duration::from_secs(15));

            logind.emit_prepare_for_sleep(true);
            // Unmount in UDisks2 before wake while cached availability is still reachable.
            udisks.remove_filesystem("sdb1");
            rig.wrapper.release("backup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "interrupted by sleep",
                |s| {
                    let b = backup_summary(s, &backup_id);
                    b.active_run.is_none()
                        && b.last_run
                            .as_ref()
                            .is_some_and(|r| r.status() == RunStatus::Interrupted)
                },
            );

            // Wake up -> scheduler dispatches the sleep-interrupted ManualOnly backup, precheck
            // probes UDisks2 and discovers unplug, and must not insert a Pending run.
            logind.emit_prepare_for_sleep(false);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "destination marked disconnected after wake precheck",
                |s| !dest_summary(s, &dest_id).availability.reachable,
            );
            rig.clock.wait_ticks(3);

            let state = rig.daemon.client.get_state().expect("GetState after wake");
            let has_pending = state
                .recent_runs
                .iter()
                .any(|r| r.backup_id() == Some(&backup_id) && r.status() == RunStatus::Pending);
            assert!(
                !has_pending,
                "unplugged removable destination must not persist Pending (DestinationUnreachable) after sleep wake: {:?}",
                state.recent_runs
            );
            rig.daemon.stop();
        },
    );
}
