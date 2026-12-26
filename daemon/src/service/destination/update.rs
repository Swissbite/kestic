// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Editing the connection of a saved destination: the connection test of the edit and
//! `UpdateDestination` read the repository ID at the edited connection and accept it only when it
//! is the destination's own repository (the stored ID, or for a destination without one the ID at
//! its saved address). Saved credentials go only to the server they were entered for.

use crate::dbus_api::{BackendSecrets, ConnectionTestResultDto, DestinationUpdateResultDto};
use crate::service::destination;
use crate::service::destination::availability::drain_queued_backups_async;
use crate::service::destination::host_keys::{self, HostKeyOffers, SftpSetupGuard};
use crate::service::destination::{
    destination_error_result, secret_error_result, test_failure, test_ok,
};
use crate::service::error::{
    KesticServiceErr, map_config_err, map_destination_err, map_provider_err, map_secret_err,
    parse_setup_mode, password_problem_err, refuse_invalid_password,
};
use crate::service::removable::{
    maybe_emit_removable_safe_notice, trigger_pending_removable_reprobe,
};
use crate::service::restore::runner::start_pending_restores;
use crate::service::state::summary::StatePublication;
use crate::service::state::{DaemonCore, ResticDeps};
use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::destination::local::canonicalize_local_path;
use kestic_core::destination::repo_identity::{RepositoryId, connection_changed};
use kestic_core::destination::update::{
    DestinationEditCheck, DestinationEditDeps, DestinationEditError, DestinationEditVerdict,
    DestinationUpdatePasswordError, apply_destination_edit, check_edited_connection,
    other_repository_detail, should_remember_repository_id, update_edits_connection,
    validate_update_password,
};
use kestic_core::destination::{DestinationSetupMode, prepare_repository};
use kestic_core::model::{Destination, DestinationId, DestinationInput, DestinationKind};
use kestic_core::provider::resolve_and_check_in;
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::revision::revision_of;
use kestic_core::secrets::{SecretKind, SecretValue};
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::{ConnectionTestCode, DestinationUpdateOutcome};
use std::sync::{Arc, Mutex};

fn edit_deps(deps: &ResticDeps) -> DestinationEditDeps<'_> {
    DestinationEditDeps {
        provider: &deps.provider,
        kestic_binary: &deps.kestic_binary,
        secret_store: deps.secret_store.as_ref(),
        clock: deps.clock.as_ref(),
        runtime_dir: deps.runtime_dir.as_deref(),
        ssh_config: deps.ssh_config.as_deref(),
        program_search_path: deps.program_search_path.as_deref(),
    }
}

fn edit_err_into_test_result(
    err: DestinationEditError,
    clock: &dyn kestic_core::clock::Clock,
    offers: &Mutex<HostKeyOffers>,
) -> ConnectionTestResultDto {
    match err {
        DestinationEditError::CredentialsRequired(name) => {
            test_failure(ConnectionTestCode::CredentialsRequired, name)
        }
        DestinationEditError::MissingRepoPassword => {
            test_failure(ConnectionTestCode::MissingPassword, String::new())
        }
        DestinationEditError::NotWritable(detail) => {
            test_failure(ConnectionTestCode::NotWritable, detail)
        }
        DestinationEditError::Secret(err) => secret_error_result(err),
        DestinationEditError::Restic(err) => {
            test_failure(ConnectionTestCode::ResticUnavailable, err.to_string())
        }
        DestinationEditError::Destination(err) => destination_error_result(err, clock, offers),
    }
}

fn edit_err_into_service_err(err: DestinationEditError) -> KesticServiceErr {
    match err {
        DestinationEditError::CredentialsRequired(name) => KesticServiceErr::InvalidInput(format!(
            "enter the backend credential `{name}` again for this server"
        )),
        DestinationEditError::MissingRepoPassword => {
            KesticServiceErr::InvalidInput("missing stored repository password".to_string())
        }
        DestinationEditError::NotWritable(detail) => KesticServiceErr::NotWritable(detail),
        DestinationEditError::Secret(err) => map_secret_err(err),
        DestinationEditError::Restic(err) => map_provider_err(&err),
        DestinationEditError::Destination(err) => map_destination_err(err),
    }
}

fn map_update_password_err(err: DestinationUpdatePasswordError) -> KesticServiceErr {
    match err {
        DestinationUpdatePasswordError::ContainsNul => {
            KesticServiceErr::InvalidInput("repository password must not contain NUL".to_string())
        }
        DestinationUpdatePasswordError::InvalidPassword(problem) => password_problem_err(problem),
    }
}

