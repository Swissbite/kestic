// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The key write path: adding and removing restic keys without ever losing access to the
//! backups. Every flow that changes keys goes through [`KeyFlow`], which enforces five rules:
//!
//! 1. A key is added before any key is removed: [`KeyFlow::remove_key`] needs a
//!    [`RemovalGrant`], which only exists after [`KeyFlow::add_key`] of the same flow.
//! 2. The new key is proven with a real `restic snapshots` before anything is removed
//!    ([`KeyFlow::prove`]).
//! 3. The new password is secured first: stored and read back from the password store, or the
//!    recovery kit confirmed as «sicher aufbewahrt» ([`NewSecretSecured`]).
//! 4. Right before `key remove`, a fresh `key list` must show the target with its full ID and
//!    expected role, and the target must not be the key Kestic opens the repository with.
//! 5. A key that stays is proven with `snapshots` in the same removal call.
//!
//! A key's identity is tested with `key list --key-hint <id>`: restic marks `<id>` as
//! `current` exactly when that key opens with the given password. No key may already have the
//! new password, so every key that opens with it after `key add` comes from this flow. After
//! every `key add` attempt, also a failed or killed one, a reconciliation finds out what restic
//! stored before anything else happens.

use super::flow_types::{AddAttempt, AddAuth, ListResult, needs_env_over_file};
use crate::destination::credentials::BackendCredentials;
use crate::destination::local::is_local_repo_unwritable;
use crate::keys::files::{FlowKind, FlowRecord, KeyFilesError, PasswordFile};
use crate::keys::list::{KeyEntry, KeyId, KeyList, created_plausible, is_full_key_id};
use crate::keys::recovery_kit::password_problem;
use crate::keys::runner::{StepAccess, StepOutput, run_step};
use crate::keys::secret_text::SecretText;
use crate::model::{Destination, DestinationId};
use crate::restic::ResticCommandSpec;
use crate::secrets::{SecretError, SecretKind, SecretStore};
use std::cell::RefCell;
use std::path::Path;
use std::time::Duration;
use time::format_description::well_known::Rfc3339;

pub use super::flow_types::{
    DailyKeyChanged, DailyKeyConnected, ExpectedRole, KEY_CHANGE_LIMIT, KEY_CHECK_LIMIT,
    KeyFlowDeps, KeyFlowError, KeyFlowLimits, KeyStep, RecoveryKeyCreated, RecoveryKeyRenewed,
    RemovalRefusal, Staying, StayingAccess, recovery_key_removable,
};
pub(crate) use super::write_refusal::is_write_refusal_error;

/// A key added by this flow and identified by the reconciliation. Only [`KeyFlow::add_key`]
/// makes one.
pub struct KeyAdded {
    destination: DestinationId,
    flow: u64,
    entry: KeyEntry,
    duplicates: Vec<KeyEntry>,
}

impl KeyAdded {
    /// The adopted key.
    pub fn entry(&self) -> &KeyEntry {
        &self.entry
    }

    pub(super) fn duplicates(&self) -> &[KeyEntry] {
        &self.duplicates
    }

    pub(super) fn into_entry(self) -> KeyEntry {
        self.entry
    }
}

/// The new key opened the repository with a real `snapshots`. Only [`KeyFlow::prove`] makes one.
pub struct KeyProven {
    flow: u64,
    id: KeyId,
}

/// The new password is secured. Only [`KeyFlow::secure_stored`] and
/// [`KeyFlow::confirm_recovery_kit`] make one.
pub struct NewSecretSecured {
    flow: u64,
    id: KeyId,
}

/// Permission to remove keys, built from the three steps of this flow.
pub struct RemovalGrant {
    destination: DestinationId,
    flow: u64,
}

