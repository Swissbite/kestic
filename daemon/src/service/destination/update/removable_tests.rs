// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::tests::core_with_local_dest;
use super::*;

fn assert_clears_preexisting_uuid_mismatch(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &Destination,
    new_meta: &crate::removable_drives::DetectedRemovableMetadata,
) -> String {
    use crate::dbus_api::DestinationAvailabilityDto;
    use time::macros::datetime;

    let reminded_at = datetime!(2026-12-20 08:00 UTC);
    let seq_before = {
        let mut guard = shared.lock_unpoisoned();
        let mut next = guard.config.clone();
        next.destinations[0] = dest.clone();
        guard.persist_config(next).expect("persist config");
        guard
            .probes
            .removable_connected
            .insert(dest.id.clone(), false);
        guard.probes.dest_uuid_mismatch.insert(dest.id.clone());
        guard.probes.record_dest_availability(
            dest.id.clone(),
            DestinationAvailabilityDto {
                destination_id: dest.id.as_str().to_string(),
                reachable: false,
                detail: Some("different drive mounted at /media/USB".to_string()),
                checked_at_unix: 10,
            },
        );
        let mut ds = guard.load_destination_maintenance_state(&dest.id);
        ds.last_unplugged_reminded_at = Some(reminded_at);
        guard
            .store_destination_maintenance_state(&dest.id, &ds)
            .expect("store maint state");
        guard.probes.dest_availability_seq(&dest.id)
    };
    let rev = revision_of(dest);
    let prepared = prepare_destination_update(
        shared,
        dest,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        true,
        &rev,
    )
    .expect("prepare update");
    let pre_check = prepared.pre_check_removable.clone();

    let rev_after = {
        let mut guard = shared.lock_unpoisoned();
        let r = save_update(
            &mut guard,
            dest,
            dest.clone(),
            Accepted {
                credentials: BackendCredentials::none(),
                credentials_entered: false,
                repository_id: None,
                new_repository: false,
            },
            &rev,
            Some(new_meta.clone()),
            &pre_check,
        )
        .expect("save update");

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
        let ds_after = guard.load_destination_maintenance_state(&dest.id);
        assert_eq!(
            ds_after.last_unplugged_reminded_at, None,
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
    use crate::dbus_api::DestinationAvailabilityDto;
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
        .expect("saved dest");
    let prepared_2 = prepare_destination_update(
        &shared,
        &saved_1,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        true,
        &rev_after_1,
    )
    .expect("prepare 2");
    let pre_check_2 = prepared_2.pre_check_removable.clone();
    let rev_after_2 = {
        let mut guard = shared.lock_unpoisoned();
        guard
            .probes
            .removable_connected
            .insert(dest.id.clone(), false);
        let r = save_update(
            &mut guard,
            &saved_1,
            saved_1.clone(),
            Accepted {
                credentials: BackendCredentials::none(),
                credentials_entered: false,
                repository_id: None,
                new_repository: false,
            },
            &rev_after_1,
            Some(new_meta.clone()),
            &pre_check_2,
        )
        .expect("save 2");
        assert_eq!(
            guard.probes.removable_connected.get(&dest.id),
            Some(&false),
            "genuine mid-check disconnect must not be overwritten"
        );
        r
    };
    drop(prepared_2);

    // (3) Mid-check wrong-drive swap (was_connected = true -> dest_uuid_mismatch + false + seq++)
    // preserves mismatch and disconnected state.
    {
        let mut guard = shared.lock_unpoisoned();
        guard
            .probes
            .removable_connected
            .insert(dest.id.clone(), true);
        guard.probes.dest_uuid_mismatch.remove(&dest.id);
    }
    let prepared_3 = prepare_destination_update(
        &shared,
        &saved_1,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        true,
        &rev_after_2,
    )
    .expect("prepare 3");
    let pre_check_3 = prepared_3.pre_check_removable.clone();
    let rev_after_3 = {
        let mut guard = shared.lock_unpoisoned();
        guard
            .probes
            .removable_connected
            .insert(dest.id.clone(), false);
        guard.probes.dest_uuid_mismatch.insert(dest.id.clone());
        guard.probes.record_dest_availability(
            dest.id.clone(),
            DestinationAvailabilityDto {
                destination_id: dest.id.as_str().to_string(),
                reachable: false,
                detail: Some("different drive mounted at /media/USB".to_string()),
                checked_at_unix: 20,
            },
        );
        let r = save_update(
            &mut guard,
            &saved_1,
            saved_1.clone(),
            Accepted {
                credentials: BackendCredentials::none(),
                credentials_entered: false,
                repository_id: None,
                new_repository: false,
            },
            &rev_after_2,
            Some(new_meta.clone()),
            &pre_check_3,
        )
        .expect("save 3");
        assert!(
            guard.probes.dest_uuid_mismatch.contains(&dest.id),
            "mid-check wrong-drive swap must preserve dest_uuid_mismatch"
        );
        assert_eq!(
            guard.probes.removable_connected.get(&dest.id),
            Some(&false),
            "mid-check wrong-drive swap must preserve removable_connected == false"
        );
        let avail = guard
            .probes
            .dest_availability
            .get(&dest.id)
            .expect("mismatch availability");
        assert!(!avail.reachable);
        assert!(avail.detail.is_some());
        r
    };
    drop(prepared_3);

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
    // replugged previously-disconnected drive saved before monitor probe becomes connected.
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
    use crate::dbus_api::DestinationAvailabilityDto;
    use crate::removable_drives::LocalDestinationProbe;
    use crate::service::removable::apply_single_removable_probe;

    let mismatch_detail = "different drive mounted at /media/USB (found UUID uuid-new-drive)";
    {
        let mut guard = shared.lock_unpoisoned();
        guard
            .probes
            .removable_connected
            .insert(saved.id.clone(), false);
        guard.probes.dest_uuid_mismatch.insert(saved.id.clone());
        guard
            .probes
            .dest_uuid_mismatch_found
            .insert(saved.id.clone(), "uuid-new-drive".to_string());
        guard.probes.record_dest_availability(
            saved.id.clone(),
            DestinationAvailabilityDto {
                destination_id: saved.id.as_str().to_string(),
                reachable: false,
                detail: Some(mismatch_detail.to_string()),
                checked_at_unix: 60,
            },
        );
    }
    let prepared_a = prepare_destination_update(
        shared,
        saved,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        true,
        rev,
    )
    .expect("prepare 7a");
    let pre_7a = prepared_a.pre_check_removable.clone();
    let rev_7b = {
        let mut guard = shared.lock_unpoisoned();
        let now = guard.clock.now_utc();
        let same_wrong_probe = LocalDestinationProbe {
            availability: DestinationAvailabilityDto {
                destination_id: saved.id.as_str().to_string(),
                reachable: false,
                detail: Some(mismatch_detail.to_string()),
                checked_at_unix: 61,
            },
            is_removable: true,
            connected: false,
            uuid_mismatch: Some(("uuid-new-drive".to_string(), "NewUSB".to_string())),
            shifted_path: None,
            refreshed_label: None,
        };
        let _ = apply_single_removable_probe(&mut guard, &saved.id, same_wrong_probe, now, true);
        let r = save_update(
            &mut guard,
            saved,
            saved.clone(),
            Accepted {
                credentials: BackendCredentials::none(),
                credentials_entered: false,
                repository_id: None,
                new_repository: false,
            },
            rev,
            Some(new_meta.clone()),
            &pre_7a,
        )
        .expect("save 7a");
        assert!(!guard.probes.dest_uuid_mismatch.contains(&saved.id));
        assert!(
            !guard
                .probes
                .dest_uuid_mismatch_found
                .contains_key(&saved.id)
        );
        assert_eq!(guard.probes.removable_connected.get(&saved.id), Some(&true));
        assert!(guard.probes.dest_availability[&saved.id].reachable);
        r
    };
    drop(prepared_a);

    // Mid-check uuid-b -> uuid-c -> uuid-b swap when saving uuid-c keeps uuid-b mismatched.
    assert_uuid_b_c_b_swap_and_replugged_save(shared, saved, &rev_7b, new_meta);
}

fn assert_uuid_b_c_b_swap_and_replugged_save(
    shared: &Arc<Mutex<DaemonCore>>,
    saved: &Destination,
    rev_7b: &str,
    new_meta: &crate::removable_drives::DetectedRemovableMetadata,
) {
    use crate::dbus_api::DestinationAvailabilityDto;
    use crate::removable_drives::LocalDestinationProbe;
    use crate::service::removable::apply_single_removable_probe;

    let mut uuid_c_meta = new_meta.clone();
    uuid_c_meta.fs_uuid = Some("uuid-c".to_string());
    let detail_b = "different drive mounted at /media/USB (found UUID uuid-b)";
    {
        let mut guard = shared.lock_unpoisoned();
        guard
            .probes
            .removable_connected
            .insert(saved.id.clone(), false);
        guard.probes.dest_uuid_mismatch.insert(saved.id.clone());
        guard
            .probes
            .dest_uuid_mismatch_found
            .insert(saved.id.clone(), "uuid-b".to_string());
        guard.probes.record_dest_availability(
            saved.id.clone(),
            DestinationAvailabilityDto {
                destination_id: saved.id.as_str().to_string(),
                reachable: false,
                detail: Some(detail_b.to_string()),
                checked_at_unix: 62,
            },
        );
    }
    let prepared_ab = prepare_destination_update(
        shared,
        saved,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        true,
        rev_7b,
    )
    .expect("prepare 7ab");
    let pre_7ab = prepared_ab.pre_check_removable.clone();
    let rev_7c = {
        let mut guard = shared.lock_unpoisoned();
        let now = guard.clock.now_utc();
        let probe_c = LocalDestinationProbe {
            availability: DestinationAvailabilityDto {
                destination_id: saved.id.as_str().to_string(),
                reachable: false,
                detail: Some("different drive mounted at /media/USB (found UUID uuid-c)".into()),
                checked_at_unix: 63,
            },
            is_removable: true,
            connected: false,
            uuid_mismatch: Some(("uuid-c".to_string(), "DriveC".to_string())),
            shifted_path: None,
            refreshed_label: None,
        };
        let probe_b = LocalDestinationProbe {
            availability: DestinationAvailabilityDto {
                destination_id: saved.id.as_str().to_string(),
                reachable: false,
                detail: Some(detail_b.to_string()),
                checked_at_unix: 64,
            },
            is_removable: true,
            connected: false,
            uuid_mismatch: Some(("uuid-b".to_string(), "DriveB".to_string())),
            shifted_path: None,
            refreshed_label: None,
        };
        let _ = apply_single_removable_probe(&mut guard, &saved.id, probe_c, now, false);
        let _ = apply_single_removable_probe(&mut guard, &saved.id, probe_b, now, false);
        let rev_7c = save_update(
            &mut guard,
            saved,
            saved.clone(),
            Accepted {
                credentials: BackendCredentials::none(),
                credentials_entered: false,
                repository_id: None,
                new_repository: false,
            },
            rev_7b,
            Some(uuid_c_meta),
            &pre_7ab,
        )
        .expect("save 7ab");
        assert!(guard.probes.dest_uuid_mismatch.contains(&saved.id));
        assert_eq!(
            guard.probes.removable_connected.get(&saved.id),
            Some(&false)
        );
        assert!(!guard.probes.dest_availability[&saved.id].reachable);
        rev_7c
    };
    drop(prepared_ab);

    // Replugged previously-disconnected drive saved before monitor probe runs.
    let rev_after_replug = assert_replugged_save(shared, saved, &rev_7c, new_meta);
    // Concurrent probe recording UuidMismatch for the newly-saved UUID from a non-mismatch
    // pre-check state (None, Some(false), Some(true)) is resolved on save.
    assert_concurrent_mismatch_for_new_uuid_from_non_mismatch(
        shared,
        saved,
        &rev_after_replug,
        new_meta,
    );
}

fn assert_replugged_save(
    shared: &Arc<Mutex<DaemonCore>>,
    saved: &Destination,
    rev_7b: &str,
    new_meta: &crate::removable_drives::DetectedRemovableMetadata,
) -> String {
    use crate::dbus_api::DestinationAvailabilityDto;
    use time::macros::datetime;

    let reminded_at = datetime!(2026-12-20 09:00 UTC);
    {
        let mut guard = shared.lock_unpoisoned();
        guard
            .probes
            .removable_connected
            .insert(saved.id.clone(), false);
        guard.probes.dest_uuid_mismatch.remove(&saved.id);
        guard.probes.dest_uuid_mismatch_found.remove(&saved.id);
        guard.probes.record_dest_availability(
            saved.id.clone(),
            DestinationAvailabilityDto {
                destination_id: saved.id.as_str().to_string(),
                reachable: false,
                detail: Some("removable drive not connected".to_string()),
                checked_at_unix: 65,
            },
        );
        let mut ds = guard.load_destination_maintenance_state(&saved.id);
        ds.last_unplugged_reminded_at = Some(reminded_at);
        guard
            .store_destination_maintenance_state(&saved.id, &ds)
            .expect("store maint 7b");
    }
    let prepared_b = prepare_destination_update(
        shared,
        saved,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        true,
        rev_7b,
    )
    .expect("prepare 7b");
    let pre_7b = prepared_b.pre_check_removable.clone();
    let rev_out = {
        let mut guard = shared.lock_unpoisoned();
        let r = save_update(
            &mut guard,
            saved,
            saved.clone(),
            Accepted {
                credentials: BackendCredentials::none(),
                credentials_entered: false,
                repository_id: None,
                new_repository: false,
            },
            rev_7b,
            Some(new_meta.clone()),
            &pre_7b,
        )
        .expect("save 7b");
        assert_eq!(guard.probes.removable_connected.get(&saved.id), Some(&true));
        assert!(guard.probes.dest_availability[&saved.id].reachable);
        assert_eq!(
            guard
                .load_destination_maintenance_state(&saved.id)
                .last_unplugged_reminded_at,
            None
        );
        r
    };
    drop(prepared_b);
    rev_out
}

fn assert_concurrent_mismatch_for_new_uuid_from_non_mismatch(
    shared: &Arc<Mutex<DaemonCore>>,
    saved: &Destination,
    initial_rev: &str,
    new_meta: &crate::removable_drives::DetectedRemovableMetadata,
) {
    use crate::dbus_api::DestinationAvailabilityDto;
    use crate::removable_drives::LocalDestinationProbe;
    use crate::service::removable::apply_single_removable_probe;

    let mut rev = initial_rev.to_string();
    for initial in [None, Some(false), Some(true)] {
        {
            let mut guard = shared.lock_unpoisoned();
            guard.probes.dest_uuid_mismatch.remove(&saved.id);
            guard.probes.dest_uuid_mismatch_found.remove(&saved.id);
            match initial {
                Some(v) => {
                    guard.probes.removable_connected.insert(saved.id.clone(), v);
                }
                None => {
                    guard.probes.removable_connected.remove(&saved.id);
                }
            }
        }
        let prepared = prepare_destination_update(
            shared,
            saved,
            &BackendCredentials::none(),
            DestinationSetupMode::ConnectExisting,
            true,
            &rev,
        )
        .expect("prepare concurrent mismatch");
        let pre = prepared.pre_check_removable.clone();
        rev = {
            let mut guard = shared.lock_unpoisoned();
            let now = guard.clock.now_utc();
            let probe = LocalDestinationProbe {
                availability: DestinationAvailabilityDto {
                    destination_id: saved.id.as_str().to_string(),
                    reachable: false,
                    detail: Some("different drive NewUSB mounted".to_string()),
                    checked_at_unix: 70,
                },
                is_removable: true,
                connected: false,
                uuid_mismatch: Some(("uuid-new-drive".to_string(), "NewUSB".to_string())),
                shifted_path: None,
                refreshed_label: None,
            };
            let _ = apply_single_removable_probe(&mut guard, &saved.id, probe, now, false);
            let r = save_update(
                &mut guard,
                saved,
                saved.clone(),
                Accepted {
                    credentials: BackendCredentials::none(),
                    credentials_entered: false,
                    repository_id: None,
                    new_repository: false,
                },
                &rev,
                Some(new_meta.clone()),
                &pre,
            )
            .expect("save concurrent mismatch");
            assert!(!guard.probes.dest_uuid_mismatch.contains(&saved.id));
            assert!(
                !guard
                    .probes
                    .dest_uuid_mismatch_found
                    .contains_key(&saved.id)
            );
            assert_eq!(guard.probes.removable_connected.get(&saved.id), Some(&true));
            assert!(guard.probes.dest_availability[&saved.id].reachable);
            r
        };
        drop(prepared);
    }
}

fn assert_midcheck_unplug_after_uuid_mismatch(
    shared: &Arc<Mutex<DaemonCore>>,
    saved: &Destination,
    rev: &str,
    new_meta: &crate::removable_drives::DetectedRemovableMetadata,
) {
    use crate::dbus_api::DestinationAvailabilityDto;
    use crate::removable_drives::LocalDestinationProbe;
    use crate::service::removable::apply_single_removable_probe;

    {
        let mut guard = shared.lock_unpoisoned();
        guard
            .probes
            .removable_connected
            .insert(saved.id.clone(), false);
        guard.probes.dest_uuid_mismatch.insert(saved.id.clone());
    }
    let prepared = prepare_destination_update(
        shared,
        saved,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        true,
        rev,
    )
    .expect("prepare 4");
    let pre_check = prepared.pre_check_removable.clone();
    {
        let mut guard = shared.lock_unpoisoned();
        let now = guard.clock.now_utc();
        let unplugged_probe = LocalDestinationProbe {
            availability: DestinationAvailabilityDto {
                destination_id: saved.id.as_str().to_string(),
                reachable: false,
                detail: None,
                checked_at_unix: now.unix_timestamp(),
            },
            is_removable: true,
            connected: false,
            uuid_mismatch: None,
            shifted_path: None,
            refreshed_label: None,
        };
        let _ = apply_single_removable_probe(&mut guard, &saved.id, unplugged_probe, now, false);
        save_update(
            &mut guard,
            saved,
            saved.clone(),
            Accepted {
                credentials: BackendCredentials::none(),
                credentials_entered: false,
                repository_id: None,
                new_repository: false,
            },
            rev,
            Some(new_meta.clone()),
            &pre_check,
        )
        .expect("save 4");
        assert_eq!(
            guard.probes.removable_connected.get(&saved.id),
            Some(&false),
            "non-arming mid-check unplug after pre-existing UuidMismatch must preserve removable_connected == false"
        );
    }
    drop(prepared);
}

fn assert_midcheck_wrong_drive_swap_after_uuid_mismatch(
    shared: &Arc<Mutex<DaemonCore>>,
    saved: &Destination,
    rev: &str,
    new_meta: &crate::removable_drives::DetectedRemovableMetadata,
) {
    use crate::dbus_api::DestinationAvailabilityDto;
    use crate::removable_drives::LocalDestinationProbe;
    use crate::service::removable::apply_single_removable_probe;

    {
        let mut guard = shared.lock_unpoisoned();
        guard
            .probes
            .removable_connected
            .insert(saved.id.clone(), false);
        guard.probes.dest_uuid_mismatch.insert(saved.id.clone());
        guard.probes.record_dest_availability(
            saved.id.clone(),
            DestinationAvailabilityDto {
                destination_id: saved.id.as_str().to_string(),
                reachable: false,
                detail: Some("different drive uuid-b mounted".to_string()),
                checked_at_unix: 35,
            },
        );
    }
    let prepared = prepare_destination_update(
        shared,
        saved,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        true,
        rev,
    )
    .expect("prepare 5");
    let pre_check_5 = prepared.pre_check_removable.clone();
    {
        let mut guard = shared.lock_unpoisoned();
        let now = guard.clock.now_utc();
        let uuid_c_probe = LocalDestinationProbe {
            availability: DestinationAvailabilityDto {
                destination_id: saved.id.as_str().to_string(),
                reachable: false,
                detail: Some("different drive uuid-c mounted".to_string()),
                checked_at_unix: 40,
            },
            is_removable: true,
            connected: false,
            uuid_mismatch: Some(("uuid-c".to_string(), "WrongC".to_string())),
            shifted_path: None,
            refreshed_label: None,
        };
        let _ = apply_single_removable_probe(&mut guard, &saved.id, uuid_c_probe, now, false);
        save_update(
            &mut guard,
            saved,
            saved.clone(),
            Accepted {
                credentials: BackendCredentials::none(),
                credentials_entered: false,
                repository_id: None,
                new_repository: false,
            },
            rev,
            Some(new_meta.clone()),
            &pre_check_5,
        )
        .expect("save 5");
        assert!(
            guard.probes.dest_uuid_mismatch.contains(&saved.id),
            "mid-check swap to third wrong drive must preserve dest_uuid_mismatch"
        );
        assert_eq!(
            guard.probes.removable_connected.get(&saved.id),
            Some(&false),
            "mid-check swap to third wrong drive must preserve removable_connected == false"
        );
        assert!(
            !guard.probes.dest_availability[&saved.id].reachable,
            "mid-check swap to third wrong drive must preserve unreachable availability"
        );
    }
    drop(prepared);
}

fn assert_midcheck_unplug_from_none_or_false(
    shared: &Arc<Mutex<DaemonCore>>,
    saved: &Destination,
    rev: &str,
    new_meta: &crate::removable_drives::DetectedRemovableMetadata,
) {
    use crate::dbus_api::DestinationAvailabilityDto;
    use crate::removable_drives::LocalDestinationProbe;
    use crate::service::removable::apply_single_removable_probe;

    for initial in [None, Some(false)] {
        {
            let mut guard = shared.lock_unpoisoned();
            guard.probes.dest_uuid_mismatch.remove(&saved.id);
            match initial {
                Some(v) => {
                    guard.probes.removable_connected.insert(saved.id.clone(), v);
                }
                None => {
                    guard.probes.removable_connected.remove(&saved.id);
                }
            }
        }
        let prepared = prepare_destination_update(
            shared,
            saved,
            &BackendCredentials::none(),
            DestinationSetupMode::ConnectExisting,
            true,
            rev,
        )
        .expect("prepare 6");
        let pre_check_6 = prepared.pre_check_removable.clone();
        {
            let mut guard = shared.lock_unpoisoned();
            let now = guard.clock.now_utc();
            let unplug_probe = LocalDestinationProbe {
                availability: DestinationAvailabilityDto {
                    destination_id: saved.id.as_str().to_string(),
                    reachable: false,
                    detail: None,
                    checked_at_unix: 50,
                },
                is_removable: true,
                connected: false,
                uuid_mismatch: None,
                shifted_path: None,
                refreshed_label: None,
            };
            let _ = apply_single_removable_probe(&mut guard, &saved.id, unplug_probe, now, false);
            save_update(
                &mut guard,
                saved,
                saved.clone(),
                Accepted {
                    credentials: BackendCredentials::none(),
                    credentials_entered: false,
                    repository_id: None,
                    new_repository: false,
                },
                rev,
                Some(new_meta.clone()),
                &pre_check_6,
            )
            .expect("save 6");
            assert_eq!(
                guard.probes.removable_connected.get(&saved.id),
                Some(&false),
                "non-arming mid-check unplug from {initial:?} must preserve removable_connected == false"
            );
            assert!(
                !guard.probes.dest_availability[&saved.id].reachable,
                "non-arming mid-check unplug from {initial:?} must preserve unreachable availability"
            );
        }
        drop(prepared);

        // Also verify non-arming mid-check UuidMismatch from {initial:?} is preserved.
        {
            let mut guard = shared.lock_unpoisoned();
            guard.probes.dest_uuid_mismatch.remove(&saved.id);
            match initial {
                Some(v) => {
                    guard.probes.removable_connected.insert(saved.id.clone(), v);
                }
                None => {
                    guard.probes.removable_connected.remove(&saved.id);
                }
            }
        }
        let prepared_mm = prepare_destination_update(
            shared,
            saved,
            &BackendCredentials::none(),
            DestinationSetupMode::ConnectExisting,
            true,
            rev,
        )
        .expect("prepare 6b");
        let pre_check_6b = prepared_mm.pre_check_removable.clone();
        {
            let mut guard = shared.lock_unpoisoned();
            let now = guard.clock.now_utc();
            let mismatch_probe = LocalDestinationProbe {
                availability: DestinationAvailabilityDto {
                    destination_id: saved.id.as_str().to_string(),
                    reachable: false,
                    detail: Some("different drive Wrong mounted".to_string()),
                    checked_at_unix: 55,
                },
                is_removable: true,
                connected: false,
                uuid_mismatch: Some(("uuid-wrong".to_string(), "Wrong".to_string())),
                shifted_path: None,
                refreshed_label: None,
            };
            let _ = apply_single_removable_probe(&mut guard, &saved.id, mismatch_probe, now, false);
            save_update(
                &mut guard,
                saved,
                saved.clone(),
                Accepted {
                    credentials: BackendCredentials::none(),
                    credentials_entered: false,
                    repository_id: None,
                    new_repository: false,
                },
                rev,
                Some(new_meta.clone()),
                &pre_check_6b,
            )
            .expect("save 6b");
            assert!(
                guard.probes.dest_uuid_mismatch.contains(&saved.id),
                "non-arming mid-check UuidMismatch from {initial:?} must preserve dest_uuid_mismatch"
            );
            assert_eq!(
                guard.probes.removable_connected.get(&saved.id),
                Some(&false),
                "non-arming mid-check UuidMismatch from {initial:?} must preserve removable_connected == false"
            );
            assert!(
                !guard.probes.dest_availability[&saved.id].reachable,
                "non-arming mid-check UuidMismatch from {initial:?} must preserve unreachable availability"
            );
        }
        drop(prepared_mm);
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

    // (1) Pre-check was_connected = Some(false), mid-check mount sets now = Some(true):
    // connected_meanwhile is true, so stale non-removable pre-check metadata is ignored.
    let prepared_1 = prepare_destination_update(
        &shared,
        &dest,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        true,
        &rev,
    )
    .expect("prepare 1");
    let pre_1 = prepared_1.pre_check_removable.clone();
    let rev_2 = {
        let mut guard = shared.lock_unpoisoned();
        guard
            .probes
            .removable_connected
            .insert(dest.id.clone(), true);
        let mut renamed = dest.clone();
        renamed.name = "Vault Mounted".to_string();
        let r = save_update(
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
            Some(DetectedRemovableMetadata::default()),
            &pre_1,
        )
        .expect("save 1");
        let saved = guard.config.destination(&dest.id).expect("saved dest");
        assert!(
            saved.is_removable,
            "mid-check mount must preserve is_removable against stale non-removable metadata"
        );
        assert_eq!(
            guard.probes.removable_connected.get(&dest.id),
            Some(&true),
            "mid-check mount must preserve removable_connected == true"
        );
        r
    };
    drop(prepared_1);

    // (2) Pre-check was_connected = Some(true), now = Some(true): NOT connected_meanwhile,
    // so DetectedRemovableMetadata::default() clears removable metadata and removable_connected.
    let saved_1 = shared
        .lock_unpoisoned()
        .config
        .destination(&dest.id)
        .cloned()
        .expect("saved 1");
    let prepared_2 = prepare_destination_update(
        &shared,
        &saved_1,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        true,
        &rev_2,
    )
    .expect("prepare 2");
    let pre_2 = prepared_2.pre_check_removable.clone();
    let _rev_3 = {
        let mut guard = shared.lock_unpoisoned();
        let mut renamed2 = saved_1.clone();
        renamed2.name = "Vault NonRemovable".to_string();
        let r = save_update(
            &mut guard,
            &saved_1,
            renamed2,
            Accepted {
                credentials: BackendCredentials::none(),
                credentials_entered: false,
                repository_id: None,
                new_repository: false,
            },
            &rev_2,
            Some(DetectedRemovableMetadata::default()),
            &pre_2,
        )
        .expect("save 2");
        let saved = guard.config.destination(&dest.id).expect("saved 2");
        assert!(
            !saved.is_removable,
            "already-connected destination detected as non-removable must clear is_removable"
        );
        assert!(
            !guard.probes.removable_connected.contains_key(&dest.id),
            "already-connected destination detected as non-removable must clear removable_connected"
        );
        r
    };
    drop(prepared_2);

    // (3) Pre-check was_connected = Some(true), unrelated reachable:false availability bump
    // does not trigger connected_meanwhile, so non-removable pre-check clears removable state.
    assert_unrelated_availability_bump_does_not_trigger_connected_meanwhile(&shared, &dest.id);
}

fn assert_unrelated_availability_bump_does_not_trigger_connected_meanwhile(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &DestinationId,
) {
    use crate::dbus_api::DestinationAvailabilityDto;
    use crate::removable_drives::DetectedRemovableMetadata;

    {
        let mut guard = shared.lock_unpoisoned();
        let mut next = guard.config.clone();
        next.destinations[0].is_removable = true;
        next.destinations[0].fs_uuid = Some("uuid-conn-meanwhile".to_string());
        guard.persist_config(next).expect("persist config 3");
        guard
            .probes
            .removable_connected
            .insert(dest_id.clone(), true);
    }
    let saved_3 = shared
        .lock_unpoisoned()
        .config
        .destination(dest_id)
        .cloned()
        .expect("saved 3");
    let rev_3 = revision_of(&saved_3);
    let prepared_3 = prepare_destination_update(
        shared,
        &saved_3,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
        true,
        &rev_3,
    )
    .expect("prepare 3");
    let pre_3 = prepared_3.pre_check_removable.clone();
    {
        let mut guard = shared.lock_unpoisoned();
        guard.probes.record_dest_availability(
            dest_id.clone(),
            DestinationAvailabilityDto {
                destination_id: dest_id.as_str().to_string(),
                reachable: false,
                detail: Some("transient error".to_string()),
                checked_at_unix: 60,
            },
        );
        let mut renamed3 = saved_3.clone();
        renamed3.name = "Vault UnrelatedBump".to_string();
        save_update(
            &mut guard,
            &saved_3,
            renamed3,
            Accepted {
                credentials: BackendCredentials::none(),
                credentials_entered: false,
                repository_id: None,
                new_repository: false,
            },
            &rev_3,
            Some(DetectedRemovableMetadata::default()),
            &pre_3,
        )
        .expect("save 3");
        let saved = guard.config.destination(dest_id).expect("saved 3 after");
        assert!(
            !saved.is_removable,
            "unrelated availability bump must not trigger connected_meanwhile"
        );
        assert!(
            !guard.probes.removable_connected.contains_key(dest_id),
            "unrelated availability bump must allow clearing removable_connected"
        );
    }
    drop(prepared_3);
}
