// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The recovery kit of a destination: creating and renewing it through the key flow of
//! `kestic-core`, removing a key due for removal (`RemoveKey`), and the key-flow files the daemon looks at
//! when it starts.

use super::destination::availability::DestinationClaimGuard;
use super::destination::connect::clear_offers_for;
use super::error::KesticServiceErr;
use super::state::summary::StatePublication;
use super::state::{DaemonCore, ResticDeps};
use kestic_core::keys::files::{FlowKind, FlowRecord, KeyRuntimeDir};
use kestic_core::keys::flow::{
    ExpectedRole, KeyFlow, KeyFlowDeps, KeyFlowError, KeyFlowLimits, recovery_key_removable,
};
use kestic_core::keys::list::{KeyEntry, KeyList};
use kestic_core::keys::recovery_kit::password_problem;
use kestic_core::keys::secret_text::SecretText;
use kestic_core::model::{Destination, DestinationId, PendingKeyRemoval};
use kestic_core::provider::{ResolvedRestic, resolve_and_check};
use kestic_core::restic::gate::{ReadLease, ResticBinaryGate};
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::KeyFlowCode;
use std::sync::{Arc, Mutex};

/// The code and detail of a failed key flow, for the D-Bus error.
pub(in crate::service) fn key_flow_err(err: &KeyFlowError) -> KesticServiceErr {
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
        KeyFlowError::SecretStoreLocked(msg) => {
            return KesticServiceErr::SecretStoreLocked(msg.clone());
        }
        KeyFlowError::ReadOnlyRepository(msg) => {
            return KesticServiceErr::ReadOnlyDestination(msg.clone());
        }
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
        let has_pending = {
            let mut guard = self.shared.lock_unpoisoned();
            guard.key_flow_destinations.remove(&self.dest_id);
            guard
                .pending_restores
                .iter()
                .any(|p| p.run.destination_id == self.dest_id)
        };
        if has_pending {
            let shared = Arc::clone(&self.shared);
            let dest_id = self.dest_id.clone();
            std::thread::spawn(move || {
                super::restore::runner::start_pending_restores(&shared, &dest_id);
            });
        }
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

/// What a key flow on one destination holds while it runs: the destination as it was at the
/// start, the claim that keeps runs and other key flows off it, and the checked restic binary.
pub(in crate::service) struct KeyFlowSession {
    pub(in crate::service) dest: Destination,
    deps: ResticDeps,
    resolved: ResolvedRestic,
    _claim: (DestinationClaimGuard, KeyFlowMark),
    _lease: ReadLease<'static>,
}

impl KeyFlowSession {
    /// Claims `id` for a key flow: refused while a restore, a run or another key flow uses it.
    /// `check` sees the destination before the claim and may refuse it.
    pub(in crate::service) fn open(
        shared: &Arc<Mutex<DaemonCore>>,
        id: &DestinationId,
        check: impl FnOnce(&Destination) -> Result<(), KesticServiceErr>,
    ) -> Result<(Self, KeyRuntimeDir), KesticServiceErr> {
        let mut lease = ResticBinaryGate::global().read();
        let (dest, deps, claim) = {
            let mut guard = shared.lock_unpoisoned();
            let dest = guard
                .config
                .destination(id)
                .cloned()
                .ok_or_else(|| KesticServiceErr::NotFound(id.as_str().to_owned()))?;
            if dest.read_only {
                return Err(KesticServiceErr::ReadOnlyDestination(
                    dest.id.as_str().to_owned(),
                ));
            }
            check(&dest)?;
            guard.refuse_while_restoring(id)?;
            guard.refuse_while_key_flow(id)?;
            guard.refuse_while_meta(&dest)?;
            let claim = guard.claim_destination(shared, &dest, false)?;
            let claim = (claim, KeyFlowMark::new(&mut guard, shared, id));
            (dest, guard.restic_deps(), claim)
        };
        let resolved =
            resolve_and_check(&deps.provider).map_err(|e| super::error::map_provider_err(&e))?;
        lease.bind(&resolved.binary);
        let runtime_dir =
            KeyRuntimeDir::open(deps.runtime_dir.as_deref().map(std::path::Path::as_os_str))
                .map_err(|e| key_flow_err(&e.into()))?;
        let session = Self {
            dest,
            deps,
            resolved,
            _claim: claim,
            _lease: lease,
        };
        Ok((session, runtime_dir))
    }

    pub(in crate::service) fn flow(
        &self,
        runtime_dir: KeyRuntimeDir,
    ) -> Result<KeyFlow<'_>, KesticServiceErr> {
        KeyFlow::new(
            KeyFlowDeps {
                resolved: &self.resolved,
                kestic_binary: &self.deps.kestic_binary,
                secret_store: self.deps.secret_store.as_ref(),
                clock: self.deps.clock.as_ref(),
                cache_dir: None,
                runtime_dir,
                limits: KeyFlowLimits::default(),
                ssh_config: self.deps.ssh_config.as_deref(),
            },
            &self.dest,
        )
        .map_err(|e| key_flow_err(&e))
    }
}

