// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::service::state::DaemonRunConfig;

/// AC-M3-11-2 (#771-1.1): `has_any_active_work()` and `has_in_flight_runs_or_claims()` are
/// `true` while a `DestinationUpdateClaim` is held, and `false` once released.
#[test]
fn ac_771_1_1_destination_update_claim_blocks_has_any_active_work() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        ..Default::default()
    };
    let core = DaemonCore::new(&cfg).expect("daemon core");
    let shared = Arc::new(Mutex::new(core));
    let dest_id = DestinationId::generate().expect("dest id");

    let claim = {
        let mut guard = shared.lock_unpoisoned();
        let claim = DestinationUpdateClaim::acquire(&mut guard, &shared, dest_id);
        assert!(
            guard.claims.has_any_active_work(),
            "has_any_active_work must be true under DestinationUpdateClaim::acquire"
        );
        assert!(
            guard.claims.has_in_flight_runs_or_claims(),
            "has_in_flight_runs_or_claims must be true under DestinationUpdateClaim::acquire"
        );
        claim
    };
    drop(claim);
    let guard = shared.lock_unpoisoned();
    assert!(!guard.claims.has_any_active_work());
    assert!(!guard.claims.has_in_flight_runs_or_claims());
}

pub(super) fn core_with_local_dest() -> (
    tempfile::TempDir,
    Arc<Mutex<DaemonCore>>,
    Destination,
    String,
) {
    use crate::notifications::InMemoryNotificationSink;
    use crate::removable_drives::FakeRemovableDriveProbe;
    use kestic_core::secrets::InMemorySecretStore;

    let dir = tempfile::tempdir().expect("tempdir");
    let repo_dir = dir.path().join("repo");
    std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        secret_store: Some(Arc::new(InMemorySecretStore::new())),
        monitor_bus: crate::monitors::MonitorBusConfig {
            use_session_bus: true,
            enable_watcher: false,
            ..Default::default()
        },
        enable_system_monitors: false,
        enable_scheduler: false,
        notification_sink: Some(Arc::new(InMemoryNotificationSink::new())),
        removable_drive_probe: Some(Arc::new(FakeRemovableDriveProbe::new(false))),
        ..Default::default()
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    let dest = Destination::new("Vault", DestinationKind::Local { path: repo_dir }).expect("dest");
    let mut next = core.config.clone();
    next.add_destination(dest.clone()).expect("add destination");
    core.persist_config(next).expect("persist config");
    let rev = revision_of(&dest);
    (dir, Arc::new(Mutex::new(core)), dest, rev)
}

/// AC-M6-36-9 (c) and AC-M3-11-2: read-only `UpdateDestination` (`!edits_connection &&
/// verify_connection`) tracks `verify_in_flight` without acquiring
/// `exclusive_claiming_destinations` or blocking `remove_destination`.
#[test]
fn ac_m6_36_9_c_verify_only_update_is_non_exclusive_and_tracks_active_work() {
    let (_dir, shared, dest, rev) = core_with_local_dest();
    let mut renamed = dest.clone();
    renamed.name = "Vault 2".to_string();

    let prepared = prepare_destination_update(
        &shared,
        &renamed,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        true,
        &rev,
    )
    .expect("prepare verify-only update");

    {
        let mut guard = shared.lock_unpoisoned();
        assert!(guard.claims.has_any_active_work());
        assert!(guard.claims.has_in_flight_runs_or_claims());
        assert!(
            !guard
                .claims
                .exclusive_claiming_destinations
                .contains(&dest.id)
        );
        assert_eq!(guard.claims.verify_in_flight_count(&dest.id), 1);
        assert!(
            guard
                .claims
                .refuse_while_destination_active(&dest.id)
                .is_ok()
        );
        assert!(
            guard.remove_destination(dest.id.as_str()).is_ok(),
            "AC-M6-36-9 (c): remove_destination must succeed during verify-only update"
        );
    }

    drop(prepared);
    let guard = shared.lock_unpoisoned();
    assert_eq!(guard.claims.verify_in_flight_count(&dest.id), 0);
    assert!(guard.claims.verify_in_flight.is_empty());
    assert!(!guard.claims.has_any_active_work());
    assert!(!guard.claims.has_in_flight_runs_or_claims());
}

/// AC-M3-11-2: `DestinationVerifyGuard` decrements `verify_in_flight` exactly once across
/// `release_locked` + `Drop` and unwinds cleanly on panic while another verify guard is held.
#[test]
fn ac_m3_11_2_verify_guard_single_decrement_and_panic_unwind() {
    let (_dir, shared, dest, _rev) = core_with_local_dest();

    let (mut g1, g2) = {
        let mut guard = shared.lock_unpoisoned();
        let g1 = DestinationVerifyGuard::acquire(&mut guard, &shared, dest.id.clone());
        let g2 = DestinationVerifyGuard::acquire(&mut guard, &shared, dest.id.clone());
        assert_eq!(guard.claims.verify_in_flight_count(&dest.id), 2);
        assert!(guard.claims.has_any_active_work());
        assert!(guard.claims.has_in_flight_runs_or_claims());
        (g1, g2)
    };

    {
        let mut guard = shared.lock_unpoisoned();
        g1.release_locked(&mut guard);
        assert_eq!(guard.claims.verify_in_flight_count(&dest.id), 1);
    }
    drop(g1);
    {
        let guard = shared.lock_unpoisoned();
        assert_eq!(guard.claims.verify_in_flight_count(&dest.id), 1);
        assert!(guard.claims.has_any_active_work());
        assert!(guard.claims.has_in_flight_runs_or_claims());
    }

    let panic_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _g3 = {
            let mut guard = shared.lock_unpoisoned();
            let g3 = DestinationVerifyGuard::acquire(&mut guard, &shared, dest.id.clone());
            assert_eq!(guard.claims.verify_in_flight_count(&dest.id), 2);
            g3
        };
        panic!("simulated unwind");
    }));
    assert!(panic_res.is_err());

    {
        let guard = shared.lock_unpoisoned();
        assert_eq!(guard.claims.verify_in_flight_count(&dest.id), 1);
        assert!(guard.claims.has_any_active_work());
        assert!(guard.claims.has_in_flight_runs_or_claims());
        assert!(guard.claims.exclusive_claiming_destinations.is_empty());
    }

    drop(g2);
    let guard = shared.lock_unpoisoned();
    assert_eq!(guard.claims.verify_in_flight_count(&dest.id), 0);
    assert!(guard.claims.verify_in_flight.is_empty());
    assert!(!guard.claims.has_any_active_work());
    assert!(!guard.claims.has_in_flight_runs_or_claims());
}

