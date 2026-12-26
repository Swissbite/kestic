// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::config::parse_config_str;
use crate::destination::input::DestinationInput;
use crate::model::{
    DestinationId, DestinationKind, DestinationSecretRefs, MaintenanceSchedule, RetentionPolicy,
    UntaggedRetentionConfig,
};
use crate::provider::ResolvedRestic;
use crate::snapshot::SnapshotId;
use semver::Version;
use std::path::PathBuf;

fn sample_destination() -> Destination {
    let id = DestinationId::parse("destaaaa").expect("id");
    let kind = DestinationKind::Local {
        path: PathBuf::from("/tmp/kestic-repo"),
    };
    Destination {
        id: id.clone(),
        name: "Local".to_string(),
        kind: kind.clone(),
        secrets: DestinationSecretRefs::for_destination(&id, &kind),
        recovery_kit: None,
        daily_key_pending_removal: None,
        read_only: false,
        password_via_env: false,
        maintenance: MaintenanceSchedule::default(),
        untagged_retention: UntaggedRetentionConfig::default(),
        is_removable: false,
        fs_uuid: None,
        drive_label: None,
        mount_relative_path: None,
    }
}

fn sample_resolved() -> ResolvedRestic {
    ResolvedRestic {
        binary: PathBuf::from("/usr/bin/restic"),
        version: Version::new(0, 20, 0),
    }
}

fn snap(id_char: char, tags: &[&str]) -> ResticSnapshot {
    let full = std::iter::repeat_n(id_char, 64).collect::<String>();
    ResticSnapshot {
        id: SnapshotId::parse(full).expect("snapshot id"),
        short_id: Some(std::iter::repeat_n(id_char, 8).collect()),
        time: "2026-12-01T12:00:00Z".to_string(),
        hostname: Some("host-a".to_string()),
        username: Some("user".to_string()),
        uid: Some(1000),
        paths: vec!["/home/user".to_string()],
        tags: tags.iter().map(|s| (*s).to_string()).collect(),
        program_version: None,
        summary: None,
        original: None,
    }
}

fn snap_json(id_char: char, tags: &[&str]) -> serde_json::Value {
    let full = std::iter::repeat_n(id_char, 64).collect::<String>();
    let short: String = std::iter::repeat_n(id_char, 8).collect();
    serde_json::json!({
        "id": full,
        "short_id": short,
        "time": "2026-12-01T12:00:00Z",
        "hostname": "host-a",
        "paths": ["/home/user"],
        "tags": tags
    })
}

#[test]
fn ac_m8_547_1_untagged_retention_config_and_validation() {
    // (a) Default disabled state & existing v4 config.toml loads without migration.
    let def = UntaggedRetentionConfig::default();
    assert!(!def.enabled);
    assert_eq!(def.tag_filter, None);
    assert_eq!(def.policy, RetentionPolicy::standard());
    assert!(def.is_default());

    let legacy_toml = r#"
config_version = 4

[[destinations]]
id = "destaaaa"
name = "Local"
kind = { kind = "local", path = "/tmp/repo" }
secrets = { repo_password_ref = "kestic/dest/destaaaa/repo" }
"#;
    let cfg = parse_config_str(legacy_toml).expect("v4 config without untagged_retention");
    assert!(!cfg.destinations[0].untagged_retention.enabled);
    assert_eq!(cfg.destinations[0].untagged_retention, def);

    // (b) Rejects kestic: / kestic-meta: / empty / whitespace / comma custom tags.
    for bad_tag in ["", "   ", "a,b", "kestic:abc", "kestic-meta:abc", "kestic:"] {
        let bad = UntaggedRetentionConfig {
            enabled: true,
            tag_filter: Some(bad_tag.to_string()),
            policy: RetentionPolicy::standard(),
        };
        assert!(bad.validate().is_err(), "tag {bad_tag:?} must be rejected");
    }

    let valid = UntaggedRetentionConfig {
        enabled: true,
        tag_filter: Some("legacy-script".to_string()),
        policy: RetentionPolicy::economical(),
    };
    valid.validate().expect("custom non-kestic tag is valid");

    // (c) DestinationInput preserves existing untagged_retention on edit.
    let mut existing = sample_destination();
    existing.untagged_retention = valid.clone();
    let input = DestinationInput {
        id: Some(existing.id.clone()),
        name: "Renamed".to_string(),
        kind: existing.kind.clone(),
    };
    let updated = input
        .apply_to_existing(&existing, false)
        .expect("apply edit");
    assert_eq!(updated.untagged_retention, valid);
}

