// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Recovery-kit renewal, test dialog, reminder overview/settings, missing/blocked kit banners,
//! and password whitespace/control-character warning GUI smoke tests.

use crate::common;
use common::daemon_rig::{GuiSmokeRig, TestDaemon, TestDaemonOpts, spawn_test_daemon};
use common::fakes::{LockableSecretStore, StdFakes};
use common::fixtures::{add_local_backup, add_local_destination};
use common::isolation::latest_variant;
use common::key_flow::logging_restic;
use common::state_wait::{dest_summary, wait_for_state};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::clock::FakeClock;
use kestic_core::config::save_config;
use kestic_core::keys::list::KeyList;
use kestic_core::keys::recovery_kit::{
    kit_hint_snooze_path, kit_test_reminder_snooze_path, load_kit_test_reminder_snoozes,
    new_kit_passphrase,
};
use kestic_core::model::{ActiveRecoveryKit, Backup, Destination, DestinationKind, Source};
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::{KESTIC_BUS_NAME, KitActivation};
use kestic_test_support::config::load_config;
use kestic_test_support::delayed_daemon::DelayedDaemon;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use kestic_test_support::password::strong_password;
use kestic_test_support::repo_template::copy_template_repo_with_passwords;
use kestic_test_support::tools::write_executable;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use time::macros::datetime;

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
    daemon: TestDaemon,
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
        let daemon = spawn_test_daemon(root, TestDaemonOpts::on_request(SUB, &back, &wrapper));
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

/// AC-M9-478-5: `RecoveryKitPage.qml` test dialog across wide EN and narrow DE, verifying
/// passphrase hygiene, locked-while-running behaviour, outcomes, status update, and layout invariants.
#[test]
fn ac_m9_478_5_recovery_kit_test_dialog_gui_smoke() {
    run_isolated_test(
        "ac_m9_478_5_recovery_kit_test_dialog_gui_smoke",
        "KESTIC_M9_478_GUI_TEST_INNER",
        |root| {
            let variant = latest_variant();
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                let sub = format!("test-{layout}-{lang}");
                let work = root.join(&sub);
                fs::create_dir_all(&work).expect("work");
                let repo = work.join("repo");
                let gate = work.join("gate");
                let err_file = work.join("err");
                let daily_pw = strong_password();
                let kit_pw = new_kit_passphrase().expect("kit pw");
                let copied = copy_template_repo_with_passwords(
                    &variant.bin,
                    &repo,
                    &daily_pw,
                    Some(&kit_pw),
                );
                let k1 = copied.kit_key_id.expect("k1");

                let real_bin = variant.bin.display().to_string();
                let wrap = work.join("gated-restic");
                write_executable(
                    &wrap,
                    &format!(
                        "#!/usr/bin/env bash\n\
                         if [[ \"$*\" == *\"key list\"* && -f \"{err_file}\" ]]; then\n\
                           echo 'boom <b>&<img src=x>' >&2\n\
                           exit 1\n\
                         fi\n\
                         if [[ \"$*\" == *\"key list\"* && -f \"{gate}\" ]]; then\n\
                           while [[ -f \"{gate}\" ]]; do sleep 0.05; done\n\
                         fi\n\
                         exec \"{real_bin}\" \"$@\"\n",
                        err_file = err_file.display(),
                        gate = gate.display(),
                    ),
                );

                let store = Arc::new(LockableSecretStore::new(false));
                let clock = Arc::new(FakeClock::new(datetime!(2026-12-10 12:00:00 UTC)));
                let bus = kestic_daemon::dbus_api::KESTIC_BUS_NAME;
                let mut opts = TestDaemonOpts::new(&sub, bus, &wrap, clock);
                opts.enable_monitors = false;
                opts.enable_scheduler = false;
                opts.secret_store = Some(store.clone());
                let daemon = spawn_test_daemon(root, opts);

                let mut dest = Destination::new("KitTest", DestinationKind::Local { path: repo })
                    .expect("dest");
                dest.set_active_recovery_kit(
                    ActiveRecoveryKit {
                        key_id: k1.parse().expect("k1"),
                        created: Some("2026-11-01 10:00:00".to_owned()),
                        owner: Some("u@h".parse().expect("owner")),
                    },
                    None,
                );
                store
                    .set_secret(
                        &dest.id,
                        &SecretKind::Repo,
                        &SecretValue::from_str_secret(daily_pw.clone()),
                    )
                    .expect("secret");
                let mut cfg = load_config(&daemon.config_path).expect("cfg");
                cfg.destinations.push(dest.clone());
                save_config(&daemon.config_path, &cfg).expect("save cfg");
                daemon.stop();

                let mut opts2 = TestDaemonOpts::new(
                    &sub,
                    bus,
                    &wrap,
                    Arc::new(FakeClock::new(datetime!(2026-12-10 12:00:00 UTC))),
                );
                opts2.enable_monitors = false;
                opts2.enable_scheduler = false;
                opts2.secret_store = Some(store);
                let daemon2 = spawn_test_daemon(root, opts2);

                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("dbus");
                let gate_str = gate.display().to_string();
                let err_str = err_file.display().to_string();
                let out = format!("target/smoke-artifacts/m9-478-kit-test-{layout}-{lang}.png");
                SmokeContext {
                    kestic_bin: &find_kestic_binary(),
                    iso: &IsolatedEnv::adopt(&work),
                    dbus_addr: &dbus_addr,
                }
                .run_with_env(
                    "m9-478-kit-test",
                    layout,
                    lang,
                    &out,
                    &[],
                    &[
                        ("KESTIC_SMOKE_DEST_ID", dest.id.as_str()),
                        ("KESTIC_SMOKE_KIT_PW", &kit_pw),
                        ("KESTIC_SMOKE_DAILY_PW", &daily_pw),
                        ("KESTIC_SMOKE_GATE_FILE", &gate_str),
                        ("KESTIC_SMOKE_ERR_FILE", &err_str),
                    ],
                );
                daemon2.stop();
            }
        },
    );
}

