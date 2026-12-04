// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The recovery kit of a destination: creating it through the key flow of `kestic-core`, and
//! the key-flow files the daemon looks at when it starts.

use super::error::KesticServiceErr;
use super::state::DaemonCore;
use super::state::summary::StatePublication;
use kestic_core::keys::files::{FlowRecord, KeyRuntimeDir};
use kestic_core::keys::flow::{KeyFlow, KeyFlowDeps, KeyFlowError, KeyFlowLimits};
use kestic_core::keys::list::KeyEntry;
use kestic_core::keys::recovery_kit::password_problem;
use kestic_core::keys::secret_text::SecretText;
use kestic_core::model::{Destination, DestinationId, PendingKeyRemoval};
use kestic_core::provider::resolve_and_check;
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::KeyFlowCode;
use std::sync::{Arc, Mutex};

/// The code and detail of a failed key flow, for the D-Bus error.
pub(super) fn key_flow_err(err: &KeyFlowError) -> KesticServiceErr {
    let code = match err {
        KeyFlowError::RuntimeDir(_) => KeyFlowCode::RuntimeDirUnusable,
        KeyFlowError::PasswordUnusable(_) => KeyFlowCode::PasswordUnusable,
        KeyFlowError::PasswordInUse => KeyFlowCode::PasswordInUse,
        KeyFlowError::NotConfirmed => {
            return KesticServiceErr::InvalidInput(err.to_string());
        }
        KeyFlowError::StoredPasswordWrong => KeyFlowCode::StoredPasswordWrong,
        KeyFlowError::NotAdded => KeyFlowCode::NotAdded,
        KeyFlowError::Unverifiable { .. } => KeyFlowCode::Unverifiable,
        KeyFlowError::ProofFailed => KeyFlowCode::ProofFailed,
        KeyFlowError::SecretNotSecured(_) => KeyFlowCode::SecretNotSecured,
        KeyFlowError::RemovalRefused(_) => KeyFlowCode::RemovalRefused,
        KeyFlowError::NotRemoved => KeyFlowCode::NotRemoved,
        KeyFlowError::StayingKeyLost => KeyFlowCode::StayingKeyLost,
        KeyFlowError::Failed { .. } => KeyFlowCode::Failed,
    };
    KesticServiceErr::KeyFlowFailed(code, err.to_string())
}

/// Marks a destination as held by a key flow or a change of its stored password until it drops,
/// so the destination is neither edited nor removed and no other such change starts meanwhile.
pub(super) struct KeyFlowMark {
    shared: Arc<Mutex<DaemonCore>>,
    dest_id: DestinationId,
}

impl KeyFlowMark {
    pub(super) fn new(
        core: &mut DaemonCore,
        shared: &Arc<Mutex<DaemonCore>>,
        id: &DestinationId,
    ) -> Self {
        core.key_flow_destinations.insert(id.clone());
        Self {
            shared: Arc::clone(shared),
            dest_id: id.clone(),
        }
    }
}

impl Drop for KeyFlowMark {
    fn drop(&mut self) {
        self.shared
            .lock_unpoisoned()
            .key_flow_destinations
            .remove(&self.dest_id);
    }
}

impl DaemonCore {
    /// A destination whose keys a key flow changes stays as it is until the flow has ended.
    pub(super) fn refuse_while_key_flow(&self, id: &DestinationId) -> Result<(), KesticServiceErr> {
        if self.key_flow_destinations.contains(id) {
            return Err(KesticServiceErr::AlreadyRunning(format!(
                "the keys of destination {id} are being changed"
            )));
        }
        Ok(())
    }
}

/// Whether the key created for `original` may still be recorded: the destination exists and
/// points at the same repository as when the flow started.
pub(super) fn kit_still_applies(original: &Destination, current: Option<&Destination>) -> bool {
    current.is_some_and(|d| d.kind == original.kind)
}

