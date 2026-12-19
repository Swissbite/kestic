// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{format_blocking_message, should_retain_cached_state};
use time::OffsetDateTime;

/// AC-M7-701-1 (a), (b): When the daemon becomes unreachable or enters a blocking state after
/// receiving valid daemon state (`last_state_at`), cached state remains readable instead of
/// being wiped and `blocking_message` includes a localized stale timestamp («As of: %1»).
#[test]
fn ac_m7_701_1_stale_marker_and_cached_state_retention() {
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_300).expect("now");
    let last_state_at = OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("last");

    // (a) Cached state is retained whenever a prior valid state exists, even when unreachable.
    assert!(
        should_retain_cached_state(false, true),
        "(a) cached state must remain readable when daemon is unreachable"
    );
    assert!(
        !should_retain_cached_state(false, false),
        "(a) no cached state to retain before first fetch"
    );

    // (b) Without last_state_at, base message is returned unchanged.
    assert_eq!(
        format_blocking_message("The background service is not running.", None, now),
        "The background service is not running.",
        "(b) without last_state_at no stale marker is appended"
    );

    // (b) With last_state_at (5 minutes ago), «As of: 5 minutes ago» is appended.
    let msg = format_blocking_message(
        "The password store (KWallet) is locked.",
        Some(last_state_at),
        now,
    );
    assert!(
        msg.contains("The password store (KWallet) is locked."),
        "(b) base blocking message missing: {msg}"
    );
    assert!(
        msg.contains("As of: 5 minutes ago"),
        "(b) stale timestamp missing: {msg}"
    );
}
