// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Issue #503 D-Bus integration tests: client input separation (`DestinationInput`, `BackupInput`)
//! and `AppConfig` duplicate-destination enforcement across daemon D-Bus endpoints.

use crate::common::m3::{
    M3DaemonOpts, assert_dbus_error_name, restic_variants_latest, spawn_m3_daemon,
};
use crate::common::run_isolated_test;
use kestic_core::config::save_config;
use kestic_core::model::{
    ActiveRecoveryKit, Backup, BackupId, Destination, DestinationKind, DestinationSecretRefs,
    MaintenanceEntrySchedule, MaintenanceSchedule, PendingKeyRemoval, Source,
};
use kestic_daemon::dbus_api::BackendSecrets;
use kestic_test_support::config::load_config;
use kestic_test_support::password::strong_password;
use kestic_test_support::repo_template::copy_template_repo;
use std::fs;
use std::os::unix::fs::symlink;

fn forged_destination(name: &str, repo: &std::path::Path) -> Destination {
    let mut dest = Destination::new(
        name,
        DestinationKind::Local {
            path: repo.to_path_buf(),
        },
    )
    .expect("dest");
    dest.read_only = true;
    dest.password_via_env = true;
    dest.secrets.repo_password_ref = "forged:repo".to_string();
    dest.secrets.rest_password_ref = Some("forged:rest".to_string());
    dest.maintenance = MaintenanceSchedule {
        prune: MaintenanceEntrySchedule::Daily {
            hour: 2,
            minute: 15,
        },
        check: MaintenanceEntrySchedule::Daily {
            hour: 3,
            minute: 30,
        },
        ..MaintenanceSchedule::default()
    };
    dest.set_active_recovery_kit(
        ActiveRecoveryKit {
            key_id: "a".repeat(64),
            created: Some("2026-12-01T00:00:00Z".to_string()),
            user_host: Some("mallory@evil".to_string()),
        },
        Some(PendingKeyRemoval {
            key_id: "b".repeat(64),
            user_host: "mallory@evil".to_string(),
            created: "2026-12-01T00:00:00Z".to_string(),
        }),
    );
    dest
}

/// AC-M7-503-2 (a), (b), (c): `AddDestination` and `UpdateDestination` deserialize client JSON
/// into `DestinationInput`, ignoring forged daemon-owned fields (`read_only`, `password_via_env`,
/// `recovery_kit_*`, `secrets`, `maintenance`) and preserving existing daemon-owned state on
/// update.
#[test]
fn ac_m7_503_2_dbus_destination_endpoints_ignore_forged_fields() {
    run_isolated_test(
        "ac_m7_503_2_dbus_destination_endpoints_ignore_forged_fields",
        "KESTIC_M7_503_DEST_INPUT_INNER",
        |root| {
            let variant = restic_variants_latest().remove(0);
            let sub = variant.sub("M7S503A");
            let bus = variant.bus_name("M7S503A");
            let work = root.join(&sub);
            fs::create_dir_all(&work).expect("work");

            let repo = work.join("repo");
            let template = copy_template_repo(&variant.bin, &repo);
            let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request(&sub, &bus, &variant.bin));
            let client = &daemon.client;

            let forged_add = forged_destination("Vault", &repo);
            client
                .add_destination(
                    &forged_add,
                    "connect",
                    &template.password,
                    &BackendSecrets::default(),
                )
                .expect("AddDestination");

            let cfg = load_config(&daemon.config_path).expect("config after add");
            let saved = cfg.destination(&forged_add.id).expect("saved destination");
            assert!(
                !saved.read_only,
                "(b) AddDestination ignores forged read_only"
            );
            assert!(
                !saved.password_via_env,
                "(b) AddDestination ignores forged password_via_env"
            );
            assert!(
                saved.recovery_kit.is_none(),
                "(b) AddDestination ignores forged recovery_kit"
            );
            assert_eq!(
                saved.maintenance,
                MaintenanceSchedule::default(),
                "(b) AddDestination ignores forged maintenance"
            );
            assert_eq!(
                saved.secrets,
                DestinationSecretRefs::for_destination(&saved.id, &saved.kind),
                "(b) AddDestination derives canonical secret refs"
            );

            let legitimate_maint = MaintenanceSchedule {
                prune: MaintenanceEntrySchedule::Daily { hour: 4, minute: 0 },
                check: MaintenanceEntrySchedule::ManualOnly,
                ..MaintenanceSchedule::default()
            };
            client
                .update_destination_maintenance(saved.id.as_str(), &legitimate_maint)
                .expect("set maintenance");

            let mut forged_update = forged_destination("Vault Renamed", &repo);
            forged_update.id = saved.id.clone();
            let rev = client
                .get_state()
                .expect("state")
                .destinations
                .into_iter()
                .find(|d| d.destination.id == saved.id)
                .expect("dest summary")
                .revision;
            client
                .update_destination(
                    &forged_update,
                    "connect",
                    "",
                    &BackendSecrets::default(),
                    false,
                    &rev,
                )
                .expect("UpdateDestination");

            let cfg_after_update = load_config(&daemon.config_path).expect("config after update");
            let updated = cfg_after_update
                .destination(&forged_add.id)
                .expect("updated dest");
            assert_eq!(updated.name, "Vault Renamed");
            assert!(
                !updated.read_only,
                "(b) UpdateDestination ignores forged read_only"
            );
            assert!(
                !updated.password_via_env,
                "(b) UpdateDestination ignores forged password_via_env"
            );
            assert!(
                updated.recovery_kit.is_none(),
                "(b) UpdateDestination ignores forged recovery_kit"
            );
            assert_eq!(
                updated.maintenance, legitimate_maint,
                "(b) UpdateDestination preserves daemon-owned maintenance"
            );
            assert_eq!(
                updated.secrets,
                DestinationSecretRefs::for_destination(&updated.id, &updated.kind),
                "(b) UpdateDestination derives canonical secret refs"
            );
            daemon.stop();
        },
    );
}