/// AC-M6-36-9: a verify-only `UpdateDestination` guard never strips an existing exclusive claim
/// on drop; if the rename saves first, the concurrent `edits_connection` save sees `Conflict`.
#[test]
fn ac_m6_36_9_verify_guard_preserves_existing_exclusive_claim() {
    let (_dir, shared, dest, rev) = core_with_local_dest();
    let mut renamed = dest.clone();
    renamed.name = "Vault renamed".to_string();

    let exclusive = {
        let mut guard = shared.lock_unpoisoned();
        DestinationUpdateClaim::acquire(&mut guard, &shared, dest.id.clone())
    };
    let prepared = prepare_destination_update(
        &shared,
        &renamed,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        true,
        &rev,
    )
    .expect("verify-only update beside exclusive claim");
    {
        let guard = shared.lock_unpoisoned();
        assert!(
            guard
                .claims
                .exclusive_claiming_destinations
                .contains(&dest.id)
        );
        assert_eq!(guard.claims.verify_in_flight_count(&dest.id), 1);
    }

    drop(prepared);
    {
        let mut guard = shared.lock_unpoisoned();
        assert!(
            guard
                .claims
                .exclusive_claiming_destinations
                .contains(&dest.id),
            "dropping verify guard must not strip existing exclusive claim"
        );
        assert_eq!(guard.claims.verify_in_flight_count(&dest.id), 0);
        assert!(guard.claims.has_any_active_work());
        assert!(guard.claims.has_in_flight_runs_or_claims());

        let new_rev = save_update(
            &mut guard,
            &dest,
            renamed,
            Accepted {
                credentials: BackendCredentials::none(),
                credentials_entered: false,
                repository_id: None,
                new_repository: false,
            },
            &rev,
            None,
            &PreCheckRemovableState::default(),
        )
        .expect("save rename");
        assert_ne!(new_rev, rev);

        let stale_err = save_update(
            &mut guard,
            &dest,
            dest.clone(),
            Accepted {
                credentials: BackendCredentials::none(),
                credentials_entered: false,
                repository_id: None,
                new_repository: false,
            },
            &rev,
            None,
            &PreCheckRemovableState::default(),
        )
        .expect_err("stale exclusive save must conflict");
        assert!(matches!(stale_err, KesticServiceErr::Conflict(_)));
        assert!(
            guard
                .claims
                .exclusive_claiming_destinations
                .contains(&dest.id)
        );
    }

    drop(exclusive);
    let guard = shared.lock_unpoisoned();
    assert!(
        !guard
            .claims
            .exclusive_claiming_destinations
            .contains(&dest.id)
    );
    assert!(!guard.claims.has_any_active_work());
    assert!(!guard.claims.has_in_flight_runs_or_claims());
}

/// AC-M6-36-9: `edits_connection == true` still acquires `exclusive_claiming_destinations` and
/// refuses concurrent `remove_destination`, backup/exclusive claims, meta-forget, and a second
/// `edits_connection` update.
#[test]
fn ac_m6_36_9_edits_connection_acquires_exclusive_claim_and_refuses_remove() {
    use kestic_core::clock::FakeClock;
    use kestic_core::model::Run;
    use time::macros::datetime;

    let (dir, shared, dest, rev) = core_with_local_dest();
    let new_repo = dir.path().join("repo-moved");
    std::fs::create_dir_all(&new_repo).expect("mkdir moved repo");
    let mut moved = dest.clone();
    moved.kind = DestinationKind::Local { path: new_repo };

    let prepared = prepare_destination_update(
        &shared,
        &moved,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        false,
        &rev,
    )
    .expect("prepare edits_connection update");

    {
        let mut guard = shared.lock_unpoisoned();
        assert!(
            guard
                .claims
                .exclusive_claiming_destinations
                .contains(&dest.id)
        );
        assert_eq!(guard.claims.verify_in_flight_count(&dest.id), 0);
        assert!(guard.claims.has_any_active_work());
        assert!(guard.claims.has_in_flight_runs_or_claims());
        assert!(guard.claims.has_exclusive_run(&dest.id));

        assert!(matches!(
            guard.remove_destination(dest.id.as_str()),
            Err(KesticServiceErr::AlreadyRunning(_))
        ));
        assert!(matches!(
            guard.claim_destination(&shared, &dest, false),
            Err(KesticServiceErr::AlreadyRunning(_))
        ));
        assert!(matches!(
            guard.claim_destination(&shared, &dest, true),
            Err(KesticServiceErr::AlreadyRunning(_))
        ));
        let clock = FakeClock::new(datetime!(2026-12-01 10:00 UTC));
        let meta_run = Run::new_meta(&clock, dest.id.clone(), None).expect("meta run");
        let _meta_cancel = guard.claims.insert_active_run(
            &meta_run,
            None,
            "Meta",
            crate::dbus_api::ActiveRunProgressDto {
                run_id: meta_run.id().as_str().to_string(),
                kind: kestic_i18n::codes::RunKindCode::Meta,
                backup_id: None,
                backup_name: "Meta".to_string(),
                phase: kestic_i18n::codes::RunProgressPhase::Scanning,
                percent_done: 0.0,
                bytes_done: 0,
                total_bytes: 0,
                files_done: 0,
                speed_bps: 0,
                seconds_remaining: 0,
                errors: 0,
            },
        );
        assert!(
            !guard
                .claims
                .claim_meta_forget(meta_run.id(), &dest.id, false)
        );
        guard.claims.active_runs.remove(meta_run.id());
    }

    let second = prepare_destination_update(
        &shared,
        &moved,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        false,
        &rev,
    );
    assert!(matches!(second, Err(KesticServiceErr::AlreadyRunning(_))));

    drop(prepared);
    let mut guard = shared.lock_unpoisoned();
    assert!(
        !guard
            .claims
            .exclusive_claiming_destinations
            .contains(&dest.id)
    );
    assert!(!guard.claims.has_any_active_work());
    assert!(!guard.claims.has_in_flight_runs_or_claims());
    assert!(guard.remove_destination(dest.id.as_str()).is_ok());
}

