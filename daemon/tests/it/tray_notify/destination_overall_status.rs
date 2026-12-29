// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Overall status kind and System Tray state for headline destination problems
//! (`AC-M19-875-1`, `AC-M19-875-2`, `AC-M19-875-3`).

use crate::common;

use common::daemon_rig::DaemonRig;
use common::fakes::DesktopFakes;
use common::isolation::latest_variant;
use common::state_wait::{backup_summary, dest_summary, wait_for_state};
use common::{fetch_dbusmenu_items, read_sni_string_prop, run_isolated_test, wait_for_sni_service};
use kestic_core::model::{MaintenanceEntrySchedule, RunStatus, Schedule, TimeOfDay};
use kestic_daemon::dbus_api::OverallStatusKind;
use kestic_daemon::tray::TrayStatus;
use kestic_test_support::wait::wait_for_value;
use std::time::Duration;
use time::macros::datetime;

fn wait_for_sni_status(
    conn: &zbus::Connection,
    sni_service: &str,
    expected_status: &str,
    expected_overlay: &str,
    label: &str,
) {
    let (status, overlay) = wait_for_value(
        Duration::from_secs(5),
        &format!("[{label}] SNI ({expected_status}, {expected_overlay:?})"),
        || {
            (
                read_sni_string_prop(conn, sni_service, "Status"),
                read_sni_string_prop(conn, sni_service, "OverlayIconName"),
            )
        },
        |(status, overlay)| status == expected_status && overlay == expected_overlay,
    );
    assert_eq!(status, expected_status, "[{label}] SNI Status");
    assert_eq!(overlay, expected_overlay, "[{label}] SNI OverlayIconName");
}

fn headline_of(state: &kestic_daemon::dbus_api::DaemonStateDto) -> String {
    kestic_i18n::messages::overall_headline(
        &state
            .overall
            .counts(state.backups.len(), &state.destinations),
        state.overall.active_run_info().as_ref(),
        None,
    )
    .english()
}

fn subtitle_of(state: &kestic_daemon::dbus_api::DaemonStateDto) -> Option<String> {
    kestic_i18n::messages::overall_subtitle(
        &state
            .overall
            .counts(state.backups.len(), &state.destinations),
        state.overall.active_run_info().as_ref(),
    )
    .map(|m| m.english())
}

fn assert_overall_and_sni(
    client: &kestic_daemon::dbus_api::KesticClient,
    sni_service: &str,
    state: &kestic_daemon::dbus_api::DaemonStateDto,
    expected_kind: OverallStatusKind,
    expected_tray: TrayStatus,
    expected_overlay: &str,
    label: &str,
) {
    assert_eq!(state.overall.kind, expected_kind, "[{label}] overall.kind");
    let wire = serde_json::to_value(&state.overall).expect("serialize OverallStatusDto");
    let sni_status = match expected_tray {
        TrayStatus::Passive => "Passive",
        TrayStatus::Active => "Active",
        TrayStatus::NeedsAttention => "NeedsAttention",
    };
    assert_eq!(
        wire["tray_status"].as_str(),
        Some(sni_status),
        "[{label}] OverallStatusDto.tray_status"
    );
    assert_eq!(
        wire["overlay_icon"].as_str(),
        Some(expected_overlay),
        "[{label}] OverallStatusDto.overlay_icon"
    );
    wait_for_sni_status(
        client.connection(),
        sni_service,
        sni_status,
        expected_overlay,
        label,
    );
}

fn assert_tray_menu_contains(
    client: &kestic_daemon::dbus_api::KesticClient,
    sni_service: &str,
    expected: &str,
    label: &str,
) {
    let labels: Vec<String> = fetch_dbusmenu_items(client.connection(), sni_service)
        .into_iter()
        .map(|m| m.label)
        .collect();
    assert!(
        labels.iter().any(|l| l == expected),
        "[{label}] tray menu missing {expected:?}: {labels:?}"
    );
}

