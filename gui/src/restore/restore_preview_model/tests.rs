// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::super::snapshot_query::{Fetched, status_outcome};
use super::*;
use kestic_daemon::dbus_api::{
    ListPageDto, RestoreOriginalDto, RestorePreviewTargetDto, RestoreSuggestionDto,
    RestoreTargetCheckDto, SnapshotQueryStatusDto,
};
use kestic_i18n::codes::RunKindCode;

fn preview(counts: (u64, u64, u64, u64)) -> RestorePreviewResultDto {
    RestorePreviewResultDto {
        suggestion: RestoreSuggestionDto {
            new_folder: "/home/u/Restored/x".into(),
            original: RestoreOriginalDto {
                original_dir: "/home/u".into(),
                mapped_dir: Some("/home/u".into()),
                mapping: None,
                needs_user_choice: false,
            },
        },
        target: RestorePreviewTargetDto {
            target: RestoreTarget::Original {
                dir: "/home/u".into(),
            },
            check: RestoreTargetCheckDto {
                code: RestoreTargetCode::ExistsNotEmpty,
                detail: "/home/u".into(),
            },
        },
        new_files: counts.0,
        overwritten_files: counts.1,
        kept_files: counts.2,
        identical_files: counts.3,
        bytes_to_write: 0,
        entries: ListPageDto {
            items: Vec::new(),
            offset: 0,
            total: 0,
            matched: 0,
            too_large: false,
        },
        notes: Vec::new(),
        mount_warnings: Vec::new(),
    }
}

/// A preview that stopped at the memory limit counts nothing; one whose list is only too
/// large to show keeps its counts and allows the restore.
#[test]
fn preview_stopped_at_the_memory_limit_is_told_apart() {
    let mut stopped = preview((0, 0, 0, 0));
    stopped.entries.too_large = true;
    assert!(preview_stopped(&stopped), "too large, nothing counted");
    let mut long = preview((900, 100, 0, 0));
    long.entries.too_large = true;
    assert!(!preview_stopped(&long), "too large to show, counted");
    assert!(!preview_stopped(&preview((0, 0, 0, 0))), "an empty preview");
}

#[test]
fn summary_names_the_outcomes_that_occur() {
    assert_eq!(
        summary_text(&preview((117, 0, 3, 0))),
        "117 files new · 3 existing files will not be overwritten"
    );
    assert_eq!(
        summary_text(&preview((0, 1, 0, 2))),
        "1 existing file will be overwritten · 2 files unchanged"
    );
    assert_eq!(
        consequence_text(),
        "Existing files will be overwritten. This cannot be undone."
    );
    assert_eq!(title_text(3), "Restore 3 Items");
    assert_eq!(title_text(0), "Restore Snapshot");
}

/// AC-M6-40-4 (c): the overwrite dialog names the number of overwritten files once: in the
/// summary, while the line of the consequence carries no number.
#[test]
fn ac_m6_40_4_overwrite_count_once() {
    let summary = summary_text(&preview((0, 4, 0, 0)));
    let shown = format!("{summary}. {}", consequence_text());
    assert!(
        !consequence_text().chars().any(|c| c.is_ascii_digit()),
        "(c) the consequence carries no number: {shown}"
    );
    assert_eq!(
        shown.matches('4').count(),
        1,
        "(c) the number stands once: {shown}"
    );
}

fn mapped_preview() -> RestorePreviewResultDto {
    let mut p = preview((0, 0, 0, 0));
    p.suggestion.original = RestoreOriginalDto {
        original_dir: "/home/alt/Dokumente".into(),
        mapped_dir: Some("/home/neu/Dokumente".into()),
        mapping: Some(("alt".into(), "neu".into())),
        needs_user_choice: false,
    };
    p
}

/// AC-M4-06-1 (b), GUI part: the dialog names the original folder and the mapping
/// `alt → neu`; without a mapping it says nothing.
#[test]
fn ac_m4_06_1_dialog_names_the_mapping() {
    let p = mapped_preview();
    assert_eq!(
        mapping_text(&p.suggestion.original),
        "Original: /home/alt/Dokumente (alt → neu)",
        "(b)"
    );
    assert_eq!(
        mapping_text(&preview((0, 0, 0, 0)).suggestion.original),
        "",
        "(b) nothing mapped, nothing shown"
    );
}