/// Creates the recovery kit of `dest_id` with `passphrase`, confirmed as stored safely: adds and
/// proves the key, then records its ID, creation time and `user@host` with the destination.
pub(crate) fn activate_recovery_kit_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &str,
    passphrase: SecretText,
    stored_safely: bool,
) -> Result<StatePublication, KesticServiceErr> {
    let id =
        DestinationId::parse(dest_id).map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
    if !stored_safely {
        return Err(KesticServiceErr::InvalidInput(
            "the recovery kit must be confirmed as stored safely".to_owned(),
        ));
    }
    if let Some(problem) = password_problem(&passphrase) {
        return Err(KesticServiceErr::InvalidInput(format!(
            "the passphrase cannot be used: {problem:?}"
        )));
    }
    let mut run_lease = ResticBinaryGate::global().read();
    let (dest, deps, _claim) = {
        let mut guard = shared.lock_unpoisoned();
        guard.refuse_while_restoring(&id)?;
        guard.refuse_while_key_flow(&id)?;
        let dest = guard
            .config
            .destination(&id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(dest_id.to_owned()))?;
        let claim = guard.claim_destination(shared, &dest, false)?;
        let claim = (claim, KeyFlowMark::new(&mut guard, shared, &id));
        (dest, guard.restic_deps(), claim)
    };
    let resolved =
        resolve_and_check(&deps.provider).map_err(|e| super::error::map_provider_err(&e))?;
    run_lease.bind(&resolved.binary);
    let runtime_dir =
        KeyRuntimeDir::open(deps.runtime_dir.as_deref().map(std::path::Path::as_os_str))
            .map_err(|e| key_flow_err(&e.into()))?;
    let left_over = left_over_key(&runtime_dir, &dest);
    let flow = KeyFlow::new(
        KeyFlowDeps {
            resolved: &resolved,
            kestic_binary: &deps.kestic_binary,
            secret_store: deps.secret_store.as_ref(),
            clock: deps.clock.as_ref(),
            cache_dir: None,
            runtime_dir,
            limits: KeyFlowLimits::default(),
            ssh_config: deps.ssh_config.as_deref(),
        },
        &dest,
    )
    .map_err(|e| key_flow_err(&e))?;
    let keys = flow.stored_keys().map_err(|e| key_flow_err(&e))?;
    if let Some(entry) = left_over.as_deref().and_then(|left| keys.get(left))
        && !record_pending_removal(shared, &dest, entry)
    {
        return Err(KesticServiceErr::KeyFlowFailed(
            KeyFlowCode::Failed,
            format!(
                "an earlier attempt left key {} in the repository and it could not be recorded",
                entry.id
            ),
        ));
    }
    if let Some(kit) = &dest.recovery_kit_key_id
        && keys.get(kit).is_some()
    {
        return Err(KesticServiceErr::KeyFlowFailed(
            KeyFlowCode::KitExists,
            "the destination already has a recovery kit".to_owned(),
        ));
    }
    let created = match flow.create_recovery_key(&passphrase, stored_safely) {
        Ok(created) => created,
        Err(e) => {
            take_back(shared, &flow, &dest, &passphrase);
            return Err(key_flow_err(&e));
        }
    };
    if let Err(e) = record_kit(shared, &dest, &created.entry) {
        take_back(shared, &flow, &dest, &passphrase);
        return Err(e);
    }
    drop(passphrase);
    // The key is recorded; a failure to delete the record only leaves a notice for the next
    // start, which drops records whose key is the recorded kit.
    if let Err(e) = flow.finish() {
        eprintln!("kestic-daemon: could not remove the key flow record: {e}");
    }
    Ok(shared.lock_unpoisoned().state_publication())
}

/// Records `entry` as the recovery kit of `dest`, if `dest` still points at the same repository.
fn record_kit(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &Destination,
    entry: &KeyEntry,
) -> Result<(), KesticServiceErr> {
    let mut guard = shared.lock_unpoisoned();
    if !kit_still_applies(dest, guard.config.destination(&dest.id)) {
        return Err(KesticServiceErr::KeyFlowFailed(
            KeyFlowCode::DestinationChanged,
            "the destination was changed while the kit was created".to_owned(),
        ));
    }
    let mut next = guard.config.clone();
    if let Some(target) = next.destinations.iter_mut().find(|d| d.id == dest.id) {
        target.recovery_kit_key_id = Some(entry.id.clone());
        target.recovery_kit_created = Some(entry.created.clone());
        target.recovery_kit_user_host = Some(entry.user_host());
    }
    guard.persist_config(next).map_err(|e| {
        KesticServiceErr::KeyFlowFailed(
            KeyFlowCode::Failed,
            format!("the recovery kit could not be recorded: {e}"),
        )
    })
}

