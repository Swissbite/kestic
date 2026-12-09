// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_core::clock::FakeClock;
use kestic_i18n::codes::ErrorKind;
use time::macros::datetime;

const NOW: OffsetDateTime = datetime!(2026-12-01 09:00:00 UTC);

fn backup(id: &str, latest: &str, host: &str) -> AdoptableBackupDto {
    AdoptableBackupDto {
        backup_id: id.to_string(),
        name: Some("Dokumente".to_string()),
        source: Some("/home/owner/Dokumente".to_string()),
        mapped_source: Some("/home/user/Dokumente".to_string()),
        snapshot_count: 4,
        latest_time: Some(latest.to_string()),
        latest_hostname: Some(host.to_string()),
        unreadable: None,
    }
}

fn listing(backups: Vec<AdoptableBackupDto>) -> AdoptableBackupsDto {
    AdoptableBackupsDto {
        destination_id: "d1".to_string(),
        error_kind: None,
        error_detail: None,
        backups,
    }
}

/// AC-M6-05-3: the latest snapshot of `b1` is 3 days old and from host `alt`, this computer is
/// `neu`: the row (a) names the host and the time and (b) carries the warning that the other
/// computer should no longer run the backup. Its source shows old → new.
#[test]
fn ac_m6_05_3_row_names_host_and_time() {
    let clock = FakeClock::new(NOW);
    let rows = adopt_rows(
        &listing(vec![backup("b1", "2026-11-28T09:00:00Z", "alt")]),
        "neu",
        &clock,
    );
    assert_eq!(rows.len(), 1, "one row");
    assert_eq!(
        rows[0].latest_text, "Last snapshot 3 days ago from computer ‘alt’",
        "(a) host and time"
    );
    assert!(
        rows[0]
            .warning_text
            .contains("Taking it over means: the other computer should no longer run this backup."),
        "(b) the warning: {}",
        rows[0].warning_text
    );
    assert_eq!(
        rows[0].source_text, "Source /home/owner/Dokumente → /home/user/Dokumente",
        "source old → new"
    );
}

/// AC-M6-05-4: (a) no warning in the row of a backup whose latest snapshot is 8 days old, or
/// from this computer.
#[test]
fn ac_m6_05_4_old_or_own_row_has_no_warning() {
    let clock = FakeClock::new(NOW);
    let rows = adopt_rows(
        &listing(vec![
            backup("b1", "2026-11-23T09:00:00Z", "alt"),
            backup("b2", "2026-11-28T09:00:00Z", "neu"),
        ]),
        "neu",
        &clock,
    );
    assert_eq!(rows[0].warning_text, "", "(a) 8 days old");
    assert_eq!(
        rows[0].latest_text, "Last snapshot 8 days ago from computer ‘alt’",
        "(a) time still shown"
    );
    assert_eq!(rows[1].warning_text, "", "(a) same host");
}

/// AC-M6-05-10: (a) the confirmation names the number of snapshots that get new IDs, in the
/// singular and the plural.
#[test]
fn ac_m6_05_10_confirm_text_names_the_snapshot_count() {
    assert_eq!(confirm_text(1), "1 snapshot gets a new ID.", "(a) singular");
    assert_eq!(confirm_text(3), "3 snapshots get new IDs.", "(a) plural");
}

/// A backup whose description cannot be read says so in one translated sentence, under its ID,
/// without the raw reason the daemon gives; an unchanged source shows one path; no orphaned
/// backups, no orphaned line.
#[test]
fn m6_05_unreadable_unchanged_source_and_orphaned_line() {
    let clock = FakeClock::new(NOW);
    let mut unreadable = backup("x9", "2026-11-01T09:00:00Z", "alt");
    unreadable.name = None;
    unreadable.source = None;
    unreadable.mapped_source = None;
    let raw = "the metadata document is no valid JSON document: expected ident at line 1 column 2";
    unreadable.unreadable = Some(raw.to_string());
    let mut same = backup("b3", "2026-11-01T09:00:00Z", "alt");
    same.mapped_source = same.source.clone();
    let rows = adopt_rows(&listing(vec![unreadable, same]), "neu", &clock);
    assert_eq!(rows[0].name, "x9", "the ID stands for the name");
    assert_eq!(
        rows[0].unreadable_text, "The description cannot be read.",
        "one sentence"
    );
    assert!(
        !rows[0].unreadable_text.contains("JSON"),
        "no raw detail in the row: {}",
        rows[0].unreadable_text
    );
    assert_eq!(rows[0].source_text, "", "no source");
    assert_eq!(
        rows[1].source_text, "Source /home/owner/Dokumente",
        "one path"
    );
    assert_eq!(orphaned_text(0), "", "no line without orphaned backups");
    assert_eq!(
        orphaned_text(2),
        "Orphaned: 2 backups without a description – searchable under ‘Restore › Orphaned’.",
        "orphaned line"
    );
}