/// AC-M6-59-2 (a), unit part: a restore into a new folder has no mount warnings.
#[test]
fn ac_m6_59_2_new_folder_has_no_mount_warning() {
    assert_eq!(mount_warning_text(&[]), "", "(a) no mount warning");
    let warned = mount_warning_text(&["/mnt/other".to_string()]);
    assert!(
        warned.contains("/mnt/other"),
        "warning names the mount: {warned}"
    );
}

/// AC-M4-06-2: when the user changes the suggested original location to a folder of their
/// own, (a) the chosen folder is the target.
#[test]
fn ac_m4_06_2_chosen_folder_replaces_the_suggestion() {
    let mut model = RestorePreviewModelRust {
        result: Some(mapped_preview()),
        choice: Choice::Original,
        ..RestorePreviewModelRust::default()
    };
    assert_eq!(
        model.target(),
        Some(RestoreTarget::Original {
            dir: "/home/neu/Dokumente".into()
        }),
        "the suggestion before the change"
    );
    model.choice = Choice::Folder("/home/neu/Elsewhere".into());
    assert_eq!(
        model.target(),
        Some(RestoreTarget::NewFolder {
            dir: "/home/neu/Elsewhere".into()
        }),
        "(a) the chosen folder"
    );
}

/// AC-M4-06-4 (a), GUI part: a missing mapped folder is named with the request to choose a
/// folder.
#[test]
fn ac_m4_06_4_missing_mapped_folder_asks_for_a_folder() {
    let mut original = mapped_preview().suggestion.original;
    original.mapped_dir = Some("/nonexistent/neu/Projekte".into());
    original.needs_user_choice = true;
    assert_eq!(
        original_note(&original),
        "/nonexistent/neu/Projekte does not exist; choose a folder",
        "(a)"
    );
}

/// A preview the daemon refuses for its target cannot succeed on «Retry»: (a) a failed
/// query with `invalid_target` is a refusal, (b) one with another error code is not, and
/// (c) neither is one without an error code.
#[test]
fn failed_preview_tells_a_refused_target_from_other_errors() {
    let failed_kind = |kind| {
        let status = SnapshotQueryStatusDto {
            state: "error".to_string(),
            error_kind: kind,
            error_detail: Some("/home/u".to_string()),
            result: None,
        };
        match status_outcome(status) {
            Fetched::Failed(failure) => failure.kind,
            _ => panic!("a failed preview is a failure"),
        }
    };
    assert!(
        refuses_target(failed_kind(Some(ErrorKind::InvalidTarget))),
        "(a)"
    );
    assert!(
        !refuses_target(failed_kind(Some(ErrorKind::Unknown))),
        "(b)"
    );
    assert!(!refuses_target(failed_kind(None)), "(c)");
}

#[test]
fn modes_follow_the_list_order_and_default_to_never() {
    assert_eq!(mode_of(0), RestoreOverwrite::Never);
    assert_eq!(mode_of(3), RestoreOverwrite::Always);
    assert_eq!(mode_of(9), RestoreOverwrite::Never);
}

fn ended_run(
    status: RunStatus,
    reason: Option<kestic_i18n::codes::InterruptionReason>,
    summary: Option<&str>,
) -> RunDetailDto {
    let clock = kestic_core::clock::FakeClock::new(time::macros::datetime!(2026-11-15 12:00 UTC));
    let dest = kestic_core::model::DestinationId::generate().expect("destination id");
    let mut run = kestic_core::model::Run::new_restore(&clock, dest, None).expect("run");
    match status {
        RunStatus::Interrupted => {
            run.finish_interrupted(&clock, None, reason)
                .expect("interrupted");
        }
        RunStatus::Error => {
            run.finish_error(&clock, Some(1), None).expect("error");
        }
        RunStatus::Ok => {
            run.finish_ok(&clock, Some(0)).expect("ok");
        }
        RunStatus::Cancelled => {
            run.finish_cancelled(&clock, None).expect("cancelled");
        }
        RunStatus::Warning => {
            run.finish_warning(&clock, Some(3), None).expect("warning");
        }
        RunStatus::Running => {}
        RunStatus::Pending => {
            run.defer_to_pending(&clock, kestic_core::model::PendingReason::Queued, None)
                .expect("defer");
        }
    }
    run.set_summary_message(summary.map(str::to_string));
    RunDetailDto {
        run,
        backup_name: None,
        destination_name: "NAS".into(),
        log_lines: Vec::new(),
        transparent_commands: Vec::new(),
        error_action: None,
        error_raw_detail: None,
        unreadable_files: Vec::new(),
        error_kind: None,
        error_exit_code: Some(1),
    }
}

