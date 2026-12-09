// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Guards `.config/nextest.toml` test-group partitioning:
//! - Every GUI smoke test module runs in `gui-smoke` (so CI uploads its screenshots).
//! - Every heavy integration test module (real restic, isolated D-Bus, test servers) runs in
//!   `heavy-integration` or `gui-smoke` rather than leaking into `unit`.
//! - Duplicate module names that are pure unit tests in one crate and heavy integration tests in
//!   the other are qualified with `package(...)` so the fast unit tests stay in `unit`.
//! - No stale module names remain in any override filter.

use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;

const GUI_MARKERS: &[&str] = &["SmokeContext", "assert_smoke_png", "smoke-artifacts"];

const HEAVY_MARKERS: &[&str] = &[
    "run_isolated_test",
    "ResticRig",
    "RestServerGuard",
    "S3Server",
    "SftpServer",
    "copy_template_repo",
    "restic_versions",
    "restic_binaries_",
];

/// A `test(/^<module>::...)` entry extracted from a nextest filter expression, together with an
/// optional `package(<pkg>)` qualifier scoped directly around it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct FilterEntry {
    package: Option<String>,
    module: String,
}

fn read_nextest_config() -> String {
    fs::read_to_string(workspace_root().join(".config").join("nextest.toml"))
        .expect("read .config/nextest.toml")
}

/// Extracts all concrete `test(/^<ident>::...)` entries from a single nextest filter expression,
/// recognizing `(package(<pkg>) & test(/^<ident>::...))` qualifiers.
fn parse_filter_entries(filter: &str) -> Vec<FilterEntry> {
    let mut entries = Vec::new();
    let needle = "test(/^";
    let mut pos = 0;
    while let Some(rel) = filter[pos..].find(needle) {
        let start = pos + rel;
        let mod_start = start + needle.len();
        let rest = &filter[mod_start..];
        let Some(colon_pos) = rest.find("::") else {
            pos = mod_start;
            continue;
        };
        let module = &rest[..colon_pos];
        pos = mod_start + colon_pos + 2;
        // Skip regex wildcards such as `[^:]*_gui_smoke`.
        if module.is_empty()
            || !module
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            continue;
        }
        // Check if this test() predicate is preceded by `package(<pkg>) & ` inside parentheses.
        let prefix = filter[..start].trim_end();
        let package = prefix.strip_suffix('&').and_then(|before_amp| {
            let before_amp = before_amp.trim_end();
            let pkg_start = before_amp.rfind("package(")?;
            let inner = &before_amp[pkg_start + "package(".len()..];
            let pkg_end = inner.find(')')?;
            if inner[pkg_end + 1..].trim().is_empty() {
                Some(inner[..pkg_end].to_string())
            } else {
                None
            }
        });
        entries.push(FilterEntry {
            package,
            module: module.to_string(),
        });
    }
    entries
}

/// Returns the `filter = "..."` string belonging to the override with `test-group = "<group>"`.
fn group_filter(config: &str, group: &str) -> String {
    let lines: Vec<&str> = config.lines().collect();
    let target = format!("test-group = \"{group}\"");
    let at = lines
        .iter()
        .position(|l| l.trim() == target)
        .unwrap_or_else(|| panic!("an override with {target}"));
    let line = lines[..at]
        .iter()
        .rev()
        .find(|l| l.trim_start().starts_with("filter = "))
        .unwrap_or_else(|| panic!("a filter before {target}"));
    extract_quoted_filter(line)
}

fn extract_quoted_filter(line: &str) -> String {
    let trimmed = line.trim();
    let rhs = trimmed
        .strip_prefix("filter = ")
        .expect("filter = prefix")
        .trim();
    rhs.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .expect("double-quoted filter string")
        .to_string()
}

/// All top-level integration test modules in `core/tests/it/` and `daemon/tests/it/` (excluding
/// `main.rs`), mapped from `(package_name, module_name)` to file contents.
fn integration_modules() -> BTreeMap<(String, String), String> {
    let root = workspace_root();
    let mut out = BTreeMap::new();
    for (dir, pkg) in [("core", "kestic-core"), ("daemon", "kestic-daemon")] {
        let it_dir = root.join(dir).join("tests").join("it");
        for path in files_with_ext(&it_dir, "rs") {
            if path.parent() != Some(it_dir.as_path()) {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|n| n.to_str()) else {
                continue;
            };
            if name == "main" {
                continue;
            }
            let text = fs::read_to_string(&path).expect("read integration test file");
            out.insert((pkg.to_string(), name.to_string()), text);
        }
    }
    out
}

fn matches_entry(entries: &[FilterEntry], pkg: &str, module: &str) -> bool {
    entries
        .iter()
        .any(|e| e.module == module && e.package.as_deref().is_none_or(|p| p == pkg))
}

fn has_any_marker(text: &str, markers: &[&str]) -> bool {
    markers.iter().any(|m| text.contains(m))
}

