// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Run conditions (`AC-M3-03-2` … `AC-M3-03-7`), drive source checks (`AC-M3-13-1` …
//! `AC-M3-13-4`), and hung-mount / availability probe regressions.

use crate::common;

use common::daemon_rig::{DaemonRig, daemon_paths};
use common::fakes::{
    DesktopFakes, FakeNetworkManagerHandle, FakeSetup, FakeUDisks2Handle, StdFakes,
    notifications_for, start_fake_sni_watcher, wait_for_notifications,
};
use common::fixtures::{LocalBackupFixture, seed_local_destination};
use common::isolation::{ResticVariant, latest_variant, restic_variants_latest, run_isolated_test};
use common::state_wait::{assert_dbus_error_name, backup_summary, executed_runs, wait_for_state};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationKind, RunStatus, Schedule, Source, SourceIdentity,
    TimeOfDay,
};
use kestic_core::mount::{FakeMountInspector, FakeMountState, MountInspector};
use kestic_daemon::dbus_api::{DaemonStateDto, KESTIC_OBJECT_PATH, KesticClient};
use kestic_i18n::codes::BlockedReason;
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use time::OffsetDateTime;
use time::macros::datetime;

/// 2026-12-01 11:59:30 Europe/Zurich, 30 s before the daily 12:00 slot.
const BEFORE_SLOT: OffsetDateTime = datetime!(2026-12-01 10:59:30 UTC);
/// 2026-12-01 12:00:05 Europe/Zurich, just after the daily 12:00 slot.
const SLOT_1: OffsetDateTime = datetime!(2026-12-01 11:00:05 UTC);
/// 2026-12-02 12:00:05 Europe/Zurich.
const SLOT_2: OffsetDateTime = datetime!(2026-12-02 11:00:05 UTC);

struct ConditionRig {
    rig: DaemonRig,
    fixture: LocalBackupFixture,
}

impl ConditionRig {
    fn bid(&self) -> &BackupId {
        &self.fixture.backup.id
    }

    fn start(
        root: &Path,
        variant: &ResticVariant,
        base: &str,
        configure: impl FnOnce(&mut Backup),
    ) -> Self {
        let rig = DaemonRig::start(root, variant, base, BEFORE_SLOT, |_| {});
        let fixture = rig.add_backup("Docs", configure);
        Self { rig, fixture }
    }

    fn wait_pending(&self, code: &str) -> DaemonStateDto {
        wait_for_state(
            &self.rig.daemon.client,
            Duration::from_secs(10),
            code,
            |s| {
                backup_summary(s, self.bid())
                    .pending_primary_code
                    .map(kestic_i18n::codes::PendingReasonCode::as_str)
                    == Some(code)
            },
        )
    }

    fn wait_ok_run(&self) -> DaemonStateDto {
        wait_for_state(
            &self.rig.daemon.client,
            Duration::from_secs(20),
            "run Ok",
            |s| {
                backup_summary(s, self.bid())
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.status() == RunStatus::Ok)
            },
        )
    }
}

/// AC-M3-03-2: on battery the due backup is `ausstehend` (run condition); once AC power returns it
/// starts in the same slot without waiting for the next one.
#[test]
fn ac_m3_03_2_on_battery_pending_then_starts_on_ac_power() {
    run_isolated_test(
        "ac_m3_03_2_on_battery_pending_then_starts_on_ac_power",
        "KESTIC_M3_03_2_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(true, 60.0);
            for variant in restic_variants_latest() {
                fakes.upower.set_on_battery(true, 60.0);
                let cr = ConditionRig::start(root, &variant, "M3C2", |_| {});

                cr.rig.clock.set(SLOT_1);
                let pending = cr.wait_pending("on_battery");
                // (a) pending because of the run condition, and no restic run was executed.
                assert_eq!(
                    backup_summary(&pending, cr.bid())
                        .pending_primary_code
                        .map(kestic_i18n::codes::PendingReasonCode::as_str),
                    Some("on_battery"),
                    "{}: (a) pending reason is the run condition",
                    variant.label
                );
                assert_eq!(
                    executed_runs(&pending, cr.bid()),
                    0,
                    "{}: (a) no run may execute on battery",
                    variant.label
                );

                // (b) AC power returns -> starts without advancing the clock to the next slot.
                fakes.upower.set_on_battery(false, 100.0);
                let done = cr.wait_ok_run();
                let last = backup_summary(&done, cr.bid())
                    .last_run
                    .clone()
                    .expect("run");
                assert_eq!(
                    last.started_at(),
                    SLOT_1,
                    "{}: (b) run started in the same slot (clock unchanged)",
                    variant.label
                );
                assert_eq!(executed_runs(&done, cr.bid()), 1, "{}: (b)", variant.label);
                assert_eq!(
                    backup_summary(&done, cr.bid()).pending_primary_code,
                    None,
                    "{}: (b) pending reason cleared",
                    variant.label
                );
                cr.rig.daemon.stop();
            }
        },
    );
}

