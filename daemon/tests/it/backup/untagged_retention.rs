// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Opt-in untagged destination retention integration tests (`AC-M8-547-3`).

use crate::common::daemon_rig::{
    DaemonRig, TestDaemonOpts, TickClock, daemon_paths, spawn_test_daemon,
};
use crate::common::fakes::StdFakes;
use crate::common::isolation::{isolated_secret_store, latest_variant, run_isolated_test};
use crate::common::state_wait::wait_for_run_finished;
use kestic_core::config::{AppConfig, save_config};
use kestic_core::model::{
    Destination, DestinationKind, KeepCount, ResticProvider, RetentionPolicy, RunStatus,
    UntaggedRetentionConfig,
};
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_test_support::bus::test_bus_name;
use kestic_test_support::password::strong_password;
use kestic_test_support::tools::write_executable;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-10 09:00:00 UTC);
const TIMEOUT: Duration = Duration::from_secs(90);

fn create_raw_snapshot(
    restic: &Path,
    repo: &Path,
    password: &str,
    source: &Path,
    time_str: &str,
    tags: &[&str],
) {
    let mut cmd = Command::new(restic);
    cmd.env("RESTIC_REPOSITORY", repo)
        .env("RESTIC_PASSWORD", password)
        .args([
            "backup",
            source.to_str().expect("utf8 path"),
            "--host",
            "legacy-host",
            "--time",
            time_str,
        ]);
    for tag in tags {
        cmd.args(["--tag", tag]);
    }
    let out = cmd.output().expect("run restic backup");
    assert!(
        out.status.success(),
        "raw restic backup failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn list_raw_snapshots(restic: &Path, repo: &Path, password: &str) -> Vec<serde_json::Value> {
    let raw_out = Command::new(restic)
        .env("RESTIC_REPOSITORY", repo)
        .env("RESTIC_PASSWORD", password)
        .args(["snapshots", "--json"])
        .output()
        .expect("raw restic snapshots");
    assert!(
        raw_out.status.success(),
        "raw restic snapshots failed: {}",
        String::from_utf8_lossy(&raw_out.stderr)
    );
    serde_json::from_slice(&raw_out.stdout).expect("parse snapshots json")
}

fn snapshot_id_with_tag(snaps: &[serde_json::Value], tag: &str) -> String {
    snaps
        .iter()
        .find(|s| {
            s["tags"]
                .as_array()
                .is_some_and(|t| t.iter().any(|v| v.as_str() == Some(tag)))
        })
        .and_then(|s| s["id"].as_str())
        .map_or_else(
            || panic!("missing snapshot with tag {tag}: {snaps:?}"),
            str::to_owned,
        )
}

fn is_64_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn collect_hex_ids(args: &[String]) -> Vec<String> {
    args.iter().filter(|a| is_64_hex(a)).cloned().collect()
}

/// Seeds `kestic:<backup_id>`, `kestic-meta:<backup_id>`, and 3 untagged snapshots into the same
/// `(host, paths)` group (`legacy-host`, `legacy_src`) with both Kestic-tagged snapshots older than
/// all untagged ones, returning `(kestic_id, meta_id, untagged_ids_oldest_first)`.
fn seed_same_group_snapshots(
    restic_bin: &Path,
    repo_dir: &Path,
    password: &str,
    legacy_src: &Path,
    backup_id: &str,
) -> (String, String, Vec<String>) {
    let backup_tag = format!("kestic:{backup_id}");
    let meta_tag = format!("kestic-meta:{backup_id}");

    fs::create_dir_all(legacy_src).expect("mkdir legacy src");
    for (name, time_str, tags) in [
        ("kestic", "2026-10-30 10:00:00", vec![backup_tag.as_str()]),
        ("meta", "2026-10-31 10:00:00", vec![meta_tag.as_str()]),
        ("u1", "2026-11-01 10:00:00", vec![]),
        ("u2", "2026-11-02 10:00:00", vec![]),
        ("u3", "2026-11-03 10:00:00", vec![]),
    ] {
        fs::write(legacy_src.join("a.txt"), name.as_bytes()).expect("write payload");
        create_raw_snapshot(restic_bin, repo_dir, password, legacy_src, time_str, &tags);
    }

    let snaps = list_raw_snapshots(restic_bin, repo_dir, password);
    assert_eq!(snaps.len(), 5, "all 5 seeded snapshots must exist");
    let expected_path = legacy_src.to_string_lossy();
    for snap in &snaps {
        assert_eq!(
            snap["hostname"].as_str(),
            Some("legacy-host"),
            "all 5 snapshots must share hostname legacy-host: {snap:?}"
        );
        let paths: Vec<&str> = snap["paths"]
            .as_array()
            .expect("paths array")
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect();
        assert_eq!(
            paths,
            vec![expected_path.as_ref()],
            "all 5 snapshots must share identical paths: {snap:?}"
        );
    }

    let kestic_id = snapshot_id_with_tag(&snaps, &backup_tag);
    let meta_id = snapshot_id_with_tag(&snaps, &meta_tag);
    let mut untagged: Vec<(String, String)> = snaps
        .iter()
        .filter(|s| s["tags"].as_array().is_none_or(Vec::is_empty))
        .map(|s| {
            (
                s["time"].as_str().expect("time").to_owned(),
                s["id"].as_str().expect("id").to_owned(),
            )
        })
        .collect();
    untagged.sort_by(|a, b| a.0.cmp(&b.0));
    let untagged_ids: Vec<String> = untagged.into_iter().map(|(_, id)| id).collect();
    assert_eq!(untagged_ids.len(), 3, "expected 3 untagged snapshots");
    (kestic_id, meta_id, untagged_ids)
}

fn assert_disabled_untagged_maintenance(
    client: &kestic_daemon::dbus_api::KesticClient,
    restic_bin: &Path,
    repo_dir: &Path,
    password: &str,
    dest_id: &str,
    untagged_ids: &[String],
    expected_all: &BTreeSet<String>,
) {
    let m1 = client
        .run_destination_maintenance(dest_id)
        .expect("maint disabled");
    let m1_run = wait_for_run_finished(client, &m1, TIMEOUT);
    assert_eq!(m1_run.status(), RunStatus::Ok);
    assert!(
        !m1_run
            .commands()
            .iter()
            .any(|c| c.args.iter().any(|a| a == "forget")),
        "disabled maintenance must run no forget command: {:?}",
        m1_run.commands()
    );
    assert!(
        !m1_run
            .commands()
            .iter()
            .any(|c| c.args.windows(2).any(|w| w == ["--group-by", "host,paths"])),
        "disabled maintenance must not pass --group-by host,paths"
    );
    assert!(
        m1_run
            .commands()
            .iter()
            .any(|c| c.args.iter().any(|a| a == "prune")),
        "disabled maintenance must still run prune"
    );
    let ids_after_m1: BTreeSet<String> = list_raw_snapshots(restic_bin, repo_dir, password)
        .into_iter()
        .map(|s| s["id"].as_str().expect("id").to_owned())
        .collect();
    assert_eq!(&ids_after_m1, expected_all, "(a) m1 must keep all 5 IDs");
    let listed_before = client
        .list_destination_snapshots(dest_id)
        .expect("list before");
    assert_eq!(listed_before.unassigned.len(), 3);
    let unassigned_before: BTreeSet<String> = listed_before
        .unassigned
        .iter()
        .map(|s| s.id.as_str().to_owned())
        .collect();
    let expected_unassigned_before: BTreeSet<String> = untagged_ids.iter().cloned().collect();
    assert_eq!(
        unassigned_before, expected_unassigned_before,
        "(a) listed_before.unassigned must match the exact 3 untagged snapshot IDs"
    );
}

fn assert_enabled_untagged_maintenance_commands(
    m2_run: &kestic_core::model::Run,
    untagged_ids: &[String],
) {
    let cmds = m2_run.commands();
    let plan_indices: Vec<usize> = cmds
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            c.args.iter().any(|a| a == "forget")
                && c.args.windows(2).any(|w| w == ["--group-by", "host,paths"])
                && c.args.iter().any(|a| a == "--dry-run")
        })
        .map(|(i, _)| i)
        .collect();
    assert_eq!(plan_indices.len(), 1, "expected 1 untagged plan: {cmds:?}");
    let plan_args = &cmds[plan_indices[0]].args;
    assert!(
        plan_args.iter().any(|a| a == "--no-lock"),
        "untagged plan must pass --no-lock: {plan_args:?}"
    );
    assert!(
        !plan_args.windows(2).any(|w| w == ["--group-by", "tags"]),
        "untagged plan must never pass --group-by tags: {plan_args:?}"
    );
    assert!(
        !plan_args.iter().any(|a| a == "--unsafe-allow-remove-all"),
        "untagged plan must never pass --unsafe-allow-remove-all: {plan_args:?}"
    );

    let forget_indices: Vec<usize> = cmds
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            c.args.iter().any(|a| a == "forget") && !c.args.iter().any(|a| a == "--dry-run")
        })
        .map(|(i, _)| i)
        .collect();
    assert_eq!(forget_indices.len(), 1, "expected 1 forget call: {cmds:?}");
    let forgotten_ids: BTreeSet<String> = collect_hex_ids(&cmds[forget_indices[0]].args)
        .into_iter()
        .collect();
    let expected_removed: BTreeSet<String> = untagged_ids[..2].iter().cloned().collect();
    assert_eq!(
        forgotten_ids, expected_removed,
        "(a),(c) forget must remove strictly the 2 older untagged IDs"
    );

    let prune_indices: Vec<usize> = cmds
        .iter()
        .enumerate()
        .filter(|(_, c)| c.args.iter().any(|a| a == "prune"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(prune_indices.len(), 1, "expected 1 prune call: {cmds:?}");
    assert!(
        plan_indices[0] < forget_indices[0] && forget_indices[0] < prune_indices[0],
        "(a) strict order plan < forget < prune violated: plan={}, forget={}, prune={}",
        plan_indices[0],
        forget_indices[0],
        prune_indices[0]
    );
}

/// AC-M8-547-3 (a), (c): With `kestic:*`, `kestic-meta:*`, and 3 untagged snapshots in the SAME
/// `(host, paths)` group (tagged snapshots older than all untagged), disabled maintenance runs no
/// untagged `forget` and preserves all 5 IDs, while enabled maintenance (`keep_last = 1`) plans
/// with `--group-by host,paths --dry-run --no-lock`, forgets only the 2 older untagged IDs
/// strictly before `prune`, and leaves `kestic:*`, `kestic-meta:*`, and the newest untagged
/// snapshot intact.
#[test]
fn ac_m8_547_3_maintenance_untagged_retention_and_kestic_protection() {
    run_isolated_test(
        "ac_m8_547_3_maintenance_untagged_retention_and_kestic_protection",
        "KESTIC_M8_547_3_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start(root, &latest_variant(), "docs", START, |_| {});
            let fx = rig.add_backup("Home", |_| {});
            let client = &rig.daemon.client;
            let dest_id = fx.dest.id.as_str();
            let restic_bin = &rig.variant.bin;
            let legacy_src = root.join("legacy-src");

            let (kestic_id, meta_id, untagged_ids) = seed_same_group_snapshots(
                restic_bin,
                &fx.repo_dir,
                &fx.password,
                &legacy_src,
                fx.backup.id.as_str(),
            );
            let expected_all: BTreeSet<String> = [kestic_id.clone(), meta_id.clone()]
                .into_iter()
                .chain(untagged_ids.iter().cloned())
                .collect();

            // (a) Default disabled: no forget or --group-by host,paths; prune runs; all 5 IDs stay.
            assert_disabled_untagged_maintenance(
                client,
                restic_bin,
                &fx.repo_dir,
                &fx.password,
                dest_id,
                &untagged_ids,
                &expected_all,
            );

            // (b)/(c) Enable opt-in untagged retention with keep_last = 1.
            let cfg = UntaggedRetentionConfig {
                enabled: true,
                tag_filter: None,
                policy: RetentionPolicy {
                    keep_last: Some(KeepCount::Count(1)),
                    ..RetentionPolicy::empty()
                },
            };
            client
                .update_destination_untagged_retention(dest_id, &cfg)
                .expect("enable untagged retention");

            let m2 = client
                .run_destination_maintenance(dest_id)
                .expect("maint enabled");
            let m2_run = wait_for_run_finished(client, &m2, TIMEOUT);
            assert_eq!(m2_run.status(), RunStatus::Ok);
            assert_enabled_untagged_maintenance_commands(&m2_run, &untagged_ids);

            // (c) Exactly kestic_id, meta_id, and newest untagged snapshot remain.
            let expected_kept: BTreeSet<String> = [kestic_id, meta_id, untagged_ids[2].clone()]
                .into_iter()
                .collect();
            let ids_after_m2: BTreeSet<String> =
                list_raw_snapshots(restic_bin, &fx.repo_dir, &fx.password)
                    .into_iter()
                    .map(|s| s["id"].as_str().expect("id").to_owned())
                    .collect();
            assert_eq!(
                ids_after_m2, expected_kept,
                "(c) only kestic:*, kestic-meta:*, and newest untagged snapshot must remain"
            );
            let listed_after = client
                .list_destination_snapshots(dest_id)
                .expect("list after");
            assert_eq!(listed_after.unassigned.len(), 1);
            assert_eq!(
                listed_after.unassigned[0].id.as_str(),
                untagged_ids[2].as_str(),
                "(c) listed_after.unassigned must keep only the newest untagged snapshot ID"
            );
            let backup_snaps = client
                .list_backup_snapshots(fx.backup.id.as_str())
                .expect("backup snaps");
            assert_eq!(backup_snaps.current_snapshots.len(), 1);

            rig.daemon.stop();
        },
    );
}

