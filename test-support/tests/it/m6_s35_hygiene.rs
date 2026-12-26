// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S35: shared test helpers instead of hand-written copies (waits, child guards, config,
//! port and bus name), and polls instead of fixed sleeps in the Rust tests.

use kestic_test_support::process::{KillOnDrop, is_process_alive, output_within};
use kestic_test_support::wait::{poll_within, try_poll_within, wait_until_within};
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::fs;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

/// The crates whose sources hold tests.
const CRATES: [&str; 7] = [
    "build-stamp",
    "core",
    "daemon",
    "gui",
    "i18n",
    "pdeathsig",
    "test-support",
];

/// A source file below the workspace root, with its path relative to the root.
struct Source {
    rel: String,
    text: String,
}

/// Every Rust file with test code: the `tests/` directories, the `*_tests.rs` / `tests.rs`
/// modules below `src/`, the whole `test-support/src`, and the inline test modules of the other
/// source files (from their first `#[cfg(test)]` on; the lines before it are blanked, so line
/// numbers stay right).
fn test_sources() -> Vec<Source> {
    let root = workspace_root();
    let mut out = Vec::new();
    for krate in CRATES {
        let tests = root.join(krate).join("tests");
        if tests.is_dir() {
            for p in files_with_ext(&tests, "rs") {
                let text = fs::read_to_string(&p).expect("read test source");
                out.push(Source {
                    rel: rel(&root, &p),
                    text,
                });
            }
        }
        for p in files_with_ext(&root.join(krate).join("src"), "rs") {
            let text = fs::read_to_string(&p).expect("read source");
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            let whole =
                krate == "test-support" || name.ends_with("_tests.rs") || name == "tests.rs";
            let text = if whole {
                text
            } else if let Some(at) = text.find("#[cfg(test)]") {
                "\n".repeat(text[..at].lines().count()) + &text[at..]
            } else {
                continue;
            };
            out.push(Source {
                rel: rel(&root, &p),
                text,
            });
        }
    }
    out
}

fn rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .expect("below workspace root")
        .to_string_lossy()
        .into_owned()
}

/// `Instant::now()` directly followed (spaces allowed) by `+`: a hand-written deadline.
/// The `+` may also start the next line (rustfmt breaks long expressions before it).
fn has_hand_rolled_deadline(line: &str, next: &str) -> bool {
    let needle = concat!("Instant::", "now()");
    line.match_indices(needle).any(|(at, _)| {
        let rest = line[at + needle.len()..].trim_start();
        rest.starts_with('+') || (rest.is_empty() && next.trim_start().starts_with('+'))
    })
}

/// Lines of hand-written wait loops built on `elapsed()`: an assertion on `….elapsed() <` with
/// a `sleep(` in the next lines (the poll of a loop), and a `while ….elapsed() <` loop without a
/// `// quiet window` comment in its first lines (a window measured on purpose is fine).
fn elapsed_wait_loops(text: &str) -> Vec<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let window = &lines[i..lines.len().min(i + 10)];
        let compares_elapsed = line.contains(".elapsed() <")
            || (line.trim_end().ends_with('(') && {
                let next = lines.get(i + 1).copied().unwrap_or_default();
                next.contains(".elapsed() <")
            });
        if !compares_elapsed {
            continue;
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("while ") {
            if !window.iter().any(|l| l.contains("// quiet window")) {
                out.push(i + 1);
            }
        } else if trimmed.starts_with("assert!(")
            && window.iter().skip(1).any(|l| l.contains("sleep("))
        {
            out.push(i + 1);
        }
    }
    out
}

