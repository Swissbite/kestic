// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S43: each reason why «Back Up All Now» skipped a backup comes with the action that fixes
//! it (`AC-M6-43-3`).

use kestic_i18n::codes::{ErrorKind, SkipReason};

fn fix(reason: SkipReason, kind: Option<ErrorKind>) -> String {
    reason.fix_message(kind).english()
}

/// AC-M6-43-3 (b): the action per skip reason, taken from the error table
/// (`restic-integration.md` «Fehlerabbildung»).
#[test]
fn ac_m6_43_3_skip_reason_names_fix() {
    assert_eq!(
        fix(SkipReason::SourceUnavailable, None),
        "connect the source",
        "source unavailable"
    );
    assert_eq!(
        fix(SkipReason::DestinationUnreachable, None),
        "connect the destination or check the network",
        "destination unreachable"
    );
    assert_eq!(
        fix(SkipReason::ConditionNotMet, None),
        "start it with ‘Back Up Now’ on its card",
        "run conditions not met: a single start overrides them"
    );
    assert_eq!(
        fix(SkipReason::PermanentError, Some(ErrorKind::WrongPassword)),
        "choose ‘Update Saved Password…’ on its card",
        "permanent error, wrong password"
    );
    assert_eq!(
        fix(SkipReason::Error, Some(ErrorKind::WrongPassword)),
        "choose ‘Update Saved Password…’ on its card",
        "error, wrong password"
    );
    assert_eq!(
        fix(SkipReason::Error, Some(ErrorKind::SecretStoreLocked)),
        "choose ‘Unlock…’",
        "password store locked"
    );
    assert_eq!(
        fix(SkipReason::Error, Some(ErrorKind::ResticUnavailable)),
        "choose ‘Configure restic Source…’",
        "restic missing or too old"
    );
    assert_eq!(
        fix(SkipReason::Error, Some(ErrorKind::Locked)),
        "choose ‘Unlock…’ on the destination",
        "repository locked"
    );
    assert_eq!(
        fix(SkipReason::Error, Some(ErrorKind::SourceUnavailable)),
        "connect the source",
        "error kind source unavailable"
    );
    assert_eq!(
        fix(SkipReason::PermanentError, Some(ErrorKind::RepoMissing)),
        "check the path with ‘Edit Connection…’ on the destination",
        "repository missing"
    );
    assert_eq!(
        fix(SkipReason::PermanentError, Some(ErrorKind::AuthFailed)),
        "check the login with ‘Edit Connection…’ on the destination",
        "login failed"
    );
    assert_eq!(
        fix(SkipReason::PermanentError, Some(ErrorKind::HostKeyUnknown)),
        "test the connection with ‘Edit Connection…’ on the destination and trust the server",
        "unknown server"
    );
    assert_eq!(
        fix(SkipReason::PermanentError, Some(ErrorKind::HostKeyChanged)),
        "test the connection with ‘Edit Connection…’ on the destination and check the server’s new key",
        "server identifies itself differently"
    );
    assert_eq!(
        fix(SkipReason::Error, Some(ErrorKind::Unknown)),
        "open the backup and look at its last run",
        "any other cause"
    );
    assert_eq!(
        fix(SkipReason::Error, None),
        "open the backup and look at its last run",
        "unknown cause"
    );
}