/// The connection test of an edit of the saved destination `saved` in mode `connect`; the
/// repository ID is stored when the connection is unchanged.
pub(super) fn test_edited_connection(
    shared: &Arc<Mutex<DaemonCore>>,
    saved: &Destination,
    edited: &Destination,
    backend: &BackendSecrets,
    deps: &ResticDeps,
    host_key_offers: &Mutex<HostKeyOffers>,
) -> ConnectionTestResultDto {
    let stored_id = shared
        .lock_unpoisoned()
        .history
        .repository_id(&saved.id)
        .ok()
        .flatten();
    let check = DestinationEditCheck {
        saved,
        edited,
        entered: backend.credentials(),
        stored_id: stored_id.clone(),
        deps: edit_deps(deps),
    };
    match check_edited_connection(&check) {
        Ok(DestinationEditVerdict::Same { repository_id, .. }) => {
            // Same means: equal to the stored ID, or none was stored yet. The version read at
            // an address that is not the saved one says nothing about the saved repository.
            if stored_id.is_none() || !connection_changed(&saved.kind, &edited.kind) {
                remember_repository_id(shared, saved, &repository_id);
            }
            test_ok()
        }
        Ok(DestinationEditVerdict::Other { found, expected }) => test_failure(
            ConnectionTestCode::OtherRepository,
            other_repository_detail(&found, expected.as_ref()),
        ),
        Err(err) => edit_err_into_test_result(err, deps.clock.as_ref(), host_key_offers),
    }
}

/// Stores the repository ID of `dest` when it is still configured with that connection and no
/// ID is known yet; a known ID is replaced only by creating a new repository in place. For the
/// same ID only the format version is brought up to date.
pub(super) fn remember_repository_id(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &Destination,
    id: &RepositoryId,
) {
    let guard = shared.lock_unpoisoned();
    let configured = guard
        .config
        .destination(&dest.id)
        .is_some_and(|current| current.kind == dest.kind);
    if !configured {
        return;
    }
    if let Ok(stored) = guard.history.repository_id(&dest.id)
        && should_remember_repository_id(stored.as_ref(), id)
    {
        store_repository_id(&guard, dest, id);
    }
}

/// Writes the repository ID of `dest`. A failure is logged and does not undo the save it follows:
/// the configuration is already written, and without a stored ID the next edit reads the ID at
/// the saved address.
fn store_repository_id(guard: &DaemonCore, dest: &Destination, id: &RepositoryId) {
    if let Err(err) = guard.history.set_repository_id(&dest.id, id) {
        eprintln!(
            "kestic-daemon: failed to store the repository ID of destination {}: {err}",
            dest.id
        );
    }
}

type UpdateReply = (DestinationUpdateResultDto, StatePublication);

fn reply(guard: &DaemonCore, outcome: DestinationUpdateOutcome, revision: String) -> UpdateReply {
    (
        DestinationUpdateResultDto { outcome, revision },
        guard.state_publication(),
    )
}

/// What `UpdateDestination` saves after its check.
pub(super) struct Accepted {
    pub(super) credentials: BackendCredentials,
    pub(super) credentials_entered: bool,
    pub(super) repository_id: Option<RepositoryId>,
    /// `init` created a new repository at the unchanged address.
    pub(super) new_repository: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct PreCheckRemovableState {
    pub(super) was_connected: Option<bool>,
    pub(super) probe_write_seq: u64,
}

pub(super) struct PreparedUpdate<'a> {
    saved: Destination,
    stored_id: Option<RepositoryId>,
    deps: ResticDeps,
    monitor_bus: crate::monitors::MonitorBusConfig,
    changed: bool,
    pub(super) pre_check_removable: PreCheckRemovableState,
    setup: Option<SftpSetupGuard<'a>>,
    update_claim: Option<DestinationUpdateGuard>,
}

