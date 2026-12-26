// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Binary and feature hardening checks for the shipped `.deb`: no test harness strings or
//! symbols, no build-machine paths, bytecode-only QML, no `libQt6Test`, and the `test-trust-anchor`
//! feature excluded from production builds.

use super::{control_field, deb_control, shipped_binary, tool_home, undefined_dynamic_symbols};
use kestic_test_support::tools::short_tempdir;
use kestic_test_support::workspace::{
    file_contains, find_kestic_binary, find_target_dir, workspace_root,
};
use std::fs;
use std::path::Path;
use std::process::Command;

/// Names of harness pieces that must never ship: CLI flags and environment variables of the smoke
/// scenes, `--simulate-status` and the ssh configuration of the tests (strings), and Qt's
/// synthetic input functions (imported symbols).
const HARNESS_STRINGS: [&str; 6] = [
    "--smoke-m1",
    "--simulate-status",
    "--fake-now",
    "KESTIC_SMOKE_",
    "KESTIC_TEST_SSH_CONFIG",
    "KESTIC_TEST_NOW",
];
const HARNESS_SYMBOLS: [&str; 2] = ["qt_handleKeyEvent", "qt_handleMouseEvent"];

/// Mangled names of the functions that QML compiled ahead of time to C++ calls in QtQml.
const AOT_SYMBOL: &str = "AOTCompiledContext";

/// AC-M7-509-1 (b): The `kestic` binary in the `.deb` is the product without the test harness
/// (architecture.md §Code Structure: test harness only with the `test-harness` feature, never in the
/// `.deb`), and it runs. The same probes find the harness in the test build, so they are proven to
/// work.
#[test]
fn shipped_binary_runs_and_carries_no_test_harness() {
    let shipped = shipped_binary();
    let scratch = short_tempdir("kestic-m0-s05-shipped");
    let harness = find_kestic_binary();

    // (a) the shipped binary runs: `kestic daemon --autostart` without config exits 0 (NFR-11)
    fs::create_dir_all(scratch.path().join("cfg")).expect("create cfg dir");
    fs::create_dir_all(scratch.path().join("home")).expect("create home dir");
    let out = Command::new(&shipped)
        .args(["daemon", "--autostart"])
        .env("HOME", scratch.path().join("home"))
        .env("XDG_CONFIG_HOME", scratch.path().join("cfg"))
        .env("QT_QPA_PLATFORM", "offscreen")
        .output()
        .expect("run shipped kestic");
    assert!(
        out.status.success(),
        "shipped kestic daemon --autostart failed"
    );

    // (b) no harness strings in the shipped binary, all of them in the harness build
    for text in HARNESS_STRINGS {
        assert!(
            !file_contains(&shipped, text.as_bytes()),
            "shipped kestic contains {text}"
        );
        assert!(
            file_contains(&harness, text.as_bytes()),
            "harness build lacks {text}"
        );
    }

    // (c) no synthetic-input imports in the shipped binary, both in the harness build
    let shipped_syms = undefined_dynamic_symbols(&shipped);
    let harness_syms = undefined_dynamic_symbols(&harness);
    for sym in HARNESS_SYMBOLS {
        assert!(!shipped_syms.contains(sym), "shipped kestic imports {sym}");
        assert!(harness_syms.contains(sym), "harness build lacks {sym}");
    }
}

