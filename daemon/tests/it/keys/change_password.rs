// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! `ChangeRepositoryPassword` and `RemoveKey` (`M7-#386` / `FR-41a`) over D-Bus against real
//! restic.

use crate::common;

use common::daemon_rig::{TestDaemon, TestDaemonOpts, spawn_test_daemon};
use common::fixtures::add_local_destination;
use common::restic_spy::logging_restic;
use kestic_core::keys::list::{KeyId, KeyList};
use kestic_core::meta_snapshot::MetaDocument;
use kestic_core::model::{Destination, RunStatus};
use kestic_test_support::config::load_config;
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

mod claims;
mod failures_and_cleanup;
mod flows;

struct Rig {
    daemon: TestDaemon,
    bin: PathBuf,
    repo: PathBuf,
    work: PathBuf,
    dest: Destination,
    password: String,
}

impl Rig {
    fn start(root: &Path, sub: &str, bus: &str, bin: &Path, enable_meta: bool) -> Self {
        let work = root.join(sub);
        fs::create_dir_all(&work).expect("work dir");
        let wrapper = logging_restic(&work, bin);
        let daemon = spawn_test_daemon(
            root,
            TestDaemonOpts {
                enable_meta_snapshots: enable_meta,
                enable_scheduler: enable_meta,
                ..TestDaemonOpts::on_request(sub, bus, &wrapper)
            },
        );
        let repo = work.join("repo");
        let (dest, password) = add_local_destination(&daemon.client, bin, &repo, "Repo", |_| {});
        Self {
            daemon,
            bin: bin.to_path_buf(),
            repo,
            work,
            dest,
            password,
        }
    }

    fn id(&self) -> &str {
        self.dest.id.as_str()
    }

    fn restic(&self, password: &str, args: &[&str]) -> Output {
        let file = self.work.join("direct.pw");
        fs::write(&file, password).expect("pw file");
        let out = Command::new(&self.bin)
            .arg("-r")
            .arg(&self.repo)
            .arg("--password-file")
            .arg(&file)
            .args(args)
            .env("RESTIC_CACHE_DIR", self.work.join("cache"))
            .output()
            .expect("run restic");
        fs::remove_file(&file).expect("rm pw file");
        out
    }

    fn opens(&self, password: &str) -> Option<i32> {
        self.restic(password, &["snapshots", "--json", "--no-lock"])
            .status
            .code()
    }

    fn keys(&self, password: &str) -> KeyList {
        let out = self.restic(password, &["key", "list", "--json", "--no-lock"]);
        KeyList::parse(&String::from_utf8_lossy(&out.stdout)).expect("key list parses")
    }

    fn sorted_key_ids(&self, password: &str) -> Vec<String> {
        let mut ids: Vec<String> = self
            .keys(password)
            .entries()
            .iter()
            .map(|e| e.id.to_string())
            .collect();
        ids.sort();
        ids
    }

    fn saved(&self) -> Destination {
        load_config(&self.daemon.config_path)
            .expect("config")
            .destination(&self.dest.id)
            .cloned()
            .expect("destination")
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.work.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn fail(&self, marker: &str) {
        fs::write(self.work.join(marker), b"").expect("marker");
    }

    fn heal(&self, marker: &str) {
        let _ = fs::remove_file(self.work.join(marker));
    }
}

fn wait_meta_daily_key(
    bin: &Path,
    work: &Path,
    repo: &Path,
    password: &str,
    backup_id: &str,
    expected_key_id: &str,
) {
    let pw_file = work.join("meta-check.pw");
    fs::write(&pw_file, password).expect("pw");
    wait_until_within(
        Duration::from_secs(20),
        "meta rewritten with expected daily_key_id",
        || {
            let out = Command::new(bin)
                .args([
                    "-r",
                    repo.to_str().unwrap(),
                    "--password-file",
                    pw_file.to_str().unwrap(),
                    "snapshots",
                    "--json",
                    "--no-lock",
                    "--tag",
                    &format!("kestic-meta:{backup_id}"),
                ])
                .env("RESTIC_CACHE_DIR", work.join("cache"))
                .output()
                .expect("snapshots");
            let list: Vec<serde_json::Value> =
                serde_json::from_slice(&out.stdout).unwrap_or_default();
            let Some(snap_id) = list.last().and_then(|s| s["id"].as_str()) else {
                return false;
            };
            let dump = Command::new(bin)
                .args([
                    "-r",
                    repo.to_str().unwrap(),
                    "--password-file",
                    pw_file.to_str().unwrap(),
                    "dump",
                    "--no-lock",
                    snap_id,
                    "/kestic-meta.json",
                ])
                .env("RESTIC_CACHE_DIR", work.join("cache"))
                .output()
                .expect("dump");
            serde_json::from_slice::<MetaDocument>(&dump.stdout).is_ok_and(|doc| {
                doc.keys.daily_key_id.as_ref().map(KeyId::as_str) == Some(expected_key_id)
            })
        },
    );
    fs::remove_file(&pw_file).expect("rm");
}

fn wait_no_active_runs(daemon: &TestDaemon) {
    wait_until_within(Duration::from_secs(20), "no active runs on daemon", || {
        daemon.client.get_state().is_ok_and(|s| {
            s.destinations.iter().all(|d| !d.busy)
                && s.recent_runs
                    .iter()
                    .all(|r| !matches!(r.status(), RunStatus::Pending | RunStatus::Running))
        })
    });
}

fn wait_backup_ok(daemon: &TestDaemon, run_id: &str) {
    wait_until_within(Duration::from_secs(30), "backup ok", || {
        daemon
            .client
            .get_run_detail(run_id)
            .is_ok_and(|r| r.run.status() == RunStatus::Ok)
    });
}

fn sorted_key_ids_env(bin: &Path, repo: &Path, cache: &Path, pw: &str) -> Vec<String> {
    let out = Command::new(bin)
        .args([
            "-r",
            repo.to_str().unwrap(),
            "key",
            "list",
            "--json",
            "--no-lock",
        ])
        .env("RESTIC_PASSWORD", pw)
        .env("RESTIC_CACHE_DIR", cache)
        .output()
        .expect("key list");
    let mut ids: Vec<String> = KeyList::parse(&String::from_utf8_lossy(&out.stdout))
        .expect("parse")
        .entries()
        .iter()
        .map(|e| e.id.to_string())
        .collect();
    ids.sort();
    ids
}