pub(super) fn prepare_destination_update<'a>(
    shared: &'a Arc<Mutex<DaemonCore>>,
    updated: &Destination,
    entered: &BackendCredentials,
    setup_mode: DestinationSetupMode,
    verify_connection: bool,
    revision: &str,
) -> Result<PreparedUpdate<'a>, KesticServiceErr> {
    let mut guard = shared.lock_unpoisoned();
    let saved = guard
        .config
        .destination(&updated.id)
        .cloned()
        .ok_or_else(|| KesticServiceErr::NotFound(updated.id.as_str().to_string()))?;
    refuse_stale_revision(&saved, revision)?;
    guard.refuse_while_restoring(&updated.id)?;
    guard.claims.refuse_while_mounted(&updated.id)?;
    guard.refuse_while_key_flow(&updated.id)?;
    guard.claims.refuse_while_kit_testing(&updated.id)?;
    guard.claims.refuse_while_ejecting(&updated.id)?;
    guard.refuse_duplicate(updated)?;
    let changed = connection_changed(&saved.kind, &updated.kind);
    let edits_connection = update_edits_connection(&saved, updated, entered, setup_mode);
    if edits_connection {
        guard.refuse_while_destination_active(&updated.id)?;
    }
    // A new name alone needs no restic, so it can be saved while `ssh` or `rclone` is missing.
    if edits_connection || verify_connection {
        destination::refuse_missing_program(&updated.kind, &guard)?;
    }
    let stored_id = guard.history.repository_id(&saved.id).ok().flatten();
    // A new server's host key checked below stays in Kestic's `known_hosts` until the change is
    // saved, even when another destination on that server is removed meanwhile.
    let setup = changed.then(|| SftpSetupGuard::begin(shared, &mut guard, updated));
    let update_claim = if edits_connection {
        Some(DestinationUpdateGuard::Exclusive(
            DestinationUpdateClaim::acquire(&mut guard, shared, updated.id.clone()),
        ))
    } else if verify_connection {
        Some(DestinationUpdateGuard::Verify(
            DestinationVerifyGuard::acquire(&mut guard, shared, updated.id.clone()),
        ))
    } else {
        None
    };
    let pre_check_removable = PreCheckRemovableState {
        was_connected: guard.probes.removable_connected.get(&updated.id).copied(),
        probe_write_seq: guard.probes.dest_probe_write_seq(&updated.id),
    };
    Ok(PreparedUpdate {
        saved,
        stored_id,
        deps: guard.restic_deps(),
        monitor_bus: guard.monitor_bus.clone(),
        changed,
        pre_check_removable,
        setup,
        update_claim,
    })
}

struct EditedConnectionCheck<'a> {
    shared: &'a Arc<Mutex<DaemonCore>>,
    saved: &'a Destination,
    updated: &'a Destination,
    setup_mode: DestinationSetupMode,
    repo_password: &'a str,
    entered: BackendCredentials,
    stored_id: Option<RepositoryId>,
    deps: &'a ResticDeps,
    changed: bool,
    verify_connection: bool,
}

fn verify_edited_connection(
    params: EditedConnectionCheck<'_>,
) -> Result<Option<Accepted>, KesticServiceErr> {
    let EditedConnectionCheck {
        shared,
        saved,
        updated,
        setup_mode,
        repo_password,
        entered,
        stored_id,
        deps,
        changed,
        verify_connection,
    } = params;
    let credentials_entered = !entered.is_empty();
    if setup_mode == DestinationSetupMode::InitNew {
        if changed {
            // A new repository has a new ID: at another address it is another destination.
            return Ok(None);
        }
        return init_in_place(shared, saved, updated, repo_password, &entered, deps).map(Some);
    }
    if !(changed || credentials_entered || verify_connection) {
        return Ok(Some(Accepted {
            credentials: BackendCredentials::none(),
            credentials_entered: false,
            repository_id: None,
            new_repository: false,
        }));
    }
    let check = DestinationEditCheck {
        saved,
        edited: updated,
        entered,
        stored_id,
        deps: edit_deps(deps),
    };
    match check_edited_connection(&check).map_err(edit_err_into_service_err)? {
        DestinationEditVerdict::Same {
            credentials,
            repository_id,
        } => Ok(Some(Accepted {
            credentials,
            credentials_entered,
            repository_id: Some(repository_id),
            new_repository: false,
        })),
        DestinationEditVerdict::Other { .. } => Ok(None),
    }
}

