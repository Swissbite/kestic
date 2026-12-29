// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests for `i18n::messages`: relative times, skip-reason fixes, and percent formatting.

use super::*;
use crate::codes::{ErrorKind, PendingReasonCode, RunKindCode, RunProgressPhase, SkipReason};

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// AC-M6-42-2 (a): a success 3 days ago reads «Last successful: 3 days ago».
#[test]
fn ac_m6_42_2_a_last_success_three_days_ago() {
    let ago = relative_time_message(3 * DAY).english();
    assert_eq!(ago, "3 days ago");
    assert_eq!(
        last_success_message(Some(&ago)).english(),
        "Last successful: 3 days ago"
    );
}

/// AC-M6-42-2 (b): without a successful run the text says so.
#[test]
fn ac_m6_42_2_b_never_successful() {
    assert_eq!(
        last_success_message(None).english(),
        "Never backed up successfully"
    );
}

/// AC-M6-42-2: the relative time picks the unit and the singular or plural form by the count.
#[test]
fn ac_m6_42_2_relative_time_units_and_plural_forms() {
    assert_eq!(relative_time_message(0).english(), "just now");
    assert_eq!(relative_time_message(59).english(), "just now");
    assert_eq!(relative_time_message(MINUTE).english(), "1 minute ago");
    assert_eq!(relative_time_message(5 * MINUTE).english(), "5 minutes ago");
    assert_eq!(relative_time_message(HOUR).english(), "1 hour ago");
    assert_eq!(relative_time_message(23 * HOUR).english(), "23 hours ago");
    assert_eq!(relative_time_message(DAY).english(), "1 day ago");
    assert_eq!(
        relative_time_message(3 * DAY + HOUR).english(),
        "3 days ago"
    );
}

/// AC-M6-42-2: a time in the future (clock moved backwards) reads «just now», not a negative
/// count.
#[test]
fn ac_m6_42_2_relative_time_in_the_future_is_just_now() {
    assert_eq!(relative_time_message(-3 * DAY).english(), "just now");
}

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
        "choose ‘Release Lock…’ on the destination",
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

fn backing_up(percent_done: f64) -> ActiveRunInfo<'static> {
    ActiveRunInfo {
        name: "Docs",
        kind: RunKindCode::Backup,
        phase: RunProgressPhase::ScanFinished,
        percent_done,
        errors: 0,
    }
}

/// #203: (a) the percentage of an active run and of the battery is a [`MessageArg::Percent`],
/// not text with a percent sign in the msgid, (b) the side that shows the message formats it,
/// (c) the English text keeps «25%».
#[test]
fn m5_203_percent_is_formatted_by_the_side_that_shows_it() {
    let run = active_run_message(&backing_up(24.6));
    let battery = PendingReasonCode::OnBattery.condition_message(Some(40), &[]);
    // (a)
    assert_eq!(run.args.last(), Some(&MessageArg::Percent(25)), "(a) run");
    assert_eq!(battery.args, vec![MessageArg::Percent(40)], "(a) battery");
    assert_eq!(run.msgid, "%1: backing up · %2", "(a) run msgid");
    assert_eq!(battery.msgid, "AC power (battery %1)", "(a) battery msgid");
    // (b)
    assert_eq!(
        run.rendered_args(|p| format!("{p}\u{a0}%")),
        vec!["Docs".to_string(), "25\u{a0}%".to_string()],
        "(b)"
    );
    // (c)
    assert_eq!(PERCENT_PATTERN, "%1%", "(c) pattern");
    assert_eq!(english_percent(25), "25%", "(c) percent");
    assert_eq!(run.english(), "Docs: backing up · 25%", "(c) run");
    assert_eq!(battery.english(), "AC power (battery 40%)", "(c) battery");
}