/// AC-M6-36-9 (c): an error from an unlocked check maps to `NotFound` if the destination was
/// removed or `Conflict` if it was modified, and passes through unchanged otherwise.
#[test]
fn ac_m6_36_9_c_unlocked_check_error_maps_to_not_found_or_conflict() {
    let (_dir, shared, dest, rev) = core_with_local_dest();
    let secondary =
        KesticServiceErr::InvalidInput("missing stored repository password".to_string());

    assert!(matches!(
        map_unlocked_check_err(&shared, &dest.id, &rev, secondary),
        KesticServiceErr::InvalidInput(_)
    ));

    {
        let mut guard = shared.lock_unpoisoned();
        let mut next = guard.config.clone();
        next.destinations[0].name = "Vault changed".to_string();
        guard.persist_config(next).expect("persist rename");
    }
    let secondary =
        KesticServiceErr::InvalidInput("missing stored repository password".to_string());
    assert!(matches!(
        map_unlocked_check_err(&shared, &dest.id, &rev, secondary),
        KesticServiceErr::Conflict(_)
    ));

    {
        let mut guard = shared.lock_unpoisoned();
        guard
            .remove_destination(dest.id.as_str())
            .expect("remove destination");
    }
    let secondary =
        KesticServiceErr::InvalidInput("missing stored repository password".to_string());
    assert!(matches!(
        map_unlocked_check_err(&shared, &dest.id, &rev, secondary),
        KesticServiceErr::NotFound(_)
    ));
}

/// AC-M6-36-9: verify-only `UpdateDestination` and `EjectDestination` isolate removable drives
/// from each other, and `save_update` never overwrites a concurrent disconnect with stale
/// pre-check removable metadata.
#[test]
fn ac_m6_36_9_verify_only_update_and_removable_eject_isolation() {
    use crate::removable_drives::DetectedRemovableMetadata;
    use crate::service::removable::eject_destination;
    use time::macros::datetime;

    let (dir, shared, mut dest, _rev) = core_with_local_dest();
    let other_repo = dir.path().join("other-repo");
    std::fs::create_dir_all(&other_repo).expect("mkdir other repo");
    let other =
        Destination::new("Other", DestinationKind::Local { path: other_repo }).expect("other");
    dest.is_removable = true;
    dest.fs_uuid = Some("uuid-verify-eject".to_string());
    let rev = {
        let mut guard = shared.lock_unpoisoned();
        let mut next = guard.config.clone();
        next.destinations[0] = dest.clone();
        next.add_destination(other.clone()).expect("add other");
        guard.persist_config(next).expect("persist config");
        revision_of(&dest)
    };
    let mut renamed = dest.clone();
    renamed.name = "Vault renamed".to_string();

    // (a) While ejecting, prepare_destination_update refuses with AlreadyRunning.
    {
        let mut guard = shared.lock_unpoisoned();
        guard.claims.ejecting_destinations.insert(dest.id.clone());
    }
    let refused = prepare_destination_update(
        &shared,
        &renamed,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        true,
        &rev,
    );
    assert!(matches!(refused, Err(KesticServiceErr::AlreadyRunning(_))));
    {
        let mut guard = shared.lock_unpoisoned();
        guard.claims.ejecting_destinations.remove(&dest.id);
    }

    // (b) While verify-only update runs on removable dest, EjectDestination returns AlreadyRunning
    // and only dest is marked active; save_update must not clobber a concurrent disconnect.
    let prepared = prepare_destination_update(
        &shared,
        &renamed,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        true,
        &rev,
    )
    .expect("prepare verify-only update");
    {
        let guard = shared.lock_unpoisoned();
        assert!(guard.claims.has_any_activity(&dest.id));
        assert!(!guard.claims.has_any_activity(&other.id));
    }
    let eject_err = eject_destination(&shared, dest.id.as_str())
        .expect_err("eject must refuse while verify-only update runs");
    assert!(matches!(eject_err, KesticServiceErr::AlreadyRunning(_)));

    // (c) Concurrent disconnect before save_update preserves disconnected state and reminder time.
    let reminded_at = datetime!(2026-12-20 08:00 UTC);
    let rev_after_rename = {
        let mut guard = shared.lock_unpoisoned();
        guard
            .probes
            .removable_connected
            .insert(dest.id.clone(), false);
        let mut ds = guard.load_destination_maintenance_state(&dest.id);
        ds.last_unplugged_reminded_at = Some(reminded_at);
        guard
            .store_destination_maintenance_state(&dest.id, &ds)
            .expect("store maintenance state");
        let new_rev = save_verify_only(
            &mut guard,
            &dest,
            renamed,
            &rev,
            DetectedRemovableMetadata {
                is_removable: true,
                fs_uuid: Some("uuid-verify-eject".to_string()),
                drive_label: Some("USB".to_string()),
                mount_relative_path: None,
            },
            &PreCheckRemovableState {
                was_connected: Some(true),
                ..Default::default()
            },
        );
        assert_eq!(
            guard.probes.removable_connected.get(&dest.id),
            Some(&false),
            "stale pre-check removable metadata must not mark a disconnected drive connected"
        );
        let ds_after = guard.load_destination_maintenance_state(&dest.id);
        assert_eq!(
            ds_after.last_unplugged_reminded_at,
            Some(reminded_at),
            "stale pre-check removable metadata must not clear last_unplugged_reminded_at"
        );
        new_rev
    };

    // (d) Symmetric concurrent mount before save_update preserves removable identity and probe.
    {
        let mut guard = shared.lock_unpoisoned();
        guard
            .probes
            .removable_connected
            .insert(dest.id.clone(), true);
        let current = guard.config.destination(&dest.id).cloned().expect("dest");
        let mut renamed_again = current.clone();
        renamed_again.name = "Vault renamed again".to_string();
        save_verify_only(
            &mut guard,
            &current,
            renamed_again,
            &rev_after_rename,
            DetectedRemovableMetadata::default(),
            &PreCheckRemovableState::default(),
        );
        let saved = guard.config.destination(&dest.id).expect("saved dest");
        assert!(saved.is_removable);
        assert_eq!(saved.fs_uuid.as_deref(), Some("uuid-verify-eject"));
        assert_eq!(
            guard.probes.removable_connected.get(&dest.id),
            Some(&true),
            "stale pre-check non-removable metadata must not clear connected probe state"
        );
    }

    drop(prepared);
    let mut guard = shared.lock_unpoisoned();
    assert!(!guard.claims.has_any_activity(&dest.id));
    assert!(guard.remove_destination(dest.id.as_str()).is_ok());
}