/// `UpdateDestination`: checks `revision` against the saved destination before any restic call,
/// checks every change of the connection or of the credentials (whatever `verify_connection`
/// says; it only decides about checking an otherwise unchanged connection), then checks the
/// revision again and saves the secrets and `config.toml` together under the daemon lock.
pub(crate) fn update_destination_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_json: &str,
    mode: &str,
    repo_password: &str,
    backend_secrets_json: &str,
    verify_connection: bool,
    revision: &str,
) -> Result<UpdateReply, KesticServiceErr> {
    // Held for the whole call, so the app-managed restic is not replaced between its restic
    // processes.
    let _run_lease = ResticBinaryGate::global().read();
    let input: DestinationInput = serde_json::from_str(dest_json)
        .map_err(|e| KesticServiceErr::InvalidInput(format!("invalid destination JSON: {e}")))?;
    let id = input
        .id
        .clone()
        .ok_or_else(|| KesticServiceErr::InvalidInput("destination id is required".to_string()))?;
    let entered = BackendSecrets::parse(backend_secrets_json)
        .map_err(KesticServiceErr::InvalidInput)?
        .credentials();
    let updated = input
        .into_destination_with_id(id)
        .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
    let setup_mode = parse_setup_mode(mode)?;
    validate_update_password(setup_mode, repo_password).map_err(map_update_password_err)?;

    let PreparedUpdate {
        saved,
        stored_id,
        deps,
        monitor_bus,
        changed,
        pre_check_removable,
        setup: _setup,
        mut update_claim,
    } = prepare_destination_update(
        shared,
        &updated,
        &entered,
        setup_mode,
        verify_connection,
        revision,
    )?;

    let detected_removable =
        if changed || setup_mode == DestinationSetupMode::InitNew || verify_connection {
            match &updated.kind {
                DestinationKind::Local { path } => {
                    crate::removable_drives::detect_removable_metadata_for_path(path, &monitor_bus)
                }
                _ => Some(crate::removable_drives::DetectedRemovableMetadata::default()),
            }
        } else {
            None
        };
    // Also a new name alone is refused, so a destination that would log in with credentials
    // found on the machine is not saved again unchanged. The password store is read only when
    // the entered values do not settle it.
    if updated
        .kind
        .missing_credential_variables(&entered)
        .is_some()
    {
        let with_saved = entered
            .clone()
            .or_stored(&updated, deps.secret_store.as_ref())
            .map_err(map_secret_err)
            .map_err(|err| map_unlocked_check_err(shared, &updated.id, revision, err))?;
        destination::refuse_missing_credentials(&updated, &with_saved)
            .map_err(|err| map_unlocked_check_err(shared, &updated.id, revision, err))?;
    }

    let Some(accepted) = verify_edited_connection(EditedConnectionCheck {
        shared,
        saved: &saved,
        updated: &updated,
        setup_mode,
        repo_password,
        entered,
        stored_id,
        deps: &deps,
        changed,
        verify_connection,
    })
    .map_err(|err| map_unlocked_check_err(shared, &updated.id, revision, err))?
    else {
        return other_repository(shared, &updated.id, revision, &mut update_claim);
    };

    let new_repository_id = accepted
        .new_repository
        .then(|| accepted.repository_id.clone());
    let saved_revision = {
        let mut guard = shared.lock_unpoisoned();
        if let Some(claim) = update_claim.as_mut() {
            claim.release_locked(&mut guard);
        }
        match save_update(
            &mut guard,
            &saved,
            updated,
            accepted,
            revision,
            detected_removable,
            &pre_check_removable,
        ) {
            Ok(saved_revision) => saved_revision,
            Err(err) => {
                if let Some(id) = new_repository_id {
                    keep_new_repository_id(&mut guard, &saved, id.as_ref());
                }
                return Err(err);
            }
        }
    };
    // An SFTP destination moved to another server leaves the old server's lines in Kestic's
    // `known_hosts` only while another destination uses it.
    if changed {
        host_keys::forget_unused_host(shared, &saved);
    }
    let guard = shared.lock_unpoisoned();
    if let Some(claim) = update_claim.as_mut() {
        claim.mark_state_published();
    }
    Ok(reply(
        &guard,
        DestinationUpdateOutcome::Saved,
        saved_revision,
    ))
}

/// `OtherRepository`: nothing is saved. Also here a destination changed or removed meanwhile is
/// `Conflict` or `NotFound`, so the answer never names a state the caller did not see.
fn other_repository(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &DestinationId,
    revision: &str,
    update_claim: &mut Option<DestinationUpdateGuard>,
) -> Result<UpdateReply, KesticServiceErr> {
    let mut guard = shared.lock_unpoisoned();
    if let Some(claim) = update_claim.as_mut() {
        claim.release_locked(&mut guard);
    }
    let current = guard
        .config
        .destination(dest_id)
        .ok_or_else(|| KesticServiceErr::NotFound(dest_id.as_str().to_string()))?;
    refuse_stale_revision(current, revision)?;
    let current_revision = revision_of(current);
    let reply = reply(
        &guard,
        DestinationUpdateOutcome::OtherRepository,
        current_revision,
    );
    if let Some(claim) = update_claim.as_mut() {
        claim.mark_state_published();
    }
    Ok(reply)
}

