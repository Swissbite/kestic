// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: BSD-2-Clause

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Paths under `po/` and `scripts/po-generate-variants.sh` whose changes must retrigger `gui/build.rs`.
pub fn po_rerun_paths(po_dir: &Path, variant_script: &Path) -> Vec<PathBuf> {
    let mut paths = vec![po_dir.to_path_buf(), variant_script.to_path_buf()];
    if let Ok(entries) = fs::read_dir(po_dir) {
        let mut subdirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        subdirs.sort();
        for path in subdirs {
            if path.is_dir() {
                paths.push(path.clone());
                let po_file = path.join("kestic.po");
                if po_file.is_file() {
                    paths.push(po_file);
                }
            }
        }
    }
    paths
}

/// Returns whether `lang` is a safe single locale directory token (no traversal, separators, or
/// leading `-`).
pub fn is_safe_locale_name(lang: &str) -> bool {
    !lang.is_empty()
        && !lang.starts_with('-')
        && lang != "."
        && lang != ".."
        && !lang.contains("..")
        && lang
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'@')
}

/// Discovers every `po/<lang>/kestic.po`, stages generated `de_CH`/`de_LI` variants via
/// `scripts/po-generate-variants.sh`, compiles each catalog with `msgfmt --check`, and installs
/// `<lang>/LC_MESSAGES/kestic.mo` atomically into every directory in `locale_roots`.
pub fn compile_all_catalogs(
    workspace_root: &Path,
    out_dir: &Path,
    locale_roots: &[PathBuf],
) -> Vec<String> {
    let po_dir = workspace_root.join("po");
    let variant_script = workspace_root.join("scripts/po-generate-variants.sh");

    let stage_dir = out_dir.join("po-stage");
    let variants_out = Command::new(&variant_script)
        .arg(&po_dir)
        .arg(&stage_dir)
        .output()
        .expect("run scripts/po-generate-variants.sh");
    assert!(
        variants_out.status.success(),
        "po-generate-variants.sh failed:\n{}",
        String::from_utf8_lossy(&variants_out.stderr)
    );

    let linguas = fs::read_to_string(stage_dir.join("LINGUAS")).expect("read staged LINGUAS");
    let langs: Vec<String> = linguas
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    assert!(!langs.is_empty(), "staged LINGUAS is empty");
    for lang in &langs {
        assert!(
            is_safe_locale_name(lang),
            "unsafe locale name in staged LINGUAS: {lang:?}"
        );
    }

    let compiled_dir = out_dir.join("compiled-mo");
    let _ = fs::remove_dir_all(&compiled_dir);
    fs::create_dir_all(&compiled_dir).expect("create compiled-mo dir");

    for lang in &langs {
        let po_file = stage_dir.join(format!("{lang}.po"));
        let mo_file = compiled_dir.join(format!("{lang}.mo"));
        let out = Command::new("msgfmt")
            .arg("--check")
            .arg("-o")
            .arg(&mo_file)
            .arg(&po_file)
            .output()
            .unwrap_or_else(|e| panic!("run msgfmt on {}: {e}", po_file.display()));
        assert!(
            out.status.success(),
            "msgfmt failed on {}:\n{}",
            po_file.display(),
            String::from_utf8_lossy(&out.stderr)
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.trim().is_empty(),
            "msgfmt emitted warnings on {}:\n{stderr}",
            po_file.display()
        );
    }

    let pid = std::process::id();
    for locale_root in locale_roots {
        fs::create_dir_all(locale_root).expect("create locale root");
        if let Ok(existing) = fs::read_dir(locale_root) {
            for entry in existing.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if entry.file_type().is_ok_and(|ft| ft.is_dir())
                    && !langs.iter().any(|l| l == &name)
                {
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        }
        for lang in &langs {
            let dest_dir = locale_root.join(lang).join("LC_MESSAGES");
            fs::create_dir_all(&dest_dir).expect("create LC_MESSAGES directory");
            let dest_file = dest_dir.join("kestic.mo");
            let tmp_file = dest_dir.join(format!("kestic.mo.{pid}.tmp"));
            fs::copy(compiled_dir.join(format!("{lang}.mo")), &tmp_file)
                .expect("copy compiled kestic.mo");
            fs::rename(&tmp_file, &dest_file).expect("atomically install kestic.mo");
        }
    }

    langs
}
