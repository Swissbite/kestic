// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination maintenance (`prune`, `prune --dry-run --no-lock`, `check`) and stale-lock
//! inspection/unlock.

use crate::backup::{BackupRunError, check_command_succeeded};
use crate::destination::{
    DEFAULT_CONNECT_TIMEOUT, DestinationError, preflight_availability_with_restic,
    preflight_check_destination, preflight_check_with_restic, verify_sftp_host_key,
};
use crate::model::{CheckSummary, Destination, RunStatus};
use crate::provider::ResolvedRestic;
use crate::restic::{
    CancelHandle, ResticCommandSpec, ResticExecutionResult, ResticFailureKind, ResticRuntime,
};
use crate::run::log;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

/// First restic version whose `prune` writes its result as JSON with `--json`.
pub const PRUNE_JSON_MIN_VERSION: Version = Version::new(0, 20, 0);

/// Builds a [`ResticCommandSpec`] for `restic prune` or `restic prune --dry-run --no-lock`.
///
/// The real `prune` asks for JSON output when restic writes it (see
/// [`PRUNE_JSON_MIN_VERSION`]); older versions and the dry run print text only.
pub fn build_prune_command_spec(
    destination: &Destination,
    dry_run: bool,
    no_lock: bool,
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
) -> ResticCommandSpec {
    let mut args = vec!["prune".to_string()];
    if dry_run {
        args.push("--dry-run".to_string());
    }
    if no_lock {
        args.push("--no-lock".to_string());
    }
    let mut spec =
        ResticCommandSpec::for_destination(&resolved.binary, kestic_binary, destination, args);
    spec.json_output = !dry_run && resolved.version >= PRUNE_JSON_MIN_VERSION;
    spec.low_priority = !dry_run;
    spec
}

/// Builds a [`ResticCommandSpec`] for `restic check` without `--read-data`.
pub fn build_check_command_spec(
    destination: &Destination,
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
) -> ResticCommandSpec {
    ResticCommandSpec::for_destination(
        &resolved.binary,
        kestic_binary,
        destination,
        vec!["check".to_string()],
    )
}

/// Parsed preview output of `restic prune --dry-run --no-lock`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrunePreviewSummary {
    pub delete_packs: Option<u64>,
    pub keep_packs: Option<u64>,
    pub(crate) freed_summary: Option<String>,
    pub transparent_command: String,
}

impl PrunePreviewSummary {
    /// The size restic names in its summary line (`3.4 MiB` of `to delete: 12 packs (3.4 MiB)`):
    /// the first number with a binary unit. restic's line is English, so only this part is shown.
    pub fn freed_size(&self) -> Option<String> {
        let line = self.freed_summary.as_deref()?;
        line.char_indices()
            .filter(|(start, c)| c.is_ascii_digit() && valid_size_start(&line[..*start]))
            .find_map(|(start, _)| size_at(&line[start..]))
            .map(str::to_string)
    }

    /// The freed size in bytes, parsed from [`Self::freed_size`].
    pub fn freed_bytes(&self) -> Option<u64> {
        parse_restic_size(&self.freed_size()?)
    }
}

/// Only allows a size to start at whitespace, `(`, `[`, start of line, or after `v<digits>.`.
fn valid_size_start(prefix: &str) -> bool {
    if prefix.is_empty() || prefix.ends_with(|c: char| c.is_whitespace() || c == '(' || c == '[') {
        return true;
    }
    if let Some(before_dot) = prefix.strip_suffix('.') {
        let digits_stripped = before_dot.trim_end_matches(|c: char| c.is_ascii_digit());
        return digits_stripped.len() < before_dot.len()
            && (digits_stripped == "v"
                || digits_stripped
                    .strip_suffix('v')
                    .is_some_and(|p| p.ends_with(char::is_whitespace)));
    }
    false
}

