// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S67: the areas of `core/src/` are the ones the table in architecture.md §Code-Struktur
//! names, and unit tests sit in `<module>/tests.rs`.

use kestic_test_support::workspace::workspace_root;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// The rows of the area table: area name and its modules.
fn spec_areas() -> BTreeMap<String, BTreeSet<String>> {
    let spec = fs::read_to_string(workspace_root().join("docs/spec/architecture.md"))
        .expect("architecture.md");
    let table = spec
        .split("| Bereich | Module in `core/src/<bereich>/` |")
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

/// AC-M6-67-1 (a), (b): every area of the table has its root and exactly its modules; every
/// other folder below `core/src/` holds only unit tests.
#[test]
fn ac_m6_67_1_a_b_core_areas_match_architecture() {
    let src = workspace_root().join("core/src");
    let areas = spec_areas();
    assert!(areas.len() >= 5, "area table not found: {areas:?}");

    for (area, modules) in &areas {
        assert!(
            src.join(format!("{area}.rs")).is_file(),
            "(a) area `{area}` has no root core/src/{area}.rs"
        );
        let mut found = modules_in(&src.join(area));
        found.remove("tests");
        assert_eq!(
            &found, modules,
            "(a) the modules of core/src/{area}/ differ from architecture.md"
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

/// A line with an attribute that sets a module path: `#[path = …]`, also after other attributes,
/// with spaces, or inside `#[cfg_attr(…, path = …)]`.
fn path_attribute(line: &str) -> bool {
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    compact.contains("#[path=") || (compact.contains("#[cfg_attr(") && compact.contains(",path="))
}

/// AC-M6-67-1 (c): no module is included through `#[path]`, and no file is named `*_tests.rs`.
#[test]
fn ac_m6_67_1_c_no_path_attribute_and_no_tests_suffix() {
    let mut files = Vec::new();
    rust_files(&workspace_root().join("core/src"), &mut files);
    assert!(files.len() > 50, "core sources not found");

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