/// The recorded recovery key a renewal replaces, with the role it is checked against.
struct OldKit {
    id: String,
    user_name: String,
    host_name: String,
    created: String,
}

impl OldKit {
    fn role(&self) -> ExpectedRole<'_> {
        ExpectedRole::RecoveryKey {
            user_name: &self.user_name,
            host_name: &self.host_name,
            created: &self.created,
        }
    }

    fn pending(&self) -> PendingKeyRemoval {
        PendingKeyRemoval {
            key_id: self.id.clone(),
            user_host: format!("{}@{}", self.user_name, self.host_name),
            created: self.created.clone(),
        }
    }
}

/// Splits a recorded `user@host` at its last `@` (a host name has none).
pub(super) fn split_user_host(user_host: &str) -> Option<(&str, &str)> {
    user_host.rsplit_once('@')
}

fn removal_refused(message: String) -> KesticServiceErr {
    KesticServiceErr::KeyFlowFailed(KeyFlowCode::RemovalRefused, message)
}

/// The recovery key a new kit replaces: the recorded kit when it is listed, else nothing (a new
/// kit is then created as the first one). Refused before any key is added when a key is still
/// due for removal, or when the recorded key could not be removed afterwards.
fn kit_to_replace(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &Destination,
    keys: &KeyList,
) -> Result<Option<OldKit>, KesticServiceErr> {
    let Some(kit) = dest.recovery_kit_key() else {
        return Ok(None);
    };
    if keys.get(kit).is_none() {
        return Ok(None);
    }
    let pending = shared
        .lock_unpoisoned()
        .config
        .destination(&dest.id)
        .and_then(|d| d.recovery_kit_pending_removal.clone());
    if let Some(pending) = pending {
        return Err(KesticServiceErr::KeyFlowFailed(
            KeyFlowCode::OldKitPending,
            format!("key {} is still due for removal", pending.key_id),
        ));
    }
    let recorded = dest
        .recovery_kit_user_host
        .as_deref()
        .and_then(split_user_host);
    let (Some((user_name, host_name)), Some(created)) =
        (recorded, dest.recovery_kit_created.as_deref())
    else {
        return Err(removal_refused(
            "the recorded recovery kit has no user, host or creation time".to_owned(),
        ));
    };
    recovery_key_removable(keys, kit, user_name, host_name, created).map_err(|refusal| {
        removal_refused(format!(
            "the recorded recovery kit cannot be replaced: {refusal:?}"
        ))
    })?;
    Ok(Some(OldKit {
        id: kit.to_owned(),
        user_name: user_name.to_owned(),
        host_name: host_name.to_owned(),
        created: created.to_owned(),
    }))
}

/// A call of `ActivateRecoveryKit` without its passphrase.
pub(crate) struct KitRequest {
    pub(crate) dest_id: String,
    /// The user confirmed the kit as stored safely.
    pub(crate) stored_safely: bool,
    /// The full key ID of the kit the caller showed as the one to replace; empty for a first kit.
    pub(crate) replaces_key_id: String,
}

/// Refuses a kit request made for another kit than the recorded one: a caller that still shows
/// no kit, or an older kit, would otherwise replace a kit another client has just shown.
fn refuse_unseen_kit(dest: &Destination, replaces_key_id: &str) -> Result<(), KesticServiceErr> {
    let recorded = dest.recovery_kit_key().unwrap_or_default();
    if recorded == replaces_key_id {
        return Ok(());
    }
    Err(KesticServiceErr::KeyFlowFailed(
        KeyFlowCode::KitExists,
        format!(
            "the caller meant to replace kit {replaces_key_id:?}, but kit {recorded:?} is recorded"
        ),
    ))
}

