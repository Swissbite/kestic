// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Taking backups of another computer over from a destination. A backup is adoptable when a
//! metadata snapshot describes it and no backup of this computer is it or came from it.
//! Adopting creates a backup with a new ID and the definition of the document, writes its own
//! metadata snapshot (naming where it came from), then moves the backup snapshots of the old ID
//! to the new one with a single `restic tag --remove --add`. The old metadata snapshot stays, so
//! other computers still see the old backup as adoptable.

use crate::backup::{BackupRunError, check_command_succeeded, snapshots_args};
use crate::backup::{Source, SourceKind};
use crate::clock::Clock;
use crate::destination::credentials::BackendCredentials;
use crate::destination::{
    DEFAULT_CONNECT_TIMEOUT, preflight_check_destination, verify_sftp_host_key,
};
use crate::meta_snapshot::{
    META_FILE_NAME, MetaBackup, MetaDocument, MetaWriteAccess, execute_meta_write,
    parse_meta_document,
};
use crate::model::{Backup, BackupId, Destination, DestinationId, ModelError, Schedule};
use crate::provider::ResolvedRestic;
use crate::restic::{
    CancelHandle, ResticCommandSpec, ResticExecutionResult, ResticRuntime, run_restic_reading,
};
use crate::restore::target::{HomeMapping, map_to_home};
use crate::secrets::SecretValue;
use crate::snapshot::{BACKUP_TAG_PREFIX, ResticSnapshot, SnapshotId};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

/// Upper bound of a metadata document read back from a destination; a real one is a few KiB.
const META_DOCUMENT_LIMIT: u64 = 1024 * 1024;
/// Snapshot IDs per `restic tag` call: 1000 full IDs stay far below the argument limit, and a
/// history of that size moves with a single call.
const RETAG_CHUNK: usize = 1000;

/// A backup a metadata snapshot describes, as the listing of a destination shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdoptionCandidate {
    pub id: BackupId,
    /// The newest metadata snapshot of the backup.
    pub(crate) meta_snapshot_id: SnapshotId,
    /// The backup snapshots that carry the backup's ID as their only backup ID.
    pub snapshot_count: usize,
    /// Time of the newest of those snapshots (RFC 3339).
    pub latest_time: Option<String>,
    /// Host that wrote the newest of those snapshots.
    pub latest_hostname: Option<String>,
    /// User that wrote the newest of those snapshots.
    pub latest_username: Option<String>,
    /// Time of the oldest of those snapshots (RFC 3339).
    pub(crate) oldest_time: Option<String>,
    /// Time of the oldest metadata snapshot of the backup (RFC 3339).
    pub(crate) first_meta_time: Option<String>,
}

/// A described backup with the document of its newest metadata snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdoptableBackup {
    pub candidate: AdoptionCandidate,
    /// The document; `Err` with the reason when it cannot be read, so the backup is shown but
    /// cannot be taken over.
    pub document: Result<MetaBackup, String>,
}

fn newest_and_oldest_meta(
    snapshots: &[ResticSnapshot],
) -> BTreeMap<&str, (&ResticSnapshot, &ResticSnapshot)> {
    let mut metas: BTreeMap<&str, (&ResticSnapshot, &ResticSnapshot)> = BTreeMap::new();
    for snap in snapshots {
        for id in snap.meta_backup_ids() {
            let (oldest, newest) = metas.entry(id).or_insert((snap, snap));
            if !is_older(snap, newest) {
                *newest = snap;
            }
            if is_older(snap, oldest) {
                *oldest = snap;
            }
        }
    }
    metas
}

/// The backups `snapshots` describe with a metadata snapshot that `configured` does not hold
/// under the same ID, sorted by ID.
fn described_backups(
    snapshots: &[ResticSnapshot],
    configured: &[Backup],
) -> Vec<AdoptionCandidate> {
    let configured: BTreeSet<&str> = configured.iter().map(|b| b.id.as_str()).collect();
    newest_and_oldest_meta(snapshots)
        .into_iter()
        .filter(|(id, _)| !configured.contains(id))
        .filter_map(|(id, (first_meta, meta))| {
            let id = BackupId::parse(id).ok()?;
            let own: Vec<&ResticSnapshot> = snapshots
                .iter()
                .filter(|s| !s.is_meta() && s.unique_backup_id() == Some(id.as_str()))
                .collect();
            let latest = own
                .iter()
                .copied()
                .reduce(|a, b| if is_older(b, a) { a } else { b });
            let oldest = own
                .iter()
                .copied()
                .reduce(|a, b| if is_older(b, a) { b } else { a });
            Some(AdoptionCandidate {
                oldest_time: oldest.map(|s| s.time.clone()),
                first_meta_time: Some(first_meta.time.clone()),
                meta_snapshot_id: meta.id.clone(),
                snapshot_count: own.len(),
                latest_time: latest.map(|s| s.time.clone()),
                latest_hostname: latest.and_then(|s| s.hostname.clone()),
                latest_username: latest.and_then(|s| s.username.clone()),
                id,
            })
        })
        .collect()
}

