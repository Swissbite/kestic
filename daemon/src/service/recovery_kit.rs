// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The recovery kit of a destination: creating and renewing it through the key flow of
//! `kestic-core`, removing a key due for removal (`RemoveKey`), and the key-flow files the daemon looks at
//! when it starts.

use super::destination::availability::DestinationClaimGuard;
use super::destination::connect::clear_offers_for;
use super::error::KesticServiceErr;
use super::removable::{maybe_emit_removable_safe_notice, probe_and_apply_removable_if_tracked};
use super::state::summary::StatePublication;
use super::state::{DaemonCore, ResticDeps};
use crate::removable_drives::RemovableDirGuard;
use kestic_core::keys::files::{FlowKind, FlowRecord, KeyRuntimeDir};
use kestic_core::keys::flow::{ExpectedRole, KeyFlow, KeyFlowDeps, KeyFlowError, KeyFlowLimits};
use kestic_core::keys::list::{KeyEntry, KeyList};
use kestic_core::keys::recovery_kit::TestKitOutcome;
use kestic_core::keys::recovery_kit::{
    KitReplaceError, OldKit, kit_still_applies, kit_to_replace, password_problem, refuse_unseen_kit,
};
use kestic_core::keys::secret_text::SecretText;
use kestic_core::model::{ActiveRecoveryKit, Destination, DestinationId, PendingKeyRemoval};
use kestic_core::provider::{ResolvedRestic, resolve_and_check_in};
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
        KeyFlowError::NotAdded | KeyFlowError::ReadOnlyRepository(_) => KeyFlowCode::NotAdded,
        KeyFlowError::Unverifiable { .. } => KeyFlowCode::Unverifiable,
        KeyFlowError::ProofFailed => KeyFlowCode::ProofFailed,
        KeyFlowError::SecretNotSecured(_) => KeyFlowCode::SecretNotSecured,
        KeyFlowError::RemovalRefused(_) => KeyFlowCode::RemovalRefused,
        KeyFlowError::NotRemoved => KeyFlowCode::NotRemoved,
        KeyFlowError::StayingKeyLost => KeyFlowCode::StayingKeyLost,
        KeyFlowError::SecretStoreLocked(msg) => {
            return KesticServiceErr::SecretStoreLocked(msg.clone());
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
        core.claims.key_flow_destinations.insert(id.clone());
        Self {
            shared: Arc::clone(shared),
            dest_id: id.clone(),
        }
    }
}

impl Drop for KeyFlowMark {
    fn drop(&mut self) {
        let (has_pending_restore, has_queued_backups, has_pending_safe_notice, pub_state) = {
            let mut guard = self.shared.lock_unpoisoned();
            guard.claims.key_flow_destinations.remove(&self.dest_id);
            let pending_restore = guard
                .ephemeral
                .pending_restores
                .iter()
                .any(|p| p.run.destination_id() == &self.dest_id);
            let queued_backups = !guard.ephemeral.queued_backups.is_empty();
            let pending_safe_notice = guard
                .ephemeral
                .pending_removable_safe_notice
                .contains(&self.dest_id);
            let pub_state = (!guard.stopping()).then(|| guard.state_publication());
            (
                pending_restore,
                queued_backups,
                pending_safe_notice,
                pub_state,
            )
        };
        if let Some(pub_state) = pub_state {
            pub_state.publish();
        }
        if has_pending_restore || has_queued_backups {
            let shared = Arc::clone(&self.shared);
            let dest_id = self.dest_id.clone();
            std::thread::spawn(move || {
                if has_pending_restore {
                    super::restore::runner::start_pending_restores(&shared, &dest_id);
                }
                if has_queued_backups {
                    super::destination::availability::drain_queued_backups_async(&shared);
                }
                maybe_emit_removable_safe_notice(&shared, &dest_id);
            });
        } else if has_pending_safe_notice {
            maybe_emit_removable_safe_notice(&self.shared, &self.dest_id);
        }
    }
}