/// AC-M19-875-1, AC-M19-875-2, AC-M19-875-3: headline destination problems promote overall status
/// to `Warning`, tray `Active`, and overlay `"state-warning"` (including over `ManualOnly`, `Ok`,
/// and a concurrent active run), while backup errors still take precedence and a missing recovery
/// kit alone stays `Passive` with an empty overlay.
#[test]
fn ac_m19_875_destination_problem_overall_kind_and_tray_status() {
    run_isolated_test(
        "ac_m19_875_destination_problem_overall_kind_and_tray_status",
        "KESTIC_M19_875_OVERALL_STATUS_INNER",
        |root| {
            let fakes = DesktopFakes::start();
            let rig = DaemonRig::start(
                root,
                &latest_variant(),
                "M19OverallStatus",
                datetime!(2026-12-01 12:00:00 UTC),
                |o| {
                    o.enable_monitors = false;
                },
            );
            let client = &rig.daemon.client;
            let sni_service = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));

            // Phase 1 (AC-M19-875-3): ManualOnly backup Ok + second destination with only a
            // missing recovery kit stays ManualOnly / Passive / "".
            let manual_fx = rig.add_backup("ManualDocs", |b| {
                b.schedule = Schedule::ManualOnly;
            });
            client
                .start_backup(&manual_fx.backup_id_str)
                .expect("start manual backup");
            let check_dest = rig.add_destination("CheckZiel", |d| {
                d.maintenance.check = MaintenanceEntrySchedule::Daily {
                    time: TimeOfDay::new(13, 0).expect("valid time"),
                };
            });
            let manual_ok = wait_for_state(client, Duration::from_secs(15), "manual ok", |s| {
                s.backups
                    .iter()
                    .any(|b| b.backup.id == manual_fx.backup.id && b.last_success_at_unix.is_some())
            });
            assert_overall_and_sni(
                client,
                &sni_service,
                &manual_ok,
                OverallStatusKind::ManualOnly,
                TrayStatus::Passive,
                "",
                "manual-missing-kit",
            );
            assert_eq!(
                headline_of(&manual_ok),
                "All data backed up",
                "AC-M19-875-3: missing recovery kit leaves headline unchanged"
            );

            // Phase 2 (AC-M19-875-1): failed check on CheckZiel while only ManualOnly backup is Ok.
            rig.wrapper.fail("check", 1, "check failed");
            client
                .run_destination_maintenance(check_dest.id.as_str())
                .expect("run maintenance");
            let manual_warn =
                wait_for_state(client, Duration::from_secs(15), "check failed", |s| {
                    dest_summary(s, &check_dest.id)
                        .last_maintenance_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Error)
                });
            assert_overall_and_sni(
                client,
                &sni_service,
                &manual_warn,
                OverallStatusKind::Warning,
                TrayStatus::Active,
                "state-warning",
                "manual-dest-problem",
            );
            assert_eq!(headline_of(&manual_warn), "1 destination has a problem");
            assert_tray_menu_contains(
                client,
                &sni_service,
                "1 destination has a problem",
                "manual-dest-problem",
            );

            // Phase 3 (AC-M19-875-1): scheduled Daily backup Ok + failed check on CheckZiel.
            let daily_fx = rig.add_backup("DailyDocs", |_| {});
            client
                .start_backup(&daily_fx.backup_id_str)
                .expect("start daily backup");
            let daily_warn = wait_for_state(client, Duration::from_secs(15), "daily ok", |s| {
                s.backups
                    .iter()
                    .any(|b| b.backup.id == daily_fx.backup.id && b.last_success_at_unix.is_some())
            });
            assert_overall_and_sni(
                client,
                &sni_service,
                &daily_warn,
                OverallStatusKind::Warning,
                TrayStatus::Active,
                "state-warning",
                "ok-dest-problem",
            );
            assert_eq!(headline_of(&daily_warn), "1 destination has a problem");
            assert_tray_menu_contains(
                client,
                &sni_service,
                "1 destination has a problem",
                "ok-dest-problem",
            );

            // Phase 4 (AC-M19-875-1): active backup run alongside destination problem keeps
            // Warning / state-warning overlay and emits running subtitle.
            rig.wrapper.hold("backup");
            client
                .start_backup(&daily_fx.backup_id_str)
                .expect("start held backup");
            let running_warn =
                wait_for_state(client, Duration::from_secs(15), "backup active", |s| {
                    s.overall.active_run_progress.is_some()
                });
            assert_overall_and_sni(
                client,
                &sni_service,
                &running_warn,
                OverallStatusKind::Warning,
                TrayStatus::Active,
                "state-warning",
                "running-dest-problem",
            );
            assert_eq!(headline_of(&running_warn), "1 destination has a problem");
            assert!(
                subtitle_of(&running_warn).is_some_and(|sub| sub.contains("Currently running:")),
                "AC-M19-875-1: expected running subtitle alongside destination problem"
            );
            rig.wrapper.release("backup");
            wait_for_state(client, Duration::from_secs(15), "backup finished", |s| {
                s.overall.active_run_progress.is_none()
            });

            // Phase 5 (AC-M19-875-2): failed backup overrides destination problem.
            rig.wrapper.fail("backup", 1, "backup failed");
            client
                .start_backup(&daily_fx.backup_id_str)
                .expect("start failing backup");
            let err_state = wait_for_state(client, Duration::from_secs(15), "backup error", |s| {
                backup_summary(s, &daily_fx.backup.id).has_error
            });
            assert_overall_and_sni(
                client,
                &sni_service,
                &err_state,
                OverallStatusKind::Error,
                TrayStatus::NeedsAttention,
                "state-error",
                "error-overrides-dest-problem",
            );
            assert_eq!(headline_of(&err_state), "1 backup failed");

            rig.daemon.stop();
        },
    );
}