/// Whether `a` was taken before `b`; a time that does not parse counts as oldest.
fn is_older(a: &ResticSnapshot, b: &ResticSnapshot) -> bool {
    let parse = |s: &ResticSnapshot| OffsetDateTime::parse(&s.time, &Rfc3339).ok();
    match (parse(a), parse(b)) {
        (Some(ta), Some(tb)) => ta < tb,
        (None, Some(_)) => true,
        _ => false,
    }
}

/// Whether `child` is an adoption of `parent` whose move did not finish: its document names
/// `parent` as origin, and `parent` still has a snapshot from before the first metadata snapshot
/// of `child`. An adoption writes that metadata snapshot first and then moves every older
/// snapshot, so a finished one leaves none behind.
fn is_unfinished_adoption(child: &AdoptableBackup, parent: &AdoptionCandidate) -> bool {
    let from_parent = child
        .document
        .as_ref()
        .is_ok_and(|d| d.adopted_from.as_ref() == Some(&parent.id));
    let parse = |t: &Option<String>| {
        t.as_deref()
            .and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok())
    };
    from_parent
        && matches!(
            (parse(&parent.oldest_time), parse(&child.candidate.first_meta_time)),
            (Some(oldest), Some(first_meta)) if oldest < first_meta
        )
}

/// The described backups this computer may take over. Hidden are, following the documents'
/// `adopted_from` in both directions: a backup this computer holds, every backup it came from,
/// and every backup taken over from one of those. Hidden as well is a backup without snapshots
/// next to a listed backup of its lineage: the trace of an adoption whose `tag` failed, and the
/// source whose snapshots all moved to a backup taken over from it. An unfinished adoption
/// ([`is_unfinished_adoption`]) is hidden, too: taking its origin over finishes it.
fn adoptable(entries: Vec<AdoptableBackup>, configured: &[Backup]) -> Vec<AdoptableBackup> {
    let mut hidden: BTreeSet<String> = known_backup_ids(configured)
        .map(|id| id.as_str().to_string())
        .collect();
    let parent = |e: &AdoptableBackup| {
        e.document
            .as_ref()
            .ok()
            .and_then(|d| d.adopted_from.as_ref())
            .map(|id| id.as_str().to_string())
    };
    loop {
        let before = hidden.len();
        for entry in &entries {
            let Some(from) = parent(entry) else { continue };
            if hidden.contains(entry.candidate.id.as_str()) {
                hidden.insert(from);
            } else if hidden.contains(&from) {
                hidden.insert(entry.candidate.id.as_str().to_string());
            }
        }
        if hidden.len() == before {
            break;
        }
    }
    let unfinished: BTreeSet<String> = entries
        .iter()
        .filter(|child| {
            entries
                .iter()
                .any(|parent| is_unfinished_adoption(child, &parent.candidate))
        })
        .map(|e| e.candidate.id.as_str().to_string())
        .collect();
    hidden.extend(unfinished);
    let listed: BTreeSet<String> = entries
        .iter()
        .map(|e| e.candidate.id.as_str().to_string())
        .filter(|id| !hidden.contains(id))
        .collect();
    let listed_parents: BTreeSet<String> = entries
        .iter()
        .filter(|e| listed.contains(e.candidate.id.as_str()))
        .filter_map(parent)
        .collect();
    entries
        .into_iter()
        .filter(|e| !hidden.contains(e.candidate.id.as_str()))
        .filter(|e| {
            e.candidate.snapshot_count > 0
                || (parent(e).is_none_or(|from| !listed.contains(&from))
                    && !listed_parents.contains(e.candidate.id.as_str()))
        })
        .collect()
}

