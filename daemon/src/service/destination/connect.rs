// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Connecting an existing repository on a new computer (`ConnectDestination`), plus the
//! short-lived single-use offer to remove the old everyday key (`RemoveOldDailyKey`,
//! `DismissOldDailyKeyOffer`).

use super::host_keys::SftpSetupGuard;
use super::{
    manual_maintenance_when_shared, missing_login, refuse_missing_credentials,
    refuse_missing_program,
};
use crate::dbus_api::{BackendSecrets, ConnectDestinationResultDto, KeyEntryDto};
use crate::service::error::{
    KesticServiceErr, map_destination_err, map_provider_err, map_secret_err,
};
use crate::service::recovery_kit::{KeyFlowSession, key_flow_err};
use crate::service::state::summary::StatePublication;
use crate::service::state::{DaemonCore, ResticDeps};
use kestic_core::adopt::read_meta_documents_with_password_delivery;
use kestic_core::destination::credentials::{BackendCredentials, PreviousSecrets};
use kestic_core::destination::local::canonicalize_local_path;
use kestic_core::destination::repo_identity::RepositoryId;
use kestic_core::destination::{
    is_repository_write_refused, list_snapshots_with_password_delivery,
    prepare_connect_with_fallback, remove_destination_secrets,
};
use kestic_core::keys::files::KeyRuntimeDir;
use kestic_core::keys::flow::{
    ExpectedRole, KeyFlow, KeyFlowDeps, KeyFlowError, KeyFlowLimits, RemovalGrant, Staying,
    StayingAccess,
};
use kestic_core::keys::list::{KeyEntry, KeyList};
use kestic_core::keys::recovery_kit::generate_passphrase;
use kestic_core::keys::secret_text::SecretText;
use kestic_core::meta_snapshot::{MetaDocument, old_daily_key};
use kestic_core::model::{
    Destination, DestinationId, DestinationKind, DestinationSecretRefs, MaintenanceEntrySchedule,
    RunId,
};
use kestic_core::provider::{ResolvedRestic, resolve_and_check_in};
use kestic_core::restic::SECRET_KIND_REPO;
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::secrets::{SecretStore, SecretValue};
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::{KeyFlowCode, KeyRole};
use std::path::Path;
use std::sync::{Arc, Mutex};
use time::{Duration, OffsetDateTime};

const OFFER_LIFETIME: Duration = Duration::minutes(10);

/// In-memory offer to remove the old everyday key after connecting with a recovery passphrase.
pub(in crate::service) struct OldDailyKeyOffer {
    dest_id: DestinationId,
    dest_kind: DestinationKind,
    new_daily_key_id: String,
    recovery_key_id: String,
    recovery_passphrase: SecretText,
    recovery_via_env: bool,
    old_daily_key: KeyEntry,
    grant: RemovalGrant,
    expires_at: OffsetDateTime,
}

/// Keeps a candidate destination ID reserved in [`DaemonCore::connecting_dest_ids`] while a
/// connect or add call runs outside the mutex.
pub(super) struct ConnectingIdGuard<'a> {
    shared: &'a Arc<Mutex<DaemonCore>>,
    dest_id: DestinationId,
}

impl Drop for ConnectingIdGuard<'_> {
    fn drop(&mut self) {
        self.shared
            .lock_unpoisoned()
            .connecting_dest_ids
            .remove(&self.dest_id);
    }
}

