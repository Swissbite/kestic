// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S67: the areas of `core/src/`, `daemon/src/service/` and `gui/src/` are the ones the tables
//! in architecture.md §Code Structure name, unit tests sit in `<module>/tests.rs`, and every QML
//! file imports its own module.

use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// The rows of the area table whose header names `dir`: area name and its modules.
fn spec_areas(dir: &str) -> BTreeMap<String, BTreeSet<String>> {
    let spec = fs::read_to_string(workspace_root().join("docs/spec/architecture.md"))
        .expect("architecture.md");
    let table = spec
        .split(&format!("| Area | Modules in `{dir}/<area>/` |"))
        .nth(1)
        .expect("area table in architecture.md");
    table
        .lines()
        .skip(2)
        .take_while(|line| line.starts_with('|'))
        .map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            let area = cells[1].trim_matches('`').to_owned();
            let modules = cells[2]
                .split(',')
                .map(|m| m.trim().trim_matches('`').to_owned())
                .collect();
            (area, modules)
        })
        .collect()
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(dir)
        .expect("read dir")
        .map(|e| e.expect("dir entry").path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs
}

fn name(path: &Path) -> String {
    path.file_name()
        .expect("file name")
        .to_string_lossy()
        .into_owned()
}

/// Rust modules directly in `dir`: the stems of its `.rs` files.
fn modules_in(dir: &Path) -> BTreeSet<String> {
    fs::read_dir(dir)
        .expect("read dir")
        .map(|e| e.expect("dir entry").path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "rs"))
        .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .collect()
}

/// A folder `x/` that belongs to the module `x.rs` next to it and holds no Rust file but
/// `tests.rs`; other files are data that `x.rs` includes.
fn only_tests(dir: &Path) -> bool {
    let has_module = dir.with_extension("rs").is_file();
    let rust_ok = modules_in(dir).iter().all(|m| m == "tests");
    has_module && rust_ok && subdirs(dir).is_empty()
}

/// Module cell of an area without Rust modules: the folder holds only QML files.
const NO_MODULES: &str = "–";

/// (a), (b): every area of the table for `dir` has its root and exactly its modules (an area with
/// `–` has neither); every other folder below `dir` holds only unit tests.
fn assert_areas_match_architecture(dir: &str, min_areas: usize) {
    let src = workspace_root().join(dir);
    let areas = spec_areas(dir);
    assert!(areas.len() >= min_areas, "area table not found: {areas:?}");

    for (area, modules) in &areas {
        if modules.len() == 1 && modules.contains(NO_MODULES) {
            assert!(
                src.join(area).is_dir() && !src.join(format!("{area}.rs")).exists(),
                "(a) area `{area}` without modules is a folder {dir}/{area}/ without a root"
            );
            assert!(
                modules_in(&src.join(area)).is_empty(),
                "(a) area `{area}` without modules holds Rust files"
            );
            assert!(
                subdirs(&src.join(area)).is_empty(),
                "(a) area `{area}` without modules holds folders"
            );
            continue;
        }
        assert!(
            src.join(format!("{area}.rs")).is_file(),
            "(a) area `{area}` has no root {dir}/{area}.rs"
        );
        let mut found = modules_in(&src.join(area));
        found.remove("tests");
        assert_eq!(
            &found, modules,
            "(a) the modules of {dir}/{area}/ differ from architecture.md"
        );
        for module_dir in subdirs(&src.join(area)) {
            assert!(
                only_tests(&module_dir),
                "(b) {} holds more than unit tests",
                module_dir.display()
            );
        }
    }

    for dir in subdirs(&src) {
        if areas.contains_key(&name(&dir)) {
            continue;
        }
        assert!(
            only_tests(&dir),
            "(b) {} is neither an area of architecture.md nor a test folder",
            dir.display()
        );
    }
}

/// AC-M6-67-1 (a), (b): the areas of `core/src/` match architecture.md.
#[test]
fn ac_m6_67_1_a_b_core_areas_match_architecture() {
    assert_areas_match_architecture("core/src", 5);
}

