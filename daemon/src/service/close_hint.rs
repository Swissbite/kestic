// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The one-time hint on the first close of the window: closing the window does not stop the
//! backups, which a user who closes it learns once from a desktop notification.

use super::state::DaemonCore;
use crate::i18n::i18n;
use crate::notifications::KesticEvent;
use kestic_core::sync::LockUnpoisoned;
use std::sync::{Arc, Mutex};
use std::thread;

/// The GUI's window closed: sends the hint unless it was shown before, on a worker thread so
/// a slow notification server does not hold the daemon lock. The hint counts as shown only once
/// the notification server took it, so a session without one does not use it up.
pub(crate) fn window_closed(core: &Arc<Mutex<DaemonCore>>) {
    let notif_sink = {
        let mut guard = core.lock_unpoisoned();
        if guard.close_hint_in_flight {
            return;
        }
        match guard.history.close_hint_shown() {
            Ok(false) => {}
            Ok(true) => return,
            Err(err) => {
                eprintln!("kestic-daemon: could not read whether the close hint was shown: {err}");
                return;
            }
        }
        guard.close_hint_in_flight = true;
        Arc::clone(&guard.notification_sink)
    };
    let core = Arc::clone(core);
    thread::spawn(move || {
        let summary = String::from(i18n("Kestic keeps backing up in the background."));
        let sent = notif_sink.send_event(KesticEvent::CloseHint, &summary, "");
        let mut guard = core.lock_unpoisoned();
        guard.close_hint_in_flight = false;
        if matches!(sent, Ok(id) if id != 0)
            && let Err(err) = guard.history.set_close_hint_shown()
        {
            eprintln!("kestic-daemon: could not note that the close hint was shown: {err}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifications::{InMemoryNotificationSink, NotificationSink};
    use crate::service::state::{DaemonRunConfig, isolated_unit_run_config};
    use kestic_test_support::wait::wait_until_within;
    use std::time::Duration;

    /// #836 SF-2: `window_closed` routes `CloseHint` through `DaemonCore::notification_sink`
    /// and marks `close_hint_shown` once the sink returns `Ok(id >= 1)`.
    #[test]
    fn sf2_close_hint_routes_through_notification_sink_and_records_shown() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sink = Arc::new(InMemoryNotificationSink::new());
        let cfg = DaemonRunConfig {
            notification_sink: Some(Arc::clone(&sink) as Arc<dyn NotificationSink>),
            ..isolated_unit_run_config(dir.path())
        };
        let core = Arc::new(Mutex::new(DaemonCore::new(&cfg).expect("daemon core")));

        window_closed(&core);
        wait_until_within(Duration::from_secs(5), "close hint recorded", || {
            core.lock_unpoisoned()
                .history
                .close_hint_shown()
                .unwrap_or(false)
        });
        let recorded = sink.snapshot();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].event, KesticEvent::CloseHint);
    }
}
