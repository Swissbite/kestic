// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn is_resident(n: &Notification) -> bool {
    n.hints.contains(&Hint::Resident(true))
}

/// AC-M6-25-2: a failed maintenance and a failed restore are errors, so (a) urgency
/// `Normal` and (b) they stay (`resident`, no expiry); (c) a finished restore expires.
#[test]
fn ac_m6_25_2_maintenance_and_restore_errors_stay_finished_restore_expires() {
    for event in [KesticEvent::MaintenanceFailed, KesticEvent::RestoreFailed] {
        let n = event_notification(event, "s", "b", &[]);
        assert!(
            n.hints.contains(&Hint::Urgency(Urgency::Normal)),
            "(a) {event:?}: urgency Normal"
        );
        assert!(is_resident(&n), "(b) {event:?}: resident");
        assert_eq!(n.timeout, Timeout::Never, "(b) {event:?}: no expiry");
    }
    let finished = event_notification(KesticEvent::RestoreFinished, "s", "b", &[]);
    assert!(
        !is_resident(&finished),
        "(c) finished restore: not resident"
    );
    assert_eq!(
        finished.timeout,
        Timeout::Default,
        "(c) finished restore: server default expiry"
    );
}

/// AC-M6-25-2: errors and overdue backups stay; warnings, updates, refused manual starts
/// and finished restores expire.
#[test]
fn ac_m6_25_2_lifetime_of_every_event() {
    let expected = [
        (KesticEvent::BackupFailed, Lifetime::Persistent),
        (KesticEvent::BackupOverdue, Lifetime::Persistent),
        (KesticEvent::MaintenanceFailed, Lifetime::Persistent),
        (KesticEvent::RestoreFailed, Lifetime::Persistent),
        (KesticEvent::BackupWarning, Lifetime::Transient),
        (KesticEvent::UnpluggedReminder, Lifetime::Transient),
        (KesticEvent::ResticUpdateAvailable, Lifetime::Transient),
        (KesticEvent::ManualRunBlocked, Lifetime::Transient),
        (KesticEvent::RestoreFinished, Lifetime::Transient),
        (KesticEvent::RemovableBackupFinished, Lifetime::Transient),
        (KesticEvent::CloseHint, Lifetime::Transient),
    ];
    for (event, lifetime) in expected {
        assert_eq!(event.lifetime(), lifetime, "{event:?}");
    }
}

/// A failed restore keeps the notifyrc event of a finished restore.
#[test]
fn restore_failed_uses_the_restore_finished_event() {
    assert_eq!(KesticEvent::RestoreFailed.as_str(), "RestoreFinished");
}

/// AC-M6-25-3 (a) at most two buttons on every notification; (c) the second one is the action
/// from the error table when the run offers one, else «Retry» (failed backup, overdue);
/// failed maintenance offers «Details» only, a warning «Details» plus its action.
#[test]
fn ac_m6_25_3_a_c_buttons_per_event() {
    let fix = RecoveryAction::UpdateStoredPassword;
    let cases = [
        (
            "failed backup with an action",
            failed_backup_actions("r1", "b1", Some(fix)),
            vec![
                NotificationAction::ShowRun("r1".into()),
                NotificationAction::FixRun {
                    run_id: "r1".into(),
                    action: fix,
                },
            ],
        ),
        (
            "failed backup without an action",
            failed_backup_actions("r1", "b1", None),
            vec![
                NotificationAction::ShowRun("r1".into()),
                NotificationAction::RetryBackup("b1".into()),
            ],
        ),
        (
            "overdue backup",
            overdue_actions("b1"),
            vec![
                NotificationAction::ShowBackup("b1".into()),
                NotificationAction::RetryBackup("b1".into()),
            ],
        ),
        (
            "failed maintenance",
            maintenance_actions("r2"),
            vec![NotificationAction::ShowRun("r2".into())],
        ),
        (
            "warning with an action",
            warning_actions("r3", Some(RecoveryAction::AddToExcludes)),
            vec![
                NotificationAction::ShowRun("r3".into()),
                NotificationAction::FixRun {
                    run_id: "r3".into(),
                    action: RecoveryAction::AddToExcludes,
                },
            ],
        ),
        (
            "warning without an action",
            warning_actions("r3", None),
            vec![NotificationAction::ShowRun("r3".into())],
        ),
    ];
    for (what, actions, expected) in cases {
        assert!(actions.len() <= 2, "(a) {what}: at most two: {actions:?}");
        assert_eq!(actions, expected, "(c) {what}");
    }
}

/// AC-M6-25-3 (b) «Details» opens the run detail (error) or the backup detail (overdue);
/// (c) «Retry» starts the backup, the action from the error table opens the run detail that
/// carries it out.
#[test]
fn ac_m6_25_3_b_c_buttons_lead_to_daemon_actions() {
    assert_eq!(
        NotificationAction::ShowRun("r1".into()).tray_action(),
        TrayAction::OpenRun {
            run_id: "r1".into(),
            fix: false
        },
        "(b) run detail"
    );
    assert_eq!(
        NotificationAction::ShowBackup("b1".into()).tray_action(),
        TrayAction::OpenBackup("b1".into()),
        "(b) backup detail"
    );
    assert_eq!(
        NotificationAction::RetryBackup("b1".into()).tray_action(),
        TrayAction::StartBackup("b1".into()),
        "(c) retry starts the backup"
    );
    assert_eq!(
        NotificationAction::FixRun {
            run_id: "r1".into(),
            action: RecoveryAction::UpdateStoredPassword
        }
        .tray_action(),
        TrayAction::OpenRun {
            run_id: "r1".into(),
            fix: true
        },
        "(c) the action from the error table"
    );
}

/// AC-M6-25-3: the buttons go on the wire as key and label pairs.
#[test]
fn ac_m6_25_3_buttons_are_sent_as_key_and_label() {
    let n = event_notification(
        KesticEvent::BackupFailed,
        "s",
        "b",
        &failed_backup_actions("r1", "b1", None),
    );
    assert_eq!(
        n.actions,
        vec!["details", "Details", "retry", "Retry"],
        "keys and labels alternate"
    );
}

/// #836 SF-2: `InMemoryNotificationSink::send_event` records and returns `Ok(id >= 1)`, and
/// `send_configured` returns `Ok(0)` without recording when the event is disabled.
#[test]
fn sf2_in_memory_sink_send_event_returns_nonzero_and_send_configured_respects_disabled() {
    let sink = InMemoryNotificationSink::new();
    let id1 = sink
        .send_event(KesticEvent::CloseHint, "Keep running", "")
        .expect("send_event ok");
    assert!(id1 >= 1, "send_event must return id >= 1, got {id1}");

    use kestic_core::model::NotificationSettings;
    let disabled = NotificationSettings {
        on_error: false,
        ..NotificationSettings::default()
    };
    let id_disabled = sink
        .send_configured(&disabled, KesticEvent::BackupFailed, "s", "b", &[])
        .expect("disabled ok");
    assert_eq!(id_disabled, 0);
    let recorded = sink.snapshot();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].event, KesticEvent::CloseHint);
    assert!(recorded[0].actions.is_empty());
}
