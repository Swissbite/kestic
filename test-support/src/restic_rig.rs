// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shared restic test rig for `core` and `daemon` integration tests: isolated restic wrapper,
//! `kestic secret get` helper, `RESTIC_CACHE_DIR`, and [`ResticRig`].

use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use kestic_core::backup::{
    BackupDryRunResult, BackupExecutionContext, BackupRunError, execute_backup_dry_run_with,
    execute_backup_with_inspector,
};
use kestic_core::clock::{FakeClock, OffsetDateTime};
use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::destination::{DestinationSetupMode, setup_destination};
use kestic_core::model::{Backup, Destination, DestinationKind};
use kestic_core::mount::{SystemMountInspector, current_home_dir};
use kestic_core::provider::{ResolvedRestic, check_binary_version};
use kestic_core::restic::{CancelHandle, ResticExecutionResult, ResticRuntime, ResticStreamEvent};
use kestic_core::secrets::{FileSecretStore, SecretStore, SecretValue};

use crate::repo_template::copy_template_repo;
use crate::restic_versions;
use crate::runtime_dir::private_runtime_dir;
use crate::tools;

/// The wrapped latest restic binary with `HOME`/`XDG_*` isolated below `isolation_root`.
pub fn latest_restic(isolation_root: &Path) -> PathBuf {
    isolated_restic(
        isolation_root,
        &restic_versions::latest()
            .into_iter()
            .last()
            .expect("restic binary")
            .1,
        restic_versions::LABEL_LATEST,
    )
}

/// Writes (once, atomically) a shell wrapper that points `HOME`, `XDG_CONFIG_HOME`,
/// `XDG_DATA_HOME`, `XDG_CACHE_HOME`, `XDG_STATE_HOME` and `XDG_RUNTIME_DIR` at a temp tree below
/// `isolation_root` and then `exec`s the real restic binary (same PID, signals unchanged).
pub fn isolated_restic(isolation_root: &Path, real: &Path, tag: &str) -> PathBuf {
    let root = isolation_root.join("kestic-restic-isolation");
    let home = root.join("home");
    let run = root.join("run");
    for sub in ["home", "cfg", "data", "cache", "state", "run"] {
        fs::create_dir_all(root.join(sub)).expect("mkdir restic isolation dir");
    }
    fs::set_permissions(&run, fs::Permissions::from_mode(0o700))
        .expect("chmod 0700 XDG_RUNTIME_DIR");

    // Override a variable only while it still has the value of the test process (or is unset):
    // tests that hand restic an explicit `HOME` (portable `$HOME` exclude tests) keep theirs.
    let mut script = String::from("#!/bin/sh\n");
    let vars: [(&str, PathBuf); 6] = [
        ("HOME", home),
        ("XDG_CONFIG_HOME", root.join("cfg")),
        ("XDG_DATA_HOME", root.join("data")),
        ("XDG_CACHE_HOME", root.join("cache")),
        ("XDG_STATE_HOME", root.join("state")),
        ("XDG_RUNTIME_DIR", run),
    ];
    for (name, isolated) in &vars {
        let inherited = env::var(name).unwrap_or_default();
        script.push_str(&format!(
            "case \"${{{name}:-}}\" in '{inherited}'|'') export {name}='{isolated}' ;; esac\n",
            isolated = isolated.display()
        ));
    }
    script.push_str(&format!("exec '{}' \"$@\"\n", real.display()));
    let wrapper = root.join(format!("{tag}-isolated.sh"));
    if fs::read_to_string(&wrapper).is_ok_and(|existing| existing == script) {
        return wrapper;
    }
    // Tests of one binary run in parallel threads: each writes its own temp file.
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let tmp = root.join(format!("{tag}-isolated.sh.{}.{n}", std::process::id()));
    tools::write_executable(&tmp, &script);
    fs::rename(&tmp, &wrapper).expect("install restic isolation wrapper");
    wrapper
}

/// Runs a real backup through the production path with the OS mountinfo and `HOME`
/// (the `BackupExecutionContext` the daemon builds, minus its injected inspector).
pub fn execute_backup<F>(
    backup: &Backup,
    destination: &Destination,
    state_dir: &Path,
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
    on_event: F,
) -> Result<ResticExecutionResult, BackupRunError>
where
    F: FnMut(&ResticStreamEvent) + Send,
{
    let home = current_home_dir();
    let ctx = BackupExecutionContext {
        state_dir,
        home_dir: home.as_deref(),
        inspector: &SystemMountInspector,
        cancel,
        extra_env,
    };
    execute_backup_with_inspector(backup, destination, runtime, &ctx, on_event)
}

/// Dry-run counterpart of [`execute_backup`] (production `execute_backup_dry_run_with`).
pub fn execute_backup_dry_run<F>(
    backup: &Backup,
    destination: &Destination,
    state_dir: &Path,
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
    on_event: F,
) -> Result<BackupDryRunResult, BackupRunError>
where
    F: FnMut(&ResticStreamEvent) + Send,
{
    let home = current_home_dir();
    let ctx = BackupExecutionContext {
        state_dir,
        home_dir: home.as_deref(),
        inspector: &SystemMountInspector,
        cancel,
        extra_env,
    };
    execute_backup_dry_run_with(backup, destination, runtime, &ctx, on_event)
}