/// After a refused save, the repository `init` already created at the unchanged address keeps
/// its ID in the history (its password is stored already), so the next save recognises it.
fn keep_new_repository_id(guard: &mut DaemonCore, saved: &Destination, id: Option<&RepositoryId>) {
    let Some(current) = guard.config.destination(&saved.id).cloned() else {
        return;
    };
    if current.kind != saved.kind {
        return;
    }
    let mut ds = guard.load_destination_maintenance_state(&current.id);
    if ds.recovery_kit_tested_at.is_some() || ds.recovery_kit_tested_key_id.is_some() {
        ds.recovery_kit_tested_at = None;
        ds.recovery_kit_tested_key_id = None;
        let _ = guard.store_destination_maintenance_state(&current.id, &ds);
    }
    match id {
        Some(id) => store_repository_id(guard, &current, id),
        None => {
            if let Err(err) = guard.history.forget_repository_id(&current.id) {
                eprintln!(
                    "kestic-daemon: failed to forget the repository ID of destination {}: {err}",
                    current.id
                );
            }
        }
    }
}

/// `Conflict` unless `revision` is the one of `saved` (also when it is empty or unknown).
fn refuse_stale_revision(saved: &Destination, revision: &str) -> Result<(), KesticServiceErr> {
    if revision_of(saved) == revision {
        Ok(())
    } else {
        Err(KesticServiceErr::Conflict(format!(
            "destination {} was changed meanwhile",
            saved.id
        )))
    }
}

impl DaemonCore {
    /// Refuses `dest` when another destination uses its location.
    fn refuse_duplicate(&self, dest: &Destination) -> Result<(), KesticServiceErr> {
        match self.config.find_duplicate_destination_with(
            &dest.kind,
            Some(&dest.id),
            canonicalize_local_path,
        ) {
            Some(existing) => Err(KesticServiceErr::DuplicateLocation(existing.name.clone())),
            None => Ok(()),
        }
    }
}

/// `init` at the unchanged address (the repository there was deleted), with the entered or the
/// saved repository password.
fn init_in_place(
    shared: &Arc<Mutex<DaemonCore>>,
    saved: &Destination,
    dest: &Destination,
    repo_password: &str,
    entered: &BackendCredentials,
    deps: &ResticDeps,
) -> Result<Accepted, KesticServiceErr> {
    let store = deps.secret_store.as_ref();
    let password = if repo_password.is_empty() {
        let stored = store
            .get_secret(&dest.id, &SecretKind::Repo)
            .map_err(map_secret_err)?
            .ok_or_else(|| {
                KesticServiceErr::InvalidInput("missing stored repository password".to_string())
            })?;
        if let Ok(pw_str) = stored.as_str() {
            refuse_invalid_password(pw_str)?;
        }
        stored
    } else {
        SecretValue::from_str_secret(repo_password)
    };
    let credentials = entered
        .clone()
        .or_stored(dest, store)
        .map_err(map_secret_err)?;
    if let Some(kind) = credentials.first_missing(&dest.kind)
        && !matches!(dest.kind, DestinationKind::Rest { .. })
    {
        return Err(KesticServiceErr::InvalidInput(format!(
            "missing backend credential `{kind}`"
        )));
    }
    let resolved = resolve_and_check_in(&deps.provider, deps.program_search_path.as_deref())
        .map_err(|e| map_provider_err(&e))?;
    let prepared = prepare_repository(
        dest,
        DestinationSetupMode::InitNew,
        &password,
        &credentials,
        &deps.runtime(&resolved),
    )
    .map_err(map_destination_err)?;
    // The new repository opens only with this password.
    if !repo_password.is_empty()
        && let Err(err) = store.set_secret(&dest.id, &SecretKind::Repo, &password)
    {
        keep_new_repository_id(
            &mut shared.lock_unpoisoned(),
            saved,
            prepared.repository_id.as_ref(),
        );
        return Err(map_secret_err(err));
    }
    Ok(Accepted {
        credentials,
        credentials_entered: !entered.is_empty(),
        repository_id: prepared.repository_id,
        new_repository: true,
    })
}