fn write_chunking_fake_restic(
    work: &Path,
) -> (std::path::PathBuf, std::path::PathBuf, Vec<String>) {
    let fake_restic = work.join("fake-restic");
    let log_file = work.join("invocations.log");
    let plan_file = work.join("plan.json");

    let expected_ids: Vec<String> = (0..1005).map(|i| format!("{i:064x}")).collect();
    let snaps_json: Vec<serde_json::Value> = expected_ids
        .iter()
        .enumerate()
        .map(|(i, full)| {
            serde_json::json!({
                "id": full,
                "short_id": format!("{i:08x}"),
                "time": "2026-12-01T12:00:00Z",
                "hostname": "legacy-host",
                "paths": ["/legacy"],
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
    fs::write(&plan_file, format!("{plan_line}\n")).expect("write plan json");
    fs::write(&log_file, "").expect("init invocation log");

    let script = format!(
        r#"#!/bin/sh
case " $* " in
  *" version "*) echo "restic 0.20.0 compiled with go1.23 on linux/amd64"; exit 0 ;;
  *" snapshots "*) echo "$*" >> "{log}"; echo "[]"; exit 0 ;;
  *" forget "*)
    echo "$*" >> "{log}"
    case " $* " in
      *" --dry-run "*) cat "{plan}" ;;
    esac
    exit 0 ;;
  *" prune "*|*" check "*) echo "$*" >> "{log}"; exit 0 ;;
  *) echo "$*" >> "{log}"; exit 0 ;;
