// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

/// AC-M5-05-7 (a), (b): an `UpdateDestination` that found another repository after a passed
/// test is not «saved» but shown as another backup destination.
#[test]
fn ac_m5_05_7_refused_update_is_shown_as_other_repository() {
    assert_eq!(update_refusal(DestinationUpdateOutcome::Saved), None);
    assert_eq!(
        update_refusal(DestinationUpdateOutcome::OtherRepository),
        Some(ConnectionTestCode::OtherRepository)
    );
}