/// The key an earlier, unfinished flow of this daemon added to `dest` and did not record.
fn left_over_key(dir: &KeyRuntimeDir, dest: &Destination) -> Option<String> {
    dir.read_records()
        .into_iter()
        .find(|found| found.destination == dest.id)
        .and_then(|found| found.record)
        .filter(|record| !record.owner_runs())
        .and_then(|record| record.new_id)
        .filter(|new_id| Some(new_id.as_str()) != dest.recovery_kit_key_id.as_deref())
}

/// Records `entry`, a key a flow added but could not record as the kit, as an old recovery key
/// still to remove. False when the destination changed, already has such a key, or the
/// configuration cannot be written.
fn record_pending_removal(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &Destination,
    entry: &KeyEntry,
) -> bool {
    let mut guard = shared.lock_unpoisoned();
    let Some(current) = guard.config.destination(&dest.id) else {
        return false;
    };
    match &current.recovery_kit_pending_removal {
        Some(pending) if pending.key_id == entry.id => return true,
        Some(_) => return false,
        None if !kit_still_applies(dest, Some(current)) => return false,
        None => {}
    }
    let mut next = guard.config.clone();
    if let Some(target) = next.destinations.iter_mut().find(|d| d.id == dest.id) {
        target.recovery_kit_pending_removal = Some(PendingKeyRemoval {
            key_id: entry.id.clone(),
            user_host: entry.user_host(),
            created: entry.created.clone(),
        });
    }
    guard.persist_config(next).is_ok()
}

/// After a kit that could not be created: removes the key the flow added, or records it for a
/// later removal. The flow record stays when neither worked, so the next attempt finds it, and
/// when no key is known: a `key add` whose result could not be checked may still have stored one.
fn take_back(
    shared: &Arc<Mutex<DaemonCore>>,
    flow: &KeyFlow<'_>,
    dest: &Destination,
    passphrase: &SecretText,
) {
    if flow.added_key().is_none() {
        return;
    }
    if let Err(e) = flow.withdraw_added_key(passphrase) {
        eprintln!(
            "kestic-daemon: the key added for the recovery kit of destination {} could not be removed: {e}",
            dest.id.as_str()
        );
    }
    let left = flow.added_keys();
    let recorded = match left.as_slice() {
        [] => true,
        [entry] => record_pending_removal(shared, dest, entry),
        _ => false,
    };
    if !recorded {
        eprintln!(
            "kestic-daemon: destination {} keeps an unrecorded key of a recovery kit that was not created",
            dest.id.as_str()
        );
        return;
    }
    if let Err(e) = flow.finish() {
        eprintln!("kestic-daemon: could not remove the key flow record: {e}");
    }
}

/// At start: reads the records of key flows a previous daemon did not finish, then removes the
/// password files of processes that no longer run. A record whose key is the destination's
/// recorded kit belongs to a flow that only missed its last step and is dropped.
pub(crate) fn inspect_key_flow_files(shared: &Arc<Mutex<DaemonCore>>) {
    let Ok(dir) = KeyRuntimeDir::from_env() else {
        return;
    };
    let config = shared.lock_unpoisoned().config.clone();
    for found in dir.read_records() {
        let record = found.record.as_ref();
        if record.is_some_and(FlowRecord::owner_runs) {
            continue;
        }
        let kit = config
            .destination(&found.destination)
            .and_then(|d| d.recovery_kit_key_id.as_deref());
        let finished = record
            .and_then(|r| r.new_id.as_deref())
            .is_some_and(|new_id| Some(new_id) == kit);
        if finished {
            let _ = dir.remove_record(&found.destination);
            continue;
        }
        eprintln!(
            "kestic-daemon: a key flow on destination {} was interrupted; its recovery kit is possibly not active",
            found.destination.as_str()
        );
    }
    let removed = dir.remove_orphaned_password_files();
    if removed > 0 {
        eprintln!("kestic-daemon: removed {removed} password file(s) of an earlier daemon");
    }
}

#[cfg(test)]
mod tests {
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
}