/// AC-M3-03-3: with "not on metered connection" the backup is `ausstehend` while NetworkManager
/// reports `Metered=yes` and starts after `Metered=no`.
#[test]
fn ac_m3_03_3_metered_connection_pending_then_starts_when_unmetered() {
    run_isolated_test(
        "ac_m3_03_3_metered_connection_pending_then_starts_when_unmetered",
        "KESTIC_M3_03_3_INNER",
        |root| {
            let fakes = StdFakes::start_with(FakeSetup {
                metered: true,
                ..FakeSetup::default()
            });
            for variant in restic_variants_latest() {
                fakes.nm.update(true, true, Some("Heim"));
                let cr = ConditionRig::start(root, &variant, "M3C3", |b| {
                    b.run_conditions.skip_on_metered_network = true;
                });

                cr.rig.clock.set(SLOT_1);
                let pending = cr.wait_pending("metered");
                // (a) pending on a metered connection, nothing executed.
                assert_eq!(
                    backup_summary(&pending, cr.bid())
                        .pending_primary_code
                        .map(kestic_i18n::codes::PendingReasonCode::as_str),
                    Some("metered"),
                    "{}: (a)",
                    variant.label
                );
                assert_eq!(
                    executed_runs(&pending, cr.bid()),
                    0,
                    "{}: (a)",
                    variant.label
                );

                // (b) Metered=no directly -> starts.
                fakes.nm.update(true, false, Some("Heim"));
                let done = cr.wait_ok_run();
                assert_eq!(executed_runs(&done, cr.bid()), 1, "{}: (b)", variant.label);
                assert_eq!(
                    backup_summary(&done, cr.bid())
                        .last_run
                        .as_ref()
                        .map(kestic_core::model::Run::started_at),
                    Some(SLOT_1),
                    "{}: (b) same slot",
                    variant.label
                );
                cr.rig.daemon.stop();
            }
        },
    );
}

/// AC-M3-03-4: "only in network Heim" with active connection "Cafe" -> `ausstehend`; switching to
/// "Heim" starts the run.
#[test]
fn ac_m3_03_4_allowed_network_pending_then_starts_on_home_network() {
    run_isolated_test(
        "ac_m3_03_4_allowed_network_pending_then_starts_on_home_network",
        "KESTIC_M3_03_4_INNER",
        |root| {
            let fakes = StdFakes::start_with(FakeSetup {
                active_network: Some("Cafe"),
                known_networks: &["Heim", "Cafe"],
                ..FakeSetup::default()
            });
            for variant in restic_variants_latest() {
                fakes.nm.update(true, false, Some("Cafe"));
                let cr = ConditionRig::start(root, &variant, "M3C4", |b| {
                    b.run_conditions.allowed_networks = vec!["Heim".to_string()];
                });

                cr.rig.clock.set(SLOT_1);
                let pending = cr.wait_pending("wrong_network");
                assert_eq!(
                    backup_summary(&pending, cr.bid())
                        .pending_primary_code
                        .map(kestic_i18n::codes::PendingReasonCode::as_str),
                    Some("wrong_network"),
                    "{}: (a)",
                    variant.label
                );
                assert_eq!(
                    executed_runs(&pending, cr.bid()),
                    0,
                    "{}: (a)",
                    variant.label
                );

                fakes.nm.update(true, false, Some("Heim"));
                let done = cr.wait_ok_run();
                assert_eq!(executed_runs(&done, cr.bid()), 1, "{}: (b)", variant.label);
                assert_eq!(
                    backup_summary(&done, cr.bid())
                        .last_run
                        .as_ref()
                        .map(kestic_core::model::Run::started_at),
                    Some(SLOT_1),
                    "{}: (b) same slot",
                    variant.label
                );
                cr.rig.daemon.stop();
            }
        },
    );
}

/// AC-M3-03-5: "only with network" and NetworkManager without connection -> `ausstehend`.
#[test]
fn ac_m3_03_5_no_network_connection_is_pending() {
    run_isolated_test(
        "ac_m3_03_5_no_network_connection_is_pending",
        "KESTIC_M3_03_5_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup {
                connected: false,
                active_network: None,
                ..FakeSetup::default()
            });
            let variant = latest_variant();
            let cr = ConditionRig::start(root, &variant, "M3C5", |_| {});

            cr.rig.clock.set(SLOT_1);
            let pending = cr.wait_pending("no_network");
            assert_eq!(
                backup_summary(&pending, cr.bid())
                    .pending_primary_code
                    .map(kestic_i18n::codes::PendingReasonCode::as_str),
                Some("no_network"),
                "(a) pending without network connection"
            );
            cr.rig.clock.wait_ticks(2);
            let after = cr.rig.daemon.client.get_state().expect("GetState");
            assert_eq!(
                executed_runs(&after, cr.bid()),
                0,
                "(a) no run executes without network"
            );
            cr.rig.daemon.stop();
        },
    );
}

