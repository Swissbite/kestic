// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn valid_snap() -> String {
    "a".repeat(64)
}

/// AC-M4-05-17 (a) & M4-S05: `check_params` refuses invalid paths (`..`, relative, empty, NUL),
/// non-UTF-8 (`U+FFFD`) selections, `/` as target, and selections exceeding the 512 KiB argument
/// limit with `InvalidInput` before restic ever starts.
#[test]
fn ac_m4_05_17_check_params_refuses_invalid_inputs() {
    let snap = valid_snap();

    for bad in ["/src/../x", "rel/x", "", "/src/a\0b"] {
        let sel_err = check_params(&snap, &[bad.to_string()], None, RestoreOverwrite::Never);
        assert!(
            matches!(sel_err, Err(KesticServiceErr::InvalidInput(_))),
            "AC-M4-05-17 (a) selection {bad:?}: {sel_err:?}"
        );
        let tgt = RestoreTarget::NewFolder {
            dir: bad.to_string(),
        };
        let tgt_err = check_params(
            &snap,
            &["/src/a.txt".to_string()],
            Some(&tgt),
            RestoreOverwrite::Never,
        );
        assert!(
            matches!(tgt_err, Err(KesticServiceErr::InvalidInput(_))),
            "AC-M4-05-17 (a) target {bad:?}: {tgt_err:?}"
        );
    }

    let non_utf8 = check_params(
        &snap,
        &[
            "/src/a.txt".to_string(),
            "/src/bad\u{FFFD}name.txt".to_string(),
        ],
        None,
        RestoreOverwrite::Never,
    );
    assert!(
        matches!(non_utf8, Err(KesticServiceErr::InvalidInput(_))),
        "U+FFFD name refused: {non_utf8:?}"
    );

    for root_target in [
        RestoreTarget::NewFolder { dir: "/".into() },
        RestoreTarget::Original { dir: "/".into() },
    ] {
        let root_err = check_params(
            &snap,
            &["/src/a.txt".to_string()],
            Some(&root_target),
            RestoreOverwrite::Never,
        );
        assert!(
            matches!(root_err, Err(KesticServiceErr::InvalidInput(_))),
            "/ is never a target ({root_target:?}): {root_err:?}"
        );
    }

    let huge: Vec<String> = (0..40_000).map(|i| format!("/src/docs/f{i:05}")).collect();
    let huge_err = check_params(&snap, &huge, None, RestoreOverwrite::Never);
    assert!(
        matches!(huge_err, Err(KesticServiceErr::InvalidInput(_))),
        "over-limit selection refused: {huge_err:?}"
    );
}