/// Normalizes a newly supplied destination's server-owned fields and ID (preventing concurrent
/// ID collisions with other in-flight `AddDestination` / `ConnectDestination` calls) and reserves
/// the resulting ID until the returned guard drops.
pub(super) fn claim_new_destination<'a>(
    shared: &'a Arc<Mutex<DaemonCore>>,
    guard: &mut DaemonCore,
    dest: &mut Destination,
) -> Result<ConnectingIdGuard<'a>, KesticServiceErr> {
    if guard.config.destination(&dest.id).is_some() || guard.connecting_dest_ids.contains(&dest.id)
    {
        dest.id = DestinationId::generate_unique(
            guard
                .config
                .destinations
                .iter()
                .map(|d| &d.id)
                .chain(guard.connecting_dest_ids.iter()),
        )
        .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
    }
    dest.secrets = DestinationSecretRefs::for_destination(&dest.id, &dest.kind);
    dest.read_only = false;
    dest.password_via_env = false;
    dest.clear_recovery_kit();
    refuse_missing_program(&dest.kind, guard)?;
    if let Some(existing) =
        guard
            .config
            .find_duplicate_destination_with(&dest.kind, None, canonicalize_local_path)
    {
        return Err(KesticServiceErr::DuplicateLocation(existing.name.clone()));
    }
    guard.connecting_dest_ids.insert(dest.id.clone());
    Ok(ConnectingIdGuard {
        shared,
        dest_id: dest.id.clone(),
    })
}

/// Clears any pending old-daily-key offers belonging to `dest_id` (zeroizing their held
/// recovery passphrases on drop).
pub(in crate::service) fn clear_offers_for(core: &mut DaemonCore, dest_id: &DestinationId) {
    core.old_daily_key_offers
        .retain(|_, offer| &offer.dest_id != dest_id);
}

fn prune_expired_offers(core: &mut DaemonCore, now: OffsetDateTime) {
    core.old_daily_key_offers
        .retain(|_, offer| offer.expires_at > now);
}

/// Prunes expired old-daily-key offers under the daemon core lock so recovery passphrases are
/// zeroized promptly even if no further connect or offer call arrives.
pub(in crate::service) fn prune_expired_offers_locked(shared: &Arc<Mutex<DaemonCore>>) {
    let mut guard = shared.lock_unpoisoned();
    let now = guard.clock.now_utc();
    prune_expired_offers(&mut guard, now);
}

fn parse_connect_input(
    dest_json: &str,
    entered_password: &SecretText,
    backend_secrets_json: &str,
) -> Result<(Destination, BackendCredentials), KesticServiceErr> {
    let check = entered_password
        .with_str(|pw| {
            if pw.is_empty() {
                return Err(KesticServiceErr::InvalidInput(
                    "repository password must not be empty".to_string(),
                ));
            }
            if pw.contains('\0') {
                return Err(KesticServiceErr::InvalidInput(
                    "repository password must not contain NUL".to_string(),
                ));
            }
            Ok(())
        })
        .map_err(|_| KesticServiceErr::InvalidInput("password must be valid UTF-8".to_string()))?;
    check?;
    let dest: Destination = serde_json::from_str(dest_json)
        .map_err(|e| KesticServiceErr::InvalidInput(format!("invalid destination JSON: {e}")))?;
    dest.validate_input()
        .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
    let backend = BackendSecrets::parse(backend_secrets_json)
        .map_err(KesticServiceErr::InvalidInput)?
        .credentials();
    refuse_missing_credentials(&dest, &backend)?;
    if let Some(kind) = missing_login(&backend, &dest.kind) {
        return Err(KesticServiceErr::InvalidInput(format!(
            "missing backend credential `{kind}`"
        )));
    }
    Ok((dest, backend))
}

fn claim_connect_destination<'a>(
    shared: &'a Arc<Mutex<DaemonCore>>,
    mut dest: Destination,
) -> Result<
    (
        Destination,
        ResticDeps,
        ConnectingIdGuard<'a>,
        SftpSetupGuard<'a>,
    ),
    KesticServiceErr,
> {
    let mut guard = shared.lock_unpoisoned();
    let id_guard = claim_new_destination(shared, &mut guard, &mut dest)?;
    let setup_guard = SftpSetupGuard::begin(shared, &mut guard, &dest);
    Ok((dest, guard.restic_deps(), id_guard, setup_guard))
}

fn key_flow_deps<'a>(
    deps: &'a ResticDeps,
    resolved: &'a ResolvedRestic,
    runtime_dir: KeyRuntimeDir,
) -> KeyFlowDeps<'a> {
    KeyFlowDeps {
        resolved,
        kestic_binary: &deps.kestic_binary,
        secret_store: deps.secret_store.as_ref(),
        clock: deps.clock.as_ref(),
        cache_dir: None,
        runtime_dir,
        limits: KeyFlowLimits::default(),
        ssh_config: deps.ssh_config.as_deref(),
    }
}