#[test]
fn ac_m8_547_2_untagged_forget_plan_and_strict_filter() {
    let dest = sample_destination();
    let resolved = sample_resolved();
    let kestic_bin = PathBuf::from("/usr/bin/kestic");

    // (a) Plan uses --group-by host,paths (never --group-by tags, never --unsafe-allow-remove-all).
    let cfg = UntaggedRetentionConfig {
        enabled: true,
        tag_filter: Some("legacy".to_string()),
        policy: RetentionPolicy::economical(),
    };
    let spec = build_untagged_forget_plan_command_spec(&cfg, &dest, &resolved, &kestic_bin)
        .expect("build plan");
    let args = &spec.subcommand_args;
    assert!(args.windows(2).any(|w| w == ["--group-by", "host,paths"]));
    assert!(!args.windows(2).any(|w| w == ["--group-by", "tags"]));
    assert!(!args.iter().any(|a| a == "--unsafe-allow-remove-all"));
    assert!(args.windows(2).any(|w| w == ["--tag", "legacy"]));
    assert!(args.iter().any(|a| a == "--dry-run"));
    assert!(args.iter().any(|a| a == "--no-lock"));

    // (b) Strict core filter excludes any kestic:* or kestic-meta:* snapshot even if restic
    // returned it in `remove`, and respects optional tag_filter.
    let s_untagged = snap('a', &[]);
    let s_custom = snap('b', &["legacy"]);
    let s_other_tag = snap('c', &["other"]);
    let s_kestic = snap('d', &["kestic:bk111111", "legacy"]);
    let s_meta = snap('e', &["kestic-meta:bk111111", "legacy"]);

    assert!(untagged_removable(&s_untagged, None));
    assert!(untagged_removable(&s_custom, None));
    assert!(!untagged_removable(&s_kestic, None));
    assert!(!untagged_removable(&s_meta, None));

    assert!(!untagged_removable(&s_untagged, Some("legacy")));
    assert!(untagged_removable(&s_custom, Some("legacy")));
    assert!(!untagged_removable(&s_other_tag, Some("legacy")));
    assert!(!untagged_removable(&s_kestic, Some("legacy")));
    assert!(!untagged_removable(&s_meta, Some("legacy")));

    let fake_json = serde_json::json!([{
        "keep": [],
        "remove": [
            snap_json('a', &[]),
            snap_json('b', &["legacy"]),
            snap_json('d', &["kestic:bk111111", "legacy"]),
            snap_json('e', &["kestic-meta:bk111111", "legacy"]),
        ],
        "reasons": []
    }])
    .to_string();
    let parsed = parse_untagged_forget_json_output(None, &[fake_json]).expect("parse");
    let removal_ids = parsed.removal_ids();
    assert_eq!(removal_ids.len(), 2);
    assert!(removal_ids.contains(&"a".repeat(64)));
    assert!(removal_ids.contains(&"b".repeat(64)));
    assert!(!removal_ids.contains(&"d".repeat(64)));
    assert!(!removal_ids.contains(&"e".repeat(64)));

    // (c) AppendOnly on exit 0 (restic 0.18.0) is not treated as succeeded.
    let mut dummy_res = crate::restic::ResticExecutionResult {
        command_record: crate::model::CommandRecord {
            executable: "restic".to_string(),
            args: vec!["forget".to_string()],
            env_keys: Vec::new(),
            started_at: OffsetDateTime::UNIX_EPOCH,
            duration_ms: 100,
            exit_code: 0,
        },
        exit_code: 0,
        cancelled: false,
        stats: None,
        log_lines: Vec::new(),
        log_times: Vec::new(),
        errors: Vec::new(),
        stdout_json_array: None,
        presentation: crate::restic::ErrorPresentation {
            status: RunStatus::Warning,
            kind: ResticFailureKind::AppendOnly,
            action: None,
            raw_detail: Some("403 Forbidden".to_string()),
        },
    };
    let append_only_run = UntaggedRetentionRun {
        plan: dummy_res.clone(),
        forgets: Vec::new(),
        forget_ids: Vec::new(),
        cancelled: false,
        error: None,
    };
    assert!(!append_only_run.succeeded());
    dummy_res.presentation.kind = ResticFailureKind::None;
    dummy_res.presentation.status = RunStatus::Ok;
    let ok_run = UntaggedRetentionRun {
        plan: dummy_res,
        forgets: Vec::new(),
        forget_ids: Vec::new(),
        cancelled: false,
        error: None,
    };
    assert!(ok_run.succeeded());
}