/// The size at the start of `text`: digits, an optional fraction, at most one blank, and `B`,
/// `KiB`, `MiB`, `GiB` or `TiB`.
fn size_at(text: &str) -> Option<&str> {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let match_unit = |s: &str| {
        UNITS.into_iter().find(|u| {
            s.strip_prefix(u).is_some_and(|after| {
                !after
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '/'))
            })
        })
    };
    let digits = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let mut end = digits(text);
    if end == 0 {
        return None;
    }
    if let Some(fraction) = text[end..].strip_prefix('.') {
        let n = digits(fraction);
        if n > 0 {
            end += 1 + n;
        }
    }
    let mut rest = &text[end..];
    if let Some(blank) = rest.chars().next().filter(|c| c.is_whitespace()) {
        let after = &rest[blank.len_utf8()..];
        if match_unit(after).is_some() {
            end += blank.len_utf8();
            rest = after;
        }
    }
    let unit = match_unit(rest)?;
    Some(&text[..end + unit.len()])
}

/// Parses human-readable `restic prune --dry-run` output tolerantly.
fn parse_prune_dry_run_output(
    lines: &[String],
    transparent_command: String,
) -> PrunePreviewSummary {
    let mut total_prune_line: Option<String> = None;
    let mut to_delete_line: Option<String> = None;
    let mut will_remove_line: Option<String> = None;
    let mut to_keep_line: Option<String> = None;
    let mut remaining_line: Option<String> = None;

    for line in lines {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("total prune:") && total_prune_line.is_none() {
            total_prune_line = Some(trimmed.to_string());
        } else if lower.starts_with("to delete:") && to_delete_line.is_none() {
            to_delete_line = Some(trimmed.to_string());
        } else if lower.contains("will remove") && will_remove_line.is_none() {
            will_remove_line = Some(trimmed.to_string());
        }
        if lower.starts_with("to keep:") && to_keep_line.is_none() {
            to_keep_line = Some(trimmed.to_string());
        } else if lower.starts_with("remaining:") && remaining_line.is_none() {
            remaining_line = Some(trimmed.to_string());
        }
    }

    let delete_packs = total_prune_line
        .as_deref()
        .and_then(extract_pack_count)
        .or_else(|| to_delete_line.as_deref().and_then(extract_pack_count));
    let keep_packs = to_keep_line
        .as_deref()
        .and_then(extract_pack_count)
        .or_else(|| remaining_line.as_deref().and_then(extract_pack_count));

    PrunePreviewSummary {
        delete_packs,
        keep_packs,
        freed_summary: total_prune_line.or(to_delete_line).or(will_remove_line),
        transparent_command,
    }
}

