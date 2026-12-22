// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S65 (#140): crate/spec/docs invariants for `kestic-pdeathsig` and `PR_SET_PDEATHSIG`.

use kestic_test_support::workspace::workspace_root;
use std::fs;

fn read_repo_file(rel: &str) -> String {
    let path = workspace_root().join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// AC-M6-65-3 (a/b/c/d): verifies `pdeathsig` crate isolation, single `unsafe` block,
/// `#![forbid(unsafe_code)]` in `core`, crate-list sync, and updated spec/docs boundaries.
#[test]
fn ac_m6_65_3_crate_and_docs_checks() {
    let core_lib = read_repo_file("core/src/lib.rs");
    assert!(
        core_lib.contains("#![forbid(unsafe_code)]"),
        "kestic-core must keep #![forbid(unsafe_code)]"
    );

    let pdeath_toml = read_repo_file("pdeathsig/Cargo.toml");
    assert!(
        pdeath_toml.contains("publish = false"),
        "pdeathsig must set publish = false"
    );
    assert!(
        pdeath_toml.contains("[lints]\nworkspace = true"),
        "pdeathsig must inherit workspace lints"
    );
    let parsed: toml::Value = toml::from_str(&pdeath_toml).expect("parse pdeathsig/Cargo.toml");
    let deps = parsed["dependencies"]
        .as_table()
        .expect("pdeathsig [dependencies]");
    assert_eq!(deps.len(), 1, "pdeathsig must depend only on rustix");
    assert!(
        deps.contains_key("rustix"),
        "pdeathsig dependency must be rustix"
    );

    let pdeath_lib = read_repo_file("pdeathsig/src/lib.rs");
    let prod_part = pdeath_lib
        .split("#[cfg(test)]")
        .next()
        .expect("production part");
    assert_eq!(
        prod_part.matches("unsafe {").count(),
        1,
        "pdeathsig production code must have exactly one unsafe block"
    );
    assert!(
        prod_part.contains("// SAFETY:"),
        "unsafe block in pdeathsig must carry a // SAFETY: comment"
    );
    let unsafe_body = prod_part.split("unsafe {").nth(1).expect("unsafe block");
    let set_pos = unsafe_body
        .find("set_parent_process_death_signal")
        .expect("pdeathsig must call set_parent_process_death_signal");
    let getppid_pos = unsafe_body
        .find("getppid")
        .expect("pdeathsig must call getppid");
    assert!(
        set_pos < getppid_pos,
        "set_parent_process_death_signal must precede getppid() race check"
    );

    for rel in [
        "scripts/check-file-sizes.sh",
        "scripts/test-check-file-sizes.sh",
        "core/tests/it/m0_s05_deb_packaging.rs",
        "core/tests/it/spec_verhalten_sync.rs",
        "docs/spec/architecture.md",
    ] {
        let text = read_repo_file(rel);
        assert!(
            text.contains("pdeathsig"),
            "{rel} must list workspace crate pdeathsig"
        );
    }

    let restic_spec = read_repo_file("docs/spec/restic-integration.md");
    assert!(
        !restic_spec.contains("no `PR_SET_PDEATHSIG`") && !restic_spec.contains("no process group"),
        "restic-integration.md must not contain stale no-PR_SET_PDEATHSIG/no-process-group claim"
    );
    assert!(
        restic_spec.contains("setuid")
            && restic_spec.contains("SIG_IGN")
            && restic_spec.contains("signal-hook")
            && restic_spec.contains("FUSE"),
        "restic-integration.md must document setuid/file-cap, SIG_IGN/no-SIGKILL, signal-hook window, and FUSE boundaries"
    );

    let readme = read_repo_file("README.md");
    assert!(
        !readme.contains("Background service crash")
            && readme.contains("background service terminates unexpectedly"),
        "README.md must document unexpected service termination instead of the old crash limitation"
    );

    let kl_en = read_repo_file("site/src/content/docs/reference/known-limitations.md");
    assert!(
        !kl_en.contains("Background service crash")
            && kl_en.contains("Unexpected background service exit")
            && kl_en.contains("busy mount"),
        "EN known-limitations.md must document unexpected exit and remaining busy-mount/hung-process limits"
    );
    let kl_de = read_repo_file("site/src/content/docs/de/reference/known-limitations.md");
    assert!(
        !kl_de.contains("Absturz des Hintergrunddienstes")
            && kl_de.contains("Unerwartetes Beenden des Hintergrunddienstes")
            && kl_de.contains("Einhängepunkt"),
        "DE known-limitations.md must document unexpected exit and remaining limits"
    );
}
