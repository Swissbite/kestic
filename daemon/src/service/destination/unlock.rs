// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Repository stale-lock detection and unlock orchestration.

use super::availability::{
    DestinationClaimGuard, drain_after_claim_release, probe_and_apply_removable_if_tracked,
    trigger_pending_removable_reprobe,
};
use crate::service::error::{KesticServiceErr, map_destination_err};
use crate::service::state::{DaemonCore, ResticDeps, probe_for_run};
use kestic_core::backup::BackupRunError;
use kestic_core::maintenance::{LockClassification, detect_stale_locks, execute_unlock};
use kestic_core::model::{Destination, DestinationId};
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::sync::LockUnpoisoned;
use std::sync::{Arc, Mutex};

/// Unlocks stale local locks on a destination repository without holding `DaemonCore` lock.
pub(crate) fn unlock_destination_async(
    shared: &Arc<Mutex<DaemonCore>>,
    destination_id: &str,
) -> Result<u32, KesticServiceErr> {
    let d_id = DestinationId::parse(destination_id)
        .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;

    let (mut dest, deps, mut claim_guard) = {
        let mut guard = shared.lock_unpoisoned();
        let dest = guard
            .config
            .destination(&d_id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(destination_id.to_string()))?;
        if dest.read_only {
            return Err(KesticServiceErr::ReadOnlyDestination(
                dest.id.as_str().to_string(),
            ));
        }

        if guard.is_destination_busy(&dest.id) {
            return Err(KesticServiceErr::AlreadyRunning(format!(
                "another run is already active on destination '{}'",
                dest.name
            )));
        }
        guard.refuse_while_meta(&dest)?;
        guard.claims.refuse_while_mounted(&dest.id)?;
        guard.refuse_while_key_flow(&dest.id)?;
        guard.claims.refuse_while_kit_testing(&dest.id)?;

        guard.claims.claiming_destinations.insert(d_id.clone());
        guard
            .claims
            .exclusive_claiming_destinations
            .insert(d_id.clone());
        (
            dest,
            guard.restic_deps(),
            DestinationClaimGuard::new(Arc::clone(shared), d_id.clone()),
        )
    };

    let result = run_unlock_destination_body(shared, &mut dest, &deps);
    let clear_stale_locks = matches!(result, Ok(_) | Err(KesticServiceErr::LockInUse(_)));
    release_unlock_claim(shared, &d_id, &mut claim_guard, clear_stale_locks);
    result
}

fn run_unlock_destination_body(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &mut Destination,
    deps: &ResticDeps,
) -> Result<u32, KesticServiceErr> {
    // Held for the whole call, so the app-managed restic is not replaced between its restic
    // processes.
    let mut run_lease = ResticBinaryGate::global().read();
    let _dir_guard =
        probe_and_apply_removable_if_tracked(shared, dest, deps.clock.now_unix_secs())?;
    let resolved_bin = probe_for_run(
        &deps.provider,
        deps.secret_store.as_ref(),
        deps.program_search_path.as_deref(),
    )
    .1?;
    run_lease.bind(&resolved_bin.binary);
    let runtime = deps.runtime(&resolved_bin);

    let classification = detect_stale_locks(dest, &runtime, &[]).map_err(|err| match err {
        BackupRunError::Destination(d) => map_destination_err(d),
        other => KesticServiceErr::Internal(other.to_string()),
    })?;

    if !classification.active_local_locks.is_empty()
        || !classification.foreign_host_locks.is_empty()
    {
        return Err(KesticServiceErr::LockInUse(
            "repository lock belongs to an active or remote process".to_string(),
        ));
    }

    if !classification.has_stale_local_lock {
        return Ok(0);
    }

    let stale_count = u32::try_from(classification.stale_lock_ids.len()).unwrap_or(u32::MAX);
    let res = execute_unlock(dest, &runtime, &[]).map_err(|err| match err {
        BackupRunError::Destination(d) => map_destination_err(d),
        other => KesticServiceErr::Internal(other.to_string()),
    })?;
    if res.exit_code != 0 {
        return Err(KesticServiceErr::Internal(
            res.presentation.detail_or_summary(),
        ));
    }
    Ok(stale_count)
}

fn release_unlock_claim(
    shared: &Arc<Mutex<DaemonCore>>,
    d_id: &DestinationId,
    claim_guard: &mut DestinationClaimGuard,
    clear_stale_locks: bool,
) {
    {
        let mut guard = shared.lock_unpoisoned();
        if clear_stale_locks {
            guard.caches.dest_stale_locks.insert(d_id.clone(), 0);
        }
        guard.release_claim(d_id, claim_guard);
        if !guard.stopping() {
            guard.push_state();
        }
    }
    drain_after_claim_release(shared, d_id);
    trigger_pending_removable_reprobe(shared, d_id);
}

pub(in crate::service) fn unlockable_stale_lock_count(cls: &LockClassification) -> usize {
    if cls.has_stale_local_lock
        && cls.foreign_host_locks.is_empty()
        && cls.active_local_locks.is_empty()
    {
        cls.stale_lock_ids.len()
    } else {
        0
    }
}
