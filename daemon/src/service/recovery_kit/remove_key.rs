// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! `RemoveKey`: removes the key a destination has recorded as due for removal, such as the key
//! of a previous recovery kit that a renewal could not remove.

use super::{KeyFlowSession, settle_removal, split_user_host};
use crate::service::error::KesticServiceErr;
use crate::service::state::DaemonCore;
use crate::service::state::summary::StatePublication;
use kestic_core::keys::flow::ExpectedRole;
use kestic_core::model::{DestinationId, PendingKeyRemoval};
use kestic_core::sync::LockUnpoisoned;
use std::sync::{Arc, Mutex};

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
    let keys = flow.stored_keys().map_err(|e| super::key_flow_err(&e))?;
    let removal = if keys.get(key_id).is_none() {
        Ok(())
    } else {
        let Some((user_name, host_name)) = split_user_host(&pending.user_host) else {
            return Err(super::removal_refused(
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
    settle_removal(shared, &flow, dest, key_id, removal).map_err(|e| super::key_flow_err(&e))?;
    Ok(shared.lock_unpoisoned().state_publication())
}