impl RemovalGrant {
    /// Combines the three proofs; `None` if they belong to different flows or keys.
    pub fn new(added: &KeyAdded, proven: &KeyProven, secured: &NewSecretSecured) -> Option<Self> {
        let same_flow = added.flow == proven.flow && added.flow == secured.flow;
        let same_key = added.entry.id == proven.id && added.entry.id == secured.id;
        (same_flow && same_key).then(|| Self {
            destination: added.destination.clone(),
            flow: added.flow,
        })
    }

    pub(super) fn belongs_to(&self, destination: &DestinationId) -> bool {
        &self.destination == destination
    }
}

/// One key flow on one destination.
pub struct KeyFlow<'a> {
    deps: KeyFlowDeps<'a>,
    destination: Destination,
    backend: BackendCredentials,
    flow: u64,
    /// The keys the last successful [`KeyFlow::add_key`] found for the new password, the
    /// adopted one first, each until it is removed.
    added: RefCell<Vec<KeyEntry>>,
    /// The key of the stored password, once a listing showed it. Later listings name it with
    /// `--key-hint`, so restic tries it first even in a repository with many keys.
    stored_id: RefCell<Option<String>>,
}

fn flow_nonce() -> Result<u64, KeyFlowError> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes)
        .map_err(|e| KeyFlowError::RuntimeDir(KeyFilesError::Random(e.to_string())))?;
    Ok(u64::from_le_bytes(bytes))
}

fn check_secret_store_available(store: &dyn SecretStore) -> Result<(), KeyFlowError> {
    store.check_availability().map_err(|e| match e {
        SecretError::LockedOrPromptRequired(msg) => KeyFlowError::SecretStoreLocked(msg),
        other => KeyFlowError::Failed {
            step: KeyStep::ListKeys,
            message: other.to_string(),
        },
    })
}

pub(crate) fn key_list_args(key_hint: Option<&str>) -> Vec<String> {
    let mut args = vec![
        "key".to_owned(),
        "list".to_owned(),
        "--json".to_owned(),
        "--no-lock".to_owned(),
    ];
    if let Some(id) = key_hint {
        args.extend(["--key-hint".to_owned(), id.to_owned()]);
    }
    args
}

pub(crate) fn key_remove_args(target: &str, key_hint: Option<&str>) -> Vec<String> {
    let mut args = vec!["key".to_owned(), "remove".to_owned(), target.to_owned()];
    if let Some(id) = key_hint {
        args.extend(["--key-hint".to_owned(), id.to_owned()]);
    }
    args
}

pub(crate) fn key_add_args(new_password_file: &Path, key_hint: Option<&str>) -> Vec<String> {
    let mut args = vec![
        "key".to_owned(),
        "add".to_owned(),
        "--new-password-file".to_owned(),
        new_password_file.to_string_lossy().into_owned(),
    ];
    if let Some(id) = key_hint {
        args.extend(["--key-hint".to_owned(), id.to_owned()]);
    }
    args
}

impl<'a> KeyFlow<'a> {
    /// Prepares a flow on `destination`; loads its backend credentials.
    pub fn new(deps: KeyFlowDeps<'a>, destination: &Destination) -> Result<Self, KeyFlowError> {
        check_secret_store_available(deps.secret_store)?;
        let backend = BackendCredentials::load_stored(destination, deps.secret_store).map_err(
            |e| match e {
                SecretError::LockedOrPromptRequired(msg) => KeyFlowError::SecretStoreLocked(msg),
                other => KeyFlowError::Failed {
                    step: KeyStep::ListKeys,
                    message: other.to_string(),
                },
            },
        )?;
        Ok(Self {
            deps,
            destination: destination.clone(),
            backend,
            flow: flow_nonce()?,
            added: RefCell::new(Vec::new()),
            stored_id: RefCell::new(None),
        })
    }

    /// Prepares a flow on `destination` using explicitly supplied `backend` credentials instead
    /// of reading them from the password store (used before a new destination is persisted).
    pub fn with_backend(
        deps: KeyFlowDeps<'a>,
        destination: &Destination,
        backend: BackendCredentials,
    ) -> Result<Self, KeyFlowError> {
        check_secret_store_available(deps.secret_store)?;
        Ok(Self {
            deps,
            destination: destination.clone(),
            backend,
            flow: flow_nonce()?,
            added: RefCell::new(Vec::new()),
            stored_id: RefCell::new(None),
        })
    }