/// AC-M7-503-2 (a), (b), (c): `AddBackup` and `UpdateBackup` deserialize client JSON into
/// `BackupInput`, ignoring forged `adopted_from` and preserving daemon-owned `adopted_from`.
#[test]
fn ac_m7_503_2_dbus_backup_endpoints_ignore_forged_adopted_from() {
    run_isolated_test(
        "ac_m7_503_2_dbus_backup_endpoints_ignore_forged_adopted_from",
        "KESTIC_M7_503_BACKUP_INPUT_INNER",
        |root| {
            let variant = restic_variants_latest().remove(0);
            let sub = variant.sub("M7S503C");
            let bus = variant.bus_name("M7S503C");
            let work = root.join(&sub);
            fs::create_dir_all(&work).expect("work");

            let repo = work.join("repo");
            let template = copy_template_repo(&variant.bin, &repo);
            let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request(&sub, &bus, &variant.bin));
            let client = &daemon.client;

            let dest =
                Destination::new("Vault", DestinationKind::Local { path: repo }).expect("dest");
            client
                .add_destination(
                    &dest,
                    "connect",
                    &template.password,
                    &BackendSecrets::default(),
                )
                .expect("AddDestination");

            let src = work.join("src");
            fs::create_dir_all(&src).expect("src");
            let mut forged_backup =
                Backup::new("Docs", Source::folder(src), dest.id.clone()).expect("backup");
            forged_backup.adopted_from = Some(BackupId::generate().expect("origin id"));
            client.add_backup(&forged_backup).expect("AddBackup");
            let cfg_after_backup =
                load_config(&daemon.config_path).expect("config after add_backup");
            let saved_backup = cfg_after_backup
                .backup(&forged_backup.id)
                .expect("saved backup");
            assert_eq!(
                saved_backup.adopted_from, None,
                "(b) AddBackup ignores forged adopted_from"
            );

            let config_path = daemon.config_path.clone();
            daemon.stop();
            let mut seeded_cfg = load_config(&config_path).expect("seed config");
            let real_origin = BackupId::generate().expect("real origin");
            seeded_cfg
                .backups
                .iter_mut()
                .find(|b| b.id == forged_backup.id)
                .expect("backup")
                .adopted_from = Some(real_origin.clone());
            save_config(&config_path, &seeded_cfg).expect("save seeded config");

            let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request(&sub, &bus, &variant.bin));
            let client = &daemon.client;
            let backup_rev = client
                .get_state()
                .expect("state")
                .backups
                .into_iter()
                .find(|b| b.backup.id == forged_backup.id)
                .expect("backup summary")
                .revision;
            let mut edited_backup = forged_backup.clone();
            edited_backup.name = "Docs Updated".to_string();
            edited_backup.adopted_from = Some(BackupId::generate().expect("different forged id"));
            client
                .update_backup(&edited_backup, &backup_rev)
                .expect("UpdateBackup");

            let cfg_final = load_config(&daemon.config_path).expect("final config");
            let final_backup = cfg_final.backup(&forged_backup.id).expect("final backup");
            assert_eq!(final_backup.name, "Docs Updated");
            assert_eq!(
                final_backup.adopted_from,
                Some(real_origin),
                "(b) UpdateBackup preserves daemon-owned adopted_from"
            );
            daemon.stop();
        },
    );
}

