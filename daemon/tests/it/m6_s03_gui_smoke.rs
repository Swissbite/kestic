// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S03 against an in-process daemon on an isolated session bus with real restic: «Renew Kit…»
//! on the recovery kit page asks first and changes nothing when cancelled, the new kit carries
//! the warning for its file, and a renewal whose old key stays offers to invalidate the old kit
//! (offscreen, English and German, wide and narrow).

use crate::common;

use common::key_flow::logging_restic;
use common::m3::{
    M3Daemon, M3DaemonOpts, StdFakes, add_local_destination, latest_variant, spawn_m3_daemon,
};
use common::run_isolated_test;
use kestic_core::keys::list::KeyList;
use kestic_core::model::Destination;
use kestic_daemon::dbus_api::{KESTIC_BUS_NAME, KitActivation};
use kestic_test_support::config::load_config;
use kestic_test_support::delayed_daemon::DelayedDaemon;
use kestic_test_support::password::strong_password;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const SUB: &str = "gui";
const HOLD_CAP: Duration = Duration::from_secs(30);

fn smoke(root: &Path, scene: &str, (layout, lang): (&str, &str), env: &[(&str, &str)]) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(
        scene,
        layout,
        lang,
        &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
        &[],
        env,
    );
}

/// The daemon behind the logging restic wrapper, on the bus name the GUI connects to.
struct Rig {
    daemon: M3Daemon,
    _stand_in: DelayedDaemon,
    bin: PathBuf,
    work: PathBuf,
}

/// One destination of the rig with its repository and stored password.
struct Repo {
    dest: Destination,
    path: PathBuf,
    password: String,
}

impl Rig {
    fn start(root: &Path) -> Self {
        let bin = latest_variant().bin;
        let work = root.join(SUB);
        fs::create_dir_all(&work).expect("work dir");
        let wrapper = logging_restic(&work, &bin);
        let back = format!("{KESTIC_BUS_NAME}.Real");
        let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request(SUB, &back, &wrapper));
        let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
        let hold_file = work.join("hold-gate");
        let _stand_in =
            DelayedDaemon::start_gated(&dbus_addr, KESTIC_BUS_NAME, &back, move |member, _| {
                if matches!(member, "ActivateRecoveryKit" | "RemoveKey") {
                    DelayedDaemon::hold_until_removed(&hold_file, HOLD_CAP);
                }
            });
        Self {
            daemon,
            _stand_in,
            bin,
            work,
        }
    }

    /// Adds the destination `name` and activates the kit `passphrase` on it.
    fn destination_with_kit(&self, name: &str, passphrase: &str) -> Repo {
        let path = self.work.join(format!("repo-{name}"));
        let (dest, password) =
            add_local_destination(&self.daemon.client, &self.bin, &path, name, |_| {});
        assert!(
            matches!(
                self.daemon
                    .client
                    .activate_kit(dest.id.as_str(), passphrase, ""),
                KitActivation::Active
            ),
            "the first kit of {name}"
        );
        Repo {
            dest,
            path,
            password,
        }
    }

    /// The exit code of `args` on `repo` with `password` (from a 0600 file that is removed
    /// afterwards), and its standard output.
    fn restic(&self, repo: &Path, password: &str, args: &[&str]) -> (Option<i32>, String) {
        let file = self.work.join("direct.pw");
        fs::write(&file, password).expect("password file");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("mode");
        let out = Command::new(&self.bin)
            .arg("-r")
            .arg(repo)
            .arg("--password-file")
            .arg(&file)
            .args(args)
            .env("RESTIC_CACHE_DIR", self.work.join("cache"))
            .output()
            .expect("run restic");
        fs::remove_file(&file).expect("remove password file");
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    }

    fn key_ids(&self, repo: &Repo) -> Vec<String> {
        let (_, out) = self.restic(&repo.path, &repo.password, &["key", "list", "--json"]);
        let mut ids: Vec<String> = KeyList::parse(&out)
            .expect("key list")
            .entries()
            .iter()
            .map(|e| e.id.as_str().to_owned())
            .collect();
        ids.sort();
        ids
    }

    fn saved(&self, repo: &Repo) -> Destination {
        load_config(&self.daemon.config_path)
            .expect("config")
            .destination(&repo.dest.id)
            .cloned()
            .expect("destination")
    }

    /// The restic calls the daemon made so far, one line of arguments each.
    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.work.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

