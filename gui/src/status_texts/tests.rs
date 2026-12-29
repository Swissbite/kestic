// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of `status_texts` (kept in their own file, NFR-12 file size).

use super::*;
use kestic_core::model::*;
use kestic_daemon::dbus_api::DestinationAvailabilityDto;
use time::macros::datetime;

fn sample_backup() -> Backup {
    let dest = Destination::new(
        "Vault",
        DestinationKind::Local {
            path: "/srv/vault".into(),
        },
    )
    .expect("dest");
    Backup::new("Documents", Source::folder("/home/u/docs"), dest.id).expect("backup")
}

/// A run of a deleted backup is titled as deleted, not with an internal ID (`dcde624u`).
#[test]
fn m3_acceptance_run_of_deleted_backup_is_titled_as_deleted() {
    let clock = kestic_core::clock::FakeClock::new(datetime!(2026-11-19 12:00:00 UTC));
    let run = Run::new_backup(&clock, &sample_backup()).expect("run");

    assert_eq!(
        format_run_kind_name(&run, None, "dcde624u"),
        "Deleted backup"
    );
    assert_eq!(
        format_run_kind_name(&run, Some("Documents"), "Vault"),
        "Documents"
    );
}

fn unreachable_destination() -> BackupAvailabilityDto {
    BackupAvailabilityDto {
        backup_id: "b1".to_string(),
        source_available: true,
        destination_available: false,
        available: false,
        blocked_reason: Some(BlockedReason::DestinationUnreachable),
        source_status: None,
    }
}

/// A manual-only backup with an unreachable destination never «waits» (it is never due); a
/// scheduled one does.
#[test]
fn m3_acceptance_manual_backup_with_unreachable_destination_does_not_wait() {
    let (manual, manual_icon, _) =
        unavailable_status(&Schedule::ManualOnly, &unreachable_destination());
    let (scheduled, _, _) = unavailable_status(
        &Schedule::Daily {
            time: TimeOfDay::NOON,
        },
        &unreachable_destination(),
    );

    assert_eq!(manual, "Manual only · Destination unreachable");
    assert_ne!(manual_icon, "chronometer");
    assert_eq!(scheduled, "Waiting: destination unreachable");
}

/// A successful maintenance run is shown as completed, not as «Backed up», because it backs
/// nothing up.
#[test]
fn m3_acceptance_successful_maintenance_is_completed_not_backed_up() {
    let clock = kestic_core::clock::FakeClock::new(datetime!(2026-11-19 12:00:00 UTC));
    let maint = Run::new_maintenance(&clock, sample_backup().destination_id).expect("run");
    let backup = Run::new_backup(&clock, &sample_backup()).expect("run");

    assert_eq!(
        format_run_status(&maint.kind(), RunStatus::Ok).0,
        "Completed"
    );
    assert_eq!(
        format_run_status(&backup.kind(), RunStatus::Ok).0,
        "Backed up"
    );
}

/// A summary of `backup` that is overdue after 3 missed slots, last successful at
/// `last_success`, with `last_run` as its newest run.
fn overdue_summary(
    backup: &Backup,
    last_run: Option<&Run>,
    last_success: Option<OffsetDateTime>,
) -> BackupSummaryDto {
    serde_json::from_value(serde_json::json!({
        "backup": backup,
        "revision": "r",
        "destination_name": "Vault",
        "last_run": last_run,
        "active_run": null,
        "availability": {
            "backup_id": backup.id.as_str(),
            "source_available": true,
            "destination_available": true,
            "available": true,
            "blocked_reason": null,
        },
        "has_error": last_run.is_some_and(|r| r.status() == RunStatus::Error),
        "error_kind": null,
        "is_overdue": true,
        "missed_slots_count": 3,
        "last_success_at_unix": last_success.map(OffsetDateTime::unix_timestamp),
        "error_action": null,
        "unreadable_files": [],
    }))
    .expect("summary")
}

const NOW: OffsetDateTime = datetime!(2026-12-01 13:00:00 UTC);

/// AC-M6-42-2 (a): the overdue card names the last success 3 days ago.
#[test]
fn ac_m6_42_2_a_overdue_card_names_last_success() {
    let summary = overdue_summary(&sample_backup(), None, Some(NOW - time::Duration::days(3)));
    let (text, icon, _) = format_backup_status(&summary, None, NOW, 7);
    assert_eq!(text, "Overdue (3 missed) · Last successful: 3 days ago");
    assert_eq!(icon, "alarm-symbolic");
}

