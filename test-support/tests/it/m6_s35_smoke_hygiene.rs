// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S35 (part 2): C++ smoke hygiene — condition waits instead of fixed sleeps, file-size
//! limits and `smoke_m4` split, globally unique error codes without runtime arithmetic, and
//! shared `CHECK` macros + `NamedScenario` dispatch tables.

use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

struct SmokeFile {
    rel: String,
    text: String,
}

fn smoke_sources() -> Vec<SmokeFile> {
    let root = workspace_root();
    let gui_src = root.join("gui").join("src");
    let mut files = files_with_ext(&gui_src, "cpp");
    files.extend(files_with_ext(&gui_src, "h"));
    files.sort();
    files
        .into_iter()
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("smoke_"))
        })
        .map(|p| {
            let rel = p
                .strip_prefix(&root)
                .unwrap_or(&p)
                .to_string_lossy()
                .into_owned();
            let text = fs::read_to_string(&p).expect("read smoke source");
            SmokeFile { rel, text }
        })
        .collect()
}

fn scan_wait_violations(files: &[SmokeFile]) -> Vec<String> {
    let mut violations = Vec::new();
    for f in files {
        let lines: Vec<&str> = f.text.lines().collect();
        for (idx, line) in lines.iter().enumerate() {
            let line_no = idx + 1;
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            if trimmed.contains("QThread::msleep")
                || trimmed.contains("sleep_for")
                || trimmed.contains("usleep(")
            {
                violations.push(format!(
                    "{}:{}: forbidden sleep: {}",
                    f.rel, line_no, trimmed
                ));
            }
            if f.rel != "gui/src/smoke/smoke_helper.cpp"
                && let Some(pos) = trimmed.find("QTimer::singleShot(")
            {
                let after = &trimmed[pos + "QTimer::singleShot(".len()..];
                let arg = after.split(',').next().unwrap_or("").trim();
                if arg != "0" {
                    violations.push(format!(
                        "{}:{}: non-zero QTimer::singleShot({arg}): {}",
                        f.rel, line_no, trimmed
                    ));
                }
            }
            if trimmed.contains("wait_ms(")
                && f.rel != "gui/src/smoke/smoke_common.h"
                && !trimmed.starts_with("void wait_ms(")
            {
                let has_quiet = trimmed.contains("// quiet window:")
                    || (idx > 0 && lines[idx - 1].trim().contains("// quiet window:"));
                if !has_quiet && f.rel != "gui/src/smoke/smoke_helper.cpp" {
                    violations.push(format!(
                        "{}:{}: wait_ms without `// quiet window:` justification: {}",
                        f.rel, line_no, trimmed
                    ));
                }
            }
        }
        if f.rel == "gui/src/smoke/smoke_helper.cpp"
            && let Some(start) = f.text.find("void send_key(")
        {
            let end = f.text[start..]
                .find("\n}")
                .map_or(f.text.len(), |off| start + off);
            if f.text[start..end].contains("wait_ms(") {
                violations.push(
                    "gui/src/smoke/smoke_helper.cpp: send_key must not contain wait_ms".to_string(),
                );
            }
        }
    }
    violations
}