/// Writes (atomically) an executable script emulating `kestic secret get <dest-id> [kind]` backed
/// by a `FileSecretStore` hex file.
pub fn write_secret_get_helper(dir: &Path, secrets_hex_path: &Path) -> PathBuf {
    let script_path = dir.join("kestic-helper");
    let script = format!(
        r#"#!/usr/bin/env python3
import sys, pathlib
if len(sys.argv) < 3 or sys.argv[1] != "secret" or sys.argv[2] != "get":
    sys.exit(2)
target = sys.argv[3] if len(sys.argv) > 3 else ""
kind = sys.argv[4] if len(sys.argv) > 4 else "repo"
p = pathlib.Path({path:?})
if not p.exists():
    sys.exit(1)
for line in p.read_text(encoding="utf-8").splitlines():
    if "=" not in line:
        continue
    key, hex_val = line.strip().split("=", 1)
    if key == target + ":" + kind:
        sys.stdout.write(bytes.fromhex(hex_val).decode("utf-8"))
        sys.exit(0)
sys.exit(1)
"#,
        path = secrets_hex_path.to_string_lossy()
    );
    if fs::read_to_string(&script_path).is_ok_and(|existing| existing == script) {
        return script_path;
    }
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!("kestic-helper.{}.{n}", std::process::id()));
    tools::write_executable(&tmp, &script);
    fs::rename(&tmp, &script_path).expect("install kestic-helper");
    script_path
}

/// Returns an isolated per-test `RESTIC_CACHE_DIR` inside `root` so tests never write to
/// `~/.cache/restic`.
pub fn restic_cache_dir(root: &Path) -> PathBuf {
    let dir = root.join("restic-cache");
    fs::create_dir_all(&dir).expect("mkdir restic-cache");
    dir
}

/// Owns everything a [`ResticRuntime`] borrows: the resolved binary, the `kestic secret get`
/// helper, a file secret store, a fake clock and a private restic cache.
pub struct ResticRig {
    pub resolved: ResolvedRestic,
    pub helper: PathBuf,
    pub store: FileSecretStore,
    pub clock: FakeClock,
    pub cache_dir: PathBuf,
}

impl ResticRig {
    /// Builds the rig below `dir` for `restic_bin` with the fake clock set to `now`.
    pub fn new(dir: &Path, restic_bin: &Path, now: OffsetDateTime) -> Self {
        let secrets_hex = dir.join("secrets.hex");
        Self {
            resolved: check_binary_version(restic_bin).expect("resolve restic"),
            helper: write_secret_get_helper(dir, &secrets_hex),
            store: FileSecretStore::new(&secrets_hex),
            clock: FakeClock::new(now),
            cache_dir: restic_cache_dir(dir),
        }
    }

    pub fn runtime(&self) -> ResticRuntime<'_> {
        self.runtime_with(&self.resolved)
    }

    /// Runtime of this rig that runs `resolved` (e.g. a spy wrapper) instead of its own binary.
    pub fn runtime_with<'a>(&'a self, resolved: &'a ResolvedRestic) -> ResticRuntime<'a> {
        ResticRuntime {
            resolved,
            kestic_binary: &self.helper,
            secret_store: &self.store,
            clock: &self.clock,
            cache_dir: Some(&self.cache_dir),
            runtime_dir: Some(private_runtime_dir()),
            ssh_config: None,
        }
    }

    /// Copies a prepared repository to `repo_dir` (own generated password, own repository ID)
    /// and connects it as local destination `name` through the production setup path
    /// (`ConnectExisting`, which stores the password in this rig's secret store). Returns the
    /// destination and its password.
    pub fn local_repo(&self, name: &str, repo_dir: &Path) -> (Destination, String) {
        let repo = copy_template_repo(&self.resolved.binary, repo_dir);
        let dest = Destination::new(
            name,
            DestinationKind::Local {
                path: repo_dir.to_path_buf(),
            },
        )
        .expect("local destination");
        setup_destination(
            &dest,
            DestinationSetupMode::ConnectExisting,
            &SecretValue::from_str_secret(&repo.password),
            &BackendCredentials::none(),
            &self.runtime(),
        )
        .unwrap_or_else(|e| {
            panic!(
                "connecting the local repository {} with {} failed: {e}",
                repo_dir.display(),
                self.resolved.binary.display()
            )
        });
        (dest, repo.password)
    }
}

/// Lightweight owner of a fake clock, helper path, and private runtime directory for tests that
/// supply their own `ResolvedRestic` and `SecretStore` (e.g. `InMemorySecretStore`,
/// `LockableSecretStore`, or a fake restic script).
pub struct TempResticEnv {
    pub kestic_binary: PathBuf,
    pub clock: FakeClock,
    pub runtime_dir: PathBuf,
    pub cache_dir: Option<PathBuf>,
    pub ssh_config: Option<PathBuf>,
}

impl TempResticEnv {
    /// Default test environment rooted at `dir`, with the fake clock set to `now`.
    pub fn new(dir: &Path, now: OffsetDateTime) -> Self {
        Self {
            kestic_binary: dir.join("kestic"),
            clock: FakeClock::new(now),
            runtime_dir: private_runtime_dir().to_path_buf(),
            cache_dir: None,
            ssh_config: None,
        }
    }

    pub fn runtime<'a>(
        &'a self,
        resolved: &'a ResolvedRestic,
        secret_store: &'a dyn SecretStore,
    ) -> ResticRuntime<'a> {
        ResticRuntime {
            resolved,
            kestic_binary: &self.kestic_binary,
            secret_store,
            clock: &self.clock,
            cache_dir: self.cache_dir.as_deref(),
            runtime_dir: Some(&self.runtime_dir),
            ssh_config: self.ssh_config.as_deref(),
        }
    }
}
