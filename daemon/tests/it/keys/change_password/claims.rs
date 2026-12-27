// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! `AC-M7-386-6` (a)-(b) and restart orphan-cleanup D-Bus integration tests with deterministic
//! multi-gate restic wrapper.

use super::super::wait_daemon_idle;
use super::{common, wait_no_active_runs};
use common::daemon_rig::{TestDaemon, TestDaemonOpts, spawn_test_daemon};
use common::fixtures::add_local_destination;
use common::isolation::{latest_variant, run_isolated_test};
use common::state_wait::assert_dbus_error_name;
use kestic_core::config::save_config;
use kestic_core::keys::files::{FlowKind, FlowRecord, KeyRuntimeDir};
use kestic_core::keys::list::{KeyId, KeyOwner};
use kestic_core::model::{Backup, Destination, PendingKeyRemoval, RunKind, RunStatus, Source};
use kestic_core::restic::quote_shell;
use kestic_core::restore::RestoreTarget;
use kestic_daemon::dbus_api::{BackendSecrets, RestoreRequest};
use kestic_i18n::codes::{RestoreOverwrite, ServiceErrorCode};
use kestic_test_support::config::load_config;
use kestic_test_support::password::strong_password;
use kestic_test_support::tools::write_executable;
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

fn write_multi_gate_restic(gate_dir: &Path, bin: &Path) -> PathBuf {
    let script = gate_dir.join("multi-gate-restic");
    write_executable(
        &script,
        &format!(
            "#!/bin/sh\n\
             hit() {{\n\
             \x20 touch \"$1\"\n\
             \x20 i=0; while [ ! -f \"$2\" ] && [ $i -lt 300 ]; do sleep 0.05; i=$((i+1)); done\n\
             }}\n\
             case \" $* \" in\n\
             \x20 *\" kestic-meta:\"*) [ -f {g}/arm-meta ] && hit {g}/in-meta {g}/rel-meta ;;\n\
             \x20 *\" backup \"*) [ -f {g}/arm-backup ] && hit {g}/in-backup {g}/rel-backup ;;\n\
             \x20 *\" forget \"*) if [ -f {g}/fail-forget-once ]; then rm -f {g}/fail-forget-once; echo 'unable to create lock in backend' >&2; exit 11; fi\n\
             \x20   [ -f {g}/arm-maint ] && hit {g}/in-maint {g}/rel-maint ;;\n\
             \x20 *\" key add \"*) [ -f {g}/arm-key ] && hit {g}/in-key {g}/rel-key ;;\n\
             \x20 *\" restore \"*) [ -f {g}/arm-restore ] && hit {g}/in-restore {g}/rel-restore ;;\n\
             esac\n\
             exec {bin} \"$@\"\n",
            g = quote_shell(&gate_dir.to_string_lossy()),
            bin = quote_shell(&bin.to_string_lossy()),
        ),
    );
    script
}

fn wait_gate_and_assert_change_err(
    daemon: &TestDaemon,
    dest_id: &str,
    gate_dir: &Path,
    name: &str,
    expected_err: &str,
) {
    let entered = gate_dir.join(format!("in-{name}"));
    let release = gate_dir.join(format!("rel-{name}"));
    wait_until_within(
        Duration::from_secs(15),
        &format!("entered {name} gate"),
        || entered.exists(),
    );
    let err = daemon
        .client
        .change_repository_password(dest_id, &strong_password())
        .expect_err(&format!("ChangeRepositoryPassword during {name} must fail"));
    assert_dbus_error_name(&err, expected_err);
    fs::write(&release, b"").expect("release");
}

fn clear_gate(gate_dir: &Path, name: &str) {
    for p in ["arm", "in", "rel"] {
        let _ = fs::remove_file(gate_dir.join(format!("{p}-{name}")));
    }
}

