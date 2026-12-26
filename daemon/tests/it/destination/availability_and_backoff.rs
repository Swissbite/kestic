// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Destination availability caching, unreachable-destination backoff, network-change retries,
//! and SFTP host-key / concurrent availability checks (`AC-M1-23-*`, `AC-M3-04-*`, `#195`).

use crate::common;

use common::daemon_rig::{DaemonRig, TestDaemonOpts, TickClock, spawn_test_daemon};
use common::fakes::{FakeSetup, StdFakes, notifications_for, wait_for_notifications};
use common::fixtures::{connect_rest_repo, sftp_destination, trust_sftp_host_key_if_unknown};
use common::isolation::{
    ResticVariant, latest_variant, restic_binaries_latest, restic_variants_latest,
};
use common::restic_spy::ResticWrapper;
use common::state_wait::{
    CapturedKesticSignal, KesticSignalCollector, assert_dbus_error_name, backup_summary,
    dest_summary, runtime_state, wait_for_backoff_attempt, wait_for_state,
};
use common::{
    SYSTEM_PROGRAMS_DIR, fetch_dbusmenu_items, run_isolated_test,
    run_isolated_test_with_system_programs, sandbox_run_config, start_fake_notifications,
    start_fake_sni_watcher, wait_for_file, wait_for_sni_service,
};
use kestic_core::clock::{Clock, FakeClock, SystemClock};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, ResticProvider, RunStatus,
    Schedule, Source, TimeOfDay,
};
use kestic_core::schedule::scheduler::{PauseDuration, TimezoneSpec};
use kestic_daemon::dbus_api::{
    BackendSecrets, KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH, KesticClient,
};
use kestic_daemon::service::{DaemonRunConfig, run_daemon};
use kestic_i18n::codes::{BlockedReason, ConnectionTestCode, ErrorKind};
use kestic_test_support::password::strong_password;
use kestic_test_support::sftp_server::SftpServerGuard;
use kestic_test_support::tools::{RestServerGuard, write_executable};
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;
use zbus::{Connection, block_on};

const BEFORE_SLOT: OffsetDateTime = datetime!(2026-12-01 10:59:30 UTC);
const SLOT_1: OffsetDateTime = datetime!(2026-12-01 11:00:05 UTC);
const SLOT_2: OffsetDateTime = datetime!(2026-12-02 11:00:05 UTC);

struct RestRig {
    rig: DaemonRig,
    rest: RestServerGuard,
    dest_id: DestinationId,
    backup_id: BackupId,
    backup_id_str: String,
}

fn start_rest_rig(
    root: &Path,
    variant: &ResticVariant,
    base: &str,
    start: OffsetDateTime,
) -> RestRig {
    let rig = DaemonRig::start(root, variant, base, start, |_| {});
    let rest_data = root.join(&rig.sub).join("rest-data");
    let rest = RestServerGuard::start_no_auth(&rest_data);
    let dest = Destination::new(
        "RestRepo",
        DestinationKind::Rest {
            url: rest.url.clone(),
            username: None,
        },
    )
    .expect("rest dest");
    connect_rest_repo(&rig.daemon.client, &variant.bin, &rest, &dest);
    let src_dir = root.join(&rig.sub).join("src");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    fs::write(src_dir.join("file.txt"), b"hello rest").expect("write src");
    let mut backup =
        Backup::new("RestBackup", Source::folder(&src_dir), dest.id.clone()).expect("backup");
    backup.schedule = Schedule::Daily {
        time: TimeOfDay::NOON,
    };
    let backup_id_str = rig.daemon.client.add_backup(&backup).expect("add backup");
    RestRig {
        rig,
        rest,
        dest_id: dest.id,
        backup_id: BackupId::parse(&backup_id_str).expect("backup id"),
        backup_id_str,
    }
}

impl RestRig {
    fn wait_pending_unreachable(&self) {
        wait_for_state(
            &self.rig.daemon.client,
            Duration::from_secs(10),
            "pending destination_unreachable",
            |s| {
                backup_summary(s, &self.backup_id)
                    .pending_primary_code
                    .map(kestic_i18n::codes::PendingReasonCode::as_str)
                    == Some("destination_unreachable")
            },
        );
    }

    fn restart_rest_server(&mut self) {
        self.rest = self.rest.restart();
    }
}

