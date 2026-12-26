// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

/// `AddDestination` / `UpdateDestination` in mode `connect`: restic stopped after the time
/// limit means the destination is not reachable, not invalid input.
#[test]
fn not_responding_restic_is_an_unreachable_destination() {
    let err = map_destination_err(DestinationError::NotResponding(
        "restic did not finish within 15 s".to_string(),
    ));
    assert!(
        matches!(err, KesticServiceErr::DestinationUnreachable(_)),
        "restic that does not answer must map to an unreachable destination"
    );
}
