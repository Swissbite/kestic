// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The progress of a running backup or restore: stored on its active run, shown in the tray and
//! sent as `RunProgress`.

use crate::dbus_api::ActiveRunProgressDto;
use crate::dbus_server::emit_run_progress;
use crate::service::state::DaemonCore;
use kestic_core::model::RunId;
use kestic_core::sync::LockUnpoisoned;
use std::sync::Mutex;
use time::OffsetDateTime;
use zbus::Connection;

const IMMEDIATE_ERROR_LIMIT: u64 = 16;
const ERROR_PUBLISH_INTERVAL_MS: i128 = 250;

/// Whether a live stderr error update should be published right now (always for the first 16
/// errors, then paced at ≥ 250 ms via `Clock`).
pub(in crate::service) fn should_publish_error(
    errors: u64,
    last_published: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> bool {
    errors <= IMMEDIATE_ERROR_LIMIT
        || last_published
            .is_none_or(|last| (now - last).whole_milliseconds() >= ERROR_PUBLISH_INTERVAL_MS)
}

/// Lets `update` write the progress of the active run `run_id`, pushes the tray state and, once
/// the lock is released, sends `RunProgress`. Returns the progress, `None` when the run is no
/// longer active.
pub(in crate::service) fn publish_run_progress(
    shared: &Mutex<DaemonCore>,
    run_id: &RunId,
    conn: Option<&Connection>,
    update: impl FnOnce(&mut ActiveRunProgressDto),
) -> Option<ActiveRunProgressDto> {
    let progress = {
        let mut guard = shared.lock_unpoisoned();
        let progress = guard.claims.active_runs.get_mut(run_id).map(|entry| {
            update(&mut entry.progress);
            entry.progress.clone()
        });
        guard.push_tray_state();
        progress
    };
    if let (Some(conn), Some(progress)) = (conn, &progress) {
        emit_run_progress(conn, progress);
    }
    progress
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::Duration;
    use time::macros::datetime;

    #[test]
    fn ac_m9_155_2_error_publish_pacing() {
        let t0 = datetime!(2026-12-01 10:00:00 UTC);
        // Errors 1..=16 always publish even when the clock has not moved.
        for n in 1..=16 {
            assert!(
                should_publish_error(n, Some(t0), t0),
                "(c) error {n} must publish immediately"
            );
        }
        // Beyond 16, publish without a previous timestamp, skip before 250 ms, allow at 250 ms.
        assert!(
            should_publish_error(17, None, t0),
            "(c) error 17 without previous publish"
        );
        assert!(
            !should_publish_error(17, Some(t0), t0 + Duration::milliseconds(249)),
            "(c) error 17 at 249 ms must be paced"
        );
        assert!(
            should_publish_error(17, Some(t0), t0 + Duration::milliseconds(250)),
            "(c) error 17 at 250 ms must publish"
        );
    }
}