#[test]
fn ac_m1_23_1_23_2_23_3_23_4_dbus_and_tray_availability_updates_with_rest_server() {
    run_isolated_test(
        "ac_m1_23_1_23_2_23_3_23_4_dbus_and_tray_availability_updates_with_rest_server",
        "KESTIC_M1_S23_DBUS_TRAY",
        |root| {
            let watcher_conn = start_fake_sni_watcher();
            let _notif_guard = start_fake_notifications();
            let client_conn = block_on(Connection::session()).expect("session conn");

            let rest_data = root.join("rest-data");
            let mut server = RestServerGuard::start_with_auth(&rest_data);

            let src_dir = root.join("src-avail");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            let (_, restic_bin) = restic_binaries_latest().pop().expect("restic binary");

            let clock = Arc::new(FakeClock::new(datetime!(2026-11-16 14:00:00 UTC)));
            let ready_file = root.join("daemon.ready");
            let run_cfg = DaemonRunConfig {
                assume_sni_available: false,
                clock: clock.clone(),
                ..sandbox_run_config(root)
            };

            let handle = thread::spawn(move || run_daemon(&run_cfg));
            wait_for_file(&ready_file, common::DAEMON_READY_TIMEOUT);
            let sni_svc = wait_for_sni_service(&watcher_conn, Duration::from_secs(5));

            let client = common::connect_default_client().expect("connect client");
            client
                .set_restic_provider(&ResticProvider::Custom {
                    path: restic_bin.clone(),
                })
                .expect("set provider");

            let dest = Destination::new(
                "NAS REST",
                DestinationKind::Rest {
                    url: server.url.clone(),
                    username: Some("alice".to_string()),
                },
            )
            .expect("dest");
            connect_rest_repo(&client, &restic_bin, &server, &dest);

            let backup =
                Backup::new("REST Backup", Source::folder(&src_dir), dest.id).expect("backup");
            let backup_id = client.add_backup(&backup).expect("AddBackup");

            let avail_ok = client.check_availability(false).expect("CheckAvailability");
            assert!(avail_ok.destinations[0].reachable);
            assert!(avail_ok.backups[0].available);
            let menu_ok = fetch_dbusmenu_items(&client_conn, &sni_svc);
            let entry_ok = menu_ok
                .iter()
                .find(|m| m.label.starts_with("REST Backup"))
                .expect("tray item for REST Backup");
            assert!(entry_ok.enabled, "backup must be enabled when reachable");

            // AC-M1-23-1 & AC-M1-23-4: Stop rest-server, advance >60s.
            server.stop();
            clock.advance(Duration::from_secs(61));
            let avail_down = client.check_availability(false).expect("CheckAvailability");
            assert!(!avail_down.destinations[0].reachable);
            assert!(!avail_down.backups[0].available);
            assert_eq!(
                avail_down.backups[0]
                    .blocked_reason
                    .map(BlockedReason::as_str),
                Some(BlockedReason::DestinationUnreachable.as_str())
            );

            let menu_down = fetch_dbusmenu_items(&client_conn, &sni_svc);
            let entry_down = menu_down
                .iter()
                .find(|m| m.label.starts_with("REST Backup"))
                .expect("tray item for REST Backup");
            assert!(
                !entry_down.enabled,
                "tray menu item must be disabled when destination is unreachable"
            );

            let err = client
                .start_backup(&backup_id)
                .expect_err("StartBackup must block when destination unreachable");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.ManualRunBlocked");

            // AC-M1-23-3: Restart rest-server; within 60 s cache holds unreachable!
            let _restarted = server.restart();
            clock.advance(Duration::from_secs(30));
            client
                .window_active(true, "overview")
                .expect("WindowActive");
            let avail_cached = client.check_availability(false).expect("CheckAvailability");
            assert!(
                !avail_cached.destinations[0].reachable,
                "cache within 60 s must not re-probe yet"
            );

            clock.advance(Duration::from_secs(35));
            wait_until_within(
                Duration::from_secs(10),
                "AboutToShow after >60 s must refresh availability and re-enable backup in tray",
                || {
                    fetch_dbusmenu_items(&client_conn, &sni_svc)
                        .iter()
                        .find(|m| m.label.starts_with("REST Backup"))
                        .expect("tray item for REST Backup")
                        .enabled
                },
            );

            let state_rec = client.get_state().expect("GetState");
            assert!(state_rec.destinations[0].availability.reachable);
            assert!(state_rec.backups[0].availability.available);

            // AC-M1-23-2 & AC-M1-23-4: Remove source folder, advance > 60 s.
            fs::remove_dir_all(&src_dir).expect("remove source dir");
            clock.advance(Duration::from_secs(61));
            let avail_nosrc = client.check_availability(false).expect("CheckAvailability");
            assert!(!avail_nosrc.backups[0].source_available);
            assert!(!avail_nosrc.backups[0].available);
            assert_eq!(
                avail_nosrc.backups[0]
                    .blocked_reason
                    .map(BlockedReason::as_str),
                Some(BlockedReason::SourceUnavailable.as_str())
            );

            let menu_nosrc = fetch_dbusmenu_items(&client_conn, &sni_svc);
            let entry_nosrc = menu_nosrc
                .iter()
                .find(|m| m.label.starts_with("REST Backup"))
                .expect("tray item");
            assert!(
                !entry_nosrc.enabled,
                "tray menu item must be disabled when source is unavailable"
            );

            common::stop_daemon(&client, handle);
        },
    );
}

