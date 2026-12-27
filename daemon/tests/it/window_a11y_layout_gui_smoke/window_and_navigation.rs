// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Window editors, menus, About page, i18n checks, conflict detection, error-help links,
//! keyboard shortcuts, system-settings links, and remaining Show Command sites.

use crate::common;
use common::daemon_rig::DaemonRig;
use common::fakes::{FakeSetup, StdFakes};
use common::isolation::latest_variant;
use common::state_wait::{UpdateNow, backup_summary, wait_for_state};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::config::{AppConfig, save_config};
use kestic_core::model::{
    Backup, BackupId, Destination, ResticProvider, RunConditions, RunStatus, Schedule,
};
use kestic_daemon::dbus_api::{BackendSecrets, KESTIC_BUS_NAME};
use kestic_test_support::config::load_config;
use kestic_test_support::gui::{DaemonProcessGuard, IsolatedEnv, PrivateDbusGuard, SmokeContext};
use kestic_test_support::tools::built_catalog;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use time::macros::datetime;

fn run_m3_gui_smoke_with_env(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    screenshot_rel: &str,
    extra_env: &[(&str, &str)],
) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(scenario, layout, lang, screenshot_rel, &[], extra_env);
}

fn run_m3_gui_smoke_ephemeral(root: &Path, scenario: &str, layout: &str, lang: &str) {
    run_m3_gui_smoke_ephemeral_with_env(root, scenario, layout, lang, &[]);
}

fn run_m3_gui_smoke_ephemeral_with_env(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    extra_env: &[(&str, &str)],
) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_ephemeral_with_env(scenario, layout, lang, &[], extra_env);
}

/// Notification, StatusNotifierWatcher, UPower and NetworkManager fakes (active network
/// `HomeWifi`) every GUI smoke daemon needs on the session bus.
fn gui_fakes(on_battery: bool, known_networks: &[&str]) -> StdFakes {
    StdFakes::start_with(FakeSetup {
        on_battery,
        active_network: Some("HomeWifi"),
        known_networks,
        ..FakeSetup::default()
    })
}

/// Daemon on the real bus name the GUI process connects to, in the sandbox `root` itself.
fn start_rig(root: &Path, start: time::OffsetDateTime, enable_scheduler: bool) -> DaemonRig {
    DaemonRig::start_on(root, &latest_variant(), "", KESTIC_BUS_NAME, start, |o| {
        o.enable_scheduler = enable_scheduler;
    })
}

fn smoke_artifact(name: &str, layout: &str, lang: &str) -> String {
    format!("target/smoke-artifacts/m3-{name}-{layout}-{lang}.png")
}

fn saved_backup(rig: &DaemonRig, id: &BackupId) -> Backup {
    load_config(&rig.daemon.config_path)
        .expect("load config")
        .backups
        .into_iter()
        .find(|b| &b.id == id)
        .expect("saved backup present")
}

/// One editor fixture: a single default backup (daily 12:00, AC power + network) on a vault
/// with the known networks `HomeWifi` and `OfficeWifi`.
fn editor_env(root: &Path) -> (DaemonRig, StdFakes, Destination, BackupId) {
    let fakes = gui_fakes(false, &["HomeWifi", "OfficeWifi"]);
    let rig = start_rig(root, datetime!(2026-12-01 10:00:00 UTC), false);
    let dest = rig.add_destination("Editor Vault", |_| {});
    let id = rig.add_backup_to(&dest, "Documents", |_| {}).id;
    (rig, fakes, dest, id)
}

/// Consolidated `editor_env` behavioral/a11y suite on one shared `editor_env`:
/// - AC-M3-14-4 / AC-M3-14-6: backup pause menu offers four choices and works by keyboard.
/// - Finding 2.3: singular list headers (`1 Backup`, `1 Destination`) and remove hint.
/// - Settings dialog: monitoring and notification controls persist.
/// - Editor guard: covers pages above the editor and window close (`[Save]` persists excludes).
/// - AC-M0-11-8: Ctrl+Shift+B in backup detail starts «Back Up Now» (overview starts nothing).
#[test]
fn m3_editor_env_menu_settings_guard_and_shortcut_suite() {
    run_isolated_test(
        "m3_editor_env_menu_settings_guard_and_shortcut_suite",
        "KESTIC_M3_GUI_PAUSE_MENU_INNER",
        |root| {
            let (rig, _fakes, _dest, id) = editor_env(root);

            for lang in ["en", "de"] {
                run_m3_gui_smoke_ephemeral(root, "m3-pause-menu-keyboard", "wide", lang);
                run_m3_gui_smoke_ephemeral(
                    root,
                    "m3-singular-counts-and-remove-hint",
                    "wide",
                    lang,
                );
            }

            run_m3_gui_smoke_ephemeral(root, "m3-settings-monitoring", "wide", "en");
            let saved = load_config(&rig.daemon.config_path).expect("load config");
            assert_eq!(saved.default_overdue_threshold, 4);
            assert!(!saved.notifications.on_overdue);

            run_m3_gui_smoke_ephemeral(root, "m3-editor-guard-paths", "wide", "en");
            assert!(
                saved_backup(&rig, &id).excludes.exclude_caches,
                "(b) [Save] in the prompt persisted the edited exclude rules"
            );

            run_m3_gui_smoke_ephemeral(root, "m3-backup-now-shortcut", "wide", "en");
            rig.daemon.stop();
        },
    );
}

