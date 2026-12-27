// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Code-structure, area-table, and architecture invariants read from the source tree:
//! - M4-S00: `daemon/src/service.rs`, one file per GUI model, dedicated QML files, D-Bus parity
//! - M6-S67: feature-area tables in `docs/spec/architecture.md` match disk, no `#[path]` or inline
//!   `#[cfg(test)] mod`, every QML file imports its own module
//! - M7-S470: `core/src/keys/flow.rs` split headroom, thin area roots, pure `same_location`
//! - M6-S36: daemon/core signal handling via `signal-hook` without `unsafe`

use kestic_core::config::AppConfig;
use kestic_core::destination::local::canonicalize_local_path;
use kestic_core::model::{Destination, DestinationKind};
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

fn read(rel: &str) -> String {
    fs::read_to_string(workspace_root().join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

fn line_count(rel: &str) -> usize {
    read(rel).lines().count()
}

fn snake_case(name: &str) -> String {
    let mut out = String::new();
    for (i, ch) in name.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn camel_case(name: &str) -> String {
    name.split('_')
        .map(|part| {
            let mut chars = part.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_ascii_uppercase().to_string() + chars.as_str()
            })
        })
        .collect()
}

/// Source text without line comments, so that a commented-out item does not count.
fn without_comments(source: &str) -> String {
    source
        .lines()
        .map(|l| l.split("//").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

fn relative(path: &Path) -> String {
    path.strip_prefix(workspace_root())
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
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

/// Names in backticks from the first column of the first table below the given heading.
fn spec_table_names(spec: &str, heading_prefix: &str) -> BTreeSet<String> {
    let mut in_section = false;
    let mut names = BTreeSet::new();
    for line in spec.lines() {
        if line.starts_with('#') {
            in_section = line.starts_with(heading_prefix);
            continue;
        }
        if in_section && !names.is_empty() && !line.starts_with('|') {
            break;
        }
        if in_section && let Some(rest) = line.strip_prefix("| `") {
            let item = rest.split('`').next().unwrap_or_default();
            names.insert(item.to_owned());
        }
    }
    names
}

/// Members of the `net.daester.Kestic1` interface, by kind («method», «signal», «property»),
/// with their D-Bus names: the `name` of the `#[zbus(...)]` attribute, or zbus' default (the
/// function name in CamelCase).
fn interface_members(server: &str) -> BTreeMap<&'static str, BTreeSet<String>> {
    let source = without_comments(server);
    let body: Vec<&str> = source
        .lines()
        .skip_while(|l| !l.starts_with("#[interface(name = \"net.daester.Kestic1\""))
        .skip(1)
        .take_while(|l| *l != "}")
        .collect();
    assert!(
        body.len() > 10,
        "the `net.daester.Kestic1` interface impl is not found in daemon/src/dbus_server.rs"
    );
    let mut members: BTreeMap<&'static str, BTreeSet<String>> = BTreeMap::new();
    let mut attrs = String::new();
    for line in body {
        let Some(item) = line.strip_prefix("    ").filter(|l| !l.starts_with(' ')) else {
            continue;
        };
        if item.starts_with("#[") {
            attrs.push_str(item);
            continue;
        }
        let ident = ["pub async fn ", "pub fn ", "async fn ", "fn "]
            .iter()
            .find_map(|p| item.strip_prefix(p))
            .map(|rest| {
                rest.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .next()
                    .unwrap_or_default()
            });
        if let Some(ident) = ident {
            let kind = if attrs.contains("zbus(signal") {
                "signal"
            } else if attrs.contains("zbus(property") {
                "property"
            } else {
                "method"
            };
            let member = attrs
                .split("name = \"")
                .nth(1)
                .and_then(|r| r.split('"').next())
                .map_or_else(|| camel_case(ident), str::to_owned);
            members.entry(kind).or_default().insert(member);
        }
        if !item.trim().is_empty() {
            attrs.clear();
        }
    }
    members
}

/// AC-M4-00-1 (a), daemon: `daemon/src/service.rs` is only the thin entry that declares the
/// modules under `daemon/src/service/` and re-exports them; every such module has its file and
/// every file there is declared.
#[test]
fn ac_m4_00_1_a_daemon_service_is_a_thin_module_distributor() {
    let service = without_comments(&read("daemon/src/service.rs"));
    let code: String = service
        .lines()
        .map(str::trim)
        .filter(|l| !l.starts_with("#!") && !l.starts_with("#["))
        .collect::<Vec<_>>()
        .join(" ");
    let items: Vec<&str> = code
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let thin_item = |s: &&str| {
        let declared_module = ["mod ", "pub mod ", "pub(crate) mod "]
            .iter()
            .any(|p| s.starts_with(p));
        let re_export = ["use ", "pub use ", "pub(crate) use "]
            .iter()
            .any(|p| s.starts_with(p));
        (declared_module && !s.contains('{')) || re_export
    };
    let logic: Vec<&&str> = items.iter().filter(|s| !thin_item(s)).collect();
    assert!(
        logic.is_empty(),
        "AC-M4-00-1 (a): daemon/src/service.rs holds more than module declarations and \
         re-exports: {logic:?}"
    );

    let declared: BTreeSet<String> = items
        .iter()
        .filter_map(|s| s.rsplit_once("mod ").filter(|_| !s.contains("use ")))
        .map(|(_, m)| m.trim().to_owned())
        .collect();
    let on_disk = modules_in(&workspace_root().join("daemon/src/service"));
    assert!(
        declared.len() >= 10,
        "AC-M4-00-1 (a): expected the service modules to be declared in service.rs: {declared:?}"
    );
    assert_eq!(
        declared, on_disk,
        "AC-M4-00-1 (a): the modules declared in service.rs are the files in daemon/src/service/"
    );
}

/// AC-M4-00-1 (a), GUI models: every model of the CXX-Qt bridge in `gui/src/models.rs` has its own
/// file `gui/src/<area>/<model>.rs`, which alone defines its Rust struct and implements it.
#[test]
fn ac_m4_00_1_a_one_file_per_gui_model() {
    let bridges = without_comments(&read("gui/src/models.rs"));
    let models: Vec<String> = bridges
        .lines()
        .filter_map(|l| l.trim().strip_prefix("type "))
        .filter_map(|l| l.split_whitespace().next())
        .filter(|m| m.ends_with("Model"))
        .map(str::to_owned)
        .collect();
    assert!(
        models.len() >= 10,
        "AC-M4-00-1 (a): expected the models in the bridge of gui/src/models.rs: {models:?}"
    );

    let sources: Vec<(String, String)> = files_with_ext(&workspace_root().join("gui/src"), "rs")
        .iter()
        .map(|f| {
            let text = fs::read_to_string(f).expect("read source");
            (relative(f), without_comments(&text))
        })
        .collect();
    for model in &models {
        let file_name = format!("{}.rs", snake_case(model));
        let in_area: Vec<&str> = sources
            .iter()
            .map(|(path, _)| path.as_str())
            .filter(|path| {
                let parts: Vec<&str> = path.split('/').collect();
                parts.len() == 4 && parts[3] == file_name
            })
            .collect();
        assert_eq!(
            in_area.len(),
            1,
            "AC-M4-00-1 (a): expected one file gui/src/<area>/{file_name}: {in_area:?}"
        );
        let expected = in_area[0].to_owned();
        let struct_decl = format!("pub struct {model}Rust");
        let defined_in: Vec<&str> = sources
            .iter()
            .filter(|(_, text)| {
                text.lines().any(|l| {
                    l.trim()
                        .strip_prefix(&struct_decl)
                        .is_some_and(|rest| rest.starts_with([' ', '{', ';', '(']))
                })
            })
            .map(|(path, _)| path.as_str())
            .collect();
        assert_eq!(
            defined_in,
            [expected.as_str()],
            "AC-M4-00-1 (a): `{model}Rust` is defined only in {expected}"
        );
        let impl_heads = [
            format!("impl qobject::{model} "),
            format!("impl {model}Rust "),
        ];
        let implemented_in: BTreeSet<&str> = sources
            .iter()
            .filter(|(_, text)| {
                text.lines()
                    .any(|l| impl_heads.iter().any(|h| l.trim().starts_with(h.as_str())))
            })
            .map(|(path, _)| path.as_str())
            .collect();
        assert!(
            implemented_in.iter().all(|path| *path == expected),
            "AC-M4-00-1 (a): `{model}` is implemented outside {expected}: {implemented_in:?}"
        );
    }
}

/// AC-M4-00-1 (a), QML: `Main.qml` defines no dialog, page, sheet or popup inline, and every
/// dialog, page, wizard and window it uses is its own file in an area folder below `gui/src/`.
#[test]
fn ac_m4_00_1_a_dialogs_and_pages_have_their_own_qml_file() {
    let main_qml = read("gui/src/window/Main.qml");
    let mut objects = main_qml
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .filter_map(|l| l.trim().strip_suffix(" {"))
        .filter(|n| {
            n.starts_with(|c: char| c.is_ascii_uppercase())
                && n.chars().all(|c| c.is_alphanumeric() || c == '.')
        });
    assert_eq!(
        objects.next(),
        Some("Kirigami.ApplicationWindow"),
        "AC-M4-00-1 (a): Main.qml is the application window"
    );
    let mut own_types = BTreeSet::new();
    for item in objects {
        let ui_container = ["Dialog", "Page", "Sheet", "Popup", "Drawer", "Window"]
            .iter()
            .any(|suffix| item.ends_with(suffix));
        if item.contains('.') {
            assert!(
                !ui_container,
                "AC-M4-00-1 (a): Main.qml defines `{item}` inline instead of in its own QML file"
            );
        } else if ui_container || item.ends_with("Wizard") {
            own_types.insert(item.to_owned());
        }
    }
    assert!(
        own_types.len() >= 10,
        "AC-M4-00-1 (a): expected Main.qml to use its dialogs and pages, found {own_types:?}"
    );
    let area_folders = subdirs(&workspace_root().join("gui/src"));
    for item in &own_types {
        let found: Vec<&PathBuf> = area_folders
            .iter()
            .filter(|dir| dir.join(format!("{item}.qml")).is_file())
            .collect();
        assert_eq!(
            found.len(),
            1,
            "AC-M4-00-1 (a): `{item}` used in Main.qml needs one file gui/src/<area>/{item}.qml"
        );
    }
}

/// AC-M4-00-1 (c), AC-M6-67-2 (a): the daemon's D-Bus interface is the one in dbus-api.md (the
/// same methods and signals, no property).
#[test]
fn ac_m4_00_1_c_dbus_interface_unchanged() {
    let spec = read("docs/spec/dbus-api.md");
    let members = interface_members(&read("daemon/src/dbus_server.rs"));
    let spec_methods = spec_table_names(&spec, "## Methods on `net.daester.Kestic1`");
    let spec_signals = spec_table_names(&spec, "## Signals on `net.daester.Kestic1`");
    assert!(
        spec_methods.len() > 20 && spec_signals.len() > 5,
        "dbus-api.md tables not found"
    );
    assert_eq!(
        members.get("method").cloned().unwrap_or_default(),
        spec_methods,
        "AC-M4-00-1 (c): D-Bus methods differ from dbus-api.md"
    );
    assert_eq!(
        members.get("signal").cloned().unwrap_or_default(),
        spec_signals,
        "AC-M4-00-1 (c): D-Bus signals differ from dbus-api.md"
    );
    assert_eq!(
        members.get("property"),
        None,
        "AC-M4-00-1 (c): dbus-api.md lists no D-Bus property"
    );
}

/// The rows of the area table whose header names `dir`: area name and its modules.
fn spec_areas(dir: &str) -> BTreeMap<String, BTreeSet<String>> {
    let spec = read("docs/spec/architecture.md");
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
    let files = files_with_ext(&workspace_root().join(dir), "rs");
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

/// AC-M6-67-5: every QML file under `gui/src/` imports `net.daester.kestic 1.0`.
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
        let files = files_with_ext(&workspace_root().join(dir), "rs");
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

/// AC-M6-36-4 (f): the daemon handles the signal through `signal-hook`, without code of its own
/// that needs `unsafe`, and leaves `SIGINT` and `SIGHUP` alone.
#[test]
fn ac_m6_36_4_f_signal_handler_without_unsafe() {
    let root = workspace_root();
    let mut sources = Vec::new();
    for dir in ["daemon/src", "core/src"] {
        sources.extend(files_with_ext(&root.join(dir), "rs"));
    }
    let mut registrations = Vec::new();
    for path in &sources {
        let text = fs::read_to_string(path).expect("read source");
        for banned in [
            "unsafe {",
            "unsafe extern",
            "unsafe trait",
            "#[unsafe(",
            "unsafe fn",
            "unsafe impl",
            "libc::signal",
            "sigaction",
            "signal_hook::low_level",
        ] {
            assert!(
                !text.contains(banned),
                "AC-M6-36-4 (f): {} contains `{banned}`",
                path.display()
            );
        }
        for line in text
            .lines()
            .filter(|l| l.contains("signal_hook::") || l.contains("register("))
        {
            registrations.push(line.trim().to_string());
        }
    }
    assert!(
        registrations
            .iter()
            .any(|l| l.contains("signal_hook::flag::register(signal_hook::consts::SIGTERM")),
        "AC-M6-36-4 (f): SIGTERM goes through signal_hook::flag: {registrations:?}"
    );
    for other in ["SIGINT", "SIGHUP"] {
        assert!(
            !registrations.iter().any(|l| l.contains(other)),
            "AC-M6-36-4 (f): {other} keeps its default: {registrations:?}"
        );
    }
}

/// AC-M7-470-1 (a): `core/src/keys/flow.rs` is split into focused submodules (`flow`, `flow_ops`,
/// `flow_types`, `write_refusal`) and sits well below the 1500-line ceiling (`<= 1000` lines).
#[test]
fn ac_m7_470_1_keys_flow_split_and_headroom() {
    let root = workspace_root();
    for rel in [
        "core/src/keys/flow.rs",
        "core/src/keys/flow_ops.rs",
        "core/src/keys/flow_types.rs",
        "core/src/keys/write_refusal.rs",
    ] {
        assert!(root.join(rel).is_file(), "expected split module {rel}");
        let lines = line_count(rel);
        assert!(
            lines <= 1000,
            "{rel} has {lines} lines (expected <= 1000 for headroom)"
        );
    }
}

/// AC-M7-470-3 (a), (b): `core/src/backup/retention.rs` is extracted and every `core/src/<area>.rs`
/// area root is a thin module index (`<= 100` lines).
#[test]
fn ac_m7_470_3_core_area_roots_thin_and_backup_retention_extracted() {
    let root = workspace_root();
    assert!(
        root.join("core/src/backup/retention.rs").is_file(),
        "(a) core/src/backup/retention.rs must exist"
    );
    let area_roots = [
        "core/src/backup.rs",
        "core/src/destination.rs",
        "core/src/excludes.rs",
        "core/src/keys.rs",
        "core/src/model.rs",
        "core/src/process.rs",
        "core/src/restic.rs",
        "core/src/restore.rs",
        "core/src/retention.rs",
        "core/src/run.rs",
        "core/src/schedule.rs",
        "core/src/snapshot.rs",
    ];
    for rel in area_roots {
        let lines = line_count(rel);
        assert!(
            lines <= 100,
            "(b) area root {rel} has {lines} lines (expected <= 100)"
        );
    }
}

/// Issue #804 (1), (2): split submodules under `core/src/excludes/`, `core/src/model/`, and
/// `i18n/src/messages/` each stay `<= 1,000` lines for headroom below the 1,500-line ceiling.
#[test]
fn issue_804_split_submodules_stay_below_1000_lines() {
    let root = workspace_root();
    for (dir, min_files) in [
        ("core/src/excludes", 7usize),
        ("core/src/model", 4usize),
        ("i18n/src/messages", 6usize),
    ] {
        let mut files: Vec<_> = fs::read_dir(root.join(dir))
            .unwrap_or_else(|e| panic!("read {dir}: {e}"))
            .map(|e| e.expect("entry").path())
            .filter(|p| {
                p.extension().is_some_and(|ext| ext == "rs")
                    && p.file_name().and_then(|n| n.to_str()) != Some("tests.rs")
            })
            .collect();
        files.sort();
        assert!(
            files.len() >= min_files,
            "expected >= {min_files} submodules in {dir}, found {}",
            files.len()
        );
        for file in files {
            let lines = fs::read_to_string(&file)
                .expect("read submodule")
                .lines()
                .count();
            assert!(
                lines <= 1000,
                "{} has {lines} lines (expected <= 1000 for headroom)",
                file.display()
            );
        }
    }
}

/// AC-M7-470-4 (a): `core/src/model.rs` and `core/src/model/` perform no `std::fs` canonicalization.
#[test]
fn ac_m7_470_4_model_has_no_fs_canonicalize() {
    let root = workspace_root();
    let mut files = vec![root.join("core/src/model.rs")];
    for entry in fs::read_dir(root.join("core/src/model")).expect("read core/src/model") {
        let path = entry.expect("entry").path();
        if path.extension().is_some_and(|ext| ext == "rs")
            && path.file_name().and_then(|n| n.to_str()) != Some("tests.rs")
        {
            files.push(path);
        }
    }
    assert!(
        files.len() >= 5,
        "expected model.rs plus >= 4 submodules, got {}",
        files.len()
    );
    for file in files {
        let src = fs::read_to_string(&file).expect("read model source");
        assert!(
            !src.contains("std::fs::canonicalize"),
            "{} must not call std::fs::canonicalize",
            file.display()
        );
        assert!(
            !src.contains("std::fs"),
            "{} must not perform direct std::fs calls or imports",
            file.display()
        );
    }
}

/// AC-M7-470-4 (a), (b): `DestinationKind::same_location` is pure lexical (ignores symlinks on disk
/// while normalizing `.`/`..`/trailing slashes), and `same_location_with(..., canonicalize_local_path)`
/// resolves symlinks at the caller boundary.
#[test]
fn ac_m7_470_4_same_location_is_pure_and_ignores_disk_symlinks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let real_repo = dir.path().join("real-repo");
    fs::create_dir_all(&real_repo).expect("mkdir");
    let link_repo = dir.path().join("link-repo");
    symlink(&real_repo, &link_repo).expect("symlink");

    let real_kind = DestinationKind::Local {
        path: real_repo.clone(),
    };
    let link_kind = DestinationKind::Local { path: link_repo };
    let lexical_dotdot = DestinationKind::Local {
        path: real_repo.join("sub/../"),
    };

    assert!(
        !real_kind.same_location(&link_kind),
        "(a) pure same_location must not touch disk symlinks"
    );
    assert!(
        real_kind.same_location(&lexical_dotdot),
        "(a) pure same_location still normalizes `.`/`..` and trailing slashes lexically"
    );
    assert!(
        real_kind.same_location_with(&link_kind, canonicalize_local_path),
        "(b) same_location_with(canonicalize_local_path) equates symlinked local paths"
    );
}

/// AC-M7-470-4 (b): `canonicalize_local_path` resolves existing symlinks as well as non-existent
/// leaf components under a symlinked parent directory.
#[test]
fn ac_m7_470_4_canonicalize_local_path_resolves_symlinks_and_missing_leaf() {
    let dir = tempfile::tempdir().expect("tempdir");
    let real_parent = dir.path().join("real-parent");
    fs::create_dir_all(&real_parent).expect("mkdir");
    let link_parent = dir.path().join("link-parent");
    symlink(&real_parent, &link_parent).expect("symlink");

    let canon_parent = fs::canonicalize(&real_parent).expect("canonical real_parent");
    assert_eq!(canonicalize_local_path(&link_parent), canon_parent);

    let missing_via_link = link_parent.join("new-repo/sub/../");
    assert_eq!(
        canonicalize_local_path(&missing_via_link),
        canon_parent.join("new-repo")
    );

    let link_via_missing_parent = dir.path().join("missing/../link-parent");
    assert_eq!(
        canonicalize_local_path(&link_via_missing_parent),
        canon_parent
    );
}

/// AC-M7-470-4 (b): `canonicalize_local_path` follows dangling symlinks to unmounted/missing
/// targets and keeps distinct non-UTF-8 symlink targets separate in `same_location_with`.
#[test]
fn ac_m7_470_4_dangling_symlink_and_distinct_non_utf8_targets() {
    let dir = tempfile::tempdir().expect("tempdir");
    let real_parent = dir.path().join("mountpoint");
    fs::create_dir_all(&real_parent).expect("mkdir mountpoint");
    let unmounted_repo = real_parent.join("repo");
    let dangling_link = dir.path().join("unmounted-link");
    symlink(&unmounted_repo, &dangling_link).expect("dangling symlink");

    assert!(
        DestinationKind::Local {
            path: dangling_link,
        }
        .same_location_with(
            &DestinationKind::Local {
                path: unmounted_repo,
            },
            canonicalize_local_path,
        ),
        "dangling symlink and its missing target must compare equal"
    );

    let non_utf8_a = dir.path().join(OsStr::from_bytes(b"repo-\xff"));
    let non_utf8_b = dir.path().join(OsStr::from_bytes(b"repo-\xfe"));
    fs::create_dir_all(&non_utf8_a).expect("mkdir a");
    fs::create_dir_all(&non_utf8_b).expect("mkdir b");
    let link_a = dir.path().join("link-a");
    let link_b = dir.path().join("link-b");
    symlink(&non_utf8_a, &link_a).expect("symlink a");
    symlink(&non_utf8_b, &link_b).expect("symlink b");

    assert!(
        !DestinationKind::Local { path: link_a }.same_location_with(
            &DestinationKind::Local { path: link_b },
            canonicalize_local_path,
        ),
        "distinct non-UTF-8 canonical targets must not collapse under location comparison"
    );
}

/// AC-M7-470-4 (b): `AppConfig::find_duplicate_destination_with` detects symlinked duplicates when
/// given `canonicalize_local_path`, while `find_duplicate_destination` stays pure lexical.
#[test]
fn ac_m7_470_4_find_duplicate_destination_with_resolves_symlinks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let real_repo = dir.path().join("real-repo");
    fs::create_dir_all(&real_repo).expect("mkdir");
    let link_repo = dir.path().join("link-repo");
    symlink(&real_repo, &link_repo).expect("symlink");

    let dest =
        Destination::new("Primary", DestinationKind::Local { path: real_repo }).expect("dest");
    let cfg = AppConfig {
        destinations: vec![dest.clone()],
        ..Default::default()
    };
    let link_kind = DestinationKind::Local { path: link_repo };

    assert!(
        cfg.find_duplicate_destination(&link_kind, None).is_none(),
        "pure find_duplicate_destination ignores disk symlinks"
    );
    assert_eq!(
        cfg.find_duplicate_destination_with(&link_kind, None, canonicalize_local_path)
            .map(|d| &d.id),
        Some(&dest.id)
    );
    assert_eq!(
        cfg.find_duplicate_destination_with(&link_kind, Some(&dest.id), canonicalize_local_path)
            .map(|d| &d.id),
        None
    );
}