/// AC-M6-36-9: `DestinationVerifyGuard::drop` still emits a deferred `RemovableBackupFinished`
/// notice even after `release_locked` ran before `save_update`.
#[test]
fn ac_m6_36_9_verify_guard_emits_deferred_safe_notice_after_release_locked() {
    use crate::notifications::{InMemoryNotificationSink, KesticEvent, NotificationAction};
    use crate::removable_drives::FakeRemovableDriveProbe;
    use kestic_core::secrets::InMemorySecretStore;

    let dir = tempfile::tempdir().expect("tempdir");
    let repo_dir = dir.path().join("repo");
    std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
    let notif_sink = Arc::new(InMemoryNotificationSink::new());
    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        secret_store: Some(Arc::new(InMemorySecretStore::new())),
        monitor_bus: crate::monitors::MonitorBusConfig {
            use_session_bus: true,
            enable_watcher: false,
            ..Default::default()
        },
        enable_system_monitors: false,
        enable_scheduler: false,
        notification_sink: Some(notif_sink.clone()),
        removable_drive_probe: Some(Arc::new(FakeRemovableDriveProbe::new(true))),
        ..Default::default()
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    let mut dest =
        Destination::new("Vault", DestinationKind::Local { path: repo_dir }).expect("dest");
    dest.is_removable = true;
    dest.fs_uuid = Some("uuid-safe-notice".to_string());
    let mut next = core.config.clone();
    next.add_destination(dest.clone()).expect("add dest");
    core.persist_config(next).expect("persist config");
    core.ephemeral
        .pending_removable_safe_notice
        .insert(dest.id.clone());
    let shared = Arc::new(Mutex::new(core));
    let mut verify_guard = {
        let mut guard = shared.lock_unpoisoned();
        DestinationVerifyGuard::acquire(&mut guard, &shared, dest.id.clone())
    };

    maybe_emit_removable_safe_notice(&shared, &dest.id);
    assert!(
        notif_sink.snapshot().is_empty(),
        "safe notice must not emit while verify_in_flight is held"
    );
    {
        let mut guard = shared.lock_unpoisoned();
        assert_eq!(guard.claims.verify_in_flight_count(&dest.id), 1);
        assert!(
            guard
                .ephemeral
                .pending_removable_safe_notice
                .contains(&dest.id),
            "safe notice must stay pending while verify_in_flight is held"
        );
        verify_guard.release_locked(&mut guard);
        assert_eq!(guard.claims.verify_in_flight_count(&dest.id), 0);
    }

    drop(verify_guard);
    let guard = shared.lock_unpoisoned();
    assert!(
        !guard
            .ephemeral
            .pending_removable_safe_notice
            .contains(&dest.id),
        "safe notice must be drained on Drop even when release_locked ran first"
    );
    let notices = notif_sink.take();
    assert_eq!(notices.len(), 1, "expected 1 deferred safe notice");
    assert_eq!(notices[0].event, KesticEvent::RemovableBackupFinished);
    assert_eq!(
        notices[0].actions,
        vec![NotificationAction::EjectDestination(
            dest.id.as_str().to_string()
        )],
        "mounted removable drive must include EjectDestination action"
    );
}

/// AC-M6-36-9: `other_repository` releases both verify and exclusive claims before snapshotting
/// `StatePublication`, so `DestinationSummaryDto.busy` is `false` in the returned publication.
#[test]
fn ac_m6_36_9_other_repository_releases_claim_before_state_publication() {
    let (_dir, shared, dest, rev) = core_with_local_dest();

    for exclusive in [false, true] {
        let mut update_claim = {
            let mut guard = shared.lock_unpoisoned();
            if exclusive {
                Some(DestinationUpdateGuard::Exclusive(
                    DestinationUpdateClaim::acquire(&mut guard, &shared, dest.id.clone()),
                ))
            } else {
                Some(DestinationUpdateGuard::Verify(
                    DestinationVerifyGuard::acquire(&mut guard, &shared, dest.id.clone()),
                ))
            }
        };

        let (dto, publication) =
            other_repository(&shared, &dest.id, &rev, &mut update_claim).expect("other repository");
        assert_eq!(dto.outcome, DestinationUpdateOutcome::OtherRepository);
        let summary = publication
            .state_dto()
            .destinations
            .iter()
            .find(|d| d.destination.id == dest.id)
            .expect("destination summary");
        assert!(
            !summary.busy,
            "StatePublication from other_repository must report busy == false (exclusive={exclusive})"
        );
        let guard = shared.lock_unpoisoned();
        assert!(guard.claims.verify_in_flight.is_empty());
        assert!(guard.claims.exclusive_claiming_destinations.is_empty());
    }
}

