// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shared helpers for `daemon/tests/it/keys/`.

use crate::common;

use common::isolation::isolated_secret_store;
use kestic_core::keys::list::KeyList;
use kestic_core::model::{Destination, DestinationId, DestinationKind};
use kestic_core::secrets::{SecretKind, SecretStore};
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};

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

pub(super) fn stored_repo_password(dest_id: &str) -> Option<String> {
    let dest_id = DestinationId::parse(dest_id).expect("valid dest id");
    isolated_secret_store()
        .get_secret(&dest_id, &SecretKind::Repo)
        .expect("read repo secret")
        .and_then(|v| v.as_str().ok().map(str::to_owned))
}