/// AC-M6-05-3, AC-M6-05-4: the days in the row are whole days rounded down, like the 7 days of
/// the warning: 6 days 23 hours reads «6 days ago» and warns, 7 days 1 hour reads «7 days ago»
/// and does not.
#[test]
fn ac_m6_05_3_row_days_agree_with_the_warning() {
    let clock = FakeClock::new(NOW);
    let rows = adopt_rows(
        &listing(vec![
            backup("b1", "2026-11-24T10:00:00Z", "alt"),
            backup("b2", "2026-11-24T08:00:00Z", "alt"),
        ]),
        "neu",
        &clock,
    );
    assert_eq!(
        rows[0].latest_text, "Last snapshot 6 days ago from computer ‘alt’",
        "6 d 23 h"
    );
    assert_ne!(rows[0].warning_text, "", "6 d 23 h warns");
    assert_eq!(
        rows[1].latest_text, "Last snapshot 7 days ago from computer ‘alt’",
        "7 d 1 h"
    );
    assert_eq!(rows[1].warning_text, "", "7 d 1 h does not warn");
}

/// AC-M6-05-3 (a): a row without a host leaves the computer out but still warns; one without a
/// time has no time line; one under a day old or ahead of the clock names the point in time,
/// never «0 days» or a negative number; a host is shown as it is, even with a placeholder in it.
#[test]
fn ac_m6_05_3_row_without_time_or_host() {
    let clock = FakeClock::new(NOW);
    let mut no_time = backup("b2", "", "alt");
    no_time.latest_time = None;
    let rows = adopt_rows(
        &listing(vec![
            backup("b1", "2026-11-28T09:00:00Z", ""),
            no_time,
            backup("b3", "2026-12-01T08:00:00Z", "alt"),
            backup("b4", "2026-12-04T09:00:00Z", "alt"),
            backup("b5", "2026-11-28T09:00:00Z", "%1 <b>x</b>"),
        ]),
        "neu",
        &clock,
    );
    assert_eq!(
        rows[0].latest_text, "Last snapshot 3 days ago",
        "no host, no quotes"
    );
    assert_ne!(rows[0].warning_text, "", "an unknown host still warns");
    assert_eq!(rows[1].latest_text, "", "no time, no line");
    assert_eq!(rows[1].warning_text, "", "no time, no warning");
    assert!(
        !rows[2].latest_text.contains("0 days")
            && rows[2].latest_text.contains("from computer ‘alt’"),
        "under a day: {}",
        rows[2].latest_text
    );
    assert!(
        !rows[3].latest_text.contains('-'),
        "ahead of the clock: {}",
        rows[3].latest_text
    );
    assert_ne!(rows[3].warning_text, "", "ahead of the clock warns");
    assert_eq!(
        rows[4].latest_text, "Last snapshot 3 days ago from computer ‘%1 <b>x</b>’",
        "the host as it is"
    );
}

/// AC-M6-05-10 (a): no snapshots and many snapshots are named with their number too.
#[test]
fn ac_m6_05_10_confirm_text_zero_and_many() {
    assert_eq!(confirm_text(0), "0 snapshots get new IDs.", "(a) none");
    assert!(
        confirm_text(1001).contains("snapshots get new IDs."),
        "(a) many: {}",
        confirm_text(1001)
    );
    assert!(
        confirm_text(1001)
            .replace([',', '\u{2019}', '.', ' '], "")
            .starts_with("1001"),
        "(a) the number"
    );
}

/// The orphaned line counts orphaned backups, not their snapshots and not described backups.
#[test]
fn m6_05_orphaned_line_counts_backups() {
    let orphan = |id: &str| kestic_daemon::dbus_api::OrphanedBackupDto {
        backup_id: id.to_string(),
        count: 5,
        latest_time: None,
        latest_hostname: None,
        snapshots: Vec::new(),
    };
    let dto = DestinationSnapshotsDto {
        destination_id: "d1".to_string(),
        error_kind: None,
        error_detail: None,
        backups: Vec::new(),
        unassigned: Vec::new(),
        orphaned: vec![orphan("x1"), orphan("x2")],
        described: vec![orphan("b1")],
    };
    assert_eq!(orphaned_count(&dto), 2, "two orphaned backups");
}

