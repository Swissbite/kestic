// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Helper rig for offscreen GUI smoke suites (`m1_gui_smoke`, `m2_gui_smoke`,
//! `m6_qt_animation_race_gui_smoke`) that run `kestic_core` backup setup before launching the
//! daemon and GUI.

use kestic_core::destination::credentials::BackendCredentials;
use kestic_test_support::restic_versions;
use kestic_test_support::runtime_dir::private_runtime_dir;
use kestic_test_support::tools;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Wrapped latest restic binary with `HOME`/`XDG_*` isolated under `CARGO_TARGET_TMPDIR`.
pub fn latest_restic() -> PathBuf {
    isolated_restic(
        &restic_versions::latest()
            .into_iter()
            .last()
            .expect("restic binary")
            .1,
        restic_versions::LABEL_LATEST,
    )
}

fn isolated_restic(real: &Path, tag: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("kestic-restic-isolation");
    let home = root.join("home");
    let run = root.join("run");
    for sub in ["home", "cfg", "data", "cache", "state", "run"] {
        std::fs::create_dir_all(root.join(sub)).expect("mkdir restic isolation dir");
    }
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700))
        .expect("chmod 0700 XDG_RUNTIME_DIR");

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
    if std::fs::read_to_string(&wrapper).is_ok_and(|existing| existing == script) {
        return wrapper;
    }
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let tmp = root.join(format!("{tag}-isolated.sh.{}.{n}", std::process::id()));
    tools::write_executable(&tmp, &script);
    std::fs::rename(&tmp, &wrapper).expect("install restic isolation wrapper");
    wrapper
}

/// Runs a real backup through `kestic_core` with the OS mountinfo and `HOME`.
pub fn execute_backup<F>(
    backup: &kestic_core::model::Backup,
    destination: &kestic_core::model::Destination,
    state_dir: &Path,
    runtime: &kestic_core::restic::ResticRuntime<'_>,
    cancel: Option<&kestic_core::restic::CancelHandle>,
    extra_env: &[(&str, &str)],
    on_event: F,
) -> Result<kestic_core::restic::ResticExecutionResult, kestic_core::backup::BackupRunError>
where
    F: FnMut(&kestic_core::restic::ResticStreamEvent) + Send,
{
    let home = kestic_core::mount::current_home_dir();
    let ctx = kestic_core::backup::BackupExecutionContext {
        state_dir,
        home_dir: home.as_deref(),
        inspector: &kestic_core::mount::SystemMountInspector,
        cancel,
        extra_env,
    };
    kestic_core::backup::execute_backup_with_inspector(backup, destination, runtime, &ctx, on_event)
}

/// Returns an isolated per-test `RESTIC_CACHE_DIR` inside `root`.
pub fn restic_cache_dir(root: &Path) -> PathBuf {
    let dir = root.join("restic-cache");
    std::fs::create_dir_all(&dir).expect("mkdir restic-cache");
    dir
}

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
    if std::fs::read_to_string(&script_path).is_ok_and(|existing| existing == script) {
        return script_path;
    }
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!("kestic-helper.{}.{n}", std::process::id()));
    tools::write_executable(&tmp, &script);
    std::fs::rename(&tmp, &script_path).expect("install kestic-helper");
    script_path
}

/// Owns the dependencies of a [`kestic_core::restic::ResticRuntime`] for pre-seeding smoke fixtures.
pub struct ResticRig {
    pub resolved: kestic_core::provider::ResolvedRestic,
    pub helper: PathBuf,
    pub store: kestic_core::secrets::FileSecretStore,
    pub clock: kestic_core::clock::FakeClock,
    pub cache_dir: PathBuf,
}

impl ResticRig {
    pub fn new(dir: &Path, restic_bin: &Path, now: time::OffsetDateTime) -> Self {
        let secrets_hex = dir.join("secrets.hex");
        Self {
            resolved: kestic_core::provider::check_binary_version(restic_bin)
                .expect("resolve restic"),
            helper: write_secret_get_helper(dir, &secrets_hex),
            store: kestic_core::secrets::FileSecretStore::new(&secrets_hex),
            clock: kestic_core::clock::FakeClock::new(now),
            cache_dir: restic_cache_dir(dir),
        }
    }

    pub fn runtime(&self) -> kestic_core::restic::ResticRuntime<'_> {
        kestic_core::restic::ResticRuntime {
            resolved: &self.resolved,
            kestic_binary: &self.helper,
            secret_store: &self.store,
            clock: &self.clock,
            cache_dir: Some(&self.cache_dir),
            runtime_dir: Some(private_runtime_dir()),
            ssh_config: None,
        }
    }

    pub fn local_repo(
        &self,
        name: &str,
        repo_dir: &Path,
    ) -> (kestic_core::model::Destination, String) {
        let repo =
            kestic_test_support::repo_template::copy_template_repo(&self.resolved.binary, repo_dir);
        let dest = kestic_core::model::Destination::new(
            name,
            kestic_core::model::DestinationKind::Local {
                path: repo_dir.to_path_buf(),
            },
        )
        .expect("local destination");
        kestic_core::destination::setup_destination(
            &dest,
            kestic_core::destination::DestinationSetupMode::ConnectExisting,
            &kestic_core::secrets::SecretValue::from_str_secret(&repo.password),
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