/// Creates or renews the recovery kit of the requested destination with `passphrase`, confirmed
/// as stored safely: adds and proves the key, then records its ID, creation time and `user@host`
/// with the destination. A renewal then removes the key of the previous kit.
pub(crate) fn activate_recovery_kit_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    request: &KitRequest,
    passphrase: SecretText,
) -> Result<StatePublication, KesticServiceErr> {
    let id = DestinationId::parse(request.dest_id.as_str())
        .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
    if !request.stored_safely {
        return Err(KesticServiceErr::InvalidInput(
            "the recovery kit must be confirmed as stored safely".to_owned(),
        ));
    }
    if let Some(problem) = password_problem(&passphrase) {
        return Err(KesticServiceErr::InvalidInput(format!(
            "the passphrase cannot be used: {problem:?}"
        )));
    }
    let (session, runtime_dir) = KeyFlowSession::open(shared, &id, |dest| {
        refuse_unseen_kit(dest, &request.replaces_key_id)
    })?;
    let dest = &session.dest;
    let left_over = left_over_key(&runtime_dir, dest);
    let flow = session.flow(runtime_dir)?;
    let keys = flow.stored_keys().map_err(|e| key_flow_err(&e))?;
    if let Some(entry) = left_over
        .as_deref()
        .and_then(|left| keys.get(left))
        .filter(|entry| !entry.current)
        && !record_pending_removal(shared, dest, entry)
    {
        return Err(KesticServiceErr::KeyFlowFailed(
            KeyFlowCode::Failed,
            format!(
                "an earlier attempt left key {} in the repository and it could not be recorded",
                entry.id
            ),
        ));
    }
    let result = match kit_to_replace(shared, dest, &keys)? {
        None => create_kit(shared, &flow, dest, &passphrase),
        Some(old) => renew_kit(shared, &flow, dest, &passphrase, &old),
    };
    drop(passphrase);
    let kit_updated = matches!(
        result,
        Ok(())
            | Err(KesticServiceErr::KeyFlowFailed(
                KeyFlowCode::OldKitKept | KeyFlowCode::StayingKeyLost,
                _
            ))
    );
    if kit_updated {
        clear_offers_for(&mut shared.lock_unpoisoned(), &id);
    }
    result?;
    // The key is recorded; a failure to delete the record only leaves a notice for the next
    // start, which drops records whose key is the recorded kit.
    if let Err(e) = flow.finish() {
        eprintln!("kestic-daemon: could not remove the key flow record: {e}");
    }
    Ok(shared.lock_unpoisoned().state_publication())
}

fn create_kit(
    shared: &Arc<Mutex<DaemonCore>>,
    flow: &KeyFlow<'_>,
    dest: &Destination,
    passphrase: &SecretText,
) -> Result<(), KesticServiceErr> {
    let created = match flow.create_recovery_key(passphrase, true) {
        Ok(created) => created,
        Err(e) => {
            take_back(shared, flow, dest, passphrase);
            return Err(key_flow_err(&e));
        }
    };
    if let Err(e) = record_kit(shared, dest, &created.entry, None) {
        take_back(shared, flow, dest, passphrase);
        return Err(e);
    }
    Ok(())
}

/// Adds and records the new kit with the old key due for removal, then removes the old key.
/// When that removal fails, the new kit stays active and the old key stays recorded for
/// `RemoveKey`.
fn renew_kit(
    shared: &Arc<Mutex<DaemonCore>>,
    flow: &KeyFlow<'_>,
    dest: &Destination,
    passphrase: &SecretText,
    old: &OldKit,
) -> Result<(), KesticServiceErr> {
    let renewed = match flow.renew_recovery_key(passphrase, true) {
        Ok(renewed) => renewed,
        Err(e) => {
            take_back(shared, flow, dest, passphrase);
            return Err(key_flow_err(&e));
        }
    };
    if let Err(e) = record_kit(shared, dest, &renewed.entry, Some(old.pending())) {
        take_back(shared, flow, dest, passphrase);
        return Err(e);
    }
    let removal = flow.remove_old_recovery_key(&renewed, passphrase, &old.id, &old.role());
    settle_removal(shared, flow, dest, &old.id, removal).map_err(|e| match e {
        KeyFlowError::StayingKeyLost => key_flow_err(&e),
        other => KesticServiceErr::KeyFlowFailed(
            KeyFlowCode::OldKitKept,
            format!(
                "the new kit is active; key {} is still due for removal: {other}",
                old.id
            ),
        ),
    })
}

/// After the removal of `key_id`, the key recorded as due for removal: clears the record when
/// the key is gone, also when the removal reported an error after `key remove` ran. Otherwise
/// the record stays and the error of the removal is returned; a staying key that went missing is
/// returned as such even when the key is gone.
pub(super) fn settle_removal(
    shared: &Arc<Mutex<DaemonCore>>,
    flow: &KeyFlow<'_>,
    dest: &Destination,
    key_id: &str,
    removal: Result<(), KeyFlowError>,
) -> Result<(), KeyFlowError> {
    let gone = match &removal {
        Ok(()) => true,
        Err(KeyFlowError::StayingKeyLost) => false,
        Err(_) => flow
            .stored_keys()
            .is_ok_and(|keys| keys.get(key_id).is_none()),
    };
    if gone {
        clear_pending_removal(shared, dest, key_id);
        return Ok(());
    }
    removal
}

