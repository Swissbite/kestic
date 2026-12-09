// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Changing a destination's repository password through the key write path (`KeyFlow`).

use super::destination::connect::clear_offers_for;
use super::error::KesticServiceErr;
use super::recovery_kit::{KeyFlowSession, key_flow_err};
use super::state::DaemonCore;
use super::state::summary::StatePublication;
use kestic_core::keys::files::{FlowKind, KeyRuntimeDir};
use kestic_core::keys::flow::{KeyFlow, KeyFlowError};
use kestic_core::keys::list::KeyList;
use kestic_core::keys::recovery_kit::{kit_still_applies, password_problem};
use kestic_core::keys::secret_text::SecretText;
use kestic_core::model::{Destination, DestinationId, PendingKeyRemoval};
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::KeyFlowCode;
use std::sync::{Arc, Mutex};

/// Changes the everyday repository password of `dest_id` to `new_password` using the
/// crash-safe key write path:
/// 1. Validate `new_password` before claims/restic.
/// 2. Claim destination exclusively (`read_only` / `password_via_env` refused before restic).
/// 3. Verify stored password, ensure current key is not the recovery kit, and ensure no
///    unresolved old daily key is still pending removal.
/// 4. Add new key, verify access strictly with `new_password`, and update + read back the Secret
///    Service BEFORE any `key remove`.
/// 5. Persist `daily_key_pending_removal = Some(old)`, reset metadata snapshots and clear
///    `OldDailyKeyOffer` tokens, then remove only `old` (never touching recovery kit or other
///    computers' keys).
pub(crate) fn change_repository_password_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &str,
    new_password: SecretText,
) -> Result<StatePublication, KesticServiceErr> {
    let id =
        DestinationId::parse(dest_id).map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
    if let Some(problem) = password_problem(&new_password) {
        return Err(KesticServiceErr::InvalidPassword(format!(
            "the password cannot be used: {problem:?}"
        )));
    }
    let (session, runtime_dir) = KeyFlowSession::open(shared, &id, |dest| {
        if dest.password_via_env {
            return Err(KesticServiceErr::KeyFlowFailed(
                KeyFlowCode::PasswordViaEnv,
                "password is passed via environment variable; change it via the shell path"
                    .to_owned(),
            ));
        }
        Ok(())
    })?;
    let dest = &session.dest;
    let left_over = left_over_change_key(&runtime_dir, dest);
    let flow = session.flow(runtime_dir)?;
    let keys_before = flow.stored_keys().map_err(|e| key_flow_err(&e))?;
    check_or_clear_pending_daily_key(shared, dest, &keys_before)?;
    if let Some(recorded_id) =
        record_left_over_if_present(shared, dest, left_over.as_deref(), &keys_before)?
    {
        drop(flow);
        drop(session);
        let pub_state = shared.lock_unpoisoned().state_publication();
        pub_state.publish();
        return Err(KesticServiceErr::KeyFlowFailed(
            KeyFlowCode::OldDailyKeyPending,
            format!("key {recorded_id} is still due for removal"),
        ));
    }

    let old_entry = keys_before.current().clone();
    if dest.recovery_kit_key() == Some(old_entry.id.as_str()) {
        return Err(KesticServiceErr::KeyFlowFailed(
            KeyFlowCode::RemovalRefused,
            "the current key is recorded as the recovery kit".to_owned(),
        ));
    }

    let changed = match flow.change_daily_password(&new_password) {
        Ok(changed) => changed,
        Err(err) => {
            take_back_change_key(shared, &flow, dest, &new_password);
            return Err(key_flow_err(&err));
        }
    };
    drop(new_password);

    // The new password is now active in the password store. Persist `old_entry` as due for
    // removal BEFORE running `key remove` so a crash during removal never loses track of it.
    let pending_old = PendingKeyRemoval {
        key_id: old_entry.id.clone(),
        owner: old_entry.owner.clone(),
        created: old_entry.created.clone(),
    };
    let persisted = record_daily_pending_removal(shared, dest, pending_old);
    clear_offers_for(&mut shared.lock_unpoisoned(), &id);
    super::meta::reset_destination(shared, &dest.id);

    let present =
        super::recovery_kit::present_staying_keys(dest, &keys_before, old_entry.id.as_str());
    let has_leftover_duplicates = flow
        .added_keys()
        .iter()
        .any(|entry| entry.id != changed.entry.id);
    let removal = flow.remove_old_daily_key_after_change(&changed, &old_entry, &present);
    settle_daily_removal(shared, &flow, dest, old_entry.id.as_str(), removal).map_err(|err| {
        match err {
            KeyFlowError::StayingKeyLost => key_flow_err(&err),
            other => {
                if persisted && !has_leftover_duplicates {
                    let _ = flow.finish();
                }
                KesticServiceErr::KeyFlowFailed(
                    KeyFlowCode::OldDailyKeyKept,
                    format!(
                        "the new password is active; key {} is still due for removal: {other}",
                        old_entry.id
                    ),
                )
            }
        }
    })?;

    if !has_leftover_duplicates && let Err(e) = flow.finish() {
        eprintln!("kestic-daemon: could not remove the key flow record: {e}");
    }
    drop(flow);
    drop(session);
    Ok(shared.lock_unpoisoned().state_publication())
}