/// `Conflict` or `NotFound` when the destination changed or was removed while an unlocked
/// check ran; otherwise returns `err`.
fn map_unlocked_check_err(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &DestinationId,
    revision: &str,
    err: KesticServiceErr,
) -> KesticServiceErr {
    let guard = shared.lock_unpoisoned();
    let Some(current) = guard.config.destination(dest_id) else {
        return KesticServiceErr::NotFound(dest_id.as_str().to_string());
    };
    match refuse_stale_revision(current, revision) {
        Err(conflict) => conflict,
        Ok(()) => err,
    }
}

enum DestinationUpdateGuard {
    Exclusive(DestinationUpdateClaim),
    Verify(DestinationVerifyGuard),
}

impl DestinationUpdateGuard {
    fn release_locked(&mut self, guard: &mut DaemonCore) {
        match self {
            Self::Exclusive(claim) => claim.release_locked(guard),
            Self::Verify(verify) => verify.release_locked(guard),
        }
    }

    fn mark_state_published(&mut self) {
        match self {
            Self::Exclusive(claim) => claim.mark_state_published(),
            Self::Verify(verify) => verify.mark_state_published(),
        }
    }
}

struct DestinationVerifyGuard {
    shared: Arc<Mutex<DaemonCore>>,
    id: DestinationId,
    released: bool,
    state_published: bool,
}

impl DestinationVerifyGuard {
    fn acquire(guard: &mut DaemonCore, shared: &Arc<Mutex<DaemonCore>>, id: DestinationId) -> Self {
        guard.claims.begin_verify(id.clone());
        Self {
            shared: Arc::clone(shared),
            id,
            released: false,
            state_published: false,
        }
    }

    fn release_locked(&mut self, guard: &mut DaemonCore) {
        if !self.released {
            guard.claims.end_verify(&self.id);
            self.released = true;
        }
    }

    fn mark_state_published(&mut self) {
        self.state_published = true;
    }
}

impl Drop for DestinationVerifyGuard {
    fn drop(&mut self) {
        let (pending_safe_notice, pub_state) = {
            let shared = Arc::clone(&self.shared);
            let mut guard = shared.lock_unpoisoned();
            if !self.released {
                self.release_locked(&mut guard);
            }
            let pending_safe_notice = guard
                .ephemeral
                .pending_removable_safe_notice
                .contains(&self.id);
            let pub_state =
                (!self.state_published && !guard.stopping()).then(|| guard.state_publication());
            (pending_safe_notice, pub_state)
        };
        if let Some(pub_state) = pub_state {
            pub_state.publish();
        }
        if pending_safe_notice {
            maybe_emit_removable_safe_notice(&self.shared, &self.id);
        }
    }
}

struct DestinationUpdateClaim {
    shared: Arc<Mutex<DaemonCore>>,
    id: DestinationId,
    released: bool,
    state_published: bool,
}

impl DestinationUpdateClaim {
    fn acquire(guard: &mut DaemonCore, shared: &Arc<Mutex<DaemonCore>>, id: DestinationId) -> Self {
        guard
            .claims
            .exclusive_claiming_destinations
            .insert(id.clone());
        Self {
            shared: Arc::clone(shared),
            id,
            released: false,
            state_published: false,
        }
    }

    fn release_locked(&mut self, guard: &mut DaemonCore) {
        if !self.released {
            guard
                .claims
                .exclusive_claiming_destinations
                .remove(&self.id);
            self.released = true;
        }
    }

    fn mark_state_published(&mut self) {
        self.state_published = true;
    }
}

impl Drop for DestinationUpdateClaim {
    fn drop(&mut self) {
        let shared = Arc::clone(&self.shared);
        let (has_pending_restore, has_queued_backups, has_pending_safe_notice, pub_state) = {
            let mut guard = shared.lock_unpoisoned();
            if !self.released {
                self.release_locked(&mut guard);
            }
            let pending_restore = guard
                .ephemeral
                .pending_restores
                .iter()
                .any(|p| p.run.destination_id() == &self.id);
            let queued_backups = !guard.ephemeral.queued_backups.is_empty();
            let pending_safe_notice = guard
                .ephemeral
                .pending_removable_safe_notice
                .contains(&self.id);
            let pub_state =
                (!self.state_published && !guard.stopping()).then(|| guard.state_publication());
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
            let dest_id = self.id.clone();
            std::thread::spawn(move || {
                if has_pending_restore {
                    start_pending_restores(&shared, &dest_id);
                }
                if has_queued_backups {
                    drain_queued_backups_async(&shared);
                }
                maybe_emit_removable_safe_notice(&shared, &dest_id);
            });
        } else if has_pending_safe_notice {
            maybe_emit_removable_safe_notice(&self.shared, &self.id);
        }
        trigger_pending_removable_reprobe(&self.shared, &self.id);
    }
}