fn meta_run(dest: &str, status: RunStatus) -> Run {
    let clock = FakeClock::new(NOW);
    let mut run = Run::new_meta(
        &clock,
        kestic_core::model::DestinationId::parse(dest).expect("dest id"),
        None,
    )
    .expect("run");
    match status {
        RunStatus::Running => {}
        RunStatus::Ok => run.finish_ok(&clock, Some(0)).expect("ok"),
        RunStatus::Error => run.finish_error(&clock, Some(1), None).expect("error"),
        RunStatus::Warning => run.finish_warning(&clock, Some(3), None).expect("warning"),
        RunStatus::Cancelled => run.finish_cancelled(&clock, None).expect("cancelled"),
        RunStatus::Interrupted => run
            .finish_interrupted(&clock, None, None)
            .expect("interrupted"),
        RunStatus::Pending => run
            .defer_to_pending(&clock, kestic_core::model::PendingReason::Queued, None)
            .expect("defer"),
    }
    run
}

/// After «Take Over» the page waits for its run while it is not listed yet or still runs; it
/// ends ok, or with the reason of a failed run (its status without one); the page opened during
/// an adoption on its destination waits for that run, not for one of another destination or a
/// metadata run of one backup.
#[test]
fn m6_05_page_waits_for_the_adoption_run() {
    let clock = FakeClock::new(NOW);
    let running = meta_run("dddddddd", RunStatus::Running);
    let id = running.id().as_str().to_string();
    assert!(
        adoption_progress(&[], "dddddddd", &id).waiting,
        "not listed yet"
    );
    assert!(
        adoption_progress(std::slice::from_ref(&running), "dddddddd", &id).waiting,
        "running"
    );

    let mut ok = running.clone();
    ok.finish_ok(&clock, Some(0)).expect("ok");
    let progress = adoption_progress(&[ok], "dddddddd", &id);
    assert!(
        !progress.waiting && progress.ended && progress.ok,
        "ended ok: {progress:?}"
    );
    let mut failed = running.clone();
    failed.finish_error(&clock, Some(1), None).expect("error");
    let progress = adoption_progress(&[failed], "dddddddd", &id);
    assert!(
        !progress.waiting && progress.ended && !progress.ok,
        "ended with an error"
    );
    assert_ne!(
        progress.error_text, "",
        "the status of a failed run without a reason"
    );
    let mut explained = running.clone();
    explained
        .finish_error(&clock, Some(1), None)
        .expect("error");
    explained.set_summary_message(Some("the destination is locked".to_string()));
    assert_eq!(
        adoption_progress(&[explained], "dddddddd", &id).error_text,
        "the destination is locked",
        "the reason of a failed run"
    );

    let mut stopped = running.clone();
    stopped
        .finish_interrupted(
            &clock,
            None,
            Some(kestic_i18n::codes::InterruptionReason::Stop),
        )
        .expect("interrupted");
    stopped.set_summary_message(Some("Unterbrochen, weil Kestic beendet wurde".to_string()));
    assert_eq!(
        adoption_progress(&[stopped], "dddddddd", &id).error_text,
        "Interrupted because Kestic was stopped",
        "interrupted adoption uses interruption_reason (Stop) in GUI locale"
    );
    let mut slept = running.clone();
    slept
        .finish_interrupted(
            &clock,
            None,
            Some(kestic_i18n::codes::InterruptionReason::Sleep),
        )
        .expect("interrupted");
    slept.set_summary_message(Some("Vom Ruhezustand unterbrochen".to_string()));
    assert_eq!(
        adoption_progress(&[slept], "dddddddd", &id).error_text,
        "Interrupted by system sleep",
        "interrupted adoption uses interruption_reason (Sleep) in GUI locale"
    );
    let mut crashed = running.clone();
    crashed
        .finish_interrupted(&clock, None, None)
        .expect("interrupted");
    crashed.set_summary_message(Some("Interrupted by system sleep".to_string()));
    assert_eq!(
        adoption_progress(&[crashed], "dddddddd", &id).error_text,
        "Interrupted",
        "interrupted adoption without reason falls back to neutral Interrupted"
    );

    assert_eq!(
        adoption_progress(std::slice::from_ref(&running), "dddddddd", "").run_id,
        id,
        "the adoption that runs on the destination"
    );
    assert!(
        !adoption_progress(&[running], "eeeeeeee", "").waiting,
        "another destination"
    );
    let one_backup = Run::new_meta(
        &clock,
        kestic_core::model::DestinationId::parse("dddddddd").expect("dest id"),
        Some(kestic_core::model::BackupId::parse("bbbbcccc").expect("id")),
    )
    .expect("run");
    assert!(
        !adoption_progress(&[one_backup], "dddddddd", "").waiting,
        "metadata of one backup"
    );
}