/// AC-M6-42-2 (b): without a successful run the overdue card says so.
#[test]
fn ac_m6_42_2_b_overdue_card_without_success() {
    let summary = overdue_summary(&sample_backup(), None, None);
    let (text, _, _) = format_backup_status(&summary, None, NOW, 7);
    assert_eq!(text, "Overdue (3 missed) · Never backed up successfully");
}

/// AC-M6-42-2: a card that failed keeps its «Failed» line also when overdue, as the error comes
/// first.
#[test]
fn ac_m6_42_2_failed_overdue_card_keeps_the_failed_line() {
    let backup = sample_backup();
    let clock = kestic_core::clock::FakeClock::new(NOW - time::Duration::days(1));
    let mut failed = Run::new_backup(&clock, &backup).expect("run");
    failed.finish_error(&clock, Some(1), None).expect("error");
    let summary = overdue_summary(&backup, Some(&failed), Some(NOW - time::Duration::days(3)));
    let (text, icon, _) = format_backup_status(&summary, None, NOW, 7);
    assert!(text.starts_with("Failed: "), "{text}");
    assert_eq!(icon, "state-error");
}

/// A manual-only `backup` whose newest run succeeded `days_ago` days before [`NOW`].
fn manual_only_summary(days_ago: i64) -> BackupSummaryDto {
    let mut backup = sample_backup();
    backup.schedule = Schedule::ManualOnly;
    let finished = NOW - time::Duration::days(days_ago);
    let clock = kestic_core::clock::FakeClock::new(finished - time::Duration::minutes(1));
    let mut run = Run::new_backup(&clock, &backup).expect("run");
    clock.advance(std::time::Duration::from_secs(60));
    run.finish_ok(&clock, Some(0)).expect("ok");
    let mut summary = overdue_summary(&backup, Some(&run), Some(finished));
    summary.is_overdue = false;
    summary.missed_slots_count = 0;
    summary
}

/// AC-M6-43-2 (a): a manual-only backup last backed up 10 days ago reads «Not backed up for 10
/// days», neutral, once the threshold of 7 days has passed; below it the card keeps its line.
#[test]
fn ac_m6_43_2_manual_only_hint_after_threshold() {
    let (text, icon, color) = format_backup_status(&manual_only_summary(10), None, NOW, 7);
    assert_eq!(text, "Not backed up for 10 days", "(a) text");
    assert_eq!(icon, "state-information", "(a) neutral icon");
    assert_eq!(color, "text", "(a) neutral colour, not negative");
    let (one_day, _, _) = format_backup_status(&manual_only_summary(1), None, NOW, 1);
    assert_eq!(one_day, "Not backed up for 1 day", "(a) singular");
    let (recent, _, _) = format_backup_status(&manual_only_summary(6), None, NOW, 7);
    assert_eq!(
        recent, "Backed up · 6 days ago",
        "below the threshold the card keeps its line"
    );
}

/// AC-M6-43-5 (c): the card uses the configured threshold: 3 days hint after 3 days.
#[test]
fn ac_m6_43_5_card_uses_threshold() {
    let (text, _, _) = format_backup_status(&manual_only_summary(3), None, NOW, 3);
    assert_eq!(text, "Not backed up for 3 days", "(c) threshold 3");
    let (text, _, _) = format_backup_status(&manual_only_summary(3), None, NOW, 7);
    assert_eq!(text, "Backed up · 3 days ago", "(c) threshold 7");
}

/// AC-M6-43-3 (b): the summary of «Back Up All Now» names each skipped backup with its reason
/// and the action that fixes it.
#[test]
fn ac_m6_43_3_start_all_summary_names_reason_and_fix() {
    use kestic_daemon::dbus_api::{SkippedBackupDto, StartAllResultDto};
    use kestic_i18n::codes::SkipReason;
    let res = StartAllResultDto {
        started_run_ids: Vec::new(),
        skipped: vec![
            SkippedBackupDto {
                backup_id: "b1".to_string(),
                backup_name: "Photos".to_string(),
                reason: SkipReason::SourceUnavailable,
                error_kind: None,
                error_detail: None,
            },
            SkippedBackupDto {
                backup_id: "b2".to_string(),
                backup_name: "Mail".to_string(),
                reason: SkipReason::Error,
                error_kind: Some(ErrorKind::SecretStoreLocked),
                error_detail: None,
            },
        ],
        queued_backup_ids: Vec::new(),
    };
    let text = localized_start_all_summary(&res).expect("summary");
    assert!(
        text.contains("Photos (Source unavailable; connect the source)"),
        "source unavailable: reason and fix: {text}"
    );
    assert!(
        text.contains("; choose ‘Unlock…’)"),
        "password store locked: fix: {text}"
    );
}