/// IDs of the backup snapshots whose only `kestic:` tag is the one of `from`; metadata
/// snapshots and snapshots with any other `kestic:` tag, even one without an ID, are left alone.
fn snapshots_to_retag(snapshots: &[ResticSnapshot], from: &BackupId) -> Vec<SnapshotId> {
    let own = format!("{BACKUP_TAG_PREFIX}{}", from.as_str());
    snapshots
        .iter()
        .filter(|s| !s.is_meta() && s.unique_backup_id() == Some(from.as_str()))
        .filter(|s| {
            s.tags
                .iter()
                .filter(|t| t.starts_with(BACKUP_TAG_PREFIX))
                .all(|t| *t == own)
        })
        .map(|s| s.id.clone())
        .collect()
}

/// Arguments for `restic tag --remove kestic:<from> --add kestic:<to> <ids...>`.
pub(crate) fn retag_args(from: &str, to: &str, ids: &[String]) -> Vec<String> {
    let mut args = vec![
        "tag".to_string(),
        "--remove".to_string(),
        format!("{BACKUP_TAG_PREFIX}{from}"),
        "--add".to_string(),
        format!("{BACKUP_TAG_PREFIX}{to}"),
    ];
    args.extend(ids.iter().cloned());
    args
}

/// `restic tag --remove kestic:<from> --add kestic:<to> <ids>`, one call per [`RETAG_CHUNK`]
/// IDs, so no snapshot is ever without a backup ID or with both. Without IDs there is no call:
/// restic would change every snapshot of the repository.
fn retag_specs(
    from: &BackupId,
    to: &BackupId,
    snapshot_ids: &[SnapshotId],
    destination: &Destination,
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
) -> Vec<ResticCommandSpec> {
    snapshot_ids
        .chunks(RETAG_CHUNK)
        .map(|ids| {
            let id_strings: Vec<String> = ids.iter().map(|id| id.as_str().to_string()).collect();
            let args = retag_args(&from.to_string(), &to.to_string(), &id_strings);
            let mut spec = ResticCommandSpec::for_destination(
                &resolved.binary,
                kestic_binary,
                destination,
                args,
            );
            spec.low_priority = false;
            spec
        })
        .collect()
}

/// `restic dump --no-lock <snapshot> /kestic-meta.json`.
pub(crate) fn meta_dump_spec(
    meta_snapshot_id: &str,
    destination: &Destination,
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
) -> ResticCommandSpec {
    let args = vec![
        "dump".to_string(),
        "--no-lock".to_string(),
        meta_snapshot_id.to_string(),
        format!("/{META_FILE_NAME}"),
    ];
    let mut spec =
        ResticCommandSpec::for_destination(&resolved.binary, kestic_binary, destination, args);
    spec.json_output = false;
    spec.low_priority = false;
    spec
}

/// The source of `document` on this computer: a folder in the home of the user who wrote the
/// newest snapshot (`username`) moves to the user's `home`; everything else stays.
pub fn mapped_source(document: &MetaBackup, username: Option<&str>, home: Option<&Path>) -> Source {
    let mut source = document.source.clone();
    if source.kind != SourceKind::Folder {
        return source;
    }
    if let HomeMapping::Mapped { dir, .. } =
        map_to_home(&source.path.to_string_lossy(), username, home)
    {
        source.path = PathBuf::from(dir);
    }
    source
}

/// What [`adopted_backup`] needs besides the document.
struct AdoptedAs<'a> {
    pub id: BackupId,
    pub destination_id: DestinationId,
    /// Whether the destination accepting the adopted backup is removable.
    pub destination_removable: bool,
    /// User that wrote the newest snapshot of the backup.
    pub username: Option<&'a str>,
    /// The home of the user of this computer.
    pub home: Option<&'a Path>,
}

/// The backup this computer takes over from `document`: its definition under a new ID on the
/// destination it was found on, the source mapped to the user's home, run conditions and
/// overdue threshold of this computer's defaults. Validates the original schedule before
/// downgrading `Schedule::OnConnect` to `Schedule::ManualOnly` for non-removable destinations.
/// Refused when it does not validate.
fn adopted_backup(document: &MetaBackup, adopted: AdoptedAs<'_>) -> Result<Backup, ModelError> {
    document.schedule.validate()?;
    let mut backup = Backup::with_id(
        adopted.id,
        document.name.clone(),
        mapped_source(document, adopted.username, adopted.home),
        adopted.destination_id,
    )?;
    backup.excludes = document.excludes.clone();
    backup.excludes.normalize_folders(adopted.home);
    backup.schedule = match &document.schedule {
        Schedule::OnConnect { .. } if !adopted.destination_removable => Schedule::ManualOnly,
        other => other.clone(),
    };
    backup.retention = document.retention.clone();
    backup.adopted_from = Some(document.id.clone());
    backup.validate()?;
    Ok(backup)
}

