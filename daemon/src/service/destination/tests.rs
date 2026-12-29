// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::dbus_api::DestinationAvailabilityDto;
use crate::monitors::MonitorBusConfig;
use crate::notifications::InMemoryNotificationSink;
use crate::removable_drives::{
    DetectedRemovableMetadata, FakeRemovableDriveProbe, LocalDestinationProbe,
};
use crate::service::destination::update::{
    Accepted, PreCheckRemovableState, PreparedUpdate, prepare_destination_update, save_update,
};
use crate::service::removable::apply_single_removable_probe;
use crate::service::state::DaemonRunConfig;
use kestic_core::keys::files::KeyFilesError;
use kestic_core::revision::revision_of;
use time::macros::datetime;

/// A connection test whose restic did not answer within the limit reports «the server does
/// not respond», the code the GUI shows with its action.
#[test]
fn restic_that_does_not_answer_is_reported_as_not_responding() {
    let offers = Mutex::new(HostKeyOffers::default());
    let result = destination_error_result(
        DestinationError::NotResponding("restic did not finish within 15 s".to_string()),
        &kestic_core::clock::SystemClock,
        &offers,
    );
    assert!(!result.ok, "the test failed");
    assert_eq!(result.error_kind, Some(ConnectionTestCode::NotResponding));
}

/// AC-M6-02-9: a connection test without a usable `$XDG_RUNTIME_DIR` fails with a defined
/// code and names the cause, instead of passing the password through `/tmp`.
#[test]
fn ac_m6_02_9_connection_test_without_runtime_dir_is_a_defined_error() {
    let offers = Mutex::new(HostKeyOffers::default());
    let result = destination_error_result(
        DestinationError::PasswordFile(KeyFilesError::RuntimeDirMissing),
        &kestic_core::clock::SystemClock,
        &offers,
    );
    assert!(!result.ok, "(a) the test failed");
    assert_eq!(
        result.error_kind,
        Some(ConnectionTestCode::CommandFailed),
        "(b) defined code"
    );
    assert!(
        result.detail.contains("XDG_RUNTIME_DIR"),
        "(c) the detail names the cause: {}",
        result.detail
    );
}

/// AC-M6-20-2 (a): a name from `ssh -G` that cannot stand in `known_hosts`, an unquotable
/// `HOME`/`XDG_DATA_HOME` path and an `ssh -G` timeout each get their own code instead of
/// `command_failed` or `not_responding`; a server that does not answer the key scan stays
/// `not_responding`.
#[test]
fn ac_m6_20_2_ssh_problems_have_own_codes() {
    let clock = kestic_core::clock::SystemClock;
    let offers = Mutex::new(HostKeyOffers::default());
    let result = |err: HostKeyError| {
        destination_error_result(DestinationError::HostKeyCheck(err), &clock, &offers)
    };

    let name = result(HostKeyError::UnusableName("nas*.lan".to_string()));
    assert_eq!(
        name.error_kind,
        Some(ConnectionTestCode::UnusableSshName),
        "(a) unusable name"
    );
    assert_eq!(name.detail, "nas*.lan", "(a) the name is the detail");

    let path = result(HostKeyError::Paths(KnownHostsPathError::Unquotable(
        "/home/o'brien/.ssh/known_hosts".to_string(),
    )));
    assert_eq!(
        path.error_kind,
        Some(ConnectionTestCode::UnquotablePath),
        "(a) unquotable path"
    );
    assert_eq!(
        path.detail, "/home/o'brien/.ssh/known_hosts",
        "(a) the path is the detail"
    );

    let control = result(HostKeyError::Paths(KnownHostsPathError::Unquotable(
        "/tmp/a\nb/.ssh/known_hosts".to_string(),
    )));
    assert_eq!(
        control.error_kind,
        Some(ConnectionTestCode::UnquotablePath),
        "(a) unquotable path with control char"
    );
    assert!(
        !control.detail.chars().any(char::is_control),
        "control characters in unquotable path must be escaped: {:?}",
        control.detail
    );
    assert_eq!(
        control.detail, "/tmp/a\\nb/.ssh/known_hosts",
        "control char escaped while path stays readable"
    );

    let timeout = result(HostKeyError::ConfigNoAnswer { secs: 10 });
    assert_eq!(
        timeout.error_kind,
        Some(ConnectionTestCode::SshConfigTimeout),
        "(a) ssh -G timeout"
    );

    let scan = result(HostKeyError::NoAnswer {
        program: "ssh-keyscan".to_string(),
        secs: 10,
    });
    assert_eq!(
        scan.error_kind,
        Some(ConnectionTestCode::NotResponding),
        "a key scan without answer stays not_responding"
    );
}

