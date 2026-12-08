// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Every GUI test module runs in the GUI shard of the CI, which uploads its screenshots.

use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::collections::BTreeSet;
use std::fs;

/// Modules named in the filter of the `gui-smoke` override of `.config/nextest.toml`.
fn gui_shard_modules() -> BTreeSet<String> {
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
        .split("test(/^")
        .skip(1)
        .filter_map(|part| part.split("::/)").next())
        .map(str::to_string)
        .collect()
}

/// AC-M6-50 prevention: a module under `daemon/tests/it/` or `core/tests/it/` whose name has
/// `_gui_` in it is listed in the GUI shard filter; the test names the modules that are missing.
#[test]
fn m6_s50_every_gui_test_binary_is_in_the_gui_shard_filter() {
    let listed = gui_shard_modules();
    assert!(
        listed.contains("m1_gui_smoke"),
        "the parsed filter lists the known modules: {listed:?}"
    );
    let root = workspace_root();
    let missing: Vec<String> = ["daemon", "core"]
        .into_iter()
        .flat_map(|krate| {
            let it_dir = root.join(krate).join("tests").join("it");
            files_with_ext(&it_dir, "rs")
                .into_iter()
                .filter(move |p| p.parent() == Some(it_dir.as_path()))
        })
        .filter_map(|p| p.file_stem().and_then(|n| n.to_str()).map(str::to_string))
        .filter(|name| name != "main" && name.contains("_gui_") && !listed.contains(name))
        .collect();
    assert!(
        missing.is_empty(),
        "add test(/^<module>::/) to the gui-smoke filter in .config/nextest.toml for: {missing:?}"
    );
}