/// Reads the document of `candidate`'s newest metadata snapshot.
fn read_meta_document(
    candidate: &AdoptionCandidate,
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
) -> Result<(Result<MetaBackup, String>, ResticExecutionResult), BackupRunError> {
    if cancel.is_some_and(CancelHandle::is_cancelled) {
        return Err(BackupRunError::Cancelled);
    }
    let spec = meta_dump_spec(
        candidate.meta_snapshot_id.as_str(),
        destination,
        runtime.resolved,
        runtime.kestic_binary,
    )
    .with_ssh_config(runtime.ssh_config)
    .with_cache_dir(runtime.cache_dir);
    let mut bytes = Vec::new();
    let mut read_error = None;
    let res = run_restic_reading(
        &spec,
        destination,
        Some(runtime.secret_store),
        runtime.clock,
        cancel,
        &[],
        &mut |reader: &mut dyn BufRead| {
            if let Err(err) = reader.take(META_DOCUMENT_LIMIT).read_to_end(&mut bytes) {
                read_error = Some(err);
            }
        },
    )?;
    if res.cancelled {
        return Err(BackupRunError::Cancelled);
    }
    let document = match (check_command_succeeded(&res), read_error) {
        (Err(err), _) => Err(err.to_string()),
        (Ok(()), Some(err)) => Err(err.to_string()),
        (Ok(()), None) => parse_meta_document(&bytes, &candidate.id)
            .map(|doc| doc.backup)
            .map_err(|err| err.to_string()),
    };
    Ok((document, res))
}

/// Reads the newest valid metadata document per backup in `snapshots` using `password` and
/// `backend` without requiring anything to be stored in the password store. Corrupt,
/// oversized, or newer-format metadata snapshots are skipped.
pub fn read_meta_documents_with_password_delivery(
    dest: &Destination,
    snapshots: &[ResticSnapshot],
    password: &SecretValue,
    backend: &BackendCredentials,
    runtime: &ResticRuntime<'_>,
    via_env: bool,
) -> Vec<MetaDocument> {
    let mut docs = Vec::new();
    for (raw_id, (_, newest)) in newest_and_oldest_meta(snapshots) {
        let Ok(backup_id) = BackupId::parse(raw_id) else {
            continue;
        };
        let args = vec![
            "dump".to_string(),
            "--no-lock".to_string(),
            newest.id.as_str().to_string(),
            format!("/{META_FILE_NAME}"),
        ];
        let Ok(bytes) = crate::destination::dump_with_password_delivery(
            dest,
            args,
            password,
            backend,
            runtime,
            META_DOCUMENT_LIMIT,
            via_env,
        ) else {
            continue;
        };
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > META_DOCUMENT_LIMIT {
            continue;
        }
        if let Ok(doc) = parse_meta_document(&bytes, &backup_id) {
            docs.push(doc);
        }
    }
    docs
}

/// Lists every snapshot of `destination` (backup, metadata and foreign ones alike).
fn list_snapshots(
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
) -> Result<(Vec<ResticSnapshot>, ResticExecutionResult), BackupRunError> {
    if cancel.is_some_and(CancelHandle::is_cancelled) {
        return Err(BackupRunError::Cancelled);
    }
    let mut spec = ResticCommandSpec::for_destination(
        &runtime.resolved.binary,
        runtime.kestic_binary,
        destination,
        snapshots_args(&[]),
    )
    .with_cache_dir(runtime.cache_dir);
    spec.low_priority = false;
    let res = runtime.run(&spec, destination, cancel, &[], |_| {})?;
    if res.cancelled {
        return Err(BackupRunError::Cancelled);
    }
    check_command_succeeded(&res)?;
    let snapshots = match &res.stdout_json_array {
        Some(line) => serde_json::from_str(line.0.trim())?,
        None => Vec::new(),
    };
    Ok((snapshots, res))
}