/// AC-M7-503-4 (b): `AddDestination` and `UpdateDestination` enforce duplicate-location checks
/// through `AppConfig::add_destination_with` / `update_destination_with`, rejecting both direct
/// duplicates and symlink aliases with `DuplicateLocation`.
#[test]
fn ac_m7_503_4_dbus_duplicate_destination_rejected_via_app_config() {
    run_isolated_test(
        "ac_m7_503_4_dbus_duplicate_destination_rejected_via_app_config",
        "KESTIC_M7_503_DUP_DEST_INNER",
        |root| {
            let variant = restic_variants_latest().remove(0);
            let sub = variant.sub("M7S503B");
            let bus = variant.bus_name("M7S503B");
            let work = root.join(&sub);
            fs::create_dir_all(&work).expect("work");

            let repo_a = work.join("repo-a");
            let repo_b = work.join("repo-b");
            let repo_a_link = work.join("repo-a-link");
            let tpl_a = copy_template_repo(&variant.bin, &repo_a);
            let tpl_b = copy_template_repo(&variant.bin, &repo_b);
            symlink(&repo_a, &repo_a_link).expect("symlink repo_a");

            let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request(&sub, &bus, &variant.bin));
            let client = &daemon.client;

            let dest_a = Destination::new(
                "Vault A",
                DestinationKind::Local {
                    path: repo_a.clone(),
                },
            )
            .expect("dest_a");
            client
                .add_destination(
                    &dest_a,
                    "connect",
                    &tpl_a.password,
                    &BackendSecrets::default(),
                )
                .expect("add dest_a");

            let dup_via_link = Destination::new(
                "Vault A Alias",
                DestinationKind::Local {
                    path: repo_a_link.clone(),
                },
            )
            .expect("dup");
            let err = client
                .add_destination(
                    &dup_via_link,
                    "connect",
                    &tpl_a.password,
                    &BackendSecrets::default(),
                )
                .expect_err("symlink duplicate must fail");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.DuplicateLocation");

            let dest_b = Destination::new(
                "Vault B",
                DestinationKind::Local {
                    path: repo_b.clone(),
                },
            )
            .expect("dest_b");
            client
                .add_destination(
                    &dest_b,
                    "connect",
                    &tpl_b.password,
                    &BackendSecrets::default(),
                )
                .expect("add dest_b");

            let rev_b = client
                .get_state()
                .expect("state")
                .destinations
                .into_iter()
                .find(|d| d.destination.id == dest_b.id)
                .expect("dest_b summary")
                .revision;
            let mut collide_b = dest_b.clone();
            collide_b.kind = DestinationKind::Local { path: repo_a_link };
            let err = client
                .update_destination(
                    &collide_b,
                    "connect",
                    &strong_password(),
                    &BackendSecrets::default(),
                    true,
                    &rev_b,
                )
                .expect_err("updating dest_b onto dest_a symlink must fail");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.DuplicateLocation");

            daemon.stop();
        },
    );
}