#[cfg(unix)]
#[test]
fn ac_m8_547_3_b_untagged_retention_chunks_over_1000_ids() {
    use crate::clock::FakeClock;
    use crate::secrets::{InMemorySecretStore, SecretKind, SecretStore, SecretValue};
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let log_file = dir.path().join("invocations.log");
    let fake_restic = dir.path().join("restic");

    let snaps_json: Vec<serde_json::Value> = (0..1005)
        .map(|i| {
            let full = format!("{i:064x}");
            let short = format!("{i:08x}");
            serde_json::json!({
                "id": full,
                "short_id": short,
                "time": "2026-12-01T12:00:00Z",
                "hostname": "host-a",
                "paths": ["/home/user"],
                "tags": []
            })
        })
        .collect();
    let plan_line = serde_json::json!([{
        "keep": [],
        "remove": snaps_json,
        "reasons": []
    }])
    .to_string();
    let plan_file = dir.path().join("plan.json");
    std::fs::write(&plan_file, format!("{plan_line}\n")).expect("write plan");

    let script = format!(
        "#!/bin/sh\necho \"$*\" >> \"{}\"\ncase \"$*\" in\n  *--dry-run*) cat \"{}\" ;;\n  *) ;;\nesac\nexit 0\n",
        log_file.display(),
        plan_file.display()
    );
    std::fs::write(&fake_restic, script).expect("write script");
    std::fs::set_permissions(&fake_restic, std::fs::Permissions::from_mode(0o755)).expect("chmod");

    let mut dest = sample_destination();
    dest.kind = DestinationKind::Local {
        path: dir.path().join("repo"),
    };
    std::fs::create_dir_all(dir.path().join("repo")).expect("mkdir repo");
    dest.untagged_retention = UntaggedRetentionConfig {
        enabled: true,
        tag_filter: None,
        policy: RetentionPolicy::economical(),
    };
    let resolved = ResolvedRestic {
        binary: fake_restic,
        version: Version::new(0, 20, 0),
    };
    let kestic_bin = PathBuf::from("/bin/true");
    let secret_store = InMemorySecretStore::new();
    secret_store
        .set_secret(
            &dest.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret("pw"),
        )
        .expect("set secret");
    let clock = FakeClock::new(time::macros::datetime!(2026-12-01 12:00 UTC));
    let runtime = ResticRuntime {
        resolved: &resolved,
        kestic_binary: &kestic_bin,
        secret_store: &secret_store,
        clock: &clock,
        cache_dir: None,
        runtime_dir: None,
        ssh_config: None,
    };

    let run = execute_untagged_retention(&dest, &runtime, None, &[])
        .expect("execute")
        .expect("enabled");
    assert!(run.succeeded());
    assert_eq!(run.forgets.len(), 2);
    assert_eq!(
        run.forgets[0]
            .command_record
            .args
            .iter()
            .filter(|a| a.len() == 64)
            .count(),
        1000
    );
    assert_eq!(
        run.forgets[1]
            .command_record
            .args
            .iter()
            .filter(|a| a.len() == 64)
            .count(),
        5
    );
}

#[test]
fn parse_forget_json_output_sorts_mixed_offsets_and_fractional_seconds_newest_first() {
    use crate::model::{Backup, Source};

    let dest = sample_destination();
    let backup = Backup::new("Sort", Source::folder("/tmp/unit-src"), dest.id).expect("bk");

    let raw_json = r#"[{"keep":[
        {"id":"0101010101010101010101010101010101010101010101010101010101010101","short_id":"oldest01","time":"2026-11-17T10:00:00.1Z","paths":["/tmp/unit-src"]},
        {"id":"0202020202020202020202020202020202020202020202020202020202020202","short_id":"middle02","time":"2026-11-17T12:00:00.25+02:00","paths":["/tmp/unit-src"]}
    ],"remove":[
        {"id":"0303030303030303030303030303030303030303030303030303030303030303","short_id":"newest03","time":"2026-11-17T09:05:00-01:00","paths":["/tmp/unit-src"]}
    ],"reasons":[]}]"#;

    let parsed = parse_forget_json_output(&backup.id, &[raw_json.to_string()]).expect("parse");
    let order: Vec<&str> = parsed
        .snapshots
        .iter()
        .map(|s| s.short_id.as_str())
        .collect();
    assert_eq!(order, vec!["newest03", "middle02", "oldest01"]);
}