fn extract_pack_count(line: &str) -> Option<u64> {
    // Examples: "to delete: 12 packs (3.4 MiB)" or "total prune: 8 blobs / 980.330 KiB"
    let after_label = line.split_once(':').map_or(line, |(_, rest)| rest);
    let head = after_label.split('/').next().unwrap_or(after_label);
    let mut tokens = head.split_whitespace();
    let count_tok = tokens.next()?;
    let unit_tok = tokens.next()?;
    if count_tok.is_empty() || !count_tok.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let unit = unit_tok.trim_end_matches(|c: char| !c.is_ascii_alphabetic());
    if !matches!(
        unit.to_ascii_lowercase().as_str(),
        "blob" | "blobs" | "pack" | "packs"
    ) {
        return None;
    }
    count_tok.parse::<u64>().ok()
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawCheckSummary {
    message_type: String,
    num_errors: Option<u64>,
}

/// Finds the `summary` message of `restic check --json` in its output lines.
///
/// Backup summaries share `message_type: "summary"`; only a line with `num_errors` counts.
pub fn parse_check_summary(lines: &[String]) -> Option<CheckSummary> {
    lines.iter().rev().find_map(|line| {
        let raw: RawCheckSummary = serde_json::from_str(line.trim()).ok()?;
        if raw.message_type != "summary" {
            return None;
        }
        Some(CheckSummary {
            num_errors: raw.num_errors?,
        })
    })
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawPruneSummary {
    message_type: String,
    bytes: Option<RawPruneBytes>,
}

#[derive(Debug, Deserialize)]
struct RawPruneBytes {
    remove_total: u64,
}

/// Bytes a real `restic prune` freed: `bytes.remove_total` of its JSON `summary` message, or the
/// size in the text line `total prune: <n> blobs / <size>` of restic versions without JSON output.
/// `None` when neither is present or readable.
pub fn parse_prune_freed_bytes(lines: &[String]) -> Option<u64> {
    parse_prune_json_freed_bytes(lines).or_else(|| parse_prune_text_freed_bytes(lines))
}

fn parse_prune_json_freed_bytes(lines: &[String]) -> Option<u64> {
    lines.iter().rev().find_map(|line| {
        let raw: RawPruneSummary = serde_json::from_str(line.trim()).ok()?;
        if raw.message_type != "summary" {
            return None;
        }
        Some(raw.bytes?.remove_total)
    })
}

/// One row of the result table of `prune --json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PruneTableRowKind {
    /// Blobs in packs that `prune` repacks (`repack`).
    Repacked,
    /// Blobs that repacking removes (`repack_remove`).
    Removed,
    /// Blobs in packs that `prune` deletes whole (`remove`).
    Deleted,
    /// Everything `prune` frees (`remove_total`).
    TotalFreed,
    /// What stays in the repository (`remaining`).
    Remaining,
    /// Unused space left after `prune` (`remaining_unused`; restic counts no blobs for it).
    UnusedAfterPrune,
}

/// A row of [`PruneTable`]: the number of blobs, when restic counts them, and their size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PruneTableRow {
    pub kind: PruneTableRowKind,
    pub blobs: Option<u64>,
    pub bytes: u64,
}

/// The result of a real `prune --json` (restic 0.20.0 and later) as a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PruneTable {
    pub rows: Vec<PruneTableRow>,
}

/// The result table of the `summary` message of `prune --json` in the log `lines` (with or
/// without the times they were read); `None` without one, in particular for restic versions that print `prune`'s result as text only.
pub fn parse_prune_table(lines: &[String]) -> Option<PruneTable> {
    let raw = lines.iter().rev().find_map(|line| {
        let text = log::split_timed_line(line).1;
        let raw: RawPruneTable = serde_json::from_str(text.trim()).ok()?;
        (raw.message_type == "summary" && raw.bytes.remove_total.is_some()).then_some(raw)
    })?;
    let (blobs, bytes) = (&raw.blobs, &raw.bytes);
    let rows = [
        (PruneTableRowKind::Repacked, blobs.repack, bytes.repack),
        (
            PruneTableRowKind::Removed,
            blobs.repack_remove,
            bytes.repack_remove,
        ),
        (PruneTableRowKind::Deleted, blobs.remove, bytes.remove),
        (
            PruneTableRowKind::TotalFreed,
            blobs.remove_total,
            bytes.remove_total,
        ),
        (
            PruneTableRowKind::Remaining,
            blobs.remaining,
            bytes.remaining,
        ),
        (
            PruneTableRowKind::UnusedAfterPrune,
            None,
            bytes.remaining_unused,
        ),
    ]
    .into_iter()
    .filter_map(|(kind, blobs, bytes)| {
        Some(PruneTableRow {
            kind,
            blobs,
            bytes: bytes?,
        })
    })
    .collect();
    Some(PruneTable { rows })
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawPruneTable {
    message_type: String,
    blobs: RawPruneCounts,
    bytes: RawPruneCounts,
}

/// The counts of `blobs` or `bytes` in the `summary` of `prune --json`; unknown fields are
/// ignored.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RawPruneCounts {
    repack: Option<u64>,
    repack_remove: Option<u64>,
    remove: Option<u64>,
    remove_total: Option<u64>,
    remaining: Option<u64>,
    remaining_unused: Option<u64>,
}