/// Lists the snapshots of `destination` and reads the document of every described backup,
/// adoptable or not; every restic call is added to `results`.
fn read_destination(
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    configured: &[Backup],
    cancel: Option<&CancelHandle>,
    results: &mut Vec<ResticExecutionResult>,
) -> Result<(Vec<ResticSnapshot>, Vec<AdoptableBackup>), BackupRunError> {
    preflight_check_destination(destination, DEFAULT_CONNECT_TIMEOUT)?;
    verify_sftp_host_key(destination, runtime.ssh_config)?;
    let (snapshots, res) = list_snapshots(destination, runtime, cancel)?;
    results.push(res);
    let mut entries = Vec::new();
    for candidate in described_backups(&snapshots, configured) {
        let (document, res) = read_meta_document(&candidate, destination, runtime, cancel)?;
        results.push(res);
        entries.push(AdoptableBackup {
            candidate,
            document,
        });
    }
    Ok((snapshots, entries))
}

/// The backups of `destination` this computer may take over, with their documents.
pub fn list_adoptable_backups(
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    configured: &[Backup],
) -> Result<Vec<AdoptableBackup>, BackupRunError> {
    let mut results = Vec::new();
    read_destination(destination, runtime, configured, None, &mut results)
        .map(|(_, entries)| adoptable(entries, configured))
}

/// One adoption run over several backups of one destination.
#[derive(Debug, Default)]
pub struct AdoptRun {
    /// The restic calls in the order they ran.
    pub results: Vec<ResticExecutionResult>,
    /// The backups taken over, in the order of the request.
    pub adopted: Vec<Backup>,
    pub cancelled: bool,
    /// Why the run stopped before every backup was taken over.
    pub error: Option<BackupRunError>,
}

/// What an adoption run needs besides the destination.
pub struct AdoptAccess<'a> {
    pub meta: MetaWriteAccess<'a>,
    /// The backups of this computer, for the adoptable check and the new IDs.
    pub configured: &'a [Backup],
    /// The home of the user of this computer, for the source.
    pub home: Option<&'a Path>,
    /// Called after a backup's snapshots carry its new ID; an error ends the run.
    pub on_adopted: &'a mut dyn FnMut(&Backup) -> Result<(), String>,
}

/// Takes the backups `from` over from `destination`, one after the other. A step that fails or
/// is cancelled ends the run; backups already taken over stay.
pub fn execute_adoption(
    from: &[BackupId],
    destination: &Destination,
    access: &mut AdoptAccess<'_>,
) -> AdoptRun {
    let mut run = AdoptRun::default();
    if let Err(err) = adopt_all(from, destination, access, &mut run) {
        if matches!(err, BackupRunError::Cancelled) {
            run.cancelled = true;
        } else {
            run.error = Some(err);
        }
    }
    run
}

fn not_adoptable(id: &BackupId, reason: &str) -> BackupRunError {
    BackupRunError::InvalidModel(ModelError::InvalidBackup(format!(
        "backup {id} cannot be taken over from this destination: {reason}"
    )))
}

fn adopt_all(
    from: &[BackupId],
    destination: &Destination,
    access: &mut AdoptAccess<'_>,
    run: &mut AdoptRun,
) -> Result<(), BackupRunError> {
    let runtime = access.meta.runtime;
    let cancel = access.meta.cancel;
    let (snapshots, entries) = read_destination(
        destination,
        runtime,
        access.configured,
        cancel,
        &mut run.results,
    )?;
    let listed = adoptable(entries.clone(), access.configured);
    let mut taken: BTreeSet<String> = ids_in_repository(&snapshots);
    taken.extend(access.configured.iter().map(|b| b.id.as_str().to_string()));
    for old in from {
        let entry = listed
            .iter()
            .find(|e| &e.candidate.id == old)
            .ok_or_else(|| not_adoptable(old, "not listed as adoptable"))?;
        let document = entry
            .document
            .as_ref()
            .map_err(|reason| not_adoptable(old, reason))?;
        let new_id = match entries
            .iter()
            .find(|child| is_unfinished_adoption(child, &entry.candidate))
        {
            Some(unfinished) => unfinished.candidate.id.clone(),
            None => BackupId::generate_unique(
                taken
                    .iter()
                    .filter_map(|id| BackupId::parse(id.as_str()).ok())
                    .collect::<Vec<_>>()
                    .iter(),
            )?,
        };
        taken.insert(new_id.as_str().to_string());
        let backup = adopted_backup(
            document,
            AdoptedAs {
                id: new_id,
                destination_id: destination.id.clone(),
                destination_removable: destination.is_removable_or_legacy_media(),
                username: entry.candidate.latest_username.as_deref(),
                home: access.home,
            },
        )?;
        adopt_one(old, &backup, destination, access, run)?;
        (access.on_adopted)(&backup).map_err(|reason| not_adoptable(old, &reason))?;
        run.adopted.push(backup);
    }
    Ok(())
}