/// AC-M9-478-6: Overview reminder with HTML-escaped name, direct navigation to test dialog,
/// `SettingsDialog` reminder interval combo, 30-day snooze file on "Later", and layout invariants.
#[test]
fn ac_m9_478_6_kit_reminder_overview_and_settings_gui_smoke() {
    run_isolated_test(
        "ac_m9_478_6_kit_reminder_overview_and_settings_gui_smoke",
        "KESTIC_M9_478_GUI_REM_INNER",
        |root| {
            let variant = latest_variant();
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                let sub = format!("rem-{layout}-{lang}");
                let work = root.join(&sub);
                fs::create_dir_all(&work).expect("work");
                let repo = work.join("repo");
                let src = work.join("src");
                fs::create_dir_all(&src).expect("src");
                fs::write(src.join("file.txt"), b"data").expect("write");

                let daily_pw = strong_password();
                let kit_pw = new_kit_passphrase().expect("kit pw");
                let copied = copy_template_repo_with_passwords(
                    &variant.bin,
                    &repo,
                    &daily_pw,
                    Some(&kit_pw),
                );
                let k1 = copied.kit_key_id.expect("k1");

                let store = Arc::new(LockableSecretStore::new(false));
                let bus = kestic_daemon::dbus_api::KESTIC_BUS_NAME;
                let mut opts = TestDaemonOpts::new(
                    &sub,
                    bus,
                    &variant.bin,
                    Arc::new(FakeClock::new(datetime!(2026-12-10 12:00:00 UTC))),
                );
                opts.enable_monitors = false;
                opts.enable_scheduler = false;
                opts.secret_store = Some(store.clone());
                let daemon = spawn_test_daemon(root, opts);

                let mut dest = Destination::new(
                    "NAS <b>&</b> <img src=x>",
                    DestinationKind::Local { path: repo },
                )
                .expect("dest");
                dest.set_active_recovery_kit(
                    ActiveRecoveryKit {
                        key_id: k1.parse().expect("k1"),
                        created: Some("2026-01-01 10:00:00".to_owned()),
                        owner: Some("u@h".parse().expect("owner")),
                    },
                    None,
                );
                let backup = Backup::new("Docs", Source::folder(&src), dest.id.clone()).expect("b");
                store
                    .set_secret(
                        &dest.id,
                        &SecretKind::Repo,
                        &SecretValue::from_str_secret(daily_pw),
                    )
                    .expect("secret");
                let mut cfg = load_config(&daemon.config_path).expect("cfg");
                cfg.recovery_kit_reminder_months = 6;
                cfg.destinations.push(dest.clone());
                cfg.backups.push(backup);
                save_config(&daemon.config_path, &cfg).expect("save cfg");
                daemon.stop();

                let mut opts2 = TestDaemonOpts::new(
                    &sub,
                    bus,
                    &variant.bin,
                    Arc::new(FakeClock::new(datetime!(2026-12-10 12:00:00 UTC))),
                );
                opts2.enable_monitors = false;
                opts2.enable_scheduler = false;
                opts2.secret_store = Some(store);
                let daemon2 = spawn_test_daemon(root, opts2);

                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("dbus");
                let cfg_dir = daemon2
                    .config_path
                    .parent()
                    .expect("config parent")
                    .display()
                    .to_string();
                let out = format!("target/smoke-artifacts/m9-478-kit-reminder-{layout}-{lang}.png");
                SmokeContext {
                    kestic_bin: &find_kestic_binary(),
                    iso: &IsolatedEnv::adopt(&work),
                    dbus_addr: &dbus_addr,
                }
                .run_with_env(
                    "m9-478-kit-reminder",
                    layout,
                    lang,
                    &out,
                    &[],
                    &[("KESTIC_SMOKE_CONFIG_DIR", &cfg_dir)],
                );

                // Verify snooze file was persisted with the active key ID.
                let state_dir = work.join("state/kestic");
                let snooze_path = kit_test_reminder_snooze_path(&state_dir);
                assert!(
                    snooze_path.exists(),
                    "Later must create kit-test-reminder-later.json at {snooze_path:?}"
                );
                let snoozes = load_kit_test_reminder_snoozes(&state_dir);
                let entry = snoozes
                    .get(dest.id.as_str())
                    .expect("snooze entry for dest");
                assert_eq!(entry.key_id, k1);
                daemon2.stop();
            }
        },
    );
}

