// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Every GUI test binary runs in the GUI shard of the CI, which uploads its screenshots.

use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::collections::BTreeSet;
use std::fs;

/// Binaries named in the filter of the `gui-smoke` override of `.config/nextest.toml`.
fn gui_shard_binaries() -> BTreeSet<String> {
    let config = fs::read_to_string(workspace_root().join(".config").join("nextest.toml"))
        .expect("read .config/nextest.toml");
    let lines: Vec<&str> = config.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.trim() == "test-group = \"gui-smoke\"")
        .expect("an override with test-group gui-smoke");
    let filter = lines[..at]
        .iter()
        .rev()
        .find(|l| l.starts_with("filter = "))
        .expect("a filter before the gui-smoke test group");
    filter
        .split("binary(")
        .skip(1)
        .filter_map(|part| part.split(')').next())
        .map(str::to_string)
        .collect()
}

/// AC-M6-50 prevention: a binary under `daemon/tests/` whose name has `_gui_` in it is listed in
/// the GUI shard filter; the test names the binaries that are missing.
#[test]
fn m6_s50_every_gui_test_binary_is_in_the_gui_shard_filter() {
    let listed = gui_shard_binaries();
    assert!(
        listed.contains("m1_gui_smoke"),
        "the parsed filter lists the known binaries: {listed:?}"
    );
    let tests = workspace_root().join("daemon").join("tests");
    let missing: Vec<String> = files_with_ext(&tests, "rs")
        .iter()
        .filter(|p| p.parent() == Some(tests.as_path()))
        .filter_map(|p| p.file_stem().and_then(|n| n.to_str()))
        .filter(|name| name.contains("_gui_") && !listed.contains(*name))
        .map(str::to_string)
        .collect();
    assert!(
        missing.is_empty(),
        "add binary(..) to the gui-smoke filter in .config/nextest.toml for: {missing:?}"
    );
}