/// Forgets `key_id` as due for removal. A failed write leaves the record; the next `RemoveKey`
/// finds the key gone and clears it.
pub(super) fn clear_pending_removal(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &Destination,
    key_id: &str,
) {
    let mut guard = shared.lock_unpoisoned();
    let mut next = guard.config.clone();
    let Some(target) = next.destinations.iter_mut().find(|d| d.id == dest.id) else {
        return;
    };
    if target
        .recovery_kit_pending_removal
        .as_ref()
        .is_none_or(|p| p.key_id != key_id)
    {
        return;
    }
    target.recovery_kit_pending_removal = None;
    if let Err(e) = guard.persist_config(next) {
        eprintln!(
            "kestic-daemon: the removed key of destination {} is still recorded: {e}",
            dest.id.as_str()
        );
    }
}

/// Records `entry` as the recovery kit of `dest`, with `pending` as the key due for removal, if
/// `dest` still points at the same repository.
fn record_kit(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &Destination,
    entry: &KeyEntry,
    pending: Option<PendingKeyRemoval>,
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
        if pending.is_some() {
            target.recovery_kit_pending_removal = pending;
        }
    }
    guard.persist_config(next).map_err(|e| {
        KesticServiceErr::KeyFlowFailed(
            KeyFlowCode::Failed,
            format!("the recovery kit could not be recorded: {e}"),
        )
    })
}

/// The key an earlier, unfinished kit flow of this daemon added to `dest` and did not record.
fn left_over_key(dir: &KeyRuntimeDir, dest: &Destination) -> Option<String> {
    dir.read_records()
        .into_iter()
        .find(|found| found.destination == dest.id)
        .and_then(|found| found.record)
        .filter(|record| {
            matches!(
                record.kind,
                FlowKind::CreateRecoveryKit | FlowKind::RenewRecoveryKit
            ) && !record.owner_runs()
        })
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
        let finished = match record {
            Some(rec) if rec.kind == FlowKind::ConnectRecoveryPassphrase => {
                config.destination(&found.destination).is_some()
            }
            Some(rec) => rec
                .new_id
                .as_deref()
                .is_some_and(|new_id| Some(new_id) == kit),
            None => false,
        };
        if finished {
            let _ = dir.remove_record(&found.destination);
            continue;
        }
        if record.is_some_and(|r| r.kind == FlowKind::ConnectRecoveryPassphrase) {
            eprintln!(
                "kestic-daemon: a connect key flow on destination {} was interrupted before completion",
                found.destination.as_str()
            );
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

/// Removes `key_id` from the repository of `dest_id`. Only the key recorded as due for removal
/// is accepted, by its full ID. The stored key stays and is proven right before the removal, and
/// the recorded kit, when listed, must stay listed. A key that is already gone only clears the
/// record.
pub(crate) fn remove_key_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &str,
    key_id: &str,
) -> Result<StatePublication, KesticServiceErr> {
    let id =
        DestinationId::parse(dest_id).map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
    let mut pending: Option<PendingKeyRemoval> = None;
    let (session, runtime_dir) = KeyFlowSession::open(shared, &id, |dest| {
        match &dest.recovery_kit_pending_removal {
            Some(recorded) if recorded.key_id == key_id => {
                pending = Some(recorded.clone());
                Ok(())
            }
            _ => Err(KesticServiceErr::InvalidInput(
                "only the key recorded as due for removal can be removed".to_owned(),
            )),
        }
    })?;
    let Some(pending) = pending else {
        return Err(KesticServiceErr::Internal(
            "no key due for removal".to_owned(),
        ));
    };
    let dest = &session.dest;
    let flow = session.flow(runtime_dir)?;
    let keys = flow.stored_keys().map_err(|e| key_flow_err(&e))?;
    let removal = if keys.get(key_id).is_none() {
        Ok(())
    } else {
        let Some((user_name, host_name)) = split_user_host(&pending.user_host) else {
            return Err(removal_refused(
                "the key due for removal has no recorded user and host".to_owned(),
            ));
        };
        let role = ExpectedRole::RecoveryKey {
            user_name,
            host_name,
            created: &pending.created,
        };
        let present: Vec<&str> = dest
            .recovery_kit_key_id
            .as_deref()
            .filter(|kit| keys.get(kit).is_some())
            .into_iter()
            .collect();
        flow.remove_pending_key(key_id, &role, &present)
    };
    settle_removal(shared, &flow, dest, key_id, removal).map_err(|e| key_flow_err(&e))?;
    Ok(shared.lock_unpoisoned().state_publication())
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
