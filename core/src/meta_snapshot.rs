// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Metadata snapshots (glossary: `MetaSnapshot`): one small JSON document per backup, written
//! with `restic backup --stdin` under the single tag `kestic-meta:<backup-id>`, so another
//! computer can take the backup over from the destination. The document holds the backup's
//! name, source, exclude rules, schedule, retention and the IDs of the daily and the recovery
//! key; never a password or a credential.

use crate::backup::{BackupRunError, check_command_succeeded};
use crate::destination::{
    DEFAULT_CONNECT_TIMEOUT, DestinationError, preflight_check_destination, verify_sftp_host_key,
};
use crate::excludes::{ExcludeRules, Source};
use crate::keys::list::{KeyEntry, KeyList};
use crate::model::{Backup, BackupId, Destination, RetentionPolicy, Schedule};
use crate::provider::ResolvedRestic;
use crate::restic::{CancelHandle, ResticCommandSpec, ResticExecutionResult, ResticRuntime};
use crate::snapshot::META_TAG_PREFIX;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;
use thiserror::Error;

/// Version of the document layout; a reader refuses a newer one.
pub const META_FORMAT: u32 = 1;
/// File name of the document inside the snapshot.
pub const META_FILE_NAME: &str = "kestic-meta.json";
/// Number of metadata snapshots kept per backup.
pub const META_KEEP_LAST: u32 = 10;

/// The document of a metadata snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetaDocument {
    pub format: u32,
    pub backup: MetaBackup,
    pub keys: MetaKeys,
}

/// The backup part of a [`MetaDocument`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetaBackup {
    pub id: BackupId,
    pub name: String,
    pub source: Source,
    pub excludes: ExcludeRules,
    pub schedule: Schedule,
    pub retention: RetentionPolicy,
    /// The backup this one was taken over from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adopted_from: Option<BackupId>,
}

/// Key IDs of the destination, in the full form of `restic key list --json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetaKeys {
    /// The key that opened the repository for the write, unless that is the recovery key.
    pub daily_key_id: Option<String>,
    /// The key of the recovery kit, when the repository still has it.
    pub recovery_key_id: Option<String>,
}

/// Why a document was refused.
#[derive(Debug, Error)]
pub enum MetaDocumentError {
    #[error("the metadata document is no valid JSON document: {0}")]
    Malformed(#[from] serde_json::Error),
    #[error("the metadata document has format {0}, newer than this version of Kestic reads")]
    NewerFormat(u32),
    #[error("the metadata document describes backup {found}, not {expected}")]
    OtherBackup { expected: String, found: String },
}

impl MetaBackup {
    /// The backup part of `backup` as the document holds it.
    pub fn of(backup: &Backup) -> Self {
        Self {
            id: backup.id.clone(),
            name: backup.name.clone(),
            source: backup.source.clone(),
            excludes: backup.excludes.clone(),
            schedule: backup.schedule.clone(),
            retention: backup.retention.clone(),
            adopted_from: backup.adopted_from.clone(),
        }
    }
}

impl MetaDocument {
    /// The document of `backup` with the key IDs `keys`.
    pub fn new(backup: &Backup, keys: MetaKeys) -> Self {
        Self {
            format: META_FORMAT,
            backup: MetaBackup::of(backup),
            keys,
        }
    }