#[test]
fn m6_s11_append_only_warning_shows_append_only_message() {
    let mut s = warning_summary(&[]);
    s.error_kind = Some(ErrorKind::AppendOnly);
    let (text, icon, tone) = format_backup_status(&s, None, NOW, 30);
    assert_eq!(text, tr(&ErrorKind::AppendOnly.message(None, false)));
    assert_eq!(icon, "state-warning");
    assert_eq!(tone, "neutral");
}

/// A summary whose newest run finished with a warning and left `unreadable` files out.
fn warning_summary(unreadable: &[&str]) -> BackupSummaryDto {
    let backup = sample_backup();
    let clock = kestic_core::clock::FakeClock::new(NOW - time::Duration::minutes(5));
    let mut run = Run::new_backup(&clock, &backup).expect("run");
    run.finish_warning(&clock, Some(3), None).expect("warning");
    let mut summary = overdue_summary(&backup, Some(&run), Some(NOW - time::Duration::days(1)));
    summary.is_overdue = false;
    summary.missed_slots_count = 0;
    summary.unreadable_files = unreadable.iter().map(ToString::to_string).collect();
    summary
}

/// AC-M6-45-1 (a): the card says what is missing from the snapshot, with the number and the
/// plural, not «Snapshot incomplete» or «n files unreadable».
#[test]
fn ac_m6_45_1_a_warning_card_names_what_kestic_could_not_read() {
    let (one, icon, _) = format_backup_status(&warning_summary(&["/a"]), None, NOW, 7);
    assert_eq!(
        one, "Backed up – except 1 file that Kestic could not read.",
        "(a) singular"
    );
    assert_eq!(icon, "state-warning", "(a) icon");
    let (two, _, _) = format_backup_status(&warning_summary(&["/a", "/b"]), None, NOW, 7);
    assert_eq!(
        two, "Backed up – except 2 files that Kestic could not read.",
        "(a) plural"
    );
}

/// AC-M6-45-1 (a): the run detail uses the same sentence; without a list of files the generic
/// message of the error kind carries the same wording.
#[test]
fn ac_m6_45_1_a_run_detail_uses_the_same_sentence() {
    assert_eq!(
        unreadable_files_text(3),
        "Backed up – except 3 files that Kestic could not read.",
        "(a) run detail text"
    );
    let generic = tr(&kestic_i18n::codes::ErrorKind::IncompleteSnapshot.message(Some(3), true));
    assert_eq!(
        generic, "Backed up – except some files that Kestic could not read.",
        "(a) message without a list"
    );
    assert!(!generic.contains("Snapshot incomplete"), "(a) old wording");
}

/// A summary of `backup` whose newest run `last_run` succeeded, with `missing` as
/// `last_snapshot_missing`.
fn backed_up_summary(backup: &Backup, last_run: &Run, missing: bool) -> BackupSummaryDto {
    let mut summary = overdue_summary(backup, Some(last_run), last_run.finished_at());
    summary.is_overdue = false;
    summary.missed_slots_count = 0;
    summary.last_snapshot_missing = missing;
    summary
}