/// Saves an accepted edit under the daemon lock: checks again that the destination exists
/// unchanged since `revision` was read and that its location is free, writes the secrets, then
/// `config.toml`; when the config cannot be written the secrets get their previous values back.
/// The password of a repository `init` created in this call is already stored, so that
/// repository stays readable also when this check fails.
pub(super) fn save_update(
    guard: &mut DaemonCore,
    saved: &Destination,
    updated: Destination,
    accepted: Accepted,
    revision: &str,
    detected_removable: Option<crate::removable_drives::DetectedRemovableMetadata>,
    pre_check: &PreCheckRemovableState,
) -> Result<String, KesticServiceErr> {
    let idx = guard
        .config
        .destinations
        .iter()
        .position(|d| d.id == updated.id)
        .ok_or_else(|| KesticServiceErr::NotFound(updated.id.as_str().to_string()))?;
    // The check was made against the destination saved then; any change in between voids it.
    refuse_stale_revision(&guard.config.destinations[idx], revision)?;
    // This call changes the name and the connection; the maintenance schedule has a call of its
    // own and keeps its saved value. The recovery kit belongs to the repository: it is kept for
    // the same repository at a new address and dropped for one created anew.
    let mut updated = updated;
    apply_destination_edit(
        &guard.config.destinations[idx],
        &mut updated,
        accepted.new_repository,
    );
    let was_removable = guard.config.destinations[idx].is_removable_or_legacy_media();
    let path_changed = connection_changed(&guard.config.destinations[idx].kind, &updated.kind);
    let connected_meanwhile = !path_changed
        && matches!(updated.kind, DestinationKind::Local { .. })
        && pre_check.was_connected != Some(true)
        && guard.probes.removable_connected.get(&updated.id) == Some(&true);
    let skip_stale_non_removable = connected_meanwhile
        && detected_removable
            .as_ref()
            .is_some_and(|meta| !meta.is_removable);
    match &detected_removable {
        Some(_) if skip_stale_non_removable => {
            updated.take_removable_metadata_from(&guard.config.destinations[idx]);
        }
        Some(meta) => meta.apply_to(&mut updated),
        None if !path_changed && matches!(updated.kind, DestinationKind::Local { .. }) => {
            updated.take_removable_metadata_from(&guard.config.destinations[idx]);
        }
        None => updated.clear_removable_metadata(),
    }
    guard.refuse_while_restoring(&updated.id)?;
    guard.claims.refuse_while_mounted(&updated.id)?;
    guard.refuse_while_key_flow(&updated.id)?;
    guard.claims.refuse_while_kit_testing(&updated.id)?;
    guard.claims.refuse_while_ejecting(&updated.id)?;
    if connection_changed(&saved.kind, &updated.kind)
        || accepted.credentials_entered
        || accepted.new_repository
    {
        guard.refuse_while_destination_active(&updated.id)?;
    }
    let mut next = guard.config.clone();
    next.update_destination_with(updated.clone(), canonicalize_local_path)
        .map_err(map_config_err)?;
    let store = Arc::clone(&guard.secret_store);
    let should_persist_credentials =
        accepted.credentials_entered || path_changed || accepted.new_repository;
    let previous = if should_persist_credentials {
        Some(
            accepted
                .credentials
                .persist(&updated, store.as_ref())
                .map_err(map_secret_err)?,
        )
    } else {
        None
    };
    if let Err(err) = guard.persist_config(next) {
        if let Some(previous) = previous {
            previous.restore(store.as_ref());
        }
        return Err(err);
    }
    if accepted.new_repository || connection_changed(&saved.kind, &updated.kind) {
        super::connect::clear_offers_for(guard, &updated.id);
    }
    if accepted.new_repository {
        let mut ds = guard.load_destination_maintenance_state(&updated.id);
        ds.recovery_kit_tested_at = None;
        ds.recovery_kit_tested_key_id = None;
        let _ = guard.store_destination_maintenance_state(&updated.id, &ds);
    }
    if let Some(meta) = detected_removable {
        reconcile_removable_probe_after_save(
            guard,
            &updated.id,
            &meta,
            was_removable,
            path_changed,
            skip_stale_non_removable,
            pre_check,
        );
    } else if !updated.is_removable
        && (path_changed || !matches!(updated.kind, DestinationKind::Local { .. }))
    {
        let non_removable = crate::removable_drives::DetectedRemovableMetadata::default();
        reconcile_removable_probe_after_save(
            guard,
            &updated.id,
            &non_removable,
            was_removable,
            path_changed,
            false,
            pre_check,
        );
    }
    // A secret variable that was removed or renamed leaves nothing behind in the password store.
    // A failure leaves an unused entry behind; the saved destination works without it, so the
    // save stands.
    if let Err(err) = BackendCredentials::delete_unused(saved, &updated, store.as_ref()) {
        eprintln!(
            "kestic-daemon: failed to remove unused credentials of destination {}: {err}",
            updated.id
        );
    }
    match accepted.repository_id {
        // The ID of a newly created repository replaces any previous ID.
        Some(id) if accepted.new_repository => store_repository_id(guard, &updated, &id),
        // Avoid overwriting a newer ID or format version recorded concurrently during an unlocked check.
        Some(id) => {
            if let Ok(stored) = guard.history.repository_id(&updated.id)
                && should_remember_repository_id(stored.as_ref(), &id)
            {
                store_repository_id(guard, &updated, &id);
            }
        }
        // A repository created in place whose ID restic did not print: the old ID is void.
        None if accepted.new_repository => {
            if let Err(err) = guard.history.forget_repository_id(&updated.id) {
                eprintln!(
                    "kestic-daemon: failed to forget the repository ID of destination {}: {err}",
                    updated.id
                );
            }
        }
        None => {}
    }
    Ok(guard
        .config
        .destination(&updated.id)
        .map_or_else(String::new, revision_of))
}