fn snooze_file(root: &Path) -> PathBuf {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    kit_hint_snooze_path(&iso.state.join("kestic"))
}

fn s10_start(root: &Path) -> (TestDaemon, PathBuf) {
    let bin = latest_variant().bin;
    fs::create_dir_all(root.join(SUB)).expect("work dir");
    let daemon = spawn_test_daemon(root, TestDaemonOpts::on_request(SUB, KESTIC_BUS_NAME, &bin));
    (daemon, bin)
}

fn s10_smoke(root: &Path, scene: &str, (layout, lang): (&str, &str), env: &[(&str, &str)]) {
    super::run_smoke(
        root,
        scene,
        layout,
        lang,
        &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
        env,
    );
}

/// Shared `GuiSmokeRig` suite (contract review order: `ac_m6_10_1` runs first on an empty
/// daemon with no snooze file so `lookup(w, "kitHint")` matches `"<i>NAS & Co"`; `ac_m6_38_2`
/// then captures `config_before` immediately before `m6-forms-password-rule`):
/// - AC-M6-10-1: overview warns about a destination without a recovery kit, «Create Kit…» opens
///   its kit page, and «Later» snoozes the warning.
/// - AC-M6-38-2: password fields warn about edge whitespace and control characters on new-repo
///   forms while accepting them on existing-repo forms without saving anything.
#[test]
fn ac_m6_10_1_and_38_2_missing_kit_hint_and_password_warning() {
    run_isolated_test(
        "ac_m6_10_1_and_38_2_missing_kit_hint_and_password_warning",
        "KESTIC_M6_10_1_AND_38_2_INNER",
        |root| {
            let smoke_rig =
                GuiSmokeRig::start_with(root, datetime!(2026-12-01 10:00:00 UTC), |o| {
                    o.enable_scheduler = false;
                });
            let client = &smoke_rig.rig.daemon.client;
            let bin = &smoke_rig.rig.variant.bin;
            for (backup, layout_lang) in [
                ("<i>NAS & Co", ("wide", "en")),
                (
                    "External drive in the office with a rather long name",
                    ("narrow", "de"),
                ),
            ] {
                let fixture = add_local_backup(client, bin, root, SUB, backup, |_| {});
                s10_smoke(
                    root,
                    "m6-kit-hint",
                    layout_lang,
                    &[
                        ("KESTIC_SMOKE_DEST_ID", fixture.dest.id.as_str()),
                        ("KESTIC_SMOKE_KIT_NAME", &fixture.dest.name),
                    ],
                );
                client
                    .remove_backup(&fixture.backup_id_str)
                    .expect("remove the backup for the next scene");
                client
                    .remove_destination(fixture.dest.id.as_str())
                    .expect("remove the destination for the next scene");
            }

            let fixture = add_local_backup(client, bin, root, SUB, "Later", |_| {});
            assert!(
                !snooze_file(root).exists(),
                "nothing put off yet, also not by refreshing the overview"
            );
            s10_smoke(
                root,
                "m6-kit-hint-later",
                ("wide", "de"),
                &[
                    ("KESTIC_SMOKE_DEST_ID", fixture.dest.id.as_str()),
                    ("KESTIC_SMOKE_KIT_NAME", &fixture.dest.name),
                ],
            );
            let kept = fs::read_to_string(snooze_file(root)).expect("«Later» is kept");
            assert!(
                kept.contains(fixture.dest.id.as_str()),
                "«Later» is kept for this destination: {kept}"
            );

            let closed = add_local_backup(client, bin, root, SUB, "Closed", |_| {});
            s10_smoke(
                root,
                "m6-kit-hint-close",
                ("narrow", "en"),
                &[
                    ("KESTIC_SMOKE_DEST_ID", closed.dest.id.as_str()),
                    ("KESTIC_SMOKE_KIT_NAME", &closed.dest.name),
                ],
            );
            let kept = fs::read_to_string(snooze_file(root)).expect("× is kept");
            assert!(
                kept.contains(closed.dest.id.as_str()),
                "× puts the hint off like «Later»: {kept}"
            );

            // AC-M6-38-2: capture config_before immediately before running password-rule checks.
            let folder = root.join("new-repo");
            fs::create_dir_all(&folder).expect("folder");
            let config_before = fs::read(&smoke_rig.rig.daemon.config_path).expect("config");
            let folder_str = folder.to_string_lossy();
            for (layout, lang) in [("wide", "en"), ("narrow", "de")] {
                super::run_smoke(
                    root,
                    "m6-forms-password-rule",
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/m6-password-rule-wizard-{layout}-{lang}.png"),
                    &[
                        ("KESTIC_SMOKE_DEST_ID", closed.dest.id.as_str()),
                        ("KESTIC_SMOKE_FOLDER", &folder_str),
                    ],
                );
            }
            assert_eq!(
                fs::read(&smoke_rig.rig.daemon.config_path).expect("config"),
                config_before,
                "nothing saved"
            );
            smoke_rig.stop();
        },
    );
}

