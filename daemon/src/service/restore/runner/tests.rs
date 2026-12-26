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