/// #840 (a): A verify-only `UpdateDestination` (`credentials_entered == false`, unchanged
/// connection, not `InitNew`) must never overwrite newer stored credentials with stale
/// `or_stored` credentials (including on `persist_config` rollback), while `credentials_entered ==
/// true` still persists the entered credentials.
#[test]
fn save_update_verify_only_does_not_overwrite_newer_credentials() {
    use kestic_core::secrets::InMemorySecretStore;
    use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};

    let dir = tempfile::tempdir().expect("tempdir");
    let store = Arc::new(InMemorySecretStore::new());
    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        secret_store: Some(store.clone()),
        monitor_bus: crate::monitors::MonitorBusConfig {
            use_session_bus: true,
            enable_watcher: false,
            ..Default::default()
        },
        enable_system_monitors: false,
        enable_scheduler: false,
        ..Default::default()
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    let dest = Destination::new(
        "RestVault",
        DestinationKind::Rest {
            url: "https://backup.example.com/repo".to_string(),
            username: Some("alice".to_string()),
        },
    )
    .expect("dest");
    store
        .set_secret(
            &dest.id,
            &SecretKind::Rest,
            &SecretValue::from_str_secret("CRED_OLD"),
        )
        .expect("seed CRED_OLD");
    let mut next = core.config.clone();
    next.add_destination(dest.clone()).expect("add dest");
    core.persist_config(next).expect("persist config");
    let rev = revision_of(&dest);
    let shared = Arc::new(Mutex::new(core));
    let get_rest = || {
        store
            .get_secret(&dest.id, &SecretKind::Rest)
            .expect("get secret")
            .expect("secret present")
            .as_str()
            .expect("utf8")
            .to_string()
    };

    // Call A: verify-only update captures stale `or_stored` credentials (`CRED_OLD`).
    let stale_or_stored = BackendCredentials::none()
        .or_stored(&dest, store.as_ref())
        .expect("or_stored CRED_OLD");
    let mut renamed = dest.clone();
    renamed.name = "RestVault Renamed".to_string();

    // Call B: concurrent credential-only edit writes `CRED_NEW` (revision unchanged).
    store
        .set_secret(
            &dest.id,
            &SecretKind::Rest,
            &SecretValue::from_str_secret("CRED_NEW"),
        )
        .expect("write CRED_NEW");

    let run_cred_save = |saved: &Destination,
                         updated: Destination,
                         credentials: BackendCredentials,
                         credentials_entered: bool,
                         r: &str| {
        save_update(
            &mut shared.lock_unpoisoned(),
            saved,
            updated,
            Accepted {
                credentials,
                credentials_entered,
                repository_id: None,
                new_repository: false,
            },
            r,
            None,
            &PreCheckRemovableState::default(),
        )
    };

    // Call A saves: must NOT overwrite `CRED_NEW` with stale `CRED_OLD`.
    let rev2 = run_cred_save(&dest, renamed.clone(), stale_or_stored.clone(), false, &rev)
        .expect("verify-only save");
    assert_eq!(
        get_rest(),
        "CRED_NEW",
        "verify-only save must not overwrite newer stored credentials"
    );

    // Call A with failing `persist_config` rollback must also leave `CRED_NEW` intact.
    {
        let parent_file = dir.path().join("not-a-dir");
        std::fs::write(&parent_file, b"blocker").expect("write blocker");
        shared.lock_unpoisoned().config_path = parent_file.join("config.toml");
        let mut renamed2 = renamed.clone();
        renamed2.name = "RestVault Fail".to_string();
        let err = run_cred_save(&renamed, renamed2, stale_or_stored, false, &rev2)
            .expect_err("persist_config must fail");
        assert!(
            matches!(err, KesticServiceErr::Internal(_)),
            "expected persist_config I/O error"
        );
        shared.lock_unpoisoned().config_path = dir.path().join("config.toml");
    }
    assert_eq!(
        get_rest(),
        "CRED_NEW",
        "rollback of verify-only save must not restore stale CRED_OLD"
    );

    // Positive check: `credentials_entered == true` still persists entered credentials.
    let entered_creds = BackendSecrets::parse(r#"{"rest_password":"CRED_ENTERED"}"#)
        .expect("parse secrets")
        .credentials();
    let mut renamed3 = renamed.clone();
    renamed3.name = "RestVault Entered".to_string();
    run_cred_save(&renamed, renamed3, entered_creds, true, &rev2)
        .expect("credentials_entered save");
    assert_eq!(
        get_rest(),
        "CRED_ENTERED",
        "credentials_entered == true must persist new credentials"
    );
}

fn avail_dto(
    id: &DestinationId,
    reachable: bool,
    detail: Option<&str>,
    checked_at_unix: i64,
) -> crate::dbus_api::DestinationAvailabilityDto {
    crate::dbus_api::DestinationAvailabilityDto {
        destination_id: id.as_str().to_string(),
        reachable,
        detail: detail.map(str::to_string),
        checked_at_unix,
    }
}

fn local_probe(
    id: &DestinationId,
    connected: bool,
    detail: Option<&str>,
    uuid_mismatch: Option<(&str, &str)>,
    checked_at_unix: i64,
) -> crate::removable_drives::LocalDestinationProbe {
    crate::removable_drives::LocalDestinationProbe {
        availability: avail_dto(id, connected, detail, checked_at_unix),
        is_removable: true,
        connected,
        uuid_mismatch: uuid_mismatch.map(|(u, l)| (u.to_string(), l.to_string())),
        shifted_path: None,
        refreshed_label: None,
    }
}

fn set_initial_connected(guard: &mut DaemonCore, id: &DestinationId, initial: Option<bool>) {
    guard.probes.dest_uuid_mismatch.remove(id);
    guard.probes.dest_uuid_mismatch_found.remove(id);
    match initial {
        Some(v) => {
            guard.probes.removable_connected.insert(id.clone(), v);
        }
        None => {
            guard.probes.removable_connected.remove(id);
        }
    }
}

fn run_verify_save_after_probe(
    shared: &Arc<Mutex<DaemonCore>>,
    saved: &Destination,
    rev: &str,
    probes: Vec<(crate::removable_drives::LocalDestinationProbe, bool)>,
    new_meta: &crate::removable_drives::DetectedRemovableMetadata,
) -> String {
    use crate::service::removable::apply_single_removable_probe;

    let prepared = prepare_verify_only(shared, saved, rev);
    let pre = prepared.pre_check_removable.clone();
    let rev_out = {
        let mut guard = shared.lock_unpoisoned();
        let now = guard.clock.now_utc();
        for (probe, allow_arming) in probes {
            let _ = apply_single_removable_probe(&mut guard, &saved.id, probe, now, allow_arming);
        }
        save_verify_only(
            &mut guard,
            saved,
            saved.clone(),
            rev,
            new_meta.clone(),
            &pre,
        )
    };
    drop(prepared);
    rev_out
}

fn prepare_verify_only<'a>(
    shared: &'a Arc<Mutex<DaemonCore>>,
    dest: &Destination,
    rev: &str,
) -> PreparedUpdate<'a> {
    prepare_destination_update(
        shared,
        dest,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        true,
        rev,
    )
    .expect("prepare verify-only update")
}

fn save_verify_only(
    guard: &mut DaemonCore,
    saved: &Destination,
    updated: Destination,
    rev: &str,
    meta: crate::removable_drives::DetectedRemovableMetadata,
    pre_check: &PreCheckRemovableState,
) -> String {
    save_update(
        guard,
        saved,
        updated,
        Accepted {
            credentials: BackendCredentials::none(),
            credentials_entered: false,
            repository_id: None,
            new_repository: false,
        },
        rev,
        Some(meta),
        pre_check,
    )
    .expect("save verify-only update")
}

fn seed_mismatch_state(
    guard: &mut DaemonCore,
    dest_id: &DestinationId,
    uuid: &str,
    detail: &str,
    checked_at_unix: i64,
) {
    guard
        .probes
        .removable_connected
        .insert(dest_id.clone(), false);
    guard.probes.dest_uuid_mismatch.insert(dest_id.clone());
    guard
        .probes
        .dest_uuid_mismatch_found
        .insert(dest_id.clone(), uuid.to_string());
    guard.probes.record_dest_availability(
        dest_id.clone(),
        avail_dto(dest_id, false, Some(detail), checked_at_unix),
    );
}

