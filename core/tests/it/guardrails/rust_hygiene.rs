// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Rust and GUI-layer hygiene guardrails:
//! - M1-S18: `Clock` trait discipline (no direct system clock reads outside `core/src/clock.rs`)
//! - M0-S03: CXX-Qt crates share a single version pin in `Cargo.toml` and `Cargo.lock`
//! - M6-S33: GUI calls the daemon only via the generated `#[proxy]` off the Qt thread
//! - M6-S34: editor pages leave domain logic to `core`, reload saved state, and read all qproperties
//! - M6-S36: smoke harness sends input through Qt Test only; `gui/build.rs` gates `Test` module

use kestic_core::clock::{Clock, FakeClock, SystemClock};
use kestic_core::model::{Backup, Destination, DestinationKind, Run, Source};
use kestic_test_support::source_texts::{mask_rust_comments_and_strings, rust_char_literal_end};
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use time::macros::datetime;

fn read(rel: &str) -> String {
    fs::read_to_string(workspace_root().join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

fn files(rel: &str, ext: &str) -> Vec<(String, String)> {
    files_with_ext(&workspace_root().join(rel), ext)
        .into_iter()
        .map(|path| {
            let text = fs::read_to_string(&path).expect("read source");
            (path.to_string_lossy().into_owned(), text)
        })
        .collect()
}

/// Replaces `//` and `/* ... */` comments with spaces (preserving byte offsets and newlines).
fn mask_comments(src: &str) -> String {
    let mut out = src.as_bytes().to_vec();
    let mut i = 0;
    while i < out.len() {
        if out[i] == b'/' && out.get(i + 1) == Some(&b'/') {
            out[i] = b' ';
            out[i + 1] = b' ';
            i += 2;
            while i < out.len() && out[i] != b'\n' {
                out[i] = b' ';
                i += 1;
            }
        } else if out[i] == b'/' && out.get(i + 1) == Some(&b'*') {
            out[i] = b' ';
            out[i + 1] = b' ';
            i += 2;
            while i + 1 < out.len() && !(out[i] == b'*' && out[i + 1] == b'/') {
                if out[i] != b'\n' {
                    out[i] = b' ';
                }
                i += 1;
            }
            if i + 1 < out.len() {
                out[i] = b' ';
                out[i + 1] = b' ';
                i += 2;
            }
        } else {
            i += 1;
        }
    }
    String::from_utf8(out).expect("utf-8 preserved")
}

/// Extracts the `{ ... }` body of a brace-delimited block starting at `open_brace_idx`, ignoring
/// braces inside `//` comments, `/* ... */` comments, and quoted literals (`"..."`, and `'...'`
/// / `` `...` `` when `js_mode` is true; Rust char literals only when `js_mode` is false so
/// lifetimes such as `'static` do not swallow closing braces).
fn extract_brace_body(src: &str, open_brace_idx: usize, js_mode: bool) -> String {
    let bytes = src.as_bytes();
    assert_eq!(bytes[open_brace_idx], b'{', "expected opening brace");
    let mut i = open_brace_idx + 1;
    let mut depth = 1usize;
    while i < bytes.len() && depth > 0 {
        let b = bytes[i];
        let next = bytes.get(i + 1).copied();
        if b == b'/' && next == Some(b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if b == b'/' && next == Some(b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else if !js_mode && b == b'\'' {
            if let Some(end) = rust_char_literal_end(src, i) {
                i = end;
            } else {
                i += 1;
            }
        } else if b == b'"' || (js_mode && (b == b'\'' || b == b'`')) {
            let quote = b;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                } else if bytes[i] == quote {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
        } else if b == b'{' {
            depth += 1;
            i += 1;
        } else if b == b'}' {
            depth -= 1;
            if depth == 0 {
                return src[open_brace_idx + 1..i].to_string();
            }
            i += 1;
        } else {
            i += 1;
        }
    }
    panic!("unclosed brace starting at byte {open_brace_idx}");
}

/// Extracts the body of JS/QML `function <fn_name>(...) { ... }`, ignoring commented definitions.
fn extract_js_function_body(src: &str, fn_name: &str) -> String {
    let masked = mask_comments(src);
    let needle = format!("function {fn_name}(");
    let start = masked
        .find(&needle)
        .unwrap_or_else(|| panic!("function `{fn_name}` not found"));
    let open = masked[start + needle.len()..].find('{').map_or_else(
        || panic!("opening brace for `{fn_name}` not found"),
        |rel| start + needle.len() + rel,
    );
    extract_brace_body(src, open, true)
}

// ---------------------------------------------------------------------------
// M1-S18: Clock trait discipline
// ---------------------------------------------------------------------------

#[test]
fn ac_m1_18_1_fake_clock_drives_run_timestamps() {
    let clock = FakeClock::new(datetime!(2026-12-01 12:00:00 UTC));
    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: "/tmp/repo".into(),
        },
    )
    .expect("destination");
    let backup = Backup::new("Home", Source::folder("/home/alice"), dest.id).expect("backup");

    let run1 = Run::new_backup(&clock, &backup).expect("run 1");
    assert_eq!(run1.started_at(), datetime!(2026-12-01 12:00:00 UTC));

    clock.advance(Duration::from_hours(2));
    let run2 = Run::new_backup(&clock, &backup).expect("run 2");
    assert_eq!(run2.started_at(), datetime!(2026-12-01 14:00:00 UTC));
}

fn find_clock_violations(path: &Path, content: &str) -> Vec<String> {
    let forbidden = [
        ("SystemTime", "now"),
        ("SystemTime", "elapsed"),
        ("OffsetDateTime", "now_utc"),
        ("OffsetDateTime", "now_local"),
        ("UtcDateTime", "now"),
        ("Timestamp", "now"),
        ("Zoned", "now"),
        ("ZonedDateTime", "now"),
    ];
    let masked = mask_rust_comments_and_strings(content);
    let bytes = masked.as_bytes();
    let mut violations = Vec::new();
    for (ty, method) in forbidden {
        for (at, _) in masked.match_indices(ty) {
            let prev_ok =
                at == 0 || (!bytes[at - 1].is_ascii_alphanumeric() && bytes[at - 1] != b'_');
            if !prev_ok {
                continue;
            }
            let mut j = at + ty.len();
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            // Allow UFCS closing bracket, e.g. `<std::time::SystemTime>::now()`.
            if bytes.get(j) == Some(&b'>') {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
            }
            if !masked[j..].starts_with("::") {
                continue;
            }
            j += 2;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if !masked[j..].starts_with(method) {
                continue;
            }
            let after_method = j + method.len();
            let next_ok = bytes
                .get(after_method)
                .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_');
            if next_ok {
                let line_no = masked[..at].bytes().filter(|&b| b == b'\n').count() + 1;
                violations.push(format!(
                    "{}:{line_no}: forbidden direct clock read `{ty}::{method}`",
                    path.display()
                ));
            }
        }
    }
    // Also catch `UNIX_EPOCH.elapsed()` (e.g. `SystemTime::UNIX_EPOCH.elapsed()`).
    for (at, _) in masked.match_indices("UNIX_EPOCH") {
        let prev_ok = at == 0 || (!bytes[at - 1].is_ascii_alphanumeric() && bytes[at - 1] != b'_');
        if !prev_ok {
            continue;
        }
        let mut j = at + "UNIX_EPOCH".len();
        while j < bytes.len() && (bytes[j].is_ascii_whitespace() || bytes[j] == b')') {
            j += 1;
        }
        if bytes.get(j) != Some(&b'.') {
            continue;
        }
        j += 1;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if !masked[j..].starts_with("elapsed") {
            continue;
        }
        let after = j + "elapsed".len();
        let next_ok = bytes
            .get(after)
            .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_');
        if next_ok {
            let line_no = masked[..at].bytes().filter(|&b| b == b'\n').count() + 1;
            violations.push(format!(
                "{}:{line_no}: forbidden direct clock read `UNIX_EPOCH.elapsed`",
                path.display()
            ));
        }
    }
    violations
}

#[test]
fn ac_m1_18_2_clock_scanner_detects_direct_reads() {
    let sample_path = Path::new("sample.rs");
    for code in [
        concat!("let _ = ", "SystemTime", "::now();"),
        concat!("let _ = ", "SystemTime", " :: now();"),
        concat!("let _ = <std::time::", "SystemTime", ">::now();"),
        concat!("let _ = <time::", "OffsetDateTime", ">::now_utc();"),
        concat!(
            "let _ = std::time::",
            "SystemTime",
            "::UNIX_EPOCH.elapsed();"
        ),
        concat!(
            "let _ = std::time::",
            "SystemTime",
            "::elapsed(&std::time::",
            "SystemTime",
            "::UNIX_EPOCH);"
        ),
        concat!(
            "let _ = <std::time::",
            "SystemTime",
            ">::elapsed(&std::time::",
            "SystemTime",
            "::UNIX_EPOCH);"
        ),
        concat!(
            "let _ = (std::time::",
            "SystemTime",
            "::UNIX_EPOCH).elapsed();"
        ),
        concat!(
            "m!('a '\"');\nlet _ = std::time::",
            "SystemTime",
            "::now();\nlet _ = \"end\";"
        ),
        concat!(
            "m!('r\"\\\"\");\nlet _ = std::time::",
            "SystemTime",
            "::now();\nlet _ = \"end\";"
        ),
        concat!(
            "m!('br\"\\\"\");\nlet _ = std::time::",
            "SystemTime",
            "::now();\nlet _ = \"end\";"
        ),
        concat!(
            "m!('cr\"\\\"\");\nlet _ = std::time::",
            "SystemTime",
            "::now();\nlet _ = \"end\";"
        ),
        concat!(
            "m!('r#r\"\\\"\");\nlet _ = std::time::",
            "SystemTime",
            "::now();\nlet _ = \"end\";"
        ),
        concat!(
            "m!(r#r\"\\\"\");\nlet _ = std::time::",
            "SystemTime",
            "::now();\nlet _ = \"end\";"
        ),
        concat!(
            "m!(r#br\"\\\"\");\nlet _ = std::time::",
            "SystemTime",
            "::now();\nlet _ = \"end\";"
        ),
        concat!(
            "m!(r#cr\"\\\"\");\nlet _ = std::time::",
            "SystemTime",
            "::now();\nlet _ = \"end\";"
        ),
        concat!(
            "m!(#r\"\\\");\nlet _ = std::time::",
            "SystemTime",
            "::now();\nlet _ = \"end\";"
        ),
        concat!(
            "m!(#br\"\\\");\nlet _ = std::time::",
            "SystemTime",
            "::now();\nlet _ = \"end\";"
        ),
        concat!(
            "m!(#r#\"\\\"#);\nlet _ = std::time::",
            "SystemTime",
            "::now();\nlet _ = \"end\";"
        ),
        concat!(
            "m!(r#r#r\"\\\");\nlet _ = std::time::",
            "SystemTime",
            "::now();\nlet _ = \"end\";"
        ),
        concat!(
            "m!('r#r#r\"\\\");\nlet _ = std::time::",
            "SystemTime",
            "::now();\nlet _ = \"end\";"
        ),
        concat!(
            "m!(#r#br\"\\\"\");\nlet _ = std::time::",
            "SystemTime",
            "::now();\nlet _ = \"end\";"
        ),
        concat!(
            "let _ = ('\\u{0_0_0_0_4_1}', '\"');\nlet _ = std::time::",
            "SystemTime",
            "::now();\nlet _ = \"end\";"
        ),
        concat!("let _ = ", "OffsetDateTime", "::now_utc();"),
        concat!("let _ = ", "OffsetDateTime", "::\n    now_utc();"),
        concat!("let _ = ", "OffsetDateTime", "::now_local();"),
        concat!("let _ = ", "UtcDateTime", "::now();"),
        concat!("let _ = jiff::", "Timestamp", "::now();"),
        concat!("let _ = jiff::", "Zoned", "::now();"),
        concat!("let _ = jiff::", "ZonedDateTime", "::now();"),
        concat!("let _ = <jiff::", "ZonedDateTime", ">::now();"),
    ] {
        assert!(
            !find_clock_violations(sample_path, code).is_empty(),
            "expected clock violation for:\n{code}"
        );
    }
    for allowed in [
        "let _ = clock.now_utc();",
        concat!("// ", "SystemTime", "::now()"),
        concat!("/* /* nested */ ", "OffsetDateTime", "::now_utc() */"),
        concat!("let s = \"", "UtcDateTime", "::now()\";"),
        concat!("let s = r#\"", "Timestamp", "::now()\"#;"),
    ] {
        assert!(
            find_clock_violations(sample_path, allowed).is_empty(),
            "expected no clock violation for:\n{allowed}"
        );
    }
}

#[test]
fn ac_m1_18_2_no_direct_system_clock_reads_outside_clock_module() {
    let root = workspace_root();
    let system_clock_file = root.join("core/src/clock.rs");
    let mut violations = Vec::new();
    for dir in ["core/src", "daemon/src", "core/tests", "daemon/tests"] {
        for path in files_with_ext(&root.join(dir), "rs") {
            if path == system_clock_file {
                continue;
            }
            let content = fs::read_to_string(&path).expect("read rust source");
            violations.extend(find_clock_violations(&path, &content));
        }
    }
    assert!(
        violations.is_empty(),
        "Clock-Trait discipline violations (AC-M1-18-2):\n{}",
        violations.join("\n")
    );
    let now = SystemClock.now_utc();
    assert!(now.year() >= 2026);
}

// ---------------------------------------------------------------------------
// M0-S03: CXX-Qt single version pin
// ---------------------------------------------------------------------------

const CXX_QT_CRATES: [&str; 4] = ["cxx-qt", "cxx-qt-lib", "cxx-qt-lib-extras", "cxx-qt-build"];

fn workspace_requirement(dependencies: &toml::Table, name: &str) -> String {
    let entry = dependencies
        .get(name)
        .unwrap_or_else(|| panic!("{name} missing in [workspace.dependencies]"));
    let requirement = match entry {
        toml::Value::Table(table) => table.get("version"),
        other => Some(other),
    };
    requirement
        .and_then(toml::Value::as_str)
        .unwrap_or_else(|| panic!("{name} has no version requirement"))
        .to_owned()
}

/// AC-M0-03-1: the CXX-Qt crates share one version in Cargo.toml (a) and Cargo.lock (b).
#[test]
fn ac_m0_03_1_cxx_qt_crates_share_one_version() {
    let manifest: toml::Table = read("Cargo.toml").parse().expect("parse root Cargo.toml");
    let dependencies = manifest["workspace"]["dependencies"]
        .as_table()
        .expect("[workspace.dependencies]");
    let requirements: BTreeSet<String> = CXX_QT_CRATES
        .iter()
        .map(|name| workspace_requirement(dependencies, name))
        .collect();
    assert_eq!(
        requirements.len(),
        1,
        "(a) the CXX-Qt crates must require one version, got {requirements:?}"
    );

    let lockfile: toml::Table = read("Cargo.lock").parse().expect("parse Cargo.lock");
    let locked: BTreeSet<(String, String)> = lockfile["package"]
        .as_array()
        .expect("[[package]] in Cargo.lock")
        .iter()
        .filter_map(|package| {
            let name = package["name"].as_str()?;
            let version = package["version"].as_str()?;
            CXX_QT_CRATES
                .contains(&name)
                .then(|| (name.to_owned(), version.to_owned()))
        })
        .collect();
    let locked_names: BTreeSet<&str> = locked.iter().map(|(name, _)| name.as_str()).collect();
    let locked_versions: BTreeSet<&str> =
        locked.iter().map(|(_, version)| version.as_str()).collect();
    assert_eq!(
        locked_names,
        BTreeSet::from(CXX_QT_CRATES),
        "(b) Cargo.lock must contain every CXX-Qt crate"
    );
    assert_eq!(
        locked_versions.len(),
        1,
        "(b) Cargo.lock must resolve the CXX-Qt crates to one version, got {locked:?}"
    );
}

// ---------------------------------------------------------------------------
// M6-S33: Generated #[proxy] and off-UI-thread daemon calls
// ---------------------------------------------------------------------------

const TEXTUAL_CALLS: [&str; 10] = [
    ".call(\"",
    ".call::<",
    ".call_noreply(",
    ".call_with_flags(",
    "call_method(",
    "call_method_raw(",
    "method_call(",
    "Proxy::new(",
    "Proxy::new_owned(",
    "Proxy::builder(",
];

fn compact(source: &str) -> String {
    source
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<String>()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn contains_call(source: &str, pattern: &str) -> bool {
    source.match_indices(pattern).any(|(at, _)| {
        !pattern.starts_with(|c: char| c.is_alphanumeric())
            || !source[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

/// AC-M6-33-2 (b): the GUI calls the daemon through the generated `#[proxy]`; (a) one connection.
#[test]
fn ac_m6_33_2b_daemon_calls_go_through_generated_proxy() {
    let root = workspace_root();
    let mut files = files_with_ext(&root.join("gui/src"), "rs");
    files.extend(files_with_ext(&root.join("daemon/src/dbus_api"), "rs"));
    let mut offenders = Vec::new();
    for file in &files {
        if file.file_name().is_some_and(|n| n == "tests.rs") {
            continue;
        }
        let source = compact(&fs::read_to_string(file).expect("read source"));
        for pattern in TEXTUAL_CALLS {
            if contains_call(&source, pattern) {
                offenders.push(format!(
                    "{}: {pattern}",
                    file.strip_prefix(&root).unwrap_or(file).display()
                ));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "(b) daemon calls by method name as text: {offenders:#?}"
    );

    let gui_files: Vec<&PathBuf> = files
        .iter()
        .filter(|f| f.starts_with(root.join("gui/src")))
        .collect();
    let session_opens: Vec<String> = gui_files
        .iter()
        .flat_map(|file| {
            let source = compact(&fs::read_to_string(file).expect("read source"));
            let count = source.matches("Connection::session(").count()
                + source.matches("KesticClient::connect(").count();
            std::iter::repeat_n(
                file.strip_prefix(&root)
                    .unwrap_or(file)
                    .display()
                    .to_string(),
                count,
            )
        })
        .collect();
    assert_eq!(
        session_opens,
        vec!["gui/src/daemon_client.rs".to_string()],
        "(a) the GUI opens its session-bus connection in one place"
    );

    let generated = files.iter().any(|file| {
        let source = compact(&fs::read_to_string(file).expect("read source"));
        source.contains("#[zbus::proxy(interface=\"net.daester.Kestic1\"")
    });
    let client = compact(&read("daemon/src/dbus_api/client.rs"));
    assert!(
        generated && client.contains("Kestic1Proxy"),
        "(b) the client is built on a `#[proxy]` trait for net.daester.Kestic1"
    );
}

const BLOCKING_DAEMON_CALLS: [&str; 5] = [
    "make_client(",
    "refresh_state_now(",
    "ensure_daemon_and_refresh(",
    "gui_connection(",
    "block_on(",
];

const DAEMON_MODULES: [&str; 3] = [
    "gui/src/daemon_client.rs",
    "gui/src/daemon_events.rs",
    "gui/src/backend/daemon_call.rs",
];

/// AC-M6-33-1 (a), source side: outside the daemon modules, no GUI code reaches the daemon
/// synchronously.
#[test]
fn ac_m6_33_1_gui_reaches_the_daemon_only_off_the_qt_thread() {
    let root = workspace_root();
    let files = files_with_ext(&root.join("gui/src"), "rs");
    let mut found = Vec::new();
    for file in &files {
        let rel = file
            .strip_prefix(&root)
            .unwrap_or(file)
            .display()
            .to_string();
        if DAEMON_MODULES.contains(&rel.as_str())
            || rel.ends_with("_tests.rs")
            || rel.ends_with("/tests.rs")
        {
            continue;
        }
        let source: String = fs::read_to_string(file)
            .expect("read source")
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .map(|l| format!("{l}\n"))
            .collect();
        let count: usize = BLOCKING_DAEMON_CALLS
            .iter()
            .map(|pattern| {
                source
                    .match_indices(pattern)
                    .filter(|(at, _)| {
                        !source[..*at]
                            .chars()
                            .next_back()
                            .is_some_and(|c| c.is_alphanumeric() || c == '_')
                    })
                    .count()
            })
            .sum();
        if count > 0 {
            found.push((rel, count));
        }
    }
    found.sort();
    assert_eq!(
        found,
        Vec::<(String, usize)>::new(),
        "(a) GUI code outside the daemon modules that reaches the daemon synchronously"
    );
}

// ---------------------------------------------------------------------------
// M6-S34: Single-source editor pages and qproperty coverage
// ---------------------------------------------------------------------------

fn has_word(text: &str, word: &str) -> bool {
    let is_ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(word).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let after = text[i + word.len()..].chars().next();
        !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
    })
}

fn read_in_qml(text: &str, name: &str) -> bool {
    let is_ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(name).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let rest = &text[i + name.len()..];
        let assigned = rest.trim_start().starts_with('=') && !rest.trim_start().starts_with("==");
        !before.is_some_and(is_ident) && !rest.starts_with(is_ident) && !assigned
    })
}

fn qml_functions(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.trim_start().strip_prefix("function "))
        .filter_map(|rest| rest.split('(').next())
        .map(|name| name.trim().to_string())
        .collect()
}

/// AC-M6-34-1 (b): the retention page leaves policy logic to `core`.
#[test]
fn ac_m6_34_1_retention_page_has_no_domain_logic() {
    let page = read("gui/src/backup/BackupRetentionPage.qml");
    let functions = qml_functions(&page);
    assert!(
        !functions.iter().any(|f| f == "parseDuration"),
        "(b) no parseDuration: {functions:?}"
    );
    assert!(
        !page.to_lowercase().contains("normaliz"),
        "(b) no normalisation in the retention page"
    );
    for gone in [
        "applyKeepCountField",
        "encodeKeepCount",
        "detectPresetFromFields",
    ] {
        assert!(!has_word(&page, gone), "(b) {gone} is still in the page");
    }
    for call in ["retentionFormJson", "retentionFormState"] {
        assert!(
            page.contains(&format!("GuiHelpers.{call}(")),
            "(b) the page calls {call}"
        );
    }
}

/// AC-M6-34-2 (b): schedule, exclude rules and maintenance call `core` through the GUI layer.
#[test]
fn ac_m6_34_2_editor_pages_have_no_domain_logic() {
    let pages = [
        (
            "gui/src/backup/BackupScheduleEditPage.qml",
            &[
                "isoWeekdayToKey",
                "parseIsoDateOrToday",
                "currentScheduleObj",
                "normalizedScheduleJson",
            ][..],
            &["scheduleFormJson", "scheduleFormState"][..],
        ),
        (
            "gui/src/backup/BackupExcludesEditPage.qml",
            &[
                "parseSizeLimit",
                "splitNonEmptyLines",
                "splitMarkers",
                "currentExcludesObj",
                "canonicalExcludes",
            ][..],
            &["excludeFormJson", "excludeFormState", "excludeLintFix"][..],
        ),
        (
            "gui/src/destination/DestinationMaintenancePage.qml",
            &[
                "buildEntryObj",
                "normalizeEntry",
                "normalizedSavedObj",
                "currentMaintObj",
                "formatPreviewSummary",
            ][..],
            &[
                "maintenanceFormJson",
                "maintenanceFormState",
                "maintenancePreviewText",
            ][..],
        ),
    ];
    for (path, gone, calls) in pages {
        let page = read(path);
        for name in gone {
            assert!(!has_word(&page, name), "(b) {path} still has {name}");
        }
        assert!(!page.contains(".exec("), "(b) {path} parses with a regex");
        let normalising: Vec<String> = qml_functions(&page)
            .into_iter()
            .filter(|f| f.to_lowercase().contains("normaliz"))
            .collect();
        assert!(
            normalising.is_empty(),
            "(b) {path} normalises: {normalising:?}"
        );
        for call in calls {
            let prefix = if *call == "scheduleFormJson" {
                "appBackend"
            } else {
                "GuiHelpers"
            };
            assert!(
                page.contains(&format!("{prefix}.{call}(")),
                "(b) {path} calls {call}"
            );
        }
    }
}

/// AC-M6-34-2 (c): editor pages that reload from the daemon refresh the saved value they compare
/// against inside `reloadFromDaemon()`.
#[test]
fn ac_m6_34_2_editor_pages_reload_their_saved_value() {
    for (path, assignment) in [
        (
            "gui/src/backup/BackupExcludesEditPage.qml",
            "savedExcludesJson = initialData.excludesJson;",
        ),
        (
            "gui/src/backup/BackupRetentionPage.qml",
            "savedPolicyJson = initialData.retentionJson;",
        ),
        (
            "gui/src/backup/BackupScheduleEditPage.qml",
            "savedScheduleJson = initialData.scheduleJson;",
        ),
    ] {
        let page = read(path);
        let body = extract_js_function_body(&page, "reloadFromDaemon");
        assert!(
            body.contains(assignment),
            "(c) {path}: reloadFromDaemon sets `{assignment}`"
        );
    }
}

/// Self-test for `extract_js_function_body`: nested blocks, comments, strings (including escapes),
/// template literals, and excluding assignments after the closing brace.
#[test]
fn js_function_body_extractor_handles_nesting_comments_and_literals() {
    let sample = r#"
    function reloadFromDaemon() {
        // unbalanced } and { in line comment
        /* unbalanced } { in block comment */
        const s1 = "escaped \" } quote and {";
        const s2 = 'single \' } quote';
        const s3 = `template } with { braces`;
        if (initialData) {
            loadFromSaved("{}");
            savedValue = initialData.value;
        } else {
            loadFromSaved("{}");
        }
    }
    function otherFn() {
        afterClosingBrace = true;
    }
"#;
    let body = extract_js_function_body(sample, "reloadFromDaemon");
    assert!(body.contains("savedValue = initialData.value;"));
    assert!(!body.contains("afterClosingBrace"));

    let rust_sample = "if cond { let _s: &'static str = \"x\"; }\nbuilder.qt_module(\"Test\");\nlet _c = '\\'';\n}";
    let rust_body = extract_brace_body(rust_sample, 8, false);
    assert!(
        !rust_body.contains(".qt_module(\"Test\")"),
        "Rust lifetime must not swallow closing brace: {rust_body}"
    );
}

/// AC-M6-34-3 (a): the GUI takes the interval range and default of «every n days» from `core`.
#[test]
fn ac_m6_34_3_interval_values_come_from_core() {
    let spelled: Vec<String> = files("gui/src", "rs")
        .into_iter()
        .filter(|(_, text)| text.contains("2..=365") || text.contains("365 days"))
        .map(|(path, _)| path)
        .collect();
    assert!(
        spelled.is_empty(),
        "(a) the GUI spells the range in {spelled:?}"
    );
    assert!(
        read("gui/src/backend/schedules.rs").contains("EVERY_N_DAYS_RANGE"),
        "(a) the field message takes the range from core"
    );
    let page = read("gui/src/backup/BackupScheduleEditPage.qml");
    assert!(
        page.contains("to: page.formState.interval_days_max"),
        "(a) the interval field ends where core's range ends"
    );
    assert!(
        !page.contains("to: 365"),
        "(a) the page spells the range end"
    );
    assert!(
        !page.contains("intervalDays: 3"),
        "(a) the page spells the default interval"
    );
}

/// AC-M6-34-4 (a): every property of `KesticApp` is read by QML, smoke tests, or GUI Rust code.
#[test]
fn ac_m6_34_4_every_qproperty_is_read() {
    let backend = read("gui/src/backend.rs");
    let properties: Vec<&str> = backend
        .lines()
        .filter_map(|l| l.trim().strip_prefix("#[qproperty("))
        .filter_map(|rest| rest.split(',').nth(1))
        .map(|name| name.trim().trim_end_matches(")]").trim())
        .collect();
    assert!(
        properties.len() > 50,
        "found the properties: {properties:?}"
    );
    let qml = files("gui/src", "qml");
    let cpp: Vec<(String, String)> = files("gui/src", "cpp")
        .into_iter()
        .chain(files("gui/src", "h"))
        .collect();
    let rust: Vec<(String, String)> = files("gui/src", "rs")
        .into_iter()
        .filter(|(path, _)| !path.ends_with("gui/src/backend.rs"))
        .collect();
    let unread: Vec<&str> = properties
        .iter()
        .copied()
        .filter(|name| {
            let in_qml = qml.iter().any(|(_, text)| read_in_qml(text, name));
            let in_cpp = cpp
                .iter()
                .any(|(_, text)| text.contains(&format!("\"{name}\"")));
            let in_rust = rust
                .iter()
                .any(|(_, text)| text.contains(&format!(".{name}()")));
            !(in_qml || in_cpp || in_rust)
        })
        .collect();
    assert!(
        unread.is_empty(),
        "(a) properties nothing reads: {unread:?}"
    );
}

/// AC-M6-34-6 (b): JobView cancel watcher uses no sleep loop; (a) shared progress tail and tray state.
#[test]
fn ac_m6_34_6_job_view_has_no_sleep_loop() {
    let job_view = read("daemon/src/job_view.rs");
    assert!(!job_view.contains("sleep"), "(b) JobView sleeps");
    assert!(
        job_view.contains("until_stopped("),
        "(b) the cancel watcher waits with StopSignal::until_stopped"
    );
    for runner in [
        "daemon/src/service/backup/runner.rs",
        "daemon/src/service/restore/runner.rs",
    ] {
        let text = read(runner);
        assert!(
            text.contains("publish_run_progress("),
            "(a) {runner} uses the shared progress tail"
        );
        assert!(
            !text.contains("emit_run_progress"),
            "(a) {runner} sends RunProgress itself"
        );
    }
    let by_hand: Vec<String> = files("daemon/src", "rs")
        .into_iter()
        .filter(|(path, text)| {
            !path.ends_with("service/state/summary.rs")
                && !path.ends_with("daemon/src/tray.rs")
                && text.contains(".set_full_state(")
        })
        .map(|(path, _)| path)
        .collect();
    assert!(
        by_hand.is_empty(),
        "(a) the tray state is pushed by hand in {by_hand:?}"
    );
}

/// AC-M7-511-2: daemon service modules and `core/src/run/errors.rs` never match translated summary
/// strings.
#[test]
fn ac_m7_511_2_no_translated_summary_matching() {
    for (path, src) in files("daemon/src/service", "rs") {
        assert!(
            !src.contains("matches_summary"),
            "{path} must not contain legacy matches_summary"
        );
        assert!(
            !src.contains("== Some(tr(&ErrorKind::AppendOnly"),
            "{path} must not match translated AppendOnly summary text"
        );
    }
    let core_errors = read("core/src/run/errors.rs");
    assert!(
        !core_errors.contains("matches_summary") && !core_errors.contains("tr("),
        "core/src/run/errors.rs must not contain matches_summary or tr("
    );
}

// ---------------------------------------------------------------------------
// M6-S36: Smoke input via Qt Test only & test-harness build gating
// ---------------------------------------------------------------------------

const SOURCE_EXTENSIONS: [&str; 7] = ["cpp", "cc", "cxx", "h", "hh", "hpp", "rs"];

fn gui_sources() -> Vec<(PathBuf, String)> {
    let root = workspace_root().join("gui/src");
    let mut out = Vec::new();
    for ext in SOURCE_EXTENSIONS {
        for path in files_with_ext(&root, ext) {
            let text = fs::read_to_string(&path).expect("read source");
            out.push((path, text));
        }
    }
    assert!(out.len() > 10, "precondition: the sources are found");
    out
}

fn without_line_comments(line: &str) -> String {
    let mut text = line.split("//").next().unwrap_or("").to_string();
    while let (Some(start), Some(end)) = (text.find("/*"), text.find("*/")) {
        if end < start {
            break;
        }
        text.replace_range(start..end + 2, " ");
    }
    text
}

fn included_path(line: &str) -> Option<String> {
    let line = without_line_comments(line);
    let trimmed = line.trim();
    let rest = if let Some(after_hash) = trimmed.strip_prefix('#') {
        after_hash.trim_start().strip_prefix("include")?
    } else {
        let mut found = None;
        for (at, _) in trimmed.match_indices("include") {
            let boundary = at == 0
                || !trimmed[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_');
            if !boundary {
                continue;
            }
            let after_include = trimmed[at + "include".len()..].trim_start();
            if let Some(after_bang) = after_include.strip_prefix('!')
                && let Some(after_paren) = after_bang.trim_start().strip_prefix('(')
            {
                found = Some(after_paren);
                break;
            }
        }
        found?
    };
    let rest = rest.trim();
    let open = rest.find(['<', '"'])?;
    let close = rest[open + 1..].find(['>', '"'])? + open + 1;
    Some(rest[open + 1..close].to_string())
}

fn input_bypass(line: &str) -> Option<&'static str> {
    for bypass in ["sendEvent", "postEvent", "sendSpontaneousEvent", "notify"] {
        for (at, _) in line.match_indices(bypass) {
            let boundary = at == 0
                || !line[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_');
            if !boundary {
                continue;
            }
            if line[at + bypass.len()..].trim_start().starts_with('(') {
                return Some(bypass);
            }
        }
    }
    None
}

fn is_private_include(line: &str) -> bool {
    included_path(line).is_some_and(|path| {
        path.contains("/private/")
            || path.contains("/qpa/")
            || path.starts_with("private/")
            || path.starts_with("qpa/")
            || path.ends_with("_p.h")
    })
}

fn file_name_str(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

#[test]
fn ac_m6_36_5_a_private_include_forms() {
    for (line, private) in [
        ("#include <QtGui/private/qguiapplication_p.h>", true),
        ("# include <QtGui/private/qguiapplication_p.h>", true),
        ("#  include <qguiapplication_p.h> // x", true),
        ("#include \"qwindow_p.h\" /* c */", true),
        ("#include <qpa/qwindowsysteminterface.h>", true),
        ("    include!(\"QtGui/private/qguiapplication_p.h\");", true),
        (
            "    include! (\"QtGui/private/qguiapplication_p.h\");",
            true,
        ),
        (
            "    include ! (\"QtGui/private/qguiapplication_p.h\");",
            true,
        ),
        ("#include <QQuickItem>", false),
        ("#include \"src/smoke/smoke_common.h\"", false),
        ("// #include <QtGui/private/x_p.h> was here", false),
    ] {
        assert_eq!(is_private_include(line), private, "{line}");
    }
    for (line, bypassed) in [
        ("QCoreApplication::sendEvent(w, &ev);", true),
        ("QCoreApplication::postEvent(w, ev);", true),
        ("QGuiApplication::sendSpontaneousEvent(w, &ev);", true),
        ("app->notify(w, &ev);", true),
        ("QCoreApplication::sendEvent (w, &ev);", true),
        ("notify_user();", false),
    ] {
        assert_eq!(input_bypass(line).is_some(), bypassed, "{line}");
    }
}

/// AC-M6-36-5 (a), (b): no private Qt symbol or header in the smoke sources; clicks, drags and
/// keys go through QTest.
#[test]
fn ac_m6_36_5_smoke_input_through_qtest_only() {
    let sources = gui_sources();
    for (path, text) in &sources {
        let smoke = file_name_str(path).starts_with("smoke");
        if smoke {
            for line in text.lines().map(without_line_comments) {
                if let Some(bypass) = input_bypass(&line) {
                    panic!(
                        "AC-M6-36-5 (b): {} sends input past QTest ({bypass}): {line}",
                        file_name_str(path)
                    );
                }
                for event in ["QKeyEvent", "QMouseEvent", "QWheelEvent"] {
                    assert!(
                        line.trim_start().starts_with("#include") || !line.contains(event),
                        "AC-M6-36-5 (b): {} builds a {event} itself: {line}",
                        file_name_str(path)
                    );
                }
            }
        }
        for banned in [
            "qt_handleMouseEvent",
            "qt_handleKeyEvent",
            "QWindowSystemInterface",
            "Q_GUI_EXPORT",
        ] {
            assert!(
                !text.contains(banned),
                "AC-M6-36-5 (a): {} names `{banned}`",
                file_name_str(path)
            );
        }
        for line in text.lines() {
            assert!(
                !is_private_include(line),
                "AC-M6-36-5 (a): {} includes a private Qt header: {line}",
                file_name_str(path)
            );
        }
    }
    let helper = sources
        .iter()
        .find(|(p, _)| file_name_str(p) == "smoke_helper.cpp")
        .map(|(_, t)| t.as_str())
        .expect("smoke_helper.cpp");
    for call in [
        "QTest::mouseMove(",
        "QTest::mousePress(",
        "QTest::mouseRelease(",
        "QTest::mouseClick(",
        "QTest::keyClick(",
        "QTest::sendKeyEvent(",
    ] {
        assert!(
            helper.contains(call),
            "AC-M6-36-5 (b): smoke_helper.cpp uses `{call}`"
        );
    }
}

/// AC-M6-36-6 (a): `gui/build.rs` adds Qt Test only for the `test-harness` feature.
#[test]
fn ac_m6_36_6_a_qt_test_only_in_the_test_harness_build() {
    let build = read("gui/build.rs");
    let masked = mask_comments(&build);
    let feature = masked
        .find("CARGO_FEATURE_TEST_HARNESS")
        .expect("precondition: build.rs has the test-harness branch");
    let open = masked[feature..]
        .find('{')
        .map(|rel| feature + rel)
        .expect("opening brace of test-harness branch");
    let branch_body = extract_brace_body(&masked, open, false);
    assert_eq!(
        masked.matches(".qt_module(\"Test\")").count(),
        1,
        "AC-M6-36-6 (a): the Test module is added once"
    );
    assert!(
        branch_body.contains(".qt_module(\"Test\")"),
        "AC-M6-36-6 (a): the Test module sits inside the test-harness branch"
    );
}