/// NFR-01: the `kestic` in the `.deb` carries no path of the build machine: neither (a) the workspace
/// path, (b) the `CARGO_MANIFEST_DIR` of the GUI crate, (c) the Cargo home with the registry
/// sources nor (d) the Rust toolchain directory. Such paths would publish the build machine's
/// layout, and a target system that has them would load icons or translations from there. The
/// debug harness build keeps its source-tree fallbacks and unmapped panic locations, so the same
/// probes find (a), (b) and (c) there. (d) has no such counter-check: the standard library names
/// its sources below the toolchain directory only where the `rust-src` component is installed,
/// elsewhere (as in CI) it uses `/rustc/<commit>/`.
#[test]
fn shipped_binary_carries_no_build_paths() {
    let shipped = shipped_binary();
    let harness = find_kestic_binary();
    let workspace = workspace_root();
    let gui_manifest_dir = workspace.join("gui");
    let cargo_home = tool_home("CARGO_HOME", ".cargo");
    let rustup_home = tool_home("RUSTUP_HOME", ".rustup");
    let text = |p: &Path| p.to_string_lossy().into_owned();

    // (a) workspace path
    assert!(
        !file_contains(&shipped, text(&workspace).as_bytes()),
        "shipped kestic contains the workspace path {}",
        workspace.display()
    );
    assert!(
        file_contains(&harness, text(&workspace).as_bytes()),
        "harness build lacks the workspace path, so the probe proves nothing"
    );

    // (b) CARGO_MANIFEST_DIR of the GUI crate
    assert!(
        !file_contains(&shipped, text(&gui_manifest_dir).as_bytes()),
        "shipped kestic contains CARGO_MANIFEST_DIR {}",
        gui_manifest_dir.display()
    );
    assert!(
        file_contains(&harness, text(&gui_manifest_dir).as_bytes()),
        "harness build lacks CARGO_MANIFEST_DIR, so the probe proves nothing"
    );

    // (c) Cargo home (panic locations of registry crates)
    assert!(
        !file_contains(&shipped, text(&cargo_home).as_bytes()),
        "shipped kestic contains the Cargo home {}",
        cargo_home.display()
    );
    assert!(
        file_contains(&harness, text(&cargo_home).as_bytes()),
        "harness build lacks the Cargo home, so the probe proves nothing"
    );

    // (d) Rust toolchain directory (panic locations of the standard library)
    assert!(
        !file_contains(&shipped, text(&rustup_home).as_bytes()),
        "shipped kestic contains the toolchain directory {}",
        rustup_home.display()
    );
}

/// AC-M6-22-2 (a): the QML of the GUI is compiled to bytecode only, without the C++ that
/// qmlcachegen generates by default: neither the shipped binary nor the test-harness build
/// imports a function of `QQmlPrivate::AOTCompiledContext`, which every compiled binding calls.
/// (b) is the GUI smoke of all milestones in `just verify`; (c) is manual.
#[test]
fn ac_m6_22_2_qml_compiled_to_bytecode_only() {
    let shipped = shipped_binary();
    let harness = find_kestic_binary();

    // (a) shipped binary
    let shipped_aot: Vec<String> = undefined_dynamic_symbols(&shipped)
        .lines()
        .filter(|l| l.contains(AOT_SYMBOL))
        .map(str::to_string)
        .collect();
    assert!(
        shipped_aot.is_empty(),
        "shipped kestic carries AOT-compiled QML:\n{}",
        shipped_aot.join("\n")
    );
    // (a) test-harness build, the one the GUI smoke runs
    let harness_aot: Vec<String> = undefined_dynamic_symbols(&harness)
        .lines()
        .filter(|l| l.contains(AOT_SYMBOL))
        .map(str::to_string)
        .collect();
    assert!(
        harness_aot.is_empty(),
        "test-harness kestic carries AOT-compiled QML:\n{}",
        harness_aot.join("\n")
    );
}

/// The `NEEDED` entries of the dynamic section of `binary` (`readelf -d`).
fn needed_libraries(binary: &Path) -> Vec<String> {
    let out = Command::new("readelf")
        .arg("-d")
        .arg(binary)
        .output()
        .expect("run readelf -d");
    assert!(
        out.status.success(),
        "readelf -d failed on {}",
        binary.display()
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains("(NEEDED)"))
        .filter_map(|l| l.split('[').nth(1)?.split(']').next().map(str::to_string))
        .collect()
}

fn links_qt_test(binary: &Path) -> bool {
    needed_libraries(binary)
        .iter()
        .any(|lib| lib.starts_with("libQt6Test"))
}