/// Checks `daily_key_pending_removal` against `keys_before`: clears stale entries that are no
/// longer listed or have become `current` again (e.g. after `UpdateDestinationPassword`), and
/// refuses with `OldDailyKeyPending` while an old everyday key is still unresolved.
fn check_or_clear_pending_daily_key(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &Destination,
    keys_before: &KeyList,
) -> Result<(), KesticServiceErr> {
    let pending = shared
        .lock_unpoisoned()
        .config
        .destination(&dest.id)
        .and_then(|d| d.daily_key_pending_removal.clone());
    let Some(pending) = pending else {
        return Ok(());
    };
    if keys_before.get(pending.key_id.as_str()).is_none()
        || keys_before.current().id == pending.key_id
    {
        clear_daily_pending_removal(shared, dest, pending.key_id.as_str());
        return Ok(());
    }
    Err(KesticServiceErr::KeyFlowFailed(
        KeyFlowCode::OldDailyKeyPending,
        format!("key {} is still due for removal", pending.key_id),
    ))
}

fn left_over_change_key(dir: &KeyRuntimeDir, dest: &Destination) -> Option<String> {
    dir.read_records()
        .into_iter()
        .find(|found| found.destination == dest.id)
        .and_then(|found| found.record)
        .filter(|record| record.kind == FlowKind::ChangePassword && !record.owner_runs())
        .and_then(|record| record.new_id)
        .filter(|new_id| Some(new_id.as_str()) != dest.recovery_kit_key())
}

fn record_left_over_if_present(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &Destination,
    left_over: Option<&str>,
    keys_before: &KeyList,
) -> Result<Option<String>, KesticServiceErr> {
    let Some(entry) = left_over
        .and_then(|left| keys_before.get(left))
        .filter(|entry| !entry.current)
    else {
        return Ok(None);
    };
    let pending = PendingKeyRemoval {
        key_id: entry.id.clone(),
        owner: entry.owner.clone(),
        created: entry.created.clone(),
    };
    if !record_daily_pending_removal(shared, dest, pending) {
        return Err(KesticServiceErr::KeyFlowFailed(
            KeyFlowCode::Failed,
            format!(
                "an earlier password change left key {} in the repository and it could not be recorded",
                entry.id
            ),
        ));
    }
    Ok(Some(entry.id.as_str().to_owned()))
}

fn record_daily_pending_removal(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &Destination,
    pending: PendingKeyRemoval,
) -> bool {
    let mut guard = shared.lock_unpoisoned();
    let Some(current) = guard.config.destination(&dest.id) else {
        return false;
    };
    match &current.daily_key_pending_removal {
        Some(existing) if existing.key_id == pending.key_id => return true,
        Some(_) => return false,
        None if !kit_still_applies(dest, Some(current)) => return false,
        None => {}
    }
    let mut next = guard.config.clone();
    if let Some(target) = next.destinations.iter_mut().find(|d| d.id == dest.id) {
        target.daily_key_pending_removal = Some(pending);
    }
    guard.persist_config(next).is_ok()
}

pub(super) fn clear_daily_pending_removal(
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
        .daily_key_pending_removal
        .as_ref()
        .is_none_or(|p| p.key_id.as_str() != key_id)
    {
        return;
    }
    target.daily_key_pending_removal = None;
    if let Err(e) = guard.persist_config(next) {
        eprintln!(
            "kestic-daemon: the removed everyday key of destination {} is still recorded: {e}",
            dest.id.as_str()
        );
    }
}

fn settle_daily_removal(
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
        clear_daily_pending_removal(shared, dest, key_id);
        return Ok(());
    }
    removal
}

fn take_back_change_key(
    shared: &Arc<Mutex<DaemonCore>>,
    flow: &KeyFlow<'_>,
    dest: &Destination,
    new_password: &SecretText,
) {
    if flow.added_key().is_none() {
        return;
    }
    if let Err(e) = flow.withdraw_added_key(new_password) {
        eprintln!(
            "kestic-daemon: the key added for password change on destination {} could not be removed ({})",
            dest.id.as_str(),
            e.kind_name()
        );
    }
    let left = flow.added_keys();
    let recorded = match left.as_slice() {
        [] => true,
        [entry] => record_daily_pending_removal(
            shared,
            dest,
            PendingKeyRemoval {
                key_id: entry.id.clone(),
                owner: entry.owner.clone(),
                created: entry.created.clone(),
            },
        ),
        _ => false,
    };
    if !recorded {
        eprintln!(
            "kestic-daemon: destination {} keeps an unrecorded key of a password change that did not finish",
            dest.id.as_str()
        );
        return;
    }
    if let Err(e) = flow.finish() {
        eprintln!("kestic-daemon: could not remove the key flow record: {e}");
    }
}
