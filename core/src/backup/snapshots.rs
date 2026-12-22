// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Snapshot listing and streaming read calls (`snapshots`, `ls`, `find`, `diff`, `restore`).

use super::run::{BackupRunError, check_command_succeeded};
use crate::clock::Clock;
use crate::destination::{preflight_availability_with_restic, preflight_check_with_restic};
use crate::model::{BackupId, Destination};
use crate::provider::ResolvedRestic;
use crate::restic::{
    CancelHandle, ResticCommandSpec, ResticExecutionResult, ResticRuntime, StreamingCallbacks,
    run_restic, run_restic_reading, run_restic_streaming_with_events,
};
use crate::secrets::SecretStore;
use crate::snapshot::{BACKUP_TAG_PREFIX, META_TAG_PREFIX, ResticSnapshot};
use std::io::BufRead;
use std::path::Path;

/// Lists all snapshots in `destination` belonging strictly to `backup_id` (`kestic:<backup-id>`).
pub fn list_snapshots_for_backup(
    backup_id: &BackupId,
    access: &SnapshotListAccess<'_>,
) -> Result<Vec<ResticSnapshot>, BackupRunError> {
    let filter = [
        "--tag".to_string(),
        format!("{BACKUP_TAG_PREFIX}{backup_id}"),
    ];
    run_snapshots_listing(access, &filter, true)
}

/// Lists the metadata snapshots of `backup_id` (tag `kestic-meta:<id>`).
pub fn list_meta_snapshots_for_backup(
    backup_id: &BackupId,
    access: &SnapshotListAccess<'_>,
) -> Result<Vec<ResticSnapshot>, BackupRunError> {
    let filter = ["--tag".to_string(), format!("{META_TAG_PREFIX}{backup_id}")];
    run_snapshots_listing(access, &filter, true)
}

/// Like [`list_meta_snapshots_for_backup`], without re-running `ssh-keyscan` when the caller
/// already verified the SFTP host key in the same run.
pub fn list_meta_snapshots_after_host_key_check(
    backup_id: &BackupId,
    access: &SnapshotListAccess<'_>,
) -> Result<Vec<ResticSnapshot>, BackupRunError> {
    let filter = ["--tag".to_string(), format!("{META_TAG_PREFIX}{backup_id}")];
    run_snapshots_listing(access, &filter, false)
}

/// What a `restic snapshots` call needs to reach a destination.
pub struct SnapshotListAccess<'a> {
    pub destination: &'a Destination,
    pub resolved: &'a ResolvedRestic,
    pub kestic_binary: &'a Path,
    pub secret_store: &'a dyn SecretStore,
    pub clock: &'a dyn Clock,
    pub extra_env: &'a [(&'a str, &'a str)],
    /// The session's `$XDG_RUNTIME_DIR` (see [`ResticRuntime::runtime_dir`]).
    pub runtime_dir: Option<&'a Path>,
    /// The ssh configuration file (see [`ResticRuntime::ssh_config`]).
    pub ssh_config: Option<&'a Path>,
}

impl<'a> SnapshotListAccess<'a> {
    /// Builds a [`SnapshotListAccess`] for `destination` from an existing [`ResticRuntime`].
    pub fn from_runtime(
        runtime: &'a ResticRuntime<'a>,
        destination: &'a Destination,
        extra_env: &'a [(&'a str, &'a str)],
    ) -> Self {
        Self {
            destination,
            resolved: runtime.resolved,
            kestic_binary: runtime.kestic_binary,
            secret_store: runtime.secret_store,
            clock: runtime.clock,
            extra_env,
            runtime_dir: runtime.runtime_dir,
            ssh_config: runtime.ssh_config,
        }
    }

    fn runtime(&self) -> ResticRuntime<'_> {
        ResticRuntime {
            resolved: self.resolved,
            kestic_binary: self.kestic_binary,
            secret_store: self.secret_store,
            clock: self.clock,
            cache_dir: None,
            runtime_dir: self.runtime_dir,
            ssh_config: self.ssh_config,
        }
    }
}

/// CPU and IO priority of a restic call that reads or restores snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Priority {
    /// A query or a dry run the user waits for.
    Normal,
    /// A restore run.
    Low,
}

/// The restic call of `args` in the destination of `access`.
fn spec_for(
    access: &SnapshotListAccess<'_>,
    args: Vec<String>,
    priority: Priority,
) -> ResticCommandSpec {
    let mut spec = ResticCommandSpec::for_destination(
        &access.resolved.binary,
        access.kestic_binary,
        access.destination,
        args,
    )
    .with_ssh_config(access.ssh_config);
    spec.low_priority = priority == Priority::Low;
    spec
}

/// The arguments of `restic snapshots` with the extra `filter` arguments.
pub(crate) fn snapshots_args(filter: &[String]) -> Vec<String> {
    let mut args = vec!["snapshots".to_string(), "--no-lock".to_string()];
    args.extend(filter.iter().cloned());
    args
}