/// AC-M3-04-1 (FR-30): with the `rest-server` stopped, the due 12:00 slot (a) fails the
/// pre-check, (b) spawns no restic process, (c) is `ausstehend` (destination unreachable) and (d)
/// retries at 12:05, 12:20 and 13:20 only, then waits for the next regular slot.
#[test]
fn ac_m3_04_1_unreachable_destination_retries_at_5_15_60_minutes_then_next_slot() {
    run_isolated_test(
        "ac_m3_04_1_unreachable_destination_retries_at_5_15_60_minutes_then_next_slot",
        "KESTIC_M3_04_1_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let mut rest_rig = start_rest_rig(root, &variant, "M3U1", BEFORE_SLOT);
            rest_rig.rest.stop();
            let restic_before = rest_rig.rig.wrapper.started_repo_count();

            rest_rig.rig.clock.set(SLOT_1);
            rest_rig.wait_pending_unreachable();
            let rs1 = wait_for_backoff_attempt(
                &rest_rig.rig.daemon.state_dir,
                &rest_rig.backup_id,
                1,
                Duration::from_secs(5),
            );
            let state = rest_rig.rig.daemon.client.get_state().expect("GetState");
            let avail = &dest_summary(&state, &rest_rig.dest_id).availability;
            assert!(!avail.reachable, "(a) pre-check must fail");
            assert!(
                avail.detail.is_some(),
                "(a) pre-check failure carries a detail"
            );
            assert_eq!(
                rest_rig.rig.wrapper.started_repo_count(),
                restic_before,
                "(b) no restic process for the failed pre-check: {:?}",
                rest_rig.rig.wrapper.entries()
            );
            assert_eq!(
                backup_summary(&state, &rest_rig.backup_id)
                    .pending_primary_code
                    .map(kestic_i18n::codes::PendingReasonCode::as_str),
                Some("destination_unreachable"),
                "(c)"
            );
            assert_eq!(
                rs1.backoff_until,
                Some(datetime!(2026-12-01 11:05:05 UTC)),
                "(d) first retry 12:05"
            );

            rest_rig.rig.clock.set(datetime!(2026-12-01 11:05:04 UTC));
            rest_rig.rig.clock.wait_ticks(2);
            assert_eq!(
                runtime_state(&rest_rig.rig.daemon.state_dir, &rest_rig.backup_id).backoff_attempt,
                1,
                "(d) no attempt before 12:05"
            );

            rest_rig.rig.clock.set(datetime!(2026-12-01 11:05:05 UTC));
            let rs2 = wait_for_backoff_attempt(
                &rest_rig.rig.daemon.state_dir,
                &rest_rig.backup_id,
                2,
                Duration::from_secs(10),
            );
            assert_eq!(
                rs2.backoff_until,
                Some(datetime!(2026-12-01 11:20:05 UTC)),
                "(d) second retry 12:20"
            );

            rest_rig.rig.clock.set(datetime!(2026-12-01 11:20:05 UTC));
            let rs3 = wait_for_backoff_attempt(
                &rest_rig.rig.daemon.state_dir,
                &rest_rig.backup_id,
                3,
                Duration::from_secs(10),
            );
            assert_eq!(
                rs3.backoff_until,
                Some(datetime!(2026-12-01 12:20:05 UTC)),
                "(d) third retry 13:20"
            );

            rest_rig.rig.clock.set(datetime!(2026-12-01 12:20:05 UTC));
            let rs4 = wait_for_backoff_attempt(
                &rest_rig.rig.daemon.state_dir,
                &rest_rig.backup_id,
                4,
                Duration::from_secs(10),
            );
            assert_eq!(rs4.backoff_until, None, "(d) no further retry scheduled");

            rest_rig.rig.clock.set(datetime!(2026-12-01 13:30:00 UTC));
            rest_rig.rig.clock.wait_ticks(2);
            assert_eq!(
                runtime_state(&rest_rig.rig.daemon.state_dir, &rest_rig.backup_id).backoff_attempt,
                4,
                "(d) no attempt after 13:20 on the same day"
            );

            rest_rig.rig.clock.set(SLOT_2);
            let rs5 = wait_for_backoff_attempt(
                &rest_rig.rig.daemon.state_dir,
                &rest_rig.backup_id,
                1,
                Duration::from_secs(10),
            );
            assert_eq!(
                rs5.backoff_until,
                Some(datetime!(2026-12-02 11:05:05 UTC)),
                "(d) next regular slot restarts the 5/15/60 series"
            );
            assert_eq!(
                rest_rig.rig.wrapper.of('S', "backup").len(),
                0,
                "(b) never a backup process while unreachable"
            );
            rest_rig.rig.daemon.stop();
        },
    );
}

/// AC-M3-04-2 (FR-30): `ausstehend` because unreachable; when NetworkManager reports a network
/// change and `rest-server` runs again, the run starts immediately (no clock advance).
#[test]
fn ac_m3_04_2_network_change_retries_unreachable_destination_immediately() {
    run_isolated_test(
        "ac_m3_04_2_network_change_retries_unreachable_destination_immediately",
        "KESTIC_M3_04_2_INNER",
        |root| {
            let fakes = StdFakes::start();
            let nm = &fakes.nm;
            for variant in restic_variants_latest() {
                nm.update(true, false, Some("Heim"));
                let mut rest_rig = start_rest_rig(root, &variant, "M3U2", BEFORE_SLOT);
                rest_rig.rest.stop();
                rest_rig.rig.clock.set(SLOT_1);
                rest_rig.wait_pending_unreachable();
                assert_eq!(
                    rest_rig.rig.wrapper.of('S', "backup").len(),
                    0,
                    "{}: nothing ran while unreachable",
                    variant.label
                );

                rest_rig.restart_rest_server();
                nm.update(false, false, None);
                rest_rig.rig.clock.wait_ticks(2);
                nm.update(true, false, Some("Heim"));

                let done = wait_for_state(
                    &rest_rig.rig.daemon.client,
                    Duration::from_secs(20),
                    "run after network change",
                    |s| {
                        backup_summary(s, &rest_rig.backup_id)
                            .last_run
                            .as_ref()
                            .is_some_and(|r| r.status() == RunStatus::Ok)
                    },
                );
                assert_eq!(
                    backup_summary(&done, &rest_rig.backup_id)
                        .last_run
                        .as_ref()
                        .map(kestic_core::model::Run::started_at),
                    Some(SLOT_1),
                    "{}: (a) run started immediately without waiting for the 12:05 retry",
                    variant.label
                );
                assert_eq!(
                    rest_rig.rig.wrapper.of('S', "backup").len(),
                    1,
                    "{}: (a)",
                    variant.label
                );
                rest_rig.rig.daemon.stop();
            }
        },
    );
}

