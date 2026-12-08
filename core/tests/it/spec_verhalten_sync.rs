// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Spec-sync checks for `docs/spec/verhalten/`: every active acceptance criterion is defined in
//! exactly one feature-area file, no legacy `docs/spec/milestones/m*.md` milestone files remain,
//! and every AC ID referenced by code, tests or scripts exists in the specification.

use kestic_test_support::workspace::workspace_root;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Directories scanned for referenced AC IDs.
const SCAN_DIRS: [&str; 8] = [
    "core",
    "daemon",
    "gui",
    "i18n",
    "test-support",
    ".github",
    "scripts",
    "packaging",
];

/// Parses an AC ID matching `AC-M<digits>-(<digits>|Q)-<digits>` at the start of `s`.
fn parse_ac_id_prefix(s: &str) -> Option<&str> {
    let bytes = s.as_bytes();
    if !s.starts_with("AC-M") {
        return None;
    }
    let mut i = 4;
    let m_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == m_start || i >= bytes.len() || bytes[i] != b'-' {
        return None;
    }
    i += 1;

    if i < bytes.len() && bytes[i] == b'Q' {
        i += 1;
    } else {
        let s_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == s_start {
            return None;
        }
    }
    if i >= bytes.len() || bytes[i] != b'-' {
        return None;
    }
    i += 1;

    let n_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == n_start {
        return None;
    }
    if i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        return None;
    }
    Some(&s[..i])
}

/// Extracts all AC IDs (`AC-M<digits>-(<digits>|Q)-<digits>`) referenced anywhere in `text`.
fn extract_ac_ids(text: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for (at, _) in text.match_indices("AC-M") {
        let prev_ok = text[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
        if prev_ok && let Some(id) = parse_ac_id_prefix(&text[at..]) {
            ids.push(id.to_owned());
        }
    }
    ids
}

/// Extracts all AC definitions (`- **AC-...**`) from a Markdown file.
fn defined_acs_in_markdown(text: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("- **")
            && let Some(id) = parse_ac_id_prefix(rest)
            && rest[id.len()..].starts_with("**")
        {
            ids.push(id.to_owned());
        }
    }
    ids
}

/// Recursively collects all files under `dir`, skipping `target` and hidden build directories.
fn walk_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if !dir.exists() {
        return;
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|entry| entry.expect("dir entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            walk_files(&path, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

/// Collects all defined AC IDs from `*.md` files directly under `dir`.
/// Returns `(defined_map, duplicates)` where `defined_map` maps AC ID -> relative file names.
fn collect_defined_acs(dir: &Path) -> (BTreeMap<String, Vec<String>>, Vec<String>) {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|entry| entry.expect("dir entry").path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "md"))
        .collect();
    files.sort();

    let mut locations: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for path in files {
        let name = path
            .file_name()
            .expect("file name")
            .to_string_lossy()
            .into_owned();
        let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        for id in defined_acs_in_markdown(&text) {
            locations.entry(id).or_default().push(name.clone());
        }
    }
    let duplicates = locations
        .iter()
        .filter(|(_, locs)| locs.len() > 1)
        .map(|(id, locs)| format!("{id}: {}", locs.join(", ")))
        .collect();
    (locations, duplicates)
}

/// Lists any legacy `m*.md` milestone files still present in `milestones_dir`.
fn find_legacy_milestone_files(milestones_dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in
        fs::read_dir(milestones_dir).unwrap_or_else(|e| panic!("{}: {e}", milestones_dir.display()))
    {
        let path = entry.expect("dir entry").path();
        if path.extension().is_some_and(|ext| ext == "md") {
            let name = path
                .file_name()
                .expect("file name")
                .to_string_lossy()
                .into_owned();
            if name.starts_with('m') {
                found.push(name);
            }
        }
    }
    found.sort();
    found
}