/// AC-M3-03-6: run condition unmet over two slots -> (b) no "overdue" notification after the first
/// missed slot, (a) exactly one after the second.
#[test]
fn ac_m3_03_6_unmet_condition_over_two_slots_notifies_overdue_exactly_once() {
    run_isolated_test(
        "ac_m3_03_6_unmet_condition_over_two_slots_notifies_overdue_exactly_once",
        "KESTIC_M3_03_6_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(true, 40.0);
            let variant = latest_variant();
            let cr = ConditionRig::start(root, &variant, "M3C6", |_| {});

            cr.rig.clock.set(SLOT_1);
            let first = cr.wait_pending("on_battery");
            cr.rig.clock.wait_ticks(2);
            // (b) before the second missed slot: not overdue, no notification.
            assert!(
                !backup_summary(&first, cr.bid()).is_overdue,
                "(b) one missed slot is not overdue"
            );
            assert_eq!(
                notifications_for(&fakes.notif, "BackupOverdue").len(),
                0,
                "(b) no overdue notification before the second missed slot"
            );

            cr.rig.clock.set(SLOT_2);
            wait_for_state(
                &cr.rig.daemon.client,
                Duration::from_secs(10),
                "overdue",
                |s| backup_summary(s, cr.bid()).is_overdue,
            );
            wait_for_notifications(&fakes.notif, "BackupOverdue", 1, Duration::from_secs(5));
            cr.rig.clock.wait_ticks(2);
            assert_eq!(
                notifications_for(&fakes.notif, "BackupOverdue").len(),
                1,
                "(a) exactly one overdue notification: {:?}",
                fakes.notif.snapshot()
            );
            cr.rig.daemon.stop();
        },
    );
}

/// AC-M3-03-7: manual start on battery is blocked and shows the unmet condition (a), runs after
/// confirmation (b), stays `ausstehend` without confirmation (c), and the override applies to this
/// run only (d).
#[test]
fn ac_m3_03_7_manual_override_applies_to_one_run_only() {
    run_isolated_test(
        "ac_m3_03_7_manual_override_applies_to_one_run_only",
        "KESTIC_M3_03_7_INNER",
        |root| {
            let fakes = StdFakes::start_with_power(true, 55.0);
            for variant in restic_variants_latest() {
                fakes.upower.set_on_battery(true, 55.0);
                let cr = ConditionRig::start(root, &variant, "M3C7", |_| {});
                let client = &cr.rig.daemon.client;
                cr.rig.clock.set(SLOT_1);
                cr.wait_pending("on_battery");

                // (a) the manual start reports the unmet run condition ("start anyway" is offered).
                let err = client
                    .start_backup(&cr.fixture.backup_id_str)
                    .expect_err("manual start must be blocked on battery");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.ManualRunBlocked");
                assert!(
                    err.to_string()
                        .contains(BlockedReason::ConditionNotMet.as_str()),
                    "{}: (a) reason `{}` in {err}",
                    variant.label,
                    BlockedReason::ConditionNotMet.as_str()
                );
                let blocked = client.get_state().expect("GetState");
                let summary = backup_summary(&blocked, cr.bid());
                assert!(
                    summary.has_unmet_run_condition,
                    "{}: (a) state exposes the unmet run condition",
                    variant.label
                );
                assert_eq!(
                    summary
                        .unmet_run_conditions
                        .iter()
                        .map(|c| c.as_str())
                        .collect::<Vec<_>>(),
                    vec!["on_battery"],
                    "{}: (a) state names the unmet condition",
                    variant.label
                );
                assert_eq!(
                    summary.battery_percent,
                    Some(55),
                    "{}: (a) state carries the battery level for the condition text",
                    variant.label
                );

                // (c) without confirmation the backup stays `ausstehend`, no run executes.
                cr.rig.clock.wait_ticks(2);
                let still = client.get_state().expect("GetState");
                assert_eq!(
                    backup_summary(&still, cr.bid())
                        .pending_primary_code
                        .map(kestic_i18n::codes::PendingReasonCode::as_str),
                    Some("on_battery"),
                    "{}: (c) still pending",
                    variant.label
                );
                assert_eq!(executed_runs(&still, cr.bid()), 0, "{}: (c)", variant.label);

                // (b) after confirmation the backup runs.
                client
                    .start_backup_override(&cr.fixture.backup_id_str)
                    .expect("StartBackupOverride");
                let done = cr.wait_ok_run();
                assert_eq!(executed_runs(&done, cr.bid()), 1, "{}: (b)", variant.label);

                // (d) the next slot on battery is blocked again: the override was for one run only.
                cr.rig.clock.set(SLOT_2);
                cr.wait_pending("on_battery");
                cr.rig.clock.wait_ticks(2);
                let next = client.get_state().expect("GetState");
                assert_eq!(
                    executed_runs(&next, cr.bid()),
                    1,
                    "{}: (d) no further run after the override run",
                    variant.label
                );
                cr.rig.daemon.stop();
            }
        },
    );
}