/// AC-M3-04-3 (FR-30, Alert): scheduled unreachable run (a) sends no notification until overdue,
/// (b) a manual start is blocked with a visible reason, (c) `ManualRunBlocked` is emitted only when
/// the state changed between display and click.
#[test]
fn ac_m3_04_3_no_alert_until_overdue_and_manual_run_blocked_only_on_state_change() {
    run_isolated_test(
        "ac_m3_04_3_no_alert_until_overdue_and_manual_run_blocked_only_on_state_change",
        "KESTIC_M3_04_3_INNER",
        |root| {
            let fakes = StdFakes::start();
            let (notif, sni) = (&fakes.notif, &fakes.sni_conn);
            let variant = latest_variant();
            let mut rest_rig = start_rest_rig(root, &variant, "M3U3", BEFORE_SLOT);
            let client = rest_rig.rig.daemon.client.clone();
            let sni_service = wait_for_sni_service(sni, Duration::from_secs(5));
            let signals = KesticSignalCollector::start(
                &variant.bus_name("M3U3"),
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );
            let manual_blocked = |sigs: &[CapturedKesticSignal]| {
                sigs.iter()
                    .filter(|s| matches!(s, CapturedKesticSignal::ManualRunBlocked { .. }))
                    .count()
            };

            rest_rig.rest.stop();
            client.check_availability(true).expect("CheckAvailability");
            rest_rig.rig.clock.set(SLOT_1);
            rest_rig.wait_pending_unreachable();
            rest_rig.rig.clock.wait_ticks(2);

            let state = client.get_state().expect("GetState");
            let summary = backup_summary(&state, &rest_rig.backup_id);
            assert!(!summary.availability.available, "(b) backup not available");
            assert_eq!(
                summary
                    .availability
                    .blocked_reason
                    .map(BlockedReason::as_str),
                Some(BlockedReason::DestinationUnreachable.as_str()),
                "(b) reason code"
            );
            assert_eq!(
                summary
                    .availability
                    .blocked_reason
                    .map(|r| r.message(summary.availability.source_status).english()),
                Some("Destination unreachable".to_string()),
                "(b) visible reason text"
            );
            let tray_entry = fetch_dbusmenu_items(client.connection(), &sni_service)
                .into_iter()
                .find(|e| e.label.contains("RestBackup"))
                .expect("tray lists the backup");
            assert!(
                !tray_entry.enabled,
                "(b) tray entry disabled: {tray_entry:?}"
            );

            assert_eq!(
                notif.snapshot().len(),
                0,
                "(a) no notification until overdue: {:?}",
                notif.snapshot()
            );
            assert_eq!(
                manual_blocked(&signals.snapshot()),
                0,
                "(c) no ManualRunBlocked without a click"
            );

            rest_rig.rig.clock.set(SLOT_2);
            wait_for_state(&client, Duration::from_secs(10), "overdue", |s| {
                backup_summary(s, &rest_rig.backup_id).is_overdue
            });
            wait_for_notifications(notif, "BackupOverdue", 1, Duration::from_secs(5));
            rest_rig.rig.clock.wait_ticks(2);
            assert_eq!(
                notif.snapshot().len(),
                1,
                "(a) exactly the overdue notification: {:?}",
                notif.snapshot()
            );

            client
                .pause_backup(&rest_rig.backup_id_str, &PauseDuration::Indefinite)
                .expect("pause so the scheduler does not interfere");
            rest_rig.restart_rest_server();
            let avail = client.check_availability(true).expect("CheckAvailability");
            assert!(
                avail.backups.iter().all(|b| b.available),
                "backup is displayed as available: {avail:?}"
            );
            rest_rig.rest.stop();
            let err = client
                .start_backup(&rest_rig.backup_id_str)
                .expect_err("click on a stale 'available' state must be blocked");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.ManualRunBlocked");
            let sigs = signals.wait_until(Duration::from_secs(5), |s| manual_blocked(s) >= 1);
            assert_eq!(manual_blocked(&sigs), 1, "(c) exactly one ManualRunBlocked");
            assert!(
                sigs.iter().any(|s| matches!(
                    s,
                    CapturedKesticSignal::ManualRunBlocked { reason, .. }
                        if reason == BlockedReason::DestinationUnreachable.as_str()
                )),
                "(c) ManualRunBlocked reason: {sigs:?}"
            );
            wait_for_notifications(notif, "ManualRunBlocked", 1, Duration::from_secs(5));
            rest_rig.rig.clock.wait_ticks(2);
            assert_eq!(
                notifications_for(notif, "ManualRunBlocked").len(),
                1,
                "(c) notification because no window is active"
            );
            drop(signals);
            rest_rig.rig.daemon.stop();
        },
    );
}

/// AC-M3-04-7: real clock, stopped `rest-server`; the status is `ausstehend` (destination
/// unreachable) at most 15 s after the due time.
#[test]
fn ac_m3_04_7_real_clock_status_pending_within_15_seconds_of_due_time() {
    run_isolated_test(
        "ac_m3_04_7_real_clock_status_pending_within_15_seconds_of_due_time",
        "KESTIC_M3_04_7_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let sub = variant.sub("M3U7");
            let bus = variant.bus_name("M3U7");
            let mut opts = TestDaemonOpts::new(&sub, &bus, &variant.bin, Arc::new(SystemClock));
            opts.timezone = TimezoneSpec::Named("UTC".to_string());
            let daemon = spawn_test_daemon(root, opts);
            let rest_data = root.join(&sub).join("rest-data");
            let mut rest = RestServerGuard::start_no_auth(&rest_data);
            let dest = Destination::new(
                "RestRepo",
                DestinationKind::Rest {
                    url: rest.url.clone(),
                    username: None,
                },
            )
            .expect("dest");
            connect_rest_repo(&daemon.client, &variant.bin, &rest, &dest);
            rest.stop();

            let now = SystemClock.now_utc();
            let mut due = now
                .replace_second(0)
                .expect("second")
                .replace_nanosecond(0)
                .expect("ns")
                + time::Duration::minutes(1);
            if due - now < time::Duration::seconds(4) {
                due += time::Duration::minutes(1);
            }
            let src_dir = root.join(&sub).join("src");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            fs::write(src_dir.join("f.txt"), b"x").expect("write");
            let mut backup =
                Backup::new("RealClock", Source::folder(&src_dir), dest.id).expect("bk");
            backup.schedule = Schedule::Daily {
                time: TimeOfDay::new(due.hour(), due.minute()).expect("valid time"),
            };
            let bid_str = daemon.client.add_backup(&backup).expect("add backup");
            let bid = BackupId::parse(&bid_str).expect("bid");

            wait_until_within(
                Duration::from_secs(120),
                "a second before the due time",
                || SystemClock.now_utc() >= due - time::Duration::seconds(1),
            );
            let early = daemon.client.get_state().expect("GetState");
            assert_eq!(
                backup_summary(&early, &bid).pending_primary_code,
                None,
                "not pending before the due time"
            );

            let observed = loop {
                let s = daemon.client.get_state().expect("GetState");
                if backup_summary(&s, &bid)
                    .pending_primary_code
                    .map(kestic_i18n::codes::PendingReasonCode::as_str)
                    == Some("destination_unreachable")
                {
                    break SystemClock.now_utc();
                }
                assert!(
                    SystemClock.now_utc() < due + time::Duration::seconds(30),
                    "never became pending (destination unreachable)"
                );
                thread::sleep(Duration::from_millis(100));
            };
            let latency = observed - due;
            assert!(
                latency <= time::Duration::seconds(15),
                "(a) pending status {latency} after the due time (limit 15 s)"
            );
            daemon.stop();
        },
    );
}