/// AC-M6-50 & Issue #533 (item 4): every module under `daemon/tests/it/` or `core/tests/it/`
/// whose name contains `_gui_` or whose source uses GUI smoke helpers (`SmokeContext`,
/// `assert_smoke_png`, `smoke-artifacts`) is covered by the `gui-smoke` filter.
#[test]
fn m6_s50_every_gui_test_binary_is_in_the_gui_shard_filter() {
    let config = read_nextest_config();
    let gui_entries = parse_filter_entries(&group_filter(&config, "gui-smoke"));
    assert!(
        matches_entry(&gui_entries, "kestic-core", "m1_gui_smoke"),
        "the parsed gui-smoke filter lists known modules: {gui_entries:?}"
    );

    let modules = integration_modules();
    let missing: Vec<String> = modules
        .iter()
        .filter(|((_, name), text)| name.contains("_gui_") || has_any_marker(text, GUI_MARKERS))
        .filter(|((pkg, name), _)| !matches_entry(&gui_entries, pkg, name))
        .map(|((pkg, name), _)| format!("{pkg}::{name}"))
        .collect();
    assert!(
        missing.is_empty(),
        "add test(/^<module>::/) to the gui-smoke filter in .config/nextest.toml for: {missing:?}"
    );
}

/// Issue #533 (item 4): every heavy integration test module (real restic, isolated D-Bus, test
/// servers) is covered by `heavy-integration` or `gui-smoke`, and duplicate module names that are
/// pure unit tests in one crate and heavy integration tests in the other stay in `unit` via a
/// `package(...)` qualifier.
#[test]
fn nextest_heavy_integration_partitioning_catches_leaks_and_duplicates() {
    let config = read_nextest_config();
    let gui_entries = parse_filter_entries(&group_filter(&config, "gui-smoke"));
    let heavy_entries = parse_filter_entries(&group_filter(&config, "heavy-integration"));
    let modules = integration_modules();

    let missing_heavy: Vec<String> = modules
        .iter()
        .filter(|((_, _), text)| has_any_marker(text, HEAVY_MARKERS))
        .filter(|((pkg, name), _)| {
            !matches_entry(&heavy_entries, pkg, name) && !matches_entry(&gui_entries, pkg, name)
        })
        .map(|((pkg, name), _)| format!("{pkg}::{name}"))
        .collect();
    assert!(
        missing_heavy.is_empty(),
        "add heavy integration modules to heavy-integration in .config/nextest.toml: {missing_heavy:?}"
    );

    // A pure unit module (no GUI or heavy markers) that shares its name with a heavy module in
    // the other crate must not be pulled into heavy-integration by an unqualified filter.
    let mut by_name: BTreeMap<&str, Vec<(&str, bool)>> = BTreeMap::new();
    for ((pkg, name), text) in &modules {
        let is_heavy_or_gui = name.contains("_gui_")
            || has_any_marker(text, GUI_MARKERS)
            || has_any_marker(text, HEAVY_MARKERS);
        by_name
            .entry(name.as_str())
            .or_default()
            .push((pkg.as_str(), is_heavy_or_gui));
    }
    let leaked_unit_duplicates: Vec<String> = by_name
        .iter()
        .filter(|(_, entries)| entries.len() > 1)
        .flat_map(|(name, entries)| {
            entries
                .iter()
                .filter(|(_, heavy)| !*heavy)
                .filter(|(pkg, _)| matches_entry(&heavy_entries, pkg, name))
                .map(move |(pkg, _)| format!("{pkg}::{name}"))
        })
        .collect();
    assert!(
        leaked_unit_duplicates.is_empty(),
        "qualify duplicate module names in .config/nextest.toml with package(...) so fast unit \
         tests stay in `unit`: {leaked_unit_duplicates:?}"
    );
}

/// Issue #533 (item 4): every concrete module name in any `.config/nextest.toml` override filter
/// must exist under `core/tests/it/` or `daemon/tests/it/` (and in the named package if qualified).
#[test]
fn nextest_filters_contain_no_stale_module_names() {
    let config = read_nextest_config();
    let modules = integration_modules();
    let all_pairs: BTreeSet<(String, String)> = modules.keys().cloned().collect();
    let all_names: BTreeSet<String> = modules.keys().map(|(_, n)| n.clone()).collect();

    let mut stale = Vec::new();
    for line in config.lines() {
        if !line.trim_start().starts_with("filter = ") {
            continue;
        }
        let filter = extract_quoted_filter(line);
        for entry in parse_filter_entries(&filter) {
            let exists = match &entry.package {
                Some(pkg) => all_pairs.contains(&(pkg.clone(), entry.module.clone())),
                None => all_names.contains(&entry.module),
            };
            if !exists {
                stale.push(match entry.package {
                    Some(pkg) => format!("{pkg}::{}", entry.module),
                    None => entry.module,
                });
            }
        }
    }
    assert!(
        stale.is_empty(),
        "remove or update stale module names in .config/nextest.toml: {stale:?}"
    );
}
