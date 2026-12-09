// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! NFR-06 (M1-S16): GNU gettext string extraction & Swiss-German catalog lint across all Rust
//! and QML sources.

use kestic_test_support::tools::short_tempdir;
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::fs;
use std::process::Command;

/// NFR-06 (M1-S16): Extracts every `i18n(...)` and `i18np(...)` string from all `daemon/src/*.rs`,
/// `gui/src/*.rs`, and `gui/src/**/*.qml` files, plus every `i18n_noop(...)` msgid of the
/// shared texts in `i18n/src/*.rs`, and enforces 100% Swiss-German coverage
/// (0 untranslated, 0 fuzzy, 0 missing, 0 `ß`) in `po/de/kestic.po`.
#[test]
fn nfr_06_m1_all_rust_and_qml_i18n_strings_extracted_and_translated() {
    let root = workspace_root();
    let po_file = root.join("po/de/kestic.po");

    let mut rust_files = files_with_ext(&root.join("daemon/src"), "rs");
    rust_files.extend(files_with_ext(&root.join("gui/src"), "rs"));
    // The shared texts of `kestic-i18n` are marked with `i18n_noop`.
    rust_files.extend(files_with_ext(&root.join("i18n/src"), "rs"));
    let qml_files = files_with_ext(&root.join("gui/src"), "qml");
    assert!(!rust_files.is_empty(), "expected Rust files");
    assert!(!qml_files.is_empty(), "expected QML files");

    let temp = short_tempdir("kestic-m1-s16-lint");
    let pot_file = temp.path().join("kestic.pot");

    let rust_out = Command::new("xgettext")
        .args([
            "--from-code=UTF-8",
            "--language=C",
            "--keyword=i18n:1",
            "--keyword=i18n_noop:1",
            "--keyword=i18np_noop:1,2",
            "--keyword=i18np:1,2",
            "-o",
        ])
        .arg(&pot_file)
        .args(&rust_files)
        .output()
        .expect("run xgettext on M1 Rust sources");
    assert!(
        rust_out.status.success(),
        "xgettext (Rust) failed:\n{}",
        String::from_utf8_lossy(&rust_out.stderr)
    );

    let qml_out = Command::new("xgettext")
        .args([
            "--from-code=UTF-8",
            "--language=JavaScript",
            "--keyword=i18n:1",
            "--keyword=i18np:1,2",
            "-j",
            "-o",
        ])
        .arg(&pot_file)
        .args(&qml_files)
        .output()
        .expect("run xgettext on M1 QML sources");
    assert!(
        qml_out.status.success(),
        "xgettext (QML) failed:\n{}",
        String::from_utf8_lossy(&qml_out.stderr)
    );

    let cmp_out = Command::new("msgcmp")
        .arg(&po_file)
        .arg(&pot_file)
        .output()
        .expect("run msgcmp on po/de/kestic.po");
    assert!(
        cmp_out.status.success(),
        "msgcmp found missing or untranslated M1 msgids in {}:\n{}",
        po_file.display(),
        String::from_utf8_lossy(&cmp_out.stderr)
    );

    let untranslated = Command::new("msgattrib")
        .arg("--untranslated")
        .arg(&po_file)
        .output()
        .expect("run msgattrib --untranslated");
    assert!(untranslated.status.success(), "msgattrib failed");
    assert!(
        String::from_utf8_lossy(&untranslated.stdout)
            .trim()
            .is_empty(),
        "po/de/kestic.po still has untranslated entries:\n{}",
        String::from_utf8_lossy(&untranslated.stdout)
    );

    let fuzzy = Command::new("msgattrib")
        .arg("--only-fuzzy")
        .arg(&po_file)
        .output()
        .expect("run msgattrib --only-fuzzy");
    assert!(fuzzy.status.success(), "msgattrib --only-fuzzy failed");
    assert!(
        String::from_utf8_lossy(&fuzzy.stdout).trim().is_empty(),
        "po/de/kestic.po still has fuzzy entries:\n{}",
        String::from_utf8_lossy(&fuzzy.stdout)
    );

    let msgfmt_out = Command::new("msgfmt")
        .args(["--check", "-o", "/dev/null"])
        .arg(&po_file)
        .output()
        .expect("run msgfmt --check");
    assert!(
        msgfmt_out.status.success(),
        "msgfmt --check failed:\n{}",
        String::from_utf8_lossy(&msgfmt_out.stderr)
    );

    let po_text = fs::read_to_string(&po_file).expect("read po/de/kestic.po");
    assert!(
        !po_text.contains('ß'),
        "po/de/kestic.po must follow Swiss German orthography (no `ß`, use `ss`)"
    );
}