fn map_list_err(err: &KeyFlowError) -> KesticServiceErr {
    match err {
        KeyFlowError::StoredPasswordWrong => {
            KesticServiceErr::WrongPassword("repository password rejected".to_string())
        }
        other => key_flow_err(other),
    }
}

fn key_entry_dto(entry: &KeyEntry, role: KeyRole) -> KeyEntryDto {
    KeyEntryDto {
        id: entry.id.clone(),
        user_name: entry.user_name.clone(),
        host_name: entry.host_name.clone(),
        created: entry.created.clone(),
        current: entry.current,
        role,
    }
}

fn key_list_dtos(
    entries: &[KeyEntry],
    daily_id: Option<&str>,
    recovery_id: Option<&str>,
    old_daily_id: Option<&str>,
    used_recovery: bool,
) -> Vec<KeyEntryDto> {
    entries
        .iter()
        .map(|entry| {
            let role = if recovery_id == Some(entry.id.as_str()) {
                KeyRole::Recovery
            } else if daily_id == Some(entry.id.as_str())
                || old_daily_id == Some(entry.id.as_str())
                || (!used_recovery && entry.current)
            {
                KeyRole::Daily
            } else {
                KeyRole::Unknown
            };
            key_entry_dto(entry, role)
        })
        .collect()
}

/// Fallback key entries when the final `stored_keys()` check transiently fails right after
/// adding and proving `new_daily_entry`: marks `new_daily_entry` as current and clears stale
/// `current` flags on `initial_keys`.
fn recovery_fallback_entries(initial: &KeyList, new_daily: &KeyEntry) -> Vec<KeyEntry> {
    let mut entries = Vec::with_capacity(initial.entries().len() + 1);
    let mut current_daily = new_daily.clone();
    current_daily.current = true;
    entries.push(current_daily);
    for entry in initial.entries() {
        if entry.id == new_daily.id {
            continue;
        }
        let mut past = entry.clone();
        past.current = false;
        entries.push(past);
    }
    entries
}

struct PreparedOldDailyOffer {
    dto: KeyEntryDto,
    token: String,
    new_daily_key_id: String,
    recovery_key_id: String,
    recovery_via_env: bool,
    old_daily_key: KeyEntry,
    grant: RemovalGrant,
}

fn prepare_old_daily_offer(
    candidate: Option<KeyEntry>,
    new_daily_key_id: &str,
    recovery_key_id: &str,
    recovery_via_env: bool,
    grant: RemovalGrant,
) -> Option<PreparedOldDailyOffer> {
    let old = candidate?;
    if old.id == new_daily_key_id || old.id == recovery_key_id {
        return None;
    }
    let token = RunId::generate().ok()?.as_str().to_string();
    let dto = key_entry_dto(&old, KeyRole::Daily);
    Some(PreparedOldDailyOffer {
        dto,
        token,
        new_daily_key_id: new_daily_key_id.to_string(),
        recovery_key_id: recovery_key_id.to_string(),
        recovery_via_env,
        old_daily_key: old,
        grant,
    })
}

struct PersistDestinationOutcome {
    publication: StatePublication,
    offer: Option<(KeyEntryDto, String)>,
}

struct PersistDestinationError {
    err: KesticServiceErr,
    recovery_passphrase: Option<SecretText>,
}

