// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S62: the hint for a run stopped by a changed host key leads to checking the new key, not to
//! trusting the server blindly (`AC-M6-62-6`).

use kestic_i18n::codes::{ErrorKind, SkipReason};

/// AC-M6-62-6 (a) a changed host key gets its own hint that names checking the new key;
/// (b) it differs from the hint for an unknown server.
#[test]
fn ac_m6_62_6_changed_host_key_hint_names_checking_the_new_key() {
    let changed = SkipReason::PermanentError
        .fix_message(Some(ErrorKind::HostKeyChanged))
        .english();
    let unknown = SkipReason::PermanentError
        .fix_message(Some(ErrorKind::HostKeyUnknown))
        .english();
    assert_eq!(
        changed,
        "test the connection with ‘Edit Connection…’ on the destination and check the server’s new key",
        "(a) hint for a changed host key"
    );
    assert_ne!(changed, unknown, "(b) differs from the unknown-server hint");
}