/// AC-M6-10-3 (a), (b): while the destination without a kit is unreachable, or restic rejects
/// its stored password (exit 12), the overview shows «Create Kit…» disabled with the reason.
#[test]
fn ac_m6_10_3_blocked_kit_in_overview() {
    run_isolated_test(
        "ac_m6_10_3_blocked_kit_in_overview",
        "KESTIC_AC_M6_10_3_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let (daemon, bin) = s10_start(root);
            let client = &daemon.client;

            let fixture = add_local_backup(client, &bin, root, SUB, "NAS", |_| {});
            let moved = fixture.repo_dir.with_extension("away");
            fs::rename(&fixture.repo_dir, &moved).expect("move the repository away");
            client.check_availability(true).expect("check");
            wait_for_state(client, Duration::from_secs(10), "unreachable", |s| {
                !dest_summary(s, &fixture.dest.id).availability.reachable
            });
            s10_smoke(
                root,
                "m6-kit-hint-blocked",
                ("wide", "en"),
                &[
                    ("KESTIC_SMOKE_DEST_ID", fixture.dest.id.as_str()),
                    ("KESTIC_SMOKE_KIT_NAME", &fixture.dest.name),
                    ("KESTIC_SMOKE_KIT_BLOCK", "unreachable"),
                ],
            );
            fs::rename(&moved, &fixture.repo_dir).expect("move the repository back");
            client.check_availability(true).expect("check");

            common::isolated_secret_store()
                .set_secret(
                    &fixture.dest.id,
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(strong_password()),
                )
                .expect("overwrite the stored password");
            client.start_backup(&fixture.backup_id_str).expect("start");
            wait_for_state(client, Duration::from_secs(60), "exit 12", |s| {
                let d = dest_summary(s, &fixture.dest.id);
                d.password_rejected && d.availability.reachable
            });
            s10_smoke(
                root,
                "m6-kit-hint-blocked",
                ("narrow", "de"),
                &[
                    ("KESTIC_SMOKE_DEST_ID", fixture.dest.id.as_str()),
                    ("KESTIC_SMOKE_KIT_NAME", &fixture.dest.name),
                    ("KESTIC_SMOKE_KIT_BLOCK", "password_rejected"),
                ],
            );
            daemon.stop();
        },
    );
}