/// The bodies of all `impl Drop for …` blocks of `text`.
fn drop_impls(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for (at, _) in text.match_indices("impl Drop for ") {
        let rest = &text[at..];
        let Some(open) = rest.find('{') else { continue };
        let mut depth = 0usize;
        for (i, c) in rest[open..].char_indices() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        out.push(&rest[..open + i + 1]);
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    out
}

#[test]
fn ac_m6_35_1_wait_until_within_returns_once_the_condition_holds_and_fails_after_the_timeout() {
    // (a) returns as soon as the predicate holds, polling in between
    let mut calls = 0;
    wait_until_within(Duration::from_secs(5), "third poll", || {
        calls += 1;
        calls == 3
    });
    assert_eq!(calls, 3, "polls until the predicate holds, then stops");

    // (a) fails naming what it waited for once the timeout has passed
    let started = Instant::now();
    let failed = panic::catch_unwind(|| {
        wait_until_within(Duration::from_millis(100), "never", || false);
    });
    let message = failed
        .expect_err("a predicate that never holds fails the wait")
        .downcast::<String>()
        .expect("panic message");
    assert_eq!(*message, "timed out waiting for: never");
    assert!(
        started.elapsed() >= Duration::from_millis(100),
        "fails only after the timeout"
    );

    // (a) the value-returning forms
    let mut n = 0;
    let value = poll_within(Duration::from_secs(5), "second poll", || {
        n += 1;
        (n == 2).then_some("ready")
    });
    assert_eq!(value, "ready");
    assert_eq!(
        try_poll_within(Duration::from_millis(50), || None::<()>),
        None
    );
}

#[test]
fn ac_m6_35_1_no_test_has_a_hand_rolled_deadline_loop() {
    let wait_module = "test-support/src/wait.rs";
    // (a) the helper lives in kestic-test-support
    let helper = fs::read_to_string(workspace_root().join(wait_module)).expect("read wait.rs");
    assert!(
        helper.contains("pub fn wait_until_within("),
        "{wait_module} defines `wait_until_within`"
    );

    // (b) no other test source builds its own deadline from the current instant, or polls
    // against the time elapsed
    let offenders: Vec<String> = test_sources()
        .iter()
        .filter(|s| s.rel != wait_module)
        .flat_map(|s| {
            let lines: Vec<&str> = s.text.lines().collect();
            let deadlines = lines.iter().enumerate().filter_map(|(i, l)| {
                let next = lines.get(i + 1).copied().unwrap_or_default();
                has_hand_rolled_deadline(l, next).then_some(i + 1)
            });
            deadlines
                .chain(elapsed_wait_loops(&s.text))
                .map(|n| format!("{}:{n}: {}", s.rel, lines[n - 1].trim()))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        offenders.is_empty(),
        "hand-written deadline loops left (use kestic_test_support::wait):\n{}",
        offenders.join("\n")
    );
}

#[test]
fn ac_m6_35_2_kill_on_drop_kills_the_child_when_the_test_panics() {
    let mut pid = None;
    let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
        let child = KillOnDrop::spawn(Command::new("sleep").arg("60"), "sleep 60");
        pid = Some(child.id());
        panic!("simulated test failure");
    }));
    assert!(outcome.is_err(), "the simulated test panicked");
    let pid = pid.expect("child spawned before the panic");

    // (a) the child no longer runs: killed and reaped, so its /proc entry is gone
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "child {pid} still exists after the panic"
    );
}