/// AC-M6-42-1 (e): a backup whose last-success snapshot is missing from the destination says
/// so instead of «Backed up».
#[test]
fn ac_m6_42_1_e_card_shows_snapshot_missing_instead_of_backed_up() {
    let backup = sample_backup();
    let clock = kestic_core::clock::FakeClock::new(NOW - time::Duration::hours(2));
    let mut run = Run::new_backup(&clock, &backup).expect("run");
    run.finish_ok(&clock, Some(0)).expect("ok");

    let (text, icon, colour) =
        format_backup_status(&backed_up_summary(&backup, &run, true), None, NOW, 7);
    assert_eq!(
        text,
        "Latest snapshot missing from the destination. The destination was changed outside Kestic. Kestic backs up again on the next run. · Newest snapshot in the destination: 2 hours ago",
        "(a) the line names the missing snapshot and the time of the newest snapshot still there"
    );
    assert_eq!(icon, "state-warning", "(b) with the warning icon");
    assert_eq!(colour, "neutral", "(c) in the warning colour");

    let (present, present_icon, _) =
        format_backup_status(&backed_up_summary(&backup, &run, false), None, NOW, 7);
    assert_eq!(
        present, "Backed up · 2 hours ago",
        "(d) with the snapshot present the card still says «Backed up»"
    );
    assert_eq!(present_icon, "state-ok", "(e) and keeps the ok icon");

    let mut overdue = backed_up_summary(&backup, &run, true);
    overdue.is_overdue = true;
    let (overdue_text, _, _) = format_backup_status(&overdue, None, NOW, 7);
    assert_eq!(
        overdue_text, text,
        "(f) the missing snapshot also replaces «Overdue», since the backup is due anyway"
    );

    let mut none_left = backed_up_summary(&backup, &run, true);
    none_left.last_success_at_unix = None;
    let (none_left_text, _, _) = format_backup_status(&none_left, None, NOW, 7);
    assert_eq!(
        none_left_text,
        "Latest snapshot missing from the destination. The destination was changed outside Kestic. Kestic backs up again on the next run.",
        "(g) with no snapshot left the card shows no time"
    );
    assert!(
        !none_left_text.contains("successful"),
        "(g) and no success time either"
    );
    assert_eq!(
        backup_status_tooltip(&backed_up_summary(&backup, &run, true), &icon),
        format_exact_unix(run.finished_at().map(time::OffsetDateTime::unix_timestamp)),
        "(h) the tooltip gives the exact time of the newest snapshot still there"
    );

    let mut paused = backed_up_summary(&backup, &run, true);
    paused.is_paused = true;
    let (_, paused_icon, _) = format_backup_status(&paused, None, NOW, 7);
    assert_eq!(
        paused_icon, "state-pause",
        "(i) a paused backup keeps its pause line"
    );
    let mut waiting = backed_up_summary(&backup, &run, true);
    waiting.pending_primary_code = Some(PendingReasonCode::OnBattery);
    let (waiting_text, _, _) = format_backup_status(&waiting, None, NOW, 7);
    assert_eq!(
        waiting_text,
        pending_reason_line(PendingReasonCode::OnBattery, None, NOW),
        "(j) a waiting backup keeps the reason it waits"
    );
    let mut unavailable = backed_up_summary(&backup, &run, true);
    unavailable.availability = unreachable_destination();
    assert_eq!(
        format_backup_status(&unavailable, None, NOW, 7),
        unavailable_status(&backup.schedule, &unreachable_destination()),
        "(k) a backup whose destination is unreachable keeps its availability line"
    );
}

/// Issue #376 (AC #376-2): a `RunKind::Meta` with a backup reference shows its own list-row title
/// («Backup description saved» when Ok, «Backup description» otherwise) and «Saved» status;
/// without a backup reference it keeps «Metadata <dest>».
#[test]
fn issue_376_2_meta_run_status_and_list_title() {
    let clock = kestic_core::clock::FakeClock::new(datetime!(2026-11-19 12:00:00 UTC));
    let backup = sample_backup();
    let mut backup_meta = Run::new_meta(
        &clock,
        backup.destination_id.clone(),
        Some(backup.id.clone()),
    )
    .expect("meta run");
    backup_meta.finish_ok(&clock, Some(0)).expect("ok");

    assert_eq!(
        format_run_kind_name(&backup_meta, Some("Documents"), "Vault"),
        "Backup description saved",
        "saved backup meta run has its own list title"
    );
    assert_eq!(
        format_run_status(&backup_meta.kind(), RunStatus::Ok).0,
        "Saved",
        "saved meta run status is Saved"
    );
    assert_eq!(
        format_run_status(&backup_meta.kind(), RunStatus::Pending).0,
        "Waiting",
        "pending meta run status is Waiting"
    );

    let failed_meta = Run::new_meta(&clock, backup.destination_id.clone(), Some(backup.id))
        .expect("pending meta run");
    assert_eq!(
        format_run_kind_name(&failed_meta, Some("Documents"), "Vault"),
        "Backup description",
        "non-Ok backup meta run does not claim saved"
    );

    let adopt_meta = Run::new_meta(&clock, backup.destination_id, None).expect("adopt meta run");
    assert_eq!(
        format_run_kind_name(&adopt_meta, None, "Vault"),
        "Metadata Vault",
        "destination-level meta run keeps Metadata <dest>"
    );
}

/// A non-overdue summary whose newest run ended with [`RunStatus::Interrupted`].
fn interrupted_summary(
    reason: Option<InterruptionReason>,
    summary_message: Option<&str>,
) -> BackupSummaryDto {
    let backup = sample_backup();
    let clock = kestic_core::clock::FakeClock::new(NOW - time::Duration::minutes(5));
    let mut run = Run::new_backup(&clock, &backup).expect("run");
    run.finish_interrupted(&clock, None, reason)
        .expect("interrupted");
    run.set_summary_message(summary_message.map(str::to_string));
    let mut summary = overdue_summary(&backup, Some(&run), Some(NOW - time::Duration::days(1)));
    summary.is_overdue = false;
    summary.missed_slots_count = 0;
    summary
}