fn assert_clears_preexisting_uuid_mismatch(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &Destination,
    new_meta: &crate::removable_drives::DetectedRemovableMetadata,
) -> String {
    use time::macros::datetime;

    let reminded_at = datetime!(2026-12-20 08:00 UTC);
    let seq_before = {
        let mut guard = shared.lock_unpoisoned();
        let mut next = guard.config.clone();
        next.destinations[0] = dest.clone();
        guard.persist_config(next).expect("persist config");
        seed_mismatch_state(
            &mut guard,
            &dest.id,
            "uuid-old-wrong",
            "different drive mounted at /media/USB",
            10,
        );
        let mut ds = guard.load_destination_maintenance_state(&dest.id);
        ds.last_unplugged_reminded_at = Some(reminded_at);
        guard
            .store_destination_maintenance_state(&dest.id, &ds)
            .expect("store maint state");
        guard.probes.dest_availability_seq(&dest.id)
    };
    let rev = revision_of(dest);
    let prepared = prepare_verify_only(shared, dest, &rev);
    let pre_check = prepared.pre_check_removable.clone();

    let rev_after = {
        let mut guard = shared.lock_unpoisoned();
        let r = save_verify_only(
            &mut guard,
            dest,
            dest.clone(),
            &rev,
            new_meta.clone(),
            &pre_check,
        );
        assert!(
            !guard.probes.dest_uuid_mismatch.contains(&dest.id),
            "dest_uuid_mismatch must be cleared after saving new drive on same path"
        );
        assert_eq!(
            guard.probes.removable_connected.get(&dest.id),
            Some(&true),
            "removable_connected must be true after saving new drive on same path"
        );
        let avail = guard
            .probes
            .dest_availability
            .get(&dest.id)
            .expect("availability entry");
        assert!(avail.reachable, "stale unreachable availability must clear");
        assert!(
            avail.detail.is_none(),
            "stale mismatch detail must be cleared: {:?}",
            avail.detail
        );
        assert!(
            guard.probes.dest_availability_seq(&dest.id) > seq_before,
            "dest_availability_seq must advance to reject stale in-flight mismatch probes"
        );
        assert_eq!(
            guard
                .load_destination_maintenance_state(&dest.id)
                .last_unplugged_reminded_at,
            None,
            "last_unplugged_reminded_at must be cleared"
        );
        r
    };
    drop(prepared);
    rev_after
}

/// #840 (b): `UpdateDestination` on the same path after `UuidMismatch` clears
/// `dest_uuid_mismatch`, sets `removable_connected = true`, clears stale mismatch
/// `dest_availability`, advances `dest_availability_seq`, and clears
/// `last_unplugged_reminded_at` — while preserving genuine mid-check disconnects, mid-check
/// wrong-drive swaps, and mid-check unplugs after a pre-existing mismatch.
#[test]
fn save_update_clears_preexisting_uuid_mismatch_without_masking_midcheck_disconnect() {
    use crate::removable_drives::DetectedRemovableMetadata;

    let (_dir, shared, mut dest, _rev) = core_with_local_dest();
    dest.is_removable = true;
    dest.fs_uuid = Some("uuid-old-drive".to_string());
    let new_meta = DetectedRemovableMetadata {
        is_removable: true,
        fs_uuid: Some("uuid-new-drive".to_string()),
        drive_label: Some("NewUSB".to_string()),
        mount_relative_path: None,
    };

    // (1) Pre-existing UuidMismatch -> save_update clears mismatch, sets connected=true,
    // clears stale detail, advances seq, and clears last_unplugged_reminded_at.
    let rev_after_1 = assert_clears_preexisting_uuid_mismatch(&shared, &dest, &new_meta);

    // (2) Genuine mid-check disconnect (was_connected = true -> false during check) is preserved.
    let saved_1 = shared
        .lock_unpoisoned()
        .config
        .destination(&dest.id)
        .cloned()
        .expect("saved");
    let prepared_2 = prepare_verify_only(&shared, &saved_1, &rev_after_1);
    let pre_2 = prepared_2.pre_check_removable.clone();
    let rev_after_2 = {
        let mut guard = shared.lock_unpoisoned();
        guard
            .probes
            .removable_connected
            .insert(dest.id.clone(), false);
        let r = save_verify_only(
            &mut guard,
            &saved_1,
            saved_1.clone(),
            &rev_after_1,
            new_meta.clone(),
            &pre_2,
        );
        assert_eq!(guard.probes.removable_connected.get(&dest.id), Some(&false));
        r
    };
    drop(prepared_2);

    // (3) Mid-check wrong-drive swap (was_connected = true -> dest_uuid_mismatch + false + seq++)
    // preserves mismatch and disconnected state.
    {
        let mut guard = shared.lock_unpoisoned();
        set_initial_connected(&mut guard, &dest.id, Some(true));
    }
    let swap_probe = local_probe(
        &dest.id,
        false,
        Some("different drive mounted at /media/USB"),
        Some(("uuid-wrong-3", "Wrong3")),
        20,
    );
    let rev_after_3 = run_verify_save_after_probe(
        &shared,
        &saved_1,
        &rev_after_2,
        vec![(swap_probe, true)],
        &new_meta,
    );
    {
        let guard = shared.lock_unpoisoned();
        assert!(guard.probes.dest_uuid_mismatch.contains(&dest.id));
        assert_eq!(guard.probes.removable_connected.get(&dest.id), Some(&false));
        let avail = guard
            .probes
            .dest_availability
            .get(&dest.id)
            .expect("mismatch availability");
        assert!(!avail.reachable);
        assert!(avail.detail.is_some());
    }

    // (4) Pre-existing UuidMismatch followed by non-arming mid-check unplug preserves false.
    assert_midcheck_unplug_after_uuid_mismatch(&shared, &saved_1, &rev_after_3, &new_meta);
    // (5) Pre-existing UuidMismatch (uuid-b) followed by mid-check swap to third wrong drive
    // (uuid-c) preserves dest_uuid_mismatch and removable_connected == false.
    assert_midcheck_wrong_drive_swap_after_uuid_mismatch(
        &shared,
        &saved_1,
        &rev_after_3,
        &new_meta,
    );
    // (6) Non-arming mid-check unplug / UuidMismatch starting from was_connected == None or
    // Some(false) preserves removable_connected == Some(false) and unreachable availability.
    assert_midcheck_unplug_from_none_or_false(&shared, &saved_1, &rev_after_3, &new_meta);
    // (7) Overlapping arming re-probe of the same wrong drive clears mismatch on save;
    // mid-check uuid-b -> uuid-c -> uuid-b swap keeps uuid-b mismatched;
    // replugged previously-disconnected drive saved before monitor probe becomes connected;
    // concurrent mismatch for newly saved UUID from non-mismatch state resolves on save.
    assert_overlapping_same_wrong_drive_and_replugged_save(
        &shared,
        &saved_1,
        &rev_after_3,
        &new_meta,
    );
}