    /// The bytes written to restic's standard input.
    pub fn try_to_bytes(&self) -> Result<Vec<u8>, serde_json::Error> {
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    /// The bytes written to restic's standard input.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.try_to_bytes()
            .expect("a metadata document always serialises")
    }
}

impl MetaKeys {
    /// The key IDs for a write that opened the repository with the current key of `keys`.
    /// `recovery_kit_key_id` is the recovery key Kestic recorded for the destination: when it
    /// opened the repository (an instance connected with the recovery passphrase) there is no
    /// daily key to name, and a recorded key that is no longer in the list is not named.
    pub fn from_key_list(keys: &KeyList, recovery_kit_key_id: Option<&str>) -> Self {
        let recovery_key_id = recovery_kit_key_id
            .and_then(|id| keys.get(id))
            .map(|entry| entry.id.clone());
        let current = keys.current();
        let daily_key_id =
            (recovery_key_id.as_deref() != Some(current.id.as_str())).then(|| current.id.clone());
        Self {
            daily_key_id,
            recovery_key_id,
        }
    }
}

/// Fallible variant of [`meta_fingerprint`].
pub fn try_meta_fingerprint(
    backup: &Backup,
    recovery_kit_key_id: Option<&str>,
) -> Result<String, serde_json::Error> {
    let part = serde_json::to_vec(&(MetaBackup::of(backup), recovery_kit_key_id))?;
    let digest = Sha256::digest(&part);
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

/// SHA-256 (hex) over everything of the document that Kestic knows without restic: the backup
/// part and the recorded recovery key. A metadata snapshot is due when the value stored for
/// the backup's destination differs.
pub fn meta_fingerprint(backup: &Backup, recovery_kit_key_id: Option<&str>) -> String {
    try_meta_fingerprint(backup, recovery_kit_key_id)
        .expect("a metadata document always serialises")
}

/// Reads a document dumped from a metadata snapshot of `expected`; a newer format and a
/// document of another backup are refused.
pub fn parse_meta_document(
    bytes: &[u8],
    expected: &BackupId,
) -> Result<MetaDocument, MetaDocumentError> {
    #[derive(Deserialize)]
    struct Head {
        format: u32,
    }
    let head: Head = serde_json::from_slice(bytes)?;
    if head.format > META_FORMAT {
        return Err(MetaDocumentError::NewerFormat(head.format));
    }
    let doc: MetaDocument = serde_json::from_slice(bytes)?;
    if &doc.backup.id != expected {
        return Err(MetaDocumentError::OtherBackup {
            expected: expected.to_string(),
            found: doc.backup.id.to_string(),
        });
    }
    Ok(doc)
}

/// The old daily key an instance that opened the repository with the recovery passphrase can
/// offer to remove: a daily key named by documents whose `recovery_key_id` is the key that
/// opened the repository, still listed in `keys`, and not the current key or any document's
/// recovery key. Returns `None` if multiple distinct candidate daily keys disagree across backups.
pub fn old_daily_key<'a>(documents: &[MetaDocument], keys: &'a KeyList) -> Option<&'a KeyEntry> {
    let current_id = keys.current().id.as_str();
    let any_recovery = |id: &str| {
        documents
            .iter()
            .any(|doc| doc.keys.recovery_key_id.as_deref() == Some(id))
    };
    let mut candidates = std::collections::BTreeSet::new();
    for doc in documents {
        if doc.keys.recovery_key_id.as_deref() != Some(current_id) {
            continue;
        }
        let Some(id) = doc.keys.daily_key_id.as_deref() else {
            continue;
        };
        if id != current_id && !any_recovery(id) && keys.get(id).is_some() {
            candidates.insert(id);
        }
    }
    (candidates.len() == 1)
        .then(|| candidates.into_iter().next())
        .flatten()
        .and_then(|id| keys.get(id))
}

/// `restic key list --json`, read before a document is written.
pub fn meta_key_list_spec(
    destination: &Destination,
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
) -> ResticCommandSpec {
    let mut spec = ResticCommandSpec::for_destination(
        &resolved.binary,
        kestic_binary,
        destination,
        vec!["key".to_string(), "list".to_string()],
    );
    spec.low_priority = false;
    spec
}

/// Arguments for `restic backup --stdin --stdin-filename kestic-meta.json --tag kestic-meta:<id> --group-by tags`.
pub(crate) fn meta_backup_args(tag_suffix: &str) -> Vec<String> {
    vec![
        "backup".to_string(),
        "--stdin".to_string(),
        "--stdin-filename".to_string(),
        META_FILE_NAME.to_string(),
        "--tag".to_string(),
        format!("{META_TAG_PREFIX}{tag_suffix}"),
        "--group-by".to_string(),
        "tags".to_string(),
    ]
}

