// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Snapshot lists for the restore area: the snapshots of one backup and all snapshots of a
//! destination, sorted into backups, unassigned and orphaned snapshots.

use crate::dbus_api::{
    BackupSnapshotCountDto, BackupSnapshotsDto, DestinationSnapshotsDto, OrphanedBackupDto,
    PreviousDestinationSnapshotsDto, SnapshotSummaryDto,
};
use crate::service::error::{
    KesticServiceErr, backup_run_error_kind, map_provider_err, parse_backup_id,
};
use crate::service::removable::probe_and_apply_removable_if_tracked;
use crate::service::state::DaemonCore;
use kestic_core::backup::{
    SnapshotListAccess, list_destination_snapshots, list_snapshots_for_backup,
};
use kestic_core::clock::Clock;
use kestic_core::model::{BackupId, Destination, DestinationId};
use kestic_core::provider::{ResolvedRestic, resolve_and_check_in};
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::secrets::SecretStore;
use kestic_core::snapshot::list::sort_destination_snapshots;
use kestic_core::snapshot::presence::{ExpectedSnapshot, expected_snapshots};
use kestic_core::snapshot::{ResticSnapshot, sort_newest_first};
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::ErrorKind;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Restic binary and secrets needed to list snapshots.
struct ListDeps<'a> {
    resolved: &'a ResolvedRestic,
    kestic_binary: &'a Path,
    secret_store: &'a dyn SecretStore,
    clock: &'a dyn Clock,
    runtime_dir: Option<&'a Path>,
    ssh_config: Option<&'a Path>,
    /// IDs of the configured backups.
    configured: &'a [&'a str],
}

impl ListDeps<'_> {
    fn access<'a>(&'a self, destination: &'a Destination) -> SnapshotListAccess<'a> {
        SnapshotListAccess {
            destination,
            resolved: self.resolved,
            kestic_binary: self.kestic_binary,
            secret_store: self.secret_store,
            clock: self.clock,
            extra_env: &[],
            runtime_dir: self.runtime_dir,
            ssh_config: self.ssh_config,
        }
    }

    fn backup_snapshots(
        &self,
        b_id: &BackupId,
        destination: &Destination,
    ) -> Result<Vec<ResticSnapshot>, kestic_core::backup::BackupRunError> {
        let mut snaps = list_snapshots_for_backup(b_id, &self.access(destination))?;
        // Like the destination list: neither a metadata snapshot nor one tagged with more than
        // one backup ID belongs to it.
        snaps.retain(|s| s.assigned_backup(self.configured) == Some(b_id.as_str()));
        sort_newest_first(&mut snaps);
        Ok(snaps)
    }
}

fn to_dtos(snaps: Vec<ResticSnapshot>) -> Vec<SnapshotSummaryDto> {
    snaps.into_iter().map(SnapshotSummaryDto::from).collect()
}

/// The snapshot lists of one backup, and its snapshots on the current destination as read
/// (`None` when that list failed).
fn collect_backup_snapshots(
    shared: &Arc<Mutex<DaemonCore>>,
    b_id: &BackupId,
    current_dest: &mut Destination,
    other_dests: &mut [Destination],
    deps: &ListDeps<'_>,
) -> (BackupSnapshotsDto, Option<Vec<ResticSnapshot>>) {
    let now_unix = deps.clock.now_unix_secs();
    let (current_listed, current_error, current_error_kind) =
        match probe_and_apply_removable_if_tracked(shared, current_dest, now_unix) {
            Ok(_dir_guard) => match deps.backup_snapshots(b_id, current_dest) {
                Ok(snaps) => (Some(snaps), None, None),
                Err(err) => (
                    None,
                    Some(err.to_string()),
                    Some(backup_run_error_kind(&err)),
                ),
            },
            Err(KesticServiceErr::DestinationUnreachable(detail)) => {
                (None, Some(detail), Some(ErrorKind::DestinationUnreachable))
            }
            Err(err) => (None, Some(err.to_string()), Some(ErrorKind::Unknown)),
        };

    // Earlier `kestic:<backup-id>` snapshots on the other configured destinations.
    let previous_destinations = other_dests
        .iter_mut()
        .filter_map(|other| {
            let _dir_guard = probe_and_apply_removable_if_tracked(shared, other, now_unix).ok()?;
            let snaps = deps.backup_snapshots(b_id, other).ok()?;
            (!snaps.is_empty()).then(|| PreviousDestinationSnapshotsDto {
                destination_id: other.id.as_str().to_string(),
                destination_name: other.name.clone(),
                snapshots: to_dtos(snaps),
            })
        })
        .collect();

    let dto = BackupSnapshotsDto {
        backup_id: b_id.as_str().to_string(),
        current_destination_name: current_dest.name.clone(),
        current_snapshots: current_listed.clone().map_or_else(Vec::new, to_dtos),
        current_error,
        current_error_kind,
        previous_destinations,
    };
    (dto, current_listed)
}

