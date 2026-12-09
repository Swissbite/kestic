// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S10 against an in-process daemon with real restic: a destination connected without a
//! recovery kit gets the hint in `GetState` and the tray entry «Create Recovery Kit…», which is
//! disabled with its reason while the destination is unreachable or its stored password is
//! rejected; creating the kit adds a key, records it and ends the hint.

use crate::common;
use common::VersionDependent;

use common::m3::{
    M3Rig, StdFakes, dest_summary, latest_variant, restic_variants_all, settle, wait_for_state,
};
use common::{
    CapturedKesticSignal, KesticSignalCollector, TrayMenuEntry, click_dbusmenu_item,
    fetch_dbusmenu_items, run_isolated_test, wait_for_sni_service, wait_for_sni_service_at,
};
use kestic_core::keys::list::KeyList;
use kestic_core::keys::recovery_kit::{KitBlock, KitHint, new_kit_passphrase};
use kestic_core::model::{Destination, DestinationKind};
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::{
    DaemonStateDto, KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH, KitActivation,
};
use kestic_test_support::config::load_config;
use kestic_test_support::password::strong_password;
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use time::macros::datetime;

const NOW: time::OffsetDateTime = datetime!(2026-12-01 13:00:00 UTC);

fn kit_entry(items: &[TrayMenuEntry]) -> Option<TrayMenuEntry> {
    items
        .iter()
        .find(|i| i.label.starts_with("Create Recovery Kit…"))
        .cloned()
}

/// The tray entry once it has `label`; fails with the last menu after 10 s.
fn wait_for_kit_entry(conn: &zbus::Connection, sni: &str, label: &str) -> TrayMenuEntry {
    let mut last = Vec::new();
    let mut found = None;
    wait_until_within(Duration::from_secs(10), "the tray kit entry", || {
        last = fetch_dbusmenu_items(conn, sni);
        found = kit_entry(&last).filter(|e| e.label == label);
        found.is_some()
    });
    found.unwrap_or_else(|| {
        let labels: Vec<String> = last
            .iter()
            .map(|e| format!("{} (enabled: {})", e.label, e.enabled))
            .collect();
        panic!("no entry «{label}»: {labels:?}")
    })
}

fn hint_of(state: &DaemonStateDto, dest: &Destination) -> KitHint {
    dest_summary(state, &dest.id).kit_hint(state.secret_store_status.locked)
}

/// The key IDs of the repository at `repo`, read with `password` from a private file.
fn key_ids(restic: &Path, repo: &Path, password: &str, work: &Path) -> Vec<String> {
    let file = work.join("direct.pw");
    fs::write(&file, password).expect("password file");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("mode");
    let out = Command::new(restic)
        .arg("-r")
        .arg(repo)
        .arg("--password-file")
        .arg(&file)
        .args(["key", "list", "--json"])
        .env("RESTIC_CACHE_DIR", work.join("cache"))
        .output()
        .expect("run restic");
    fs::remove_file(&file).expect("remove password file");
    let list = KeyList::parse(&String::from_utf8_lossy(&out.stdout)).expect("key list");
    let mut ids: Vec<String> = list
        .entries()
        .iter()
        .map(|e| e.id.as_str().to_owned())
        .collect();
    ids.sort();
    ids
}

fn repo_of(dest: &Destination) -> &Path {
    match &dest.kind {
        DestinationKind::Local { path } => path,
        _ => panic!("local destination expected"),
    }
}