esac
"#,
        log = log_file.display(),
        plan = plan_file.display(),
    );
    write_executable(&fake_restic, &script);
    (fake_restic, log_file, expected_ids)
}

fn assert_chunk_sequence(entries: &[Vec<String>], expected_set: &BTreeSet<String>, label: &str) {
    let plan_indices: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, args)| {
            args.iter().any(|a| a == "forget") && args.iter().any(|a| a == "--dry-run")
        })
        .map(|(i, _)| i)
        .collect();
    let forget_indices: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, args)| {
            args.iter().any(|a| a == "forget") && !args.iter().any(|a| a == "--dry-run")
        })
        .map(|(i, _)| i)
        .collect();
    let prune_indices: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, args)| args.iter().any(|a| a == "prune"))
        .map(|(i, _)| i)
        .collect();

    assert_eq!(plan_indices.len(), 1, "{label}: expected 1 plan");
    assert_eq!(forget_indices.len(), 2, "{label}: expected 2 forget chunks");
    assert_eq!(prune_indices.len(), 1, "{label}: expected 1 prune");
    assert!(
        plan_indices[0] < forget_indices[0]
            && forget_indices[0] < forget_indices[1]
            && forget_indices[1] < prune_indices[0],
        "{label}: expected strict order plan < forget1 < forget2 < prune"
    );

    let chunk1: Vec<String> = collect_hex_ids(&entries[forget_indices[0]]);
    let chunk2: Vec<String> = collect_hex_ids(&entries[forget_indices[1]]);
    assert_eq!(
        chunk1.len(),
        1000,
        "{label}: first chunk must hold 1000 IDs"
    );
    assert_eq!(chunk2.len(), 5, "{label}: second chunk must hold 5 IDs");

    let set1: BTreeSet<String> = chunk1.into_iter().collect();
    let set2: BTreeSet<String> = chunk2.into_iter().collect();
    assert!(set1.is_disjoint(&set2), "{label}: chunks must be disjoint");
    let combined: BTreeSet<String> = set1.union(&set2).cloned().collect();
    assert_eq!(
        &combined, expected_set,
        "{label}: union of chunked IDs must match all 1005 plan IDs"
    );
}

