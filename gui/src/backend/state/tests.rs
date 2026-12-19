// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{format_blocking_message, is_daemon_usable, should_retain_cached_state};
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
        format_blocking_message("The background service is not running.", true, None, now),
        "The background service is not running.",
        "(b) without last_state_at no stale marker is appended"
    );

    // (b) With stale=true and last_state_at (5 minutes ago), «As of: 5 minutes ago» is appended.
    let msg = format_blocking_message(
        "The background service is not running.",
        true,
        Some(last_state_at),
        now,
    );
    assert!(
        msg.contains("The background service is not running."),
        "(b) base blocking message missing: {msg}"
    );
    assert!(
        msg.contains("As of: 5 minutes ago"),
        "(b) stale timestamp missing: {msg}"
    );

    // (c) Issue #732 (#701): With stale=false (live secret_store_locked / restic_unavailable),
    // no stale «As of: %1» marker is appended even when last_state_at is known.
    let live_locked = format_blocking_message(
        "The password store (KWallet) is locked.",
        false,
        Some(last_state_at),
        now,
    );
    assert_eq!(
        live_locked, "The password store (KWallet) is locked.",
        "(c) live blocking banner must not append stale timestamp"
    );
}

/// Issue #732 (#701): `daemon_usable` stays false when unreachable or starting (`daemon_starting`)
/// and is true only when the daemon is reachable and not in a daemon-blocking state.
#[test]
fn issue_732_daemon_usable_blocks_starting_and_unreachable() {
    assert!(is_daemon_usable(true, ""), "(a) reachable + unblocked");
    assert!(
        is_daemon_usable(true, "secret_store_locked"),
        "(a) reachable + secret_store_locked"
    );
    assert!(
        is_daemon_usable(true, "restic_unavailable"),
        "(a) reachable + restic_unavailable"
    );
    assert!(
        !is_daemon_usable(false, "daemon_starting"),
        "(b) unreachable + daemon_starting"
    );
    assert!(
        !is_daemon_usable(true, "daemon_starting"),
        "(b) daemon_starting must never be usable"
    );
    assert!(
        !is_daemon_usable(false, "daemon_unreachable"),
        "(b) unreachable + daemon_unreachable"
    );
    assert!(
        !is_daemon_usable(false, ""),
        "(b) initial fetch before daemon reachable"
    );
}