/// AC-M6-67-4 (a), (b): the areas of `daemon/src/service/` match architecture.md.
#[test]
fn ac_m6_67_4_a_b_daemon_service_areas_match_architecture() {
    assert_areas_match_architecture("daemon/src/service", 4);
}

/// AC-M6-67-6 (a), (b): the areas of `gui/src/` match architecture.md.
#[test]
fn ac_m6_67_6_a_b_gui_areas_match_architecture() {
    assert_areas_match_architecture("gui/src", 8);
}

/// A line with an attribute that sets a module path: `#[path = …]`, also after other attributes,
/// with spaces, or inside `#[cfg_attr(…, path = …)]`.
fn path_attribute(line: &str) -> bool {
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    compact.contains("#[path=") || (compact.contains("#[cfg_attr(") && compact.contains(",path="))
}

/// (c): no module below `dir` is included through `#[path]`, and no file is named `*_tests.rs`.
fn assert_no_path_attribute_and_no_tests_suffix(dir: &str, min_files: usize) {
    let mut files = Vec::new();
    rust_files(&workspace_root().join(dir), &mut files);
    assert!(files.len() > min_files, "sources of {dir} not found");

    let with_path: Vec<String> = files
        .iter()
        .filter(|f| {
            fs::read_to_string(f)
                .expect("read source")
                .lines()
                .any(path_attribute)
        })
        .map(|f| f.display().to_string())
        .collect();
    assert!(with_path.is_empty(), "(c) #[path] in {with_path:?}");

    let suffixed: Vec<String> = files
        .iter()
        .map(|f| name(f))
        .filter(|n| n.ends_with("_tests.rs"))
        .collect();
    assert!(
        suffixed.is_empty(),
        "(c) files named *_tests.rs: {suffixed:?}"
    );
}

/// AC-M6-67-1 (c): no `#[path]` and no `*_tests.rs` in `core/src/`.
#[test]
fn ac_m6_67_1_c_no_path_attribute_and_no_tests_suffix() {
    assert_no_path_attribute_and_no_tests_suffix("core/src", 50);
}

/// AC-M6-67-4 (c): no `#[path]` and no `*_tests.rs` in `daemon/src/`.
#[test]
fn ac_m6_67_4_c_daemon_service_has_no_path_attribute_and_no_tests_suffix() {
    assert_no_path_attribute_and_no_tests_suffix("daemon/src", 20);
}

/// AC-M6-67-6 (c): no `#[path]` and no `*_tests.rs` in `gui/src/`.
#[test]
fn ac_m6_67_6_c_gui_has_no_path_attribute_and_no_tests_suffix() {
    assert_no_path_attribute_and_no_tests_suffix("gui/src", 50);
}

/// Exactly `import net.daester.kestic 1.0`: an import with a prefix (`as K`) would not make the
/// types visible without that prefix.
fn imports_own_module(line: &str) -> bool {
    line.split_whitespace()
        .eq(["import", "net.daester.kestic", "1.0"])
}

/// AC-M6-67-5: every QML file under `gui/src/` imports `net.daester.kestic 1.0`, because QML finds
/// the types of the own module without that import only in the file's own folder.
#[test]
fn ac_m6_67_5_every_qml_file_imports_the_module() {
    let files = files_with_ext(&workspace_root().join("gui/src"), "qml");
    assert!(files.len() > 50, "QML files not found");

    let missing: Vec<String> = files
        .iter()
        .filter(|f| {
            !fs::read_to_string(f)
                .expect("read QML")
                .lines()
                .any(imports_own_module)
        })
        .map(|f| f.display().to_string())
        .collect();
    assert!(
        missing.is_empty(),
        "QML files without `import net.daester.kestic 1.0`: {missing:?}"
    );
}