/// «Allowed Wi-Fi networks» offers only saved Wi-Fi profiles, not the wired profile or the
/// loopback device (FR-13).
#[test]
fn m3_acceptance_known_networks_lists_only_wifi_profiles() {
    run_isolated_test(
        "m3_acceptance_known_networks_lists_only_wifi_profiles",
        "KESTIC_M3_ACC_KNOWN_NETS_INNER",
        |_root| {
            let _nm = FakeNetworkManagerHandle::start(true, false, Some("Heim"), &["Heim", "Cafe"]);

            let names = kestic_daemon::monitors::list_known_networks(
                &kestic_daemon::monitors::MonitorBusConfig {
                    use_session_bus: true,
                    ..Default::default()
                },
            );

            assert_eq!(names, vec!["Cafe".to_string(), "Heim".to_string()]);
            assert!(!names.iter().any(|n| n == common::fakes::FAKE_NM_WIRED_ID));
            assert!(
                !names
                    .iter()
                    .any(|n| n == common::fakes::FAKE_NM_LOOPBACK_ID)
            );
        },
    );
}

/// The drive-source backup of [`start_drive_rig`] with its mountinfo fake and mount point.
struct UsbDrive {
    mounts: Arc<FakeMountInspector>,
    mount_dir: PathBuf,
    fixture: LocalBackupFixture,
}

/// Daemon with a drive-source backup (UUID `1111-2222`) whose drive is not mounted.
fn start_drive_rig(root: &Path, variant: &ResticVariant, base: &str) -> (DaemonRig, UsbDrive) {
    let mounts = Arc::new(FakeMountInspector::new(FakeMountState::default()));
    let rig = DaemonRig::start(root, variant, base, BEFORE_SLOT, |opts| {
        opts.mount_inspector = Some(Arc::clone(&mounts) as Arc<dyn MountInspector>);
    });
    let mount_dir = root.join(&rig.sub).join("mnt").join("usb");
    let source_path = mount_dir.join("photos");
    let fixture = rig.add_backup("UsbBk", |b| {
        b.source = Source::drive_with_identity(
            source_path.clone(),
            Some(SourceIdentity::FsUuid {
                fs_uuid: "1111-2222".to_string(),
            }),
            Some("USB".to_string()),
        );
    });
    (
        rig,
        UsbDrive {
            mounts,
            mount_dir,
            fixture,
        },
    )
}

impl UsbDrive {
    fn wait_pending_source(&self, rig: &DaemonRig) {
        wait_for_state(
            &rig.daemon.client,
            Duration::from_secs(10),
            "source_unavailable",
            |s| {
                backup_summary(s, &self.fixture.backup.id)
                    .pending_primary_code
                    .map(kestic_i18n::codes::PendingReasonCode::as_str)
                    == Some("source_unavailable")
            },
        );
    }

    fn executed_runs(&self, rig: &DaemonRig) -> usize {
        rig.daemon
            .client
            .get_state()
            .expect("GetState")
            .recent_runs
            .iter()
            .filter(|r| r.backup_id() == Some(&self.fixture.backup.id))
            .filter(|r| r.status() != RunStatus::Pending)
            .count()
    }

    /// Makes the drive appear in the mountinfo fake and announces it via UDisks2.
    fn mount_drive(&self, udisks: &FakeUDisks2Handle, uuid: &str, device: &str) {
        let mount_point = self.mount_dir.to_string_lossy().into_owned();
        fs::create_dir_all(self.mount_dir.join("photos")).expect("mkdir photos");
        fs::write(self.mount_dir.join("photos").join("pic.jpg"), b"photo").expect("write photo");
        self.mounts.update(|st| {
            st.mountinfo =
                format!("42 1 8:33 / {mount_point} rw,relatime shared:1 - ext4 /dev/{device} rw\n");
            st.device_uuids.insert(
                format!("/dev/{device}"),
                (uuid.to_string(), Some("USB".to_string())),
            );
        });
        udisks.emit_mount_added(device, uuid, &mount_point);
    }
}

