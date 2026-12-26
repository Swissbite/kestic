// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Domain model invariants and input/state separation tests for #503 (Part 1):
//! - AC-M7-503-1: cohesive `Option<RecoveryKitState>` on `Destination` + TOML backwards compatibility
//! - AC-M7-503-2: `DestinationInput` / `BackupInput` separation from daemon-owned fields
//! - AC-M7-503-3: `Run` state-transition methods and kind-coupled payloads + SQLite/JSON compatibility
//! - AC-M7-503-4: unified `Destination` validation and `AppConfig` duplicate-destination mutation guards

use kestic_core::clock::FakeClock;
use kestic_core::config::{AppConfig, ConfigError, parse_config_str, save_config};
use kestic_core::destination::local::canonicalize_local_path;
use kestic_core::destination::update::apply_destination_edit;
use kestic_core::migrations::{history_migrations, run_migrations};
use kestic_core::model::{
    ActiveRecoveryKit, Backup, BackupId, BackupInput, Destination, DestinationId, DestinationInput,
    DestinationKind, DestinationSecretRefs, KeyId, KeyOwner, MaintenanceEntrySchedule,
    MaintenanceSchedule, MaintenanceStats, ModelError, PendingKeyRemoval, PendingReason,
    RecoveryKitState, RestoreStats, Run, RunId, RunStats, RunStatus, Source,
};
use kestic_core::run::history::RunHistory;
use kestic_i18n::codes::{ErrorKind, InterruptionReason};
use kestic_test_support::workspace::workspace_root;
use std::fs;
use std::os::unix::fs::symlink;
use tempfile::TempDir;
use time::macros::datetime;

fn hex64(ch: char) -> String {
    std::iter::repeat_n(ch, 64).collect()
}