    fn spec(&self, args: Vec<String>) -> ResticCommandSpec {
        let mut spec = ResticCommandSpec::for_destination(
            self.deps.resolved.binary.clone(),
            self.deps.kestic_binary,
            &self.destination,
            args,
        )
        .with_cache_dir(self.deps.cache_dir)
        .with_ssh_config(self.deps.ssh_config);
        spec.json_output = false;
        spec.low_priority = false;
        spec
    }

    fn redact_error(&self, output: &StepOutput, extra: &[&SecretText]) -> String {
        let mut secrets = self.backend.redaction_values();
        let stored_guard = if self.destination.password_via_env {
            self.deps
                .secret_store
                .get_secret(&self.destination.id, &SecretKind::Repo)
                .ok()
                .flatten()
        } else {
            None
        };
        if let Some(ref sv) = stored_guard
            && let Ok(text) = std::str::from_utf8(sv.as_bytes())
            && !text.is_empty()
        {
            secrets.push(text);
        }
        for s in extra {
            if let Ok(text) = std::str::from_utf8(s.expose())
                && !text.is_empty()
            {
                secrets.push(text);
            }
        }
        output.last_error_redacted(&secrets)
    }

    fn step(
        &self,
        step: KeyStep,
        args: Vec<String>,
        access: StepAccess<'_>,
        limit: Duration,
    ) -> Result<StepOutput, KeyFlowError> {
        let spec = self.spec(args);
        if matches!(access, StepAccess::Stored) && self.destination.password_via_env {
            let stored = match self
                .deps
                .secret_store
                .get_secret(&self.destination.id, &SecretKind::Repo)
            {
                Ok(Some(value)) => SecretText::from_bytes(value.as_bytes().to_vec()),
                Ok(None) => return Err(KeyFlowError::StoredPasswordWrong),
                Err(SecretError::LockedOrPromptRequired(msg)) => {
                    return Err(KeyFlowError::SecretStoreLocked(msg));
                }
                Err(other) => {
                    return Err(KeyFlowError::Failed {
                        step,
                        message: other.to_string(),
                    });
                }
            };
            return run_step(
                &spec,
                StepAccess::Env(&stored),
                &self.backend,
                limit,
                self.deps.limits.kill_grace,
            )
            .map_err(|e| KeyFlowError::Failed {
                step,
                message: e.to_string(),
            });
        }
        run_step(
            &spec,
            access,
            &self.backend,
            limit,
            self.deps.limits.kill_grace,
        )
        .map_err(|e| KeyFlowError::Failed {
            step,
            message: e.to_string(),
        })
    }

    fn password_file(&self, secret: &SecretText) -> Result<PasswordFile, KeyFlowError> {
        Ok(self.deps.runtime_dir.write_password(secret)?)
    }

    /// `key list --json`, optionally with a key hint. Exit 12 is "no key has this password";
    /// any other failure or an output that is no key list cannot be decided.
    pub(super) fn list(
        &self,
        access: StepAccess<'_>,
        hint: Option<&str>,
        step: KeyStep,
        extra_redact: &[&SecretText],
    ) -> Result<ListResult, KeyFlowError> {
        let args = key_list_args(hint);
        let out = self.step(step, args, access, self.deps.limits.check)?;
        if out.wrong_password() {
            return Ok(ListResult::WrongPassword);
        }
        if !out.succeeded() {
            return Err(KeyFlowError::Unverifiable {
                step,
                message: self.redact_error(&out, extra_redact),
            });
        }
        KeyList::parse(&out.stdout)
            .map(ListResult::Listed)
            .map_err(|e| KeyFlowError::Unverifiable {
                step,
                message: e.to_string(),
            })
    }