/// AC-M3-04-11 (FR-30): a NetworkManager network change renews the pre-check at most once per 60 s.
#[test]
fn ac_m3_04_11_network_change_renews_precheck_at_most_once_per_60_seconds() {
    run_isolated_test(
        "ac_m3_04_11_network_change_renews_precheck_at_most_once_per_60_seconds",
        "KESTIC_M3_04_11_INNER",
        |root| {
            let fakes = StdFakes::start();
            let nm = &fakes.nm;
            let variant = latest_variant();
            let mut rest_rig =
                start_rest_rig(root, &variant, "M3U11", datetime!(2026-12-01 07:00:00 UTC));
            let client = rest_rig.rig.daemon.client.clone();
            let t0 = rest_rig.rig.clock.now_utc();
            let check_time = |rest_rig: &RestRig| {
                let s = rest_rig.rig.daemon.client.get_state().expect("GetState");
                let d = dest_summary(&s, &rest_rig.dest_id).availability.clone();
                (d.reachable, d.checked_at_unix)
            };

            let avail = client.check_availability(true).expect("CheckAvailability");
            assert!(
                avail.destinations.iter().all(|d| d.reachable),
                "precondition"
            );

            rest_rig.rest.stop();
            nm.update(false, false, None);
            rest_rig.rig.clock.wait_ticks(2);
            nm.update(true, false, Some("Heim"));
            wait_for_state(&client, Duration::from_secs(10), "renewed pre-check", |s| {
                !dest_summary(s, &rest_rig.dest_id).availability.reachable
            });
            let (reachable, checked_first) = check_time(&rest_rig);
            assert!(!reachable, "(a) pre-check renewed after the network change");
            assert_eq!(checked_first, t0.unix_timestamp(), "(a) check ran at t0");
            let state = client.get_state().expect("GetState");
            let summary = backup_summary(&state, &rest_rig.backup_id);
            assert!(!summary.availability.available, "(b) disabled");
            assert_eq!(
                summary
                    .availability
                    .blocked_reason
                    .map(BlockedReason::as_str),
                Some(BlockedReason::DestinationUnreachable.as_str()),
                "(b) reason"
            );

            rest_rig.restart_rest_server();
            rest_rig.rig.clock.advance(Duration::from_secs(30));
            nm.update(false, false, None);
            rest_rig.rig.clock.wait_ticks(2);
            nm.update(true, false, Some("Heim"));
            rest_rig.rig.clock.wait_ticks(2);
            assert_eq!(
                check_time(&rest_rig),
                (false, checked_first),
                "(a) at most one renewed check per 60 s"
            );

            rest_rig.rig.clock.advance(Duration::from_secs(40));
            nm.update(false, false, None);
            rest_rig.rig.clock.wait_ticks(2);
            nm.update(true, false, Some("Heim"));
            let after = wait_for_state(&client, Duration::from_secs(10), "check renewed", |s| {
                dest_summary(s, &rest_rig.dest_id).availability.reachable
            });
            assert!(
                backup_summary(&after, &rest_rig.backup_id)
                    .availability
                    .available,
                "(c) back up now enabled after the next check"
            );
            assert!(
                dest_summary(&after, &rest_rig.dest_id)
                    .availability
                    .checked_at_unix
                    > checked_first,
                "(c) a new check happened"
            );
            rest_rig.rig.daemon.stop();
        },
    );
}