/// AC-M7-386-6 (a): `ChangeRepositoryPassword` fails with `AlreadyRunning` while Backup,
/// Maintenance, Meta, or KeyFlow holds Z, and with `RestoreRunning` while Restore holds Z.
fn verify_change_rejected_during_active_ops(
    daemon: &TestDaemon,
    gate_dir: &Path,
    dest: &Destination,
    backup_id: &str,
    bin: &Path,
    repo: &Path,
    old_pw: &str,
) -> String {
    let dest_id = dest.id.as_str();
    fs::write(gate_dir.join("arm-meta"), b"").expect("arm meta");
    wait_gate_and_assert_change_err(
        daemon,
        dest_id,
        gate_dir,
        "meta",
        "net.daester.Kestic.Error.AlreadyRunning",
    );
    wait_until_within(Duration::from_secs(15), "meta done", || {
        daemon.client.get_state().is_ok_and(|s| {
            s.recent_runs
                .iter()
                .any(|r| matches!(r.kind(), RunKind::Meta { .. }) && r.status() == RunStatus::Ok)
        })
    });
    clear_gate(gate_dir, "meta");

    fs::write(gate_dir.join("arm-backup"), b"").expect("arm backup");
    fs::write(gate_dir.join("fail-forget-once"), b"").expect("fail forget once");
    let run_id = daemon.client.start_backup(backup_id).expect("start backup");
    wait_gate_and_assert_change_err(
        daemon,
        dest_id,
        gate_dir,
        "backup",
        "net.daester.Kestic.Error.AlreadyRunning",
    );
    wait_until_within(Duration::from_secs(20), "backup done", || {
        daemon
            .client
            .get_run_detail(&run_id)
            .is_ok_and(|d| matches!(d.run.status(), RunStatus::Ok | RunStatus::Warning))
    });
    wait_no_active_runs(daemon);
    clear_gate(gate_dir, "backup");

    fs::write(gate_dir.join("arm-maint"), b"").expect("arm maint");
    let mut maint_id = String::new();
    wait_until_within(
        Duration::from_secs(15),
        "start maintenance after recheck",
        || match daemon.client.run_destination_maintenance(dest_id) {
            Ok(id) => {
                maint_id = id;
                true
            }
            Err(_) => false,
        },
    );
    wait_gate_and_assert_change_err(
        daemon,
        dest_id,
        gate_dir,
        "maint",
        "net.daester.Kestic.Error.AlreadyRunning",
    );
    wait_until_within(Duration::from_secs(20), "maintenance done", || {
        daemon
            .client
            .get_run_detail(&maint_id)
            .is_ok_and(|d| d.run.status() == RunStatus::Ok)
    });
    wait_no_active_runs(daemon);
    clear_gate(gate_dir, "maint");

    fs::write(gate_dir.join("arm-key"), b"").expect("arm key");
    let client_kit = daemon.client.clone();
    let d_id = dest_id.to_owned();
    let kit_handle = std::thread::spawn(move || {
        client_kit.activate_recovery_kit(&d_id, &strong_password(), true, "")
    });
    wait_gate_and_assert_change_err(
        daemon,
        dest_id,
        gate_dir,
        "key",
        "net.daester.Kestic.Error.AlreadyRunning",
    );
    kit_handle.join().expect("join").expect("kit finished");
    clear_gate(gate_dir, "key");

    let pw_file = gate_dir.join("snap.pw");
    fs::write(&pw_file, old_pw).expect("pw");
    let snaps_out = Command::new(bin)
        .args([
            "-r",
            repo.to_str().unwrap(),
            "--password-file",
            pw_file.to_str().unwrap(),
            "snapshots",
            "--json",
            "--no-lock",
        ])
        .env("RESTIC_CACHE_DIR", gate_dir.join("cache"))
        .output()
        .expect("snapshots");
    fs::remove_file(&pw_file).expect("rm");
    let snaps: Vec<serde_json::Value> = serde_json::from_slice(&snaps_out.stdout).expect("json");
    let snap_id = snaps
        .iter()
        .find(|s| {
            !s["tags"].as_array().is_some_and(|tags| {
                tags.iter()
                    .any(|t| t.as_str().is_some_and(|v| v.starts_with("kestic-meta:")))
            })
        })
        .and_then(|s| s["id"].as_str())
        .expect("backup snap id")
        .to_owned();

    let restore_dir = gate_dir.join("restore-a");
    fs::create_dir_all(&restore_dir).expect("mkdir");
    fs::write(gate_dir.join("arm-restore"), b"").expect("arm restore");
    let restore_run = daemon
        .client
        .start_restore(&RestoreRequest {
            destination_id: dest_id.to_owned(),
            snapshot_id: snap_id.clone(),
            selection: vec![],
            target: RestoreTarget::NewFolder {
                dir: restore_dir.to_string_lossy().into_owned(),
            },
            overwrite: RestoreOverwrite::Always,
            preview_id: None,
        })
        .expect("start restore");
    wait_gate_and_assert_change_err(
        daemon,
        dest_id,
        gate_dir,
        "restore",
        "net.daester.Kestic.Error.RestoreRunning",
    );
    wait_until_within(Duration::from_secs(20), "restore done", || {
        daemon
            .client
            .get_run_detail(&restore_run)
            .is_ok_and(|d| d.run.status() == RunStatus::Ok)
    });
    clear_gate(gate_dir, "restore");
    snap_id
}

