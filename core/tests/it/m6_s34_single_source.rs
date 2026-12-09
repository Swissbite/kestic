// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Architecture lints read from the source tree: editor pages leave their domain logic to
//! `core`, every `KesticApp` `qproperty` is read, the daemon shares its progress tail and waits
//! for JobView without polling, and daemon/core error handling never matches translated summary
//! strings.

use kestic_test_support::workspace::workspace_root;
use std::fs;
use std::path::Path;

fn read(rel: &str) -> String {
    fs::read_to_string(workspace_root().join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

/// The files below `rel` with extension `ext`, as (path, text).
fn files(rel: &str, ext: &str) -> Vec<(String, String)> {
    fn walk(dir: &Path, ext: &str, out: &mut Vec<(String, String)>) {
        for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()))
        {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                walk(&path, ext, out);
            } else if path.extension().is_some_and(|x| x == ext) {
                let text = fs::read_to_string(&path).expect("read source");
                out.push((path.to_string_lossy().into_owned(), text));
            }
        }
    }
    let mut out = Vec::new();
    walk(&workspace_root().join(rel), ext, &mut out);
    out.sort();
    out
}

/// Whether `text` contains `word` with no identifier character on either side.
fn has_word(text: &str, word: &str) -> bool {
    let is_ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(word).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let after = text[i + word.len()..].chars().next();
        !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
    })
}

/// Whether QML `text` reads `name`: an occurrence that is not the target of an assignment.
fn read_in_qml(text: &str, name: &str) -> bool {
    let is_ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(name).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let rest = &text[i + name.len()..];
        let assigned = rest.trim_start().starts_with('=') && !rest.trim_start().starts_with("==");
        !before.is_some_and(is_ident) && !rest.starts_with(is_ident) && !assigned
    })
}

/// The names of the functions a QML file declares.
fn qml_functions(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.trim_start().strip_prefix("function "))
        .filter_map(|rest| rest.split('(').next())
        .map(|name| name.trim().to_string())
        .collect()
}

/// AC-M6-34-1 (b): the retention page reads, normalises and matches no policy itself; it asks
/// `core` through the GUI layer.
#[test]
fn ac_m6_34_1_retention_page_has_no_domain_logic() {
    let page = read("gui/src/backup/BackupRetentionPage.qml");
    let functions = qml_functions(&page);
    assert!(
        !functions.iter().any(|f| f == "parseDuration"),
        "(b) no parseDuration: {functions:?}"
    );
    assert!(
        !page.to_lowercase().contains("normaliz"),
        "(b) no normalisation in the retention page"
    );
    for gone in [
        "applyKeepCountField",
        "encodeKeepCount",
        "detectPresetFromFields",
    ] {
        assert!(!has_word(&page, gone), "(b) {gone} is still in the page");
    }
    for call in ["retentionFormJson", "retentionFormState"] {
        assert!(
            page.contains(&format!("appBackend.{call}(")),
            "(b) the page calls {call}"
        );
    }
}

/// AC-M6-34-2 (b): schedule, exclude rules and maintenance keep no domain functions of their
/// own (reading, encoding, normalising, comparing, parsing restic output) and call `core`
/// through the GUI layer.
#[test]
fn ac_m6_34_2_editor_pages_have_no_domain_logic() {
    let pages = [
        (
            "gui/src/backup/BackupScheduleEditPage.qml",
            &[
                "isoWeekdayToKey",
                "parseIsoDateOrToday",
                "currentScheduleObj",
                "normalizedScheduleJson",
            ][..],
            &["scheduleFormJson", "scheduleFormState"][..],
        ),
        (
            "gui/src/backup/BackupExcludesEditPage.qml",
            &[
                "parseSizeLimit",
                "splitNonEmptyLines",
                "splitMarkers",
                "currentExcludesObj",
                "canonicalExcludes",
            ][..],
            &["excludeFormJson", "excludeFormState", "excludeLintFix"][..],
        ),
        (
            "gui/src/destination/DestinationMaintenancePage.qml",
            &[
                "buildEntryObj",
                "normalizeEntry",
                "normalizedSavedObj",
                "currentMaintObj",
                "formatPreviewSummary",
            ][..],
            &[
                "maintenanceFormJson",
                "maintenanceFormState",
                "maintenancePreviewText",
            ][..],
        ),
    ];
    for (path, gone, calls) in pages {
        let page = read(path);
        for name in gone {
            assert!(!has_word(&page, name), "(b) {path} still has {name}");
        }
        assert!(!page.contains(".exec("), "(b) {path} parses with a regex");
        let normalising: Vec<String> = qml_functions(&page)
            .into_iter()
            .filter(|f| f.to_lowercase().contains("normaliz"))
            .collect();
        assert!(
            normalising.is_empty(),
            "(b) {path} normalises: {normalising:?}"
        );
        for call in calls {
            assert!(
                page.contains(&format!("appBackend.{call}(")),
                "(b) {path} calls {call}"
            );
        }
    }
}

/// AC-M6-34-2 (c): a page that reloads from the daemon (after a refused save, AC-M6-36-10)
/// takes the saved value it compares against from the reloaded data, also after an earlier save
/// of its own replaced the binding of that value.
#[test]
fn ac_m6_34_2_editor_pages_reload_their_saved_value() {
    for (path, assignment) in [
        (
            "gui/src/backup/BackupExcludesEditPage.qml",
            "savedExcludesJson = initialData.excludesJson;",
        ),
        (
            "gui/src/backup/BackupRetentionPage.qml",
            "savedPolicyJson = initialData.retentionJson;",
        ),
        (
            "gui/src/backup/BackupScheduleEditPage.qml",
            "savedScheduleJson = initialData.scheduleJson;",
        ),
    ] {
        let page = read(path);
        let start = page
            .find("function reloadFromDaemon()")
            .unwrap_or_else(|| panic!("{path} has reloadFromDaemon"));
        let body = &page[start..];
        let body = &body[..body.find("\n    }\n").expect("end of reloadFromDaemon")];
        assert!(
            body.contains(assignment),
            "(c) {path}: reloadFromDaemon sets `{assignment}`"
        );
    }
}