/// Issue #482 (a): a backup interrupted by stop/logout renders the stop reason in the GUI locale
/// from `interruption_reason`, ignoring any daemon-locale `summary_message`, with `"state-offline"`
/// icon and `"text"` tone.
#[test]
fn issue_482_interrupted_by_stop_shows_stop_reason() {
    let (text, icon, tone) = format_backup_status(
        &interrupted_summary(Some(InterruptionReason::Stop), None),
        None,
        NOW,
        7,
    );
    assert_eq!(
        text, "Interrupted because Kestic was stopped",
        "(a) stop reason text"
    );
    assert_eq!(icon, "state-offline", "(a) icon");
    assert_eq!(tone, "text", "(a) tone");

    // Daemon ran in German, GUI runs in English: code wins over daemon-locale summary_message.
    let (from_de_daemon, de_icon, de_tone) = format_backup_status(
        &interrupted_summary(
            Some(InterruptionReason::Stop),
            Some("Unterbrochen, weil Kestic beendet wurde"),
        ),
        None,
        NOW,
        7,
    );
    assert_eq!(
        from_de_daemon, "Interrupted because Kestic was stopped",
        "(a) English GUI ignores German daemon summary_message"
    );
    assert_eq!(de_icon, "state-offline", "(a) icon");
    assert_eq!(de_tone, "text", "(a) tone");
}

/// Issue #482 (b): a backup interrupted by system sleep renders the sleep reason in the GUI locale
/// from `interruption_reason`, with `"state-offline"` icon and `"text"` tone.
#[test]
fn issue_482_interrupted_by_sleep_shows_sleep_reason() {
    let (text, icon, tone) = format_backup_status(
        &interrupted_summary(
            Some(InterruptionReason::Sleep),
            Some("Vom Ruhezustand unterbrochen"),
        ),
        None,
        NOW,
        7,
    );
    assert_eq!(text, "Interrupted by system sleep", "(b) sleep reason text");
    assert_eq!(icon, "state-offline", "(b) icon");
    assert_eq!(tone, "text", "(b) tone");
}

/// Issue #482 (c): an interrupted backup without a recorded `interruption_reason` (e.g. crash
/// recovery via `mark_interrupted_on_startup`) shows neutral «Interrupted», never blaming system
/// sleep and never falling back to daemon-locale `summary_message`.
#[test]
fn issue_482_interrupted_without_reason_shows_neutral_interrupted() {
    for (label, summary_message) in [
        ("None", None),
        ("empty", Some("")),
        ("stale summary", Some("Interrupted by system sleep")),
    ] {
        let (text, icon, tone) =
            format_backup_status(&interrupted_summary(None, summary_message), None, NOW, 7);
        assert_eq!(text, "Interrupted", "(c) {label}: neutral interrupted text");
        assert_ne!(
            text, "Interrupted by system sleep",
            "(c) {label}: must not blame system sleep"
        );
        assert_eq!(icon, "state-offline", "(c) {label}: icon");
        assert_eq!(tone, "text", "(c) {label}: tone");
    }
}

/// Issue #482 (locale parity): under a German GUI locale (`LANG=en_US.UTF-8`, `LANGUAGE=de`),
/// `format_backup_status` translates `InterruptionReason::Stop`, `InterruptionReason::Sleep`, and
/// `None` through the compiled `kestic.mo` catalog.
#[test]
fn issue_482_interrupted_reasons_translate_in_german_gui_locale() {
    const CHILD: &str = "KESTIC_TEST_INTERRUPTED_DE_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let _qt_core_app = cxx_qt_lib::QCoreApplication::new();
        cxx_kde_frameworks::ki18n::KLocalizedString::set_application_domain(
            &cxx_qt_lib::QByteArray::from("kestic"),
        );
        let (stop_text, stop_icon, stop_tone) = format_backup_status(
            &interrupted_summary(
                Some(InterruptionReason::Stop),
                Some("Interrupted because Kestic was stopped"),
            ),
            None,
            NOW,
            7,
        );
        assert_eq!(
            stop_text, "Unterbrochen, weil Kestic beendet wurde",
            "(de) stop reason"
        );
        assert_eq!(stop_icon, "state-offline");
        assert_eq!(stop_tone, "text");

        let (sleep_text, _, _) = format_backup_status(
            &interrupted_summary(
                Some(InterruptionReason::Sleep),
                Some("Interrupted by system sleep"),
            ),
            None,
            NOW,
            7,
        );
        assert_eq!(
            sleep_text, "Vom Ruhezustand unterbrochen",
            "(de) sleep reason"
        );

        let (unknown_text, _, _) =
            format_backup_status(&interrupted_summary(None, None), None, NOW, 7);
        assert_eq!(unknown_text, "Unterbrochen", "(de) neutral interrupted");
        return;
    }

    let dev_locale_dir = std::path::PathBuf::from(env!("KESTIC_DEV_LOCALE_DIR"));
    let data_root = dev_locale_dir
        .parent()
        .expect("KESTIC_DEV_LOCALE_DIR has parent data root");
    let exe = std::env::current_exe().expect("test binary");
    let output = std::process::Command::new(exe)
        .args([
            "--exact",
            "status_texts::tests::issue_482_interrupted_reasons_translate_in_german_gui_locale",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, "1")
        .env("XDG_DATA_DIRS", data_root)
        .env("LANG", "en_US.UTF-8")
        .env("LANGUAGE", "de")
        .env_remove("LC_ALL")
        .output()
        .expect("child test");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "child failed:\n{stdout}\n{stderr}");
    assert!(stdout.contains("1 passed"), "child ran the check: {stdout}");
}

