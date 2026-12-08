// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Structural and DDD parity checks for #511 (#470 Part 2):
//! - Daemon domain modules extracted into `kestic-core`
//! - Legacy translated summary string matching removed in favor of structured `ErrorKind`
//! - `DaemonCore` decomposed into cohesive sub-structs (`DestinationClaims`, `StateCaches`,
//!   `ProbeCache`, `EphemeralWorkflows`)

use kestic_test_support::workspace::workspace_root;
use std::fs;
use std::path::Path;

fn read(rel: &str) -> String {
    fs::read_to_string(workspace_root().join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

fn line_count(rel: &str) -> usize {
    read(rel).lines().count()
}

fn collect_rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display())) {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// AC-M7-511-1: `core/src/destination/update.rs` exists and `core/src/destination.rs` stays a
/// thin area root (`<= 100` lines).
#[test]
fn ac_m7_511_1_destination_update_extracted() {
    let root = workspace_root();
    assert!(
        root.join("core/src/destination/update.rs").is_file(),
        "core/src/destination/update.rs must exist"
    );
    let lines = line_count("core/src/destination.rs");
    assert!(
        lines <= 100,
        "core/src/destination.rs has {lines} lines (expected <= 100)"
    );
    let daemon_update = read("daemon/src/service/destination/update.rs");
    assert!(
        daemon_update.contains("kestic_core::destination::update"),
        "daemon destination/update.rs must delegate to kestic_core::destination::update"
    );
}

/// AC-M7-511-2: `core/src/run/errors.rs` exists, `daemon/src/service/run/errors.rs` is removed,
/// `core/src/run.rs` stays thin (`<= 100` lines), and `daemon/src/service/` contains no
/// localized summary string matching (`matches_summary` / `AppendOnly` summary matching).
#[test]
fn ac_m7_511_2_run_errors_extracted_and_no_summary_matching() {
    let root = workspace_root();
    assert!(
        root.join("core/src/run/errors.rs").is_file(),
        "core/src/run/errors.rs must exist"
    );
    assert!(
        !root.join("daemon/src/service/run/errors.rs").exists(),
        "daemon/src/service/run/errors.rs must be removed"
    );
    let lines = line_count("core/src/run.rs");
    assert!(
        lines <= 100,
        "core/src/run.rs has {lines} lines (expected <= 100)"
    );

    let mut files = Vec::new();
    collect_rs_files(&root.join("daemon/src/service"), &mut files);
    for file in files {
        let src = fs::read_to_string(&file).expect("read daemon service file");
        assert!(
            !src.contains("matches_summary"),
            "{} must not contain legacy matches_summary",
            file.display()
        );
        assert!(
            !src.contains("== Some(tr(&ErrorKind::AppendOnly"),
            "{} must not match translated AppendOnly summary text",
            file.display()
        );
    }
    let core_errors = read("core/src/run/errors.rs");
    assert!(
        !core_errors.contains("matches_summary") && !core_errors.contains("tr("),
        "core/src/run/errors.rs must not contain matches_summary or tr("
    );
}

/// AC-M7-511-3: `core/src/destination/connect.rs` exists and `daemon/src/service/destination/connect.rs`
/// delegates key-role and connect decision logic to `kestic_core::destination::connect`.
#[test]
fn ac_m7_511_3_destination_connect_extracted() {
    let root = workspace_root();
    assert!(
        root.join("core/src/destination/connect.rs").is_file(),
        "core/src/destination/connect.rs must exist"
    );
    let daemon_connect = read("daemon/src/service/destination/connect.rs");
    assert!(
        daemon_connect.contains("kestic_core::destination::connect"),
        "daemon connect.rs must delegate to kestic_core::destination::connect"
    );
}

/// AC-M7-511-4: recovery-kit replacement and applicability rules live in `core/src/keys/recovery_kit.rs`
/// and are used by `daemon/src/service/recovery_kit.rs`.
#[test]
fn ac_m7_511_4_recovery_kit_rules_extracted() {
    let core_kit = read("core/src/keys/recovery_kit.rs");
    for sym in [
        "pub fn split_user_host",
        "pub fn kit_still_applies",
        "pub fn refuse_unseen_kit",
        "pub fn kit_to_replace",
    ] {
        assert!(
            core_kit.contains(sym),
            "core/src/keys/recovery_kit.rs must define `{sym}`"
        );
    }
    let daemon_kit = read("daemon/src/service/recovery_kit.rs");
    assert!(
        daemon_kit.contains("kestic_core::keys::recovery_kit::")
            || daemon_kit.contains("recovery_kit::{"),
        "daemon recovery_kit.rs must import and delegate to core::keys::recovery_kit rules"
    );
    assert!(
        !daemon_kit.contains("fn kit_still_applies(")
            && !daemon_kit.contains("fn split_user_host(")
            && !daemon_kit.contains("fn refuse_unseen_kit("),
        "daemon recovery_kit.rs must not duplicate extracted core helpers"
    );
}

/// AC-M7-511-5: overall status and pending-reason aggregation live in `core/src/status.rs` and
/// `daemon/src/service/state/summary.rs` delegates to `kestic_core::status`.
#[test]
fn ac_m7_511_5_status_aggregation_extracted() {
    let root = workspace_root();
    assert!(
        root.join("core/src/status.rs").is_file(),
        "core/src/status.rs must exist"
    );
    let summary = read("daemon/src/service/state/summary.rs");
    assert!(
        summary.contains("kestic_core::status"),
        "daemon state/summary.rs must delegate to kestic_core::status"
    );
}

/// AC-M7-511-6: restore preview validity / target overlap live in `core/src/restore/target.rs`
/// and adoption known-ID deduplication lives in `core/src/adopt.rs`.
#[test]
fn ac_m7_511_6_restore_and_adopt_rules_extracted() {
    let target = read("core/src/restore/target.rs");
    for sym in [
        "pub fn preview_matches",
        "pub fn evaluate_preview_for_restore",
        "pub fn any_target_overlaps",
    ] {
        assert!(
            target.contains(sym),
            "core/src/restore/target.rs must define `{sym}`"
        );
    }
    let adopt = read("core/src/adopt.rs");
    assert!(
        adopt.contains("pub fn find_known_backup_id"),
        "core/src/adopt.rs must define `pub fn find_known_backup_id`"
    );
    let daemon_adopt = read("daemon/src/service/adopt.rs");
    assert!(
        daemon_adopt.contains("find_known_backup_id"),
        "daemon adopt.rs must delegate to find_known_backup_id"
    );
}

/// AC-M7-511-7: `DaemonCore` (`daemon/src/service/state.rs`) decomposes its state into
/// `DestinationClaims`, `StateCaches`, `ProbeCache`, and `EphemeralWorkflows`.
#[test]
fn ac_m7_511_7_daemon_core_decomposed() {
    let root = workspace_root();
    for rel in [
        "daemon/src/service/state/claims.rs",
        "daemon/src/service/state/cache.rs",
        "daemon/src/service/state/ephemeral.rs",
    ] {
        assert!(root.join(rel).is_file(), "expected {rel}");
    }
    let state_rs = read("daemon/src/service/state.rs");
    let struct_block = state_rs
        .split("pub struct DaemonCore {")
        .nth(1)
        .and_then(|rest| rest.split("\n}").next())
        .expect("DaemonCore struct definition");
    for field in [
        "caches: StateCaches",
        "probes: ProbeCache",
        "claims: DestinationClaims",
        "ephemeral: EphemeralWorkflows",
    ] {
        assert!(
            struct_block.contains(field),
            "DaemonCore must contain `{field}`"
        );
    }
    for removed_field in [
        "active_runs:",
        "claiming_destinations:",
        "backup_state_cache:",
        "old_daily_key_offers:",
    ] {
        assert!(
            !struct_block.contains(removed_field),
            "DaemonCore must not directly hold `{removed_field}`"
        );
    }
}