fn parse_prune_text_freed_bytes(lines: &[String]) -> Option<u64> {
    let rest = lines
        .iter()
        .find_map(|l| l.trim().strip_prefix("total prune:"))?;
    parse_restic_size(rest.split_once('/')?.1.trim())
}

/// A size as restic prints it (`"512 B"`, `"1.204 MiB"`, `"7GiB"`) in bytes; decimals are cut off.
fn parse_restic_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let unit_start = text.find(|c: char| c.is_ascii_alphabetic())?;
    let number = text[..unit_start].trim();
    let unit = text[unit_start..].trim();
    let shift: u32 = match unit {
        "B" => 0,
        "KiB" => 10,
        "MiB" => 20,
        "GiB" => 30,
        "TiB" => 40,
        _ => return None,
    };
    let (int, frac) = match number.split_once('.') {
        Some((_, "")) => return None,
        Some((i, f)) => (i, f),
        None => (number, ""),
    };
    let digits_only = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if int.is_empty() || !digits_only(int) || !digits_only(frac) {
        return None;
    }
    let frac = &frac[..frac.len().min(9)];
    let mantissa: u128 = format!("{int}{frac}").parse().ok()?;
    let scale = 10u128.pow(u32::try_from(frac.len()).ok()?);
    let bytes = mantissa.checked_mul(1u128 << shift)? / scale;
    u64::try_from(bytes).ok()
}

/// Executes `restic prune --dry-run --no-lock` on `destination`.
pub fn execute_prune_dry_run(
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
) -> Result<PrunePreviewSummary, BackupRunError> {
    preflight_check_with_restic(destination, runtime)?;
    let spec = build_prune_command_spec(
        destination,
        true,
        true,
        runtime.resolved,
        runtime.kestic_binary,
    )
    .with_cache_dir(runtime.cache_dir);
    let transparent_command = spec.to_transparent_shell_command();

    let res = runtime.run(&spec, destination, cancel, extra_env, |_| {})?;

    if res.presentation.status == RunStatus::Cancelled {
        return Err(BackupRunError::Cancelled);
    }
    check_command_succeeded(&res)?;

    Ok(parse_prune_dry_run_output(
        &res.log_lines,
        transparent_command,
    ))
}

/// Executes real `restic prune` on `destination`.
pub fn execute_prune(
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
) -> Result<ResticExecutionResult, BackupRunError> {
    preflight_check_destination(destination, DEFAULT_CONNECT_TIMEOUT)?;
    verify_sftp_host_key(destination, runtime.ssh_config)?;
    let spec = build_prune_command_spec(
        destination,
        false,
        false,
        runtime.resolved,
        runtime.kestic_binary,
    )
    .with_cache_dir(runtime.cache_dir);
    Ok(runtime.run(&spec, destination, cancel, extra_env, |_| {})?)
}

/// Executes `restic check` (without `--read-data`) on `destination`.
pub fn execute_check(
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    cancel: Option<&CancelHandle>,
    extra_env: &[(&str, &str)],
) -> Result<ResticExecutionResult, BackupRunError> {
    preflight_check_destination(destination, DEFAULT_CONNECT_TIMEOUT)?;
    verify_sftp_host_key(destination, runtime.ssh_config)?;
    let spec = build_check_command_spec(destination, runtime.resolved, runtime.kestic_binary)
        .with_cache_dir(runtime.cache_dir);
    Ok(runtime.run(&spec, destination, cancel, extra_env, |_| {})?)
}

/// Lock metadata returned by `restic cat lock <id> --no-lock`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RepoLockInfo {
    #[serde(skip_deserializing)]
    pub lock_id: String,
    pub time: Option<String>,
    pub exclusive: bool,
    pub hostname: String,
    pub username: Option<String>,
    pub pid: Option<u32>,
}

/// Result of classifying repository locks against local host & running PIDs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LockClassification {
    pub stale_lock_ids: Vec<String>,
    pub active_local_locks: Vec<RepoLockInfo>,
    pub foreign_host_locks: Vec<RepoLockInfo>,
    pub has_stale_local_lock: bool,
}