#[test]
fn every_page_shows_simple_texts_in_the_gui_language() {
    run_isolated_test(
        "every_page_shows_simple_texts_in_the_gui_language",
        "KESTIC_M3_GUI_ALL_PAGES_INNER",
        |root| {
            let (rig, _fakes, _dest, _id) = editor_env(root);
            let catalog =
                kestic_test_support::po::catalog(&kestic_test_support::workspace::workspace_root());
            let english_with_translation: std::collections::HashSet<&str> = catalog
                .iter()
                .filter(|e| !e.msgid().is_empty())
                .filter(|e| e.german().iter().any(|de| !e.english().contains(de)))
                .flat_map(|e| e.english().iter().map(String::as_str))
                .collect();
            for lang in ["en", "de"] {
                let dump = root.join(format!("texts-{lang}.tsv"));
                run_m3_gui_smoke_with_env(
                    root,
                    "m3-all-pages-texts",
                    "wide",
                    lang,
                    &smoke_artifact("all-pages", "wide", lang),
                    &[("KESTIC_SMOKE_TEXT_DUMP", dump.to_str().expect("utf-8 path"))],
                );
                let raw = fs::read_to_string(&dump).expect("read text dump");
                fs::copy(
                    &dump,
                    kestic_test_support::workspace::workspace_root().join(format!(
                        "target/smoke-artifacts/m3-all-pages-texts-{lang}.tsv"
                    )),
                )
                .expect("keep text dump as artifact");
                let texts: Vec<(&str, String)> = raw
                    .lines()
                    .filter_map(|l| l.split_once('\t'))
                    .map(|(page, t)| (page, t.replace("\\n", "\n")))
                    .collect();
                let pages: std::collections::HashSet<&str> =
                    texts.iter().map(|(p, _)| *p).collect();
                assert_eq!(pages.len(), 21, "{lang}: every page recorded: {pages:?}");
                if lang == "de" {
                    let english: Vec<_> = texts
                        .iter()
                        .filter(|(_, t)| english_with_translation.contains(t.as_str()))
                        .collect();
                    assert!(
                        english.is_empty(),
                        "(a) English texts in the German window: {english:#?}"
                    );
                }
                let long: Vec<_> = texts
                    .iter()
                    .filter(|(_, t)| !super::language::long_sentences(t).is_empty())
                    .collect();
                assert!(
                    long.is_empty(),
                    "(b) {lang}: sentences longer than {} words: {long:#?}",
                    super::language::MAX_WORDS_PER_SENTENCE
                );
                let jargon: Vec<_> = texts
                    .iter()
                    .filter(|(_, t)| !super::language::jargon(t).is_empty())
                    .collect();
                assert!(
                    jargon.is_empty(),
                    "(c) {lang}: technical words: {jargon:#?}"
                );
            }
            rig.daemon.stop();
        },
    );
}

fn build_env() -> [(&'static str, &'static str); 2] {
    [
        ("KESTIC_SMOKE_VERSION", kestic_daemon::daemon_version()),
        ("KESTIC_SMOKE_COMMIT", kestic_daemon::build_commit()),
    ]
}

/// GUI with a daemon that has neither a destination nor a backup.
fn empty_env(root: &Path) -> (DaemonRig, StdFakes) {
    let fakes = gui_fakes(false, &[]);
    let rig = start_rig(root, datetime!(2026-12-01 10:00:00 UTC), false);
    (rig, fakes)
}