fn persist_destination_and_offer_under_lock(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &Destination,
    repo_id: Option<&RepositoryId>,
    prepared: Option<PreparedOldDailyOffer>,
    recovery_passphrase: Option<SecretText>,
) -> Result<PersistDestinationOutcome, PersistDestinationError> {
    let mut guard = shared.lock_unpoisoned();
    if let Some(existing) =
        guard
            .config
            .find_duplicate_destination_with(&dest.kind, None, canonicalize_local_path)
    {
        return Err(PersistDestinationError {
            err: KesticServiceErr::DuplicateLocation(existing.name.clone()),
            recovery_passphrase,
        });
    }
    let mut next = guard.config.clone();
    next.destinations.push(dest.clone());
    if let Err(err) = guard.persist_config(next) {
        return Err(PersistDestinationError {
            err,
            recovery_passphrase,
        });
    }
    if let Some(id) = repo_id {
        let _ = guard.history.set_repository_id(&dest.id, id);
    }
    guard.ensure_baselines();
    let offer = match (prepared, recovery_passphrase) {
        (Some(prep), Some(passphrase)) => {
            let now = guard.clock.now_utc();
            prune_expired_offers(&mut guard, now);
            let dto = prep.dto.clone();
            let token = prep.token.clone();
            guard.old_daily_key_offers.insert(
                prep.token,
                OldDailyKeyOffer {
                    dest_id: dest.id.clone(),
                    dest_kind: dest.kind.clone(),
                    new_daily_key_id: prep.new_daily_key_id,
                    recovery_key_id: prep.recovery_key_id,
                    recovery_passphrase: passphrase,
                    recovery_via_env: prep.recovery_via_env,
                    old_daily_key: prep.old_daily_key,
                    grant: prep.grant,
                    expires_at: now + OFFER_LIFETIME,
                },
            );
            Some((dto, token))
        }
        _ => None,
    };
    Ok(PersistDestinationOutcome {
        publication: guard.state_publication(),
        offer,
    })
}

fn persist_destination_under_lock(
    shared: &Arc<Mutex<DaemonCore>>,
    dest: &Destination,
    repo_id: Option<&RepositoryId>,
) -> Result<StatePublication, KesticServiceErr> {
    persist_destination_and_offer_under_lock(shared, dest, repo_id, None, None)
        .map(|outcome| outcome.publication)
        .map_err(|failure| failure.err)
}

fn cleanup_failed_recovery_connect(
    flow: &KeyFlow<'_>,
    dest: &Destination,
    entered_password: &SecretText,
    new_daily: &SecretText,
    via_env: bool,
    secret_store: &dyn SecretStore,
) {
    let _ = remove_destination_secrets(dest, secret_store);
    if flow.added_key().is_none() {
        return;
    }
    if let Err(err) =
        flow.withdraw_added_key_with_entered_password(entered_password, new_daily, via_env)
    {
        eprintln!(
            "kestic-daemon: could not withdraw added key during failed connect of {} ({})",
            dest.id,
            err.kind_name()
        );
    } else {
        let _ = flow.finish();
    }
}

struct ConnectContext<'a> {
    shared: &'a Arc<Mutex<DaemonCore>>,
    dest: Destination,
    backend: &'a BackendCredentials,
    deps: &'a ResticDeps,
    entered_password: SecretText,
    entered_val: SecretValue,
    used_env_password: bool,
    initial_keys: KeyList,
    meta_docs: Vec<MetaDocument>,
    repository_id: Option<RepositoryId>,
}

fn finish_daily_connect(
    ctx: &ConnectContext<'_>,
) -> Result<(ConnectDestinationResultDto, StatePublication), KesticServiceErr> {
    let store = ctx.deps.secret_store.as_ref();
    let mut previous = PreviousSecrets::new(&ctx.dest);
    previous
        .replace(store, SECRET_KIND_REPO, &ctx.entered_val)
        .map_err(map_secret_err)?;
    if let Err(err) = ctx.backend.persist(&ctx.dest, store) {
        previous.restore(store);
        return Err(map_secret_err(err));
    }
    let publication =
        match persist_destination_under_lock(ctx.shared, &ctx.dest, ctx.repository_id.as_ref()) {
            Ok(pub_state) => pub_state,
            Err(err) => {
                let _ = remove_destination_secrets(&ctx.dest, store);
                return Err(err);
            }
        };
    let keys = key_list_dtos(ctx.initial_keys.entries(), None, None, None, false);
    Ok((
        ConnectDestinationResultDto {
            destination_id: ctx.dest.id.as_str().to_string(),
            used_recovery_passphrase: false,
            new_daily_key_added: false,
            read_only: false,
            password_via_env: false,
            old_daily_key: None,
            keys,
            removal_token: None,
        },
        publication,
    ))
}

