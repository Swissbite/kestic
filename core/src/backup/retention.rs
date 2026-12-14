// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Retention (`restic forget`) plan building, dry-run preview parsing, and execution.

use super::run::{BackupRunError, check_command_succeeded};
use crate::destination::{
    DEFAULT_CONNECT_TIMEOUT, preflight_check_destination, preflight_check_with_restic,
};
use crate::model::{Backup, BackupId, Destination, ModelError, RunStatus, UntaggedRetentionConfig};
use crate::provider::ResolvedRestic;
use crate::restic::{
    CancelHandle, ResticCommandSpec, ResticExecutionResult, ResticFailureKind, ResticRuntime,
};
use crate::snapshot::delete::MAX_DELETE_SNAPSHOT_IDS;
use crate::snapshot::{
    BACKUP_TAG_PREFIX, META_TAG_PREFIX, ResticSnapshot, deserialize_null_default,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// Builds the plan of a retention run, `restic forget --tag kestic:<backup-id> --group-by tags
/// --keep-… --dry-run --no-lock`: the preview and the run use the same plan. Never passes
/// `--unsafe-allow-remove-all`.
pub fn build_forget_plan_command_spec(
    backup: &Backup,
    destination: &Destination,
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
) -> Result<ResticCommandSpec, BackupRunError> {
    backup.retention.validate()?;

    let mut args = vec![
        "forget".to_string(),
        "--tag".to_string(),
        backup.tag(),
        "--group-by".to_string(),
        "tags".to_string(),
    ];
    args.extend(backup.retention.to_forget_args());
    args.push("--dry-run".to_string());
    args.push("--no-lock".to_string());

    let mut spec =
        ResticCommandSpec::for_destination(&resolved.binary, kestic_binary, destination, args);
    spec.low_priority = false;
    Ok(spec)
}

/// Builds `restic forget <id…>`, which removes exactly the snapshots `ids` (full IDs, 64 hex
/// digits) and nothing else: no rules and no filter.
pub fn build_forget_ids_command_spec(
    destination: &Destination,
    ids: &[String],
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
) -> Result<ResticCommandSpec, BackupRunError> {
    if ids.is_empty() {
        return Err(
            ModelError::InvalidBackup("forget needs at least one snapshot ID".into()).into(),
        );
    }
    if let Some(bad) = ids.iter().find(|id| !is_full_snapshot_id(id)) {
        return Err(ModelError::InvalidBackup(format!("not a full snapshot ID: {bad:?}")).into());
    }
    let args = forget_ids_args(ids);
    Ok(ResticCommandSpec::for_destination(
        &resolved.binary,
        kestic_binary,
        destination,
        args,
    ))
}

/// The arguments of `restic forget <id…>`.
pub(crate) fn forget_ids_args(ids: &[String]) -> Vec<String> {
    std::iter::once("forget".to_string())
        .chain(ids.iter().cloned())
        .collect()
}

/// A full restic snapshot ID: 64 lowercase hex digits.
fn is_full_snapshot_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether the retention of `backup_id` may remove `snap`: its only `kestic:` tag is the
/// backup's own, and it is no metadata snapshot. A snapshot with more than one `kestic:` tag
/// (another backup's, the same one twice, or one without an ID) is kept.
fn removable_by(snap: &ResticSnapshot, backup_id: &BackupId) -> bool {
    let own = format!("{BACKUP_TAG_PREFIX}{backup_id}");
    let mut backup_tags = snap
        .tags
        .iter()
        .filter(|t| t.starts_with(BACKUP_TAG_PREFIX));
    let only_own = backup_tags.next() == Some(&own) && backup_tags.next().is_none();
    only_own && !snap.is_meta()
}

/// Single snapshot verdict (keep or remove) in `restic forget --dry-run --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgetPreviewSnapshot {
    pub snapshot_id: String,
    pub short_id: String,
    pub time: String,
    pub hostname: String,
    pub paths: Vec<String>,
    /// `"keep"` or `"remove"`.
    pub action: String,
    /// Matched reasons from restic (`Reasons`), e.g. `"daily snapshot"`.
    pub reasons: Vec<String>,
}

