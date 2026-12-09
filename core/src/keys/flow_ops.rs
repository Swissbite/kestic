// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! High-level recovery-kit and recovery-passphrase key workflows built on [`KeyFlow`].

use super::flow::{KeyFlow, RemovalGrant};
use super::flow_types::{
    AddAuth, DailyKeyChanged, DailyKeyConnected, ExpectedRole, KeyFlowError, KeyStep, ListResult,
    RecoveryKeyCreated, RecoveryKeyRenewed, RemovalRefusal, Staying, StayingAccess,
};
use crate::keys::files::FlowKind;
use crate::keys::list::{KeyEntry, KeyId, KeyList};
use crate::keys::runner::StepAccess;
use crate::keys::secret_text::SecretText;

impl KeyFlow<'_> {
    /// A new recovery key with `passphrase`, confirmed as stored safely: add (one retry when
    /// nothing was stored), prove, and remove duplicates of this flow. The flow record stays
    /// until the caller has recorded the key and calls [`Self::finish`]; a caller that cannot
    /// record it takes it back with [`Self::withdraw_added_key`].
    pub fn create_recovery_key(
        &self,
        passphrase: &SecretText,
        stored_safely: bool,
    ) -> Result<RecoveryKeyCreated, KeyFlowError> {
        let (entry, _grant) =
            self.add_recovery_key(passphrase, stored_safely, FlowKind::CreateRecoveryKit)?;
        Ok(RecoveryKeyCreated { entry })
    }

    /// Like [`Self::create_recovery_key`], for a key that replaces the recorded recovery key;
    /// the result permits [`Self::remove_old_recovery_key`] in this flow.
    pub fn renew_recovery_key(
        &self,
        passphrase: &SecretText,
        stored_safely: bool,
    ) -> Result<RecoveryKeyRenewed, KeyFlowError> {
        let (entry, grant) =
            self.add_recovery_key(passphrase, stored_safely, FlowKind::RenewRecoveryKit)?;
        Ok(RecoveryKeyRenewed { entry, grant })
    }

    fn add_recovery_key(
        &self,
        passphrase: &SecretText,
        stored_safely: bool,
        kind: FlowKind,
    ) -> Result<(KeyEntry, RemovalGrant), KeyFlowError> {
        if !stored_safely {
            return Err(KeyFlowError::NotConfirmed);
        }
        let added = self.add_key(passphrase, kind, 1)?;
        let proven = self.prove(&added, passphrase)?;
        let secured = self.confirm_recovery_kit(&added, stored_safely)?;
        let grant = RemovalGrant::new(&added, &proven, &secured).ok_or(
            KeyFlowError::RemovalRefused(RemovalRefusal::OtherDestination),
        )?;
        for duplicate in added.duplicates() {
            self.remove_key(
                &grant,
                duplicate.id.as_str(),
                &ExpectedRole::DuplicateOf(passphrase),
                &[Staying {
                    id: added.entry().id.clone(),
                    access: StayingAccess::Secret(passphrase),
                }],
                &[],
            )?;
            self.forget_added(duplicate.id.as_str());
        }
        // The stored Alltags key is untouched and still opens the repository.
        let stored_current = self.list_stored(KeyStep::ProveKey)?.current().id.clone();
        self.prove_with(stored_current.as_str(), StepAccess::Stored, &[passphrase])?;
        Ok((added.into_entry(), grant))
    }

    /// Removes `old`, the recovery key `renewed` replaces, with the role recorded for it: the
    /// stored key and the new recovery key (opened with `passphrase`) stay, and both are proven
    /// right before the removal.
    pub fn remove_old_recovery_key(
        &self,
        renewed: &RecoveryKeyRenewed,
        passphrase: &SecretText,
        old: &str,
        role: &ExpectedRole<'_>,
    ) -> Result<(), KeyFlowError> {
        let stored = self.list_stored(KeyStep::RemoveKey)?.current().id.clone();
        self.remove_key(
            &renewed.grant,
            old,
            role,
            &[
                Staying {
                    id: stored,
                    access: StayingAccess::Stored,
                },
                Staying {
                    id: renewed.entry.id.clone(),
                    access: StayingAccess::Secret(passphrase),
                },
            ],
            &[],
        )
    }

    /// Removes `target`, a recovery key recorded for a later removal, with the role recorded for
    /// it. The stored key stays and is proven right before the removal; every key in `present`
    /// must still be listed before and after it.
    pub fn remove_pending_key(
        &self,
        target: &str,
        role: &ExpectedRole<'_>,
        present: &[&str],
    ) -> Result<(), KeyFlowError> {
        let stored = self.list_stored(KeyStep::RemoveKey)?.current().id.clone();
        self.remove_checked(
            target,
            role,
            &[Staying {
                id: stored,
                access: StayingAccess::Stored,
            }],
            present,
            true,
        )
    }

    /// Lists the keys using `entered` directly, choosing `--password-file` (`via_env = false`) or
    /// `RESTIC_PASSWORD` (`via_env = true`).
    pub fn list_with_entered_password(
        &self,
        entered: &SecretText,
        via_env: bool,
    ) -> Result<KeyList, KeyFlowError> {
        let file = self.prepare_entered_file(entered, via_env)?;
        let access = Self::entered_step_access(file.as_ref(), entered);
        match self.list(access, None, KeyStep::ListKeys, &[entered])? {
            ListResult::Listed(list) => Ok(list),
            ListResult::WrongPassword => Err(KeyFlowError::StoredPasswordWrong),
        }
    }

    /// Adds a new everyday key with `new_daily` using `entered` (either `--password-file` or
    /// `RESTIC_PASSWORD` when `via_env` is true), proves both keys, stores only `new_daily`, and
    /// removes any duplicate keys created by retries of this flow.
    pub fn add_daily_key_with_entered_password(
        &self,
        entered: &SecretText,
        new_daily: &SecretText,
        via_env: bool,
    ) -> Result<DailyKeyConnected, KeyFlowError> {
        let rec_file = self.prepare_entered_file(entered, via_env)?;
        let access = Self::entered_step_access(rec_file.as_ref(), entered);
        let before = match self.list(access, None, KeyStep::ListKeys, &[entered])? {
            ListResult::Listed(list) => list,
            ListResult::WrongPassword => return Err(KeyFlowError::StoredPasswordWrong),
        };
        let recovery_entry = before.current().clone();
        let redact = [entered, new_daily];
        let auth = AddAuth {
            access,
            hint: Some(recovery_entry.id.as_str()),
            redact: &redact,
        };
        let added = self.add_key_with(
            auth,
            &before,
            new_daily,
            FlowKind::ConnectRecoveryPassphrase,
            1,
        )?;
        let proven = self.prove(&added, new_daily)?;
        self.prove_with(recovery_entry.id.as_str(), access, &redact)?;
        let secured = self.secure_stored(&added, new_daily)?;
        let grant = RemovalGrant::new(&added, &proven, &secured).ok_or(
            KeyFlowError::RemovalRefused(RemovalRefusal::OtherDestination),
        )?;
        for duplicate in added.duplicates() {
            self.remove_key(
                &grant,
                duplicate.id.as_str(),
                &ExpectedRole::DuplicateOf(new_daily),
                &[
                    Staying {
                        id: added.entry().id.clone(),
                        access: StayingAccess::Stored,
                    },
                    Staying {
                        id: recovery_entry.id.clone(),
                        access: StayingAccess::for_entered(entered, via_env),
                    },
                ],
                &[],
            )?;
            self.forget_added(duplicate.id.as_str());
        }
        Ok(DailyKeyConnected {
            entry: added.into_entry(),
            recovery_entry,
            grant,
        })
    }

    /// Withdraws any keys added by this flow using `entered` instead of the stored password
    /// (used when persisting a newly connected destination fails before completion).
    pub fn withdraw_added_key_with_entered_password(
        &self,
        entered: &SecretText,
        new_daily: &SecretText,
        via_env: bool,
    ) -> Result<(), KeyFlowError> {
        if !self.has_added_keys() {
            return Ok(());
        }
        let recovery_id = self
            .list_with_entered_password(entered, via_env)?
            .current()
            .id
            .clone();
        self.withdraw_with(
            &Staying {
                id: recovery_id,
                access: StayingAccess::for_entered(entered, via_env),
            },
            new_daily,
            false,
        )
    }

    /// Removes `target` as an old everyday key, proving `new_daily_id` and `recovery` (which may
    /// use file or `RESTIC_PASSWORD` access) right before removal.
    pub fn remove_old_daily_key_with_staying(
        &self,
        grant: &RemovalGrant,
        recovery: &Staying<'_>,
        new_daily_id: &KeyId,
        target: &str,
        role: &ExpectedRole<'_>,
    ) -> Result<(), KeyFlowError> {
        if !grant.belongs_to(self.destination_id()) {
            return Err(KeyFlowError::RemovalRefused(
                RemovalRefusal::OtherDestination,
            ));
        }
        self.remove_checked(
            target,
            role,
            &[
                Staying {
                    id: new_daily_id.clone(),
                    access: StayingAccess::Stored,
                },
                Staying {
                    id: recovery.id.clone(),
                    access: recovery.access,
                },
            ],
            &[],
            true,
        )
    }

    /// Adds a new everyday key with `new_password`, proves it directly with only `new_password`,
    /// stores and reads it back from the password store, and cleans up any duplicates created by
    /// retries of this flow.
    pub fn change_daily_password(
        &self,
        new_password: &SecretText,
    ) -> Result<DailyKeyChanged, KeyFlowError> {
        let added = self.add_key(new_password, FlowKind::ChangePassword, 1)?;
        let proven = self.prove(&added, new_password)?;
        let secured = self.secure_stored_replacing(&added, new_password)?;
        let grant = RemovalGrant::new(&added, &proven, &secured).ok_or(
            KeyFlowError::RemovalRefused(RemovalRefusal::OtherDestination),
        )?;
        for duplicate in added.duplicates() {
            match self.remove_key(
                &grant,
                duplicate.id.as_str(),
                &ExpectedRole::DuplicateOf(new_password),
                &[Staying {
                    id: added.entry().id.clone(),
                    access: StayingAccess::Stored,
                }],
                &[],
            ) {
                Ok(()) => self.forget_added(duplicate.id.as_str()),
                Err(KeyFlowError::StayingKeyLost) => return Err(KeyFlowError::StayingKeyLost),
                Err(_) => {}
            }
        }
        Ok(DailyKeyChanged {
            entry: added.into_entry(),
            grant,
        })
    }

    /// Removes `old` after [`Self::change_daily_password`] secured the new everyday key in the
    /// password store: proves the new stored key right before removal, checks fresh `key list`
    /// and role (`OldDailyKey`), protects every key in `present` (e.g. recorded recovery kit),
    /// and verifies `old` is gone and all staying/present keys remain.
    pub fn remove_old_daily_key_after_change(
        &self,
        changed: &DailyKeyChanged,
        old: &KeyEntry,
        present: &[&str],
    ) -> Result<(), KeyFlowError> {
        let role = ExpectedRole::OldDailyKey {
            owner: &old.owner,
            created: &old.created,
        };
        self.remove_key(
            &changed.grant,
            old.id.as_str(),
            &role,
            &[Staying {
                id: changed.entry.id.clone(),
                access: StayingAccess::Stored,
            }],
            present,
        )
    }
}