/// Writes the metadata snapshot of `backup`, then moves the snapshots of `old` to it. The
/// snapshots are listed again after the metadata snapshot is written, so every snapshot older
/// than it moves.
fn adopt_one(
    old: &BackupId,
    backup: &Backup,
    destination: &Destination,
    access: &AdoptAccess<'_>,
    run: &mut AdoptRun,
) -> Result<(), BackupRunError> {
    let meta = execute_meta_write(backup, destination, &access.meta);
    run.results.extend(meta.results);
    if meta.cancelled && meta.written.is_none() {
        return Err(BackupRunError::Cancelled);
    }
    if let Some(err) = meta.error {
        return Err(err);
    }
    let (snapshots, res) = list_snapshots(destination, access.meta.runtime, access.meta.cancel)?;
    run.results.push(res);
    for chunk in snapshots_to_retag(&snapshots, old).chunks(RETAG_CHUNK) {
        retag_chunk(old, &backup.id, chunk.to_vec(), destination, access, run)?;
    }
    Ok(())
}

/// Moves the snapshots `ids` from `old` to `new`. When `tag` fails because a snapshot was
/// removed meanwhile (restic 0.20 then changes none of them), it runs again for the ones still
/// there; it fails when no snapshot went missing.
fn retag_chunk(
    old: &BackupId,
    new: &BackupId,
    mut ids: Vec<SnapshotId>,
    destination: &Destination,
    access: &AdoptAccess<'_>,
    run: &mut AdoptRun,
) -> Result<(), BackupRunError> {
    let runtime = access.meta.runtime;
    let cancel = access.meta.cancel;
    while !ids.is_empty() {
        if cancel.is_some_and(CancelHandle::is_cancelled) {
            return Err(BackupRunError::Cancelled);
        }
        let spec = retag_specs(
            old,
            new,
            &ids,
            destination,
            runtime.resolved,
            runtime.kestic_binary,
        )
        .remove(0)
        .with_cache_dir(runtime.cache_dir);
        let res = runtime.run(&spec, destination, cancel, &[], |_| {})?;
        // A cancel that arrives after `tag` finished must not drop the snapshots it moved.
        let cancelled = res.cancelled && res.exit_code != 0;
        run.results.push(res);
        if cancelled {
            return Err(BackupRunError::Cancelled);
        }
        let Err(failed) = check_command_succeeded(run.results.last().expect("pushed above")) else {
            return Ok(());
        };
        let (snapshots, res) = list_snapshots(destination, runtime, cancel)?;
        run.results.push(res);
        let remaining: BTreeSet<SnapshotId> =
            snapshots_to_retag(&snapshots, old).into_iter().collect();
        let still: Vec<SnapshotId> = ids
            .iter()
            .filter(|id| remaining.contains(*id))
            .cloned()
            .collect();
        if still.len() == ids.len() {
            return Err(failed);
        }
        ids = still;
    }
    Ok(())
}

/// Every backup ID `snapshots` name, as backup or metadata tag.
fn ids_in_repository(snapshots: &[ResticSnapshot]) -> BTreeSet<String> {
    snapshots
        .iter()
        .flat_map(|s| s.backup_ids().chain(s.meta_backup_ids()))
        .map(str::to_string)
        .collect()
}

// A backup another computer still runs should not be taken over by mistake, so a young snapshot
// of another host warns before it is taken over.
/// A latest snapshot younger than this, from another host, means the other computer probably
/// still runs the backup.
const ADOPTION_RECENT: Duration = Duration::days(7);

