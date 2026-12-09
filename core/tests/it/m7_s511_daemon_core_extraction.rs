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

/// AC-M7-511-1: `core/src/destination/update.rs` exists with the pure edit and password-change
/// functions, `core/src/destination.rs` stays a thin area root (`<= 100` lines), and daemon callers
/// delegate without duplicating domain logic.
#[test]
fn ac_m7_511_1_destination_update_extracted() {
    let root = workspace_root();
    let update_src = read("core/src/destination/update.rs");
    for sym in [
        "pub fn resolve_edit_credentials",
        "pub fn apply_destination_edit",
        "pub fn decide_unchanged_connection",
        "pub fn other_repository_detail",
        "pub fn validate_update_password",
        "pub fn validate_password_change",
        "pub fn apply_password_change",
        "pub fn update_edits_connection",
    ] {
        assert!(
            update_src.contains(sym),
            "core/src/destination/update.rs must define `{sym}`"
        );
    }
    let lines = line_count("core/src/destination.rs");
    assert!(
        lines <= 100,
        "core/src/destination.rs has {lines} lines (expected <= 100)"
    );
    let daemon_update = read("daemon/src/service/destination/update.rs");
    assert!(
        daemon_update.contains("kestic_core::destination::update")
            && daemon_update.contains("apply_destination_edit"),
        "daemon destination/update.rs must delegate to kestic_core::destination::update"
    );
    let daemon_dest = read("daemon/src/service/destination.rs");
    assert!(
        daemon_dest.contains("validate_password_change")
            && daemon_dest.contains("apply_password_change"),
        "daemon destination.rs must delegate password changes to kestic_core::destination::update"
    );
    assert!(
        !root
            .join("daemon/src/service/destination/update.rs")
            .is_dir(),
        "daemon destination/update.rs remains a file"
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
    let daemon_backup = read("daemon/src/service/backup.rs");
    assert!(
        !daemon_backup.contains("classify_exit_for"),
        "daemon/src/service/backup.rs must delegate run detail classification to kestic_core::run::errors"
    );
}

/// AC-M7-511-3: `core/src/destination/connect.rs` exists with the pure connect/add/offer rules
/// and `daemon/src/service/destination/connect.rs` + `daemon/src/service/destination.rs` delegate
/// without duplicating those rules.
#[test]
fn ac_m7_511_3_destination_connect_extracted() {
    let core_connect = read("core/src/destination/connect.rs");
    for sym in [
        "pub fn classify_key_list",
        "pub fn decide_connect_strategy",
        "pub fn validate_new_destination_password",
        "pub fn missing_login",
        "pub fn validate_old_daily_key_offer",
        "pub fn manual_maintenance_when_shared",
    ] {
        assert!(
            core_connect.contains(sym),
            "core/src/destination/connect.rs must define `{sym}`"
        );
    }
    let daemon_connect = read("daemon/src/service/destination/connect.rs");
    assert!(
        daemon_connect.contains("kestic_core::destination::connect")
            && daemon_connect.contains("validate_old_daily_key_offer")
            && !daemon_connect.contains("offer.old_daily_key.id !="),
        "daemon destination/connect.rs must delegate offer validation to core without duplication"
    );
    let daemon_dest = read("daemon/src/service/destination.rs");
    assert!(
        daemon_dest.contains("kestic_core::destination::connect")
            && !daemon_dest.contains("fn missing_login("),
        "daemon destination.rs must delegate login/password/shared checks to kestic_core::destination::connect"
    );
}

/// AC-M7-511-4: recovery-kit replacement and applicability rules live in `core/src/keys/recovery_kit.rs`
/// and are used by `daemon/src/service/recovery_kit.rs`.
#[test]
fn ac_m7_511_4_recovery_kit_rules_extracted() {
    let core_kit = read("core/src/keys/recovery_kit.rs");
    for sym in [
        "KeyOwner",
        "pub fn kit_still_applies",
        "pub fn refuse_unseen_kit",
        "pub fn kit_to_replace",
    ] {
        assert!(
            core_kit.contains(sym),
            "core/src/keys/recovery_kit.rs must define or use `{sym}`"
        );
    }
    assert!(
        !core_kit.contains("fn split_user_host("),
        "core/src/keys/recovery_kit.rs must use KeyOwner instead of split_user_host"
    );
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
        summary.contains("kestic_core::status")
            && !summary.contains("fn collect_overall_counts(")
            && !summary.contains("fn select_worst_overall_kind("),
        "daemon state/summary.rs must delegate status aggregation to kestic_core::status without local loops"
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