fn assert_overlapping_same_wrong_drive_and_replugged_save(
    shared: &Arc<Mutex<DaemonCore>>,
    saved: &Destination,
    rev: &str,
    new_meta: &crate::removable_drives::DetectedRemovableMetadata,
) {
    let detail = "different drive mounted at /media/USB (found UUID uuid-new-drive)";
    seed_mismatch_state(
        &mut shared.lock_unpoisoned(),
        &saved.id,
        "uuid-new-drive",
        detail,
        60,
    );
    let probe = local_probe(
        &saved.id,
        false,
        Some(detail),
        Some(("uuid-new-drive", "NewUSB")),
        61,
    );
    let rev_7b = run_verify_save_after_probe(shared, saved, rev, vec![(probe, true)], new_meta);
    {
        let guard = shared.lock_unpoisoned();
        assert!(!guard.probes.dest_uuid_mismatch.contains(&saved.id));
        assert!(
            !guard
                .probes
                .dest_uuid_mismatch_found
                .contains_key(&saved.id)
        );
        assert_eq!(guard.probes.removable_connected.get(&saved.id), Some(&true));
        assert!(guard.probes.dest_availability[&saved.id].reachable);
    }

    let rev_7c = assert_uuid_b_c_b_swap(shared, saved, &rev_7b, new_meta);
    let rev_after_replug = assert_replugged_save(shared, saved, &rev_7c, new_meta);
    assert_concurrent_mismatch_for_new_uuid_from_non_mismatch(
        shared,
        saved,
        &rev_after_replug,
        new_meta,
    );
}

fn assert_uuid_b_c_b_swap(
    shared: &Arc<Mutex<DaemonCore>>,
    saved: &Destination,
    rev_7b: &str,
    new_meta: &crate::removable_drives::DetectedRemovableMetadata,
) -> String {
    let mut uuid_c_meta = new_meta.clone();
    uuid_c_meta.fs_uuid = Some("uuid-c".to_string());
    let detail_b = "different drive mounted at /media/USB (found UUID uuid-b)";
    seed_mismatch_state(
        &mut shared.lock_unpoisoned(),
        &saved.id,
        "uuid-b",
        detail_b,
        62,
    );
    let probe_c = local_probe(
        &saved.id,
        false,
        Some("different drive mounted at /media/USB (found UUID uuid-c)"),
        Some(("uuid-c", "DriveC")),
        63,
    );
    let probe_b = local_probe(
        &saved.id,
        false,
        Some(detail_b),
        Some(("uuid-b", "DriveB")),
        64,
    );
    let rev_7c = run_verify_save_after_probe(
        shared,
        saved,
        rev_7b,
        vec![(probe_c, false), (probe_b, false)],
        &uuid_c_meta,
    );
    let guard = shared.lock_unpoisoned();
    assert!(guard.probes.dest_uuid_mismatch.contains(&saved.id));
    assert_eq!(
        guard.probes.removable_connected.get(&saved.id),
        Some(&false)
    );
    assert!(!guard.probes.dest_availability[&saved.id].reachable);
    rev_7c
}

fn assert_replugged_save(
    shared: &Arc<Mutex<DaemonCore>>,
    saved: &Destination,
    rev_7b: &str,
    new_meta: &crate::removable_drives::DetectedRemovableMetadata,
) -> String {
    use time::macros::datetime;

    let reminded_at = datetime!(2026-12-20 09:00 UTC);
    {
        let mut guard = shared.lock_unpoisoned();
        set_initial_connected(&mut guard, &saved.id, Some(false));
        guard.probes.record_dest_availability(
            saved.id.clone(),
            avail_dto(&saved.id, false, Some("removable drive not connected"), 65),
        );
        let mut ds = guard.load_destination_maintenance_state(&saved.id);
        ds.last_unplugged_reminded_at = Some(reminded_at);
        guard
            .store_destination_maintenance_state(&saved.id, &ds)
            .expect("store maint 7b");
    }
    let rev_out = run_verify_save_after_probe(shared, saved, rev_7b, vec![], new_meta);
    let mut guard = shared.lock_unpoisoned();
    assert_eq!(guard.probes.removable_connected.get(&saved.id), Some(&true));
    assert!(guard.probes.dest_availability[&saved.id].reachable);
    assert_eq!(
        guard
            .load_destination_maintenance_state(&saved.id)
            .last_unplugged_reminded_at,
        None
    );
    rev_out
}

fn assert_concurrent_mismatch_for_new_uuid_from_non_mismatch(
    shared: &Arc<Mutex<DaemonCore>>,
    saved: &Destination,
    initial_rev: &str,
    new_meta: &crate::removable_drives::DetectedRemovableMetadata,
) {
    let mut rev = initial_rev.to_string();
    for initial in [None, Some(false), Some(true)] {
        set_initial_connected(&mut shared.lock_unpoisoned(), &saved.id, initial);
        let probe = local_probe(
            &saved.id,
            false,
            Some("different drive NewUSB mounted"),
            Some(("uuid-new-drive", "NewUSB")),
            70,
        );
        rev = run_verify_save_after_probe(shared, saved, &rev, vec![(probe, false)], new_meta);
        let guard = shared.lock_unpoisoned();
        assert!(!guard.probes.dest_uuid_mismatch.contains(&saved.id));
        assert!(
            !guard
                .probes
                .dest_uuid_mismatch_found
                .contains_key(&saved.id)
        );
        assert_eq!(guard.probes.removable_connected.get(&saved.id), Some(&true));
        assert!(guard.probes.dest_availability[&saved.id].reachable);
    }
}