/// Records which `expected` last-success snapshots the list `listed` lacks, and publishes the
/// state when that changed which backup shows a missing snapshot.
fn record_listed_snapshots(
    shared: &Arc<Mutex<DaemonCore>>,
    expected: &[ExpectedSnapshot],
    listed: &[ResticSnapshot],
    configured: &[&str],
) {
    let publication = {
        let mut guard = shared.lock_unpoisoned();
        guard
            .caches
            .missing_snapshots
            .record(expected, listed, configured)
            .then(|| guard.state_publication())
    };
    if let Some(publication) = publication {
        publication.publish();
    }
}

pub(crate) fn list_backup_snapshots_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    backup_id: &str,
) -> Result<BackupSnapshotsDto, KesticServiceErr> {
    // Held for the whole call, so the app-managed restic is not replaced between its restic
    // processes.
    let mut run_lease = ResticBinaryGate::global().read();
    let b_id = parse_backup_id(backup_id)?;
    let (mut current_dest, mut other_dests, configured, expected, deps) = {
        let guard = shared.lock_unpoisoned();
        let current_dest = guard.backup_destination(&b_id)?;
        let expected = expected_snapshots(&guard.caches.runs, [&b_id], &current_dest.id);
        let other_dests: Vec<Destination> = guard
            .config
            .destinations
            .iter()
            .filter(|d| d.id != current_dest.id)
            .cloned()
            .collect();
        let configured: Vec<String> = guard
            .config
            .backups
            .iter()
            .map(|b| b.id.as_str().to_string())
            .collect();
        (
            current_dest,
            other_dests,
            configured,
            expected,
            guard.restic_deps(),
        )
    };
    let configured: Vec<&str> = configured.iter().map(String::as_str).collect();

    let resolved = resolve_and_check_in(&deps.provider, deps.program_search_path.as_deref())
        .map_err(|e| map_provider_err(&e))?;
    run_lease.bind(&resolved.binary);
    let list_deps = ListDeps {
        resolved: &resolved,
        kestic_binary: &deps.kestic_binary,
        secret_store: deps.secret_store.as_ref(),
        clock: deps.clock.as_ref(),
        runtime_dir: deps.runtime_dir.as_deref(),
        ssh_config: deps.ssh_config.as_deref(),
        configured: &configured,
    };
    let (dto, current_listed) = collect_backup_snapshots(
        shared,
        &b_id,
        &mut current_dest,
        &mut other_dests,
        &list_deps,
    );
    if let Some(listed) = current_listed {
        record_listed_snapshots(shared, &expected, &listed, &configured);
    }
    Ok(dto)
}