/// AC-M6-67-6 (d): every QML file lies directly in an area folder of the GUI table.
#[test]
fn ac_m6_67_6_d_every_qml_file_lies_in_an_area() {
    let src = workspace_root().join("gui/src");
    let areas = spec_areas("gui/src");
    let files = files_with_ext(&src, "qml");
    assert!(files.len() > 50, "QML files not found");

    let outside: Vec<String> = files
        .iter()
        .filter(|f| {
            let parent = f.parent().expect("parent");
            parent.parent() != Some(src.as_path()) || !areas.contains_key(&name(parent))
        })
        .map(|f| f.display().to_string())
        .collect();
    assert!(
        outside.is_empty(),
        "(d) QML files outside the areas of architecture.md: {outside:?}"
    );
}

/// Returns `true` if `src` contains an inline `mod tests {` or `#[cfg(…test…)]` preceding
/// an inline `mod <name> {`.
fn has_inline_cfg_test_mod(src: &str) -> bool {
    let mut in_cfg_test = false;
    let mut pending_inline_mod = false;
    for raw_line in src.lines() {
        let code = raw_line.split("//").next().unwrap_or("").trim();
        if code.is_empty() {
            continue;
        }
        let compact: String = code.chars().filter(|c| !c.is_whitespace()).collect();
        if pending_inline_mod {
            if compact.starts_with('{') {
                return true;
            }
            pending_inline_mod = false;
        }
        if compact.starts_with("#[cfg(") && compact.contains("test") {
            in_cfg_test = true;
            if let Some(after_attr) = compact.split_once(")]").map(|(_, rest)| rest)
                && !after_attr.is_empty()
                && inline_mod_decl(after_attr)
            {
                return true;
            }
            continue;
        }
        if compact.starts_with("#[") {
            continue;
        }
        if compact.contains("modtests{") || (in_cfg_test && inline_mod_decl(&compact)) {
            return true;
        }
        if in_cfg_test && compact.contains("mod") && !compact.ends_with(';') {
            pending_inline_mod = true;
            continue;
        }
        in_cfg_test = false;
    }
    false
}

fn inline_mod_decl(compact: &str) -> bool {
    let rest = if let Some(r) = compact.strip_prefix("pub(crate)") {
        r
    } else if let Some(r) = compact.strip_prefix("pub(super)") {
        r
    } else if let Some(r) = compact.strip_prefix("pub") {
        r
    } else {
        compact
    };
    rest.starts_with("mod") && rest.contains('{')
}

#[test]
fn inline_cfg_test_mod_detector_catches_all_forms() {
    for sample in [
        "#[cfg(test)] mod helpers {}",
        "#[cfg(test)]\n#[rustfmt::skip]\nmod helpers {}",
        "pub(crate) mod tests {}",
        "#[cfg(test)]\nmod helpers { // inline\n}",
        "#[cfg(test)]\nmod helpers\n{}",
        "#[cfg(all(test, unix))]\nmod helpers {}",
    ] {
        assert!(has_inline_cfg_test_mod(sample), "missed: {sample}");
    }
    assert!(!has_inline_cfg_test_mod("#[cfg(test)]\nmod tests;"));
    assert!(!has_inline_cfg_test_mod("mod civil_date_serde {\n}"));
}

/// Issue #804 (4) & #805 (4): no inline `mod tests {` (or `#[cfg(test)] mod <name> {`) remains in
/// `core/src/`, `i18n/src/`, or `daemon/src/`.
#[test]
fn no_inline_mod_tests_in_core_i18n_and_daemon() {
    for (dir, min_files) in [("core/src", 50), ("i18n/src", 2), ("daemon/src", 20)] {
        let mut files = Vec::new();
        rust_files(&workspace_root().join(dir), &mut files);
        assert!(files.len() >= min_files, "sources of {dir} not found");
        let inline: Vec<String> = files
            .iter()
            .filter(|f| {
                let src = fs::read_to_string(f).expect("read source");
                has_inline_cfg_test_mod(&src)
            })
            .map(|f| f.display().to_string())
            .collect();
        assert!(
            inline.is_empty(),
            "inline #[cfg(test)] module blocks remain in {dir}: {inline:?}"
        );
    }
}