/// Arguments for `restic forget --tag kestic-meta:<id> --group-by tags --keep-last 10`.
pub(crate) fn meta_forget_args(tag_suffix: &str) -> Vec<String> {
    vec![
        "forget".to_string(),
        "--tag".to_string(),
        format!("{META_TAG_PREFIX}{tag_suffix}"),
        "--group-by".to_string(),
        "tags".to_string(),
        "--keep-last".to_string(),
        META_KEEP_LAST.to_string(),
    ]
}

/// `restic backup --stdin --stdin-filename kestic-meta.json --tag kestic-meta:<id> --group-by
/// tags` with `document` on its standard input.
pub fn meta_backup_spec(
    backup_id: &BackupId,
    destination: &Destination,
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
    document: &[u8],
) -> ResticCommandSpec {
    let args = meta_backup_args(&backup_id.to_string());
    let mut spec =
        ResticCommandSpec::for_destination(&resolved.binary, kestic_binary, destination, args);
    spec.stdin = Some(Arc::from(document));
    spec
}

/// `restic forget --tag kestic-meta:<id> --group-by tags --keep-last 10`: one group per backup,
/// whichever host wrote the snapshots.
pub fn meta_forget_spec(
    backup_id: &BackupId,
    destination: &Destination,
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
) -> ResticCommandSpec {
    let args = meta_forget_args(&backup_id.to_string());
    ResticCommandSpec::for_destination(&resolved.binary, kestic_binary, destination, args)
}

/// `backup --stdin` ends with exit code 3 when it read nothing and stores an empty snapshot; only
/// exit code 0 means the document is in the snapshot.
fn check_document_stored(res: &ResticExecutionResult) -> Result<(), BackupRunError> {
    if res.exit_code == 0 {
        return Ok(());
    }
    Err(BackupRunError::Destination(
        DestinationError::CommandFailed {
            exit_code: res.exit_code,
            message: res.presentation.detail_or_summary(),
            kind: res.presentation.kind.clone(),
        },
    ))
}

/// One metadata write: `key list`, `backup --stdin`, then `forget` when it may run.
#[derive(Debug, Default)]
pub struct MetaWriteRun {
    /// The restic calls in the order they ran.
    pub results: Vec<ResticExecutionResult>,
    /// The document as written; `None` when `backup` did not succeed.
    pub written: Option<MetaDocument>,
    /// `forget` ran and failed after the document was written.
    pub forget_failed: bool,
    /// `forget` did not run because another run held the destination.
    pub forget_skipped: bool,
    pub cancelled: bool,
    /// Why the write stopped before `backup` succeeded.
    pub error: Option<BackupRunError>,
}

/// What a metadata write needs besides the backup and its destination.
pub struct MetaWriteAccess<'a> {
    pub runtime: &'a ResticRuntime<'a>,
    pub cancel: Option<&'a CancelHandle>,
    pub extra_env: &'a [(&'a str, &'a str)],
    /// The recovery key Kestic recorded for the destination.
    pub recovery_kit_key_id: Option<&'a str>,
    /// Asked right before `forget`: whether the run may take the exclusive lock now.
    pub may_forget: &'a dyn Fn() -> bool,
}

/// Writes the metadata snapshot of `backup` to `destination`. Every error is kept in the
/// returned run, so the calls that ran stay on record.
pub fn execute_meta_write(
    backup: &Backup,
    destination: &Destination,
    access: &MetaWriteAccess<'_>,
) -> MetaWriteRun {
    let mut run = MetaWriteRun::default();
    if let Err(err) = write_document(backup, destination, access, &mut run) {
        if matches!(err, BackupRunError::Cancelled) {
            run.cancelled = true;
        } else {
            run.error = Some(err);
        }
    }
    run
}