/// Parsed preview of `restic forget --dry-run --no-lock --json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgetPreviewResult {
    pub backup_id: String,
    pub snapshots: Vec<ForgetPreviewSnapshot>,
    pub keep_count: usize,
    pub remove_count: usize,
}

impl ForgetPreviewResult {
    /// Full IDs of the snapshots to remove, newest first.
    pub fn removal_ids(&self) -> Vec<String> {
        self.snapshots
            .iter()
            .filter(|s| s.action == "remove")
            .map(|s| s.snapshot_id.clone())
            .collect()
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawForgetReason {
    snapshot: Option<ResticSnapshot>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    matches: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawForgetGroup {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    keep: Vec<ResticSnapshot>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    remove: Vec<ResticSnapshot>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    reasons: Vec<RawForgetReason>,
}

fn forget_preview_snapshot(
    snap: ResticSnapshot,
    action: &str,
    reasons: Vec<String>,
) -> ForgetPreviewSnapshot {
    let short_id = snap.short_id.unwrap_or_else(|| snap.id.short().to_string());
    ForgetPreviewSnapshot {
        snapshot_id: snap.id.as_str().to_string(),
        short_id,
        time: snap.time.to_string(),
        hostname: snap.hostname.unwrap_or_default(),
        paths: snap.paths,
        action: action.to_string(),
        reasons,
    }
}

/// Parses JSON array lines emitted by `restic forget --json` (tolerant parsing). A snapshot
/// restic would remove stays `keep` unless the retention of `backup_id` may remove it
/// (only its own `kestic:` tag).
pub fn parse_forget_json_output(
    backup_id: &BackupId,
    log_lines: &[String],
) -> Result<ForgetPreviewResult, serde_json::Error> {
    parse_forget_json_output_with(backup_id.as_str(), log_lines, |snap| {
        removable_by(snap, backup_id)
    })
}

fn parse_forget_json_output_with(
    label: &str,
    log_lines: &[String],
    can_remove: impl Fn(&ResticSnapshot) -> bool,
) -> Result<ForgetPreviewResult, serde_json::Error> {
    let mut result = ForgetPreviewResult {
        backup_id: label.to_string(),
        snapshots: Vec::new(),
        keep_count: 0,
        remove_count: 0,
    };

    for line in log_lines {
        let trimmed = line.trim();
        if !trimmed.starts_with('[') {
            continue;
        }
        let groups: Vec<RawForgetGroup> = serde_json::from_str(trimmed)?;
        for group in groups {
            let mut reasons_by_id: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for r in group.reasons {
                if let Some(snap) = r.snapshot {
                    reasons_by_id.insert(snap.id.as_str().to_string(), r.matches);
                }
            }

            for snap in group.keep {
                let reasons = reasons_by_id.remove(snap.id.as_str()).unwrap_or_default();
                result.keep_count += 1;
                result
                    .snapshots
                    .push(forget_preview_snapshot(snap, "keep", reasons));
            }

            for snap in group.remove {
                let action = if can_remove(&snap) {
                    result.remove_count += 1;
                    "remove"
                } else {
                    result.keep_count += 1;
                    "keep"
                };
                result
                    .snapshots
                    .push(forget_preview_snapshot(snap, action, Vec::new()));
            }
        }
        break;
    }

    // Sort newest first using parsed RFC 3339 timestamps (handling differing offsets/precision).
    result.snapshots.sort_by(|a, b| {
        let ta = OffsetDateTime::parse(&a.time, &Rfc3339).ok();
        let tb = OffsetDateTime::parse(&b.time, &Rfc3339).ok();
        match (ta, tb) {
            (Some(pa), Some(pb)) => pb.cmp(&pa),
            _ => b.time.cmp(&a.time),
        }
        .then_with(|| a.snapshot_id.cmp(&b.snapshot_id))
    });
    Ok(result)
}

/// Runs the plan `restic forget --dry-run --no-lock` for the retention preview.
pub fn execute_forget_dry_run_with(
    backup: &Backup,
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
) -> Result<ForgetPreviewResult, BackupRunError> {
    preflight_check_with_restic(destination, runtime)?;
    let res = run_forget_plan(backup, destination, runtime, cancel, extra_env)?;
    if res.presentation.status == RunStatus::Cancelled {
        return Err(BackupRunError::Cancelled);
    }
    check_command_succeeded(&res)?;
    read_forget_plan(&backup.id, &res)
}

fn run_forget_plan(
    backup: &Backup,
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
) -> Result<ResticExecutionResult, BackupRunError> {
    let spec = build_forget_plan_command_spec(
        backup,
        destination,
        runtime.resolved,
        runtime.kestic_binary,
    )?
    .with_cache_dir(runtime.cache_dir);
    Ok(runtime.run(&spec, destination, cancel, extra_env, |_| {})?)
}

/// Reads the plan from the JSON line as restic wrote it: redacting a secret that happens to
/// equal a tag or part of an ID would change the data.
fn read_forget_plan(
    backup_id: &BackupId,
    res: &ResticExecutionResult,
) -> Result<ForgetPreviewResult, BackupRunError> {
    read_forget_plan_with(res, |lines| parse_forget_json_output(backup_id, lines))
}

fn read_forget_plan_with(
    res: &ResticExecutionResult,
    parse: impl FnOnce(&[String]) -> Result<ForgetPreviewResult, serde_json::Error>,
) -> Result<ForgetPreviewResult, BackupRunError> {
    if res.stdout_json_array.is_none() && !res.log_lines.iter().all(|l| l.trim().is_empty()) {
        return Err(BackupRunError::Io(std::io::Error::new(
            ErrorKind::InvalidData,
            "restic forget exited 0 without a JSON plan",
        )));
    }
    let lines: Vec<String> = res
        .stdout_json_array
        .iter()
        .map(|line| line.0.clone())
        .collect();
    Ok(parse(&lines)?)
}

/// One retention run of a backup: the plan, then one `restic forget <id…>` with the snapshots
/// the plan removes, when there are any.
#[derive(Debug)]
pub struct RetentionRun {
    pub plan: ResticExecutionResult,
    pub forget: Option<ResticExecutionResult>,
    /// The snapshot IDs passed to `forget`; empty when it did not run.
    pub forget_ids: Vec<String>,
    /// Cancelled during the plan, before `forget`, or during `forget` before it could finish.
    pub cancelled: bool,
    /// Why no `forget` could follow a plan that ran: its output was unreadable, or `forget`
    /// could not be started.
    pub error: Option<BackupRunError>,
}

impl RetentionRun {
    /// The restic calls in the order they ran.
    pub fn results(&self) -> impl Iterator<Item = &ResticExecutionResult> {
        std::iter::once(&self.plan).chain(self.forget.as_ref())
    }

    /// The call that decides the outcome: `forget` when it ran, else the plan.
    pub fn last(&self) -> &ResticExecutionResult {
        self.forget.as_ref().unwrap_or(&self.plan)
    }

    /// Whether the retention is done: not cancelled, no error and the deciding call ended with
    /// exit 0.
    pub fn succeeded(&self) -> bool {
        !self.cancelled
            && self.error.is_none()
            && self.last().exit_code == 0
            && self.last().presentation.kind != ResticFailureKind::AppendOnly
    }

    /// Number of snapshots removed; `None` unless the run succeeded.
    pub fn removed_count(&self) -> Option<u64> {
        if !self.succeeded() {
            return None;
        }
        u64::try_from(self.forget_ids.len()).ok()
    }
}

/// Runs the retention of `backup`: the plan, then `forget <id…>` with its remove list
/// ([`ForgetPreviewResult::removal_ids`]); no `forget` when the list is empty, the plan failed
/// or the run was cancelled. Once the plan ran, every later error is kept in
/// [`RetentionRun::error`], so the plan stays on record.
pub fn execute_retention(
    backup: &Backup,
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
) -> Result<RetentionRun, BackupRunError> {
    preflight_check_destination(destination, DEFAULT_CONNECT_TIMEOUT)?;
    let plan = run_forget_plan(backup, destination, runtime, cancel, extra_env)?;
    let mut run = RetentionRun {
        cancelled: plan.cancelled,
        plan,
        forget: None,
        forget_ids: Vec::new(),
        error: None,
    };
    if run.cancelled || run.plan.exit_code != 0 {
        return Ok(run);
    }
    let ids = match read_forget_plan(&backup.id, &run.plan) {
        Ok(plan) => plan.removal_ids(),
        Err(err) => {
            run.error = Some(err);
            return Ok(run);
        }
    };
    if ids.is_empty() {
        return Ok(run);
    }
    if cancel.is_some_and(CancelHandle::is_cancelled) {
        run.cancelled = true;
        return Ok(run);
    }
    let forget =
        build_forget_ids_command_spec(destination, &ids, runtime.resolved, runtime.kestic_binary)
            .and_then(|spec| {
                let spec = spec.with_cache_dir(runtime.cache_dir);
                Ok(runtime.run(&spec, destination, cancel, extra_env, |_| {})?)
            });
    run.forget_ids = ids;
    match forget {
        Ok(forget) => {
            run.cancelled = forget.cancelled && forget.exit_code != 0;
            run.forget = Some(forget);
        }
        Err(err) => run.error = Some(err),
    }
    Ok(run)
}

/// Helper distinguishing Exit 11 (exclusive lock contention during `forget`).
pub fn is_forget_lock_failure(res: &ResticExecutionResult) -> bool {
    res.exit_code == 11 || res.presentation.kind == ResticFailureKind::RepositoryLocked
}

/// Builds the plan of an opt-in untagged/custom-tag destination retention run:
/// `restic forget --group-by host,paths [--tag <custom>] --keep-… --dry-run --no-lock`.
/// Never passes `--group-by tags` or `--unsafe-allow-remove-all`.
pub fn build_untagged_forget_plan_command_spec(
    config: &UntaggedRetentionConfig,
    destination: &Destination,
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
) -> Result<ResticCommandSpec, BackupRunError> {
    config.validate()?;
    let mut args = vec![
        "forget".to_string(),
        "--group-by".to_string(),
        "host,paths".to_string(),
    ];
    if let Some(tag) = config
        .tag_filter
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        args.push("--tag".to_string());
        args.push(tag.to_string());
    }
    args.extend(config.policy.to_forget_args());
    args.push("--dry-run".to_string());
    args.push("--no-lock".to_string());

    let mut spec =
        ResticCommandSpec::for_destination(&resolved.binary, kestic_binary, destination, args);
    spec.low_priority = false;
    Ok(spec)
}

/// Whether untagged/custom-tag retention may remove `snap`: it must have zero `kestic:*` or
/// `kestic-meta:*` tags (and must not be a metadata snapshot), and if `tag_filter` is set,
/// must carry that exact tag.
pub fn untagged_removable(snap: &ResticSnapshot, tag_filter: Option<&str>) -> bool {
    if snap.is_meta()
        || snap
            .tags
            .iter()
            .any(|t| t.starts_with(BACKUP_TAG_PREFIX) || t.starts_with(META_TAG_PREFIX))
    {
        return false;
    }
    match tag_filter.map(str::trim).filter(|t| !t.is_empty()) {
        Some(tag) => snap.tags.iter().any(|t| t == tag),
        None => true,
    }
}

/// Parses `restic forget --dry-run --json` output for untagged/custom-tag destination retention,
/// keeping any snapshot that has `kestic:*` or `kestic-meta:*` tags.
pub fn parse_untagged_forget_json_output(
    tag_filter: Option<&str>,
    log_lines: &[String],
) -> Result<ForgetPreviewResult, serde_json::Error> {
    parse_forget_json_output_with("", log_lines, |snap| untagged_removable(snap, tag_filter))
}

/// Outcome of an opt-in untagged/custom-tag retention run on a destination.
#[derive(Debug)]
pub struct UntaggedRetentionRun {
    pub plan: ResticExecutionResult,
    pub forgets: Vec<ResticExecutionResult>,
    pub forget_ids: Vec<String>,
    pub cancelled: bool,
    pub error: Option<BackupRunError>,
}

impl UntaggedRetentionRun {
    pub fn succeeded(&self) -> bool {
        !self.cancelled
            && self.error.is_none()
            && self.last().exit_code == 0
            && self.last().presentation.kind != ResticFailureKind::AppendOnly
    }

    pub fn last(&self) -> &ResticExecutionResult {
        self.forgets.last().unwrap_or(&self.plan)
    }
}

/// Executes opt-in untagged/custom-tag retention on `destination` when enabled, chunking
/// `forget <id…>` in batches of `MAX_DELETE_SNAPSHOT_IDS`.
pub fn execute_untagged_retention(
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
) -> Result<Option<UntaggedRetentionRun>, BackupRunError> {
    if !destination.untagged_retention.enabled {
        return Ok(None);
    }
    preflight_check_destination(destination, DEFAULT_CONNECT_TIMEOUT)?;
    let spec = build_untagged_forget_plan_command_spec(
        &destination.untagged_retention,
        destination,
        runtime.resolved,
        runtime.kestic_binary,
    )?
    .with_cache_dir(runtime.cache_dir);
    let plan = runtime.run(&spec, destination, cancel, extra_env, |_| {})?;
    let mut run = UntaggedRetentionRun {
        cancelled: plan.cancelled,
        plan,
        forgets: Vec::new(),
        forget_ids: Vec::new(),
        error: None,
    };
    if run.cancelled || run.plan.exit_code != 0 {
        return Ok(Some(run));
    }

    let ids = match read_forget_plan_with(&run.plan, |lines| {
        parse_untagged_forget_json_output(
            destination.untagged_retention.tag_filter.as_deref(),
            lines,
        )
    }) {
        Ok(parsed) => parsed.removal_ids(),
        Err(err) => {
            run.error = Some(err);
            return Ok(Some(run));
        }
    };
    if ids.is_empty() {
        return Ok(Some(run));
    }

    for chunk in ids.chunks(MAX_DELETE_SNAPSHOT_IDS) {
        if cancel.is_some_and(CancelHandle::is_cancelled) {
            run.cancelled = true;
            return Ok(Some(run));
        }
        match build_forget_ids_command_spec(
            destination,
            chunk,
            runtime.resolved,
            runtime.kestic_binary,
        )
        .and_then(|spec| {
            let spec = spec.with_cache_dir(runtime.cache_dir);
            Ok(runtime.run(&spec, destination, cancel, extra_env, |_| {})?)
        }) {
            Ok(res) => {
                let failed = res.exit_code != 0;
                let cancelled = res.cancelled && failed;
                run.forget_ids.extend(chunk.iter().cloned());
                run.forgets.push(res);
                if cancelled {
                    run.cancelled = true;
                    return Ok(Some(run));
                }
                if failed {
                    return Ok(Some(run));
                }
            }
            Err(err) => {
                run.error = Some(err);
                return Ok(Some(run));
            }
        }
    }

    Ok(Some(run))
}

#[cfg(test)]
mod tests;
