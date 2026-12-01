// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Unit tests for M6-S32: text checks that the specification no longer contradicts itself on the
//! restic update, the screenshot themes and the stored window state, and that milestone promises
//! in the UI spec and architecture.md name their acceptance criterion.

use kestic_test_support::workspace::workspace_root;
use std::fs;
use std::path::{Path, PathBuf};

fn read(rel: &str) -> String {
    fs::read_to_string(workspace_root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// All Markdown files under `dir`, recursively.
fn markdown_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.expect("directory entry").path();
        if path.is_dir() {
            found.extend(markdown_files(&path));
        } else if path.extension().is_some_and(|e| e == "md") {
            found.push(path);
        }
    }
    found.sort();
    found
}

/// The line of `text` that contains `needle`; panics unless there is exactly one.
fn single_line<'a>(text: &'a str, needle: &str, label: &str) -> &'a str {
    let lines: Vec<&str> = text.lines().filter(|l| l.contains(needle)).collect();
    assert_eq!(lines.len(), 1, "{label}: lines containing {needle:?}");
    lines[0]
}

/// Whether a spec line marks what it says as coming after the MVP.
fn marked_after_mvp(line: &str) -> bool {
    ["nach MVP", "Nach MVP", "nach dem MVP", "Nach dem MVP"]
        .iter()
        .any(|marker| line.contains(marker))
}

/// Phrases that name a visible restic-update hint or the release check behind it: the tray entry,
/// the notification event, the Overview message, the notification setting.
const RESTIC_UPDATE_HINTS: [&str; 6] = [
    "restic aktualisieren…",
    "ResticUpdateAvailable",
    "restic-Update",
    "restic-Aktualisierung",
    "restic <v> installieren",
    "Release-Prüfung",
];

/// Lines of this story that describe the contradiction itself rather than the product.
fn names_this_story(line: &str) -> bool {
    line.contains("| M6-S32 |") || line.contains("**AC-M6-32-")
}