/// Whether taking over a backup whose newest snapshot was written at `latest_time` by
/// `latest_hostname` warns that the other computer should stop running it: the snapshot is
/// younger than `ADOPTION_RECENT` by `clock` (a time ahead of the clock counts as young) and its host
/// is not `this_hostname` (an unknown host counts as another one). Without a time there is
/// nothing to judge, so no warning.
pub fn adoption_warning(
    latest_time: Option<OffsetDateTime>,
    latest_hostname: Option<&str>,
    this_hostname: &str,
    clock: &dyn Clock,
) -> bool {
    let Some(latest) = latest_time else {
        return false;
    };
    let other_host = latest_hostname.is_none_or(|host| host.is_empty() || host != this_hostname);
    other_host && clock.now_utc() - latest < ADOPTION_RECENT
}

/// What a repository holds, for the summary after connecting it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepositorySummary {
    /// Snapshots without the Kestic metadata snapshots.
    pub snapshot_count: u64,
    /// The hosts with at least one Kestic backup, sorted by host name.
    pub hosts: Vec<HostBackups>,
    /// Snapshots (without metadata snapshots) without exactly one Kestic backup ID.
    pub untagged_count: u64,
}

/// The Kestic backups of one host in a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostBackups {
    pub hostname: String,
    /// Backups whose newest snapshot the host wrote.
    pub backup_count: u64,
}

/// Counts what `snapshots` hold. Metadata snapshots are Kestic's own bookkeeping and count
/// nowhere. A snapshot with exactly one Kestic backup ID belongs to that backup; any other one
/// (no ID, several IDs, an empty `kestic:` tag) counts as without a Kestic tag, like an
/// unassigned snapshot. Each backup counts once, under the host of its newest snapshot, so a
/// backup taken over from another computer is not counted for both.
pub fn summarize_repository(snapshots: &[ResticSnapshot]) -> RepositorySummary {
    let mut summary = RepositorySummary::default();
    let mut newest: BTreeMap<&str, &ResticSnapshot> = BTreeMap::new();
    for snapshot in snapshots.iter().filter(|s| !s.is_meta()) {
        summary.snapshot_count += 1;
        let Some(id) = snapshot.unique_backup_id() else {
            summary.untagged_count += 1;
            continue;
        };
        let entry = newest.entry(id).or_insert(snapshot);
        if is_older(entry, snapshot) {
            *entry = snapshot;
        }
    }
    let mut per_host: BTreeMap<&str, u64> = BTreeMap::new();
    for snapshot in newest.values() {
        *per_host
            .entry(snapshot.hostname.as_deref().unwrap_or_default())
            .or_default() += 1;
    }
    summary.hosts = per_host
        .into_iter()
        .map(|(hostname, backup_count)| HostBackups {
            hostname: hostname.to_string(),
            backup_count,
        })
        .collect();
    summary
}

/// Whether any of `snapshots` was written by a host other than `this_hostname`; a snapshot
/// without a host name counts as another host's.
pub fn has_other_host(snapshots: &[ResticSnapshot], this_hostname: &str) -> bool {
    snapshots.iter().any(|s| {
        s.hostname
            .as_deref()
            .is_none_or(|h| h.is_empty() || h != this_hostname)
    })
}

/// Every backup ID configured here, including the `adopted_from` origins of configured backups.
fn known_backup_ids(configured: &[Backup]) -> impl Iterator<Item = &BackupId> {
    configured
        .iter()
        .flat_map(|b| std::iter::once(&b.id).chain(b.adopted_from.as_ref()))
}

/// Whether `id` is already configured on this computer or is the origin (`adopted_from`) of a
/// configured backup.
pub fn is_known_backup_id(configured: &[Backup], id: &BackupId) -> bool {
    known_backup_ids(configured).any(|known| known == id)
}

/// First ID in `ids` that is already configured here or that a configured backup was adopted
/// from.
pub fn find_known_backup_id<'a>(
    configured: &[Backup],
    ids: &'a [BackupId],
) -> Option<&'a BackupId> {
    ids.iter().find(|id| is_known_backup_id(configured, id))
}

/// Lists every snapshot of `destination` after checking that it is reachable.
pub fn list_repository_snapshots(
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
) -> Result<Vec<ResticSnapshot>, BackupRunError> {
    preflight_check_destination(destination, DEFAULT_CONNECT_TIMEOUT)?;
    verify_sftp_host_key(destination, runtime.ssh_config)?;
    list_snapshots(destination, runtime, None).map(|(snapshots, _)| snapshots)
}

#[cfg(test)]
mod tests;
