// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_core::model::DestinationKind;

/// AC-M6-02-10: the key of a flow is recorded only for the destination and repository it was
/// created on: not after the destination was removed or pointed at another repository.
#[test]
fn ac_m6_02_10_destination_changes_during_flow() {
    let original = Destination::new(
        "Repo",
        DestinationKind::Local {
            path: "/backups/a".into(),
        },
    )
    .expect("destination");
    let mut renamed = original.clone();
    renamed.name = "Renamed".to_owned();
    let mut moved = original.clone();
    moved.kind = DestinationKind::Local {
        path: "/backups/b".into(),
    };
    assert!(
        kit_still_applies(&original, Some(&renamed)),
        "renamed: same repository"
    );
    assert!(
        !kit_still_applies(&original, Some(&moved)),
        "another repository"
    );
    assert!(!kit_still_applies(&original, None), "removed");
}

/// AC-M7-386-6: dropping `KeyFlowMark` drains `ephemeral.queued_backups` even when a pending
/// restore is also waiting on the destination (no stranded queued backups).
#[test]
fn ac_m7_386_6_key_flow_mark_drop_drains_queued_backups_alongside_pending_restore() {
    use crate::service::state::DaemonRunConfig;
    use kestic_core::model::{BackupId, ResticProvider};
    use kestic_core::secrets::InMemorySecretStore;

    let dir = tempfile::tempdir().expect("tempdir");
    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        kestic_binary: Some(dir.path().join("kestic-missing")),
        secret_store: Some(Arc::new(InMemorySecretStore::new())),
        enable_system_monitors: false,
        enable_scheduler: false,
        ..Default::default()
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    core.window_active = true;
    core.config.restic_provider = ResticProvider::Custom {
        path: dir.path().join("restic-missing"),
    };
    let dest = Destination::new(
        "Repo",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    let shared = Arc::new(Mutex::new(core));
    let mark = {
        let mut guard = shared.lock_unpoisoned();
        let mark = KeyFlowMark::new(&mut guard, &shared, &dest.id);
        guard
            .ephemeral
            .enqueue_backup(BackupId::parse("aaaaaaaa").expect("bid"));
        guard.push_test_pending_restore(dest, &dir.path().join("restore-target"));
        mark
    };
    drop(mark);
    kestic_test_support::wait::wait_until_within(
        std::time::Duration::from_secs(5),
        "KeyFlowMark::drop drains both pending_restores and queued_backups",
        || {
            let guard = shared.lock_unpoisoned();
            guard.ephemeral.pending_restores.is_empty() && guard.ephemeral.queued_backups.is_empty()
        },
    );
}

/// AC-M9-478-1: `finish_test_recovery_kit_outcome` releases `KitTestMark` before building
/// `StatePublication` (so `busy == false` in the emitted state) and disarms the mark so
/// dropping it afterwards cannot clear a second concurrent `TestRecoveryKit`'s mark.
#[test]
fn ac_m9_478_1_finish_test_recovery_kit_publishes_not_busy_and_disarms_mark() {
    use kestic_core::clock::FakeClock;
    use kestic_core::keys::list::KeyId;
    use kestic_core::model::ResticProvider;
    use time::macros::datetime;

    let dir = tempfile::tempdir().expect("tempdir");
    let now = datetime!(2026-12-22 10:00:00 UTC);
    let cfg = super::super::state::DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        clock: Arc::new(FakeClock::new(now)),
        ..Default::default()
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    core.config.restic_provider = ResticProvider::Custom {
        path: dir.path().join("restic-missing"),
    };
    let mut dest = Destination::new(
        "Repo",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    let kit_id = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    dest.set_active_recovery_kit(
        ActiveRecoveryKit {
            key_id: KeyId::parse(kit_id).expect("key id"),
            created: Some("2026-12-01T00:00:00Z".to_owned()),
            owner: None,
        },
        None,
    );
    core.config.destinations.push(dest.clone());
    let shared = Arc::new(Mutex::new(core));

    let mut first_mark = {
        let mut guard = shared.lock_unpoisoned();
        KitTestMark::new(&mut guard, &shared, &dest.id)
    };
    let (_dto, pub_opt) = finish_test_recovery_kit_outcome(
        &shared,
        &dest,
        kit_id.to_owned(),
        TestKitOutcome::Matched {
            matched_key_id: KeyId::parse(kit_id).expect("key id"),
        },
        &mut first_mark,
    )
    .expect("finish matched");
    let pub_state = pub_opt.expect("StatePublication on matched");
    let dest_dto = pub_state
        .state_dto()
        .destinations
        .iter()
        .find(|d| d.destination.id == dest.id)
        .expect("dest in published state");
    assert!(
        !dest_dto.busy,
        "published StatePublication on Matched must report busy == false"
    );
    assert_eq!(
        dest_dto.recovery_kit_last_tested_at_unix,
        Some(now.unix_timestamp())
    );

    // Second concurrent test acquires a new mark; dropping the disarmed first mark keeps it.
    let second_mark = {
        let mut guard = shared.lock_unpoisoned();
        KitTestMark::new(&mut guard, &shared, &dest.id)
    };
    drop(first_mark);
    assert!(
        shared
            .lock_unpoisoned()
            .claims
            .kit_testing_destinations
            .contains(&dest.id),
        "dropping disarmed first mark must not wipe second mark"
    );
    drop(second_mark);
    assert!(
        !shared
            .lock_unpoisoned()
            .claims
            .kit_testing_destinations
            .contains(&dest.id),
        "dropping armed mark must clear kit_testing_destinations"
    );
}

/// AC-M9-478-2 (#771-0.2): `finish_test_recovery_kit_outcome` releases `KitTestMark` and
/// returns `Some(StatePublication)` with `busy == false` for `WrongPassword`, `OtherKey`,
/// `Error`, and `Matched` with `still_matches == false`.
#[test]
fn ac_m9_478_2_finish_test_recovery_kit_publishes_not_busy_on_non_matched_outcomes() {
    use kestic_core::clock::FakeClock;
    use kestic_core::keys::list::KeyId;
    use kestic_core::model::ResticProvider;
    use kestic_i18n::codes::ErrorKind;
    use time::macros::datetime;

    let dir = tempfile::tempdir().expect("tempdir");
    let now = datetime!(2026-12-22 10:00:00 UTC);
    let cfg = super::super::state::DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        clock: Arc::new(FakeClock::new(now)),
        ..Default::default()
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    core.config.restic_provider = ResticProvider::Custom {
        path: dir.path().join("restic-missing"),
    };
    let mut dest = Destination::new(
        "Repo",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    let kit_id = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let other_id = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
    dest.set_active_recovery_kit(
        ActiveRecoveryKit {
            key_id: KeyId::parse(kit_id).expect("key id"),
            created: Some("2026-12-01T00:00:00Z".to_owned()),
            owner: None,
        },
        None,
    );
    core.config.destinations.push(dest.clone());
    let shared = Arc::new(Mutex::new(core));

    let outcomes = [
        ("WrongPassword", TestKitOutcome::WrongPassword),
        (
            "OtherKey",
            TestKitOutcome::OtherKey {
                matched_key_id: KeyId::parse(other_id).expect("other id"),
            },
        ),
        (
            "Error",
            TestKitOutcome::Error {
                error_kind: ErrorKind::DestinationUnreachable,
                detail: "offline".to_owned(),
            },
        ),
    ];
    for (label, outcome) in outcomes {
        let mut mark = {
            let mut guard = shared.lock_unpoisoned();
            KitTestMark::new(&mut guard, &shared, &dest.id)
        };
        let (_dto, pub_opt) =
            finish_test_recovery_kit_outcome(&shared, &dest, kit_id.to_owned(), outcome, &mut mark)
                .expect("finish outcome");
        let pub_state = pub_opt.unwrap_or_else(|| {
            panic!("{label}: must return Some(StatePublication) so StatusChanged fires")
        });
        let dest_dto = pub_state
            .state_dto()
            .destinations
            .iter()
            .find(|d| d.destination.id == dest.id)
            .expect("dest in published state");
        assert!(
            !dest_dto.busy,
            "{label}: published StatePublication must report busy == false"
        );
        assert!(
            !mark.armed,
            "{label}: KitTestMark must be disarmed after release"
        );
    }

    // `still_matches == false`: destination moved before finish still publishes busy == false.
    let mut stale_dest = dest.clone();
    stale_dest.kind = DestinationKind::Local {
        path: dir.path().join("other-repo"),
    };
    let mut mark = {
        let mut guard = shared.lock_unpoisoned();
        KitTestMark::new(&mut guard, &shared, &dest.id)
    };
    let (dto, pub_opt) = finish_test_recovery_kit_outcome(
        &shared,
        &stale_dest,
        kit_id.to_owned(),
        TestKitOutcome::Matched {
            matched_key_id: KeyId::parse(kit_id).expect("kit id"),
        },
        &mut mark,
    )
    .expect("finish still_matches == false");
    assert_eq!(dto.tested_at_unix, None);
    let pub_state = pub_opt.expect("still_matches == false must return StatePublication");
    let dest_dto = pub_state
        .state_dto()
        .destinations
        .iter()
        .find(|d| d.destination.id == dest.id)
        .expect("dest in published state");
    assert!(
        !dest_dto.busy,
        "still_matches == false must publish busy == false"
    );
}