/// AC-M6-34-3 (a): the GUI takes the interval range and the default of «every n days» from
/// `core` instead of spelling them itself.
#[test]
fn ac_m6_34_3_interval_values_come_from_core() {
    let spelled: Vec<String> = files("gui/src", "rs")
        .into_iter()
        .filter(|(_, text)| text.contains("2..=365") || text.contains("365 days"))
        .map(|(path, _)| path)
        .collect();
    assert!(
        spelled.is_empty(),
        "(a) the GUI spells the range in {spelled:?}"
    );
    assert!(
        read("gui/src/backend/schedules.rs").contains("EVERY_N_DAYS_RANGE"),
        "(a) the field message takes the range from core"
    );
    let page = read("gui/src/backup/BackupScheduleEditPage.qml");
    assert!(
        page.contains("to: page.formState.interval_days_max"),
        "(a) the interval field ends where core's range ends"
    );
    assert!(
        !page.contains("to: 365"),
        "(a) the page spells the range end"
    );
    assert!(
        !page.contains("intervalDays: 3"),
        "(a) the page spells the default interval"
    );
}

/// AC-M6-34-4 (a): every property of `KesticApp` is read by QML, by the smoke tests or by the
/// GUI's Rust code; a property only written is gone.
#[test]
fn ac_m6_34_4_every_qproperty_is_read() {
    let backend = read("gui/src/backend.rs");
    let properties: Vec<&str> = backend
        .lines()
        .filter_map(|l| l.trim().strip_prefix("#[qproperty("))
        .filter_map(|rest| rest.split(',').nth(1))
        .map(|name| name.trim().trim_end_matches(")]").trim())
        .collect();
    assert!(
        properties.len() > 50,
        "found the properties: {properties:?}"
    );
    let qml = files("gui/src", "qml");
    let cpp: Vec<(String, String)> = files("gui/src", "cpp")
        .into_iter()
        .chain(files("gui/src", "h"))
        .collect();
    let rust: Vec<(String, String)> = files("gui/src", "rs")
        .into_iter()
        .filter(|(path, _)| !path.ends_with("gui/src/backend.rs"))
        .collect();
    let unread: Vec<&str> = properties
        .iter()
        .copied()
        .filter(|name| {
            let in_qml = qml.iter().any(|(_, text)| read_in_qml(text, name));
            let in_cpp = cpp
                .iter()
                .any(|(_, text)| text.contains(&format!("\"{name}\"")));
            let in_rust = rust
                .iter()
                .any(|(_, text)| text.contains(&format!(".{name}()")));
            !(in_qml || in_cpp || in_rust)
        })
        .collect();
    assert!(
        unread.is_empty(),
        "(a) properties nothing reads: {unread:?}"
    );
}

/// AC-M6-34-6 (b): the JobView cancel watcher waits for its message or its stop, with no loop
/// that sleeps; (a) backup and restore share one progress tail, and only the state helpers push
/// the tray state.
#[test]
fn ac_m6_34_6_job_view_has_no_sleep_loop() {
    let job_view = read("daemon/src/job_view.rs");
    assert!(!job_view.contains("sleep"), "(b) JobView sleeps");
    assert!(
        job_view.contains("until_stopped("),
        "(b) the cancel watcher waits with StopSignal::until_stopped"
    );

    for runner in [
        "daemon/src/service/backup/runner.rs",
        "daemon/src/service/restore/runner.rs",
    ] {
        let text = read(runner);
        assert!(
            text.contains("publish_run_progress("),
            "(a) {runner} uses the shared progress tail"
        );
        assert!(
            !text.contains("emit_run_progress"),
            "(a) {runner} sends RunProgress itself"
        );
    }

    let by_hand: Vec<String> = files("daemon/src", "rs")
        .into_iter()
        .filter(|(path, text)| {
            !path.ends_with("service/state/summary.rs")
                && !path.ends_with("daemon/src/tray.rs")
                && text.contains(".set_full_state(")
        })
        .map(|(path, _)| path)
        .collect();
    assert!(
        by_hand.is_empty(),
        "(a) the tray state is pushed by hand in {by_hand:?}"
    );
}

/// AC-M7-511-2: daemon service modules and `core/src/run/errors.rs` never match translated summary
/// strings (`matches_summary` / `AppendOnly` summary text); error classification uses structured
/// `ErrorKind` values.
#[test]
fn ac_m7_511_2_no_translated_summary_matching() {
    for (path, src) in files("daemon/src/service", "rs") {
        assert!(
            !src.contains("matches_summary"),
            "{path} must not contain legacy matches_summary"
        );
        assert!(
            !src.contains("== Some(tr(&ErrorKind::AppendOnly"),
            "{path} must not match translated AppendOnly summary text"
        );
    }
    let core_errors = read("core/src/run/errors.rs");
    assert!(
        !core_errors.contains("matches_summary") && !core_errors.contains("tr("),
        "core/src/run/errors.rs must not contain matches_summary or tr("
    );
}