/// Classifies repository locks:
/// Only locks created by `local_hostname` whose recorded local PID is no longer alive are stale.
pub fn classify_locks<F>(
    locks: &[RepoLockInfo],
    local_hostname: &str,
    is_pid_alive: F,
) -> LockClassification
where
    F: Fn(u32) -> bool,
{
    let mut out = LockClassification::default();
    for lock in locks {
        if lock.hostname.trim().is_empty() || lock.hostname != local_hostname {
            out.foreign_host_locks.push(lock.clone());
            continue;
        }
        match lock.pid {
            Some(pid) if !is_pid_alive(pid) => {
                out.stale_lock_ids.push(lock.lock_id.clone());
            }
            _ => {
                out.active_local_locks.push(lock.clone());
            }
        }
    }
    out.has_stale_local_lock = !out.stale_lock_ids.is_empty();
    out
}

/// Reads the local machine hostname (`uname` / `/proc/sys/kernel/hostname`) without unsafe code.
pub fn current_local_hostname() -> String {
    if let Ok(raw) = fs::read_to_string("/proc/sys/kernel/hostname") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Ok(raw) = fs::read_to_string("/etc/hostname") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    std::env::var("HOSTNAME").unwrap_or_default()
}

/// Returns whether `pid` currently exists in `/proc` (excluding zombie `Z` processes if readable).
fn is_local_pid_alive(pid: u32) -> bool {
    let proc_dir = Path::new("/proc").join(pid.to_string());
    if !proc_dir.exists() {
        return false;
    }
    if let Ok(stat) = fs::read_to_string(proc_dir.join("stat"))
        && let Some(rparen) = stat.rfind(')')
        && let Some(state_char) = stat[rparen + 1..].trim_start().chars().next()
        && state_char == 'Z'
    {
        return false;
    }
    true
}

/// The arguments of `restic list locks`.
pub(crate) fn list_locks_args() -> Vec<String> {
    vec![
        "list".to_string(),
        "locks".to_string(),
        "--no-lock".to_string(),
    ]
}

/// The arguments of `restic cat lock <id>`.
pub(crate) fn cat_lock_args(lock_id: &str) -> Vec<String> {
    vec![
        "cat".to_string(),
        "lock".to_string(),
        lock_id.to_string(),
        "--no-lock".to_string(),
    ]
}

