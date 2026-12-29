// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

/// AC-M6-25-2: a restore that ends with an error sends the event that stays on screen; any
/// other end sends the one that expires.
#[test]
fn ac_m6_25_2_failed_restore_notifies_with_the_persistent_event() {
    assert_eq!(
        restore_finished_event(RunStatus::Error),
        KesticEvent::RestoreFailed
    );
    assert_eq!(
        restore_finished_event(RunStatus::Ok),
        KesticEvent::RestoreFinished
    );
    assert_eq!(
        restore_finished_event(RunStatus::Warning),
        KesticEvent::RestoreFinished
    );
}

/// #836 SF-2: `notify_restore_finished` routes through the supplied `NotificationSink`.
#[test]
fn sf2_notify_restore_finished_routes_through_notification_sink() {
    use crate::notifications::InMemoryNotificationSink;
    use kestic_core::clock::FakeClock;
    use kestic_core::model::DestinationKind;
    use time::macros::datetime;

    let sink = InMemoryNotificationSink::new();
    let clock = FakeClock::new(datetime!(2026-12-28 12:00:00 UTC));
    let dest = kestic_core::model::Destination::new(
        "Vault",
        DestinationKind::Local {
            path: std::path::PathBuf::from("/tmp/vault"),
        },
    )
    .expect("dest");
    let mut run = Run::new_restore(&clock, dest.id.clone(), None).expect("restore run");
    run.set_summary_message(Some("Restored 3 files".to_string()));
    run.finish_ok(&clock, Some(0)).expect("finish ok");
    notify_restore_finished(&sink, &dest.name, &run);
    let recorded = sink.snapshot();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].event, KesticEvent::RestoreFinished);
    assert_eq!(recorded[0].body, "Restored 3 files");
}