impl DaemonCore {
    /// A destination whose keys a key flow changes stays as it is until the flow has ended.
    pub(super) fn refuse_while_key_flow(&self, id: &DestinationId) -> Result<(), KesticServiceErr> {
        self.claims.refuse_while_key_flow(id)
    }
}

/// What a key flow on one destination holds while it runs: the destination as it was at the
/// start, the removable directory guard (dropped first so no FD remains open when claims drop),
/// the claim that keeps runs and other key flows off it, and the checked restic binary.
pub(in crate::service) struct KeyFlowSession {
    pub(in crate::service) dest: Destination,
    deps: ResticDeps,
    resolved: ResolvedRestic,
    _dir_guard: RemovableDirGuard,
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
        let (mut dest, deps, claim) = {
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
            guard.claims.refuse_while_mounted(id)?;
            guard.refuse_while_key_flow(id)?;
            guard.claims.refuse_while_kit_testing(id)?;
            guard.refuse_while_meta(&dest)?;
            let claim = guard.claim_destination(shared, &dest, false)?;
            let claim = (claim, KeyFlowMark::new(&mut guard, shared, id));
            (dest, guard.restic_deps(), claim)
        };
        let dir_guard =
            probe_and_apply_removable_if_tracked(shared, &mut dest, deps.clock.now_unix_secs())?;
        let resolved = resolve_and_check_in(&deps.provider, deps.program_search_path.as_deref())
            .map_err(|e| super::error::map_provider_err(&e))?;
        lease.bind(&resolved.binary);
        let runtime_dir =
            KeyRuntimeDir::open(deps.runtime_dir.as_deref().map(std::path::Path::as_os_str))
                .map_err(|e| key_flow_err(&e.into()))?;
        let session = Self {
            dest,
            deps,
            resolved,
            _dir_guard: dir_guard,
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

fn removal_refused(message: String) -> KesticServiceErr {
    KesticServiceErr::KeyFlowFailed(KeyFlowCode::RemovalRefused, message)
}

fn map_replace_err(err: KitReplaceError) -> KesticServiceErr {
    match err {
        KitReplaceError::OldKitPending(key_id) => KesticServiceErr::KeyFlowFailed(
            KeyFlowCode::OldKitPending,
            format!("key {key_id} is still due for removal"),
        ),
        KitReplaceError::MissingKitMetadata => removal_refused(
            "the recorded recovery kit has no user, host or creation time".to_owned(),
        ),
        KitReplaceError::RemovalRefused(refusal) => removal_refused(format!(
            "the recorded recovery kit cannot be replaced: {refusal:?}"
        )),
    }
}

/// The recovery key a new kit replaces: the recorded kit when it is listed, else nothing (a new
/// kit is then created as the first one). Refused before any key is added when a key is still
/// due for removal, or when the recorded key could not be removed afterwards.
fn select_kit_to_replace(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &Destination,
    keys: &KeyList,
) -> Result<Option<OldKit>, KesticServiceErr> {
    let pending = shared
        .lock_unpoisoned()
        .config
        .destination(&dest.id)
        .and_then(|d| d.pending_kit_removal().cloned());
    kit_to_replace(dest, keys, pending.as_ref()).map_err(map_replace_err)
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
fn check_unseen_kit(dest: &Destination, replaces_key_id: &str) -> Result<(), KesticServiceErr> {
    refuse_unseen_kit(dest, replaces_key_id).map_err(|err| {
        KesticServiceErr::KeyFlowFailed(
            KeyFlowCode::KitExists,
            format!(
                "the caller meant to replace kit {:?}, but kit {:?} is recorded",
                err.expected, err.recorded
            ),
        )
    })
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
        check_unseen_kit(dest, &request.replaces_key_id)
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
    let result = match select_kit_to_replace(shared, dest, &keys)? {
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
    drop(flow);
    drop(session);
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
    let removal = flow.remove_old_recovery_key(&renewed, passphrase, old.id.as_str(), &old.role());
    settle_removal(shared, flow, dest, old.id.as_str(), removal).map_err(|e| match e {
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
fn settle_removal(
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
fn clear_pending_removal(shared: &Arc<Mutex<DaemonCore>>, dest: &Destination, key_id: &str) {
    let mut guard = shared.lock_unpoisoned();
    let mut next = guard.config.clone();
    let Some(target) = next.destinations.iter_mut().find(|d| d.id == dest.id) else {
        return;
    };
    if target
        .pending_kit_removal()
        .is_none_or(|p| p.key_id.as_str() != key_id)
    {
        return;
    }
    target.clear_pending_kit_removal();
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
        target.set_active_recovery_kit(
            ActiveRecoveryKit {
                key_id: entry.id.clone(),
                created: Some(entry.created.clone()),
                owner: Some(entry.owner.clone()),
            },
            pending,
        );
    }
    guard.persist_config(next).map_err(|e| {
        KesticServiceErr::KeyFlowFailed(
            KeyFlowCode::Failed,
            format!("the recovery kit could not be recorded: {e}"),
        )
    })?;
    let mut ds = guard.load_destination_maintenance_state(&dest.id);
    if ds.recovery_kit_tested_at.is_some() || ds.recovery_kit_tested_key_id.is_some() {
        ds.recovery_kit_tested_at = None;
        ds.recovery_kit_tested_key_id = None;
        let _ = guard.store_destination_maintenance_state(&dest.id, &ds);
    }
    Ok(())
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
        .filter(|new_id| Some(new_id.as_str()) != dest.recovery_kit_key())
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
    match current.pending_kit_removal() {
        Some(pending) if pending.key_id == entry.id => return true,
        Some(_) => return false,
        None if !kit_still_applies(dest, Some(current)) => return false,
        None => {}
    }
    let mut next = guard.config.clone();
    if let Some(target) = next.destinations.iter_mut().find(|d| d.id == dest.id) {
        target.set_pending_kit_removal(PendingKeyRemoval {
            key_id: entry.id.clone(),
            owner: entry.owner.clone(),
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
            "kestic-daemon: the key added for the recovery kit of destination {} could not be removed ({})",
            dest.id.as_str(),
            e.kind_name()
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
pub(super) fn inspect_key_flow_files(shared: &Arc<Mutex<DaemonCore>>) {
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
            .and_then(Destination::recovery_kit_key);
        let finished = match record {
            Some(rec) if rec.kind == FlowKind::ConnectRecoveryPassphrase => {
                config.destination(&found.destination).is_some()
            }
            Some(rec) if rec.kind == FlowKind::ChangePassword => false,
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
        if record.is_some_and(|r| r.kind == FlowKind::ChangePassword) {
            eprintln!(
                "kestic-daemon: a password change key flow on destination {} was interrupted before completion",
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

/// Collects the keys recorded on `dest` that are listed in `keys` and must stay intact while
/// `removing_id` is removed: the active recovery kit key as well as any parallel pending-removal
/// slot that belongs to another key.
pub(super) fn present_staying_keys<'a>(
    dest: &'a Destination,
    keys: &KeyList,
    removing_id: &str,
) -> Vec<&'a str> {
    let mut staying = Vec::new();
    for id in [
        dest.recovery_kit_key(),
        dest.pending_kit_removal().map(|p| p.key_id.as_str()),
        dest.daily_key_pending_removal
            .as_ref()
            .map(|p| p.key_id.as_str()),
    ]
    .into_iter()
    .flatten()
    {
        if id != removing_id && keys.get(id).is_some() && !staying.contains(&id) {
            staying.push(id);
        }
    }
    staying
}

/// Which pending-removal slot `RemoveKey` is cleaning up.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PendingSlot {
    RecoveryKit,
    DailyKey,
}

/// Removes `key_id` from the repository of `dest_id`. Only a key recorded as due for removal
/// (`recovery_kit_pending_removal` or `daily_key_pending_removal`) is accepted, by its full ID.
/// The stored key stays and is proven right before the removal, and the recorded kit, when listed,
/// must stay listed. A key that is already gone only clears its record.
pub(crate) fn remove_key_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &str,
    key_id: &str,
) -> Result<StatePublication, KesticServiceErr> {
    let id =
        DestinationId::parse(dest_id).map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
    let mut pending: Option<(PendingSlot, PendingKeyRemoval)> = None;
    let (session, runtime_dir) = KeyFlowSession::open(shared, &id, |dest| {
        if let Some(recorded) = dest.pending_kit_removal()
            && recorded.key_id.as_str() == key_id
        {
            pending = Some((PendingSlot::RecoveryKit, recorded.clone()));
            Ok(())
        } else if let Some(recorded) = &dest.daily_key_pending_removal
            && recorded.key_id.as_str() == key_id
            && dest.recovery_kit_key() != Some(key_id)
        {
            pending = Some((PendingSlot::DailyKey, recorded.clone()));
            Ok(())
        } else {
            Err(KesticServiceErr::InvalidInput(
                "only the key recorded as due for removal can be removed".to_owned(),
            ))
        }
    })?;
    let Some((slot, pending)) = pending else {
        return Err(KesticServiceErr::Internal(
            "no key due for removal".to_owned(),
        ));
    };
    let dest = &session.dest;
    let flow = session.flow(runtime_dir)?;
    let keys = flow.stored_keys().map_err(|e| key_flow_err(&e))?;
    let removal = if keys.get(key_id).is_none() {
        Ok(())
    } else if slot == PendingSlot::DailyKey && keys.current().id.as_str() == key_id {
        super::change_password::clear_daily_pending_removal(shared, dest, key_id);
        drop(flow);
        drop(session);
        let pub_state = shared.lock_unpoisoned().state_publication();
        pub_state.publish();
        return Err(removal_refused(
            "the recorded key is currently active and cannot be removed".to_owned(),
        ));
    } else {
        let role = match slot {
            PendingSlot::RecoveryKit => ExpectedRole::RecoveryKey {
                owner: &pending.owner,
                created: &pending.created,
            },
            PendingSlot::DailyKey => ExpectedRole::OldDailyKey {
                owner: &pending.owner,
                created: &pending.created,
            },
        };
        let present = present_staying_keys(dest, &keys, key_id);
        flow.remove_pending_key(key_id, &role, &present)
    };
    match slot {
        PendingSlot::RecoveryKit => {
            settle_removal(shared, &flow, dest, key_id, removal).map_err(|e| key_flow_err(&e))?;
        }
        PendingSlot::DailyKey => {
            let gone = match &removal {
                Ok(()) => true,
                Err(KeyFlowError::StayingKeyLost) => false,
                Err(_) => flow.stored_keys().is_ok_and(|k| k.get(key_id).is_none()),
            };
            if gone {
                super::change_password::clear_daily_pending_removal(shared, dest, key_id);
            } else {
                removal.map_err(|e| key_flow_err(&e))?;
            }
        }
    }
    drop(flow);
    drop(session);
    Ok(shared.lock_unpoisoned().state_publication())
}

/// Marks a destination as having an active `TestRecoveryKit` call until released or dropped.
struct KitTestMark {
    shared: Arc<Mutex<DaemonCore>>,
    dest_id: DestinationId,
    armed: bool,
}

impl KitTestMark {
    fn new(core: &mut DaemonCore, shared: &Arc<Mutex<DaemonCore>>, id: &DestinationId) -> Self {
        core.claims.kit_testing_destinations.insert(id.clone());
        Self {
            shared: Arc::clone(shared),
            dest_id: id.clone(),
            armed: true,
        }
    }

    /// Removes the mark under the already-held `DaemonCore` lock and disarms `Drop` so a later
    /// concurrent `TestRecoveryKit` on the same destination keeps its own mark.
    fn release(&mut self, core: &mut DaemonCore) {
        if self.armed {
            self.armed = false;
            core.claims.kit_testing_destinations.remove(&self.dest_id);
        }
    }
}

impl Drop for KitTestMark {
    fn drop(&mut self) {
        if self.armed {
            let pub_state = {
                let mut guard = self.shared.lock_unpoisoned();
                guard.claims.kit_testing_destinations.remove(&self.dest_id);
                (!guard.stopping()).then(|| guard.state_publication())
            };
            if let Some(pub_state) = pub_state {
                pub_state.publish();
            }
            maybe_emit_removable_safe_notice(&self.shared, &self.dest_id);
        }
    }
}

/// Verifies an entered recovery kit passphrase without storing it or touching the password store
/// for the repository password (`TestRecoveryKit`).
pub(crate) fn test_recovery_kit_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &str,
    passphrase: SecretText,
) -> Result<
    (
        crate::dbus_api::TestRecoveryKitResultDto,
        Option<StatePublication>,
    ),
    KesticServiceErr,
> {
    use kestic_core::destination::credentials::BackendCredentials;
    use kestic_core::keys::recovery_kit::{
        TestRecoveryKitDeps, run_test_recovery_kit, validate_test_kit_passphrase,
    };
    use kestic_core::secrets::SecretError;

    let id =
        DestinationId::parse(dest_id).map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
    validate_test_kit_passphrase(&passphrase)
        .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;

    let mut lease = ResticBinaryGate::global().read();
    let (mut dest, expected_kit_id, deps, mut mark) = {
        let mut guard = shared.lock_unpoisoned();
        if guard.stopping() {
            return Err(KesticServiceErr::Internal(
                super::state::STOPPING.to_string(),
            ));
        }
        let dest = guard
            .config
            .destination(&id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(dest_id.to_owned()))?;
        let Some(expected_kit_id) = dest.recovery_kit_key().map(str::to_owned) else {
            return Err(KesticServiceErr::InvalidInput(
                "the destination has no active recovery kit".to_owned(),
            ));
        };
        guard.refuse_while_key_flow(&id)?;
        guard.claims.refuse_while_kit_testing(&id)?;
        if guard.claims.has_exclusive_run(&id) {
            return Err(KesticServiceErr::AlreadyRunning(format!(
                "an exclusive operation is already active on destination {id}"
            )));
        }
        let mark = KitTestMark::new(&mut guard, shared, &id);
        (dest, expected_kit_id, guard.restic_deps(), mark)
    };

    // Declared after `mark` so on any early `?` return `dir_guard` drops before `KitTestMark::drop`.
    let dir_guard =
        probe_and_apply_removable_if_tracked(shared, &mut dest, deps.clock.now_unix_secs())?;
    let resolved = resolve_and_check_in(&deps.provider, deps.program_search_path.as_deref())
        .map_err(|e| super::error::map_provider_err(&e))?;
    lease.bind(&resolved.binary);
    let runtime_dir =
        KeyRuntimeDir::open(deps.runtime_dir.as_deref().map(std::path::Path::as_os_str))
            .map_err(|e| key_flow_err(&e.into()))?;

    // Never touch SecretStore unless the destination's backend requires credentials.
    let backend = if dest.kind.backend_secret_slots().is_empty() {
        BackendCredentials::none()
    } else {
        BackendCredentials::load_stored(&dest, deps.secret_store.as_ref()).map_err(
            |err| match err {
                SecretError::LockedOrPromptRequired(msg) => {
                    KesticServiceErr::SecretStoreLocked(msg)
                }
                other => KesticServiceErr::Internal(other.to_string()),
            },
        )?
    };

    let limits = KeyFlowLimits::default();
    let outcome = run_test_recovery_kit(
        &TestRecoveryKitDeps {
            resolved: &resolved,
            kestic_binary: &deps.kestic_binary,
            runtime_dir: &runtime_dir,
            ssh_config: deps.ssh_config.as_deref(),
            limit: limits.check,
            kill_grace: limits.kill_grace,
        },
        &dest,
        &backend,
        &expected_kit_id,
        &passphrase,
    );
    drop(passphrase);
    drop(dir_guard);
    let (dto, publication) =
        finish_test_recovery_kit_outcome(shared, &dest, expected_kit_id, outcome, &mut mark)?;
    drop(mark);
    drop(lease);
    // Publish `StatusChanged(busy == false)` strictly before emitting any deferred safe-removal
    // notice so listeners always observe the idle state first.
    if let Some(pub_state) = publication {
        pub_state.publish();
    }
    maybe_emit_removable_safe_notice(shared, &dest.id);
    Ok((dto, None))
}

fn finish_test_recovery_kit_outcome(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &Destination,
    expected_kit_id: String,
    outcome: TestKitOutcome,
    mark: &mut KitTestMark,
) -> Result<
    (
        crate::dbus_api::TestRecoveryKitResultDto,
        Option<StatePublication>,
    ),
    KesticServiceErr,
> {
    use kestic_i18n::codes::TestRecoveryKitStatus;

    let (dto, publication) = match outcome {
        TestKitOutcome::Matched { matched_key_id } => {
            let mut guard = shared.lock_unpoisoned();
            let current = guard.config.destination(&dest.id);
            let still_matches = kit_still_applies(dest, current)
                && current.and_then(Destination::recovery_kit_key)
                    == Some(expected_kit_id.as_str());
            let tested_at_unix = if still_matches {
                let now = guard.clock.now_utc();
                let mut ds = guard.load_destination_maintenance_state(&dest.id);
                ds.recovery_kit_tested_at = Some(now);
                ds.recovery_kit_tested_key_id = Some(expected_kit_id);
                match guard.store_destination_maintenance_state(&dest.id, &ds) {
                    Ok(()) => Some(now.unix_timestamp()),
                    Err(err) => {
                        eprintln!(
                            "kestic-daemon: failed to persist recovery kit test timestamp for {}: {err}",
                            dest.id
                        );
                        None
                    }
                }
            } else {
                None
            };
            mark.release(&mut guard);
            let publication = (!guard.stopping()).then(|| guard.state_publication());
            (
                crate::dbus_api::TestRecoveryKitResultDto {
                    status: TestRecoveryKitStatus::Matched,
                    matched_key_id: Some(matched_key_id.as_str().to_owned()),
                    tested_at_unix,
                    error_kind: None,
                    error_detail: None,
                },
                publication,
            )
        }
        TestKitOutcome::OtherKey { matched_key_id } => {
            let mut guard = shared.lock_unpoisoned();
            mark.release(&mut guard);
            let publication = (!guard.stopping()).then(|| guard.state_publication());
            (
                crate::dbus_api::TestRecoveryKitResultDto {
                    status: TestRecoveryKitStatus::OtherKey,
                    matched_key_id: Some(matched_key_id.as_str().to_owned()),
                    tested_at_unix: None,
                    error_kind: None,
                    error_detail: None,
                },
                publication,
            )
        }
        TestKitOutcome::WrongPassword => {
            let mut guard = shared.lock_unpoisoned();
            mark.release(&mut guard);
            let publication = (!guard.stopping()).then(|| guard.state_publication());
            (
                crate::dbus_api::TestRecoveryKitResultDto {
                    status: TestRecoveryKitStatus::WrongPassword,
                    matched_key_id: None,
                    tested_at_unix: None,
                    error_kind: None,
                    error_detail: None,
                },
                publication,
            )
        }
        TestKitOutcome::Error { error_kind, detail } => {
            let mut guard = shared.lock_unpoisoned();
            mark.release(&mut guard);
            let publication = (!guard.stopping()).then(|| guard.state_publication());
            (
                crate::dbus_api::TestRecoveryKitResultDto {
                    status: TestRecoveryKitStatus::Error,
                    matched_key_id: None,
                    tested_at_unix: None,
                    error_kind: Some(error_kind),
                    error_detail: Some(detail),
                },
                publication,
            )
        }
        TestKitOutcome::RuntimeDir(err) => {
            return Err(key_flow_err(&err.into()));
        }
    };
    Ok((dto, publication))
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
                guard.ephemeral.pending_restores.is_empty()
                    && guard.ephemeral.queued_backups.is_empty()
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
            let (_dto, pub_opt) = finish_test_recovery_kit_outcome(
                &shared,
                &dest,
                kit_id.to_owned(),
                outcome,
                &mut mark,
            )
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
}