fn finish_read_only_connect(
    mut ctx: ConnectContext<'_>,
    used_recovery: bool,
) -> Result<(ConnectDestinationResultDto, StatePublication), KesticServiceErr> {
    ctx.dest.read_only = true;
    ctx.dest.password_via_env = ctx.used_env_password;
    ctx.dest.maintenance.prune = MaintenanceEntrySchedule::ManualOnly;
    ctx.dest.maintenance.check = MaintenanceEntrySchedule::ManualOnly;
    ctx.dest.clear_recovery_kit();

    let store = ctx.deps.secret_store.as_ref();
    let mut previous = PreviousSecrets::new(&ctx.dest);
    previous
        .replace(store, SECRET_KIND_REPO, &ctx.entered_val)
        .map_err(map_secret_err)?;
    if let Err(err) = ctx.backend.persist(&ctx.dest, store) {
        previous.restore(store);
        return Err(map_secret_err(err));
    }
    let publication =
        match persist_destination_under_lock(ctx.shared, &ctx.dest, ctx.repository_id.as_ref()) {
            Ok(pub_state) => pub_state,
            Err(err) => {
                let _ = remove_destination_secrets(&ctx.dest, store);
                return Err(err);
            }
        };
    let keys = key_list_dtos(
        ctx.initial_keys.entries(),
        None,
        used_recovery.then_some(ctx.initial_keys.current().id.as_str()),
        None,
        used_recovery,
    );
    Ok((
        ConnectDestinationResultDto {
            destination_id: ctx.dest.id.as_str().to_string(),
            used_recovery_passphrase: used_recovery,
            new_daily_key_added: false,
            read_only: true,
            password_via_env: ctx.used_env_password,
            old_daily_key: None,
            keys,
            removal_token: None,
        },
        publication,
    ))
}

fn finish_key_add_connect(
    mut ctx: ConnectContext<'_>,
    flow: &KeyFlow<'_>,
    used_recovery: bool,
) -> Result<(ConnectDestinationResultDto, StatePublication), KesticServiceErr> {
    let new_daily = generate_passphrase().map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
    let connected = match flow.add_daily_key_with_entered_password(
        &ctx.entered_password,
        &new_daily,
        ctx.used_env_password,
    ) {
        Ok(c) => c,
        Err(KeyFlowError::ReadOnlyRepository(_)) => {
            return finish_read_only_connect(ctx, used_recovery);
        }
        Err(err) => {
            cleanup_failed_recovery_connect(
                flow,
                &ctx.dest,
                &ctx.entered_password,
                &new_daily,
                ctx.used_env_password,
                ctx.deps.secret_store.as_ref(),
            );
            return Err(key_flow_err(&err));
        }
    };
    let (new_daily_entry, entered_entry, grant) = connected.into_parts();
    if let Err(err) = ctx
        .backend
        .persist(&ctx.dest, ctx.deps.secret_store.as_ref())
    {
        cleanup_failed_recovery_connect(
            flow,
            &ctx.dest,
            &ctx.entered_password,
            &new_daily,
            ctx.used_env_password,
            ctx.deps.secret_store.as_ref(),
        );
        return Err(map_secret_err(err));
    }
    let keys_entries: Vec<KeyEntry> = match flow.stored_keys() {
        Ok(keys) => keys.entries().to_vec(),
        Err(_) => recovery_fallback_entries(&ctx.initial_keys, &new_daily_entry),
    };
    let (prepared_offer, recovery_id_for_dto) = if used_recovery {
        ctx.dest.recovery_kit_key_id = Some(entered_entry.id.clone());
        ctx.dest.recovery_kit_created = Some(entered_entry.created.clone());
        ctx.dest.recovery_kit_user_host = Some(entered_entry.user_host());
        let candidate_id = old_daily_key(&ctx.meta_docs, &ctx.initial_keys).map(|e| e.id.clone());
        let candidate =
            candidate_id.and_then(|id| keys_entries.iter().find(|e| e.id == id).cloned());
        let offer = prepare_old_daily_offer(
            candidate,
            &new_daily_entry.id,
            &entered_entry.id,
            ctx.used_env_password,
            grant,
        );
        (offer, Some(entered_entry.id))
    } else {
        ctx.dest.clear_recovery_kit();
        (None, None)
    };
    let PersistDestinationOutcome {
        publication,
        offer: offer_result,
    } = match persist_destination_and_offer_under_lock(
        ctx.shared,
        &ctx.dest,
        ctx.repository_id.as_ref(),
        prepared_offer,
        Some(ctx.entered_password),
    ) {
        Ok(res) => res,
        Err(failure) => {
            if let Some(entered_secret) = failure.recovery_passphrase {
                cleanup_failed_recovery_connect(
                    flow,
                    &ctx.dest,
                    &entered_secret,
                    &new_daily,
                    ctx.used_env_password,
                    ctx.deps.secret_store.as_ref(),
                );
            }
            return Err(failure.err);
        }
    };
    if let Err(err) = flow.finish() {
        eprintln!("kestic-daemon: could not remove connect key flow record: {err}");
    }
    let (old_daily_dto, removal_token) =
        offer_result.map_or((None, None), |(d, t)| (Some(d), Some(t)));
    let keys = key_list_dtos(
        &keys_entries,
        Some(&new_daily_entry.id),
        recovery_id_for_dto.as_deref(),
        old_daily_dto.as_ref().map(|k| k.id.as_str()),
        used_recovery,
    );
    Ok((
        ConnectDestinationResultDto {
            destination_id: ctx.dest.id.as_str().to_string(),
            used_recovery_passphrase: used_recovery,
            new_daily_key_added: true,
            read_only: false,
            password_via_env: false,
            old_daily_key: old_daily_dto,
            keys,
            removal_token,
        },
        publication,
    ))
}

