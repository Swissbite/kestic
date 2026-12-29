// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::service::state::{DaemonRunConfig, isolated_unit_run_config as isolated_run_config};

/// AC-M3-11-2 (#771-1.1): `has_any_active_work()` and `has_in_flight_runs_or_claims()` are
/// `true` while a `DestinationUpdateClaim` is held, and `false` once released.
#[test]
fn ac_771_1_1_destination_update_claim_blocks_has_any_active_work() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cfg = isolated_run_config(dir.path());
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

fn core_with_local_dest() -> (
    tempfile::TempDir,
    Arc<Mutex<DaemonCore>>,
    Destination,
    String,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo_dir = dir.path().join("repo");
    std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
    let cfg = isolated_run_config(dir.path());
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

/// AC-M6-36-9: `DestinationVerifyGuard::drop` still emits a deferred `RemovableBackupFinished`
/// notice even after `release_locked` ran before `save_update`.
#[test]
fn ac_m6_36_9_verify_guard_emits_deferred_safe_notice_after_release_locked() {
    use crate::notifications::{InMemoryNotificationSink, KesticEvent, NotificationAction};
    use crate::removable_drives::FakeRemovableDriveProbe;

    let dir = tempfile::tempdir().expect("tempdir");
    let repo_dir = dir.path().join("repo");
    std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
    let notif_sink = Arc::new(InMemoryNotificationSink::new());
    let cfg = DaemonRunConfig {
        notification_sink: Some(notif_sink.clone()),
        removable_drive_probe: Some(Arc::new(FakeRemovableDriveProbe::new(true))),
        ..isolated_run_config(dir.path())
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
        secret_store: Some(store.clone()),
        ..isolated_run_config(dir.path())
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

/// #840 test gap: `save_update` refuses with `AlreadyRunning` while `ejecting_destinations`
/// contains `dest.id`, leaving config and secrets unchanged.
#[test]
fn save_update_refuses_while_ejecting() {
    use kestic_core::secrets::{InMemorySecretStore, SecretKind, SecretStore, SecretValue};
    let dir = tempfile::tempdir().expect("tempdir");
    let repo_dir = dir.path().join("repo");
    std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
    let store = Arc::new(InMemorySecretStore::new());
    let cfg = DaemonRunConfig {
        secret_store: Some(store.clone()),
        ..isolated_run_config(dir.path())
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    let dest = Destination::new("Vault", DestinationKind::Local { path: repo_dir }).expect("dest");
    let kept_pw = kestic_test_support::password::strong_password();
    store
        .set_secret(
            &dest.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret(&kept_pw),
        )
        .expect("seed pw");
    let mut next = core.config.clone();
    next.add_destination(dest.clone()).expect("add dest");
    core.persist_config(next).expect("persist config");
    let rev = revision_of(&dest);
    core.claims.ejecting_destinations.insert(dest.id.clone());

    let mut renamed = dest.clone();
    renamed.name = "Vault Renamed".to_string();
    let err = save_update(
        &mut core,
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
    .expect_err("save_update must refuse while ejecting");
    assert!(
        matches!(err, KesticServiceErr::AlreadyRunning(ref msg) if msg.contains("ejected")),
        "expected AlreadyRunning(ejected)"
    );
    assert_eq!(
        core.config.destination(&dest.id).expect("dest").name,
        "Vault",
        "config must stay unchanged after refused save"
    );
    assert_eq!(
        store
            .get_secret(&dest.id, &SecretKind::Repo)
            .expect("get")
            .expect("present")
            .as_str()
            .expect("utf8"),
        kept_pw.as_str(),
        "secret store must stay unchanged after refused save"
    );
}

type SecretHook = Box<dyn Fn() + Send + Sync>;

struct HookSecretStore {
    on_get: Mutex<Option<SecretHook>>,
    reply: Result<Option<SecretValue>, kestic_core::secrets::SecretError>,
}

impl kestic_core::secrets::SecretStore for HookSecretStore {
    fn set_secret(
        &self,
        _target_id: &DestinationId,
        _kind: &SecretKind,
        _value: &SecretValue,
    ) -> Result<(), kestic_core::secrets::SecretError> {
        Ok(())
    }

    fn get_secret(
        &self,
        _target_id: &DestinationId,
        _kind: &SecretKind,
    ) -> Result<Option<SecretValue>, kestic_core::secrets::SecretError> {
        if let Some(hook) = self.on_get.lock_unpoisoned().take() {
            hook();
        }
        self.reply.clone()
    }

    fn delete_secret(
        &self,
        _target_id: &DestinationId,
        _kind: &SecretKind,
    ) -> Result<(), kestic_core::secrets::SecretError> {
        Ok(())
    }
}

fn run_unlocked_err_case(
    dest: &Destination,
    reply: Result<Option<SecretValue>, kestic_core::secrets::SecretError>,
    mutation: Option<&str>,
) -> KesticServiceErr {
    use kestic_core::destination::input::DestinationInput;

    let dir = tempfile::tempdir().expect("tempdir");
    if let DestinationKind::Local { path } = &dest.kind {
        std::fs::create_dir_all(path).expect("mkdir local repo");
    }
    let cfg = isolated_run_config(dir.path());
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    let mut next = core.config.clone();
    next.add_destination(dest.clone()).expect("add dest");
    core.persist_config(next).expect("persist config");
    let rev = revision_of(dest);
    let shared = Arc::new(Mutex::new(core));
    let dest_id = dest.id.clone();
    let hook: Option<SecretHook> = mutation.map(|kind| {
        let shared_h = Arc::clone(&shared);
        let id_h = dest_id.clone();
        let kind_s = kind.to_string();
        Box::new(move || {
            let mut guard = shared_h.lock_unpoisoned();
            match kind_s.as_str() {
                "rename" => {
                    let mut n = guard.config.clone();
                    n.destinations[0].name = "Concurrent Rename".to_string();
                    guard.persist_config(n).expect("persist rename");
                }
                "remove" => {
                    guard.remove_destination(id_h.as_str()).expect("remove");
                }
                _ => unreachable!(),
            }
        }) as SecretHook
    });
    shared.lock_unpoisoned().secret_store = Arc::new(HookSecretStore {
        on_get: Mutex::new(hook),
        reply,
    });
    let input = DestinationInput::with_id(dest.id.clone(), &dest.name, dest.kind.clone());
    let dest_json = serde_json::to_string(&input).expect("json");
    let repo_pw = kestic_test_support::password::strong_password();
    update_destination_unlocked(&shared, &dest_json, "connect", &repo_pw, "{}", true, &rev)
        .err()
        .expect("expected update_destination_unlocked error")
}

/// #840 test gap: exercises all three `map_unlocked_check_err` call sites end-to-end through
/// `update_destination_unlocked`:
/// (a) `update.rs:412` (`or_stored` error on `Generic` `azure:` destination),
/// (b) `update.rs:414` (`refuse_missing_credentials` error on `Generic` `azure:` destination),
/// (c) `update.rs:429` (`verify_edited_connection` error on `Local` destination).
#[test]
fn update_destination_unlocked_maps_all_three_unlocked_check_err_sites_to_conflict_and_not_found() {
    use kestic_core::destination::generic::EnvVar;
    use kestic_core::secrets::SecretError;

    let azure_dest = Destination::new(
        "AzureVault",
        DestinationKind::Generic {
            url: "azure:container:/path".to_string(),
            env: vec![EnvVar {
                name: "AZURE_ACCOUNT_KEY".to_string(),
                secret: true,
                value: None,
            }],
        },
    )
    .expect("azure dest");

    // (a) Site 1: or_stored error -> SecretStoreLocked / Conflict / NotFound.
    let locked = Err(SecretError::LockedOrPromptRequired("locked".to_string()));
    assert!(matches!(
        run_unlocked_err_case(&azure_dest, locked.clone(), None),
        KesticServiceErr::SecretStoreLocked(_)
    ));
    assert!(matches!(
        run_unlocked_err_case(&azure_dest, locked.clone(), Some("rename")),
        KesticServiceErr::Conflict(_)
    ));
    assert!(matches!(
        run_unlocked_err_case(&azure_dest, locked, Some("remove")),
        KesticServiceErr::NotFound(_)
    ));

    // (b) Site 2: refuse_missing_credentials error -> InvalidInput / Conflict / NotFound.
    assert!(matches!(
        run_unlocked_err_case(&azure_dest, Ok(None), None),
        KesticServiceErr::InvalidInput(_)
    ));
    assert!(matches!(
        run_unlocked_err_case(&azure_dest, Ok(None), Some("rename")),
        KesticServiceErr::Conflict(_)
    ));
    assert!(matches!(
        run_unlocked_err_case(&azure_dest, Ok(None), Some("remove")),
        KesticServiceErr::NotFound(_)
    ));

    // (c) Site 3: verify_edited_connection error on Local -> InvalidInput / Conflict / NotFound.
    let local_dir = tempfile::tempdir().expect("tempdir");
    let local_dest = Destination::new(
        "LocalVault",
        DestinationKind::Local {
            path: local_dir.path().join("repo"),
        },
    )
    .expect("local dest");
    assert!(matches!(
        run_unlocked_err_case(&local_dest, Ok(None), None),
        KesticServiceErr::InvalidInput(_)
    ));
    assert!(matches!(
        run_unlocked_err_case(&local_dest, Ok(None), Some("rename")),
        KesticServiceErr::Conflict(_)
    ));
    assert!(matches!(
        run_unlocked_err_case(&local_dest, Ok(None), Some("remove")),
        KesticServiceErr::NotFound(_)
    ));
}