/// AC-M6-32-1 (a) AC-M1-11-2 and the tray line of architecture.md list «restic aktualisieren…»
/// as after the MVP (FR-51), not from M5; (b) no spec file claims a restic-update tray entry or
/// message in the MVP.
#[test]
fn ac_m6_32_1_restic_update_after_mvp() {
    let m1 = read("docs/spec/milestones/m1-walking-skeleton.md");
    let ac_m1_11_2 = single_line(&m1, "**AC-M1-11-2**", "m1-walking-skeleton.md");
    assert!(
        ac_m1_11_2.contains("«restic aktualisieren…» (nach MVP, FR-51)"),
        "(a) AC-M1-11-2: {ac_m1_11_2}"
    );
    assert!(
        !ac_m1_11_2.contains("«restic aktualisieren…» (ab M5)"),
        "(a) AC-M1-11-2 still says «ab M5»: {ac_m1_11_2}"
    );

    let architecture = read("docs/spec/architecture.md");
    let tray = single_line(
        &architecture,
        "**Tray = sichtbares Gesicht des Daemons**",
        "architecture.md",
    );
    assert!(
        tray.contains("«restic aktualisieren…» (nach MVP, FR-51)"),
        "(a) architecture.md tray line: {tray}"
    );
    assert!(
        !tray.contains("«restic aktualisieren…» (ab M5)"),
        "(a) architecture.md tray line still says «ab M5»: {tray}"
    );

    let spec = workspace_root().join("docs/spec");
    let post_mvp = spec.join("milestones/nach-mvp.md");
    let mut unmarked = Vec::new();
    let mut hints = 0;
    for file in markdown_files(&spec) {
        if file == post_mvp {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        for (n, line) in text.lines().enumerate() {
            if !names_this_story(line) && RESTIC_UPDATE_HINTS.iter().any(|h| line.contains(h)) {
                hints += 1;
                if !marked_after_mvp(line) {
                    let rel = file.strip_prefix(&spec).expect("file under docs/spec");
                    unmarked.push(format!("{}:{}", rel.display(), n + 1));
                }
            }
        }
    }
    // The tray menu, the notification events, the Overview message and the settings mention it.
    assert!(
        hints >= 4,
        "(b) expected the restic-update hints in the spec, found {hints}"
    );
    assert!(
        unmarked.is_empty(),
        "(b) restic-update hint without «nach MVP»: {unmarked:?}"
    );

    let tray_spec = read("docs/spec/ui/tray-und-benachrichtigungen.md");
    // The urgency rule names no update notification except the restic one marked after the MVP.
    let urgency = single_line(
        &tray_spec,
        "Dringlichkeit (U7)",
        "tray-und-benachrichtigungen.md",
    );
    assert_eq!(
        urgency.matches("Update").count(),
        urgency.matches("restic-Update").count(),
        "(b) U7 names an update hint that is not the restic one: {urgency}"
    );
    assert!(
        marked_after_mvp(urgency),
        "(b) U7 restic-update hint without «nach MVP»: {urgency}"
    );
    // The tray mockup still shows the entry; the line under it says it comes after the MVP.
    let mockup_note = tray_spec
        .lines()
        .skip_while(|l| !l.contains("assets/kestic-tray-dark.png"))
        .skip(1)
        .find(|l| !l.trim().is_empty())
        .expect("a line after the tray mockup");
    assert!(
        mockup_note.contains("«restic aktualisieren…»"),
        "(b) note under the tray mockup names the entry: {mockup_note}"
    );
    assert!(
        marked_after_mvp(mockup_note),
        "(b) note under the tray mockup without «nach MVP»: {mockup_note}"
    );
}

/// AC-M6-32-2 (a) test-strategy.md and U16 name the same automatic screenshots (Breeze light and
/// dark, DE and EN), and (b) both say High Contrast and RTL are checked by hand in M6-S09
/// (AC-M6-09-7).
#[test]
fn ac_m6_32_2_screenshot_themes_agree() {
    let strategy = read("docs/spec/test-strategy.md");
    let screenshots = single_line(&strategy, "Smoke-Screenshots entstehen", "test-strategy.md");
    let index = read("docs/spec/ui/index.md");
    let u16 = single_line(&index, "| U16 |", "ui/index.md");

    // (a) the automatic screenshots
    for (label, line) in [("test-strategy.md", screenshots), ("U16", u16)] {
        assert!(
            line.contains("Breeze Dunkel"),
            "(a) {label}: dark theme: {line}"
        );
        assert!(line.contains("DE"), "(a) {label}: German: {line}");
        assert!(line.contains("EN"), "(a) {label}: English: {line}");
    }
    assert!(
        screenshots.contains("(Breeze, Breeze Dunkel; DE und EN)"),
        "(a) test-strategy.md: {screenshots}"
    );
    assert!(
        u16.contains("Breeze und Breeze Dunkel, DE + EN (automatisch, `just verify`)"),
        "(a) U16: {u16}"
    );

    // (b) High Contrast and RTL by hand in M6-S09
    for (label, line) in [("test-strategy.md", screenshots), ("U16", u16)] {
        assert!(
            line.contains("Hoher Kontrast"),
            "(b) {label}: High Contrast: {line}"
        );
        assert!(line.contains("RTL"), "(b) {label}: RTL: {line}");
        assert!(line.contains("Mensch"), "(b) {label}: by hand: {line}");
        assert!(line.contains("M6-S09"), "(b) {label}: M6-S09: {line}");
        assert!(
            line.contains("AC-M6-09-7"),
            "(b) {label}: AC-M6-09-7: {line}"
        );
    }

    // (b) no other UI spec line promises an automatic High Contrast or RTL screenshot
    let ui = workspace_root().join("docs/spec/ui");
    let mut unmarked = Vec::new();
    for file in markdown_files(&ui) {
        let text = fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        for (n, line) in text.lines().enumerate() {
            let names_check = line.contains("RTL") || line.contains("Hoher Kontrast");
            if names_check && !line.contains("AC-M6-09-7") {
                let rel = file.strip_prefix(&ui).expect("file under docs/spec/ui");
                unmarked.push(format!("{}:{}", rel.display(), n + 1));
            }
        }
    }
    assert!(
        unmarked.is_empty(),
        "(b) High Contrast or RTL without the manual check AC-M6-09-7: {unmarked:?}"
    );
}

/// AC-M6-32-3 (a) the sentence on window size and position in ui/struktur.md §4.3 cites
/// AC-M6-28-4 and cites F13 only for the storage under `~/.local/state/kestic/`.
#[test]
fn ac_m6_32_3_window_state_cites_ac() {
    let structure = read("docs/spec/ui/struktur.md");
    let window = single_line(&structure, "Die Fenstergrösse wird", "ui/struktur.md");

    assert!(
        window.contains("(AC-M6-28-4)"),
        "(a) cites AC-M6-28-4: {window}"
    );
    assert!(
        window.contains("`~/.local/state/kestic/`"),
        "(a) names the storage: {window}"
    );
    assert!(
        window.contains("F13 regelt dort nur die Ablage."),
        "(a) F13 only for the storage: {window}"
    );
    assert_eq!(
        window.matches("F13").count(),
        1,
        "(a) F13 cited once: {window}"
    );
}

/// Phrases that promise something for a milestone, each followed by the milestone number.
const MILESTONE_PROMISES: [&str; 3] = ["ab M", "in M", "from M"];

/// Byte offsets in `line` where something is promised for a milestone: one of
/// [`MILESTONE_PROMISES`] as whole words, followed by a digit.
fn milestone_promises(line: &str) -> Vec<usize> {
    let mut found: Vec<usize> = MILESTONE_PROMISES
        .iter()
        .flat_map(|phrase| {
            line.match_indices(phrase).filter_map(move |(at, _)| {
                let word_start = line[..at]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !c.is_alphanumeric());
                let number = line[at + phrase.len()..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit());
                (word_start && number).then_some(at)
            })
        })
        .collect();
    found.sort_unstable();
    found
}