/// AC-M6-20-3 (a), (b): ssh's line that the server refused the SFTP subsystem gives
/// `sftp_unavailable`, not `destination_unreachable`; other unreachable servers keep theirs.
#[test]
fn ac_m6_20_3_refused_subsystem_has_its_own_code() {
    let clock = kestic_core::clock::SystemClock;
    let offers = Mutex::new(HostKeyOffers::default());
    let refused = destination_error_result(
        DestinationError::Unreachable(
            "subprocess ssh: subsystem request failed on channel 0".to_string(),
        ),
        &clock,
        &offers,
    );
    assert_eq!(
        refused.error_kind,
        Some(ConnectionTestCode::SftpUnavailable),
        "(a)"
    );
    assert_eq!(
        refused.detail, "subprocess ssh: subsystem request failed on channel 0",
        "(a) detail is ssh's line without an unreachable prefix"
    );
    let unreachable = destination_error_result(
        DestinationError::Unreachable("dial tcp: connection refused".to_string()),
        &clock,
        &offers,
    );
    assert_eq!(
        unreachable.error_kind,
        Some(ConnectionTestCode::DestinationUnreachable),
        "(b) only the refused subsystem changes the code"
    );
}

fn isolated_local_dest() -> (
    tempfile::TempDir,
    Arc<Mutex<DaemonCore>>,
    Destination,
    String,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo_dir = dir.path().join("repo");
    std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        secret_store: Some(Arc::new(InMemorySecretStore::new())),
        monitor_bus: MonitorBusConfig {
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

fn avail_dto(
    id: &DestinationId,
    reachable: bool,
    detail: Option<&str>,
    checked_at_unix: i64,
) -> DestinationAvailabilityDto {
    DestinationAvailabilityDto {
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
) -> LocalDestinationProbe {
    LocalDestinationProbe {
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
    probes: Vec<(LocalDestinationProbe, bool)>,
    new_meta: &DetectedRemovableMetadata,
) -> String {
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
    meta: DetectedRemovableMetadata,
    pre_check: &PreCheckRemovableState,
) -> String {
    save_verify_only_opt(guard, saved, updated, rev, Some(meta), pre_check)
}

fn save_verify_only_opt(
    guard: &mut DaemonCore,
    saved: &Destination,
    updated: Destination,
    rev: &str,
    meta: Option<DetectedRemovableMetadata>,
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
        meta,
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
    new_meta: &DetectedRemovableMetadata,
) -> String {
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
    let (_dir, shared, mut dest, _rev) = isolated_local_dest();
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
    new_meta: &DetectedRemovableMetadata,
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
    new_meta: &DetectedRemovableMetadata,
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
    new_meta: &DetectedRemovableMetadata,
) -> String {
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
    new_meta: &DetectedRemovableMetadata,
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
    new_meta: &DetectedRemovableMetadata,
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
    new_meta: &DetectedRemovableMetadata,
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
    new_meta: &DetectedRemovableMetadata,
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
    let (_dir, shared, mut dest, _rev) = isolated_local_dest();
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

/// AC-M9-706-1 (MF-1): converting a calm unplugged removable destination (no mismatch) to a
/// verified non-removable local or remote destination clears stale unreachable
/// `dest_availability` so `has_problem` stays `false`, while leaving cached availability intact
/// for an already-non-removable remote destination.
#[test]
fn save_update_clears_stale_unplugged_availability_when_becoming_non_removable() {
    let (_dir, shared, mut dest, _rev) = isolated_local_dest();
    dest.is_removable = true;
    dest.fs_uuid = Some("uuid-calm-unplugged".to_string());

    let seed_calm_unplugged = |guard: &mut DaemonCore, d: &Destination| {
        let mut next = guard.config.clone();
        next.destinations[0] = d.clone();
        guard.persist_config(next).expect("persist calm");
        guard.probes.dest_uuid_mismatch.remove(&d.id);
        guard.probes.dest_uuid_mismatch_found.remove(&d.id);
        guard.probes.removable_connected.insert(d.id.clone(), false);
        guard.probes.removable_reprobe_pending.insert(d.id.clone());
        guard.probes.record_dest_availability(
            d.id.clone(),
            avail_dto(&d.id, false, Some("removable drive not connected"), 100),
        );
        (revision_of(d), guard.probes.dest_availability_seq(&d.id))
    };

    // (a) Calm unplugged removable local -> verified non-removable local.
    let (rev_a, seq_a) = seed_calm_unplugged(&mut shared.lock_unpoisoned(), &dest);
    let rev_after_a = {
        let mut guard = shared.lock_unpoisoned();
        let probe_write_seq = guard.probes.dest_probe_write_seq(&dest.id);
        let r = save_verify_only(
            &mut guard,
            &dest,
            dest.clone(),
            &rev_a,
            DetectedRemovableMetadata::default(),
            &PreCheckRemovableState {
                was_connected: Some(false),
                probe_write_seq,
            },
        );
        let saved = guard.config.destination(&dest.id).expect("saved a");
        assert!(!saved.is_removable);
        assert!(!guard.probes.removable_connected.contains_key(&dest.id));
        assert!(!guard.probes.removable_reprobe_pending.contains(&dest.id));
        assert!(!guard.probes.dest_availability.contains_key(&dest.id));
        assert!(guard.probes.dest_availability_seq(&dest.id) > seq_a);
        let avail = guard.availability_for_destination(saved);
        assert!(avail.reachable);
        assert!(avail.detail.is_none());
        let publication = guard.state_publication();
        let summary = publication
            .state_dto()
            .destinations
            .iter()
            .find(|d| d.destination.id == dest.id)
            .expect("summary a");
        assert!(!summary.has_problem);
        r
    };
    let _ = rev_after_a;

    // (b) Calm unplugged removable local -> verified remote REST destination.
    let (rev_b, seq_b) = seed_calm_unplugged(&mut shared.lock_unpoisoned(), &dest);
    let mut remote = dest.clone();
    remote.kind = DestinationKind::Rest {
        url: "https://backup.example.com/repo".to_string(),
        username: None,
    };
    let rev_after_b = {
        let mut guard = shared.lock_unpoisoned();
        let probe_write_seq = guard.probes.dest_probe_write_seq(&dest.id);
        let r = save_verify_only(
            &mut guard,
            &dest,
            remote.clone(),
            &rev_b,
            DetectedRemovableMetadata::default(),
            &PreCheckRemovableState {
                was_connected: Some(false),
                probe_write_seq,
            },
        );
        assert!(!guard.probes.removable_connected.contains_key(&dest.id));
        assert!(!guard.probes.removable_reprobe_pending.contains(&dest.id));
        assert!(!guard.probes.dest_availability.contains_key(&dest.id));
        assert!(guard.probes.dest_availability_seq(&dest.id) > seq_b);
        let publication = guard.state_publication();
        let summary = publication
            .state_dto()
            .destinations
            .iter()
            .find(|d| d.destination.id == dest.id)
            .expect("summary b");
        assert!(!summary.has_problem);
        r
    };

    // (c) Already-non-removable remote destination keeps cached dest_availability.
    let mut renamed_remote = remote.clone();
    renamed_remote.name = "Remote Renamed".to_string();
    let mut guard = shared.lock_unpoisoned();
    guard.probes.record_dest_availability(
        dest.id.clone(),
        avail_dto(&dest.id, false, Some("timeout"), 123),
    );
    save_verify_only(
        &mut guard,
        &remote,
        renamed_remote,
        &rev_after_b,
        DetectedRemovableMetadata::default(),
        &PreCheckRemovableState::default(),
    );
    let cached = guard
        .probes
        .dest_availability
        .get(&dest.id)
        .expect("cached remote availability");
    assert_eq!(cached.checked_at_unix, 123);
    assert!(!cached.reachable);
    assert_eq!(cached.detail.as_deref(), Some("timeout"));
}

/// #836 Minor note: `apply_removable_probe_results` never records `removable_connected` for
/// non-removable local destinations (and removes stale entries), so verified non-removable local
/// saves preserve cached `dest_availability`.
#[test]
fn apply_probe_results_does_not_mark_non_removable_local_in_removable_connected() {
    use crate::service::removable::apply_removable_probe_results;

    let (_dir, shared, dest, rev) = isolated_local_dest();
    let now = datetime!(2026-12-28 11:00:00 UTC);
    let mut guard = shared.lock_unpoisoned();

    // Seed a stale removable_connected entry to verify !is_removable cleans it up.
    guard
        .probes
        .removable_connected
        .insert(dest.id.clone(), true);
    let non_rem_probe = LocalDestinationProbe {
        availability: avail_dto(&dest.id, true, None, now.unix_timestamp()),
        is_removable: false,
        connected: true,
        uuid_mismatch: None,
        shifted_path: None,
        refreshed_label: None,
    };
    let _ = apply_removable_probe_results(
        &mut guard,
        vec![(dest.id.clone(), non_rem_probe)],
        now,
        true,
    );
    assert!(
        !guard.probes.removable_connected.contains_key(&dest.id),
        "non-removable local probe must not leave an entry in removable_connected"
    );

    // Seed sentinel cached availability and verify a non-removable local save preserves it.
    guard.probes.record_dest_availability(
        dest.id.clone(),
        avail_dto(&dest.id, false, Some("sentinel"), 456),
    );
    let mut renamed = dest.clone();
    renamed.name = "LocalVault Renamed".to_string();
    save_verify_only(
        &mut guard,
        &dest,
        renamed,
        &rev,
        DetectedRemovableMetadata::default(),
        &PreCheckRemovableState::default(),
    );
    let cached = guard
        .probes
        .dest_availability
        .get(&dest.id)
        .expect("cached availability must be preserved");
    assert_eq!(cached.checked_at_unix, 456);
    assert_eq!(cached.detail.as_deref(), Some("sentinel"));
}

/// MF-2: moving a removable local destination (`path_changed == true`) when UDisks2 is
/// unavailable (`detected_removable == None`) clears removable metadata and stale probe state
/// (`dest_uuid_mismatch`, `dest_uuid_mismatch_found`, `removable_connected`,
/// `removable_reprobe_pending`, `dest_availability`), while a name-only rename preserves it.
#[test]
fn save_update_clears_removable_probe_state_on_path_change_without_udisks() {
    let (dir, shared, mut dest, _rev) = isolated_local_dest();
    dest.is_removable = true;
    dest.fs_uuid = Some("uuid-old-udisks".to_string());
    let new_repo = dir.path().join("repo-moved");
    std::fs::create_dir_all(&new_repo).expect("mkdir moved");

    let (rev_0, seq_before) = {
        let mut guard = shared.lock_unpoisoned();
        let mut next = guard.config.clone();
        next.destinations[0] = dest.clone();
        guard.persist_config(next).expect("persist removable");
        seed_mismatch_state(
            &mut guard,
            &dest.id,
            "uuid-wrong-udisks",
            "different drive mounted at /media/USB",
            200,
        );
        guard
            .probes
            .removable_reprobe_pending
            .insert(dest.id.clone());
        (
            revision_of(&dest),
            guard.probes.dest_availability_seq(&dest.id),
        )
    };

    // (a) Name-only rename (path_changed == false, detected_removable == None) preserves state.
    let mut renamed = dest.clone();
    renamed.name = "Vault Renamed".to_string();
    let rev_1 = {
        let mut guard = shared.lock_unpoisoned();
        let probe_write_seq = guard.probes.dest_probe_write_seq(&dest.id);
        let r = save_verify_only_opt(
            &mut guard,
            &dest,
            renamed.clone(),
            &rev_0,
            None,
            &PreCheckRemovableState {
                was_connected: Some(false),
                probe_write_seq,
            },
        );
        let saved = guard.config.destination(&dest.id).expect("saved rename");
        assert!(saved.is_removable);
        assert_eq!(guard.probes.removable_connected.get(&dest.id), Some(&false));
        assert!(guard.probes.dest_uuid_mismatch.contains(&dest.id));
        assert!(!guard.probes.dest_availability[&dest.id].reachable);
        r
    };

    // (b) Path change without UDisks2 (detected_removable == None) clears all removable state.
    let mut moved = renamed.clone();
    moved.kind = DestinationKind::Local { path: new_repo };
    let mut guard = shared.lock_unpoisoned();
    let probe_write_seq = guard.probes.dest_probe_write_seq(&dest.id);
    save_verify_only_opt(
        &mut guard,
        &renamed,
        moved,
        &rev_1,
        None,
        &PreCheckRemovableState {
            was_connected: Some(false),
            probe_write_seq,
        },
    );
    let saved = guard.config.destination(&dest.id).expect("saved move");
    assert!(!saved.is_removable);
    assert!(saved.fs_uuid.is_none());
    assert!(!guard.probes.dest_uuid_mismatch.contains(&dest.id));
    assert!(!guard.probes.dest_uuid_mismatch_found.contains_key(&dest.id));
    assert!(!guard.probes.removable_connected.contains_key(&dest.id));
    assert!(!guard.probes.removable_reprobe_pending.contains(&dest.id));
    assert!(!guard.probes.dest_availability.contains_key(&dest.id));
    assert!(guard.probes.dest_availability_seq(&dest.id) > seq_before);
    let publication = guard.state_publication();
    let summary = publication
        .state_dto()
        .destinations
        .iter()
        .find(|d| d.destination.id == dest.id)
        .expect("summary move");
    assert!(!summary.has_problem);
    assert!(summary.availability.reachable);
}

/// SF-1: a mid-check non-arming connected probe (`allow_arming == false`, `preserve_arming_edge ==
/// true`) increments `dest_probe_write_seq` while keeping `removable_connected == Some(false)`.
/// `save_update` must reconcile both fields to connected instead of leaving split state, while a
/// subsequent disconnect probe before save still preserves `false`.
#[test]
fn save_update_handles_midcheck_non_arming_connected_probe_without_split_state() {
    let (_dir, shared, mut dest, _rev) = isolated_local_dest();
    dest.is_removable = true;
    dest.fs_uuid = Some("uuid-non-arming".to_string());
    let meta = DetectedRemovableMetadata {
        is_removable: true,
        fs_uuid: Some("uuid-non-arming".to_string()),
        drive_label: Some("USB".to_string()),
        mount_relative_path: None,
    };
    let rev_0 = {
        let mut guard = shared.lock_unpoisoned();
        let mut next = guard.config.clone();
        next.destinations[0] = dest.clone();
        guard.persist_config(next).expect("persist");
        revision_of(&dest)
    };

    let seed_unplugged = |guard: &mut DaemonCore| {
        set_initial_connected(guard, &dest.id, Some(false));
        guard.probes.record_dest_availability(
            dest.id.clone(),
            avail_dto(&dest.id, false, Some("removable drive not connected"), 300),
        );
    };

    // (a) Non-arming connected probe during check -> save reconciles to connected=true.
    seed_unplugged(&mut shared.lock_unpoisoned());
    let prepared_a = prepare_verify_only(&shared, &dest, &rev_0);
    let pre_a = prepared_a.pre_check_removable.clone();
    let rev_1 = {
        let mut guard = shared.lock_unpoisoned();
        let now = guard.clock.now_utc();
        let connected = local_probe(&dest.id, true, None, None, 301);
        let _ = apply_single_removable_probe(&mut guard, &dest.id, connected, now, false);
        assert_eq!(
            guard.probes.removable_connected.get(&dest.id),
            Some(&false),
            "non-arming probe keeps removable_connected == Some(false) for arming edge"
        );
        assert!(
            guard.probes.dest_availability[&dest.id].reachable,
            "non-arming probe marks dest_availability reachable"
        );
        assert!(
            guard.probes.dest_probe_write_seq(&dest.id) > pre_a.probe_write_seq,
            "non-arming probe advances dest_probe_write_seq"
        );
        let r = save_verify_only(
            &mut guard,
            &dest,
            dest.clone(),
            &rev_0,
            meta.clone(),
            &pre_a,
        );
        assert_eq!(guard.probes.removable_connected.get(&dest.id), Some(&true));
        assert!(guard.probes.dest_availability[&dest.id].reachable);
        assert!(!guard.probes.dest_uuid_mismatch.contains(&dest.id));
        r
    };
    drop(prepared_a);

    // (b) Non-arming connected probe followed by disconnect probe preserves false.
    seed_unplugged(&mut shared.lock_unpoisoned());
    let prepared_b = prepare_verify_only(&shared, &dest, &rev_1);
    let pre_b = prepared_b.pre_check_removable.clone();
    {
        let mut guard = shared.lock_unpoisoned();
        let now = guard.clock.now_utc();
        let connected = local_probe(&dest.id, true, None, None, 302);
        let _ = apply_single_removable_probe(&mut guard, &dest.id, connected, now, false);
        let unplugged = local_probe(
            &dest.id,
            false,
            Some("removable drive not connected"),
            None,
            303,
        );
        let _ = apply_single_removable_probe(&mut guard, &dest.id, unplugged, now, false);
        save_verify_only(&mut guard, &dest, dest.clone(), &rev_1, meta, &pre_b);
        assert_eq!(guard.probes.removable_connected.get(&dest.id), Some(&false));
        assert!(!guard.probes.dest_availability[&dest.id].reachable);
    }
    drop(prepared_b);
}