pub(crate) fn connect_destination_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_json: &str,
    entered_password: SecretText,
    backend_secrets_json: &str,
    as_recovery_passphrase: bool,
) -> Result<(ConnectDestinationResultDto, StatePublication), KesticServiceErr> {
    let mut run_lease = ResticBinaryGate::global().read();
    let (dest, backend) = parse_connect_input(dest_json, &entered_password, backend_secrets_json)?;
    let (mut dest, deps, _id_guard, _setup_guard) = claim_connect_destination(shared, dest)?;

    let resolved = resolve_and_check_in(&deps.provider, deps.program_search_path.as_deref())
        .map_err(|e| map_provider_err(&e))?;
    run_lease.bind(&resolved.binary);
    let runtime_dir = KeyRuntimeDir::open(deps.runtime_dir.as_deref().map(Path::as_os_str))
        .map_err(|e| key_flow_err(&e.into()))?;
    let entered_val = entered_password.to_secret_value();
    let runtime = deps.runtime(&resolved);
    let prepared = prepare_connect_with_fallback(&dest, &entered_val, &backend, &runtime)
        .map_err(map_destination_err)?;
    let used_env_password = prepared.used_env_password;
    let snapshots = list_snapshots_with_password_delivery(
        &dest,
        &entered_val,
        &backend,
        &runtime,
        used_env_password,
    );
    manual_maintenance_when_shared(&mut dest, snapshots.as_deref());
    let meta_docs = match &snapshots {
        Ok(snaps) => read_meta_documents_with_password_delivery(
            &dest,
            snaps,
            &entered_val,
            &backend,
            &runtime,
            used_env_password,
        ),
        Err(_) => Vec::new(),
    };
    let flow = KeyFlow::with_backend(
        key_flow_deps(&deps, &resolved, runtime_dir),
        &dest,
        backend.clone(),
    )
    .map_err(|e| key_flow_err(&e))?;
    let initial_keys = flow
        .list_with_entered_password(&entered_password, used_env_password)
        .map_err(|e| map_list_err(&e))?;
    let in_meta = meta_docs
        .iter()
        .any(|d| d.keys.recovery_key_id.as_deref() == Some(initial_keys.current().id.as_str()));
    let used_recovery = as_recovery_passphrase || in_meta;
    let ctx = ConnectContext {
        shared,
        dest,
        backend: &backend,
        deps: &deps,
        entered_password,
        entered_val,
        used_env_password,
        initial_keys,
        meta_docs,
        repository_id: prepared.repository_id,
    };
    if used_recovery || used_env_password {
        finish_key_add_connect(ctx, &flow, used_recovery)
    } else if is_repository_write_refused(&ctx.dest, &ctx.entered_val, &backend, &runtime, false) {
        finish_read_only_connect(ctx, false)
    } else {
        finish_daily_connect(&ctx)
    }
}