fn reconcile_removable_probe_after_save(
    guard: &mut DaemonCore,
    dest_id: &DestinationId,
    meta: &crate::removable_drives::DetectedRemovableMetadata,
    was_removable: bool,
    path_changed: bool,
    skip_stale_non_removable: bool,
    pre_check: &PreCheckRemovableState,
) {
    if !meta.is_removable {
        if !skip_stale_non_removable {
            let had_mismatch = guard.probes.dest_uuid_mismatch.remove(dest_id);
            guard.probes.dest_uuid_mismatch_found.remove(dest_id);
            let had_removable_probe = guard.probes.removable_connected.remove(dest_id).is_some();
            guard.probes.removable_reprobe_pending.remove(dest_id);
            if had_mismatch || was_removable || had_removable_probe {
                guard.probes.remove_dest_availability(dest_id);
            }
        }
        return;
    }
    let current_connected = guard.probes.removable_connected.get(dest_id).copied();
    let current_mismatch = guard.probes.dest_uuid_mismatch.contains(dest_id);
    let current_probe_seq = guard.probes.dest_probe_write_seq(dest_id);
    let mismatch_matches_saved = current_mismatch
        && meta.fs_uuid.as_deref().is_some_and(|saved_uuid| {
            guard
                .probes
                .dest_uuid_mismatch_found
                .get(dest_id)
                .is_some_and(|found| found == saved_uuid)
        });
    let current_reachable = guard
        .probes
        .dest_availability
        .get(dest_id)
        .map(|a| a.reachable);
    let non_arming_connected_probe = current_probe_seq != pre_check.probe_write_seq
        && current_reachable == Some(true)
        && !current_mismatch;
    let disconnected_meanwhile = !path_changed
        && current_connected == Some(false)
        && !mismatch_matches_saved
        && !non_arming_connected_probe
        && (pre_check.was_connected == Some(true)
            || current_probe_seq != pre_check.probe_write_seq);
    if !disconnected_meanwhile {
        let now = guard.clock.now_utc();
        let mut ds = guard.load_destination_maintenance_state(dest_id);
        ds.last_connected_at = Some(now);
        ds.last_unplugged_reminded_at = None;
        let _ = guard.store_destination_maintenance_state(dest_id, &ds);
        guard
            .probes
            .removable_connected
            .insert(dest_id.clone(), true);
        guard.probes.dest_uuid_mismatch.remove(dest_id);
        guard.probes.dest_uuid_mismatch_found.remove(dest_id);
        guard.probes.record_dest_availability(
            dest_id.clone(),
            crate::dbus_api::DestinationAvailabilityDto {
                destination_id: dest_id.as_str().to_string(),
                reachable: true,
                detail: None,
                checked_at_unix: now.unix_timestamp(),
            },
        );
    }
}

#[cfg(test)]
mod tests;