/// AC-M6-05-10 (a): a backup whose description cannot be read cannot be ticked, so the
/// confirmation never counts its snapshots; a readable one can.
#[test]
fn ac_m6_05_10_unreadable_backup_cannot_be_selected() {
    let clock = FakeClock::new(NOW);
    let mut broken = backup("b2", "2026-11-28T09:00:00Z", "alt");
    broken.unreadable = Some("bad json".to_string());
    let rows = adopt_rows(
        &listing(vec![backup("b1", "2026-11-28T09:00:00Z", "alt"), broken]),
        "neu",
        &clock,
    );
    assert!(rows[0].selectable, "(a) a readable backup can be ticked");
    assert!(
        !rows[1].selectable,
        "(a) an unreadable backup cannot be ticked"
    );
}

fn summary_dto() -> RepositorySummaryDto {
    RepositorySummaryDto {
        destination_id: "d1".to_string(),
        error_kind: None,
        error_detail: None,
        repository_id: Some("1a2b3c4d5e6f7a8b".to_string()),
        snapshot_count: 6,
        hosts: vec![
            kestic_daemon::dbus_api::RepositoryHostDto {
                hostname: "alt".to_string(),
                backup_count: 2,
                this_computer: false,
            },
            kestic_daemon::dbus_api::RepositoryHostDto {
                hostname: "neu".to_string(),
                backup_count: 1,
                this_computer: true,
            },
        ],
        untagged_count: 2,
    }
}

fn manual_only() -> MaintenanceSchedule {
    MaintenanceSchedule {
        prune: MaintenanceEntrySchedule::ManualOnly,
        check: MaintenanceEntrySchedule::ManualOnly,
        ..MaintenanceSchedule::default()
    }
}

/// AC-M6-05-7 (a): the step «Summary» shows (a1) the short repository ID, (a2) the number of
/// snapshots, (a3) the Kestic backups per computer with this computer marked and (a4) the
/// snapshots without a Kestic tag.
#[test]
fn ac_m6_05_7_summary_view_lines() {
    let view = summary_view(Some(&summary_dto()), None, String::new());
    assert_eq!(view.repository_text, "Repository ID: 1a2b3c4d", "(a1)");
    assert_eq!(view.snapshots_text, "6 snapshots", "(a2)");
    assert_eq!(
        view.host_lines,
        vec![
            "‘alt’: 2 Kestic backups".to_string(),
            "‘neu’ (this computer): 1 Kestic backup".to_string()
        ],
        "(a3)"
    );
    assert_eq!(
        view.untagged_text, "2 snapshots without a Kestic tag",
        "(a4)"
    );
}

/// AC-M6-05-7 (c): the maintenance line comes from the saved destination: (c1) «Manual only»
/// for prune and check shows it, (c2) the default shows nothing, (c3) only one of them by hand
/// shows nothing, (c4) a destination not in the state shows nothing.
#[test]
fn ac_m6_05_7_summary_maintenance_from_saved_destination() {
    let dto = summary_dto();
    let line = |m: Option<&MaintenanceSchedule>| summary_view(Some(&dto), m, String::new());
    assert_eq!(
        line(Some(&manual_only())).maintenance_text,
        "Maintenance: Manual only",
        "(c1)"
    );
    assert_eq!(
        line(Some(&MaintenanceSchedule::default())).maintenance_text,
        "",
        "(c2)"
    );
    let half = MaintenanceSchedule {
        check: MaintenanceSchedule::default().check,
        ..manual_only()
    };
    assert_eq!(line(Some(&half)).maintenance_text, "", "(c3)");
    assert_eq!(line(None).maintenance_text, "", "(c4)");
}

/// AC-M6-05-7 (a), (c): when the snapshots cannot be listed, (1) the counts are left out
/// instead of showing 0, (2) the reason is shown, (3) the maintenance line stays, and (4) an
/// unknown repository ID says so; (5) an empty host is an unknown computer.
#[test]
fn ac_m6_05_7_summary_view_without_listing() {
    let mut dto = summary_dto();
    dto.repository_id = None;
    let view = summary_view(Some(&dto), Some(&manual_only()), "No answer".to_string());
    assert_eq!(view.snapshots_text, "", "(1) snapshots");
    assert!(
        view.host_lines.is_empty(),
        "(1) hosts: {:?}",
        view.host_lines
    );
    assert_eq!(view.untagged_text, "", "(1) untagged");
    assert_eq!(view.error_text, "No answer", "(2)");
    assert_eq!(view.maintenance_text, "Maintenance: Manual only", "(3)");
    assert_eq!(view.repository_text, "Repository ID unknown", "(4)");
    dto.hosts[0].hostname = String::new();
    let view = summary_view(Some(&dto), None, String::new());
    assert_eq!(
        view.host_lines[0], "Unknown computer: 2 Kestic backups",
        "(5)"
    );
}