/// Runs one restic call of a metadata run and keeps its result; a cancel before or during it, or
/// a failing exit code, ends the run with that error.
fn meta_call(
    spec: ResticCommandSpec,
    destination: &Destination,
    access: &MetaWriteAccess<'_>,
    run: &mut MetaWriteRun,
) -> Result<(), BackupRunError> {
    let runtime = access.runtime;
    if access.cancel.is_some_and(CancelHandle::is_cancelled) {
        return Err(BackupRunError::Cancelled);
    }
    let spec = spec
        .with_ssh_config(runtime.ssh_config)
        .with_cache_dir(runtime.cache_dir);
    let res = runtime.run(&spec, destination, access.cancel, access.extra_env, |_| {})?;
    let cancelled = res.cancelled;
    run.results.push(res);
    if cancelled {
        return Err(BackupRunError::Cancelled);
    }
    check_command_succeeded(run.results.last().expect("pushed above"))
}

/// Removes the metadata snapshots of `backup_id` beyond the newest ten, for a write whose own
/// `forget` was skipped. `may_forget` is not asked: the caller holds the destination alone.
pub fn execute_meta_forget(
    backup_id: &BackupId,
    destination: &Destination,
    access: &MetaWriteAccess<'_>,
) -> MetaWriteRun {
    let mut run = MetaWriteRun::default();
    let runtime = access.runtime;
    let result = preflight_check_destination(destination, DEFAULT_CONNECT_TIMEOUT)
        .and_then(|()| verify_sftp_host_key(destination, runtime.ssh_config))
        .map_err(BackupRunError::from)
        .and_then(|()| {
            meta_call(
                meta_forget_spec(
                    backup_id,
                    destination,
                    runtime.resolved,
                    runtime.kestic_binary,
                ),
                destination,
                access,
                &mut run,
            )
        });
    match result {
        Ok(()) => {}
        Err(BackupRunError::Cancelled) => run.cancelled = true,
        Err(err) => run.error = Some(err),
    }
    run
}

fn write_document(
    backup: &Backup,
    destination: &Destination,
    access: &MetaWriteAccess<'_>,
    run: &mut MetaWriteRun,
) -> Result<(), BackupRunError> {
    let runtime = access.runtime;
    let call =
        |spec: ResticCommandSpec, run: &mut MetaWriteRun| meta_call(spec, destination, access, run);

    preflight_check_destination(destination, DEFAULT_CONNECT_TIMEOUT)?;
    verify_sftp_host_key(destination, runtime.ssh_config)?;
    call(
        meta_key_list_spec(destination, runtime.resolved, runtime.kestic_binary),
        run,
    )?;
    let listing = run
        .results
        .last()
        .and_then(|res| res.stdout_json_array.as_ref())
        .map_or_default(|line| line.0.clone());
    let keys = KeyList::parse(&listing).map_err(|err| {
        BackupRunError::InvalidModel(crate::model::ModelError::InvalidBackup(err.to_string()))
    })?;
    let document = MetaDocument::new(
        backup,
        MetaKeys::from_key_list(&keys, access.recovery_kit_key_id),
    );
    let doc_bytes = document.try_to_bytes()?;
    call(
        meta_backup_spec(
            &backup.id,
            destination,
            runtime.resolved,
            runtime.kestic_binary,
            &doc_bytes,
        ),
        run,
    )?;
    check_document_stored(run.results.last().expect("backup ran"))?;
    run.written = Some(document);

    if !(access.may_forget)() {
        run.forget_skipped = true;
        return Ok(());
    }
    match call(
        meta_forget_spec(
            &backup.id,
            destination,
            runtime.resolved,
            runtime.kestic_binary,
        ),
        run,
    ) {
        Ok(()) => {}
        Err(BackupRunError::Cancelled) => run.cancelled = true,
        Err(_) => run.forget_failed = true,
    }
    Ok(())
}

#[cfg(test)]
mod tests;