#[test]
fn ac_m6_35_2_guards_and_listed_tests_use_kill_on_drop() {
    let sources = test_sources();
    // (b) no hand-written guard kills a child in its own `Drop`
    let guards: Vec<String> = sources
        .iter()
        .filter(|s| s.rel != "test-support/src/process.rs")
        .flat_map(|s| {
            drop_impls(&s.text)
                .into_iter()
                .filter(|body| body.contains(".kill()"))
                .map(|body| {
                    format!(
                        "{}: {}",
                        s.rel,
                        body.lines().next().unwrap_or_default().trim()
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        guards.is_empty(),
        "hand-written kill guards left (use KillOnDrop):\n{}",
        guards.join("\n")
    );

    // (b) the tests that leaked children on panic use KillOnDrop
    for rel in [
        "daemon/tests/it/dbus_lifecycle/autostart_watch_pdeathsig.rs",
        "daemon/tests/it/tray_notify/tray_and_menus.rs",
        "core/tests/it/restic/errors_and_locks_restic.rs",
    ] {
        let text = fs::read_to_string(workspace_root().join(rel)).expect("read test");
        assert!(text.contains("KillOnDrop"), "{rel} uses KillOnDrop");
    }
}

#[test]
fn ac_m6_35_3_shared_helpers_are_defined_once_in_test_support() {
    let sources = test_sources();
    let defined_in = |pred: &dyn Fn(&str) -> bool| -> Vec<String> {
        sources
            .iter()
            .filter(|s| s.text.lines().any(pred))
            .map(|s| s.rel.clone())
            .collect()
    };

    // (a) `load_config`
    assert_eq!(
        defined_in(&|l| l.trim_start().starts_with("pub fn load_config(")
            || l.trim_start().starts_with("fn load_config(")),
        vec!["test-support/src/config.rs".to_string()],
        "`load_config` is defined once, in test-support"
    );

    // (a) the free port
    assert_eq!(
        defined_in(&|l| {
            let l = l.trim_start();
            (l.starts_with("fn ") || l.starts_with("pub fn "))
                && l.contains("port")
                && l.ends_with("-> u16 {")
        }),
        vec!["test-support/src/tools.rs".to_string()],
        "the free-port helper is defined once, in test-support"
    );

    // (a) the bus name of a test daemon
    assert_eq!(
        defined_in(&|l| {
            let prefix = concat!("\"net.daester.", "Kestic.");
            l.match_indices(prefix).any(|(at, _)| {
                let name = &l[at + prefix.len()..];
                let name = &name[..name.find('"').unwrap_or(name.len())];
                !name.starts_with("Error.") && name.contains('{')
            })
        }),
        vec!["test-support/src/bus.rs".to_string()],
        "test bus names are built once, in test-support"
    );
}

/// Returns the byte index just after a Rust char literal starting at `bytes[i]`, or `None` if
/// `bytes[i]` starts a lifetime or label instead.
fn rust_char_literal_end(bytes: &[u8], i: usize) -> Option<usize> {
    if bytes.get(i) != Some(&b'\'') {
        return None;
    }
    if bytes.get(i + 1) == Some(&b'\\') {
        let mut j = i + 3;
        while j < bytes.len() && bytes[j] != b'\'' && bytes[j] != b'\n' && j - i <= 12 {
            j += 1;
        }
        (bytes.get(j) == Some(&b'\'')).then_some(j + 1)
    } else if bytes.get(i + 2) == Some(&b'\'') {
        Some(i + 3)
    } else {
        let mut j = i + 2;
        while j < bytes.len() && bytes[j] != b'\'' && bytes[j] != b'\n' && j - i <= 5 {
            j += 1;
        }
        (bytes.get(j) == Some(&b'\'') && (j - i) > 1).then_some(j + 1)
    }
}

/// Checks whether `bytes[i..]` starts a Rust raw string (`r"..."`, `r#"..."#`, `br#"..."#`, etc.)
/// and returns `(hashes, opening_quote_idx)`.
fn raw_string_start(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
    if bytes[i] != b'r' {
        return None;
    }
    let prev = i.checked_sub(1).map(|p| bytes[p]);
    let ok_prefix = match prev {
        None => true,
        Some(b) if !b.is_ascii_alphanumeric() && b != b'_' => true,
        Some(b'b' | b'c') => i
            .checked_sub(2)
            .map(|p| bytes[p])
            .is_none_or(|b| !b.is_ascii_alphanumeric() && b != b'_'),
        _ => false,
    };
    if !ok_prefix {
        return None;
    }
    let mut j = i + 1;
    while bytes.get(j) == Some(&b'#') {
        j += 1;
    }
    (bytes.get(j) == Some(&b'"')).then_some((j - (i + 1), j))
}

fn blank_range(out: &mut [u8], from: usize, to: usize) {
    for b in &mut out[from..to] {
        if *b != b'\n' {
            *b = b' ';
        }
    }
}

/// Replaces Rust comments, string literals, raw strings, and char literals with spaces while
/// preserving line breaks, and returns the text of real `//` line comments per 0-based line index.
fn mask_rust_and_collect_line_comments(src: &str) -> (String, Vec<String>) {
    let bytes = src.as_bytes();
    let mut out = bytes.to_vec();
    let line_count = bytes.iter().filter(|&&b| b == b'\n').count() + 1;
    let mut line_comments = vec![String::new(); line_count];
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            let start = i;
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            let line_idx = bytes[..start].iter().filter(|&&b| b == b'\n').count();
            if let Some(slot) = line_comments.get_mut(line_idx) {
                slot.push_str(&src[start..i]);
            }
            blank_range(&mut out, start, i);
        } else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let start = i;
            i += 2;
            let mut depth = 1usize;
            while i + 1 < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            blank_range(&mut out, start, i.min(bytes.len()));
        } else if let Some((hashes, quote_idx)) = raw_string_start(bytes, i) {
            let mut j = quote_idx + 1;
            while j < bytes.len() {
                if bytes[j] == b'"'
                    && bytes[j + 1..].len() >= hashes
                    && bytes[j + 1..j + 1 + hashes].iter().all(|&b| b == b'#')
                {
                    j += 1 + hashes;
                    break;
                }
                j += 1;
            }
            blank_range(&mut out, i, j);
            i = j;
        } else if bytes[i] == b'"' {
            let mut j = i + 1;
            while j < bytes.len() {
                if bytes[j] == b'\\' {
                    j = (j + 2).min(bytes.len());
                } else if bytes[j] == b'"' {
                    j += 1;
                    break;
                } else {
                    j += 1;
                }
            }
            blank_range(&mut out, i, j);
            i = j;
        } else if let Some(end) = rust_char_literal_end(bytes, i) {
            blank_range(&mut out, i, end);
            i = end;
        } else {
            i += 1;
        }
    }
    (
        String::from_utf8(out).expect("utf-8 preserved"),
        line_comments,
    )
}

fn compact_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_u64_digits(raw: &str) -> Option<u64> {
    let clean: String = raw.trim().chars().filter(|c| *c != '_').collect();
    if clean.is_empty() || !clean.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(clean.parse::<u64>().unwrap_or(u64::MAX))
}

fn literal_duration_ms(arg: &str) -> Option<u64> {
    let compact: String = arg.chars().filter(|c| !c.is_whitespace()).collect();
    let trimmed = compact.strip_suffix(',').unwrap_or(&compact);
    let rest = trimmed
        .strip_prefix("std::time::")
        .or_else(|| trimmed.strip_prefix("core::time::"))
        .unwrap_or(trimmed);
    let rest = rest.strip_prefix("Duration::")?;
    for (prefix, unit_ms) in [
        ("from_hours(", 3_600_000u64),
        ("from_mins(", 60_000u64),
        ("from_secs(", 1_000u64),
        ("from_millis(", 1u64),
    ] {
        if let Some(inner) = rest.strip_prefix(prefix).and_then(|s| s.strip_suffix(')')) {
            return parse_u64_digits(inner).map(|n| n.saturating_mul(unit_ms));
        }
    }
    if let Some(inner) = rest
        .strip_prefix("from_micros(")
        .and_then(|s| s.strip_suffix(')'))
    {
        return parse_u64_digits(inner).map(|n| n / 1_000);
    }
    if let Some(inner) = rest
        .strip_prefix("from_nanos(")
        .and_then(|s| s.strip_suffix(')'))
    {
        return parse_u64_digits(inner).map(|n| n / 1_000_000);
    }
    if let Some(inner) = rest
        .strip_prefix("from_secs_f64(")
        .or_else(|| rest.strip_prefix("from_secs_f32("))
        .and_then(|s| s.strip_suffix(')'))
    {
        let clean: String = inner.chars().filter(|c| *c != '_').collect();
        let secs = clean.parse::<f64>().ok()?;
        if !secs.is_finite() || secs < 0.0 {
            return None;
        }
        return Some(if secs >= 0.2 { 200 } else { 0 });
    }
    if let Some(inner) = rest.strip_prefix("new(").and_then(|s| s.strip_suffix(')')) {
        let mut parts = inner.split(',');
        let secs = parse_u64_digits(parts.next()?)?;
        let nanos = parse_u64_digits(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        return Some(secs.saturating_mul(1_000).saturating_add(nanos / 1_000_000));
    }
    None
}

/// Fixed sleeps of at least 200 ms and non-literal sleep arguments (constants, variables, fields,
/// calls) in `text` as `(line number, detail, marked)`: `marked` when a real `// quiet window`
/// comment stands on the line or one of the three lines above.
fn long_sleeps(text: &str) -> Vec<(usize, String, bool)> {
    let (masked, line_comments) = mask_rust_and_collect_line_comments(text);
    let bytes = masked.as_bytes();
    let mut out = Vec::new();
    for (at, _) in masked.match_indices("sleep") {
        let prev_ok = at == 0 || (!bytes[at - 1].is_ascii_alphanumeric() && bytes[at - 1] != b'_');
        if !prev_ok {
            continue;
        }
        let mut j = at + "sleep".len();
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if bytes.get(j) != Some(&b'(') {
            continue;
        }
        let after_open = j + 1;
        let next_non_ws = masked[after_open..].chars().next();
        if next_non_ws.is_some_and(|c| c == ')') {
            continue;
        }
        let mut depth = 1usize;
        let mut k = after_open;
        while k < bytes.len() && depth > 0 {
            match bytes[k] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            k += 1;
        }
        if depth != 0 {
            continue;
        }
        let arg = masked[after_open..k - 1].trim();
        if arg.is_empty() {
            continue;
        }
        let line_idx = masked[..at].bytes().filter(|&b| b == b'\n').count();
        let marked = line_comments[line_idx.saturating_sub(3)..=line_idx]
            .iter()
            .any(|c| c.contains("// quiet window"));
        if let Some(ms) = literal_duration_ms(arg) {
            if ms >= 200 {
                out.push((line_idx + 1, format!("{ms} ms"), marked));
            }
        } else {
            out.push((line_idx + 1, compact_ws(arg), marked));
        }
    }
    out
}

#[test]
fn ac_m6_35_4_rust_tests_poll_instead_of_sleeping() {
    let sources = test_sources();
    let scheduler_regressions = [
        "daemon/tests/it/schedule/conditions_and_sources.rs",
        "daemon/tests/it/schedule/locks_and_exit_codes.rs",
        "daemon/tests/it/schedule/pause_sleep_catchup.rs",
        "daemon/tests/it/schedule/queue_and_maintenance.rs",
    ];

    // (b) the quiet windows of the regression tests count scheduler ticks instead of sleeping
    for rel in scheduler_regressions {
        let text = &sources
            .iter()
            .find(|s| s.rel == rel)
            .expect("regression tests")
            .text;
        assert_eq!(
            long_sleeps(text),
            Vec::new(),
            "{rel} has no fixed sleeps of 200 ms or more"
        );
        assert!(
            text.contains(".wait_ticks("),
            "{rel} waits for scheduler ticks"
        );
    }

    // (c) every other fixed sleep of 200 ms or more (or non-literal sleep argument) is a
    // declared quiet window; the shared polling helper in wait.rs is excluded.
    let unmarked: Vec<String> = sources
        .iter()
        .filter(|s| s.rel != "test-support/src/wait.rs")
        .flat_map(|s| {
            long_sleeps(&s.text)
                .into_iter()
                .filter(|&(_, _, marked)| !marked)
                .map(|(line, detail, _)| format!("{}:{line}: {detail}", s.rel))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        unmarked.is_empty(),
        "fixed sleeps without a `// quiet window` comment (poll instead):\n{}",
        unmarked.join("\n")
    );
}

#[test]
fn long_sleeps_flags_identifier_and_constant_arguments_without_quiet_window() {
    // Plain constant / variable / field / path arguments without a quiet window are flagged.
    for snippet in [
        "thread::sleep(IDLE_WINDOW);",
        "std::thread::sleep(my_delay);",
        "thread::sleep(common::WAIT_DUR);",
        "std::thread::sleep(self.delay);",
        "thread::sleep(self.cfg.delay);",
        "sleep(BLOCKED);",
        "thread::sleep(get_delay());",
        "thread::sleep (BLOCKED);",
        "thread::sleep(\n    BLOCKED,\n);",
        "thread::sleep(\n    // explanation\n    BLOCKED,\n);",
        "thread::sleep(\n    Duration::from_millis(\n        DELAY_MS,\n    ),\n);",
        "thread::sleep(Duration::from_millis(self.delay_ms));",
        "thread::sleep(core::time::Duration::from_secs(DELAY));",
        "thread::sleep(Duration::from_hours(1));",
        "thread::sleep(Duration::from_micros(500_000));",
        "thread::sleep(Duration::from_nanos(500_000_000));",
        "thread::sleep(Duration::from_secs_f64(0.5));",
        "thread::sleep(Duration::new(1, 0));",
        "thread::sleep(Duration::from_secs(99999999999999999));",
        "thread::sleep(Duration::from_millis(200));",
        r#"let s = "\\\""; thread::sleep(BLOCKED);"#,
        "let c = '\\''; let _s: &'static str = \"x\"; thread::sleep(BLOCKED);",
        "let _ = \"// quiet window\";\nthread::sleep(BLOCKED);",
    ] {
        let found = long_sleeps(snippet);
        assert!(
            found.iter().any(|&(_, _, marked)| !marked),
            "expected unmarked sleep finding for:\n{snippet}\ngot: {found:?}"
        );
    }

    // Marked quiet windows are recognized as marked.
    let marked = long_sleeps("// quiet window: intentional delay\nthread::sleep(IDLE_WINDOW);");
    assert_eq!(marked.len(), 1, "marked quiet window: {marked:?}");
    assert!(marked[0].2, "marked flag should be true: {marked:?}");

    // Short literals, comments, string literals (incl. raw strings), and non-sleep names pass.
    for clean in [
        "thread::sleep(Duration::from_millis(50));",
        "thread::sleep(Duration::from_micros(50_000));",
        "thread::sleep(Duration::from_nanos(50_000_000));",
        "thread::sleep(Duration::from_secs_f64(0.05));",
        "logind.emit_prepare_for_sleep(true);",
        "process_is_sleep(pid);",
        "// thread::sleep(BLOCKED);",
        "/* /* nested */ thread::sleep(BLOCKED); */",
        "let s = \"thread::sleep(BLOCKED)\";",
        "let s = r#\"time.sleep(BLOCKED)\"#;",
        "let s = br##\"sleep(BLOCKED)\"##;",
    ] {
        assert!(
            long_sleeps(clean).is_empty(),
            "expected no sleep finding for:\n{clean}\ngot: {:?}",
            long_sleeps(clean)
        );
    }
}

/// Issue #180, item 5: the child of an isolated test that hangs is killed after its limit:
/// (a) the run is reported as timed out, (b) soon after the limit, (c) with the child's output,
/// and (d) the processes the child started are killed too.
#[test]
fn isolated_test_child_is_killed_after_its_limit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pid_file = dir.path().join("grandchild.pid");
    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg(r#"sleep 60 & echo $! > "$1"; echo started; wait"#)
        .arg("sh")
        .arg(&pid_file);
    let started = Instant::now();
    let out = output_within(cmd, Duration::from_millis(500));
    let elapsed = started.elapsed();
    assert!(out.timed_out, "(a) the hung child is reported as timed out");
    assert!(
        elapsed < Duration::from_secs(10),
        "(b) the child is killed soon after the limit: {elapsed:?}"
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "started\n",
        "(c) the output up to the kill is kept"
    );
    let grandchild: u32 = fs::read_to_string(&pid_file)
        .expect("grandchild pid")
        .trim()
        .parse()
        .expect("grandchild pid number");
    wait_until_within(
        Duration::from_secs(5),
        "(d) the process the child started is killed",
        || !is_process_alive(grandchild),
    );
    assert!(
        !is_process_alive(grandchild),
        "(d) the process the child started is killed"
    );
}