/// AC-M7-386-6 (a)-(b) + Row 10 restart recovery: deterministic gate verifies `(a)` rejection
/// during Backup/Maintenance/Meta/KeyFlow (`AlreadyRunning`) & Restore (`RestoreRunning`), `(b)`
/// rejection of all concurrent mutations + `StartAllBackups` skipping Z + `StartRestore` waiting
/// until post-processing finishes, and restart cleanup of orphaned `pw-*` files.
#[test]
fn ac_m7_386_6_destination_claims_exclusivity_and_restart_recovery() {
    run_isolated_test(
        "ac_m7_386_6_destination_claims_exclusivity_and_restart_recovery",
        "KESTIC_M7_386_6_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("excl");
            fs::create_dir_all(&work).expect("work");
            let gate_restic = write_multi_gate_restic(&work, &variant.bin);

            let bus = "net.daester.KesticM7S386Excl";
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts {
                    enable_meta_snapshots: true,
                    enable_scheduler: true,
                    ..TestDaemonOpts::on_request("excl", bus, &gate_restic)
                },
            );
            let repo = work.join("repo");
            let (dest, old_pw) =
                add_local_destination(&daemon.client, &variant.bin, &repo, "Excl", |_| {});
            let src = work.join("src");
            fs::create_dir_all(&src).expect("src");
            fs::write(src.join("x.txt"), "data").expect("file");
            let backup =
                Backup::new("Docs", Source::folder(&src), dest.id.clone()).expect("backup");
            let backup_id = daemon.client.add_backup(&backup).expect("add backup");

            let snap_id = verify_change_rejected_during_active_ops(
                &daemon,
                &work,
                &dest,
                &backup_id,
                &variant.bin,
                &repo,
                &old_pw,
            );
            wait_daemon_idle(&daemon.client, "post-kit meta rewrite finished");

            let kit_id = load_config(&daemon.config_path)
                .expect("cfg")
                .destination(&dest.id)
                .and_then(|d| d.recovery_kit_key().map(str::to_owned))
                .expect("kit_id from step 4");
            let pending_kit_id = "ab".repeat(32);
            let cfg_path = daemon.config_path.clone();
            daemon.stop();
            let mut cfg = load_config(&cfg_path).expect("cfg");
            cfg.destinations
                .iter_mut()
                .find(|d| d.id == dest.id)
                .unwrap()
                .set_pending_kit_removal(PendingKeyRemoval {
                    key_id: KeyId::parse(pending_kit_id.clone()).expect("pending kit key id"),
                    owner: KeyOwner::parse("kestic@box").expect("owner"),
                    created: "2026-11-01 10:00:00".to_owned(),
                });
            save_config(&cfg_path, &cfg).expect("save pending kit");
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request("excl", "net.daester.KesticM7S386ExclB", &gate_restic),
            );

            verify_concurrent_calls_and_queued_restore(&ConcurrentCtx {
                daemon: &daemon,
                work: &work,
                dest: &dest,
                backup_id: &backup_id,
                old_pw: &old_pw,
                kit_id: &kit_id,
                pending_kit_id: &pending_kit_id,
                snap_id: &snap_id,
                bin: &variant.bin,
                repo: &repo,
            });
            verify_restart_orphan_cleanup(root, &dest, &variant.bin, daemon);
        },
    );
}

struct ConcurrentCtx<'a> {
    daemon: &'a TestDaemon,
    work: &'a Path,
    dest: &'a Destination,
    backup_id: &'a str,
    old_pw: &'a str,
    kit_id: &'a str,
    pending_kit_id: &'a str,
    snap_id: &'a str,
    bin: &'a Path,
    repo: &'a Path,
}