/// AC-M6-36-6 (b): the binary with the test harness links Qt Test (so the check below can see
/// it).
#[test]
fn ac_m6_36_6_b_test_harness_binary_links_qt_test() {
    let binary = find_kestic_binary();
    assert!(
        links_qt_test(&binary),
        "AC-M6-36-6 (b): {} lists libQt6Test as NEEDED: {:?}",
        binary.display(),
        needed_libraries(&binary)
    );
}

/// AC-M6-36-6 (c), (d): the `kestic` in the `.deb` does not link Qt Test, and the package does not
/// depend on it.
#[test]
fn ac_m6_36_6_c_d_deb_without_qt_test() {
    let shipped = shipped_binary();
    let needed = needed_libraries(&shipped);
    for lib in ["libQt6Core", "libQt6Quick"] {
        assert!(
            needed.iter().any(|l| l.starts_with(lib)),
            "precondition: the shipped kestic links {lib}: {needed:?}"
        );
    }
    let imports = Command::new("nm")
        .args(["-D", "--undefined-only", "--demangle"])
        .arg(&shipped)
        .output()
        .expect("run nm");
    assert!(imports.status.success(), "nm failed");
    assert!(
        !String::from_utf8_lossy(&imports.stdout).contains("QTest"),
        "AC-M6-36-6 (c): the shipped kestic imports no QTest symbol"
    );
    assert!(
        !links_qt_test(&shipped),
        "AC-M6-36-6 (c): the shipped kestic lists libQt6Test: {:?}",
        needed_libraries(&shipped)
    );
    let control = deb_control();
    let depends = control_field(control, "Depends");
    assert!(!depends.is_empty(), "precondition: Depends is read");
    assert!(
        !depends.iter().any(|p| p.starts_with("libqt6test")),
        "AC-M6-36-6 (d): Depends names no libqt6test package: {depends:?}"
    );
}

/// The `[features]` and dependency tables of a workspace crate's `Cargo.toml`.
fn manifest(crate_dir: &str) -> toml::Table {
    let path = workspace_root().join(crate_dir).join("Cargo.toml");
    fs::read_to_string(&path)
        .expect("read Cargo.toml")
        .parse()
        .expect("parse Cargo.toml")
}

/// Features a dependency table enables on `kestic-core`.
fn core_features(manifest: &toml::Table, table: &str) -> Vec<String> {
    manifest
        .get(table)
        .and_then(|t| t.get("kestic-core"))
        .and_then(|dep| dep.get("features"))
        .and_then(toml::Value::as_array)
        .map_or_else(Vec::new, |features| {
            features
                .iter()
                .filter_map(toml::Value::as_str)
                .map(str::to_string)
                .collect()
        })
}

