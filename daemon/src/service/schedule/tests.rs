// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::service::state::DaemonRunConfig;
use kestic_core::clock::{Clock, FakeClock};
use kestic_core::model::{
    Backup, Destination, DestinationKind, MaintenanceEntrySchedule, MaintenanceSchedule, Schedule,
    Source, TimeOfDay,
};
use kestic_core::secrets::InMemorySecretStore;
use time::macros::datetime;

/// AC-M6-36-9: `plan_scheduler_tick` treats a destination in `exclusive_claiming_destinations`
/// alone (without `claiming_destinations`) as busy and schedules neither backup nor maintenance.
#[test]
fn ac_m6_36_9_scheduler_skips_exclusive_claiming_destination() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo_dir = dir.path().join("repo");
    let src_dir = dir.path().join("src");
    std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
    std::fs::create_dir_all(&src_dir).expect("mkdir src");

    let clock = Arc::new(FakeClock::new(datetime!(2026-12-26 12:05:00 UTC)));
    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        clock: Arc::clone(&clock) as Arc<dyn Clock>,
        secret_store: Some(Arc::new(InMemorySecretStore::new())),
        enable_system_monitors: false,
        enable_scheduler: false,
        ..Default::default()
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    let mut dest =
        Destination::new("Vault", DestinationKind::Local { path: repo_dir }).expect("dest");
    dest.maintenance = MaintenanceSchedule {
        prune: MaintenanceEntrySchedule::Daily {
            time: TimeOfDay::new(12, 0).expect("valid time"),
        },
        check: MaintenanceEntrySchedule::Daily {
            time: TimeOfDay::new(12, 0).expect("valid time"),
        },
    };
    let mut backup = Backup::new("Docs", Source::folder(src_dir), dest.id.clone()).expect("backup");
    backup.schedule = Schedule::Daily {
        time: TimeOfDay::new(12, 0).expect("valid time"),
    };
    let mut next = core.config.clone();
    next.add_destination(dest.clone()).expect("add dest");
    next.backups.push(backup);
    core.persist_config(next).expect("persist config");
    core.ensure_baselines();
    // Move clock past the 12:00 daily boundary so both backup and maintenance are due.
    clock.advance(std::time::Duration::from_hours(24));
    core.claims
        .exclusive_claiming_destinations
        .insert(dest.id.clone());

    let plan = plan_scheduler_tick(&mut core);
    assert!(
        plan.actions.is_empty(),
        "exclusive_claiming_destinations must prevent scheduled backup/maintenance: {:?}",
        plan.actions.len()
    );
    assert!(
        !core.claims.scheduled_dispatch.contains_key(&dest.id),
        "destination must not enter scheduled_dispatch while exclusively claimed"
    );
}

/// #836 SF-2: `tick_scheduler_async` delivers overdue notices through `DaemonCore::notification_sink`.
#[test]
fn sf2_tick_scheduler_async_routes_overdue_notice_through_notification_sink() {
    use crate::notifications::{InMemoryNotificationSink, KesticEvent, NotificationSink};
    use crate::service::state::isolated_unit_run_config as isolated_run_config;
    use kestic_test_support::wait::wait_until_within;
    use std::time::Duration;

    let dir = tempfile::tempdir().expect("tempdir");
    let src_dir = dir.path().join("src");
    let repo_dir = dir.path().join("repo");
    std::fs::create_dir_all(&src_dir).expect("mkdir src");
    std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
    let sink = Arc::new(InMemoryNotificationSink::new());
    let clock = Arc::new(FakeClock::new(datetime!(2026-12-01 08:00:00 UTC)));
    let cfg = DaemonRunConfig {
        clock: Arc::clone(&clock) as Arc<dyn kestic_core::clock::Clock>,
        notification_sink: Some(Arc::clone(&sink) as Arc<dyn NotificationSink>),
        ..isolated_run_config(dir.path())
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    let dest = Destination::new("Vault", DestinationKind::Local { path: repo_dir }).expect("dest");
    let mut backup = Backup::new("Docs", Source::folder(&src_dir), dest.id.clone()).expect("bk");
    backup.schedule = Schedule::Daily {
        time: TimeOfDay::NOON,
    };
    backup.overdue_threshold = Some(1);
    let mut next = core.config.clone();
    next.destinations.push(dest);
    next.backups.push(backup);
    core.persist_config(next).expect("persist config");
    core.ensure_baselines();
    // Advance past 2 missed daily slots so an overdue notice fires.
    clock.advance(Duration::from_hours(48));
    let shared = Arc::new(Mutex::new(core));

    tick_scheduler_async(&shared);
    wait_until_within(Duration::from_secs(5), "overdue notice emitted", || {
        sink.snapshot()
            .iter()
            .any(|n| n.event == KesticEvent::BackupOverdue)
    });
}
