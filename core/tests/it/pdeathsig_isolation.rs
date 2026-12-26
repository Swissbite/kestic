// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S65 (#140): crate/spec/docs invariants for `kestic-pdeathsig` and `PR_SET_PDEATHSIG`.

use kestic_core::backup::{BackupExecutionContext, execute_ephemeral_backup_dry_run};
use kestic_core::clock::FakeClock;
use kestic_core::model::ExcludeRules;
use kestic_core::mount::FakeMountInspector;
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::ResticRuntime;
use kestic_core::secrets::InMemorySecretStore;
use kestic_pdeathsig::arm_sigterm;
use kestic_test_support::process::KillOnDrop;
use kestic_test_support::tools::write_executable;
use kestic_test_support::wait::wait_until_within;
use kestic_test_support::workspace::workspace_root;
use rustix::process::{Pid, Signal, kill_process};
use semver::Version;
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;
use time::macros::datetime;

fn read_repo_file(rel: &str) -> String {
    let path = workspace_root().join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// AC-M6-65-3 (a/b/c/d): verifies `pdeathsig` crate isolation, single `unsafe` block,
/// `#![forbid(unsafe_code)]` in `core`, crate-list sync, and updated spec/docs boundaries.
#[test]
fn ac_m6_65_3_crate_and_docs_checks() {
    let core_lib = read_repo_file("core/src/lib.rs");
    assert!(
        core_lib.contains("#![forbid(unsafe_code)]"),
        "kestic-core must keep #![forbid(unsafe_code)]"
    );

    let pdeath_toml = read_repo_file("pdeathsig/Cargo.toml");
    assert!(
        pdeath_toml.contains("publish = false"),
        "pdeathsig must set publish = false"
    );
    assert!(
        pdeath_toml.contains("[lints]\nworkspace = true"),
        "pdeathsig must inherit workspace lints"
    );
    let parsed: toml::Value = toml::from_str(&pdeath_toml).expect("parse pdeathsig/Cargo.toml");
    let deps = parsed["dependencies"]
        .as_table()
        .expect("pdeathsig [dependencies]");
    assert_eq!(deps.len(), 1, "pdeathsig must depend only on rustix");
    assert!(
        deps.contains_key("rustix"),
        "pdeathsig dependency must be rustix"
    );

    let pdeath_lib = read_repo_file("pdeathsig/src/lib.rs");
    let prod_part = pdeath_lib
        .split("#[cfg(test)]")
        .next()
        .expect("production part");
    assert_eq!(
        prod_part.matches("unsafe {").count(),
        1,
        "pdeathsig production code must have exactly one unsafe block"
    );
    assert_eq!(
        prod_part.matches("unsafe extern \"C\" {").count(),
        1,
        "pdeathsig production code must declare exactly one unsafe extern \"C\" block"
    );
    assert!(
        prod_part.matches("// SAFETY:").count() >= 2,
        "every unsafe block in pdeathsig must carry a // SAFETY: comment"
    );
    let unsafe_body = prod_part
        .split("cmd.pre_exec")
        .nth(1)
        .expect("pre_exec block");
    let set_pos = unsafe_body
        .find("set_parent_process_death_signal")
        .expect("pdeathsig must call set_parent_process_death_signal");
    let getppid_pos = unsafe_body
        .find("getppid")
        .expect("pdeathsig must call getppid");
    assert!(
        set_pos < getppid_pos,
        "set_parent_process_death_signal must precede getppid() race check"
    );
    let sigpipe_pos = unsafe_body
        .find("signal(Signal::PIPE.as_raw(), SIG_IGN)")
        .expect("pdeathsig must ignore SIGPIPE in pre_exec");
    assert!(
        getppid_pos < sigpipe_pos,
        "SIGPIPE ignore must follow getppid() race check in pre_exec"
    );

    for rel in [
        "scripts/check-file-sizes.sh",
        "scripts/test-check-file-sizes.sh",
        "core/tests/it/deb_packaging/binary_hardening.rs",
        "core/tests/it/spec_verhalten_sync.rs",
        "docs/spec/architecture.md",
    ] {
        let text = read_repo_file(rel);
        assert!(
            text.contains("pdeathsig"),
            "{rel} must list workspace crate pdeathsig"
        );
    }

    let restic_spec = read_repo_file("docs/spec/restic-integration.md");
    assert!(
        !restic_spec.contains("no `PR_SET_PDEATHSIG`") && !restic_spec.contains("no process group"),
        "restic-integration.md must not contain stale no-PR_SET_PDEATHSIG/no-process-group claim"
    );
    assert!(
        restic_spec.contains("setuid")
            && restic_spec.contains("SIG_IGN")
            && restic_spec.contains("signal-hook")
            && restic_spec.contains("FUSE"),
        "restic-integration.md must document setuid/file-cap, SIG_IGN/no-SIGKILL, signal-hook window, and FUSE boundaries"
    );

    let readme = read_repo_file("README.md");
    assert!(
        !readme.contains("Background service crash")
            && readme.contains("background service terminates unexpectedly"),
        "README.md must document unexpected service termination instead of the old crash limitation"
    );

    let kl_en = read_repo_file("site/src/content/docs/reference/known-limitations.md");
    assert!(
        !kl_en.contains("Background service crash")
            && kl_en.contains("Unexpected background service exit")
            && kl_en.contains("busy mount"),
        "EN known-limitations.md must document unexpected exit and remaining busy-mount/hung-process limits"
    );
    let kl_de = read_repo_file("site/src/content/docs/de/reference/known-limitations.md");
    assert!(
        !kl_de.contains("Absturz des Hintergrunddienstes")
            && kl_de.contains("Unerwartetes Beenden des Hintergrunddienstes")
            && kl_de.contains("Einhängepunkt"),
        "DE known-limitations.md must document unexpected exit and remaining limits"
    );
}

/// Issue #784 (3a–3d): public docs and manual-acceptance truthfulness checks (EN/DE 1:1 parity).
#[test]
fn issue_784_v0_10_0_docs_truthfulness() {
    let rel_v010 = read_repo_file("docs/releases/v0.10.0.md");
    assert!(
        !rel_v010.contains("an optional reminder if a drive stays unplugged")
            && rel_v010.contains("a configurable reminder (default: 14 days)"),
        "(3b) docs/releases/v0.10.0.md must describe unplugged reminder as configurable (default: 14 days)"
    );
    assert!(
        !rel_v010.contains("if a process hangs, any remaining local lock can still be unlocked")
            && rel_v010.contains("SIGTERM")
            && rel_v010.contains("once the process has exited"),
        "(3a) docs/releases/v0.10.0.md must state stale local lock unlock works once the process has exited"
    );

    let readme = read_repo_file("README.md");
    assert!(
        !readme.contains("or a process hangs, stale local locks can be unlocked")
            && readme.contains("once the process has exited"),
        "(3a) README.md must not claim hanging processes can be unlocked while still running"
    );

    let kl_en = read_repo_file("site/src/content/docs/reference/known-limitations.md");
    assert!(
        kl_en.contains("SIGTERM") && kl_en.contains("still running"),
        "(3a) EN known-limitations.md must explain unlock waits until a local lock-holding process has exited"
    );
    let kl_de = read_repo_file("site/src/content/docs/de/reference/known-limitations.md");
    assert!(
        kl_de.contains("SIGTERM") && kl_de.contains("verweigert Kestic das Entsperren"),
        "(3a) DE known-limitations.md must explain unlock waits until a local lock-holding process has exited"
    );

    let en_ts = read_repo_file("site/src/i18n/en.ts");
    assert!(
        !en_ts.contains("clean child lock release on unexpected"),
        "(3a) site/src/i18n/en.ts must soften unqualified crash lock-release claims"
    );
    let de_ts = read_repo_file("site/src/i18n/de.ts");
    assert!(
        !de_ts.contains("saubere Sperrfreigabe bei"),
        "(3a) site/src/i18n/de.ts must soften unqualified crash lock-release claims"
    );

    let manual = read_repo_file("docs/spec/manual-acceptance.md");
    assert!(
        manual.contains("- [x] **AC-M6-65-real**")
            && manual.contains("SIGPIPE")
            && manual.contains("Verified live on `v0.9.3-next.20`"),
        "(3c) manual-acceptance.md must align AC-M6-65-real with AC-M6-65-1 while preserving [x] verification note"
    );

    let dest_en = read_repo_file("site/src/content/docs/guides/destinations.md");
    assert!(
        !dest_en.contains("Once all work on the drive finishes")
            && dest_en.contains("Different drive connected"),
        "(3d) EN guides/destinations.md must clarify RemovableBackupFinished trigger and UUID mismatch protection"
    );
    let dest_de = read_repo_file("site/src/content/docs/de/guides/destinations.md");
    assert!(
        !dest_de.contains("Sobald alle Arbeiten auf dem Laufwerk abgeschlossen sind")
            && dest_de.contains("Anderes Laufwerk angeschlossen"),
        "(3d) DE guides/destinations.md must clarify RemovableBackupFinished trigger and UUID mismatch protection"
    );

    let ts_en = read_repo_file("site/src/content/docs/troubleshooting/index.md");
    assert!(
        ts_en.contains("Different drive connected"),
        "(3d) EN troubleshooting/index.md must include USB UUID mismatch entry"
    );
    let ts_de = read_repo_file("site/src/content/docs/de/troubleshooting/index.md");
    assert!(
        ts_de.contains("Anderes Laufwerk angeschlossen"),
        "(3d) DE troubleshooting/index.md must include USB UUID mismatch entry"
    );
}

/// AC-M6-65-1 (a): when the parent process is killed with `SIGKILL`, a child armed with
/// `kestic_pdeathsig::arm_sigterm` receives `SIGTERM`.
#[test]
fn ac_m6_65_1_a_parent_sigkill_sends_sigterm_to_child() {
    const HELPER_ENV: &str = "KESTIC_PDEATHSIG_TEST_CHILD_LOG";
    if let Ok(log_path) = std::env::var(HELPER_ENV) {
        let pid_path = format!("{log_path}.pid");
        let script = format!(
            "trap 'echo SIGTERM > {log_path}; exit 0' TERM; echo $$ > {pid_path}; while :; do sleep 0.05; done",
        );
        let mut cmd = Command::new("sh");
        cmd.args(["-c", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        arm_sigterm(&mut cmd);
        let mut child = cmd.spawn().expect("spawn grandchild");
        let _ = child.wait();
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let log_path = dir.path().join("sig.log");
    let pid_path = dir.path().join("sig.log.pid");
    let exe = std::env::current_exe().expect("current_exe");

    let mut helper_cmd = Command::new(exe);
    helper_cmd
        .args([
            "--exact",
            "pdeathsig_isolation::ac_m6_65_1_a_parent_sigkill_sends_sigterm_to_child",
            "--nocapture",
        ])
        .env(HELPER_ENV, &log_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let helper = KillOnDrop::spawn(&mut helper_cmd, "ac_m6_65_1_a helper");

    wait_until_within(Duration::from_secs(5), "grandchild pid file", || {
        pid_path.exists()
    });
    let child_pid = i32::try_from(helper.id())
        .ok()
        .and_then(Pid::from_raw)
        .expect("helper pid");
    kill_process(child_pid, Signal::KILL).expect("SIGKILL helper");
    drop(helper);

    wait_until_within(Duration::from_secs(5), "grandchild SIGTERM", || {
        fs::read_to_string(&log_path).is_ok_and(|s| s.lines().any(|l| l.trim() == "SIGTERM"))
    });
}

/// AC-M6-65-1 (a): ephemeral dry-run `restic init` routes through `ChildRegistry` and receives
/// `SIGTERM` when the parent process dies via `SIGKILL`.
#[test]
fn ac_m6_65_1_dry_run_init_stops_on_parent_sigkill() {
    const HELPER_ENV: &str = "KESTIC_PDEATHSIG_DRY_RUN_DIR";
    if let Ok(root) = std::env::var(HELPER_ENV) {
        let root = Path::new(&root);
        let src = root.join("src");
        let rt_dir = root.join("rt");
        let state_dir = root.join("state");
        fs::create_dir_all(&src).expect("mkdir src");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&rt_dir)
            .expect("mkdir rt 0700");
        fs::create_dir_all(&state_dir).expect("mkdir state");

        let fake_restic = root.join("fake-restic.sh");
        let sig_log = root.join("init.sig");
        let started = root.join("init.started");
        let script = format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"init\" ]; then\n\
               trap 'echo SIGTERM > {}; exit 0' TERM\n\
               echo started > {}\n\
               while :; do sleep 0.05; done\n\
             fi\n\
             exit 0\n",
            sig_log.display(),
            started.display(),
        );
        write_executable(&fake_restic, &script);

        let resolved = ResolvedRestic {
            binary: fake_restic,
            version: Version::new(0, 18, 0),
        };
        let secrets = InMemorySecretStore::default();
        let clock = FakeClock::new(datetime!(2026-12-01 08:00:00 UTC));
        let inspector = FakeMountInspector::default();
        let runtime = ResticRuntime {
            resolved: &resolved,
            kestic_binary: Path::new("/nonexistent/kestic"),
            secret_store: &secrets,
            clock: &clock,
            cache_dir: None,
            runtime_dir: Some(&rt_dir),
            ssh_config: None,
        };
        let ctx = BackupExecutionContext {
            state_dir: &state_dir,
            home_dir: None,
            inspector: &inspector,
            cancel: None,
            extra_env: &[],
        };
        let _ = execute_ephemeral_backup_dry_run(
            &src,
            ExcludeRules::default(),
            None,
            &runtime,
            &ctx,
            |_| {},
        );
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let exe = std::env::current_exe().expect("current_exe");
    let mut helper_cmd = Command::new(exe);
    helper_cmd
        .args([
            "--exact",
            "pdeathsig_isolation::ac_m6_65_1_dry_run_init_stops_on_parent_sigkill",
            "--nocapture",
        ])
        .env(HELPER_ENV, dir.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let helper = KillOnDrop::spawn(&mut helper_cmd, "dry-run init helper");

    let started = dir.path().join("init.started");
    let sig_log = dir.path().join("init.sig");
    wait_until_within(Duration::from_secs(5), "dry-run init started", || {
        started.exists()
    });

    let helper_pid = i32::try_from(helper.id())
        .ok()
        .and_then(Pid::from_raw)
        .expect("helper pid");
    kill_process(helper_pid, Signal::KILL).expect("SIGKILL helper");
    drop(helper);

    wait_until_within(
        Duration::from_secs(5),
        "dry-run init received SIGTERM",
        || fs::read_to_string(&sig_log).is_ok_and(|s| s.lines().any(|l| l.trim() == "SIGTERM")),
    );
}