/// #555-1/#555-2/#555-4: direct Wi-Fi-to-Wi-Fi switch re-probes a cached-unreachable NAS
/// destination, clears `BackoffKind::Network`, and restores availability within the 60 s window.
#[test]
fn m8_wifi_to_wifi_switch_reprobes_and_clears_network_backoff() {
    run_isolated_test(
        "m8_wifi_to_wifi_switch_reprobes_and_clears_network_backoff",
        "KESTIC_M8_555_WIFI_INNER",
        |root| {
            let fakes = StdFakes::start_with(FakeSetup {
                known_networks: &["Office", "Home"],
                ..FakeSetup::default()
            });
            let nm = &fakes.nm;
            nm.update(true, false, Some("Office"));

            let variant = latest_variant();
            let mut rest_rig = start_rest_rig(root, &variant, "M8Wifi", BEFORE_SLOT);
            let client = rest_rig.rig.daemon.client.clone();

            rest_rig.rest.stop();
            let avail_down = client.check_availability(true).expect("CheckAvailability");
            assert!(
                avail_down.destinations.iter().all(|d| !d.reachable),
                "precondition: destination cached unreachable on Office Wi-Fi"
            );

            rest_rig.rig.clock.set(SLOT_1);
            rest_rig.wait_pending_unreachable();
            wait_for_backoff_attempt(
                &rest_rig.rig.daemon.state_dir,
                &rest_rig.backup_id,
                1,
                Duration::from_secs(10),
            );
            let stuck = client.get_state().expect("GetState");
            assert!(
                !backup_summary(&stuck, &rest_rig.backup_id)
                    .availability
                    .available,
                "precondition: Back Up Now disabled while unreachable"
            );

            rest_rig.restart_rest_server();
            nm.update(true, false, Some("Home"));

            let recovered = wait_for_state(&client, Duration::from_secs(15), "recovered", |s| {
                dest_summary(s, &rest_rig.dest_id).availability.reachable
                    && backup_summary(s, &rest_rig.backup_id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
            });
            assert!(
                dest_summary(&recovered, &rest_rig.dest_id)
                    .availability
                    .reachable,
                "destination must become reachable after Wi-Fi switch"
            );
            assert!(
                backup_summary(&recovered, &rest_rig.backup_id)
                    .availability
                    .available,
                "backup availability must be restored after Wi-Fi switch"
            );
            rest_rig.rig.daemon.stop();
        },
    );
}

/// #555-1: `network_metered` transition while staying `network_connected == true` re-probes
/// destinations, and rapid NetworkManager flaps within 60 s are debounced.
#[test]
fn m8_metered_transition_while_online_reprobes_with_debounce() {
    run_isolated_test(
        "m8_metered_transition_while_online_reprobes_with_debounce",
        "KESTIC_M8_555_METERED_INNER",
        |root| {
            let fakes = StdFakes::start_with(FakeSetup {
                known_networks: &["Hotspot"],
                ..FakeSetup::default()
            });
            let nm = &fakes.nm;
            nm.update(true, true, Some("Hotspot"));

            let variant = latest_variant();
            let mut rest_rig = start_rest_rig(
                root,
                &variant,
                "M8Meter",
                datetime!(2026-12-01 07:00:00 UTC),
            );
            let client = rest_rig.rig.daemon.client.clone();

            rest_rig.rest.stop();
            let avail_down = client.check_availability(true).expect("CheckAvailability");
            assert!(
                avail_down.destinations.iter().all(|d| !d.reachable),
                "precondition: unreachable on metered connection"
            );

            rest_rig.restart_rest_server();
            rest_rig.rig.clock.advance(Duration::from_secs(5));
            nm.update(true, false, Some("Hotspot"));
            let after_unmetered =
                wait_for_state(&client, Duration::from_secs(10), "reachable", |s| {
                    dest_summary(s, &rest_rig.dest_id).availability.reachable
                });
            let checked_at_switch = dest_summary(&after_unmetered, &rest_rig.dest_id)
                .availability
                .checked_at_unix;

            rest_rig.rest.stop();
            rest_rig.rig.clock.advance(Duration::from_secs(20));
            nm.update(true, true, Some("Hotspot"));
            rest_rig.rig.clock.wait_ticks(2);
            let after_flap = client.get_state().expect("GetState");
            let avail_after_flap = &dest_summary(&after_flap, &rest_rig.dest_id).availability;
            assert!(
                avail_after_flap.reachable,
                "rapid flap within 60 s must be debounced"
            );
            assert_eq!(
                avail_after_flap.checked_at_unix, checked_at_switch,
                "debounced flap must not update probe timestamp"
            );
            rest_rig.rig.daemon.stop();
        },
    );
}

fn real_program(name: &str) -> PathBuf {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .filter(|dir| !dir.ends_with(SYSTEM_PROGRAMS_DIR))
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("{name} in PATH"))
}

fn install_keyscan_spy(root: &Path) -> PathBuf {
    let programs = root.join(SYSTEM_PROGRAMS_DIR);
    fs::create_dir_all(&programs).expect("mkdir system-programs");
    let log = root.join("keyscan-calls.log");
    let real = real_program("ssh-keyscan");
    write_executable(
        &programs.join("ssh-keyscan"),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
            log.display(),
            real.display()
        ),
    );
    log
}

fn keyscan_call_count(log: &Path) -> usize {
    fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .count()
}

fn clear_log(log: &Path) {
    let _ = fs::remove_file(log);
}

fn trust_and_add_sftp(client: &KesticClient, dest: &Destination, password: &str) {
    let tested = trust_sftp_host_key_if_unknown(client, dest, "init");
    if tested.error_kind != Some(ConnectionTestCode::UnknownHostKey) {
        assert!(tested.ok, "unexpected connection test failure: {tested:?}");
    }
    client
        .add_destination(dest, "init", password, &BackendSecrets::default())
        .expect("AddDestination");
}