/// AC-M1-13-8: the ☰ button of the main menu, in the wide and the narrow window, (a) is
/// visible at the right end of the header with a name for screen readers; (b) a mouse click
/// opens the menu with «Configure Kestic…», «Handbook», «Export Diagnostics…», and
/// «About Kestic»; (c) «About Kestic» opens the About page; (d) with the
/// keyboard alone Tab reaches the button, Space opens the menu, the arrow keys reach «About
/// Kestic» and Return opens it; (e) Escape closes the menu; (f) Ctrl+Shift+, opens the
/// settings. The C++ scene checks each statement; screenshots of the open menu and the About
/// page per layout and language.
#[test]
fn ac_m1_13_8_main_menu_button_works_with_mouse_and_keyboard() {
    run_isolated_test(
        "ac_m1_13_8_main_menu_button_works_with_mouse_and_keyboard",
        "KESTIC_M1_MAIN_MENU_INNER",
        |root| {
            let (rig, _fakes) = empty_env(root);
            for (layout, lang) in [("wide", "en"), ("wide", "de"), ("narrow", "en")] {
                run_m3_gui_smoke_with_env(
                    root,
                    "m3-main-menu",
                    layout,
                    lang,
                    &smoke_artifact("main-menu", layout, lang),
                    &build_env(),
                );
                let about_sidecar_path = kestic_test_support::gui::workspace_root().join(format!(
                    "target/smoke-artifacts/m3-about-{layout}-{lang}.json"
                ));
                let about_raw = std::fs::read_to_string(&about_sidecar_path)
                    .expect("AC-M7-509-2 (b): m3-about sibling sidecar json exists");
                let about_val: serde_json::Value =
                    serde_json::from_str(&about_raw).expect("AC-M7-509-2 (b): valid about json");
                assert!(
                    about_val["dynamic_regions"]
                        .as_array()
                        .is_some_and(|arr| arr.iter().any(|r| r["name"] == "commit_sha")),
                    "AC-M7-509-2 (b): m3-about sibling annotates commit_sha: {about_val}"
                );
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M1-13-9: «About Kestic» with a background service of another build shows (a) the hint
/// to reopen Kestic, (b) a clean commit as a link to its GitHub page and (c) a `-dirty` commit
/// as text without a link. Started from the tray (`--show-about`), (d) the About window opens and
/// (e) in German shows Kirigami's own texts in German too (the menu path is checked by the
/// AC-M1-13-8 scene).
#[test]
fn ac_m1_13_9_about_page_links_commits_and_flags_another_build() {
    run_isolated_test(
        "ac_m1_13_9_about_page_links_commits_and_flags_another_build",
        "KESTIC_M1_ABOUT_BUILDS_INNER",
        |root| {
            let (rig, _fakes) = empty_env(root);
            for lang in ["en", "de"] {
                run_m3_gui_smoke_ephemeral_with_env(
                    root,
                    "m3-about-builds-differ",
                    "wide",
                    lang,
                    &build_env(),
                );
            }
            let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let kestic_bin = find_kestic_binary();
            let smoke = kestic_test_support::gui::SmokeContext {
                kestic_bin: &kestic_bin,
                iso: &iso,
                dbus_addr: &dbus_addr,
            };
            for lang in ["en", "de"] {
                smoke.run_with_env(
                    "m3-show-about-on-start",
                    "wide",
                    lang,
                    &smoke_artifact("show-about-on-start", "wide", lang),
                    &["--show-about"],
                    &build_env(),
                );
                let sidecar_path = kestic_test_support::gui::workspace_root().join(format!(
                    "target/smoke-artifacts/m3-show-about-on-start-wide-{lang}.json"
                ));
                let sidecar_raw = std::fs::read_to_string(&sidecar_path)
                    .expect("AC-M7-509-2 (b): about sidecar json exists");
                let sidecar: serde_json::Value =
                    serde_json::from_str(&sidecar_raw).expect("AC-M7-509-2 (b): valid json");
                assert!(
                    sidecar["dynamic_regions"]
                        .as_array()
                        .is_some_and(|arr| arr.iter().any(|r| r["name"] == "commit_sha")),
                    "AC-M7-509-2 (b): AboutWindow scenario annotates commit_sha: {sidecar}"
                );
            }
            rig.daemon.stop();
        },
    );
}

/// Sets the flag when dropped, also while unwinding from a failed assertion.
struct SetOnDrop<'a>(&'a AtomicBool);

impl Drop for SetOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Changes made by a second D-Bus client while the smoke `m3-revision-conflict` runs: for each
/// file `change-<n>` the smoke writes, step 1 renames the backup and switches «skip on metered
/// networks» on, steps 2–5 rename the backup and step 6 renames the destination to `dest_name`.
/// Returns how many changes it made.
fn change_elsewhere_on_request(
    sync: &Path,
    backup: &BackupId,
    dest: &Destination,
    dest_name: &str,
    stop: &AtomicBool,
) -> usize {
    let client = kestic_daemon::dbus_api::KesticClient::connect(
        KESTIC_BUS_NAME,
        kestic_daemon::dbus_api::KESTIC_OBJECT_PATH,
    )
    .expect("second D-Bus client");
    let mut done = 0;
    for step in 1..=6 {
        while !sync.join(format!("change-{step}")).exists() {
            if stop.load(Ordering::SeqCst) {
                return done;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if step == 1 {
            let mut current = load_backup(&client, backup);
            current.name = "Documents 1".to_string();
            current.run_conditions.skip_on_metered_network = true;
            client
                .update_backup_now(&current)
                .expect("change backup elsewhere");
        } else if step <= 5 {
            client
                .rename_backup(backup.as_str(), &format!("Documents {step}"))
                .expect("rename backup elsewhere");
        } else {
            let mut current = load_destination(&client, &dest.id);
            current.name = dest_name.to_string();
            client
                .update_destination_now(&current, "connect", "", &BackendSecrets::default(), false)
                .expect("rename destination elsewhere");
        }
        done += 1;
    }
    done
}

/// AC-M6-36-10 (a)–(e): every backup editor page and the form «Ziel bearbeiten» keep the revision
/// of their opening; a change a second D-Bus client made meanwhile ends the save in `Conflict`,
/// the page says so and shows the current state; the window's own saves right after another
/// and a page opened right after a save do not conflict.
#[test]
fn ac_m6_36_10_editor_pages_refuse_to_overwrite_a_change_made_elsewhere() {
    run_isolated_test(
        "ac_m6_36_10_editor_pages_refuse_to_overwrite_a_change_made_elsewhere",
        "KESTIC_M6_36_10_INNER",
        |root| {
            let (rig, _fakes, dest, id) = editor_env(root);
            for lang in ["en", "de"] {
                let dest_name = format!("Vault elsewhere {lang}");
                let sync = root.join(format!("revision-sync-{lang}"));
                fs::create_dir_all(&sync).expect("mkdir sync");
                let stop = AtomicBool::new(false);
                let changes = std::thread::scope(|scope| {
                    let changer = scope.spawn(|| {
                        change_elsewhere_on_request(&sync, &id, &dest, &dest_name, &stop)
                    });
                    // Also when the smoke fails, so the changer ends and the failure shows.
                    let stop_changer = SetOnDrop(&stop);
                    run_m3_gui_smoke_with_env(
                        root,
                        "m3-revision-conflict",
                        "wide",
                        lang,
                        &smoke_artifact("revision-conflict", "wide", lang),
                        &[("KESTIC_SMOKE_SYNC_DIR", &sync.to_string_lossy())],
                    );
                    drop(stop_changer);
                    changer.join().expect("changer thread")
                });
                assert_eq!(changes, 6, "every change elsewhere was asked for ({lang})");
                // The changes made elsewhere stay: the refused saves overwrote nothing.
                assert_eq!(saved_backup(&rig, &id).name, "Documents 5", "({lang})");
                let saved_dest = load_config(&rig.daemon.config_path)
                    .expect("config")
                    .destinations
                    .into_iter()
                    .find(|d| d.id == dest.id)
                    .expect("destination");
                assert_eq!(saved_dest.name, dest_name, "({lang})");
            }
            rig.daemon.stop();
        },
    );
}

fn load_backup(client: &kestic_daemon::dbus_api::KesticClient, id: &BackupId) -> Backup {
    client
        .get_state()
        .expect("state")
        .config
        .backup(id)
        .cloned()
        .expect("backup")
}

fn load_destination(
    client: &kestic_daemon::dbus_api::KesticClient,
    id: &kestic_core::model::DestinationId,
) -> Destination {
    client
        .get_state()
        .expect("state")
        .config
        .destination(id)
        .cloned()
        .expect("destination")
}

/// AC-M6-13-5 (c): Error banners on RunDetailPage and BackupDetailPage (Error + Exit 3 Warning,
/// AC-M6-11-1, AC-M6-11-4) and DestinationDetailsForm (AddDestinationWizard) open the matching
/// troubleshooting anchor or custom-certificate guide via their UI Help actions.
#[test]
fn ac_m6_13_5_c_error_help_actions_open_matching_doc_targets() {
    run_isolated_test(
        "ac_m6_13_5_c_error_help_actions_open_matching_doc_targets",
        "KESTIC_M6_13_5_C_ERROR_HELP_INNER",
        |root| {
            let _fakes = gui_fakes(false, &["HomeWifi"]);
            let rig = start_rig(root, datetime!(2026-12-01 10:00:00 UTC), false);
            let cert_bk = rig.add_backup("ErrCertBk", |b| b.schedule = Schedule::ManualOnly);
            let cert_id = cert_bk.backup.id;
            rig.wrapper.fail(
                "backup",
                1,
                "Fatal: x509: certificate signed by unknown authority",
            );
            rig.daemon
                .client
                .start_backup(cert_id.as_str())
                .expect("start cert-failed backup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "cert error",
                |s| {
                    backup_summary(s, &cert_id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Error)
                },
            );

            rig.clock.set(datetime!(2026-12-01 10:05:00 UTC));
            let warn_bk = rig.add_backup("WarnExit3Bk", |b| b.schedule = Schedule::ManualOnly);
            let warn_id = warn_bk.backup.id;
            rig.wrapper
                .fail("backup", 3, "Warning: some files could not be read");
            rig.daemon
                .client
                .start_backup(warn_id.as_str())
                .expect("start exit-3 warning backup");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(15),
                "exit 3 warning",
                |s| {
                    backup_summary(s, &warn_id)
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Warning)
                },
            );

            let missing_dir = root.join("no-offline-docs");
            let missing_str = missing_dir.to_string_lossy().into_owned();
            let log_file = root.join("url-log-error-help.txt");
            let log_str = log_file.to_string_lossy().into_owned();
            run_m3_gui_smoke_with_env(
                root,
                "m3-error-help-actions",
                "wide",
                "en",
                &smoke_artifact("error-help-actions", "wide", "en"),
                &[
                    ("KESTIC_SMOKE_OFFLINE_DOCS_DIR", &missing_str),
                    ("KESTIC_SMOKE_URL_LOG", &log_str),
                    (
                        "KESTIC_SMOKE_EXPECTED_BASE",
                        "https://swissbite.github.io/kestic/docs/",
                    ),
                ],
            );

            run_m3_gui_smoke_with_env(
                root,
                "m3-error-help-actions",
                "wide",
                "en",
                &smoke_artifact("error-help-actions-fallback", "wide", "en"),
                &[
                    ("KESTIC_SMOKE_OFFLINE_DOCS_DIR", &missing_str),
                    ("KESTIC_SMOKE_URL_LOG", &log_str),
                    (
                        "KESTIC_SMOKE_EXPECTED_BASE",
                        "https://swissbite.github.io/kestic/docs/",
                    ),
                    ("KESTIC_SMOKE_URL_FAIL", "1"),
                ],
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M6-52-1: «About Kestic» in English and German shows the name explanation (KDE + restic)
/// in the window language (a) and includes it in the smoke test text list (b), with screenshot.
#[test]
fn ac_m6_52_1_about_page_explains_kestic_name() {
    run_isolated_test(
        "ac_m6_52_1_about_page_explains_kestic_name",
        "KESTIC_M6_52_1_INNER",
        |root| {
            let (rig, _fakes, _dest, _id) = editor_env(root);
            let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let kestic_bin = find_kestic_binary();
            let smoke = kestic_test_support::gui::SmokeContext {
                kestic_bin: &kestic_bin,
                iso: &iso,
                dbus_addr: &dbus_addr,
            };
            let en_desc_prefix = "Encrypted backup manager for Plasma powered by restic";
            let de_desc_prefix = "Verschlüsselte Backup-Verwaltung für Plasma auf Basis von restic";
            let en_name = "The name combines KDE and restic.";
            let de_name = "Der Name verbindet KDE und restic.";
            let en_affil = "Kestic is an independent project and is not affiliated with KDE e.V. or the restic project.";
            let de_affil = "Kestic ist ein unabhängiges Projekt und steht in keiner offiziellen Verbindung zu KDE e.V. oder dem restic-Projekt.";

            for (lang, desc_prefix, name_text, affil_text) in [
                ("en", en_desc_prefix, en_name, en_affil),
                ("de", de_desc_prefix, de_name, de_affil),
            ] {
                smoke.run_with_env(
                    "m3-show-about-on-start",
                    "wide",
                    lang,
                    &smoke_artifact("m6-s52-about", "wide", lang),
                    &["--show-about"],
                    &build_env(),
                );
                let dump = root.join(format!("m6-s52-texts-{lang}.tsv"));
                run_m3_gui_smoke_ephemeral_with_env(
                    root,
                    "m3-all-pages-texts",
                    "wide",
                    lang,
                    &[("KESTIC_SMOKE_TEXT_DUMP", dump.to_str().expect("utf-8 path"))],
                );
                let raw = fs::read_to_string(&dump).expect("read text dump");
                let about_texts: Vec<String> = raw
                    .lines()
                    .filter_map(|l| l.split_once('\t'))
                    .filter(|(page, _)| *page == "about")
                    .map(|(_, t)| t.replace("\\n", "\n"))
                    .collect();
                assert!(
                    about_texts.iter().any(|t| {
                        t.contains(desc_prefix) && t.contains(name_text) && !t.contains(affil_text)
                    }),
                    "(b) {lang}: about text list must contain shortDescription with {name_text:?} and without affiliation text, got: {about_texts:#?}"
                );
                assert!(
                    about_texts.iter().any(|t| t == affil_text),
                    "(b) {lang}: about text list must contain separate affiliation text {affil_text:?}, got: {about_texts:#?}"
                );
            }
            rig.daemon.stop();
        },
    );
}

fn run_lang_smoke(lang: &str, screenshot_rel: &str) {
    if lang != "en" {
        let built_mo = built_catalog(lang);
        assert!(
            built_mo.is_file(),
            "compiled {lang} catalog missing at {}",
            built_mo.display()
        );
        assert!(
            fs::metadata(&built_mo).expect("stat kestic.mo").len() > 0,
            "compiled {lang} catalog at {} is empty",
            built_mo.display()
        );
    }

    let iso = IsolatedEnv::create(&format!("s16-{lang}"), None);
    let cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: PathBuf::from("/nonexistent/kestic-missing-restic"),
        },
        ..AppConfig::default()
    };
    save_config(&iso.config_path(), &cfg).expect("save config");

    let kestic = find_kestic_binary();
    let dbus = PrivateDbusGuard::start();
    let _keyring = iso.start_keyring(&dbus.address);
    let _daemon = DaemonProcessGuard::spawn(&kestic, &iso, &dbus.address, lang);
    SmokeContext {
        kestic_bin: &kestic,
        iso: &iso,
        dbus_addr: &dbus.address,
    }
    .run(
        "blocking-restic_unavailable",
        "wide",
        lang,
        screenshot_rel,
        &[],
    );
}

/// AC-M1-16-2 & AC-M9-216-1 (d): Verifies GUI KI18n localization in EN, DE, and DE_CH (and
/// compiled `de_LI` catalog presence). `AC-M1-16-1` is checked by the string-extraction lint in
/// `i18n/tests/it`, and System Tray menu localization for `AC-M1-16-2` is tested in
/// `tray_notify/tray_and_menus.rs`.
#[test]
fn ac_m1_16_1_and_16_2_ki18n_en_and_de_in_gui_and_daemon() {
    let de_li_mo = built_catalog("de_LI");
    assert!(
        de_li_mo.is_file() && fs::metadata(&de_li_mo).expect("stat de_LI kestic.mo").len() > 0,
        "compiled de_LI catalog missing or empty at {}",
        de_li_mo.display()
    );
    run_lang_smoke("en", "target/smoke-artifacts/m1-s16-en.png");
    run_lang_smoke("de", "target/smoke-artifacts/m1-s16-de.png");
    run_lang_smoke("de_CH", "target/smoke-artifacts/m1-s16-de_CH.png");
}

/// The daemon of a test with the destination «NAS» and the backups «Home» and «Photos»; «Home»
/// excludes the two folders of `excluded_folders`, one per line.
struct Keys {
    rig: DaemonRig,
    _fakes: StdFakes,
    excluded_folders: String,
}

/// Starts the daemon of a test; with `run_home`, «Home» runs once, which leaves a run in the
/// history and a snapshot to restore from.
fn keys_rig(root: &Path, run_home: bool) -> Keys {
    let fakes = StdFakes::start();
    let rig = DaemonRig::start_on(
        root,
        &latest_variant(),
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-12-01 10:00:00 UTC),
        |o| o.enable_scheduler = false,
    );
    let dest = rig.add_destination("NAS", |_| {});
    let excluded: Vec<String> = ["cache", "trash"]
        .iter()
        .map(|name| {
            let dir = root.join("src-Home").join(name);
            fs::create_dir_all(&dir).expect("mkdir excluded folder");
            dir.to_string_lossy().into_owned()
        })
        .collect();
    let no_conditions = RunConditions {
        require_ac_power: false,
        require_network: false,
        ..RunConditions::default()
    };
    let home = rig.add_backup_to(&dest, "Home", |b| {
        b.run_conditions = no_conditions.clone();
        b.excludes.folders = excluded.clone();
    });
    rig.add_backup_to(&dest, "Photos", |b| b.run_conditions = no_conditions);
    if run_home {
        rig.daemon
            .client
            .start_backup(home.id.as_str())
            .expect("start Home");
        wait_for_state(
            &rig.daemon.client,
            Duration::from_secs(30),
            "Home ran",
            |s| {
                let summary = backup_summary(s, &home.id);
                summary.active_run.is_none()
                    && summary
                        .last_run
                        .as_ref()
                        .is_some_and(|r| r.status() == RunStatus::Ok)
            },
        );
    }
    Keys {
        rig,
        _fakes: fakes,
        excluded_folders: excluded.join("\n"),
    }
}

fn s26_smoke(root: &Path, scene: &str, layout: &str, lang: &str, env: &[(&str, &str)]) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_ephemeral_with_env(scene, layout, lang, &[], env);
}

/// AC-M6-26-1: Ctrl+Q and Ctrl+W in the main window (a) close the GUI: exactly one enabled
/// shortcut reacts to each key (also counting Kirigami's standard Quit and Close keys, which are
/// Ctrl+Q and Ctrl+W on the desktop), and the scene presses the key and fails unless the GUI
/// process ends by itself within 5 s (the smoke run must end with 0); (b) the daemon keeps
/// running: its D-Bus name stays owned and it still answers.
#[test]
fn ac_m6_26_1_ctrl_q_and_ctrl_w_close_only_the_gui() {
    run_isolated_test(
        "ac_m6_26_1_ctrl_q_and_ctrl_w_close_only_the_gui",
        "KESTIC_M6_26_1_INNER",
        |root| {
            let keys = keys_rig(root, false);
            for key in ["q", "w"] {
                s26_smoke(
                    root,
                    "m6-keys-close",
                    "wide",
                    "en",
                    &[("KESTIC_SMOKE_CLOSE_KEY", key)],
                );
                let client = &keys.rig.daemon.client;
                assert!(
                    client.is_bus_owned().expect("ask the bus for the name"),
                    "(b) Ctrl+{key} ended the daemon: its D-Bus name is free"
                );
                let state = client.get_state();
                assert!(
                    state.is_ok(),
                    "(b) the daemon no longer answers after Ctrl+{key}: {state:?}"
                );
            }
            keys.rig.daemon.stop();
        },
    );
}

/// Consolidated keyboard navigation, back, and F2 rename suite on one shared daemon:
/// - AC-M6-26-2 (a), (b): Alt+5 … Alt+1 select the n-th tab button in wide and narrow windows.
/// - AC-M6-26-3 (a), (b): Alt+Left leaves a subpage like «Back» and does nothing on top pages.
/// - AC-M6-26-4 (a): F2 on the detail of «Photos» opens the rename dialog for «Photos».
/// - AC-M6-26-7 (a): F2 on the focused «Photos» row opens the rename dialog for «Photos».
///
/// Wide/EN and Narrow/DE.
#[test]
fn ac_m6_26_2_3_4_7_navigation_back_and_f2_rename() {
    run_isolated_test(
        "ac_m6_26_2_3_4_7_navigation_back_and_f2_rename",
        "KESTIC_M6_26_2_INNER",
        |root| {
            let keys = keys_rig(root, false);
            for (layout, lang) in [("wide", "en"), ("narrow", "de")] {
                s26_smoke(root, "m6-keys-nav-back-rename", layout, lang, &[]);
            }
            keys.rig.daemon.stop();
        },
    );
}

/// Consolidated menus and Ctrl+F suite on one shared daemon with a snapshot:
/// - AC-M6-26-5 (a)–(d): menus open at their button/card/row with icon-only tooltips and entries.
/// - AC-M6-26-6 (a), (b): exactly one enabled shortcut reacts to Ctrl+F where a search field is
///   shown and focuses it.
///
/// Wide/DE and Narrow/EN.
#[test]
fn ac_m6_26_5_6_menus_and_ctrl_f() {
    run_isolated_test(
        "ac_m6_26_5_6_menus_and_ctrl_f",
        "KESTIC_M6_26_5_INNER",
        |root| {
            let keys = keys_rig(root, true);
            for (layout, lang) in [("wide", "de"), ("narrow", "en")] {
                s26_smoke(
                    root,
                    "m6-keys-menus-and-find",
                    layout,
                    lang,
                    &[("KESTIC_SMOKE_EXCLUDED_FOLDERS", &keys.excluded_folders)],
                );
            }
            keys.rig.daemon.stop();
        },
    );
}

/// AC-M7-702-2 (a)–(c): Ctrl+R (`StandardKey.Refresh`) and F5 refresh `RestoreSnapshotsPage`,
/// `RunDetailPage`, and trigger `appBackend.checkAvailability(true)` on other pages.
#[test]
fn ac_m7_702_2_ctrl_r_and_f5_refresh() {
    run_isolated_test(
        "ac_m7_702_2_ctrl_r_and_f5_refresh",
        "KESTIC_M7_702_2_INNER",
        |root| {
            let keys = keys_rig(root, true);
            s26_smoke(root, "m6-keys-refresh", "wide", "en", &[]);
            keys.rig.daemon.stop();
        },
    );
}

fn rig(root: &Path) -> DaemonRig {
    common::daemon_rig::start_gui_rig(root)
}

/// A folder `name` below `root` with a fake of each program in `programs`; each start appends
/// `<program> <arguments>` to the file in `KESTIC_SMOKE_LAUNCH_LOG`.
fn fake_bin(root: &Path, name: &str, programs: &[&str]) -> PathBuf {
    let dir = root.join(name);
    fs::create_dir_all(&dir).expect("mkdir fake bin");
    for program in programs {
        let path = dir.join(program);
        fs::write(
            &path,
            format!("#!/bin/sh\nprintf '%s\\n' \"{program} $*\" >> \"$KESTIC_SMOKE_LAUNCH_LOG\"\n"),
        )
        .expect("write fake program");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod fake program");
    }
    dir
}

/// Runs `scene` with `bin` as the whole `PATH` of the GUI; the screenshot is
/// `target/smoke-artifacts/<shot>-<lang>.png`.
fn s27_smoke(root: &Path, scene: &str, shot: &str, lang: &str, bin: &Path, env: &[(&str, &str)]) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    let path = bin.to_string_lossy();
    let mut all_env = vec![("PATH", path.as_ref())];
    all_env.extend_from_slice(env);
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(
        scene,
        "wide",
        lang,
        &format!("target/smoke-artifacts/{shot}-{lang}.png"),
        &[],
        &all_env,
    );
}

/// Runs the scene `m6-settings-links` with the fakes `programs` and returns what they recorded;
/// with `then_remove`, the scene removes the fake `expect` afterwards and clicks again.
fn launches(
    root: &Path,
    run: &str,
    programs: &[&str],
    expect: &str,
    lang: &str,
    then_remove: bool,
) -> String {
    let bin = fake_bin(root, &format!("bin-{run}-{lang}"), programs);
    let log = root.join(format!("launches-{run}-{lang}.log"));
    s27_smoke(
        root,
        "m6-settings-links",
        &format!("m6-settings-links-{run}"),
        lang,
        &bin,
        &[
            ("KESTIC_SMOKE_LAUNCH_LOG", &log.to_string_lossy()),
            ("KESTIC_SMOKE_EXPECT_PROGRAM", expect),
            (
                "KESTIC_SMOKE_THEN_REMOVE",
                if then_remove { "1" } else { "" },
            ),
        ],
    );
    fs::read_to_string(&log).expect("read launch log")
}

/// AC-M6-27-1: in «Configure Kestic» (a) «Autostart in System Settings…» in «Background
/// Service» starts `kcmshell6 kcm_autostart` and (b) «Notifications in System Settings…» starts
/// `kcmshell6 kcm_notifications`; without `kcmshell6` both start `systemsettings <module>`. The
/// scene also checks the accessible names and the place of the buttons; screenshots in English
/// and German.
#[test]
fn ac_m6_27_1_buttons_start_the_settings_modules() {
    run_isolated_test(
        "ac_m6_27_1_buttons_start_the_settings_modules",
        "KESTIC_M6_27_1_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = rig(root);
            for lang in ["en", "de"] {
                assert_eq!(
                    launches(
                        root,
                        "kcmshell6",
                        &["kcmshell6", "systemsettings"],
                        "kcmshell6",
                        lang,
                        false
                    ),
                    "kcmshell6 kcm_autostart\nkcmshell6 kcm_notifications\n",
                    "(a), (b) with kcmshell6 ({lang})"
                );
            }
            assert_eq!(
                launches(
                    root,
                    "systemsettings",
                    &["systemsettings"],
                    "systemsettings",
                    "en",
                    true
                ),
                "systemsettings kcm_autostart\nsystemsettings kcm_notifications\n",
                "(a), (b) without kcmshell6"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-27-2: with neither `kcmshell6` nor `systemsettings` on the `PATH`, (a) both buttons
/// are disabled and (b) a hint under each says how to find the module in System Settings by
/// hand; screenshots in English and German. The `systemsettings` run of
/// `ac_m6_27_1_buttons_start_the_settings_modules` also removes the program while the window is
/// open and checks that the next click turns the buttons off.
#[test]
fn ac_m6_27_2_buttons_disabled_without_programs() {
    run_isolated_test(
        "ac_m6_27_2_buttons_disabled_without_programs",
        "KESTIC_M6_27_2_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = rig(root);
            let bin = fake_bin(root, "bin-empty", &[]);
            for lang in ["en", "de"] {
                s27_smoke(
                    root,
                    "m6-settings-links-missing",
                    "m6-settings-links-missing",
                    lang,
                    &bin,
                    &[],
                );
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M6-49-1 (a), (b): remaining sites offer «Show Command» and show the restic command as
/// Kestic starts it, without secrets, in English.
#[test]
fn ac_m6_49_1_remaining_sites_gui_smoke() {
    run_isolated_test(
        "ac_m6_49_1_remaining_sites_gui_smoke",
        "KESTIC_M6_49_1_INNER",
        |root| {
            let smoke_rig = common::daemon_rig::GuiSmokeRig::start_with(
                root,
                datetime!(2026-12-02 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let rig = &smoke_rig.rig;
            let fixture = rig.add_backup("Docs", |_| {});
            super::run_smoke(
                root,
                "m6-49-show-command",
                "wide",
                "en",
                "target/smoke-artifacts/m6-49-show-command-wide-en.png",
                &[
                    ("KESTIC_SMOKE_DEST_ID", fixture.dest.id.as_str()),
                    ("KESTIC_SMOKE_BACKUP_ID", fixture.backup.id.as_str()),
                ],
            );
            smoke_rig.stop();
        },
    );
}