/// Issue #497 (#497-1): a successful restore run reports «Restored» (never «Backed up») with
/// `"state-ok"` / `"positive"`, while non-Ok statuses keep their neutral/error labels.
#[test]
fn issue_497_restore_run_status() {
    let clock = kestic_core::clock::FakeClock::new(datetime!(2026-12-07 17:40:00 UTC));
    let backup = sample_backup();
    let restore = Run::new_restore(&clock, backup.destination_id, Some(backup.id)).expect("run");

    let (ok_text, ok_icon, ok_color) = format_run_status(&restore.kind(), RunStatus::Ok);
    assert_eq!(ok_text, "Restored", "(a) Ok restore status text");
    assert_eq!(ok_icon, "state-ok", "(a) Ok restore icon");
    assert_eq!(ok_color, "positive", "(a) Ok restore color");

    assert_eq!(
        format_run_status(&restore.kind(), RunStatus::Running),
        ("Running".to_string(), "state-sync", "highlight"),
        "(a) Running restore matches other run kinds"
    );
    assert_eq!(
        format_run_status(&restore.kind(), RunStatus::Pending).0,
        "Waiting",
        "(a) Pending restore"
    );
    assert_eq!(
        format_run_status(&restore.kind(), RunStatus::Warning).0,
        "Warning",
        "(a) Warning restore"
    );
    assert_eq!(
        format_run_status(&restore.kind(), RunStatus::Error).0,
        "Failed",
        "(a) Error restore"
    );
    assert_eq!(
        format_run_status(&restore.kind(), RunStatus::Cancelled).0,
        "Cancelled",
        "(a) Cancelled restore"
    );
    assert_eq!(
        format_run_status(&restore.kind(), RunStatus::Interrupted).0,
        "Interrupted",
        "(a) Interrupted restore"
    );
}

#[test]
fn issue_472_destination_status_color_kind() {
    let mut dest = Destination::new(
        "NAS",
        DestinationKind::Local {
            path: "/tmp/repo".into(),
        },
    )
    .expect("destination");
    let mut summary = DestinationSummaryDto {
        destination: dest.clone(),
        revision: "1".to_string(),
        backup_count: 1,
        availability: kestic_daemon::dbus_api::DestinationAvailabilityDto {
            destination_id: dest.id.to_string(),
            reachable: true,
            checked_at_unix: NOW.unix_timestamp(),
            detail: None,
        },
        password_rejected: false,
        has_stale_lock: false,
        has_problem: false,
        pending_forget_count: 0,
        stale_lock_count: 0,
        busy: false,
        next_prune_at_unix: None,
        next_check_at_unix: None,
        last_prune_at_unix: None,
        last_check_at_unix: None,
        last_maintenance_run: None,
        maintenance_running: false,
        maintenance_pending_reason: None,
        maintenance_retry_at_unix: None,
        repository_id: None,
        repository_format_version: None,
        last_connected_at_unix: None,
        recovery_kit_last_tested_at_unix: None,
        uuid_mismatch: false,
    };

    assert_eq!(
        format_destination_status(&summary, NOW).2,
        "positive",
        "reachable destination uses positive color kind"
    );

    summary.availability.reachable = false;
    let plain_unreachable = format_destination_status(&summary, NOW);
    assert_eq!(
        plain_unreachable.2, "negative",
        "unreachable destination uses negative color kind"
    );
    assert!(
        !plain_unreachable.0.contains("Read-only"),
        "non-read-only unreachable destination must not mention Read-only: {}",
        plain_unreachable.0
    );
    summary.availability.reachable = true;

    dest.read_only = true;
    summary.destination = dest;
    let ro_reachable = format_destination_status(&summary, NOW);
    assert_eq!(
        ro_reachable.2, "positive",
        "reachable read-only destination uses positive color kind"
    );
    assert!(
        ro_reachable.0.contains("Read-only"),
        "reachable read-only destination names Read-only: {}",
        ro_reachable.0
    );

    summary.availability.reachable = false;
    let ro_unreachable = format_destination_status(&summary, NOW);
    assert_eq!(
        ro_unreachable.2, "negative",
        "unreachable read-only destination uses negative color kind"
    );
    assert!(
        ro_unreachable.0.contains("Read-only"),
        "unreachable read-only destination names Read-only: {}",
        ro_unreachable.0
    );
    summary.destination.read_only = false;

    summary.has_stale_lock = true;
    assert_eq!(
        format_destination_status(&summary, NOW).2,
        "neutral",
        "stale lock destination uses neutral color kind"
    );

    summary.password_rejected = true;
    assert_eq!(
        format_destination_status(&summary, NOW).2,
        "negative",
        "rejected password destination uses negative color kind"
    );
}