pub(crate) fn list_destination_snapshots_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    destination_id: &str,
) -> Result<DestinationSnapshotsDto, KesticServiceErr> {
    // Held for the whole call, so the app-managed restic is not replaced between its restic
    // processes.
    let mut run_lease = ResticBinaryGate::global().read();
    let d_id = DestinationId::parse(destination_id)
        .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
    let (mut dest, backups, expected, deps) = {
        let guard = shared.lock_unpoisoned();
        let dest = guard
            .config
            .destination(&d_id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(destination_id.to_string()))?;
        let backups: Vec<(String, String)> = guard
            .config
            .backups
            .iter()
            .map(|b| (b.id.as_str().to_string(), b.name.clone()))
            .collect();
        let on_dest = guard
            .config
            .backups
            .iter()
            .filter(|b| b.destination_id == dest.id)
            .map(|b| &b.id);
        let expected = expected_snapshots(&guard.caches.runs, on_dest, &dest.id);
        (dest, backups, expected, guard.restic_deps())
    };

    let resolved = resolve_and_check_in(&deps.provider, deps.program_search_path.as_deref())
        .map_err(|e| map_provider_err(&e))?;
    run_lease.bind(&resolved.binary);
    let list_deps = ListDeps {
        resolved: &resolved,
        kestic_binary: &deps.kestic_binary,
        secret_store: deps.secret_store.as_ref(),
        clock: deps.clock.as_ref(),
        runtime_dir: deps.runtime_dir.as_deref(),
        ssh_config: deps.ssh_config.as_deref(),
        configured: &[],
    };
    let mut dto = DestinationSnapshotsDto {
        destination_id: dest.id.as_str().to_string(),
        error_kind: None,
        error_detail: None,
        backups: Vec::new(),
        unassigned: Vec::new(),
        orphaned: Vec::new(),
        described: Vec::new(),
    };
    let _dir_guard =
        match probe_and_apply_removable_if_tracked(shared, &mut dest, deps.clock.now_unix_secs()) {
            Ok(g) => g,
            Err(KesticServiceErr::DestinationUnreachable(detail)) => {
                dto.error_kind = Some(ErrorKind::DestinationUnreachable);
                dto.error_detail = Some(detail);
                return Ok(dto);
            }
            Err(err) => return Err(err),
        };
    match list_destination_snapshots(&list_deps.access(&dest)) {
        Ok(snaps) => {
            let ids: Vec<&str> = backups.iter().map(|(id, _)| id.as_str()).collect();
            record_listed_snapshots(shared, &expected, &snaps, &ids);
            fill_destination_snapshots(&mut dto, snaps, &backups);
        }
        Err(err) => {
            dto.error_kind = Some(backup_run_error_kind(&err));
            dto.error_detail = Some(err.to_string());
        }
    }
    Ok(dto)
}

/// Sorts `snaps` into `dto`; `backups` are the configured backups as (ID, name).
fn fill_destination_snapshots(
    dto: &mut DestinationSnapshotsDto,
    snaps: Vec<ResticSnapshot>,
    backups: &[(String, String)],
) {
    let ids: Vec<&str> = backups.iter().map(|(id, _)| id.as_str()).collect();
    let sorted = sort_destination_snapshots(snaps, &ids);
    dto.backups = sorted
        .backups
        .into_iter()
        .zip(backups)
        .map(|((id, snaps), (_, name))| BackupSnapshotCountDto {
            backup_id: id,
            backup_name: name.clone(),
            count: snaps.len() as u64,
            latest_time: snaps.first().map(|s| s.time.clone()),
        })
        .collect();
    dto.unassigned = to_dtos(sorted.unassigned);
    let group = |(id, snaps): (String, Vec<ResticSnapshot>)| OrphanedBackupDto {
        backup_id: id,
        count: snaps.len() as u64,
        latest_time: snaps.first().map(|s| s.time.clone()),
        latest_hostname: snaps.first().and_then(|s| s.hostname.clone()),
        snapshots: to_dtos(snaps),
    };
    dto.orphaned = sorted.orphaned.into_iter().map(group).collect();
    dto.described = sorted.described.into_iter().map(group).collect();
}