fn assert_concurrent_mutations_rejected(ctx: &ConcurrentCtx<'_>) {
    let daemon = ctx.daemon;
    let dest = ctx.dest;
    for bad_pw in ["", " bad"] {
        let err = daemon
            .client
            .change_repository_password(dest.id.as_str(), bad_pw)
            .expect_err("invalid password must fail with InvalidPassword even while claimed");
        assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidPassword");
    }

    let mut edited_dest = dest.clone();
    edited_dest.name = "Renamed".to_owned();
    let rev = daemon
        .client
        .get_state()
        .expect("state")
        .destinations
        .into_iter()
        .find(|d| d.destination.id == dest.id)
        .expect("dest")
        .revision;
    for (label, res) in [
        (
            "second ChangeRepositoryPassword",
            daemon
                .client
                .change_repository_password(dest.id.as_str(), &strong_password()),
        ),
        (
            "ActivateRecoveryKit",
            daemon.client.activate_recovery_kit(
                dest.id.as_str(),
                &strong_password(),
                true,
                ctx.kit_id,
            ),
        ),
        (
            "RemoveKey",
            daemon
                .client
                .remove_key(dest.id.as_str(), ctx.pending_kit_id),
        ),
        (
            "UpdateDestination",
            daemon
                .client
                .update_destination(
                    &edited_dest,
                    "connect",
                    "",
                    &BackendSecrets::default(),
                    false,
                    &rev,
                )
                .map(|_| ()),
        ),
        (
            "UpdateDestinationPassword",
            daemon
                .client
                .update_destination_password(dest.id.as_str(), ctx.old_pw),
        ),
        (
            "StartBackup",
            daemon.client.start_backup(ctx.backup_id).map(|_| ()),
        ),
        (
            "StartBackupOverride",
            daemon
                .client
                .start_backup_override(ctx.backup_id)
                .map(|_| ()),
        ),
        (
            "RunDestinationMaintenance",
            daemon
                .client
                .run_destination_maintenance(dest.id.as_str())
                .map(|_| ()),
        ),
        (
            "UnlockDestination",
            daemon
                .client
                .unlock_destination(dest.id.as_str())
                .map(|_| ()),
        ),
        (
            "RemoveDestination",
            daemon.client.remove_destination(dest.id.as_str()),
        ),
    ] {
        let err = res.expect_err(label);
        assert_dbus_error_name(&err, "net.daester.Kestic.Error.AlreadyRunning");
    }
    let adopt_err = daemon
        .client
        .adopt_backups(dest.id.as_str(), &["aaaaaaaa"])
        .expect_err("AdoptBackups during ChangeRepositoryPassword must fail");
    assert_eq!(
        adopt_err.code(),
        ServiceErrorCode::AlreadyRunning,
        "(b) AdoptBackups returns AlreadyRunning"
    );
}