/// AC-M9-155-3 (c): active backup status lines stay unchanged when `errors == 0` and append
/// «1 error» / «3 errors» for both `Scanning` and `ScanFinished` once `errors > 0`.
#[test]
fn ac_m9_155_3_backup_status_shows_live_error_count() {
    let clock = kestic_core::clock::FakeClock::new(datetime!(2026-12-07 17:40:00 UTC));
    let backup = sample_backup();
    let active_run = Run::new_backup(&clock, &backup).expect("run");
    let mut summary = overdue_summary(&backup, None, None);
    summary.is_overdue = false;
    summary.active_run = Some(active_run.clone());

    let make_progress = |phase, percent_done, errors| ActiveRunProgressDto {
        run_id: active_run.id().as_str().to_string(),
        kind: kestic_i18n::codes::RunKindCode::Backup,
        backup_id: Some(backup.id.as_str().to_string()),
        backup_name: backup.name.clone(),
        phase,
        percent_done,
        bytes_done: 0,
        total_bytes: 0,
        files_done: 0,
        speed_bps: 0,
        seconds_remaining: 0,
        errors,
    };

    assert_eq!(
        format_backup_status(
            &summary,
            Some(&make_progress(RunProgressPhase::Scanning, 0.0, 0)),
            NOW,
            7,
        )
        .0,
        "Backing up · looking through files"
    );
    assert_eq!(
        format_backup_status(
            &summary,
            Some(&make_progress(RunProgressPhase::Scanning, 0.0, 1)),
            NOW,
            7,
        )
        .0,
        "Backing up · looking through files · 1 error"
    );
    assert_eq!(
        format_backup_status(
            &summary,
            Some(&make_progress(RunProgressPhase::ScanFinished, 42.0, 0)),
            NOW,
            7,
        )
        .0,
        "Backing up · 42%"
    );
    assert_eq!(
        format_backup_status(
            &summary,
            Some(&make_progress(RunProgressPhase::ScanFinished, 42.0, 3)),
            NOW,
            7,
        )
        .0,
        "Backing up · 42% · 3 errors"
    );
}