fn read(rel: &str) -> String {
    fs::read_to_string(workspace_root().join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

fn read_model_sources() -> String {
    let root = workspace_root();
    let mut model_files = vec![root.join("core/src/model.rs")];
    for entry in fs::read_dir(root.join("core/src/model")).expect("read core/src/model") {
        let path = entry.expect("entry").path();
        if path.extension().is_some_and(|ext| ext == "rs")
            && path.file_name().and_then(|n| n.to_str()) != Some("tests.rs")
        {
            model_files.push(path);
        }
    }
    assert!(
        model_files.len() >= 5,
        "expected model.rs plus >= 4 submodules, got {}",
        model_files.len()
    );
    model_files
        .iter()
        .map(|p| fs::read_to_string(p).expect("read model source"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// AC-M7-503-1 (a), (b): `Destination` stores recovery kit state cohesively as
/// `Option<RecoveryKitState>` and preserves full TOML backwards-compatibility with flat
/// `recovery_kit_*` keys (including pending-only state).
#[test]
fn ac_m7_503_1_recovery_kit_state_toml_compat() {
    let model_src = read_model_sources();
    assert!(
        model_src.contains("pub recovery_kit: Option<RecoveryKitState>"),
        "(a) Destination must store cohesive `recovery_kit: Option<RecoveryKitState>`"
    );
    for loose in [
        "pub recovery_kit_key_id:",
        "pub recovery_kit_created:",
        "pub recovery_kit_user_host:",
        "pub recovery_kit_pending_removal:",
    ] {
        assert!(
            !model_src.contains(loose),
            "(a) Destination must not expose loose field `{loose}`"
        );
    }

    let active_hex = hex64('a');
    let pending_hex = hex64('c');
    let legacy_toml = format!(
        r#"
config_version = 4

[[destinations]]
id = "destaaaa"
name = "NAS"
recovery_kit_key_id = "{active_hex}"
recovery_kit_created = "2026-12-01 10:00:00"
recovery_kit_user_host = "alice@laptop"

[destinations.kind]
kind = "local"
path = "/srv/repo"

[destinations.secrets]
repo_password_ref = "kestic:dest:destaaaa:repo"

[destinations.recovery_kit_pending_removal]
key_id = "{pending_hex}"
user_host = "alice@laptop"
created = "2026-11-01 09:00:00"
"#
    );
    let parsed = parse_config_str(&legacy_toml).expect("(b) legacy flat recovery_kit TOML loads");
    let dest = parsed
        .destination(&DestinationId::parse("destaaaa").expect("id"))
        .expect("dest");
    let kit = dest
        .recovery_kit
        .as_ref()
        .expect("(b) cohesive recovery_kit populated");
    assert_eq!(
        kit.active,
        Some(ActiveRecoveryKit {
            key_id: KeyId::parse(&active_hex).expect("active key id"),
            created: Some("2026-12-01 10:00:00".to_string()),
            owner: Some(KeyOwner::parse("alice@laptop").expect("owner")),
        }),
        "(b) active kit fields preserved"
    );
    assert_eq!(
        kit.pending_removal,
        Some(PendingKeyRemoval {
            key_id: KeyId::parse(&pending_hex).expect("pending key id"),
            owner: KeyOwner::parse("alice@laptop").expect("owner"),
            created: "2026-11-01 09:00:00".to_string(),
        }),
        "(b) pending removal preserved"
    );

    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("config.toml");
    save_config(&path, &parsed).expect("(b) save config");
    let written = fs::read_to_string(&path).expect("read saved config");
    assert!(
        written.contains(&format!("recovery_kit_key_id = \"{active_hex}\""))
            && written.contains("recovery_kit_created = \"2026-12-01 10:00:00\"")
            && written.contains("recovery_kit_user_host = \"alice@laptop\"")
            && written.contains("[destinations.recovery_kit_pending_removal]"),
        "(b) saved TOML keeps flat backwards-compatible keys:\n{written}"
    );
    assert_eq!(
        parse_config_str(&written).expect("(b) reparsed saved TOML"),
        parsed,
        "(b) TOML round-trip equality"
    );

    let pending_only_hex = hex64('e');
    let pending_only_toml = format!(
        r#"
config_version = 4

[[destinations]]
id = "destbbbb"
name = "USB"

[destinations.kind]
kind = "local"
path = "/mnt/usb"

[destinations.secrets]
repo_password_ref = "kestic:dest:destbbbb:repo"

[destinations.recovery_kit_pending_removal]
key_id = "{pending_only_hex}"
user_host = "bob@host"
created = "2026-12-02 11:00:00"
"#
    );
    let parsed_pending = parse_config_str(&pending_only_toml).expect("(b) pending-only TOML loads");
    let usb = parsed_pending
        .destination(&DestinationId::parse("destbbbb").expect("id"))
        .expect("usb");
    assert!(
        !usb.has_recovery_kit(),
        "(b) pending-only does not count as active kit"
    );
    assert_eq!(
        usb.pending_kit_removal().map(|p| p.key_id.as_str()),
        Some(pending_only_hex.as_str()),
        "(b) pending-only removal preserved"
    );

    // (b) D-Bus JSON wire format preserves all four flat `recovery_kit_*` keys and round-trips.
    let json_val = serde_json::to_value(dest).expect("(b) serialize Destination to JSON");
    assert_eq!(
        json_val["recovery_kit_key_id"],
        serde_json::json!(active_hex),
        "(b) JSON exposes flat recovery_kit_key_id"
    );
    assert_eq!(
        json_val["recovery_kit_created"],
        serde_json::json!("2026-12-01 10:00:00"),
        "(b) JSON exposes flat recovery_kit_created"
    );
    assert_eq!(
        json_val["recovery_kit_user_host"],
        serde_json::json!("alice@laptop"),
        "(b) JSON exposes flat recovery_kit_user_host"
    );
    assert_eq!(
        json_val["recovery_kit_pending_removal"]["key_id"],
        serde_json::json!(pending_hex),
        "(b) JSON exposes flat recovery_kit_pending_removal"
    );
    let from_json: Destination =
        serde_json::from_value(json_val).expect("(b) deserialize flat JSON into Destination");
    assert_eq!(&from_json, dest, "(b) JSON round-trip equality");
}

/// AC-M7-503-1 (c): TOML/JSON deserialization and `Destination::validate()` reject inconsistent
/// `RecoveryKitState` invariants (orphaned metadata, empty state, blank IDs, duplicate active and
/// pending key IDs).
#[test]
fn ac_m7_503_1_recovery_kit_state_rejects_invalid_states() {
    for (label, extra_line) in [
        (
            "orphaned recovery_kit_created",
            "recovery_kit_created = \"2026-12-01 10:00:00\"",
        ),
        (
            "orphaned recovery_kit_user_host",
            "recovery_kit_user_host = \"alice@laptop\"",
        ),
        ("empty recovery_kit_key_id", "recovery_kit_key_id = \"\""),
        ("blank recovery_kit_key_id", "recovery_kit_key_id = \"   \""),
    ] {
        let bad_toml = format!(
            "config_version = 4\n\n\
             [[destinations]]\n\
             id = \"destcccc\"\n\
             name = \"Invalid\"\n\
             {extra_line}\n\n\
             [destinations.kind]\n\
             kind = \"local\"\n\
             path = \"/srv/invalid\"\n\n\
             [destinations.secrets]\n\
             repo_password_ref = \"kestic:dest:destcccc:repo\"\n"
        );
        assert!(
            parse_config_str(&bad_toml).is_err(),
            "(c) TOML load must reject {label}"
        );
    }

    for (label, bad_json) in [
        (
            "empty recovery_kit_key_id with metadata",
            serde_json::json!({
                "id": "destcccc",
                "name": "EmptyKeyId",
                "kind": { "kind": "local", "path": "/srv/check" },
                "secrets": { "repo_password_ref": "kestic:dest:destcccc:repo" },
                "recovery_kit_key_id": "",
                "recovery_kit_created": "2026-12-01 10:00:00",
                "recovery_kit_user_host": "alice@laptop"
            }),
        ),
        (
            "blank recovery_kit_key_id",
            serde_json::json!({
                "id": "destcccc",
                "name": "BlankKeyId",
                "kind": { "kind": "local", "path": "/srv/check" },
                "secrets": { "repo_password_ref": "kestic:dest:destcccc:repo" },
                "recovery_kit_key_id": "   "
            }),
        ),
        (
            "orphaned recovery_kit_user_host",
            serde_json::json!({
                "id": "destcccc",
                "name": "OrphanUserHost",
                "kind": { "kind": "local", "path": "/srv/check" },
                "secrets": { "repo_password_ref": "kestic:dest:destcccc:repo" },
                "recovery_kit_user_host": "alice@laptop"
            }),
        ),
        (
            "blank pending_removal key_id",
            serde_json::json!({
                "id": "destcccc",
                "name": "BlankPending",
                "kind": { "kind": "local", "path": "/srv/check" },
                "secrets": { "repo_password_ref": "kestic:dest:destcccc:repo" },
                "recovery_kit_pending_removal": {
                    "key_id": " ",
                    "user_host": "u@h",
                    "created": "2026-12-01"
                }
            }),
        ),
        (
            "identical active and pending key_id",
            serde_json::json!({
                "id": "destcccc",
                "name": "SameKeyId",
                "kind": { "kind": "local", "path": "/srv/check" },
                "secrets": { "repo_password_ref": "kestic:dest:destcccc:repo" },
                "recovery_kit_key_id": hex64('9'),
                "recovery_kit_pending_removal": {
                    "key_id": hex64('9'),
                    "user_host": "u@h",
                    "created": "2026-12-01"
                }
            }),
        ),
    ] {
        assert!(
            serde_json::from_value::<Destination>(bad_json).is_err(),
            "(c) JSON load must reject {label}"
        );
    }

    let mut invalid = Destination::new(
        "Check",
        DestinationKind::Local {
            path: "/srv/check".into(),
        },
    )
    .expect("valid dest");

    invalid.recovery_kit = Some(RecoveryKitState {
        active: None,
        pending_removal: None,
    });
    assert!(
        matches!(invalid.validate(), Err(ModelError::InvalidDestination(_))),
        "(c) empty RecoveryKitState must fail validate()"
    );

    assert!(
        KeyId::parse("   ").is_err(),
        "(c) blank active key_id cannot even be constructed"
    );

    let same_key = KeyId::parse(hex64('9')).expect("valid key id");
    let owner = KeyOwner::parse("u@h").expect("valid owner");
    invalid.recovery_kit = Some(RecoveryKitState {
        active: Some(ActiveRecoveryKit {
            key_id: same_key.clone(),
            created: Some("2026-12-01".to_string()),
            owner: Some(owner.clone()),
        }),
        pending_removal: Some(PendingKeyRemoval {
            key_id: same_key,
            owner,
            created: "2026-12-01".to_string(),
        }),
    });
    assert!(
        matches!(invalid.validate(), Err(ModelError::InvalidDestination(_))),
        "(c) identical active and pending_removal key_id must fail validate()"
    );

    assert!(
        KeyId::parse(" ").is_err(),
        "(c) blank pending_removal key_id cannot even be constructed"
    );
}

/// AC-M7-503-2 (a), (b), (c): client input types (`DestinationInput`, `BackupInput`) omit all
/// server-owned fields, ignore forged server fields on JSON deserialization, derive canonical
/// `secrets` on add & edit, and daemon write paths deserialize input DTOs rather than full
/// entities.
#[test]
fn ac_m7_503_2_input_state_separation() {
    // (a) Daemon write/test handlers deserialize `DestinationInput` / `BackupInput` (never full
    // `Destination` / `Backup` entities).
    for (rel, expected, forbidden_patterns) in [
        (
            "daemon/src/service/destination.rs",
            "DestinationInput",
            [
                "serde_json::from_str::<Destination>",
                ": Destination = serde_json::from_str",
            ],
        ),
        (
            "daemon/src/service/destination/connect.rs",
            "DestinationInput",
            [
                "serde_json::from_str::<Destination>",
                ": Destination = serde_json::from_str",
            ],
        ),
        (
            "daemon/src/service/destination/update.rs",
            "DestinationInput",
            [
                "serde_json::from_str::<Destination>",
                ": Destination = serde_json::from_str",
            ],
        ),
        (
            "daemon/src/service/backup.rs",
            "BackupInput",
            [
                "serde_json::from_str::<Backup>",
                ": Backup = serde_json::from_str",
            ],
        ),
    ] {
        let src = read(rel);
        assert!(
            src.contains(expected),
            "(a) {rel} must deserialize `{expected}`"
        );
        for forbidden in forbidden_patterns {
            assert!(
                !src.contains(forbidden),
                "(a) {rel} must not deserialize full entity via `{forbidden}`"
            );
        }
    }

    // (b), (c) Forged full `Destination` JSON deserializes cleanly as `DestinationInput` and drops
    // all server-owned fields.
    let forged_dest_json = r#"{
        "id": "destaaaa",
        "name": "Forged",
        "kind": { "kind": "local", "path": "/srv/forged" },
        "secrets": { "repo_password_ref": "evil:ref" },
        "recovery_kit_key_id": "forgedkit",
        "recovery_kit_created": "2026-12-01",
        "recovery_kit_user_host": "evil@host",
        "read_only": true,
        "password_via_env": true,
        "maintenance": {
            "prune": { "kind": "manual_only" },
            "check": { "kind": "manual_only" }
        }
    }"#;
    let dest_input: DestinationInput =
        serde_json::from_str(forged_dest_json).expect("(c) full Destination JSON wire-compatible");
    let created = dest_input
        .into_new_destination()
        .expect("(b) valid new destination");
    assert!(!created.read_only, "(b) forged read_only ignored");
    assert!(
        !created.password_via_env,
        "(b) forged password_via_env ignored"
    );
    assert_eq!(
        created.recovery_kit, None,
        "(b) forged recovery_kit ignored"
    );
    assert_eq!(
        created.maintenance,
        MaintenanceSchedule::default(),
        "(b) forged maintenance ignored"
    );
    assert_eq!(
        created.secrets,
        DestinationSecretRefs::for_destination(&created.id, &created.kind),
        "(b) canonical secrets derived"
    );

    // (b) `apply_to_existing` and `apply_destination_edit` preserve server-owned state AND
    // recompute canonical `secrets` when `kind` changes (e.g., REST without username -> with username).
    let mut existing = Destination::with_id(
        DestinationId::parse("destaaaa").expect("id"),
        "Original",
        DestinationKind::Rest {
            url: "https://nas.example.org/repo".to_string(),
            username: None,
        },
    )
    .expect("existing");
    existing.read_only = true;
    existing.password_via_env = true;
    existing.recovery_kit = Some(RecoveryKitState::active(
        KeyId::parse(hex64('7')).expect("valid key id"),
        Some("2026-12-01".to_string()),
        Some(KeyOwner::parse("u@h").expect("valid owner")),
    ));
    existing.maintenance.prune = MaintenanceEntrySchedule::ManualOnly;

    let edit_input = DestinationInput::with_id(
        existing.id.clone(),
        "Renamed",
        DestinationKind::Rest {
            url: "https://nas.example.org/repo".to_string(),
            username: Some("alice".to_string()),
        },
    );
    let edited = edit_input
        .apply_to_existing(&existing, false)
        .expect("(b) apply_to_existing");
    assert!(edited.read_only, "(b) read_only preserved");
    assert!(edited.password_via_env, "(b) password_via_env preserved");
    assert_eq!(
        edited.recovery_kit, existing.recovery_kit,
        "(b) recovery_kit preserved"
    );
    assert_eq!(
        edited.maintenance, existing.maintenance,
        "(b) maintenance preserved"
    );
    assert_eq!(
        edited.secrets,
        DestinationSecretRefs::for_destination(&existing.id, &edited.kind),
        "(b) secrets recomputed for updated kind (rest_password_ref present)"
    );
    assert!(
        edited.secrets.rest_password_ref.is_some(),
        "(b) rest_password_ref derived for REST with username"
    );

    // `apply_destination_edit` also derives canonical secrets even if `updated.secrets` was stale.
    let mut stale_updated = edited;
    stale_updated.secrets.repo_password_ref = "forged:ref".to_string();
    stale_updated.secrets.rest_password_ref = None;
    apply_destination_edit(&existing, &mut stale_updated, false);
    assert_eq!(
        stale_updated.secrets,
        DestinationSecretRefs::for_destination(&existing.id, &stale_updated.kind),
        "(b) apply_destination_edit recomputes canonical secrets"
    );
}

/// AC-M7-503-2 (b), (c): `BackupInput` accepts full wire-compatible `Backup` JSON while ignoring
/// forged `adopted_from` on creation and preserving existing `adopted_from` on update.
#[test]
fn ac_m7_503_2_backup_input_separation() {
    let dest_id = DestinationId::parse("destaaaa").expect("id");
    let adopted_origin = BackupId::parse("origin22").expect("id");
    let mut existing_backup =
        Backup::new("Docs", Source::folder("/home/alice/Docs"), dest_id).expect("backup");
    existing_backup.adopted_from = Some(adopted_origin.clone());

    let mut forged_backup_json =
        serde_json::to_value(&existing_backup).expect("serialize full backup");
    forged_backup_json["adopted_from"] = serde_json::json!("forged77");
    forged_backup_json["name"] = serde_json::json!("Docs Updated");
    let backup_input: BackupInput =
        serde_json::from_value(forged_backup_json).expect("(c) full Backup JSON wire-compatible");

    let new_backup = backup_input
        .clone()
        .into_new_backup()
        .expect("(b) into_new_backup");
    assert_eq!(
        new_backup.adopted_from, None,
        "(b) AddBackup input never carries forged adopted_from"
    );

    let updated_backup = backup_input
        .apply_to_existing(&existing_backup)
        .expect("(b) apply_to_existing");
    assert_eq!(
        updated_backup.adopted_from,
        Some(adopted_origin),
        "(b) UpdateBackup preserves existing adopted_from despite forged JSON"
    );
    assert_eq!(updated_backup.name, "Docs Updated");
}

/// AC-M7-503-3 (a), (c): `Run` couples kind-specific payloads to `RunKind` and SQLite round-trip
/// preserves valid runs cleanly.
#[test]
fn ac_m7_503_3_run_kind_payload_invariants_and_sqlite_roundtrip() {
    let clock = FakeClock::new(datetime!(2026-12-01 10:00 UTC));
    let dest_id = DestinationId::parse("destaaaa").expect("id");
    let backup =
        Backup::new("Docs", Source::folder("/home/alice/Docs"), dest_id.clone()).expect("backup");

    // (a) Kind-specific payloads succeed only for matching RunKind and fail for mismatched kinds.
    let mut b_run = Run::new_backup(&clock, &backup).expect("backup run");
    assert!(
        b_run
            .set_maintenance_stats(MaintenanceStats::default())
            .is_err(),
        "(a) Backup run rejects MaintenanceStats"
    );
    assert!(
        b_run.set_restore_stats(RestoreStats::default()).is_err(),
        "(a) Backup run rejects RestoreStats"
    );
    assert!(
        b_run.attach_restore_backup(backup.id.clone()).is_err(),
        "(a) Backup run rejects attach_restore_backup"
    );
    b_run
        .set_backup_stats(RunStats {
            files_new: 4,
            ..RunStats::default()
        })
        .expect("(a) Backup run accepts RunStats");
    assert_eq!(b_run.stats().map(|s| s.files_new), Some(4));
    assert_eq!(b_run.maintenance(), None);
    assert_eq!(b_run.restore(), None);

    let mut m_run = Run::new_maintenance(&clock, dest_id.clone()).expect("maint run");
    assert!(
        m_run.set_backup_stats(RunStats::default()).is_err(),
        "(a) Maintenance run rejects RunStats"
    );
    m_run
        .set_maintenance_stats(MaintenanceStats {
            pruned: true,
            ..MaintenanceStats::default()
        })
        .expect("(a) Maintenance run accepts MaintenanceStats");
    assert!(m_run.maintenance().is_some_and(|m| m.pruned));

    let mut r_run = Run::new_pending_restore(&clock, dest_id, None, PendingReason::Queued)
        .expect("pending restore");
    assert_eq!(r_run.status(), RunStatus::Pending);
    assert_eq!(r_run.pending_reason(), Some(PendingReason::Queued));
    assert!(
        r_run.finish_ok(&clock, Some(0)).is_err(),
        "(b) Pending run cannot finish_ok directly without starting"
    );
    r_run.start(&clock).expect("(b) Pending -> Running");
    assert_eq!(r_run.status(), RunStatus::Running);
    assert_eq!(r_run.pending_reason(), None);
    r_run
        .attach_restore_backup(backup.id.clone())
        .expect("(a) Restore run attaches backup_id");
    assert_eq!(r_run.backup_id(), Some(&backup.id));
    r_run
        .set_restore_stats(RestoreStats {
            files_new: 2,
            ..RestoreStats::default()
        })
        .expect("(a) Restore run accepts RestoreStats");

    // (c) SQLite round-trip preserves valid runs cleanly.
    let dir = TempDir::new().expect("tempdir");
    let mut history = RunHistory::open(dir.path()).expect("open history");
    b_run.finish_ok(&clock, Some(0)).expect("finish b_run");
    m_run.finish_ok(&clock, Some(0)).expect("finish m_run");
    r_run.finish_ok(&clock, Some(0)).expect("finish r_run");
    history.upsert_run(&b_run, &[]).expect("upsert backup run");
    history.upsert_run(&m_run, &[]).expect("upsert maint run");
    history.upsert_run(&r_run, &[]).expect("upsert restore run");
    assert_eq!(history.get_run(b_run.id()).expect("get"), Some(b_run));
    assert_eq!(history.get_run(m_run.id()).expect("get"), Some(m_run));
    assert_eq!(history.get_run(r_run.id()).expect("get"), Some(r_run));
}

/// AC-M7-503-3 (b): `Run` enforces state transitions via methods, rejects illegal JSON
/// combinations, and allows `backfill_error_kind` only on Error/Warning runs.
#[test]
fn ac_m7_503_3_run_state_machine_transitions_and_json_invariants() {
    let clock = FakeClock::new(datetime!(2026-12-01 10:00 UTC));
    let dest_id = DestinationId::parse("destaaaa").expect("id");
    let backup = Backup::new("Docs", Source::folder("/home/alice/Docs"), dest_id).expect("backup");
    let b_run = Run::new_backup(&clock, &backup).expect("backup run");

    // (b) Running -> Pending (deferred attempt) -> Running -> Ok; terminal rejects further transitions.
    let mut deferred = Run::new_backup(&clock, &backup).expect("deferred run");
    clock.advance(std::time::Duration::from_secs(5));
    deferred
        .defer_to_pending(&clock, PendingReason::Backoff, Some(11))
        .expect("(b) Running -> Pending(Backoff)");
    assert_eq!(deferred.status(), RunStatus::Pending);
    assert_eq!(deferred.pending_reason(), Some(PendingReason::Backoff));
    assert_eq!(deferred.error_kind(), None);
    assert!(deferred.finished_at().is_some());

    clock.advance(std::time::Duration::from_secs(10));
    deferred
        .finish_ok(&clock, Some(0))
        .expect_err("(b) Pending cannot transition directly to Ok");
    deferred.start(&clock).expect("(b) Pending -> Running");
    clock.advance(std::time::Duration::from_secs(3));
    deferred
        .finish_ok(&clock, Some(0))
        .expect("(b) Running -> Ok");
    assert!(deferred.is_terminal());
    assert_eq!(deferred.status(), RunStatus::Ok);
    assert!(deferred.finished_at().is_some());
    assert!(
        deferred
            .finish_error(&clock, Some(1), Some(ErrorKind::Unknown))
            .is_err(),
        "(b) terminal run rejects further transitions"
    );
    assert!(
        deferred.start(&clock).is_err(),
        "(b) terminal run rejects start()"
    );
    assert!(
        !deferred.backfill_error_kind(ErrorKind::Unknown),
        "(b) Ok run refuses backfill_error_kind"
    );

    // (b) Error / Warning allow backfill_error_kind when missing; Interrupted records reason.
    let mut err_run = Run::new_backup(&clock, &backup).expect("err run");
    err_run
        .finish_error(&clock, Some(12), None)
        .expect("(b) Running -> Error");
    assert!(
        err_run.backfill_error_kind(ErrorKind::WrongPassword),
        "(b) Error run accepts backfill_error_kind"
    );
    assert_eq!(err_run.error_kind(), Some(ErrorKind::WrongPassword));

    let mut int_run = Run::new_backup(&clock, &backup).expect("int run");
    int_run
        .finish_interrupted(&clock, None, Some(InterruptionReason::Sleep))
        .expect("(b) Running -> Interrupted");
    assert_eq!(
        int_run.interruption_reason(),
        Some(InterruptionReason::Sleep)
    );
    assert_eq!(int_run.error_kind(), None);

    // (b) Deserializing illegal JSON combinations is rejected.
    let valid_json = serde_json::to_value(&deferred).expect("serialize valid run");
    let mut bad_payload = valid_json.clone();
    bad_payload["maintenance"] = serde_json::json!({ "pruned": true });
    assert!(
        serde_json::from_value::<Run>(bad_payload).is_err(),
        "(a) Backup JSON with maintenance stats must be rejected"
    );

    let mut ok_with_error = valid_json;
    ok_with_error["error_kind"] = serde_json::json!("wrong_password");
    assert!(
        serde_json::from_value::<Run>(ok_with_error).is_err(),
        "(b) Ok JSON with error_kind must be rejected"
    );

    let mut running_with_finished = serde_json::to_value(&b_run).expect("running json");
    running_with_finished["finished_at"] = serde_json::json!("2026-12-01T10:05:00Z");
    assert!(
        serde_json::from_value::<Run>(running_with_finished).is_err(),
        "(b) Running JSON with finished_at must be rejected"
    );

    let mut pending_no_reason = serde_json::to_value(&b_run).expect("running json");
    pending_no_reason["status"] = serde_json::json!("pending");
    assert!(
        serde_json::from_value::<Run>(pending_no_reason).is_err(),
        "(b) Pending JSON without pending_reason must be rejected"
    );
}

/// AC-M7-503-3 (c): legacy SQLite schema rows (e.g. v8 `Error` row with `pending_reason` and
/// `finished_at = NULL`) migrate and load cleanly via `RunHistory::open`, and legacy D-Bus `Run`
/// JSON omitting optional fields deserializes cleanly.
#[test]
fn ac_m7_503_3_legacy_sqlite_schema_and_dbus_json_compat() {
    let dir = TempDir::new().expect("tempdir");
    let state_dir = dir.path().join("state");
    fs::create_dir_all(&state_dir).expect("mkdir state");
    let db_path = state_dir.join("history.db");

    {
        let mut conn = rusqlite::Connection::open(&db_path).expect("open v8 db");
        run_migrations(&mut conn, &history_migrations()[..8]).expect("migrate to v8");
        conn.execute(
            "INSERT INTO runs (id, kind, backup_id, destination_id, status, pending_reason, started_at_unix, started_at, summary_message)
             VALUES ('runaaaa2', 'backup', 'back2222', 'dest2222', 'error', 'destination_unreachable', 1700000000, '2023-11-14T22:13:20Z', 'Destination unreachable')",
            [],
        )
        .expect("seed legacy v8 error+pending_reason row");
        conn.execute(
            "INSERT INTO runs (id, kind, backup_id, destination_id, status, started_at_unix, started_at)
             VALUES ('runaaaa3', 'backup', 'back2222', 'dest2222', 'ok', 1700000100, '2023-11-14T22:15:00Z')",
            [],
        )
        .expect("seed legacy v8 terminal row without finished_at");
    }

    let history = RunHistory::open(&state_dir).expect("(c) open migrates v8 -> latest");
    let err_id = RunId::parse("runaaaa2").expect("err id");
    let loaded_err = history
        .get_run(&err_id)
        .expect("(c) load legacy error row")
        .expect("(c) legacy error row present");
    assert_eq!(loaded_err.status(), RunStatus::Error);
    assert_eq!(loaded_err.pending_reason(), None);
    assert_eq!(
        loaded_err.error_kind(),
        Some(ErrorKind::DestinationUnreachable),
        "(c) legacy Error pending_reason mapped to error_kind"
    );

    let ok_id = RunId::parse("runaaaa3").expect("ok id");
    let loaded_ok = history
        .get_run(&ok_id)
        .expect("(c) load legacy ok row without finished_at")
        .expect("(c) legacy ok row present");
    assert_eq!(loaded_ok.status(), RunStatus::Ok);
    assert_eq!(loaded_ok.finished_at(), None);
    assert_eq!(
        history.list_runs().expect("(c) list migrated runs").len(),
        2
    );

    // (c) Pre-upgrade SQLite row with `status = 'interrupted'`, `interruption_reason = 'stop'`,
    // and stale `error_kind = 'retention_pending'` loads cleanly without breaking `list_runs()`,
    // discarding the stale `error_kind`, while strict JSON still rejects it.
    let v10_dir = TempDir::new().expect("v10 tempdir");
    let v10_state = v10_dir.path().join("state");
    fs::create_dir_all(&v10_state).expect("mkdir v10 state");
    let v10_db = v10_state.join("history.db");
    {
        let mut conn = rusqlite::Connection::open(&v10_db).expect("open v10 db");
        run_migrations(&mut conn, history_migrations()).expect("migrate to latest");
        conn.execute(
            "INSERT INTO runs (id, kind, backup_id, destination_id, status, error_kind, interruption_reason, started_at_unix, started_at, finished_at)
             VALUES ('runaaaa5', 'backup', 'back2222', 'dest2222', 'interrupted', 'retention_pending', 'stop', 1700000200, '2023-11-14T22:16:40Z', '2023-11-14T22:17:00Z')",
            [],
        )
        .expect("seed legacy interrupted+error_kind row");
    }
    let v10_history = RunHistory::open(&v10_state).expect("(c) open v10 history");
    let int_id = RunId::parse("runaaaa5").expect("int id");
    let loaded_int = v10_history
        .get_run(&int_id)
        .expect("(c) load legacy interrupted row with stale error_kind")
        .expect("(c) legacy interrupted row present");
    assert_eq!(loaded_int.status(), RunStatus::Interrupted);
    assert_eq!(
        loaded_int.interruption_reason(),
        Some(InterruptionReason::Stop)
    );
    assert_eq!(
        loaded_int.error_kind(),
        None,
        "(c) stale error_kind discarded on SQLite load"
    );
    assert_eq!(
        v10_history
            .list_runs()
            .expect("(c) list_runs succeeds with legacy interrupted row")
            .len(),
        1
    );

    let mut strict_interrupted_json =
        serde_json::to_value(&loaded_int).expect("serialize interrupted run");
    strict_interrupted_json["error_kind"] = serde_json::json!("retention_pending");
    assert!(
        serde_json::from_value::<Run>(strict_interrupted_json).is_err(),
        "(c) strict JSON deserialize still rejects error_kind on interrupted run"
    );

    // (c) Minimal legacy D-Bus JSON omitting optional fields deserializes cleanly, and serializing
    // `Restore` / `Meta` with `backup_id: None` omits `"backup_id"` (matching `RunKind` wire format).
    let legacy_json = r#"{
        "id": "runaaaa4",
        "kind": { "kind": "backup", "backup_id": "back2222" },
        "destination_id": "dest2222",
        "status": "ok",
        "started_at": "2026-12-01T10:00:00Z",
        "finished_at": "2026-12-01T10:01:00Z"
    }"#;
    let decoded: Run =
        serde_json::from_str(legacy_json).expect("(c) legacy D-Bus Run JSON deserializes");
    assert_eq!(decoded.status(), RunStatus::Ok);
    assert_eq!(decoded.commands().len(), 0);
    assert_eq!(decoded.stats(), None);
    assert_eq!(decoded.interruption_reason(), None);

    let clock = FakeClock::new(datetime!(2026-12-01 10:00:00 UTC));
    let dest_id = DestinationId::parse("dest2222").expect("dest id");
    let restore_none = Run::new_restore(&clock, dest_id.clone(), None).expect("restore");
    let restore_json = serde_json::to_value(&restore_none).expect("serialize restore");
    assert_eq!(
        restore_json["kind"],
        serde_json::json!({ "kind": "restore" }),
        "(c) Restore with backup_id: None omits backup_id in JSON"
    );
    let meta_none = Run::new_meta(&clock, dest_id, None).expect("meta");
    let meta_json = serde_json::to_value(&meta_none).expect("serialize meta");
    assert_eq!(
        meta_json["kind"],
        serde_json::json!({ "kind": "meta" }),
        "(c) Meta with backup_id: None omits backup_id in JSON"
    );
}

/// AC-M7-503-4 (a), (b): `Destination::validate()`, `Destination::validate_input()`, and
/// `DestinationInput::validate()` share unified validation semantics, and `AppConfig` mutation
/// methods (`add_destination{,_with}`, `update_destination{,_with}`) enforce duplicate-location
/// checks with `ConfigError::DuplicateDestinationLocation`.
#[test]
fn ac_m7_503_4_unified_validation_and_appconfig_duplicate_checks() {
    // (a) Persisted vs Input validation semantics: REST login passes `validate()` (load-time)
    // and fails both `Destination::validate_input()` and `DestinationInput::validate()`.
    let legacy_rest = DestinationKind::Rest {
        url: "https://user:secret@backup.example.org/repo".to_string(),
        username: None,
    };
    let dest =
        Destination::new("Legacy", legacy_rest.clone()).expect("(a) load-time allows legacy");
    assert!(
        dest.validate().is_ok(),
        "(a) validate() accepts legacy REST"
    );
    assert_eq!(
        dest.validate_input(),
        Err(ModelError::LoginInRestAddress),
        "(a) validate_input() rejects REST login"
    );
    assert_eq!(
        DestinationInput::new("Legacy", legacy_rest).validate(),
        Err(ModelError::LoginInRestAddress),
        "(a) DestinationInput::validate() rejects REST login identically"
    );

    // (b) `AppConfig::add_destination` and `add_destination_with` reject duplicate locations.
    let dir = TempDir::new().expect("tempdir");
    let real_repo = dir.path().join("real-repo");
    fs::create_dir_all(&real_repo).expect("mkdir");
    let link_repo = dir.path().join("link-repo");
    symlink(&real_repo, &link_repo).expect("symlink");
    let second_repo = dir.path().join("other-repo");
    fs::create_dir_all(&second_repo).expect("mkdir other");

    let mut cfg = AppConfig::default();
    let d1 = Destination::new(
        "Primary",
        DestinationKind::Local {
            path: real_repo.clone(),
        },
    )
    .expect("d1");
    cfg.add_destination(d1).expect("(b) add first dest");

    // Lexical duplicate rejected by pure `add_destination`.
    let lex_dup = Destination::new(
        "LexDup",
        DestinationKind::Local {
            path: real_repo.join("sub/.."),
        },
    )
    .expect("lex dup");
    assert!(
        matches!(
            cfg.add_destination(lex_dup),
            Err(ConfigError::DuplicateDestinationLocation { ref existing_name })
                if existing_name == "Primary"
        ),
        "(b) add_destination rejects lexical duplicate"
    );

    // Symlink duplicate rejected by `add_destination_with(..., canonicalize_local_path)`.
    let sym_dup = Destination::new(
        "SymDup",
        DestinationKind::Local {
            path: link_repo.clone(),
        },
    )
    .expect("sym dup");
    assert!(
        matches!(
            cfg.add_destination_with(sym_dup, canonicalize_local_path),
            Err(ConfigError::DuplicateDestinationLocation { ref existing_name })
                if existing_name == "Primary"
        ),
        "(b) add_destination_with rejects symlink duplicate"
    );

    // Adding a distinct destination succeeds; updating it onto `link_repo` is rejected.
    let d2 =
        Destination::new("Secondary", DestinationKind::Local { path: second_repo }).expect("d2");
    cfg.add_destination_with(d2.clone(), canonicalize_local_path)
        .expect("(b) distinct destination added");

    let mut d2_clash = d2.clone();
    d2_clash.kind = DestinationKind::Local { path: link_repo };
    assert!(
        matches!(
            cfg.update_destination_with(d2_clash, canonicalize_local_path),
            Err(ConfigError::DuplicateDestinationLocation { ref existing_name })
                if existing_name == "Primary"
        ),
        "(b) update_destination_with rejects symlink duplicate of another destination"
    );

    // Pure `update_destination` rejects lexical duplicate and allows keeping own location.
    let mut d2_lex_clash = d2.clone();
    d2_lex_clash.kind = DestinationKind::Local {
        path: real_repo.join("sub/.."),
    };
    assert!(
        matches!(
            cfg.update_destination(d2_lex_clash),
            Err(ConfigError::DuplicateDestinationLocation { ref existing_name })
                if existing_name == "Primary"
        ),
        "(b) update_destination rejects lexical duplicate"
    );
    let mut d2_lex_rename = d2.clone();
    d2_lex_rename.name = "Secondary Pure".to_string();
    cfg.update_destination(d2_lex_rename)
        .expect("(b) update_destination allows keeping own location");
    assert_eq!(
        cfg.destination(&d2.id).map(|d| d.name.as_str()),
        Some("Secondary Pure")
    );

    // Updating a destination while keeping its own location via `update_destination_with` succeeds.
    let mut d2_rename = d2;
    d2_rename.name = "Secondary Renamed".to_string();
    cfg.update_destination_with(d2_rename.clone(), canonicalize_local_path)
        .expect("(b) update_destination_with allows keeping own location");
    assert_eq!(
        cfg.destination(&d2_rename.id).map(|d| d.name.as_str()),
        Some("Secondary Renamed")
    );

    // (b) Daemon destination write paths delegate mutations to `add_destination_with` /
    // `update_destination_with`.
    for (rel, method) in [
        ("daemon/src/service/destination.rs", "add_destination_with"),
        (
            "daemon/src/service/destination/connect.rs",
            "add_destination_with",
        ),
        (
            "daemon/src/service/destination/update.rs",
            "update_destination_with",
        ),
    ] {
        let src = read(rel);
        assert!(
            src.contains(method),
            "(b) {rel} must mutate destinations via `AppConfig::{method}`"
        );
    }
}