/// AC-M5-06-10: release URL, signing key and fingerprint can only be replaced with the feature
/// `test-trust-anchor` of `kestic-core`, which only the integration tests switch on and the
/// `.deb` build never does.
#[test]
fn ac_m5_06_10_trust_anchor_only_with_test_feature() {
    use kestic_core::restic::release::TrustAnchor;
    const FEATURE: &str = "test-trust-anchor";
    let names = [
        TrustAnchor::RELEASE_URL_VAR,
        TrustAnchor::SIGNING_KEY_VAR,
        TrustAnchor::SIGNING_FPR_VAR,
    ];
    assert_eq!(
        names,
        [
            "KESTIC_TEST_RELEASE_URL",
            "KESTIC_TEST_SIGNING_KEY",
            "KESTIC_TEST_SIGNING_FPR"
        ]
    );

    // (a) a build of kestic-core without the feature ignores the variables: with all three set,
    // its `for_this_build` is the production anchor; this test binary, built with the feature,
    // takes the release URL from them
    let probe = FeaturelessProbe::new();
    let mock_url = "http://127.0.0.1:9/";
    assert_eq!(
        probe.run_anchor_bin(&[
            (TrustAnchor::RELEASE_URL_VAR, mock_url),
            (TrustAnchor::SIGNING_KEY_VAR, &probe.manifest_path()),
            (
                TrustAnchor::SIGNING_FPR_VAR,
                "0000000000000000000000000000000000000000"
            ),
        ]),
        "production",
        "a build without {FEATURE} took the anchor from the variables"
    );
    let with_feature = TrustAnchor::from_lookup(|name| {
        (name == TrustAnchor::RELEASE_URL_VAR).then(|| mock_url.to_string())
    })
    .expect("anchor from the variables");
    assert_ne!(
        with_feature,
        TrustAnchor::production(),
        "the feature build ignores the variables, so the probe proves nothing"
    );
    // the shipped binary does not carry the variable names either
    let shipped = shipped_binary();
    let test_binary = std::env::current_exe().expect("test binary");
    for name in names {
        assert!(
            !file_contains(&shipped, name.as_bytes()),
            "shipped kestic contains {name}"
        );
        assert!(
            file_contains(&test_binary, name.as_bytes()),
            "the feature build lacks {name}, so the probe proves nothing"
        );
    }

    // (b) without the feature the anchor has no constructor that takes a URL, key or fingerprint
    let refused = probe.check_lookup_bin();
    assert!(
        refused.contains("error[E0599]"),
        "the probe without {FEATURE} failed for another reason than a missing item:\n{refused}"
    );
    assert!(
        refused.contains("from_lookup"),
        "the probe without {FEATURE} failed on something else than from_lookup:\n{refused}"
    );
    // the feature is declared by kestic-core, off by default, and only kestic-core's own
    // dev-dependency (the integration tests) switches it on
    let core = manifest("core");
    let features = core.get("features").and_then(toml::Value::as_table);
    assert!(
        features.is_some_and(|f| f.contains_key(FEATURE)),
        "kestic-core declares no feature {FEATURE}"
    );
    let default = features
        .and_then(|f| f.get("default"))
        .and_then(toml::Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(
        !default.iter().any(|f| f.as_str() == Some(FEATURE)),
        "{FEATURE} is a default feature"
    );
    assert_eq!(
        core_features(&core, "dev-dependencies"),
        vec![FEATURE.to_string()]
    );
    for crate_dir in [
        "build-stamp",
        "core",
        "i18n",
        "pdeathsig",
        "daemon",
        "gui",
        "test-support",
    ] {
        let manifest = manifest(crate_dir);
        for table in ["dependencies", "build-dependencies"] {
            assert!(
                !core_features(&manifest, table).contains(&FEATURE.to_string()),
                "{crate_dir} enables {FEATURE} in [{table}]"
            );
        }
        let enabled_by_features = manifest
            .get("features")
            .and_then(toml::Value::as_table)
            .is_some_and(|f| {
                f.values()
                    .filter_map(toml::Value::as_array)
                    .flatten()
                    .any(|v| v.as_str() == Some(&format!("kestic-core/{FEATURE}")))
            });
        assert!(
            !enabled_by_features,
            "a feature of {crate_dir} switches on kestic-core/{FEATURE}"
        );
    }

    // (c) `just deb` builds the package without any feature
    let justfile = fs::read_to_string(workspace_root().join("justfile")).expect("read justfile");
    let deb_builds: Vec<&str> = justfile
        .lines()
        .filter(|l| l.contains("cargo deb") && !l.trim_start().starts_with('#'))
        .collect();
    assert_eq!(deb_builds.len(), 1, "{deb_builds:?}");
    for flag in ["--features", "-F", "--all-features"] {
        assert!(
            !deb_builds[0]
                .split_whitespace()
                .any(|w| w.starts_with(flag)),
            "`cargo deb` in the justfile passes {flag}: {}",
            deb_builds[0]
        );
    }
}

/// A crate outside the workspace that depends on `kestic-core` without any feature, as the `.deb`
/// build does. It shares the workspace target directory and mirrors `[profile.dev]` settings so
/// precompiled dependencies (such as `libsqlite3-sys`) are reused instead of rebuilt cold.
struct FeaturelessProbe {
    dir: tempfile::TempDir,
}

impl FeaturelessProbe {
    const ANCHOR_BIN_NAME: &str = "kestic-featureless-anchor";
    const LOOKUP_BIN_NAME: &str = "kestic-featureless-lookup";
    const ANCHOR_BIN: &str = r#"
use kestic_core::restic::release::TrustAnchor;
fn main() {
    let anchor = TrustAnchor::for_this_build().expect("anchor of this build");
    print!("{}", if anchor == TrustAnchor::production() { "production" } else { "replaced" });
}
"#;
    const LOOKUP_BIN: &str = r#"
use kestic_core::restic::release::TrustAnchor;
fn main() {
    let anchor = TrustAnchor::from_lookup(|_| None);
    print!("{anchor:?}");
}
"#;

    fn new() -> Self {
        let dir = tempfile::tempdir().expect("probe dir");
        let core = workspace_root().join("core");
        let manifest = format!(
            "[package]\nname = \"featureless-core-probe\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\
             publish = false\n\n[dependencies]\nkestic-core = {{ path = {core:?} }}\n\n\
             [workspace]\n\n\
             [profile.dev]\ndebug = \"line-tables-only\"\n\n\
             [profile.dev.package.\"*\"]\ndebug = false\n\n\
             [profile.dev.package.sha2]\nopt-level = 3\n\n\
             [profile.dev.package.libbz2-rs-sys]\nopt-level = 3\n",
            core = core.to_string_lossy()
        );
        fs::write(dir.path().join("Cargo.toml"), manifest).expect("write probe manifest");
        fs::copy(
            workspace_root().join("Cargo.lock"),
            dir.path().join("Cargo.lock"),
        )
        .expect("copy Cargo.lock");
        let bin = dir.path().join("src/bin");
        fs::create_dir_all(&bin).expect("probe src/bin");
        fs::write(
            bin.join(format!("{}.rs", Self::ANCHOR_BIN_NAME)),
            Self::ANCHOR_BIN,
        )
        .expect("write anchor probe");
        fs::write(
            bin.join(format!("{}.rs", Self::LOOKUP_BIN_NAME)),
            Self::LOOKUP_BIN,
        )
        .expect("write lookup probe");
        Self { dir }
    }

    fn manifest_path(&self) -> String {
        self.dir
            .path()
            .join("Cargo.toml")
            .to_string_lossy()
            .into_owned()
    }

    /// Runs `cargo <subcmd>` for one probe binary from the workspace so its toolchain applies,
    /// reusing the workspace target directory.
    fn cargo_cmd(&self, subcmd: &str, bin: &str) -> std::process::Output {
        Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
            .current_dir(workspace_root())
            .env("CARGO_HOME", tool_home("CARGO_HOME", ".cargo"))
            .args([subcmd, "--quiet", "--bin", bin, "--manifest-path"])
            .arg(self.manifest_path())
            .arg("--target-dir")
            .arg(find_target_dir())
            .output()
            .unwrap_or_else(|e| panic!("run cargo {subcmd} for the probe: {e}"))
    }

    /// Output of the anchor probe, run with `vars` set.
    fn run_anchor_bin(&self, vars: &[(&str, &str)]) -> String {
        let built = self.cargo_cmd("build", Self::ANCHOR_BIN_NAME);
        assert!(
            built.status.success(),
            "probe build failed:\n{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let exe = find_target_dir().join("debug").join(Self::ANCHOR_BIN_NAME);
        let out = Command::new(exe)
            .env_clear()
            .envs(vars.iter().copied())
            .output()
            .expect("run anchor probe");
        assert!(out.status.success(), "anchor probe failed: {out:?}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Compiler output of checking the probe that calls `TrustAnchor::from_lookup`; must fail.
    fn check_lookup_bin(&self) -> String {
        let checked = self.cargo_cmd("check", Self::LOOKUP_BIN_NAME);
        assert!(
            !checked.status.success(),
            "a build without the feature compiled TrustAnchor::from_lookup"
        );
        String::from_utf8_lossy(&checked.stderr).into_owned()
    }
}