/// #708: disconnected removable destination shows calm «Drive not plugged in» with
/// `drive-removable-media` + `text` color, and backup status shows calm unplugged status
/// below threshold and gentle N-day reminder only when the configured N-day threshold is exceeded.
#[test]
fn issue_708_calm_unplugged_status_and_n_day_reminder() {
    let mut dest = Destination::new(
        "USB-Disk",
        DestinationKind::Local {
            path: "/run/media/user/USB-Disk/kestic".into(),
        },
    )
    .expect("destination");
    dest.is_removable = true;
    let mut dest_summary = DestinationSummaryDto {
        destination: dest.clone(),
        revision: "1".to_string(),
        backup_count: 1,
        availability: DestinationAvailabilityDto {
            destination_id: dest.id.to_string(),
            reachable: false,
            checked_at_unix: NOW.unix_timestamp(),
            detail: Some("removable drive not connected".to_string()),
        },
        password_rejected: false,
        has_stale_lock: false,
        has_problem: false,
        pending_forget_count: 0,
        stale_lock_count: 0,
        busy: false,
        next_prune_at_unix: None,
        next_check_at_unix: None,
        last_prune_at_unix: None,
        last_check_at_unix: None,
        last_maintenance_run: None,
        maintenance_running: false,
        maintenance_pending_reason: None,
        maintenance_retry_at_unix: None,
        repository_id: None,
        repository_format_version: None,
        last_connected_at_unix: Some((NOW - time::Duration::days(5)).unix_timestamp()),
        recovery_kit_last_tested_at_unix: None,
        uuid_mismatch: false,
    };

    let (dest_text, dest_icon, dest_color) = format_destination_status(&dest_summary, NOW);
    assert_eq!(dest_text, "Drive not plugged in");
    assert_eq!(dest_icon, "drive-removable-media");
    assert_eq!(dest_color, "text");

    let mut backup = sample_backup();
    backup.destination_id = dest.id;
    backup.schedule = Schedule::OnConnect {
        min_interval_hours: 24,
    };
    backup.unplugged_reminder_days = Some(10);

    let mut summary = overdue_summary(&backup, None, None);
    summary.is_overdue = false;
    summary.availability.destination_available = false;
    summary.availability.available = false;
    summary.availability.blocked_reason =
        Some(kestic_i18n::codes::BlockedReason::DestinationUnreachable);

    // 5 days unplugged (< 10 day threshold): calm unplugged status without N-day reminder.
    let (below_text, below_icon, below_color) =
        format_backup_status_with_destination(&summary, None, Some(&dest_summary), NOW, 7);
    assert_eq!(below_text, "Drive not plugged in");
    assert_eq!(below_icon, "drive-removable-media");
    assert_eq!(below_color, "text");

    // 10 days unplugged (>= 10 day threshold): gentle reminder, still calm (not red/overdue).
    dest_summary.last_connected_at_unix = Some((NOW - time::Duration::days(10)).unix_timestamp());
    let (due_text, due_icon, due_color) =
        format_backup_status_with_destination(&summary, None, Some(&dest_summary), NOW, 7);
    assert_eq!(due_text, "Drive not plugged in for 10 days");
    assert_eq!(due_icon, "drive-removable-media");
    assert_eq!(due_color, "text");

    // AC-M19-876-3: UUID mismatch (`uuid_mismatch = true`) on OnConnect must NOT be masked as calm info,
    // even when `has_problem = false` (proving the GUI no longer guesses from `has_problem`).
    dest_summary.uuid_mismatch = true;
    dest_summary.has_problem = false;
    let (prob_text, prob_icon, prob_color) =
        format_backup_status_with_destination(&summary, None, Some(&dest_summary), NOW, 7);
    assert_eq!(prob_text, "Destination unreachable");
    assert_eq!(prob_icon, "state-error");
    assert_eq!(prob_color, "negative");
    let (dest_prob_text, dest_prob_icon, dest_prob_color) =
        format_destination_status(&dest_summary, NOW);
    assert_eq!(dest_prob_text, "Destination unreachable");
    assert_eq!(dest_prob_icon, "network-disconnect");
    assert_eq!(dest_prob_color, "negative");

    // Daily backup with UUID mismatch (`uuid_mismatch = true`) and `DestinationUnreachable`
    // pending code must also surface `state-error` / `negative`.
    let mut daily_summary = summary.clone();
    daily_summary.backup.schedule = Schedule::Daily {
        time: kestic_core::model::TimeOfDay::new(12, 0).expect("time"),
    };
    daily_summary.pending_primary_code =
        Some(kestic_i18n::codes::PendingReasonCode::DestinationUnreachable);
    let (daily_text, daily_icon, daily_color) =
        format_backup_status_with_destination(&daily_summary, None, Some(&dest_summary), NOW, 7);
    assert_eq!(daily_text, "Destination unreachable");
    assert_eq!(daily_icon, "state-error");
    assert_eq!(daily_color, "negative");

    // Unrelated `has_problem = true` (e.g. failed maintenance) without `uuid_mismatch` while
    // unplugged keeps calm unplugged status on both destination and backup.
    dest_summary.uuid_mismatch = false;
    dest_summary.has_problem = true;
    let clock = kestic_core::clock::FakeClock::new(NOW);
    let mut maint_run = Run::new_maintenance(&clock, backup.destination_id).expect("maint run");
    maint_run
        .finish_error(&clock, Some(1), Some(ErrorKind::Unknown))
        .expect("finish_error");
    dest_summary.last_maintenance_run = Some(maint_run);
    let (calm_dest_text, calm_dest_icon, calm_dest_color) =
        format_destination_status(&dest_summary, NOW);
    assert_eq!(calm_dest_text, "Drive not plugged in");
    assert_eq!(calm_dest_icon, "drive-removable-media");
    assert_eq!(calm_dest_color, "text");

    let (calm_bak_text, calm_bak_icon, calm_bak_color) =
        format_backup_status_with_destination(&summary, None, Some(&dest_summary), NOW, 7);
    assert_eq!(calm_bak_text, "Drive not plugged in for 10 days");
    assert_eq!(calm_bak_icon, "drive-removable-media");
    assert_eq!(calm_bak_color, "text");
}