/// Finds AC IDs referenced under `scan_roots` that are missing from `defined`.
/// `deferred_allowed_files` may also reference IDs from `deferred` (e.g. `m6_s61_spec_sync.rs`
/// checking deferred ACs in `docs/spec/milestones/nach-mvp.md`).
fn find_missing_ac_refs(
    root: &Path,
    scan_dirs: &[&str],
    defined: &BTreeSet<String>,
    deferred: &BTreeSet<String>,
    deferred_allowed_files: &[&str],
    ignored_files: &[&str],
) -> Vec<String> {
    let mut files = Vec::new();
    for rel in scan_dirs {
        walk_files(&root.join(rel), &mut files);
    }

    let mut missing = Vec::new();
    for path in files {
        let rel = path
            .strip_prefix(root)
            .expect("path under root")
            .to_string_lossy()
            .replace('\\', "/");
        if ignored_files.contains(&rel.as_str()) {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let allow_deferred = deferred_allowed_files.contains(&rel.as_str());
        for (line_idx, line) in text.lines().enumerate() {
            for id in extract_ac_ids(line) {
                let known = defined.contains(&id) || (allow_deferred && deferred.contains(&id));
                if !known {
                    missing.push(format!("{rel}:{}: {id}", line_idx + 1));
                }
            }
        }
    }
    missing
}

#[test]
fn verhalten_spec_has_unique_acs_and_no_legacy_milestone_files() {
    let root = workspace_root();
    let verhalten_dir = root.join("docs/spec/verhalten");
    let milestones_dir = root.join("docs/spec/milestones");

    let legacy = find_legacy_milestone_files(&milestones_dir);
    assert!(
        legacy.is_empty(),
        "legacy milestone files must be removed from docs/spec/milestones/: {legacy:?}"
    );
    assert!(
        milestones_dir.join("nach-mvp.md").is_file(),
        "docs/spec/milestones/nach-mvp.md must remain intact"
    );

    let (defined_map, duplicates) = collect_defined_acs(&verhalten_dir);
    assert!(
        defined_map.len() >= 600,
        "expected all MVP ACs under docs/spec/verhalten/, found {}",
        defined_map.len()
    );
    assert!(
        duplicates.is_empty(),
        "each AC ID must appear in exactly one file under docs/spec/verhalten/: {duplicates:?}"
    );

    let nach_mvp_text =
        fs::read_to_string(milestones_dir.join("nach-mvp.md")).expect("read nach-mvp.md");
    let deferred: BTreeSet<String> = defined_acs_in_markdown(&nach_mvp_text)
        .into_iter()
        .collect();
    let overlap: Vec<&String> = defined_map
        .keys()
        .filter(|id| deferred.contains(*id))
        .collect();
    assert!(
        overlap.is_empty(),
        "AC IDs must not be defined in both verhalten/ and nach-mvp.md: {overlap:?}"
    );
}

#[test]
fn every_referenced_ac_in_code_and_tests_exists_in_verhalten() {
    let root = workspace_root();
    let verhalten_dir = root.join("docs/spec/verhalten");
    let nach_mvp_path = root.join("docs/spec/milestones/nach-mvp.md");

    let (defined_map, duplicates) = collect_defined_acs(&verhalten_dir);
    assert!(duplicates.is_empty(), "duplicate AC IDs: {duplicates:?}");
    let defined: BTreeSet<String> = defined_map.into_keys().collect();

    let nach_mvp_text = fs::read_to_string(&nach_mvp_path).expect("read nach-mvp.md");
    let deferred: BTreeSet<String> = defined_acs_in_markdown(&nach_mvp_text)
        .into_iter()
        .collect();

    let missing = find_missing_ac_refs(
        &root,
        &SCAN_DIRS,
        &defined,
        &deferred,
        &["core/tests/it/m6_s61_spec_sync.rs"],
        &["core/tests/it/spec_verhalten_sync.rs"],
    );
    assert!(
        missing.is_empty(),
        "referenced AC IDs missing from docs/spec/verhalten/: {missing:?}"
    );
}

#[test]
fn detects_duplicate_missing_and_legacy_milestone_violations() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    let verhalten = root.join("docs/spec/verhalten");
    let milestones = root.join("docs/spec/milestones");
    let tests_dir = root.join("core/tests");
    fs::create_dir_all(&verhalten).expect("create verhalten");
    fs::create_dir_all(&milestones).expect("create milestones");
    fs::create_dir_all(&tests_dir).expect("create tests");

    fs::write(
        verhalten.join("a.md"),
        "- **AC-M1-01-1** – first\n- **AC-M1-01-1** – intra-file dup\n- **AC-M1-01-2** – shared\n",
    )
    .expect("write a.md");
    fs::write(
        verhalten.join("b.md"),
        "- **AC-M1-01-2** – cross-file dup\n",
    )
    .expect("write b.md");

    let (defined_map, duplicates) = collect_defined_acs(&verhalten);
    assert_eq!(
        duplicates,
        vec![
            "AC-M1-01-1: a.md, a.md".to_owned(),
            "AC-M1-01-2: a.md, b.md".to_owned(),
        ],
        "must detect both intra-file and cross-file duplicate AC IDs"
    );

    fs::write(
        milestones.join("nach-mvp.md"),
        "- **AC-M6-07-1** – deferred\n",
    )
    .expect("write nach-mvp.md");
    fs::write(milestones.join("m9-old.md"), "# legacy\n").expect("write m9-old.md");
    assert_eq!(
        find_legacy_milestone_files(&milestones),
        vec!["m9-old.md".to_owned()],
        "must detect legacy m*.md milestone files"
    );

    fs::write(
        tests_dir.join("sample.rs"),
        "// checks AC-M1-01-1, AC-M9-99-1 and AC-M1-Q-9\n",
    )
    .expect("write sample.rs");
    let defined: BTreeSet<String> = defined_map.into_keys().collect();
    let deferred = BTreeSet::new();
    let missing = find_missing_ac_refs(root, &["core"], &defined, &deferred, &[], &[]);
    assert_eq!(
        missing,
        vec![
            "core/tests/sample.rs:1: AC-M9-99-1".to_owned(),
            "core/tests/sample.rs:1: AC-M1-Q-9".to_owned(),
        ],
        "must report every missing AC reference with path and line number"
    );
}