/// AC-M6-05-8 (a): the overview of an instance without backups names (a1) the first destination
/// in config order whose repository holds backups of other computers, (a2) without asking the
/// destinations after it; (a3) a destination that cannot be read or (a4) holds no such backup
/// is passed over, and (a5) none is found when no destination has any.
#[test]
fn ac_m6_05_8_first_destination_with_found_backups() {
    let ids: Vec<String> = ["d1", "d2", "d3", "d4"].map(String::from).into();
    let mut asked = Vec::new();
    let found = first_with_found_backups(&ids, |id| {
        asked.push(id.to_string());
        match id {
            "d1" => Err("unreachable"),
            "d2" => Ok(listing(Vec::new())),
            _ => Ok(listing(vec![backup("b1", "2026-11-28T09:00:00Z", "alt")])),
        }
    });
    assert_eq!(
        found.destination_id.as_deref(),
        Some("d3"),
        "(a1), (a3), (a4)"
    );
    assert_eq!(asked, vec!["d1", "d2", "d3"], "(a2) d4 is not asked");
    assert!(
        !found.complete,
        "(a3) an unreadable destination makes the answer incomplete"
    );
    let failed = AdoptableBackupsDto {
        error_kind: Some(ErrorKind::DestinationUnreachable),
        ..listing(vec![backup("b1", "2026-11-28T09:00:00Z", "alt")])
    };
    assert_eq!(
        first_with_found_backups(&ids[..1], |_| Ok::<_, ()>(failed.clone())),
        FoundBackups {
            destination_id: None,
            complete: false,
        },
        "(a3) a listing with an error"
    );
    assert_eq!(
        first_with_found_backups(&ids, |_| Ok::<_, ()>(listing(Vec::new()))),
        FoundBackups {
            destination_id: None,
            complete: true,
        },
        "(a5)"
    );
    assert_eq!(
        found_backups_heading("NAS"),
        "Backups found on ‘NAS’",
        "(a) heading"
    );
}

/// Issue #482 (locale parity): under a German GUI locale (`LANG=en_US.UTF-8`, `LANGUAGE=de`),
/// `adoption_progress` translates `InterruptionReason::Stop`, `InterruptionReason::Sleep`, and
/// `None` through the compiled `kestic.mo` catalog.
#[test]
fn issue_482_adopt_interrupted_reasons_translate_in_german_gui_locale() {
    use kestic_i18n::codes::InterruptionReason;

    const CHILD: &str = "KESTIC_TEST_ADOPT_INTERRUPTED_DE_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let _qt_core_app = cxx_qt_lib::QCoreApplication::new();
        cxx_kde_frameworks::ki18n::KLocalizedString::set_application_domain(
            &cxx_qt_lib::QByteArray::from("kestic"),
        );
        let clock = FakeClock::new(NOW);
        let base = meta_run("dddddddd", RunStatus::Running);
        let id = base.id().as_str().to_string();

        let mut stopped = base.clone();
        stopped
            .finish_interrupted(&clock, None, Some(InterruptionReason::Stop))
            .expect("interrupted");
        stopped.set_summary_message(Some("Interrupted because Kestic was stopped".to_string()));
        assert_eq!(
            adoption_progress(&[stopped], "dddddddd", &id).error_text,
            "Unterbrochen, weil Kestic beendet wurde",
            "(de) stop reason"
        );

        let mut slept = base.clone();
        slept
            .finish_interrupted(&clock, None, Some(InterruptionReason::Sleep))
            .expect("interrupted");
        slept.set_summary_message(Some("Interrupted by system sleep".to_string()));
        assert_eq!(
            adoption_progress(&[slept], "dddddddd", &id).error_text,
            "Vom Ruhezustand unterbrochen",
            "(de) sleep reason"
        );

        let mut unknown = base;
        unknown
            .finish_interrupted(&clock, None, None)
            .expect("interrupted");
        unknown.set_summary_message(Some("Interrupted by system sleep".to_string()));
        assert_eq!(
            adoption_progress(&[unknown], "dddddddd", &id).error_text,
            "Unterbrochen",
            "(de) neutral interrupted"
        );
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
            "adopt::tests::issue_482_adopt_interrupted_reasons_translate_in_german_gui_locale",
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