/// Lists and reads all lock objects currently present in `destination` using `--no-lock`.
fn list_and_inspect_locks(
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    extra_env: &[(&str, &str)],
    verify_host_key: bool,
) -> Result<Vec<RepoLockInfo>, BackupRunError> {
    if verify_host_key {
        preflight_check_with_restic(destination, runtime)?;
    } else {
        preflight_availability_with_restic(destination, runtime)?;
    }
    let mut list_spec = ResticCommandSpec::for_destination(
        &runtime.resolved.binary,
        runtime.kestic_binary,
        destination,
        list_locks_args(),
    )
    .with_cache_dir(runtime.cache_dir);
    list_spec.json_output = false;
    list_spec.low_priority = false;

    let list_res = runtime.run(&list_spec, destination, None, extra_env, |_| {})?;
    check_command_succeeded(&list_res)?;

    let lock_ids: Vec<String> = list_res
        .log_lines
        .iter()
        .map(|l| l.trim())
        .filter(|l| l.len() == 64 && l.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(ToOwned::to_owned)
        .collect();

    let mut locks = Vec::with_capacity(lock_ids.len());
    for lock_id in lock_ids {
        let mut cat_spec = ResticCommandSpec::for_destination(
            &runtime.resolved.binary,
            runtime.kestic_binary,
            destination,
            cat_lock_args(&lock_id),
        )
        .with_cache_dir(runtime.cache_dir);
        cat_spec.json_output = false;
        cat_spec.low_priority = false;

        let cat_res = runtime.run(&cat_spec, destination, None, extra_env, |_| {})?;
        if cat_res.exit_code == 0 {
            let joined = cat_res.log_lines.join("\n");
            if let Some(start) = joined.find('{')
                && let Ok(mut info) = serde_json::from_str::<RepoLockInfo>(&joined[start..])
            {
                info.lock_id = lock_id;
                locks.push(info);
            }
        }
    }

    Ok(locks)
}

/// Inspects locks on `destination` using explicit `local_hostname` and `is_pid_alive` predicate.
pub fn detect_stale_locks_with<F>(
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    local_hostname: &str,
    is_pid_alive: F,
    extra_env: &[(&str, &str)],
) -> Result<LockClassification, BackupRunError>
where
    F: Fn(u32) -> bool,
{
    let locks = list_and_inspect_locks(destination, runtime, extra_env, true)?;
    Ok(classify_locks(&locks, local_hostname, is_pid_alive))
}

/// Inspects locks on `destination` using the real local hostname and `/proc` PID check.
pub fn detect_stale_locks(
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    extra_env: &[(&str, &str)],
) -> Result<LockClassification, BackupRunError> {
    let host = current_local_hostname();
    detect_stale_locks_with(destination, runtime, &host, is_local_pid_alive, extra_env)
}

/// Like [`detect_stale_locks`], without re-running `ssh-keyscan` when the caller already verified
/// the SFTP host key in the same run.
pub fn detect_stale_locks_after_host_key_check(
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    extra_env: &[(&str, &str)],
) -> Result<LockClassification, BackupRunError> {
    let host = current_local_hostname();
    let locks = list_and_inspect_locks(destination, runtime, extra_env, false)?;
    Ok(classify_locks(&locks, &host, is_local_pid_alive))
}

/// Executes `restic unlock` on `destination` ONLY if lock inspection confirms stale local locks
/// exist and neither foreign-host nor active local locks are present.
pub fn execute_unlock_with<F>(
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    local_hostname: &str,
    is_pid_alive: F,
    extra_env: &[(&str, &str)],
) -> Result<ResticExecutionResult, BackupRunError>
where
    F: Fn(u32) -> bool,
{
    let cls = detect_stale_locks_with(
        destination,
        runtime,
        local_hostname,
        is_pid_alive,
        extra_env,
    )?;
    if !cls.foreign_host_locks.is_empty() {
        return Err(BackupRunError::Destination(
            DestinationError::CommandFailed {
                exit_code: 11,
                message: format!(
                    "refusing unlock: foreign host locks present ({})",
                    cls.foreign_host_locks
                        .iter()
                        .map(|l| l.hostname.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                kind: ResticFailureKind::RepositoryLocked,
            },
        ));
    }
    if !cls.active_local_locks.is_empty() {
        return Err(BackupRunError::Destination(
            DestinationError::CommandFailed {
                exit_code: 11,
                message: "refusing unlock: active local process lock present".to_string(),
                kind: ResticFailureKind::RepositoryLocked,
            },
        ));
    }
    if !cls.has_stale_local_lock {
        return Err(BackupRunError::Destination(
            DestinationError::CommandFailed {
                exit_code: 11,
                message: "no stale local lock found".to_string(),
                kind: ResticFailureKind::RepositoryLocked,
            },
        ));
    }

    let spec =
        ResticCommandSpec::unlock(&runtime.resolved.binary, runtime.kestic_binary, destination)
            .with_cache_dir(runtime.cache_dir);
    Ok(runtime.run(&spec, destination, None, extra_env, |_| {})?)
}

/// Executes `restic unlock` on `destination` using the real local hostname and `/proc` PID check.
pub fn execute_unlock(
    destination: &Destination,
    runtime: &ResticRuntime<'_>,
    extra_env: &[(&str, &str)],
) -> Result<ResticExecutionResult, BackupRunError> {
    let host = current_local_hostname();
    execute_unlock_with(destination, runtime, &host, is_local_pid_alive, extra_env)
}

#[cfg(test)]
mod tests;