fn extract_call_args(call: &str) -> Vec<&str> {
    let mut args = Vec::new();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut esc = false;
    let mut start = 0usize;
    for (i, ch) in call.char_indices() {
        if in_str {
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '(' | '{' => depth += 1,
            ')' | '}' => {
                if depth == 0 {
                    args.push(call[start..i].trim());
                    return args;
                }
                depth -= 1;
            }
            ',' if depth == 0 => {
                args.push(call[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = call[start..].trim();
    if !tail.is_empty() {
        args.push(tail);
    }
    args
}

struct CodeAudit {
    codes: HashMap<u64, Vec<String>>,
    arithmetic: Vec<String>,
}

fn audit_error_codes(files: &[SmokeFile]) -> CodeAudit {
    // Check functions that still accept a numeric fail_code (if any) and verify no manual
    // numeric error codes are passed to the (__FILE__, __LINE__) check macros/helpers.
    const CODE_AT_LAST_ARG: &[&str] = &[
        "assert_page_layout_invariants(",
        "assert_window_layout_invariants(",
    ];
    const NO_NUMERIC_CODE_FIRST_ARG: &[&str] = &[
        "CHECK(",
        "CHECK2(",
        "CHECK3(",
        "CHECK4(",
        "CHECK_EQ(",
        "CHECK_STARTS(",
        "requests_at_once(",
        "returns_at_once(",
    ];
    const NO_NUMERIC_CODE_SECOND_ARG: &[&str] = &[
        "SMOKE_CHECK(",
        "SMOKE_CHECK2(",
        "SMOKE_CHECK3(",
        "SMOKE_CHECK4(",
        "SMOKE_CHECK5(",
        "SMOKE_CHECK_VISIBLE(",
        "SMOKE_CHECK_ENABLED(",
        "SMOKE_CHECK_DISABLED(",
        "SMOKE_CHECK_OPENED(",
        "SMOKE_CHECK_CLOSED(",
        "SMOKE_ENTER_TEXT(",
        "SMOKE_CLICK(",
        "SMOKE_FAIL(",
        "smoke_fail(",
        "recorded_request_at_once(",
        "shot(",
    ];
    const NO_NUMERIC_CODE_THIRD_ARG: &[&str] = &["wait_then(", "poll_backup_run(", "shot("];
    const NO_NUMERIC_CODE_FOURTH_ARG: &[&str] = &["exit_scenario("];

    let mut codes: HashMap<u64, Vec<String>> = HashMap::new();
    let mut arithmetic = Vec::new();

    for f in files {
        let mut line_no = 1usize;
        let bytes = f.text.as_bytes();
        let mut i = 0usize;
        let mut in_str = false;
        let mut esc = false;
        while i < bytes.len() {
            if bytes[i] == b'\n' {
                line_no += 1;
                in_str = false;
                esc = false;
                i += 1;
                continue;
            }
            if in_str {
                if esc {
                    esc = false;
                } else if bytes[i] == b'\\' {
                    esc = true;
                } else if bytes[i] == b'"' {
                    in_str = false;
                }
                i += f.text[i..].chars().next().map_or(1, char::len_utf8);
                continue;
            }
            let rest = &f.text[i..];
            if rest.starts_with("//") || rest.starts_with("#define ") {
                let end = rest.find('\n').unwrap_or(rest.len());
                i += end;
                continue;
            }
            if bytes[i] == b'"' {
                in_str = true;
                i += 1;
                continue;
            }
            let no_num = NO_NUMERIC_CODE_FIRST_ARG
                .iter()
                .map(|p| (*p, 0usize))
                .chain(NO_NUMERIC_CODE_SECOND_ARG.iter().map(|p| (*p, 1usize)))
                .chain(NO_NUMERIC_CODE_THIRD_ARG.iter().map(|p| (*p, 2usize)))
                .chain(NO_NUMERIC_CODE_FOURTH_ARG.iter().map(|p| (*p, 3usize)))
                .find(|(pat, _)| {
                    rest.starts_with(pat)
                        && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_')
                });
            if let Some((pat, arg_idx)) = no_num {
                let after = &rest[pat.len()..];
                let args = extract_call_args(after);
                if let Some(&arg) = args.get(arg_idx)
                    && let Ok(code) = arg.parse::<u64>()
                {
                    codes.entry(code).or_default().push(format!(
                        "{}:{} ({} manual code)",
                        f.rel,
                        line_no,
                        pat.trim_end_matches('(')
                    ));
                    arithmetic.push(format!(
                        "{}:{}: {} has manual numeric code {}",
                        f.rel, line_no, pat, arg
                    ));
                }
                i += pat.len();
                continue;
            }
            if let Some(pat) = CODE_AT_LAST_ARG.iter().find(|pat| {
                rest.starts_with(*pat)
                    && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_')
            }) {
                let after = &rest[pat.len()..];
                let args = extract_call_args(after);
                if let Some(&last) = args.last() {
                    if let Ok(code) = last.parse::<u64>() {
                        codes.entry(code).or_default().push(format!(
                            "{}:{} ({})",
                            f.rel,
                            line_no,
                            pat.trim_end_matches('(')
                        ));
                    } else if last.contains('+') || last.contains('-') {
                        arithmetic.push(format!("{}:{}: {} arg={}", f.rel, line_no, pat, last));
                    }
                }
                i += pat.len();
                continue;
            }
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }

    CodeAudit { codes, arithmetic }
}

/// AC-M6-35-4 (a): C++ smoke files use condition waits (`wait_until`/`press_until`) instead of
/// fixed `wait_ms` delays or positive `QTimer::singleShot` delays; any remaining `wait_ms` is a
/// genuine quiet window documented with `// quiet window:`.
#[test]
fn ac_m6_35_4_smoke_no_fixed_waits() {
    let files = smoke_sources();
    assert!(!files.is_empty(), "smoke sources must exist");
    let violations = scan_wait_violations(&files);
    assert!(
        violations.is_empty(),
        "AC-M6-35-4 (a): fixed waits found in smoke sources:\n{}",
        violations.join("\n")
    );
}

/// Returns `.rs`, `.qml`, and `.cpp` files exceeding `limit` lines under workspace crates'
/// `src/` and `tests/` directories (skipping missing directories such as `gui/tests`).
fn oversized_files_under(root: &Path, limit: usize) -> Vec<String> {
    let mut oversized = Vec::new();
    for krate in [
        "build-stamp",
        "core",
        "daemon",
        "gui",
        "i18n",
        "pdeathsig",
        "test-support",
    ] {
        for sub in ["src", "tests"] {
            let dir = root.join(krate).join(sub);
            if !dir.is_dir() {
                continue;
            }
            for ext in ["rs", "qml", "cpp"] {
                for p in files_with_ext(&dir, ext) {
                    let text = fs::read_to_string(&p).expect("read source file");
                    let count = text.lines().count();
                    if count > limit {
                        oversized.push(format!("{}: {} lines", p.display(), count));
                    }
                }
            }
        }
    }
    oversized
}

#[test]
fn oversized_files_check_covers_src_and_tests_and_skips_missing_dirs() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    for krate in [
        "build-stamp",
        "core",
        "daemon",
        "gui",
        "i18n",
        "pdeathsig",
        "test-support",
    ] {
        fs::create_dir_all(root.join(krate).join("src")).expect("create src");
    }
    // gui/tests and pdeathsig/tests intentionally omitted to verify missing dirs are skipped.
    let ok_test = root.join("core/tests/it/ok.rs");
    let bad_test = root.join("daemon/tests/it/bad.rs");
    let outside = root.join("gui/examples/big.cpp");
    fs::create_dir_all(ok_test.parent().expect("parent")).expect("mkdir");
    fs::create_dir_all(bad_test.parent().expect("parent")).expect("mkdir");
    fs::create_dir_all(outside.parent().expect("parent")).expect("mkdir");
    fs::write(&ok_test, "line\n".repeat(1500)).expect("write ok_test");
    fs::write(&bad_test, "line\n".repeat(1501)).expect("write bad_test");
    fs::write(&outside, "line\n".repeat(1501)).expect("write outside");

    let found = oversized_files_under(root, 1500);
    assert_eq!(found.len(), 1, "expected only bad_test: {found:?}");
    assert!(
        found[0].contains("daemon/tests/it/bad.rs"),
        "expected bad_test to be named: {found:?}"
    );
}

/// AC-M6-35-5 (a)-(c): `.rs`, `.qml`, and `.cpp` files under `*/src/` and `*/tests/` obey the
/// 1500-line limit, `smoke_m4` is split into modular files, and smoke checks identify failure
/// locations via `(__FILE__, __LINE__)` without duplicate codes or runtime arithmetic.
#[test]
fn ac_m6_35_5_smoke_file_sizes_and_unique_error_codes() {
    let root = workspace_root();

    // (a) 1500-line limit for all .cpp/.rs/.qml files under */src/ and */tests/.
    let oversized = oversized_files_under(&root, 1500);
    assert!(
        oversized.is_empty(),
        "AC-M6-35-5 (a): files exceed 1500 lines:\n{}",
        oversized.join("\n")
    );

    // (b) smoke_m4 split files exist and smoke_m4.cpp is a small dispatcher.
    let smoke_dir = root.join("gui/src/smoke");
    for name in [
        "smoke_m4.cpp",
        "smoke_m4_util.h",
        "smoke_m4_lists.cpp",
        "smoke_m4_browse.cpp",
        "smoke_m4_restore.cpp",
    ] {
        assert!(
            Path::new(&smoke_dir.join(name)).is_file(),
            "AC-M6-35-5 (b): missing {name}"
        );
    }
    let m4_lines = fs::read_to_string(smoke_dir.join("smoke_m4.cpp"))
        .expect("read smoke_m4.cpp")
        .lines()
        .count();
    assert!(
        m4_lines <= 60,
        "AC-M6-35-5 (b): smoke_m4.cpp should be a small dispatcher, got {m4_lines} lines"
    );

    // (c) Smoke checks identify failure locations via (__FILE__, __LINE__) without duplicates
    // or runtime arithmetic.
    let files = smoke_sources();
    let common = files
        .iter()
        .find(|f| f.rel == "gui/src/smoke/smoke_common.h")
        .expect("smoke_common.h");
    for macro_def in [
        "smoke_fail_at((tag), __FILE__, __LINE__",
        "poll_backup_run_at((window), (tag), __FILE__, __LINE__",
        "\"%s:%d check failed:",
    ] {
        assert!(
            common.text.contains(macro_def),
            "AC-M6-35-5 (c): smoke_common.h missing (__FILE__, __LINE__) forwarding `{macro_def}`"
        );
    }
    for (rel, sym) in [
        (
            "gui/src/smoke/smoke_m6.h",
            "wait_then_at((window), (limit_ms), __FILE__, __LINE__",
        ),
        (
            "gui/src/smoke/smoke_m6.h",
            "requests_at_once_at(__FILE__, __LINE__",
        ),
        (
            "gui/src/smoke/smoke_m6.cpp",
            "recorded_request_at_once_at(__FILE__, __LINE__",
        ),
        (
            "gui/src/smoke/smoke_m6_async.cpp",
            "returns_at_once_at(__FILE__, __LINE__",
        ),
    ] {
        let src = files.iter().find(|f| f.rel == rel).expect(rel);
        assert!(
            src.text.contains(sym),
            "AC-M6-35-5 (c): {rel} missing (__FILE__, __LINE__) forwarding `{sym}`"
        );
    }
    let audit = audit_error_codes(&files);
    assert!(
        audit.arithmetic.is_empty(),
        "AC-M6-35-5 (c): manual code or runtime arithmetic found:\n{}",
        audit.arithmetic.join("\n")
    );
    let duplicates: BTreeMap<u64, Vec<String>> = audit
        .codes
        .into_iter()
        .filter(|(_, locs)| locs.len() > 1)
        .collect();
    assert!(
        duplicates.is_empty(),
        "AC-M6-35-5 (c): duplicate error codes found:\n{}",
        duplicates
            .iter()
            .map(|(code, locs)| format!("  code {code}: {}", locs.join(", ")))
            .collect::<Vec<_>>()
            .join("\n")
    );

    // Counterexamples: verify the auditor catches duplicates, runtime arithmetic, and manual codes.
    let bad = vec![SmokeFile {
        rel: "counterexample.cpp".to_string(),
        text: r#"
            assert_window_layout_invariants(w, opts, 100);
            assert_page_layout_invariants(w, r, vp, opts, 100);
            assert_window_layout_invariants(w, opts, code + 1);
            CHECK(100, a, "a");
        "#
        .to_string(),
    }];
    let bad_audit = audit_error_codes(&bad);
    assert!(
        bad_audit.codes.get(&100).is_some_and(|v| v.len() >= 2),
        "auditor must catch duplicate error code 100"
    );
    assert_eq!(
        bad_audit.arithmetic.len(),
        2,
        "auditor must catch runtime arithmetic `code + 1` and manual CHECK code"
    );
}

/// AC-M6-35-6 (a): smoke sources use the shared `CHECK` macro family, `shot`, `lookup`, and
/// `NamedScenario` dispatch tables instead of `M3_CHECK`/`M4_CHECK` or `if (scen == ...)` chains.
#[test]
fn ac_m6_35_6_smoke_shared_macros_and_tables() {
    let files = smoke_sources();
    let common = files
        .iter()
        .find(|f| f.rel == "gui/src/smoke/smoke_common.h")
        .expect("smoke_common.h");
    for sym in [
        "#define CHECK(",
        "#define CHECK2(",
        "#define CHECK3(",
        "#define CHECK4(",
        "#define CHECK_RC(",
        "#define CHECK_EQ(",
        "#define CHECK_STARTS(",
        "struct NamedScenario",
        "find_scenario(",
        "find_scenario_by_prefix(",
        "lookup(",
        "shot(",
    ] {
        assert!(
            common.text.contains(sym),
            "AC-M6-35-6 (a): smoke_common.h missing shared helper `{sym}`"
        );
    }

    let mut legacy = Vec::new();
    for f in &files {
        for (idx, line) in f.text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            if trimmed.contains("M3_CHECK") || trimmed.contains("M4_CHECK") {
                legacy.push(format!("{}:{}: legacy macro: {}", f.rel, idx + 1, trimmed));
            }
            if f.rel != "gui/src/smoke/smoke_common.h"
                && (trimmed.contains("if (scen ==") || trimmed.contains("else if (scen =="))
            {
                legacy.push(format!(
                    "{}:{}: legacy scenario chain: {}",
                    f.rel,
                    idx + 1,
                    trimmed
                ));
            }
        }
    }
    assert!(
        legacy.is_empty(),
        "AC-M6-35-6 (a): legacy macros or scenario chains remain:\n{}",
        legacy.join("\n")
    );
}

/// AC-M6-35-5 / NFR-12: `smoke_finish` guards `g_smoke_failed`, split files are registered,
/// and functions in split/touched C++ smoke files stay at most 150 lines.
#[test]
fn wave_1c_smoke_splits_and_guards() {
    let root = workspace_root();
    let smoke_dir = root.join("gui/src/smoke");
    assert!(
        !smoke_dir.join("smoke_m2.cpp").exists(),
        "smoke_m2.cpp should be replaced by domain-named split files"
    );
    let manifest =
        fs::read_to_string(root.join("gui/src/smoke/manifest.txt")).expect("read smoke manifest");
    for rel in [
        "src/smoke/smoke_backup_excludes.cpp",
        "src/smoke/smoke_backup_exclude_picker.cpp",
        "src/smoke/smoke_backup_retention.cpp",
        "src/smoke/smoke_input_self_check.cpp",
    ] {
        assert!(root.join("gui").join(rel).is_file(), "missing {rel}");
        assert!(
            manifest.contains(rel),
            "gui/src/smoke/manifest.txt missing {rel}"
        );
    }

    let helper =
        fs::read_to_string(smoke_dir.join("smoke_helper.cpp")).expect("read smoke_helper.cpp");
    let finish_start = helper
        .find("void smoke_finish(")
        .expect("smoke_finish in smoke_helper.cpp");
    let exit0 = helper[finish_start..]
        .find("QCoreApplication::exit(0)")
        .expect("exit(0) in smoke_finish");
    assert!(
        helper[finish_start..finish_start + exit0].contains("g_smoke_failed"),
        "smoke_finish must guard g_smoke_failed before calling QCoreApplication::exit(0)"
    );

    let wave_1c_files = [
        "gui/src/smoke/smoke_backup_excludes.cpp",
        "gui/src/smoke/smoke_backup_exclude_picker.cpp",
        "gui/src/smoke/smoke_backup_retention.cpp",
        "gui/src/smoke/smoke_helper.cpp",
        "gui/src/smoke/smoke_input_self_check.cpp",
        "gui/src/smoke/smoke_m1.cpp",
        "gui/src/smoke/smoke_m4_browse.cpp",
        "gui/src/smoke/smoke_m4_restore.cpp",
        "gui/src/smoke/smoke_m5_restic_install.cpp",
        "gui/src/smoke/smoke_m6_a11y_dialogs.cpp",
        "gui/src/smoke/smoke_m6_onboarding.cpp",
        "gui/src/smoke/smoke_m7_s573.cpp",
        "gui/src/smoke/smoke_m8_s551.cpp",
        "gui/src/smoke/smoke_m8_s552.cpp",
        "gui/src/smoke/smoke_layout_invariants.cpp",
    ];
    let mut oversized = Vec::new();
    for rel in wave_1c_files {
        let text = fs::read_to_string(root.join(rel)).expect("read wave 1c smoke file");
        let lines: Vec<&str> = text.lines().collect();
        let mut depth: i32 = 0;
        let mut ns_depth: i32 = 0;
        let mut fn_start: Option<usize> = None;
        let mut in_raw_str = false;
        for (idx, line) in lines.iter().enumerate() {
            let trimmed = line.trim();
            if in_raw_str {
                if trimmed.contains(")QML\"") {
                    in_raw_str = false;
                }
                continue;
            }
            if trimmed.contains("R\"QML(") {
                in_raw_str = true;
                continue;
            }
            if trimmed.starts_with("//") || trimmed.starts_with('#') {
                continue;
            }
            if trimmed.starts_with("namespace ") && trimmed.ends_with('{') {
                ns_depth += 1;
                depth += 1;
                continue;
            }
            if depth == ns_depth
                && fn_start.is_none()
                && trimmed.contains('(')
                && !trimmed.ends_with(';')
                && !trimmed.starts_with("struct ")
                && !trimmed.starts_with("class ")
                && !trimmed.starts_with("using ")
            {
                fn_start = Some(idx + 1);
            }
            let mut in_str = false;
            let mut in_char = false;
            let mut esc = false;
            for ch in line.chars() {
                if in_str {
                    if esc {
                        esc = false;
                    } else if ch == '\\' {
                        esc = true;
                    } else if ch == '"' {
                        in_str = false;
                    }
                    continue;
                }
                if in_char {
                    if esc {
                        esc = false;
                    } else if ch == '\\' {
                        esc = true;
                    } else if ch == '\'' {
                        in_char = false;
                    }
                    continue;
                }
                if ch == '"' {
                    in_str = true;
                } else if ch == '\'' {
                    in_char = true;
                } else if ch == '{' {
                    depth += 1;
                } else if ch == '}' {
                    depth -= 1;
                }
            }
            if depth < ns_depth {
                ns_depth = depth;
            }
            if depth == ns_depth
                && let Some(start) = fn_start.take()
            {
                let len = (idx + 1) - start + 1;
                if len > 150 {
                    oversized.push(format!("{rel}:{start}-{}: {len} lines", idx + 1));
                }
            }
        }
    }
    assert!(
        oversized.is_empty(),
        "Wave 1C C++ smoke functions exceed 150 lines:\n{}",
        oversized.join("\n")
    );
}