fn verify_concurrent_calls_and_queued_restore(ctx: &ConcurrentCtx<'_>) {
    let daemon = ctx.daemon;
    let work = ctx.work;
    let dest = ctx.dest;
    fs::write(work.join("arm-key"), b"").expect("arm key");
    let client_bg = daemon.client.clone();
    let dest_id = dest.id.as_str().to_owned();
    let new_pw_bg = strong_password();
    let new_pw_check = new_pw_bg.clone();
    let handle =
        std::thread::spawn(move || client_bg.change_repository_password(&dest_id, &new_pw_bg));

    wait_until_within(Duration::from_secs(10), "entered key add gate", || {
        work.join("in-key").exists()
    });

    let state_while_held = daemon.client.get_state().expect("state while held");
    assert!(
        state_while_held
            .destinations
            .iter()
            .find(|d| d.destination.id == dest.id)
            .expect("dest summary")
            .busy,
        "(b) destination summary busy is true while ChangeRepositoryPassword holds gate"
    );

    assert_concurrent_mutations_rejected(ctx);

    let all = daemon.client.start_all_backups().expect("start all");
    assert!(
        all.started_run_ids.is_empty(),
        "(b) StartAllBackups skips Z"
    );
    assert!(
        all.queued_backup_ids.is_empty(),
        "(b) StartAllBackups does not queue Z"
    );
    assert!(
        all.skipped.iter().any(|s| s.backup_id == ctx.backup_id),
        "(b) StartAllBackups skips Z: {:?}",
        all.skipped
    );

    let restore_b_dir = work.join("restore-b");
    fs::create_dir_all(&restore_b_dir).expect("mkdir");
    let queued_restore_id = daemon
        .client
        .start_restore(&RestoreRequest {
            destination_id: dest.id.as_str().to_owned(),
            snapshot_id: ctx.snap_id.to_owned(),
            selection: vec![],
            target: RestoreTarget::NewFolder {
                dir: restore_b_dir.to_string_lossy().into_owned(),
            },
            overwrite: RestoreOverwrite::Always,
            preview_id: None,
        })
        .expect("(b) StartRestore queues during ChangeRepositoryPassword");
    assert_eq!(
        daemon
            .client
            .get_run_detail(&queued_restore_id)
            .expect("detail")
            .run
            .status(),
        RunStatus::Pending,
        "(b) queued restore waits while ChangeRepositoryPassword runs"
    );

    fs::write(work.join("rel-key"), b"").expect("release");
    handle
        .join()
        .expect("join")
        .expect("ChangeRepositoryPassword finishes");
    clear_gate(work, "key");
    wait_until_within(
        Duration::from_secs(20),
        "queued restore runs to Ok after ChangeRepositoryPassword",
        || {
            daemon
                .client
                .get_run_detail(&queued_restore_id)
                .is_ok_and(|d| d.run.status() == RunStatus::Ok)
        },
    );
    let state_after_restore = daemon.client.get_state().expect("state after restore");
    assert!(
        !state_after_restore
            .destinations
            .iter()
            .find(|d| d.destination.id == dest.id)
            .expect("dest summary")
            .busy,
        "(b) destination summary busy is false once ChangeRepositoryPassword and queued restore finish"
    );
    let saved = load_config(&daemon.config_path)
        .expect("cfg")
        .destination(&dest.id)
        .cloned()
        .expect("dest");
    assert_eq!(saved.daily_key_pending_removal, None);
    assert!(
        Command::new(ctx.bin)
            .args([
                "-r",
                ctx.repo.to_str().unwrap(),
                "snapshots",
                "--json",
                "--no-lock"
            ])
            .env("RESTIC_PASSWORD", &new_pw_check)
            .env("RESTIC_CACHE_DIR", work.join("cache"))
            .status()
            .expect("snapshots")
            .success(),
        "(b) new password active after restore"
    );
}

fn verify_restart_orphan_cleanup(root: &Path, dest: &Destination, bin: &Path, daemon: TestDaemon) {
    let rt_dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("rt"));
    let key_rt = KeyRuntimeDir::open(Some(rt_dir.as_os_str())).expect("key rt");
    let orphan_pw = key_rt.password_dir().join("pw-4294967294-deadbeef");
    let live_pw = key_rt
        .password_dir()
        .join(format!("pw-{}-keep", std::process::id()));
    fs::write(&orphan_pw, "stale").expect("orphan");
    let rec = FlowRecord {
        kind: FlowKind::ChangePassword,
        destination_id: dest.id.as_str().to_owned(),
        before_ids: vec![],
        new_id: None,
        started: "2026-12-09T07:00:00Z".to_owned(),
        pid: 4_294_967_294,
    };
    fs::write(
        rt_dir
            .join("kestic/key-flows")
            .join(format!("key-flow-{}.json", dest.id.as_str())),
        serde_json::to_vec(&rec).expect("json"),
    )
    .expect("write record");
    daemon.stop();
    // Write the live-PID sentinel after stopping the in-process daemon so shutdown's own-PID
    // cleanup does not remove it before restart runs orphaned-file cleanup.
    fs::write(&live_pw, "live").expect("live");

    let restarted = spawn_test_daemon(
        root,
        TestDaemonOpts::on_request("excl", "net.daester.KesticM7S386Restart", bin),
    );
    assert!(
        !orphan_pw.exists(),
        "Row 10: orphaned pw-* file cleaned at daemon start"
    );
    assert!(
        live_pw.exists(),
        "Row 10: live-PID pw-* file preserved at daemon start"
    );
    let saved = load_config(&restarted.config_path)
        .expect("cfg")
        .destination(&dest.id)
        .cloned()
        .expect("dest");
    assert_eq!(saved.daily_key_pending_removal, None);
    let _ = fs::remove_file(&live_pw);
    assert!(restarted.client.get_state().is_ok());
    restarted.stop();
}