fn validate_offer_before_claim(
    shared: &Arc<Mutex<DaemonCore>>,
    id: &DestinationId,
    key_id: &str,
    removal_token: &str,
) -> Result<(), KesticServiceErr> {
    let mut guard = shared.lock_unpoisoned();
    let now = guard.clock.now_utc();
    prune_expired_offers(&mut guard, now);
    let dest = guard
        .config
        .destination(id)
        .ok_or_else(|| KesticServiceErr::NotFound(id.as_str().to_string()))?
        .clone();
    if dest.read_only {
        return Err(KesticServiceErr::ReadOnlyDestination(
            dest.id.as_str().to_string(),
        ));
    }
    let Some(offer) = guard.old_daily_key_offers.get(removal_token) else {
        return Err(KesticServiceErr::NotFound(removal_token.to_string()));
    };
    if &offer.dest_id != id || offer.old_daily_key.id != key_id {
        return Err(KesticServiceErr::InvalidInput(
            "offer does not match destination or key ID".to_string(),
        ));
    }
    if offer.dest_kind != dest.kind {
        return Err(KesticServiceErr::KeyFlowFailed(
            KeyFlowCode::DestinationChanged,
            "destination changed after connecting".to_string(),
        ));
    }
    Ok(())
}

pub(crate) fn remove_old_daily_key_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    dest_id: &str,
    key_id: &str,
    removal_token: &str,
) -> Result<StatePublication, KesticServiceErr> {
    let id =
        DestinationId::parse(dest_id).map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
    validate_offer_before_claim(shared, &id, key_id, removal_token)?;
    let (session, runtime_dir) = KeyFlowSession::open(shared, &id, |dest| {
        if dest.read_only {
            Err(KesticServiceErr::ReadOnlyDestination(
                dest.id.as_str().to_string(),
            ))
        } else {
            Ok(())
        }
    })?;
    let offer = {
        let mut guard = shared.lock_unpoisoned();
        let now = guard.clock.now_utc();
        prune_expired_offers(&mut guard, now);
        guard
            .old_daily_key_offers
            .remove(removal_token)
            .ok_or_else(|| KesticServiceErr::NotFound(removal_token.to_string()))?
    };
    if offer.dest_id != id || offer.old_daily_key.id != key_id {
        return Err(KesticServiceErr::InvalidInput(
            "offer does not match destination or key ID".to_string(),
        ));
    }
    if offer.dest_kind != session.dest.kind {
        return Err(KesticServiceErr::KeyFlowFailed(
            KeyFlowCode::DestinationChanged,
            "destination changed after connecting".to_string(),
        ));
    }
    let flow = session.flow(runtime_dir)?;
    let role = ExpectedRole::OldDailyKey {
        user_name: &offer.old_daily_key.user_name,
        host_name: &offer.old_daily_key.host_name,
        created: &offer.old_daily_key.created,
    };
    let recovery_staying = Staying {
        id: offer.recovery_key_id.clone(),
        access: StayingAccess::for_entered(&offer.recovery_passphrase, offer.recovery_via_env),
    };
    flow.remove_old_daily_key_with_staying(
        &offer.grant,
        &recovery_staying,
        &offer.new_daily_key_id,
        &offer.old_daily_key.id,
        &role,
    )
    .map_err(|e| key_flow_err(&e))?;
    Ok(shared.lock_unpoisoned().state_publication())
}

pub(crate) fn dismiss_old_daily_key_offer_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    removal_token: &str,
) {
    let mut guard = shared.lock_unpoisoned();
    let now = guard.clock.now_utc();
    prune_expired_offers(&mut guard, now);
    guard.old_daily_key_offers.remove(removal_token);
}