/// #195 R1: SFTP backup runs verify the host key at most once.
#[test]
fn r1_sftp_backup_verifies_host_key_at_most_once() {
    run_isolated_test_with_system_programs(
        "r1_sftp_backup_verifies_host_key_at_most_once",
        "KESTIC_M7_195_R1_INNER",
        |root| {
            let variant = latest_variant();
            let keyscan_log = install_keyscan_spy(root);

            let dir = root.join(variant.sub("sftp-once"));
            let mut server = SftpServerGuard::start(&dir.join("sshd"));
            let wrapper = ResticWrapper::create(&dir.join("wrapper"), &variant.bin);
            let sub = variant.sub("sftp-once");
            let bus = variant.bus_name("sftp-once");
            let opts = TestDaemonOpts {
                ssh_config: Some(server.ssh_config.clone()),
                enable_meta_snapshots: true,
                ..TestDaemonOpts::on_request(&sub, &bus, &wrapper.path)
            };
            let daemon = spawn_test_daemon(root, opts);

            let repo_dir = dir.join("repo");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            let dest = sftp_destination("SFTP-Once", &server, &repo_dir);
            let pw = strong_password();
            trust_and_add_sftp(&daemon.client, &dest, &pw);

            let src_dir = dir.join("src");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            fs::write(src_dir.join("hello.txt"), b"hello sftp\n").expect("write src");
            let backup =
                Backup::new("SFTP Backup", Source::folder(src_dir), dest.id).expect("backup");
            daemon.client.add_backup(&backup).expect("AddBackup");

            clear_log(&keyscan_log);
            clear_log(&wrapper.log);
            daemon
                .client
                .start_backup(backup.id.as_str())
                .expect("StartBackup (a)");
            let ok_state =
                wait_for_state(&daemon.client, Duration::from_secs(30), "backup ok", |s| {
                    backup_summary(s, &backup.id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                });
            let calls_a = keyscan_call_count(&keyscan_log);
            assert_eq!(
                calls_a, 1,
                "(a) expected exactly 1 ssh-keyscan per backup run, got {calls_a}; state={ok_state:?}"
            );

            server.change_host_key();
            clear_log(&keyscan_log);
            clear_log(&wrapper.log);
            daemon
                .client
                .start_backup(backup.id.as_str())
                .expect("StartBackup (b)");
            let err_state = wait_for_state(
                &daemon.client,
                Duration::from_secs(20),
                "host key changed",
                |s| {
                    backup_summary(s, &backup.id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.error_kind() == Some(ErrorKind::HostKeyChanged))
                },
            );
            let calls_b = keyscan_call_count(&keyscan_log);
            let backup_ran = fs::read_to_string(&wrapper.log)
                .unwrap_or_default()
                .lines()
                .any(|line| line.split_whitespace().nth(2) == Some("backup"));
            assert!(
                !backup_ran,
                "(b) restic backup must not start on changed host key"
            );
            assert_eq!(
                calls_b, 1,
                "(b) expected exactly 1 ssh-keyscan on changed host key, got {calls_b}; state={err_state:?}"
            );

            server.stop();
            clear_log(&keyscan_log);
            let err = daemon
                .client
                .start_backup(backup.id.as_str())
                .expect_err("(c) stopped sshd must block start_backup");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.ManualRunBlocked");
            let calls_c = keyscan_call_count(&keyscan_log);
            assert!(
                calls_c <= 1,
                "(c) unreachable SFTP server must invoke ssh-keyscan at most once, got {calls_c}"
            );
            daemon.stop();
        },
    );
}

/// Creates a restic wrapper that synchronizes `expected` concurrent `cat` invocations at a
/// filesystem barrier and records `barrier_met` if all `expected` overlapped simultaneously.
fn install_barrier_cat_restic_wrapper(
    dir: &Path,
    real_restic: &Path,
    barrier_dir: &Path,
    met_file: &Path,
    expected: usize,
) -> PathBuf {
    fs::create_dir_all(dir).expect("mkdir barrier wrapper");
    fs::create_dir_all(barrier_dir).expect("mkdir barrier");
    let wrapper = dir.join("restic-barrier-cat.sh");
    write_executable(
        &wrapper,
        &format!(
            "#!/bin/sh\nfor arg in \"$@\"; do\n  if [ \"$arg\" = \"cat\" ]; then\n    touch '{bdir}/entered.'\"$$\"\n    i=0\n    while [ \"$(ls -1 '{bdir}' | wc -l)\" -lt {expected} ] && [ \"$i\" -lt 250 ]; do\n      sleep 0.02\n      i=$((i + 1))\n    done\n    if [ \"$(ls -1 '{bdir}' | wc -l)\" -ge {expected} ]; then\n      touch '{met}'\n    else\n      rm -f '{bdir}/entered.'\"$$\"\n    fi\n    break\n  fi\ndone\nexec '{real}' \"$@\"\n",
            bdir = barrier_dir.display(),
            met = met_file.display(),
            real = real_restic.display()
        ),
    );
    wrapper
}

/// #195 R2: background restic availability checks run concurrently without `ssh-keyscan`, and
/// each `DestinationId` receives its matching reachability result.
#[test]
fn r2_concurrent_availability_skips_keyscan_and_maps_ids() {
    run_isolated_test_with_system_programs(
        "r2_concurrent_availability_skips_keyscan_and_maps_ids",
        "KESTIC_M7_195_R2_INNER",
        |root| {
            let variant: ResticVariant = latest_variant();
            let keyscan_log = install_keyscan_spy(root);

            let dir = root.join(variant.sub("avail-conc"));
            let server_ok = SftpServerGuard::start(&dir.join("sshd-ok"));
            let mut server_down = SftpServerGuard::start(&dir.join("sshd-down"));

            let barrier_dir = dir.join("cat-barrier");
            let barrier_met = dir.join("barrier-met");
            let barrier_restic = install_barrier_cat_restic_wrapper(
                &dir.join("barrier-bin"),
                &variant.bin,
                &barrier_dir,
                &barrier_met,
                4,
            );
            let wrapper = ResticWrapper::create(&dir.join("wrapper"), &barrier_restic);

            let combined_ssh_config = dir.join("combined_ssh_config");
            let cfg_ok = fs::read_to_string(&server_ok.ssh_config).expect("read ssh_config ok");
            let cfg_down =
                fs::read_to_string(&server_down.ssh_config).expect("read ssh_config down");
            fs::write(&combined_ssh_config, format!("{cfg_ok}\n{cfg_down}\n"))
                .expect("write combined ssh_config");

            let sub = variant.sub("avail-conc");
            let bus = variant.bus_name("avail-conc");
            let t0 = datetime!(2026-12-01 10:00:00 UTC);
            let clock = Arc::new(TickClock::new(t0));
            let opts = TestDaemonOpts {
                ssh_config: Some(combined_ssh_config),
                ..TestDaemonOpts::on_request(&sub, &bus, &wrapper.path)
            };
            let opts = TestDaemonOpts {
                clock: Arc::clone(&clock) as _,
                ..opts
            };
            let daemon = spawn_test_daemon(root, opts);
            let pw = strong_password();

            let mut ok_ids = Vec::new();
            for i in 1..=3 {
                let repo = dir.join(format!("repo-ok-{i}"));
                fs::create_dir_all(&repo).expect("mkdir repo ok");
                let dest = sftp_destination(&format!("SFTP-OK-{i}"), &server_ok, &repo);
                trust_and_add_sftp(&daemon.client, &dest, &pw);
                ok_ids.push(dest.id);
            }
            let repo_down = dir.join("repo-down");
            fs::create_dir_all(&repo_down).expect("mkdir repo down");
            let dest_down = sftp_destination("SFTP-DOWN", &server_down, &repo_down);
            trust_and_add_sftp(&daemon.client, &dest_down, &pw);

            server_down.stop();

            // Clear barrier entries created during setup if any, then advance clock for check.
            let _ = fs::remove_dir_all(&barrier_dir);
            fs::create_dir_all(&barrier_dir).expect("recreate barrier");
            let _ = fs::remove_file(&barrier_met);
            clear_log(&keyscan_log);
            let check_ts = t0 + time::Duration::seconds(5);
            clock.set(check_ts);

            let avail = daemon
                .client
                .check_availability(true)
                .expect("CheckAvailability");
            assert_eq!(avail.destinations.len(), 4);

            let state = wait_for_state(
                &daemon.client,
                Duration::from_secs(10),
                "concurrent availability",
                |s| {
                    let all_ok = ok_ids.iter().all(|id| {
                        let a = &dest_summary(s, id).availability;
                        a.reachable && a.checked_at_unix >= check_ts.unix_timestamp()
                    });
                    let down_ok = {
                        let a = &dest_summary(s, &dest_down.id).availability;
                        !a.reachable && a.checked_at_unix >= check_ts.unix_timestamp()
                    };
                    all_ok && down_ok
                },
            );
            let keyscan_calls = keyscan_call_count(&keyscan_log);

            assert!(
                barrier_met.is_file(),
                "(a) expected all 4 availability checks to overlap at the barrier concurrently"
            );
            assert_eq!(
                keyscan_calls, 0,
                "(b) expected 0 ssh-keyscan calls during background availability checks, got {keyscan_calls}"
            );
            for id in &ok_ids {
                assert!(
                    dest_summary(&state, id).availability.reachable,
                    "(c) reachable destination {id} marked unreachable"
                );
            }
            assert!(
                !dest_summary(&state, &dest_down.id).availability.reachable,
                "(c) stopped destination {} marked reachable",
                dest_down.id
            );
            daemon.stop();
        },
    );
}

/// #195 R3: `ProxyJump` SFTP destination is treated as reachable without `ssh-keyscan`.
#[test]
fn r3_proxy_jump_availability_is_reachable_without_keyscan() {
    run_isolated_test_with_system_programs(
        "r3_proxy_jump_availability_is_reachable_without_keyscan",
        "KESTIC_M7_195_R3_INNER",
        |root| {
            let variant = latest_variant();
            let keyscan_log = install_keyscan_spy(root);

            let dir = root.join(variant.sub("proxy-jump"));
            let mut server = SftpServerGuard::start(&dir.join("sshd"));
            let wrapper = ResticWrapper::create(&dir.join("wrapper"), &variant.bin);
            let ssh_cfg = dir.join("jump_ssh_config");
            fs::copy(&server.ssh_config, &ssh_cfg).expect("copy ssh_config");

            let sub = variant.sub("proxy-jump");
            let bus = variant.bus_name("proxy-jump");
            let opts = TestDaemonOpts {
                ssh_config: Some(ssh_cfg.clone()),
                ..TestDaemonOpts::on_request(&sub, &bus, &wrapper.path)
            };
            let daemon = spawn_test_daemon(root, opts);

            let repo_dir = dir.join("repo");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            let dest = sftp_destination("SFTP-Jump", &server, &repo_dir);
            let pw = strong_password();
            trust_and_add_sftp(&daemon.client, &dest, &pw);

            server.stop();
            let avail_down = daemon
                .client
                .check_availability(true)
                .expect("CheckAvailability (down)");
            assert_eq!(avail_down.destinations.len(), 1);
            wait_for_state(
                &daemon.client,
                Duration::from_secs(10),
                "SFTP unreachable",
                |s| !dest_summary(s, &dest.id).availability.reachable,
            );

            let orig_cfg = fs::read_to_string(&ssh_cfg).expect("read ssh_config");
            fs::write(
                &ssh_cfg,
                format!("Host *\n  ProxyJump gateway.invalid\n{orig_cfg}"),
            )
            .expect("write ProxyJump ssh_config");

            clear_log(&keyscan_log);
            let avail_jump = daemon
                .client
                .check_availability(true)
                .expect("CheckAvailability (ProxyJump)");
            assert_eq!(avail_jump.destinations.len(), 1);
            let state = wait_for_state(
                &daemon.client,
                Duration::from_secs(10),
                "ProxyJump availability",
                |s| dest_summary(s, &dest.id).availability.reachable,
            );
            assert!(
                dest_summary(&state, &dest.id).availability.reachable,
                "ProxyJump SFTP destination must be treated as reachable"
            );
            assert_eq!(
                keyscan_call_count(&keyscan_log),
                0,
                "background availability must not invoke ssh-keyscan"
            );
            daemon.stop();
        },
    );
}
