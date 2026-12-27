// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shared helpers for `daemon/tests/it/keys/`.

use crate::common;

use common::isolation::isolated_secret_store;
use kestic_core::keys::list::KeyList;
use kestic_core::model::{Destination, DestinationId, DestinationKind, RunStatus};
use kestic_core::restic::quote_shell;
use kestic_core::secrets::{SecretError, SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::KesticClient;
use kestic_test_support::tools::write_executable;
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

mod adopt;
mod change_password;
mod new_computer_connect;
mod old_daily_offer_and_guards;
mod read_only_and_whitespace;
mod recovery_kit_activate;
mod recovery_kit_renew_and_existing;
mod recovery_kit_test;
mod secret_service_and_passwords;

pub(super) fn restic_direct(
    bin: &Path,
    repo: &Path,
    password: &str,
    args: &[&str],
    dir: &Path,
) -> Output {
    fs::create_dir_all(dir).expect("mkdir direct");
    let pw_file = dir.join("direct.pw");
    fs::write(&pw_file, password).expect("write pw");
    fs::set_permissions(&pw_file, fs::Permissions::from_mode(0o600)).expect("chmod pw");
    let out = Command::new(bin)
        .arg("-r")
        .arg(repo)
        .arg("--password-file")
        .arg(&pw_file)
        .args(args)
        .env("RESTIC_CACHE_DIR", dir.join("cache"))
        .output()
        .expect("spawn restic");
    let _ = fs::remove_file(&pw_file);
    out
}

pub(super) fn repo_keys(bin: &Path, repo: &Path, password: &str, dir: &Path) -> KeyList {
    let out = restic_direct(bin, repo, password, &["key", "list", "--json"], dir);
    assert!(out.status.success());
    KeyList::parse(&String::from_utf8_lossy(&out.stdout)).expect("parse key list")
}

pub(super) fn write_meta_snapshot_raw(
    bin: &Path,
    repo: &Path,
    password: &str,
    backup_id: &str,
    payload: &[u8],
    time_str: &str,
    dir: &Path,
) {
    let pw_file = dir.join("meta.pw");
    fs::write(&pw_file, password).expect("write pw");
    fs::set_permissions(&pw_file, fs::Permissions::from_mode(0o600)).expect("chmod pw");
    let tag = format!("kestic-meta:{backup_id}");
    let mut child = Command::new(bin)
        .args([
            "-r",
            &repo.to_string_lossy(),
            "--password-file",
            &pw_file.to_string_lossy(),
            "backup",
            "--stdin",
            "--stdin-filename",
            "kestic-meta.json",
            "--tag",
            &tag,
            "--host",
            "other-host",
            "--time",
            time_str,
        ])
        .env("RESTIC_CACHE_DIR", dir.join("cache"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn restic");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(payload)
        .expect("write meta payload");
    let out = child.wait_with_output().expect("wait restic");
    let _ = fs::remove_file(&pw_file);
    assert!(out.status.success());
}

pub(super) fn local_dest(name: &str, repo: &Path) -> Destination {
    Destination::new(
        name,
        DestinationKind::Local {
            path: repo.to_path_buf(),
        },
    )
    .expect("local dest")
}

pub(super) struct LockOnSetStore {
    inner: common::TestSecretStore,
    locked_after_set: AtomicBool,
    lock_gets_once_triggered: bool,
}

impl LockOnSetStore {
    pub(super) fn new(lock_gets_once_triggered: bool) -> Self {
        Self {
            inner: isolated_secret_store(),
            locked_after_set: AtomicBool::new(false),
            lock_gets_once_triggered,
        }
    }
}

impl SecretStore for LockOnSetStore {
    fn set_secret(
        &self,
        _dest_id: &DestinationId,
        _kind: &SecretKind,
        _value: &SecretValue,
    ) -> Result<(), SecretError> {
        self.locked_after_set.store(true, Ordering::SeqCst);
        Err(SecretError::LockedOrPromptRequired(
            "locked during set_secret".into(),
        ))
    }

    fn get_secret(
        &self,
        dest_id: &DestinationId,
        kind: &SecretKind,
    ) -> Result<Option<SecretValue>, SecretError> {
        if self.lock_gets_once_triggered && self.locked_after_set.load(Ordering::SeqCst) {
            return Err(SecretError::LockedOrPromptRequired(
                "locked after set_secret".into(),
            ));
        }
        self.inner.get_secret(dest_id, kind)
    }

    fn delete_secret(&self, dest_id: &DestinationId, kind: &SecretKind) -> Result<(), SecretError> {
        self.inner.delete_secret(dest_id, kind)
    }
}

pub(super) fn stored_repo_password(dest_id: &str) -> Option<String> {
    let dest_id = DestinationId::parse(dest_id).expect("valid dest id");
    isolated_secret_store()
        .get_secret(&dest_id, &SecretKind::Repo)
        .expect("read repo secret")
        .and_then(|v| v.as_str().ok().map(str::to_owned))
}

pub(super) fn wait_daemon_idle(client: &KesticClient, what: &str) {
    wait_until_within(Duration::from_secs(90), what, || {
        client.get_state().is_ok_and(|s| {
            s.backups.iter().all(|b| !b.meta_pending)
                && s.destinations.iter().all(|d| !d.busy)
                && s.recent_runs
                    .iter()
                    .all(|r| !matches!(r.status(), RunStatus::Pending | RunStatus::Running))
        })
    });
}

pub(super) struct KeyWrapper {
    pub(super) path: PathBuf,
    pub(super) work: PathBuf,
}

impl KeyWrapper {
    pub(super) fn create(work: &Path, bin: &Path) -> Self {
        fs::create_dir_all(work).expect("mkdir wrapper work");
        let path = work.join("key-wrapper");
        let q = |name: &str| quote_shell(&work.join(name).to_string_lossy());
        let script = format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$*\" >> {calls}\n\
             [ -f {hook_any} ] && . {hook_any}\n\
             case \" $* \" in\n\
             \x20 *\" key add \"*)\n\
             \x20   [ -f {hook_add} ] && . {hook_add}\n\
             \x20   [ -f {fail_add} ] && {{ echo \"injected add error\" >&2; exit 1; }} ;;\n\
             \x20 *\" snapshots \"*) [ -f {hook_snaps} ] && . {hook_snaps} ;;\n\
             \x20 *\" key list \"*) [ -f {hook_list} ] && . {hook_list} ;;\n\
             \x20 *\" key remove \"*)\n\
             \x20   [ -f {hook_remove} ] && . {hook_remove}\n\
             \x20   [ -f {fail_remove} ] && {{ echo \"injected remove error\" >&2; exit 1; }} ;;\n\
             esac\n\
             exec {bin} \"$@\"\n",
            calls = q("calls.log"),
            hook_any = q("hook-any"),
            hook_add = q("hook-add"),
            fail_add = q("fail-add"),
            hook_snaps = q("hook-snaps"),
            hook_list = q("hook-list"),
            hook_remove = q("hook-remove"),
            fail_remove = q("fail-remove"),
            bin = quote_shell(&bin.to_string_lossy()),
        );
        write_executable(&path, &script);
        Self {
            path,
            work: work.to_path_buf(),
        }
    }

    pub(super) fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.work.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    pub(super) fn set_marker(&self, name: &str, content: &str) {
        fs::write(self.work.join(name), content).expect("write marker");
    }

    pub(super) fn clear_marker(&self, name: &str) {
        let _ = fs::remove_file(self.work.join(name));
    }
}