/// A call cancelled before restic started (e.g. while the destination was checked) starts no
/// process.
fn refuse_if_cancelled(cancel: Option<&CancelHandle>) -> Result<(), BackupRunError> {
    if cancel.is_some_and(CancelHandle::is_cancelled) {
        return Err(BackupRunError::Cancelled);
    }
    Ok(())
}

/// A restic call that was cancelled while it ran is `Cancelled`.
fn unless_cancelled(res: ResticExecutionResult) -> Result<ResticExecutionResult, BackupRunError> {
    if res.cancelled {
        return Err(BackupRunError::Cancelled);
    }
    Ok(res)
}

/// Runs restic with `args` at normal priority, handing every stdout line unredacted to
/// `on_line`; a cancelled call is `Cancelled`. Whether restic succeeded is left to the caller.
pub(crate) fn run_streaming(
    access: &SnapshotListAccess<'_>,
    args: Vec<String>,
    cancel: Option<&CancelHandle>,
    on_line: &mut dyn FnMut(&str),
) -> Result<ResticExecutionResult, BackupRunError> {
    run_streaming_at(access, args, Priority::Normal, cancel, on_line)
}

/// [`run_streaming`] at `priority`.
pub(super) fn run_streaming_at(
    access: &SnapshotListAccess<'_>,
    args: Vec<String>,
    priority: Priority,
    cancel: Option<&CancelHandle>,
    on_line: &mut dyn FnMut(&str),
) -> Result<ResticExecutionResult, BackupRunError> {
    unless_cancelled(run_streaming_to_end(
        access, args, priority, cancel, on_line,
    )?)
}

/// Like [`run_streaming_to_end`], but also delivers parsed stderr events live via `on_event`.
pub(crate) fn run_streaming_to_end_with_events(
    access: &SnapshotListAccess<'_>,
    args: Vec<String>,
    priority: Priority,
    cancel: Option<&CancelHandle>,
    on_line: &mut dyn FnMut(&str),
    on_event: &mut dyn FnMut(&crate::restic::ResticStreamEvent),
) -> Result<ResticExecutionResult, BackupRunError> {
    refuse_if_cancelled(cancel)?;
    Ok(run_restic_streaming_with_events(
        &spec_for(access, args, priority),
        access.destination,
        Some(access.secret_store),
        access.clock,
        cancel,
        access.extra_env,
        StreamingCallbacks { on_line, on_event },
    )?)
}

/// [`run_streaming_at`], but a call cancelled while restic ran returns its result (with
/// `cancelled` set), so the caller keeps what restic reported until then. A call cancelled
/// before it starts is `Cancelled`.
pub(crate) fn run_streaming_to_end(
    access: &SnapshotListAccess<'_>,
    args: Vec<String>,
    priority: Priority,
    cancel: Option<&CancelHandle>,
    on_line: &mut dyn FnMut(&str),
) -> Result<ResticExecutionResult, BackupRunError> {
    run_streaming_to_end_with_events(access, args, priority, cancel, on_line, &mut |_| {})
}

/// Runs restic with `args` at normal priority and hands its whole stdout to `read` as a stream;
/// a cancelled call is `Cancelled`. Whether restic succeeded is left to the caller.
pub(crate) fn run_reading(
    access: &SnapshotListAccess<'_>,
    args: Vec<String>,
    cancel: Option<&CancelHandle>,
    read: &mut dyn FnMut(&mut dyn BufRead),
) -> Result<ResticExecutionResult, BackupRunError> {
    refuse_if_cancelled(cancel)?;
    let res = run_restic_reading(
        &spec_for(access, args, Priority::Normal),
        access.destination,
        Some(access.secret_store),
        access.clock,
        cancel,
        access.extra_env,
        read,
    )?;
    unless_cancelled(res)
}

/// Lists every snapshot in a destination with one `restic snapshots` call, without any tag
/// filter (backup, metadata and foreign snapshots alike).
pub fn list_destination_snapshots(
    access: &SnapshotListAccess<'_>,
) -> Result<Vec<ResticSnapshot>, BackupRunError> {
    run_snapshots_listing(access, &[], true)
}

fn run_snapshots_listing(
    access: &SnapshotListAccess<'_>,
    filter: &[String],
    verify_host_key: bool,
) -> Result<Vec<ResticSnapshot>, BackupRunError> {
    if verify_host_key {
        preflight_check_with_restic(access.destination, &access.runtime())?;
    } else {
        preflight_availability_with_restic(access.destination, &access.runtime())?;
    }

    let spec = spec_for(access, snapshots_args(filter), Priority::Normal);

    let res = run_restic(
        &spec,
        access.destination,
        Some(access.secret_store),
        access.clock,
        None,
        access.extra_env,
        |_| {},
    )?;

    check_command_succeeded(&res)?;

    // `restic snapshots --json` outputs a JSON array line.
    match &res.stdout_json_array {
        Some(line) => Ok(serde_json::from_str(line.0.trim())?),
        None => Ok(Vec::new()),
    }
}

#[cfg(test)]
mod tests;