/// AC-M8-547-3 (b): Destination maintenance over D-Bus chunks > 1,000 untagged removal IDs into
/// batches of 1,000 + remainder strictly before `prune`, verified in both the fake-restic
/// invocation log and `Run::commands()`.
#[test]
fn ac_m8_547_3_b_maintenance_untagged_retention_chunks_over_1000_ids() {
    run_isolated_test(
        "ac_m8_547_3_b_maintenance_untagged_retention_chunks_over_1000_ids",
        "KESTIC_M8_547_3_B_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let sub = "chunk1005";
            let work = root.join(sub);
            let repo_dir = work.join("repo");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            let (fake_restic, log_file, expected_ids) = write_chunking_fake_restic(&work);
            let expected_set: BTreeSet<String> = expected_ids.into_iter().collect();

            let mut dest = Destination::new("ChunkRepo", DestinationKind::Local { path: repo_dir })
                .expect("dest");
            dest.untagged_retention = UntaggedRetentionConfig {
                enabled: true,
                tag_filter: None,
                policy: RetentionPolicy {
                    keep_last: Some(KeepCount::Count(1)),
                    ..RetentionPolicy::empty()
                },
            };
            let dest_id = dest.id.clone();

            let secret_store = Arc::new(isolated_secret_store());
            secret_store
                .set_secret(
                    &dest_id,
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(strong_password()),
                )
                .expect("store repo secret");

            let (cfg_path, _state_dir) = daemon_paths(root, sub);
            let app_cfg = AppConfig {
                restic_provider: ResticProvider::Custom {
                    path: fake_restic.clone(),
                },
                destinations: vec![dest],
                ..Default::default()
            };
            save_config(&cfg_path, &app_cfg).expect("save config");

            let clock = Arc::new(TickClock::new(START));
            let bus_name = test_bus_name("Test.", "M8S547B");
            let mut opts = TestDaemonOpts::new(sub, &bus_name, &fake_restic, clock);
            opts.secret_store = Some(secret_store);
            opts.enable_monitors = false;
            opts.enable_scheduler = false;
            opts.set_restic_provider = false;
            let daemon = spawn_test_daemon(root, opts);

            let run_id = daemon
                .client
                .run_destination_maintenance(dest_id.as_str())
                .expect("start maintenance");
            let m_run = wait_for_run_finished(&daemon.client, &run_id, TIMEOUT);
            assert_eq!(m_run.status(), RunStatus::Ok);

            let cmd_entries: Vec<Vec<String>> =
                m_run.commands().iter().map(|c| c.args.clone()).collect();
            assert_chunk_sequence(&cmd_entries, &expected_set, "Run::commands()");

            let log_text = fs::read_to_string(&log_file).expect("read invocation log");
            let log_entries: Vec<Vec<String>> = log_text
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| l.split_whitespace().map(str::to_owned).collect())
                .collect();
            assert_chunk_sequence(&log_entries, &expected_set, "fake-restic invocation log");

            daemon.stop();
        },
    );
}