    /// The key list as the stored password sees it.
    pub(super) fn list_stored(&self, step: KeyStep) -> Result<KeyList, KeyFlowError> {
        let hint = self.stored_id.borrow().clone();
        match self.list(StepAccess::Stored, hint.as_deref(), step, &[])? {
            ListResult::Listed(list) => {
                *self.stored_id.borrow_mut() = Some(list.current().id.as_str().to_owned());
                Ok(list)
            }
            ListResult::WrongPassword => Err(KeyFlowError::StoredPasswordWrong),
        }
    }

    pub(super) fn entered_step_access<'b>(
        file: Option<&'b PasswordFile>,
        secret: &'b SecretText,
    ) -> StepAccess<'b> {
        match file {
            Some(f) => StepAccess::File(f.path()),
            None => StepAccess::Env(secret),
        }
    }

    pub(super) fn prepare_entered_file(
        &self,
        secret: &SecretText,
        via_env: bool,
    ) -> Result<Option<PasswordFile>, KeyFlowError> {
        if needs_env_over_file(secret, via_env) {
            Ok(None)
        } else {
            Ok(Some(self.password_file(secret)?))
        }
    }

    /// Whether key `id` opens with `secret`. A check that cannot decide counts as "no".
    fn opens(&self, id: &str, secret: &SecretText) -> Result<bool, KeyFlowError> {
        let file = self.password_file(secret)?;
        Ok(
            match self.list(
                StepAccess::File(file.path()),
                Some(id),
                KeyStep::ProveKey,
                &[secret],
            ) {
                Ok(ListResult::Listed(list)) => list.current().id.as_str() == id,
                Ok(ListResult::WrongPassword) | Err(KeyFlowError::Unverifiable { .. }) => false,
                Err(e) => return Err(e),
            },
        )
    }

    fn record(&self, kind: FlowKind, before: &KeyList, new_id: Option<&str>) -> FlowRecord {
        FlowRecord {
            kind,
            destination_id: self.destination.id.as_str().to_owned(),
            before_ids: before
                .entries()
                .iter()
                .map(|e| e.id.as_str().to_owned())
                .collect(),
            new_id: new_id.map(str::to_owned),
            started: self
                .deps
                .clock
                .now_utc()
                .format(&Rfc3339)
                .unwrap_or_default(),
            pid: std::process::id(),
        }
    }

    /// The key list as the stored password sees it.
    pub fn stored_keys(&self) -> Result<KeyList, KeyFlowError> {
        self.list_stored(KeyStep::ListKeys)
    }

    /// Removes the flow record of this destination (end of a flow whose outcome is known).
    pub fn finish(&self) -> Result<(), KeyFlowError> {
        Ok(self.deps.runtime_dir.remove_record(&self.destination.id)?)
    }

    pub fn add_key(
        &self,
        new: &SecretText,
        kind: FlowKind,
        retries: u32,
    ) -> Result<KeyAdded, KeyFlowError> {
        let before = self.list_stored(KeyStep::ListKeys)?;
        let hint = self.stored_id.borrow().clone();
        self.add_key_with(
            AddAuth {
                access: StepAccess::Stored,
                hint: hint.as_deref(),
                redact: &[new],
            },
            &before,
            new,
            kind,
            retries,
        )
    }

    pub(super) fn add_key_with(
        &self,
        auth: AddAuth<'_>,
        before: &KeyList,
        new: &SecretText,
        kind: FlowKind,
        retries: u32,
    ) -> Result<KeyAdded, KeyFlowError> {
        if let Some(problem) = password_problem(new) {
            return Err(KeyFlowError::PasswordUnusable(problem));
        }
        let new_file = self.password_file(new)?;
        let new_path = new_file.path().to_path_buf();
        self.require_unused(&new_path, new)?;
        self.deps
            .runtime_dir
            .write_record(&self.record(kind, before, None))?;
        let mut attempt_idx = 0;
        loop {
            let attempt = self.attempt_add(auth, &new_path)?;
            if let Some(id) = attempt.saved_id.as_deref() {
                let _ = self
                    .deps
                    .runtime_dir
                    .write_record(&self.record(kind, before, Some(id)));
            }
            match self.reconcile(auth, new, &new_path, before, attempt.saved_id.as_deref())? {
                Some(added) => {
                    *self.added.borrow_mut() = std::iter::once(&added.entry)
                        .chain(&added.duplicates)
                        .cloned()
                        .collect();
                    self.deps.runtime_dir.write_record(&self.record(
                        kind,
                        before,
                        Some(added.entry.id.as_str()),
                    ))?;
                    return Ok(added);
                }
                None if attempt.write_refused => {
                    self.finish()?;
                    return Err(KeyFlowError::ReadOnlyRepository(attempt.detail));
                }
                None if attempt_idx < retries => {
                    attempt_idx += 1;
                    self.require_unused(&new_path, new)?;
                }
                None => {
                    self.finish()?;
                    return Err(KeyFlowError::NotAdded);
                }
            }
        }
    }

    /// No key may open with the new password yet: `key list` with it must exit 12.
    fn require_unused(&self, new_path: &Path, new: &SecretText) -> Result<(), KeyFlowError> {
        match self.list(
            StepAccess::File(new_path),
            None,
            KeyStep::CheckNewPassword,
            &[new],
        )? {
            ListResult::WrongPassword => Ok(()),
            ListResult::Listed(_) => Err(KeyFlowError::PasswordInUse),
        }
    }

    /// One `key add`; returns any parsed new key ID plus whether restic reported a
    /// read-only / write-refusal error. Reconciliation decides whether a key was stored.
    fn attempt_add(&self, auth: AddAuth<'_>, new_path: &Path) -> Result<AddAttempt, KeyFlowError> {
        let args = key_add_args(new_path, auth.hint);
        let out = self.step(KeyStep::AddKey, args, auth.access, self.deps.limits.change)?;
        let saved_id = format!("{}\n{}", out.stdout, out.stderr)
            .lines()
            .find_map(|l| l.trim().strip_prefix("saved new key with ID "))
            .map(str::trim)
            .filter(|id| is_full_key_id(id))
            .map(str::to_owned);
        let write_refused = !out.timed_out
            && !out.succeeded()
            && saved_id.is_none()
            && !out.wrong_password()
            && if out.exit_code == Some(11) {
                is_local_repo_unwritable(&self.destination)
            } else {
                is_write_refusal_error(&out.stderr)
            };
        let detail = if write_refused {
            self.redact_error(&out, auth.redact)
        } else {
            String::new()
        };
        Ok(AddAttempt {
            saved_id,
            write_refused,
            detail,
        })
    }

    /// Finds the keys this flow stored. `None`: proven that no key has the new password (exit 12),
    /// so a retry is safe. A check that cannot decide stops the flow with the record kept.
    fn reconcile(
        &self,
        auth: AddAuth<'_>,
        new: &SecretText,
        new_path: &Path,
        before: &KeyList,
        saved_id: Option<&str>,
    ) -> Result<Option<KeyAdded>, KeyFlowError> {
        match self.list(
            StepAccess::File(new_path),
            saved_id,
            KeyStep::AddKey,
            auth.redact,
        )? {
            ListResult::WrongPassword if saved_id.is_some() => {
                return Err(KeyFlowError::Unverifiable {
                    step: KeyStep::AddKey,
                    message: "restic saved a key, but none opens with the new password".to_owned(),
                });
            }
            ListResult::WrongPassword => return Ok(None),
            ListResult::Listed(_) => {}
        }
        let after = match self.list(auth.access, auth.hint, KeyStep::AddKey, auth.redact)? {
            ListResult::Listed(list) => list,
            ListResult::WrongPassword => return Err(KeyFlowError::StoredPasswordWrong),
        };
        let mut ours = Vec::new();
        for entry in after.new_since(before) {
            if self.opens(entry.id.as_str(), new)? {
                ours.push(entry.clone());
            }
        }
        if ours.is_empty() {
            return Err(KeyFlowError::Unverifiable {
                step: KeyStep::AddKey,
                message: "a key opens with the new password but none of the new keys".to_owned(),
            });
        }
        ours.sort_by(|a, b| a.created.cmp(&b.created).then(a.id.cmp(&b.id)));
        let adopted = saved_id
            .and_then(|id| ours.iter().position(|e| e.id.as_str() == id))
            .unwrap_or(0);
        let entry = ours.remove(adopted);
        Ok(Some(KeyAdded {
            destination: self.destination.id.clone(),
            flow: self.flow,
            entry,
            duplicates: ours,
        }))
    }

    /// Rule 2: `snapshots` with the new password through exactly this key exits 0, and the key
    /// list marks it current for that password.
    pub fn prove(&self, added: &KeyAdded, new: &SecretText) -> Result<KeyProven, KeyFlowError> {
        self.prove_key(added.entry.id.as_str(), new)?;
        Ok(KeyProven {
            flow: self.flow,
            id: added.entry.id.clone(),
        })
    }

    fn prove_key(&self, id: &str, secret: &SecretText) -> Result<(), KeyFlowError> {
        let file = self.password_file(secret)?;
        self.prove_with(id, StepAccess::File(file.path()), &[secret])
    }

    pub(super) fn prove_with(
        &self,
        id: &str,
        access: StepAccess<'_>,
        extra_redact: &[&SecretText],
    ) -> Result<(), KeyFlowError> {
        let args = [
            "snapshots",
            "--json",
            "--no-lock",
            "--latest",
            "1",
            "--key-hint",
            id,
        ]
        .map(str::to_owned)
        .to_vec();
        let out = self.step(KeyStep::ProveKey, args, access, self.deps.limits.check)?;
        if out.wrong_password() {
            return Err(KeyFlowError::ProofFailed);
        }
        if !out.succeeded() {
            return Err(KeyFlowError::Unverifiable {
                step: KeyStep::ProveKey,
                message: self.redact_error(&out, extra_redact),
            });
        }
        match self.list(access, Some(id), KeyStep::ProveKey, extra_redact)? {
            ListResult::Listed(list) if list.current().id.as_str() == id => Ok(()),
            _ => Err(KeyFlowError::ProofFailed),
        }
    }

    /// Rule 3 for an Alltags password: store `new` for the destination and read it back exactly.
    /// On any failure the previous stored password is put back.
    pub fn secure_stored(
        &self,
        added: &KeyAdded,
        new: &SecretText,
    ) -> Result<NewSecretSecured, KeyFlowError> {
        self.secure_stored_inner(added, new, false)
    }

    /// Like [`Self::secure_stored`], requiring an existing stored password so a broken store that
    /// returns `None` on reads never gets overwritten blindly during a password change.
    pub(super) fn secure_stored_replacing(
        &self,
        added: &KeyAdded,
        new: &SecretText,
    ) -> Result<NewSecretSecured, KeyFlowError> {
        self.secure_stored_inner(added, new, true)
    }

    fn secure_stored_inner(
        &self,
        added: &KeyAdded,
        new: &SecretText,
        require_previous: bool,
    ) -> Result<NewSecretSecured, KeyFlowError> {
        let store = self.deps.secret_store;
        let id = &self.destination.id;
        let fail = |e: SecretError| match e {
            SecretError::LockedOrPromptRequired(msg) => KeyFlowError::SecretStoreLocked(msg),
            other => KeyFlowError::SecretNotSecured(other.to_string()),
        };
        let previous = store.get_secret(id, &SecretKind::Repo).map_err(&fail)?;
        if require_previous && previous.is_none() {
            return Err(KeyFlowError::SecretNotSecured(
                "the previous stored password is missing".to_owned(),
            ));
        }
        let stored = store
            .set_secret(id, &SecretKind::Repo, &new.to_secret_value())
            .and_then(|()| store.get_secret(id, &SecretKind::Repo));
        match stored {
            Ok(Some(read)) if new.matches_stored(&read) => {
                *self.stored_id.borrow_mut() = Some(added.entry.id.to_string());
                Ok(NewSecretSecured {
                    flow: self.flow,
                    id: added.entry.id.clone(),
                })
            }
            other => {
                if let Some(old) = previous {
                    // Best effort: the old key still exists, so its password must stay usable.
                    let _ = store.set_secret(id, &SecretKind::Repo, &old);
                }
                Err(match other {
                    Err(e) => fail(e),
                    _ => KeyFlowError::SecretNotSecured(
                        "the stored password differs from the new one".to_owned(),
                    ),
                })
            }
        }
    }

    /// Rule 3 for a recovery key: the user confirmed the kit as stored safely in this flow.
    pub fn confirm_recovery_kit(
        &self,
        added: &KeyAdded,
        stored_safely: bool,
    ) -> Result<NewSecretSecured, KeyFlowError> {
        if !stored_safely {
            return Err(KeyFlowError::NotConfirmed);
        }
        Ok(NewSecretSecured {
            flow: self.flow,
            id: added.entry.id.clone(),
        })
    }

    /// Rules 4 and 5, then `key remove <target>`. Every check runs right before the removal; the
    /// first failing one refuses without calling `key remove`.
    pub fn remove_key(
        &self,
        grant: &RemovalGrant,
        target: &str,
        role: &ExpectedRole<'_>,
        staying: &[Staying<'_>],
        present: &[&str],
    ) -> Result<(), KeyFlowError> {
        if grant.destination != self.destination.id || grant.flow != self.flow {
            return Err(KeyFlowError::RemovalRefused(
                RemovalRefusal::OtherDestination,
            ));
        }
        self.remove_checked(target, role, staying, present, true)
    }

    /// The key [`Self::add_key`] adopted in this flow and not withdrawn since.
    pub fn added_key(&self) -> Option<KeyEntry> {
        self.added.borrow().first().cloned()
    }

    /// Every key [`Self::add_key`] found for the new password and this flow has not removed
    /// since, the adopted one first.
    pub fn added_keys(&self) -> Vec<KeyEntry> {
        self.added.borrow().clone()
    }

    pub(super) fn forget_added(&self, id: &str) {
        self.added
            .borrow_mut()
            .retain(|entry| entry.id.as_str() != id);
    }

    pub(super) fn destination_id(&self) -> &DestinationId {
        &self.destination.id
    }

    pub(super) fn has_added_keys(&self) -> bool {
        !self.added.borrow().is_empty()
    }

    /// Removes the keys this flow added, when the flow cannot finish: each must open with
    /// `passphrase`, and the stored key stays and is proven first, under the rules of
    /// [`Self::remove_key`]. Without such keys there is nothing to do; a key that cannot be
    /// removed stops the withdrawal and stays in [`Self::added_keys`].
    pub fn withdraw_added_key(&self, passphrase: &SecretText) -> Result<(), KeyFlowError> {
        if self.added.borrow().is_empty() {
            return Ok(());
        }
        let stored = self.list_stored(KeyStep::RemoveKey)?.current().id.clone();
        self.withdraw_with(
            &Staying {
                id: stored,
                access: StayingAccess::Stored,
            },
            passphrase,
            true,
        )
    }

    pub(super) fn withdraw_with(
        &self,
        staying: &Staying<'_>,
        duplicate_secret: &SecretText,
        check_stored: bool,
    ) -> Result<(), KeyFlowError> {
        let keys = self.added_keys();
        if keys.is_empty() {
            return Ok(());
        }
        for entry in keys.iter().rev() {
            self.remove_checked(
                entry.id.as_str(),
                &ExpectedRole::DuplicateOf(duplicate_secret),
                std::slice::from_ref(staying),
                &[],
                check_stored,
            )?;
            self.forget_added(entry.id.as_str());
        }
        Ok(())
    }

    pub(super) fn remove_checked(
        &self,
        target: &str,
        role: &ExpectedRole<'_>,
        staying: &[Staying<'_>],
        present: &[&str],
        check_stored: bool,
    ) -> Result<(), KeyFlowError> {
        let refuse = |r| Err(KeyFlowError::RemovalRefused(r));
        if staying.is_empty() || staying.iter().any(|s| s.id.as_str() == target) {
            return refuse(RemovalRefusal::NoStayingKey);
        }
        if !is_full_key_id(target) || present.contains(&target) {
            return refuse(RemovalRefusal::NotListed);
        }
        enum StayingAccessMethod<'b> {
            Stored,
            File(PasswordFile),
            Env(&'b SecretText),
        }
        impl StayingAccessMethod<'_> {
            fn step_access(&self) -> StepAccess<'_> {
                match self {
                    Self::Stored => StepAccess::Stored,
                    Self::File(file) => StepAccess::File(file.path()),
                    Self::Env(secret) => StepAccess::Env(secret),
                }
            }
        }
        let mut files: Vec<(String, StayingAccessMethod<'_>)> = Vec::new();
        let mut extra_redact: Vec<&SecretText> = Vec::new();
        for key in staying {
            let method = match key.access {
                StayingAccess::Stored => StayingAccessMethod::Stored,
                StayingAccess::Secret(secret) => {
                    extra_redact.push(secret);
                    StayingAccessMethod::File(self.password_file(secret)?)
                }
                StayingAccess::SecretEnv(secret) => {
                    extra_redact.push(secret);
                    StayingAccessMethod::Env(secret)
                }
            };
            files.push((key.id.as_str().to_string(), method));
        }

        for (id, method) in &files {
            self.prove_with(id, method.step_access(), &extra_redact)?;
        }
        let (main_id, main_method) = &files[0];
        let main = main_method.step_access();
        let fresh = match self.list(main, Some(main_id), KeyStep::RemoveKey, &extra_redact)? {
            ListResult::Listed(list) => list,
            ListResult::WrongPassword => return Err(KeyFlowError::ProofFailed),
        };
        let Some(entry) = fresh.get(target) else {
            return refuse(RemovalRefusal::NotListed);
        };
        if entry.current
            || (check_stored
                && self.list_stored(KeyStep::RemoveKey)?.current().id.as_str() == target)
        {
            return refuse(RemovalRefusal::CurrentKey);
        }
        let must_stay = staying
            .iter()
            .map(|s| s.id.as_str())
            .chain(present.iter().copied());
        if must_stay.clone().any(|id| fresh.get(id).is_none()) {
            return refuse(RemovalRefusal::StayingKeyMissing);
        }
        if !self.role_matches(entry, role)? {
            return refuse(RemovalRefusal::RoleMismatch);
        }
        let args = key_remove_args(target, Some(main_id));
        self.step(KeyStep::RemoveKey, args, main, self.deps.limits.change)?;
        let after = match self.list(main, Some(main_id), KeyStep::RemoveKey, &extra_redact)? {
            ListResult::Listed(list) => list,
            ListResult::WrongPassword => return Err(KeyFlowError::StayingKeyLost),
        };
        if after.get(target).is_some() {
            return Err(KeyFlowError::NotRemoved);
        }
        if must_stay.into_iter().any(|id| after.get(id).is_none()) {
            return Err(KeyFlowError::StayingKeyLost);
        }
        Ok(())
    }

    fn role_matches(
        &self,
        entry: &KeyEntry,
        role: &ExpectedRole<'_>,
    ) -> Result<bool, KeyFlowError> {
        Ok(match role {
            ExpectedRole::RecoveryKey { owner, created }
            | ExpectedRole::OldDailyKey { owner, created } => {
                &entry.owner == *owner && created_plausible(created, &entry.created)
            }
            ExpectedRole::DuplicateOf(secret) => self.opens(entry.id.as_str(), secret)?,
        })
    }
}
