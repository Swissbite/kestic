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

fn core_with_local_dest() -> (
    tempfile::TempDir,
    Arc<Mutex<DaemonCore>>,
    Destination,
    String,
) {
    use kestic_core::secrets::InMemorySecretStore;

    let dir = tempfile::tempdir().expect("tempdir");
    let repo_dir = dir.path().join("repo");
    std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        secret_store: Some(Arc::new(InMemorySecretStore::new())),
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
        assert_eq!(guard.claims.verify_in_flight, 1);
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
    assert_eq!(guard.claims.verify_in_flight, 0);
    assert!(!guard.claims.has_any_active_work());
    assert!(!guard.claims.has_in_flight_runs_or_claims());
}

/// AC-M3-11-2: `DestinationVerifyGuard` decrements `verify_in_flight` exactly once across
/// `release_locked` + `Drop` and unwinds cleanly on panic while another verify guard is held.
#[test]
fn ac_m3_11_2_verify_guard_single_decrement_and_panic_unwind() {
    let (_dir, shared, _dest, _rev) = core_with_local_dest();

    let (mut g1, g2) = {
        let mut guard = shared.lock_unpoisoned();
        let g1 = DestinationVerifyGuard::acquire(&mut guard, &shared);
        let g2 = DestinationVerifyGuard::acquire(&mut guard, &shared);
        assert_eq!(guard.claims.verify_in_flight, 2);
        assert!(guard.claims.has_any_active_work());
        assert!(guard.claims.has_in_flight_runs_or_claims());
        (g1, g2)
    };

    {
        let mut guard = shared.lock_unpoisoned();
        g1.release_locked(&mut guard);
        assert_eq!(guard.claims.verify_in_flight, 1);
    }
    drop(g1);
    {
        let guard = shared.lock_unpoisoned();
        assert_eq!(guard.claims.verify_in_flight, 1);
        assert!(guard.claims.has_any_active_work());
        assert!(guard.claims.has_in_flight_runs_or_claims());
    }

    let panic_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _g3 = {
            let mut guard = shared.lock_unpoisoned();
            let g3 = DestinationVerifyGuard::acquire(&mut guard, &shared);
            assert_eq!(guard.claims.verify_in_flight, 2);
            g3
        };
        panic!("simulated unwind");
    }));
    assert!(panic_res.is_err());

    {
        let guard = shared.lock_unpoisoned();
        assert_eq!(guard.claims.verify_in_flight, 1);
        assert!(guard.claims.has_any_active_work());
        assert!(guard.claims.has_in_flight_runs_or_claims());
        assert!(guard.claims.exclusive_claiming_destinations.is_empty());
    }

    drop(g2);
    let guard = shared.lock_unpoisoned();
    assert_eq!(guard.claims.verify_in_flight, 0);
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
        assert_eq!(guard.claims.verify_in_flight, 1);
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
        assert_eq!(guard.claims.verify_in_flight, 0);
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
        assert_eq!(guard.claims.verify_in_flight, 0);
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