/// AC-M3-13-1 (FR-29): drive source not mounted at 12:00 -> (a) no restic process,
/// (b) `ausstehend` (source unavailable), (c) no notification.
#[test]
fn ac_m3_13_1_unmounted_drive_keeps_backup_pending_without_restic_or_notification() {
    run_isolated_test(
        "ac_m3_13_1_unmounted_drive_keeps_backup_pending_without_restic_or_notification",
        "KESTIC_M3_13_1_INNER",
        |root| {
            let _udisks = FakeUDisks2Handle::start();
            let std_fakes = StdFakes::start();
            let (rig, usb) = start_drive_rig(root, &latest_variant(), "M3D1");
            let repo_before = rig.wrapper.started_repo_count();

            rig.clock.set(SLOT_1);
            usb.wait_pending_source(&rig);
            rig.clock.wait_ticks(2);
            assert_eq!(
                rig.wrapper.started_repo_count(),
                repo_before,
                "(a) no restic process: {:?}",
                rig.wrapper.entries()
            );
            let state = rig.daemon.client.get_state().expect("GetState");
            assert_eq!(
                backup_summary(&state, &usb.fixture.backup.id)
                    .pending_primary_code
                    .map(kestic_i18n::codes::PendingReasonCode::as_str),
                Some("source_unavailable"),
                "(b)"
            );
            assert_eq!(
                std_fakes.notif.snapshot().len(),
                0,
                "(c) no notification: {:?}",
                std_fakes.notif.snapshot()
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M3-13-2 (FR-29): when UDisks2 reports the mount with the matching UUID, the run starts
/// without waiting for the next slot.
#[test]
fn ac_m3_13_2_matching_uuid_mount_starts_pending_backup_immediately() {
    run_isolated_test(
        "ac_m3_13_2_matching_uuid_mount_starts_pending_backup_immediately",
        "KESTIC_M3_13_2_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _std_fakes = StdFakes::start();
            for variant in restic_variants_latest() {
                let (rig, usb) = start_drive_rig(root, &variant, "M3D2");
                rig.clock.set(SLOT_1);
                usb.wait_pending_source(&rig);

                usb.mount_drive(&udisks, "1111-2222", "sdc1");
                let done = wait_for_state(
                    &rig.daemon.client,
                    Duration::from_secs(30),
                    "run after mount",
                    |s| {
                        backup_summary(s, &usb.fixture.backup.id)
                            .last_run
                            .as_ref()
                            .is_some_and(|r| r.status() == RunStatus::Ok)
                    },
                );
                assert_eq!(
                    backup_summary(&done, &usb.fixture.backup.id)
                        .last_run
                        .as_ref()
                        .map(kestic_core::model::Run::started_at),
                    Some(SLOT_1),
                    "{}: started in the same slot, without waiting for the next one",
                    variant.label
                );
                assert_eq!(rig.wrapper.of('S', "backup").len(), 1, "{}", variant.label);
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M3-13-3 (FR-29, negative): a different drive (other UUID) being mounted leaves the backup
/// `ausstehend`.
#[test]
fn ac_m3_13_3_mount_of_other_drive_leaves_backup_pending() {
    run_isolated_test(
        "ac_m3_13_3_mount_of_other_drive_leaves_backup_pending",
        "KESTIC_M3_13_3_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            let _std_fakes = StdFakes::start();
            let (rig, usb) = start_drive_rig(root, &latest_variant(), "M3D3");
            rig.clock.set(SLOT_1);
            usb.wait_pending_source(&rig);

            usb.mount_drive(&udisks, "9999-8888", "sdb1");
            rig.clock.wait_ticks(2);
            let state = rig.daemon.client.get_state().expect("GetState");
            assert_eq!(
                backup_summary(&state, &usb.fixture.backup.id)
                    .pending_primary_code
                    .map(kestic_i18n::codes::PendingReasonCode::as_str),
                Some("source_unavailable"),
                "still pending after mounting a different drive"
            );
            assert_eq!(usb.executed_runs(&rig), 0, "no run for a different drive");
            assert_eq!(
                rig.wrapper.of('S', "backup").len(),
                0,
                "no restic backup process"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M3-13-4 (FR-29, glossary "überfällig"): source missing over two slots -> (b) no
/// notification before, (a) exactly one "overdue" notification with the second missed slot.
#[test]
fn ac_m3_13_4_source_missing_over_two_slots_notifies_overdue_exactly_once() {
    run_isolated_test(
        "ac_m3_13_4_source_missing_over_two_slots_notifies_overdue_exactly_once",
        "KESTIC_M3_13_4_INNER",
        |root| {
            let _udisks = FakeUDisks2Handle::start();
            let std_fakes = StdFakes::start();
            let (rig, usb) = start_drive_rig(root, &latest_variant(), "M3D4");

            rig.clock.set(SLOT_1);
            usb.wait_pending_source(&rig);
            rig.clock.wait_ticks(2);
            let first = rig.daemon.client.get_state().expect("GetState");
            assert!(
                !backup_summary(&first, &usb.fixture.backup.id).is_overdue,
                "(b) one missed slot is not overdue"
            );
            assert_eq!(
                notifications_for(&std_fakes.notif, "BackupOverdue").len(),
                0,
                "(b) no notification before the second missed slot"
            );

            rig.clock.set(SLOT_2);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(10),
                "overdue",
                |s| backup_summary(s, &usb.fixture.backup.id).is_overdue,
            );
            wait_for_notifications(&std_fakes.notif, "BackupOverdue", 1, Duration::from_secs(5));
            cr_wait_or_ticks(&rig);
            assert_eq!(
                notifications_for(&std_fakes.notif, "BackupOverdue").len(),
                1,
                "(a) exactly one overdue notification: {:?}",
                std_fakes.notif.snapshot()
            );
            rig.daemon.stop();
        },
    );
}

fn cr_wait_or_ticks(rig: &DaemonRig) {
    rig.clock.wait_ticks(2);
}

/// Mount inspector simulating a hung NFS mount: `read_mountinfo` blocks for the next call only
/// (`hang_next`, until `release_all`) or for every call while `hang_all` is set.
#[derive(Default)]
struct HangingMountInspector {
    hang_next: AtomicBool,
    hang_all: AtomicBool,
    hanging: AtomicBool,
    calls: AtomicUsize,
    release: Mutex<bool>,
    release_cv: Condvar,
}

impl HangingMountInspector {
    fn release_all(&self) {
        *self.release.lock().expect("lock") = true;
        self.release_cv.notify_all();
    }
}

impl MountInspector for HangingMountInspector {
    fn read_mountinfo(&self) -> std::io::Result<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let hang_this_call = self.hang_next.swap(false, Ordering::SeqCst);
        if hang_this_call || self.hang_all.load(Ordering::SeqCst) {
            self.hanging.store(true, Ordering::SeqCst);
            let mut released = self.release.lock().expect("lock");
            while !*released && (hang_this_call || self.hang_all.load(Ordering::SeqCst)) {
                released = self
                    .release_cv
                    .wait_timeout(released, Duration::from_millis(20))
                    .expect("wait")
                    .0;
            }
        }
        Ok(String::new())
    }

    fn fs_uuid_for_device(&self, _source: &str, _mm: &str) -> Option<(String, Option<String>)> {
        None
    }
}

/// Writes a config with one initialised local destination, a scheduled drive backup, and a
/// manual folder backup on the same destination; returns `(drive_id, folder_id)`.
fn seed_drive_and_folder_backups(root: &Path, sub_name: &str) -> (BackupId, BackupId) {
    let sub = root.join(sub_name);
    let repo_dir = sub.join("repo");
    let drive_src = sub.join("drive-src");
    let folder_src = sub.join("folder-src");
    for d in [&repo_dir, &drive_src, &folder_src] {
        fs::create_dir_all(d).expect("mkdir");
    }
    fs::write(drive_src.join("d.txt"), b"drive").expect("write drive src");
    fs::write(folder_src.join("f.txt"), b"folder").expect("write folder src");
    let (dest, _password) =
        seed_local_destination(root, &latest_variant().bin, "HungDest", &repo_dir);

    let mut drive_bk =
        Backup::new("HungDriveBk", Source::drive(&drive_src), dest.id.clone()).expect("bk");
    drive_bk.schedule = Schedule::Daily {
        time: TimeOfDay::NOON,
    };
    let mut folder_bk =
        Backup::new("FolderBk", Source::folder(&folder_src), dest.id.clone()).expect("bk");
    folder_bk.schedule = Schedule::ManualOnly;
    let ids = (drive_bk.id.clone(), folder_bk.id.clone());
    let cfg_path = sub.join("cfg").join("kestic").join("config.toml");
    let mut cfg = kestic_core::config::AppConfig::default();
    cfg.destinations.push(dest);
    cfg.backups.push(drive_bk);
    cfg.backups.push(folder_bk);
    kestic_core::config::save_config(&cfg_path, &cfg).expect("save config");
    ids
}

/// A background source probe stuck on a hung mount must not keep
/// `source_probe_in_flight` forever; after it is stale a new probe runs.
#[test]
fn m3_hung_source_probe_is_replaced_when_stale() {
    run_isolated_test(
        "m3_hung_source_probe_is_replaced_when_stale",
        "KESTIC_M3_REG_PROBE_INNER",
        |root| {
            let _fakes = DesktopFakes::start();
            let variant = latest_variant();
            let sub = variant.sub("M3RegProbe");
            let repo_dir = root.join(&sub).join("repo");
            let src_dir = root.join(&sub).join("drive-src");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            fs::write(src_dir.join("f.txt"), b"drive data").expect("write src");

            let dest = Destination::new("ProbeDest", DestinationKind::Local { path: repo_dir })
                .expect("dest");
            let mut bk =
                Backup::new("DriveBk", Source::drive(&src_dir), dest.id.clone()).expect("bk");
            bk.schedule = Schedule::ManualOnly;
            let mut cfg = kestic_core::config::AppConfig::default();
            cfg.destinations.push(dest);
            cfg.backups.push(bk);
            kestic_core::config::save_config(&daemon_paths(root, &sub).0, &cfg)
                .expect("save config");

            let inspector = Arc::new(HangingMountInspector::default());
            let rig = DaemonRig::start(
                root,
                &variant,
                "M3RegProbe",
                datetime!(2026-12-01 10:00:00 UTC),
                |o| {
                    o.mount_inspector = Some(Arc::clone(&inspector) as Arc<dyn MountInspector>);
                    o.enable_monitors = false;
                },
            );
            let clock = &rig.clock;

            inspector.hang_next.store(true, Ordering::SeqCst);
            wait_until_within(Duration::from_secs(5), "background probe hangs", || {
                inspector.hanging.load(Ordering::SeqCst)
            });
            let calls_while_hung = inspector.calls.load(Ordering::SeqCst);
            clock.wait_ticks(2);
            assert_eq!(
                inspector.calls.load(Ordering::SeqCst),
                calls_while_hung,
                "a fresh in-flight probe is not duplicated"
            );

            clock.advance(Duration::from_mins(10));
            wait_until_within(Duration::from_secs(5), "stale probe replaced", || {
                inspector.calls.load(Ordering::SeqCst) > calls_while_hung
            });
            assert!(
                inspector.calls.load(Ordering::SeqCst) > calls_while_hung,
                "a stale hung source probe must be replaced by a new probe"
            );

            inspector.release_all();
            rig.daemon.stop();
        },
    );
}

/// Issue #180, item 2: `DetectSource` reads the mount table without the core's lock, so a hung
/// mount blocks only that call: (a) `GetState` answers while it hangs, (b) at once, and (c)
/// `DetectSource` answers once the mount returns.
#[test]
fn detect_source_on_a_hung_mount_does_not_block_other_calls() {
    run_isolated_test(
        "detect_source_on_a_hung_mount_does_not_block_other_calls",
        "KESTIC_M3_REG_DETECT_INNER",
        |root| {
            let _fakes = DesktopFakes::start();
            let variant = latest_variant();
            let inspector = Arc::new(HangingMountInspector::default());
            let rig = DaemonRig::start(
                root,
                &variant,
                "M3RegDetect",
                datetime!(2026-12-01 10:00:00 UTC),
                |o| {
                    o.mount_inspector = Some(Arc::clone(&inspector) as Arc<dyn MountInspector>);
                    o.enable_monitors = false;
                },
            );
            let src_dir = root.join("detect-src");
            fs::create_dir_all(&src_dir).expect("mkdir src");

            let calls_before = inspector.calls.load(Ordering::SeqCst);
            inspector.hang_all.store(true, Ordering::SeqCst);
            let bus_name = rig.variant.bus_name("M3RegDetect");
            let src_path = src_dir.to_string_lossy().into_owned();
            let detect = thread::spawn(move || {
                let c = KesticClient::connect(&bus_name, KESTIC_OBJECT_PATH).expect("client");
                c.detect_source(&src_path)
            });
            wait_until_within(Duration::from_secs(5), "DetectSource hangs", || {
                inspector.calls.load(Ordering::SeqCst) > calls_before
                    && inspector.hanging.load(Ordering::SeqCst)
            });

            // A separate thread, so a GetState stuck behind the lock fails the test instead of
            // hanging it.
            let bus_name = rig.variant.bus_name("M3RegDetect");
            let (state_tx, state_rx) = mpsc::channel();
            thread::spawn(move || {
                let c = KesticClient::connect(&bus_name, KESTIC_OBJECT_PATH).expect("client");
                let started = Instant::now();
                let state = c.get_state();
                state_tx.send((state.is_ok(), started.elapsed())).ok();
            });
            let answer = state_rx.recv_timeout(Duration::from_secs(10)).ok();
            inspector.release_all();
            assert!(
                answer.is_some_and(|(ok, _)| ok),
                "(a) GetState answers while DetectSource hangs: {answer:?}"
            );
            let elapsed = answer.map(|(_, elapsed)| elapsed);
            assert!(
                elapsed.is_some_and(|e| e < Duration::from_secs(2)),
                "(b) GetState answers without waiting for the mount: {elapsed:?}"
            );

            let detected = detect
                .join()
                .expect("join DetectSource")
                .expect("DetectSource after the mount returns");
            assert_eq!(
                detected.path, src_dir,
                "(c) DetectSource answers once the mount returns"
            );

            rig.daemon.stop();
        },
    );
}

/// A source check hanging on a hung mount during a scheduled start is
/// bounded: the backup becomes `ausstehend` (source unavailable) and the destination claim is
/// released, so other backups on that destination can run.
#[test]
fn m3_hung_source_stat_releases_destination_claim() {
    run_isolated_test(
        "m3_hung_source_stat_releases_destination_claim",
        "KESTIC_M3_REG_HUNGSTAT_INNER",
        |root| {
            let _fakes = DesktopFakes::start();
            let variant = latest_variant();
            let (drive_id, folder_id) =
                seed_drive_and_folder_backups(root, &variant.sub("M3RegHungStat"));
            let inspector = Arc::new(HangingMountInspector::default());
            let rig = DaemonRig::start(
                root,
                &variant,
                "M3RegHungStat",
                datetime!(2026-12-01 10:59:55 UTC),
                |o| {
                    o.mount_inspector = Some(Arc::clone(&inspector) as Arc<dyn MountInspector>);
                    o.enable_monitors = false;
                },
            );
            let client = &rig.daemon.client;
            let clock = &rig.clock;

            inspector.hang_all.store(true, Ordering::SeqCst);
            clock.set(datetime!(2026-12-01 11:00:05 UTC));
            let pending = wait_for_state(
                client,
                Duration::from_secs(25),
                "hung source -> pending source unavailable",
                |s| {
                    backup_summary(s, &drive_id)
                        .pending_primary_code
                        .map(kestic_i18n::codes::PendingReasonCode::as_str)
                        == Some("source_unavailable")
                },
            );
            assert!(backup_summary(&pending, &drive_id).active_run.is_none());

            let started = client.start_backup(folder_id.as_str());
            inspector.hang_all.store(false, Ordering::SeqCst);
            assert!(
                started.is_ok(),
                "destination claim must be released after the bounded source check: {started:?}"
            );
            wait_for_state(client, Duration::from_secs(20), "folder backup ok", |s| {
                backup_summary(s, &folder_id)
                    .last_run
                    .as_ref()
                    .is_some_and(|r| r.status() == RunStatus::Ok)
            });

            rig.daemon.stop();
        },
    );
}

/// A background availability probe stuck on a hung check must not keep
/// `availability_probe_in_flight` forever; once stale, the next trigger starts a new probe.
#[test]
fn m3_hung_availability_probe_is_replaced_when_stale() {
    run_isolated_test(
        "m3_hung_availability_probe_is_replaced_when_stale",
        "KESTIC_M3_REG_AVAILPROBE_INNER",
        |root| {
            let _sni_conn = start_fake_sni_watcher();
            let variant = latest_variant();
            seed_drive_and_folder_backups(root, &variant.sub("M3RegAvailProbe"));
            let inspector = Arc::new(HangingMountInspector::default());
            let rig = DaemonRig::start(
                root,
                &variant,
                "M3RegAvailProbe",
                datetime!(2026-12-01 10:00:00 UTC),
                |o| {
                    o.mount_inspector = Some(Arc::clone(&inspector) as Arc<dyn MountInspector>);
                    o.enable_monitors = false;
                    o.enable_scheduler = false;
                },
            );
            let client = &rig.daemon.client;
            let clock = &rig.clock;

            inspector.hang_all.store(true, Ordering::SeqCst);
            clock.advance(Duration::from_secs(61));
            let before_first = inspector.calls.load(Ordering::SeqCst);
            client
                .window_active(true, "overview")
                .expect("WindowActive");
            wait_until_within(Duration::from_secs(5), "first probe hangs", || {
                inspector.calls.load(Ordering::SeqCst) > before_first
            });
            let calls_hung = inspector.calls.load(Ordering::SeqCst);

            clock.advance(Duration::from_mins(10));
            client
                .window_active(true, "overview")
                .expect("WindowActive");
            wait_until_within(Duration::from_secs(3), "stale probe replaced", || {
                inspector.calls.load(Ordering::SeqCst) > calls_hung
            });
            assert!(
                inspector.calls.load(Ordering::SeqCst) > calls_hung,
                "a stale hung availability probe must not block new probes"
            );

            inspector.hang_all.store(false, Ordering::SeqCst);
            rig.daemon.stop();
        },
    );
}