#[test]
fn ended_restore_never_names_a_backup() {
    use kestic_i18n::codes::InterruptionReason;

    assert_eq!(
        run_end_text(
            &ended_run(
                RunStatus::Interrupted,
                Some(InterruptionReason::Sleep),
                Some("Vom Ruhezustand unterbrochen"),
            ),
            "/media/disk"
        ),
        "Interrupted by system sleep"
    );
    assert_eq!(
        run_end_text(
            &ended_run(
                RunStatus::Interrupted,
                Some(InterruptionReason::Stop),
                Some("Unterbrochen, weil Kestic beendet wurde"),
            ),
            "/media/disk"
        ),
        "Interrupted because Kestic was stopped"
    );
    assert_eq!(
        run_end_text(
            &ended_run(
                RunStatus::Interrupted,
                None,
                Some("Interrupted by system sleep"),
            ),
            "/media/disk"
        ),
        "Interrupted",
        "ended at daemon start: no cause is named even if summary_message is set"
    );
    assert_eq!(
        run_end_text(
            &ended_run(RunStatus::Error, None, Some("restic failed")),
            "/media/disk"
        ),
        "Restore failed"
    );
}

/// Issue #482 (locale parity): under a German GUI locale (`LANG=en_US.UTF-8`, `LANGUAGE=de`),
/// `run_end_text` translates `InterruptionReason::Sleep`, `InterruptionReason::Stop`, and
/// `None` through the compiled `kestic.mo` catalog.
#[test]
fn issue_482_restore_interrupted_reasons_translate_in_german_gui_locale() {
    use kestic_i18n::codes::InterruptionReason;

    const CHILD: &str = "KESTIC_TEST_RESTORE_INTERRUPTED_DE_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let _qt_core_app = cxx_qt_lib::QCoreApplication::new();
        cxx_kde_frameworks::ki18n::KLocalizedString::set_application_domain(
            &cxx_qt_lib::QByteArray::from("kestic"),
        );
        assert_eq!(
            run_end_text(
                &ended_run(
                    RunStatus::Interrupted,
                    Some(InterruptionReason::Sleep),
                    Some("Interrupted by system sleep"),
                ),
                "/media/disk"
            ),
            "Vom Ruhezustand unterbrochen",
            "(de) sleep reason"
        );
        assert_eq!(
            run_end_text(
                &ended_run(
                    RunStatus::Interrupted,
                    Some(InterruptionReason::Stop),
                    Some("Interrupted because Kestic was stopped"),
                ),
                "/media/disk"
            ),
            "Unterbrochen, weil Kestic beendet wurde",
            "(de) stop reason"
        );
        assert_eq!(
            run_end_text(
                &ended_run(
                    RunStatus::Interrupted,
                    None,
                    Some("Interrupted by system sleep"),
                ),
                "/media/disk"
            ),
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
            "restore::restore_preview_model::tests::issue_482_restore_interrupted_reasons_translate_in_german_gui_locale",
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

/// AC-M6-44-1: the end message of a successful restore (a) names the number of files, in
/// singular and plural, and the folder, and (b) shortens a long
/// folder in the middle, so its start and its end stay visible.
#[test]
fn ac_m6_44_1_restored_message_names_the_folder() {
    assert_eq!(
        restored_text(1, "/media/disk/Restored"),
        "1 file restored to /media/disk/Restored",
        "(a) singular"
    );
    assert_eq!(
        restored_text(120, "/media/disk/Restored"),
        "120 files restored to /media/disk/Restored",
        "(a) plural"
    );
    let start = "/media/disk/Restored/";
    let end = "/Home 2026-11-15 12-00";
    let long = format!("{start}{}{end}", "deep/".repeat(20));
    let text = restored_text(1, &long);
    let folder = text
        .strip_prefix("1 file restored to ")
        .expect("(b) the message keeps its words");
    assert_eq!(
        folder.chars().count(),
        DONE_FOLDER_MAX_CHARS,
        "(b) the folder is shortened: {folder}"
    );
    assert!(folder.starts_with(start), "(b) the start stays: {folder}");
    assert!(folder.ends_with(end), "(b) the end stays: {folder}");
    assert!(folder.contains('…'), "(b) marked in the middle: {folder}");
}

/// AC-M6-44-1 (b): a short text stays as it is; a long one keeps its first and last
/// characters around «…».
#[test]
fn ac_m6_44_1_elide_middle_keeps_both_ends() {
    assert_eq!(elide_middle("short", 10), "short");
    assert_eq!(elide_middle("abcdefghij", 10), "abcdefghij");
    assert_eq!(elide_middle("abcdefghijk", 6), "ab…ijk");
    assert_eq!(elide_middle("äöüäöüäöü", 5), "äö…öü");
}

/// AC-M4-05-30 (banner part): the line of a running restore names (a) no speed before one
/// is known and (b) the speed once it is.
#[test]
fn ac_m4_05_30_running_restore_line_names_the_speed() {
    assert_eq!(
        restore_progress_text("Home: restoring · 1%", 0),
        "Home: restoring · 1%",
        "(a) no speed yet"
    );
    assert_eq!(
        restore_progress_text("Home: restoring · 1%", 4_000_000),
        format!("Home: restoring · 1% · {}/s", format_bytes(4_000_000)),
        "(b) with the speed"
    );
}

/// AC-M4-05-29 (b, unit part): a cancelled and an interrupted restore end in neutral states
/// of their own, a failed one in «error».
#[test]
fn ac_m4_05_29_cancelled_and_interrupted_restores_are_no_errors() {
    assert_eq!(
        run_state_of(RunStatus::Cancelled),
        "cancelled",
        "(b) cancelled"
    );
    assert_eq!(
        run_state_of(RunStatus::Interrupted),
        "interrupted",
        "(b) interrupted"
    );
    assert_eq!(
        run_state_of(RunStatus::Error),
        "error",
        "a failure stays an error"
    );
    assert_eq!(run_state_of(RunStatus::Ok), "ok", "ok");
}

/// AC-M6-40-4 (d, unit part): the progress bar of a running restore is indeterminate while
/// restic counts the files and follows the percentage afterwards.
#[test]
fn ac_m6_40_4_restore_progress_share() {
    assert!(
        run_percent_of(RunProgressPhase::Scanning, 0.0) < 0.0,
        "(d) no share while scanning"
    );
    assert!(
        (run_percent_of(RunProgressPhase::ScanFinished, 42.0) - 42.0).abs() < f64::EPSILON,
        "(d) the share once the total is known"
    );
}

fn progress(phase: RunProgressPhase, percent_done: f64, total_bytes: u64) -> ActiveRunProgressDto {
    ActiveRunProgressDto {
        run_id: "run-1".into(),
        kind: RunKindCode::Restore,
        backup_id: Some("b1".into()),
        backup_name: "Home".into(),
        phase,
        percent_done,
        bytes_done: 0,
        total_bytes,
        files_done: 0,
        speed_bps: 0,
        seconds_remaining: 0,
        errors: 0,
    }
}

/// AC-M6-40-4 (d): the daemon's progress of a running restore reaches the banner's bar.
#[test]
fn ac_m6_40_4_restore_progress_from_daemon() {
    let (_, scanning) = running_line(&progress(RunProgressPhase::Scanning, 0.0, 0), "");
    assert!(
        scanning < 0.0,
        "(d) the bar runs without a share while scanning"
    );
    let (_, known) = running_line(&progress(RunProgressPhase::ScanFinished, 42.0, 1000), "");
    assert!(
        (known - 42.0).abs() < f64::EPSILON,
        "(d) the bar shows the share once the total is known"
    );
}

/// AC-M7-496-2 (a, b): the restore banner includes the target folder concisely during
/// start, queue wait and progress updates, eliding long paths in the middle while keeping
/// percentage and speed intact.
#[test]
fn ac_m7_496_2_running_banner_includes_target_folder() {
    let short = "/tmp/restored-docs";
    assert_eq!(
        starting_restore_text(short),
        "Restoring files… · Folder: /tmp/restored-docs",
        "(a) starting banner includes target folder"
    );
    assert_eq!(
        starting_restore_text(""),
        "Restoring files…",
        "(a) empty target omits folder"
    );
    assert_eq!(
        starting_restore_text("/tmp/dir "),
        "Restoring files… · Folder: /tmp/dir ",
        "(a) preserves valid trailing whitespace in folder path"
    );
    assert_eq!(
        folder_suffix_with(
            "Home: restoring · 46%",
            "/home/alice/Restored/Home 2026-11-15 12-00",
            Some(Path::new("/home/alice")),
        ),
        "Home: restoring · 46% · Folder: ~/Restored/Home 2026-11-15 12-00",
        "(a) banner shortens $HOME prefix to ~"
    );
    assert_eq!(
        waiting_restore_text(short),
        "Waiting: another run on this destination · Folder: /tmp/restored-docs",
        "(a) waiting banner includes target folder"
    );
    let mut p = progress(RunProgressPhase::ScanFinished, 46.0, 1000);
    p.speed_bps = 4_000_000;
    let (line, pct) = running_line(&p, short);
    assert_eq!(
        line,
        format!(
            "Home: restoring · 46% · {}/s · Folder: /tmp/restored-docs",
            format_bytes(4_000_000)
        ),
        "(a, b) running banner keeps percent and speed and adds target folder"
    );
    assert!((pct - 46.0).abs() < f64::EPSILON, "(b) percent kept");

    let long = format!("/tmp/start/{}/end-folder", "segment/".repeat(12));
    let (elided_line, _) = running_line(&p, &long);
    let folder_part = elided_line
        .split("Folder: ")
        .nth(1)
        .expect("(a) long running line carries Folder:");
    assert!(
        folder_part.chars().count() <= DONE_FOLDER_MAX_CHARS,
        "(a) long target elided to <= {DONE_FOLDER_MAX_CHARS} chars: {folder_part}"
    );
    assert!(
        folder_part.contains('…'),
        "(a) middle ellipsis: {folder_part}"
    );
    assert!(
        folder_part.starts_with("/tmp/start/") && folder_part.ends_with("/end-folder"),
        "(a) keeps both ends: {folder_part}"
    );
}

/// AC-M9-155-3 (a): `running_line` includes live error counts in both scanning and percentage
/// states with singular/plural and keeps `errors == 0` unchanged.
#[test]
fn ac_m9_155_3_restore_banner_shows_live_error_count() {
    let mut scan = progress(RunProgressPhase::Scanning, 0.0, 0);
    assert_eq!(running_line(&scan, "").0, "Home: restoring");
    scan.errors = 1;
    assert_eq!(running_line(&scan, "").0, "Home: restoring · 1 error");
    scan.errors = 3;
    assert_eq!(running_line(&scan, "").0, "Home: restoring · 3 errors");

    let mut pct = progress(RunProgressPhase::ScanFinished, 46.0, 1000);
    pct.speed_bps = 4_000_000;
    let speed = format_bytes(4_000_000);
    assert_eq!(
        running_line(&pct, "/tmp/out").0,
        format!("Home: restoring · 46% · {speed}/s · Folder: /tmp/out")
    );
    pct.errors = 1;
    assert_eq!(
        running_line(&pct, "/tmp/out").0,
        format!("Home: restoring · 46% · 1 error · {speed}/s · Folder: /tmp/out")
    );
    pct.errors = 3;
    assert_eq!(
        running_line(&pct, "/tmp/out").0,
        format!("Home: restoring · 46% · 3 errors · {speed}/s · Folder: /tmp/out")
    );
}