/// AC-M6-03-3 (a), (b) and AC-M6-03-4 (a): «Renew Kit…» opens a question that (a) names the
/// consequence «Das bisherige Wiederherstellungs-Kit wird ungültig»; (b) «Cancel» and Escape
/// change nothing: no `key add`, the same keys and the same configuration. Confirming shows the
/// new kit with the warning for its file (AC-M6-03-4 (a)); cancelling there changes nothing
/// either.
#[test]
fn ac_m6_03_3_renew_asks_and_cancel_changes_nothing() {
    run_isolated_test(
        "ac_m6_03_3_renew_asks_and_cancel_changes_nothing",
        "KESTIC_M6_03_GUI_CANCEL_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = Rig::start(root);
            let repo = rig.destination_with_kit("NAS", &strong_password());
            let keys_before = rig.key_ids(&repo);
            let saved_before = rig.saved(&repo);
            for layout_lang in [("wide", "en"), ("narrow", "de")] {
                let calls_before = rig.calls().len();
                smoke(
                    root,
                    "m6-kit-renew-cancel",
                    layout_lang,
                    &[("KESTIC_SMOKE_DEST_ID", repo.dest.id.as_str())],
                );
                assert!(
                    !rig.calls()[calls_before..]
                        .iter()
                        .any(|c| c.contains("key add")),
                    "(b) no key add after cancelling ({layout_lang:?})"
                );
                assert_eq!(
                    rig.key_ids(&repo),
                    keys_before,
                    "(b) the same keys ({layout_lang:?})"
                );
                assert_eq!(
                    rig.saved(&repo),
                    saved_before,
                    "(b) the same configuration ({layout_lang:?})"
                );
            }
            rig.daemon.stop();
        },
    );
}

/// A renewal through the page whose `key remove` fails: the page says that the new kit is active
/// and the old one still opens the backups, holds back «Renew Kit…» and offers «Invalidate Earlier Kit
/// Now…»; while the removal still fails, the page says so, and once the cause is gone, that
/// removes the old key. The repository then has the stored
/// key and the new kit only, the old passphrase no longer opens it, and nothing stays due.
#[test]
fn renewal_with_kept_old_kit_offers_to_invalidate_it() {
    run_isolated_test(
        "renewal_with_kept_old_kit_offers_to_invalidate_it",
        "KESTIC_M6_03_GUI_KEPT_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = Rig::start(root);
            let marker = rig.work.join("fail-remove");
            for (index, layout_lang) in [("wide", "en"), ("narrow", "de")].into_iter().enumerate() {
                let old_kit = strong_password();
                let repo = rig.destination_with_kit(&format!("Disk {index}"), &old_kit);
                let k1 = rig
                    .saved(&repo)
                    .recovery_kit_key()
                    .map(str::to_owned)
                    .expect("K1 recorded");
                fs::write(&marker, b"").expect("marker");
                smoke(
                    root,
                    "m6-kit-renew-kept",
                    layout_lang,
                    &[
                        ("KESTIC_SMOKE_DEST_ID", repo.dest.id.as_str()),
                        ("KESTIC_SMOKE_FAIL_REMOVE", &marker.to_string_lossy()),
                        (
                            "KESTIC_SMOKE_HOLD_FILE",
                            &rig.work.join("hold-gate").to_string_lossy(),
                        ),
                    ],
                );
                let saved = rig.saved(&repo);
                let k2 = saved
                    .recovery_kit_key()
                    .map(str::to_owned)
                    .expect("K2 recorded");
                assert_ne!(k2, k1, "the new kit is recorded ({layout_lang:?})");
                assert_eq!(
                    saved.pending_kit_removal(),
                    None,
                    "nothing due ({layout_lang:?})"
                );
                let keys = rig.key_ids(&repo);
                assert_eq!(
                    keys.len(),
                    2,
                    "the stored key and the new kit ({layout_lang:?}): {keys:?}"
                );
                assert!(keys.contains(&k2), "the new kit stays ({layout_lang:?})");
                assert!(!keys.contains(&k1), "the old kit is gone ({layout_lang:?})");
                assert_eq!(
                    rig.restic(&repo.path, &old_kit, &["snapshots", "--json"]).0,
                    Some(12),
                    "the old passphrase no longer opens ({layout_lang:?})"
                );
            }
            rig.daemon.stop();
        },
    );
}