/// The part of `line` around offset `at` that a marker can refer to: the innermost parentheses
/// around it, or the text between the neighbouring parentheses when it stands outside them.
fn clause_around(line: &str, at: usize) -> &str {
    let start = line[..at].rfind(['(', ')']).map_or(0, |i| i + 1);
    let end = line[at..].find(['(', ')']).map_or(line.len(), |i| at + i);
    &line[start..end]
}

/// Whether a milestone promise at `at` is backed: the line names an AC, or the clause of the
/// promise itself carries «nach MVP».
fn promise_backed(line: &str, at: usize) -> bool {
    names_ac(line) || marked_after_mvp(clause_around(line, at))
}

/// Whether `line` names an acceptance criterion such as `AC-M5-09-1`.
fn names_ac(line: &str) -> bool {
    line.match_indices("AC-M").any(|(at, _)| {
        line[at + "AC-M".len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
    })
}

/// `file:line` of every line in `files` with a milestone promise that neither the line's AC nor a
/// «nach MVP» in the promise's own clause backs.
fn unbacked_milestone_promises(root: &Path, files: &[PathBuf]) -> Vec<String> {
    let mut found = Vec::new();
    for file in files {
        let text = fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        for (n, line) in text.lines().enumerate() {
            if milestone_promises(line)
                .into_iter()
                .any(|at| !promise_backed(line, at))
            {
                let rel = file.strip_prefix(root).expect("file under the root");
                found.push(format!("{}:{}", rel.display(), n + 1));
            }
        }
    }
    found
}

/// AC-M6-32-5 (a) every line in `docs/spec/ui/` and architecture.md that promises something «ab
/// M<n>», «in M<n>» or «from M<n>» names an AC or carries «nach MVP»; (b) the check reports a line
/// without either by file and line number.
#[test]
fn ac_m6_32_5_milestone_promises_name_an_ac() {
    let spec = workspace_root().join("docs/spec");
    let mut files = markdown_files(&spec.join("ui"));
    files.push(spec.join("architecture.md"));
    let promises = files
        .iter()
        .map(|f| fs::read_to_string(f).unwrap_or_else(|e| panic!("{}: {e}", f.display())))
        .map(|text| {
            text.lines()
                .map(|l| milestone_promises(l).len())
                .sum::<usize>()
        })
        .sum::<usize>();
    assert!(
        promises >= 5,
        "(a) expected milestone promises in the spec, found {promises}"
    );
    let unbacked = unbacked_milestone_promises(&spec, &files);
    assert!(
        unbacked.is_empty(),
        "(a) milestone promise without an AC or «nach MVP»: {unbacked:?}"
    );

    let dir = tempfile::tempdir().expect("temp dir");
    let sample = dir.path().join("sample.md");
    fs::write(
        &sample,
        "«Pausieren» (ab M3, AC-M3-02-1)\n\
         «restic aktualisieren…» (nach MVP, FR-51)\n\
         Verlauf (in M1: nur Läufe)\n\
         Grab M5 und Pin M4 sind keine Versprechen\n\
         Export from M6 on\n\
         «Kit erzeugen…» (ab M6), «restic aktualisieren…» (nach MVP, FR-51)\n\
         «restic aktualisieren…» (Nach MVP, ab M7)\n",
    )
    .expect("write sample");
    assert_eq!(
        unbacked_milestone_promises(dir.path(), &[sample]),
        ["sample.md:3", "sample.md:5", "sample.md:6"],
        "(b) reports the unbacked lines by file and line number"
    );
}