/// AC-M6-10-1 (a): a destination connected without a kit has no recovery key ID in the config;
/// at start `GetState` marks it as lacking a kit that can be created now, and the tray entry
/// «Create Recovery Kit…» is enabled and opens the window. Without such a destination the entry
/// is disabled.
#[test]
fn ac_m6_10_1_tray_offers_kit() {
    run_isolated_test(
        "ac_m6_10_1_tray_offers_kit",
        "KESTIC_AC_M6_10_1_INNER",
        |root| {
            let fakes = StdFakes::start();
            let variant = latest_variant();
            let rig = M3Rig::start(root, &variant, "S10T", NOW, |o| o.enable_scheduler = false);
            let sni = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));

            let entry = wait_for_kit_entry(&fakes.sni_conn, &sni, "Create Recovery Kit…");
            assert!(!entry.enabled, "(a) disabled without a destination");

            let dest = rig.add_destination("NAS", |_| {});
            let config = load_config(&rig.daemon.config_path).expect("config");
            let saved = config
                .destinations
                .iter()
                .find(|d| d.id == dest.id)
                .expect("saved destination");
            assert_eq!(saved.recovery_kit_key(), None, "(a) no kit in the config");
            rig.daemon.stop();

            // Kestic starts with that configuration.
            let rig = M3Rig::start(root, &variant, "S10T", NOW, |o| o.enable_scheduler = false);
            let sni = wait_for_sni_service_at(&fakes.sni_conn, 1, Duration::from_secs(5));
            let state = rig.daemon.client.get_state().expect("state");
            assert_eq!(
                hint_of(&state, &dest),
                KitHint::Missing,
                "(a) the hint after the start"
            );
            let entry = wait_for_kit_entry(&fakes.sni_conn, &sni, "Create Recovery Kit…");
            assert!(
                entry.enabled,
                "(a) the tray entry «{}» is enabled",
                entry.label
            );

            let signals = KesticSignalCollector::start(
                &rig.daemon.bus_name,
                KESTIC_OBJECT_PATH,
                KESTIC_INTERFACE_V1,
            );
            click_dbusmenu_item(&fakes.sni_conn, &sni, entry.id);
            let sigs = signals.wait_until(Duration::from_secs(3), |s| {
                s.iter()
                    .any(|x| matches!(x, CapturedKesticSignal::ShowWindowRequested))
            });
            assert!(
                sigs.iter()
                    .any(|x| matches!(x, CapturedKesticSignal::ShowWindowRequested)),
                "(a) the entry opens the window: {sigs:?}"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-10-2: «Create Kit» on a destination connected without a kit, confirmed as stored
/// safely: (a) the repository has one more key, (b) its ID is the recovery key ID in the
/// config, and (c) the hint and the enabled tray entry are gone. An unconfirmed attempt before
/// changes nothing and the hint stays.
#[test]
fn ac_m6_10_2_kit_for_existing_destination() {
    run_isolated_test(
        "ac_m6_10_2_kit_for_existing_destination",
        "KESTIC_AC_M6_10_2_INNER",
        |root| {
            let fakes = StdFakes::start();
            for (index, variant) in restic_variants_all(VersionDependent::KeyList)
                .into_iter()
                .enumerate()
            {
                let rig = M3Rig::start(root, &variant, "S10K", NOW, |o| o.enable_scheduler = false);
                let sni = wait_for_sni_service_at(&fakes.sni_conn, index, Duration::from_secs(5));
                let work = root.join(&rig.sub);
                let repo_dir = work.join("repo-NAS");
                let (dest, password) = common::m3::add_local_destination(
                    &rig.daemon.client,
                    &variant.bin,
                    &repo_dir,
                    "NAS",
                    |_| {},
                );
                let before = key_ids(&variant.bin, repo_of(&dest), &password, &work);
                let passphrase = new_kit_passphrase().expect("passphrase");

                let refused = rig.daemon.client.activate_recovery_kit(
                    dest.id.as_str(),
                    &passphrase,
                    false,
                    "",
                );
                assert!(refused.is_err(), "{}: not confirmed", variant.label);
                let state = rig.daemon.client.get_state().expect("state");
                assert_eq!(
                    hint_of(&state, &dest),
                    KitHint::Missing,
                    "{}: the hint stays after an unconfirmed attempt",
                    variant.label
                );

                let activation = rig
                    .daemon
                    .client
                    .activate_kit(dest.id.as_str(), &passphrase, "");
                assert!(
                    matches!(activation, KitActivation::Active),
                    "{}: the kit is created: {activation:?}",
                    variant.label
                );
                let after = key_ids(&variant.bin, repo_of(&dest), &password, &work);
                assert_eq!(
                    after.len(),
                    before.len() + 1,
                    "{}: (a) one more key",
                    variant.label
                );
                let added: Vec<&String> = after.iter().filter(|id| !before.contains(id)).collect();
                let config = load_config(&rig.daemon.config_path).expect("config");
                let saved = config
                    .destinations
                    .iter()
                    .find(|d| d.id == dest.id)
                    .expect("saved destination");
                assert_eq!(
                    saved.recovery_kit_key(),
                    added.first().map(|id| id.as_str()),
                    "{}: (b) the new key ID is in the config",
                    variant.label
                );
                let state = rig.daemon.client.get_state().expect("state");
                assert_eq!(
                    hint_of(&state, &dest),
                    KitHint::HasKit,
                    "{}: (c) the hint is gone",
                    variant.label
                );
                let entry = wait_for_kit_entry(&fakes.sni_conn, &sni, "Create Recovery Kit…");
                assert!(
                    !entry.enabled,
                    "{}: (c) the tray entry is disabled again",
                    variant.label
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-10-3: while the destination without a kit is unreachable, or its stored password is
/// rejected (restic exit 12), (a) the tray entry is disabled and (b) names the reason; the
/// state gives the same reason to the overview. A second destination whose kit can be created
/// enables the entry again.
#[test]
fn ac_m6_10_3_tray_kit_disabled_with_reason() {
    run_isolated_test(
        "ac_m6_10_3_tray_kit_disabled_with_reason",
        "KESTIC_AC_M6_10_3_INNER",
        |root| {
            let fakes = StdFakes::start();
            let variant = latest_variant();
            let rig = M3Rig::start(root, &variant, "S10B", NOW, |o| o.enable_scheduler = false);
            let sni = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));
            let client = &rig.daemon.client;
            let fixture = rig.add_backup("Home", |_| {});
            let dest = &fixture.dest;

            let moved = fixture.repo_dir.with_extension("away");
            fs::rename(&fixture.repo_dir, &moved).expect("move the repository away");
            client.check_availability(true).expect("check");
            let state = wait_for_state(client, Duration::from_secs(10), "unreachable", |s| {
                !dest_summary(s, &dest.id).availability.reachable
            });
            assert_eq!(
                hint_of(&state, dest),
                KitHint::Blocked(KitBlock::Unreachable),
                "(b) the overview reason: unreachable"
            );
            let entry = wait_for_kit_entry(
                &fakes.sni_conn,
                &sni,
                "Create Recovery Kit… (First make the destination reachable)",
            );
            assert!(!entry.enabled, "(a) disabled while unreachable");

            fs::rename(&moved, &fixture.repo_dir).expect("move the repository back");
            client.check_availability(true).expect("check");
            let entry = wait_for_kit_entry(&fakes.sni_conn, &sni, "Create Recovery Kit…");
            assert!(entry.enabled, "enabled once reachable again");

            common::isolated_secret_store()
                .set_secret(
                    &dest.id,
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(strong_password()),
                )
                .expect("overwrite the stored password");
            client.start_backup(&fixture.backup_id_str).expect("start");
            let state = wait_for_state(client, Duration::from_secs(60), "exit 12", |s| {
                dest_summary(s, &dest.id).password_rejected
            });
            assert_eq!(
                hint_of(&state, dest),
                KitHint::Blocked(KitBlock::PasswordRejected),
                "(b) the overview reason: stored password rejected"
            );
            let entry = wait_for_kit_entry(
                &fakes.sni_conn,
                &sni,
                "Create Recovery Kit… (First update the saved password)",
            );
            assert!(
                !entry.enabled,
                "(a) disabled while the password is rejected"
            );

            let other = rig.add_destination("USB", |_| {});
            settle();
            let state = client.get_state().expect("state");
            assert_eq!(hint_of(&state, &other), KitHint::Missing, "the second one");
            let entry = wait_for_kit_entry(&fakes.sni_conn, &sni, "Create Recovery Kit…");
            assert!(
                entry.enabled,
                "a destination whose kit can be created enables the entry"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-10-4 (c), daemon side: the recovery key ID reaches the config only after the
/// confirmation and the proof; an unconfirmed call and a failing proof leave it out.
#[test]
fn ac_m6_10_4_c_config_only_after_confirmation() {
    run_isolated_test(
        "ac_m6_10_4_c_config_only_after_confirmation",
        "KESTIC_AC_M6_10_4_C_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let rig = M3Rig::start(root, &variant, "S10C", NOW, |o| o.enable_scheduler = false);
            let repo_dir = root.join(&rig.sub).join("repo-NAS");
            let (dest, _) = common::m3::add_local_destination(
                &rig.daemon.client,
                &variant.bin,
                &repo_dir,
                "NAS",
                |_| {},
            );
            let passphrase = new_kit_passphrase().expect("passphrase");
            let recorded = || {
                load_config(&rig.daemon.config_path)
                    .expect("config")
                    .destinations
                    .into_iter()
                    .find(|d| d.id == dest.id)
                    .expect("saved destination")
                    .recovery_kit_key()
                    .map(str::to_owned)
            };

            assert!(
                rig.daemon
                    .client
                    .activate_recovery_kit(dest.id.as_str(), &passphrase, false, "")
                    .is_err(),
                "(c) refused without the confirmation"
            );
            assert_eq!(recorded(), None, "(c) no key ID without the confirmation");
            assert_eq!(
                rig.wrapper.of('S', "key").len(),
                0,
                "(c) no restic key call without the confirmation"
            );

            rig.wrapper
                .fail("snapshots", 1, "Fatal: injected proof failure");
            let activation = rig
                .daemon
                .client
                .activate_kit(dest.id.as_str(), &passphrase, "");
            assert!(
                !matches!(activation, KitActivation::Active),
                "(c) the kit is not active when the proof fails: {activation:?}"
            );
            assert_eq!(recorded(), None, "(c) no key ID after a failed proof");
            rig.daemon.stop();
        },
    );
}
