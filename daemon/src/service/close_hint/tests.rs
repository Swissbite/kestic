// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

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