fn assert_midcheck_unplug_after_uuid_mismatch(
    shared: &Arc<Mutex<DaemonCore>>,
    saved: &Destination,
    rev: &str,
    new_meta: &crate::removable_drives::DetectedRemovableMetadata,
) {
    {
        let mut guard = shared.lock_unpoisoned();
        guard
            .probes
            .removable_connected
            .insert(saved.id.clone(), false);
        guard.probes.dest_uuid_mismatch.insert(saved.id.clone());
    }
    let probe = local_probe(&saved.id, false, None, None, 30);
    run_verify_save_after_probe(shared, saved, rev, vec![(probe, false)], new_meta);
    let guard = shared.lock_unpoisoned();
    assert_eq!(
        guard.probes.removable_connected.get(&saved.id),
        Some(&false)
    );
}

fn assert_midcheck_wrong_drive_swap_after_uuid_mismatch(
    shared: &Arc<Mutex<DaemonCore>>,
    saved: &Destination,
    rev: &str,
    new_meta: &crate::removable_drives::DetectedRemovableMetadata,
) {
    seed_mismatch_state(
        &mut shared.lock_unpoisoned(),
        &saved.id,
        "uuid-b",
        "different drive uuid-b mounted",
        35,
    );
    let probe = local_probe(
        &saved.id,
        false,
        Some("different drive uuid-c mounted"),
        Some(("uuid-c", "WrongC")),
        40,
    );
    run_verify_save_after_probe(shared, saved, rev, vec![(probe, false)], new_meta);
    let guard = shared.lock_unpoisoned();
    assert!(guard.probes.dest_uuid_mismatch.contains(&saved.id));
    assert_eq!(
        guard.probes.removable_connected.get(&saved.id),
        Some(&false)
    );
    assert!(!guard.probes.dest_availability[&saved.id].reachable);
}

fn assert_midcheck_unplug_from_none_or_false(
    shared: &Arc<Mutex<DaemonCore>>,
    saved: &Destination,
    rev: &str,
    new_meta: &crate::removable_drives::DetectedRemovableMetadata,
) {
    for initial in [None, Some(false)] {
        for mismatch in [None, Some(("uuid-wrong", "Wrong"))] {
            set_initial_connected(&mut shared.lock_unpoisoned(), &saved.id, initial);
            let detail = mismatch.map(|_| "different drive Wrong mounted");
            let probe = local_probe(&saved.id, false, detail, mismatch, 50);
            run_verify_save_after_probe(shared, saved, rev, vec![(probe, false)], new_meta);
            let guard = shared.lock_unpoisoned();
            assert_eq!(
                guard.probes.dest_uuid_mismatch.contains(&saved.id),
                mismatch.is_some()
            );
            assert_eq!(
                guard.probes.removable_connected.get(&saved.id),
                Some(&false)
            );
            assert!(!guard.probes.dest_availability[&saved.id].reachable);
        }
    }
}

/// #840 (b) / #843: `connected_meanwhile` uses the pre-check snapshot (`was != Some(true) &&
/// now == Some(true)`) so a mid-check mount protects against stale non-removable metadata, while
/// a drive that was already connected before the check and is now detected as non-removable
/// clears its removable metadata and `removable_connected`.
#[test]
fn save_update_connected_meanwhile_uses_pre_check_snapshot() {
    use crate::removable_drives::DetectedRemovableMetadata;

    let (_dir, shared, mut dest, _rev) = core_with_local_dest();
    dest.is_removable = true;
    dest.fs_uuid = Some("uuid-conn-meanwhile".to_string());
    let rev = {
        let mut guard = shared.lock_unpoisoned();
        let mut next = guard.config.clone();
        next.destinations[0] = dest.clone();
        guard.persist_config(next).expect("persist config");
        guard
            .probes
            .removable_connected
            .insert(dest.id.clone(), false);
        revision_of(&dest)
    };

    let run_non_removable_rename =
        |name: &str, r: &str, mid_check: fn(&mut DaemonCore, &DestinationId)| {
            let cur = shared
                .lock_unpoisoned()
                .config
                .destination(&dest.id)
                .cloned()
                .expect("cur");
            let prepared = prepare_verify_only(&shared, &cur, r);
            let pre = prepared.pre_check_removable.clone();
            let out = {
                let mut guard = shared.lock_unpoisoned();
                mid_check(&mut guard, &dest.id);
                let mut renamed = cur.clone();
                renamed.name = name.to_string();
                save_verify_only(
                    &mut guard,
                    &cur,
                    renamed,
                    r,
                    DetectedRemovableMetadata::default(),
                    &pre,
                )
            };
            drop(prepared);
            out
        };

    // (1) Pre-check was_connected = Some(false), mid-check mount sets now = Some(true).
    let rev_2 = run_non_removable_rename("Vault Mounted", &rev, |g, id| {
        g.probes.removable_connected.insert(id.clone(), true);
    });
    {
        let guard = shared.lock_unpoisoned();
        assert!(
            guard
                .config
                .destination(&dest.id)
                .expect("saved")
                .is_removable
        );
        assert_eq!(guard.probes.removable_connected.get(&dest.id), Some(&true));
    }

    // (2) Pre-check was_connected = Some(true), now = Some(true): NOT connected_meanwhile.
    let _rev_3 = run_non_removable_rename("Vault NonRemovable", &rev_2, |_, _| {});
    {
        let guard = shared.lock_unpoisoned();
        assert!(
            !guard
                .config
                .destination(&dest.id)
                .expect("saved")
                .is_removable
        );
        assert!(!guard.probes.removable_connected.contains_key(&dest.id));
    }

    // (3) Pre-check was_connected = Some(true), unrelated reachable:false availability bump
    // does not trigger connected_meanwhile, so non-removable pre-check clears removable state.
    let rev_3 = {
        let mut guard = shared.lock_unpoisoned();
        let mut next = guard.config.clone();
        next.destinations[0].is_removable = true;
        next.destinations[0].fs_uuid = Some("uuid-conn-meanwhile".to_string());
        guard.persist_config(next).expect("persist config 3");
        guard
            .probes
            .removable_connected
            .insert(dest.id.clone(), true);
        revision_of(&guard.config.destinations[0])
    };
    run_non_removable_rename("Vault UnrelatedBump", &rev_3, |g, id| {
        g.probes.record_dest_availability(
            id.clone(),
            avail_dto(id, false, Some("transient error"), 60),
        );
    });
    let guard = shared.lock_unpoisoned();
    assert!(
        !guard
            .config
            .destination(&dest.id)
            .expect("saved")
            .is_removable
    );
    assert!(!guard.probes.removable_connected.contains_key(&dest.id));
}
