// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Backup CRUD, run details, and source/exclude helpers.

pub(super) mod previews;
pub(super) mod runner;

use super::error::parse_backup_id;
use super::error::{KesticServiceErr, map_config_err};
use super::state::DaemonCore;
use super::state::summary::StatePublication;
use crate::dbus_api::{ExcludeRulePreviewDto, RunDetailDto};
use crate::i18n::tr;
use kestic_core::backup::{exclude_file_path, write_exclude_file_for_destination};
use kestic_core::config::ConfigError;
use kestic_core::excludes::{
    ExcludeLintWarning, ExcludePathTestResult, evaluate_exclude_path, lint_exclude_rules,
    literal_exclude_pattern, normalize_folder_rule,
};
use kestic_core::model::{
    Backup, BackupId, BackupInput, Destination, DestinationId, ExcludeRules, NestedSourceConflict,
    ResticProvider, Run, RunKind, RunStatus, Schedule, Source, SourceKind,
    check_nested_sources_for_candidate,
};
use kestic_core::mount::{current_home_dir, detect_source_with};
use kestic_core::provider::resolve_and_check_in;
use kestic_core::restic::{ResticCommandSpec, Transport, parse_recorded_invocation, quote_shell};
use kestic_core::revision::revision_of;
use kestic_core::run::errors::{
    restore_error_action, restore_error_kind, run_detail_error_info, unreadable_items_from_lines,
};
use kestic_core::schedule::scheduler;
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::messages::deleted_destination_message;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

impl DaemonCore {
    pub(crate) fn add_backup(&mut self, backup_json: &str) -> Result<String, KesticServiceErr> {
        let input: BackupInput = serde_json::from_str(backup_json)
            .map_err(|e| KesticServiceErr::InvalidInput(format!("invalid backup JSON: {e}")))?;
        let backup = input
            .into_new_backup_unvalidated()
            .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
        self.insert_backup(backup)
    }

    /// Saves the new backup `backup` (a fresh ID when its own is taken), with the source kind
    /// detected again; returns its ID.
    pub(super) fn insert_backup(&mut self, mut backup: Backup) -> Result<String, KesticServiceErr> {
        if self
            .config
            .destination(&backup.destination_id)
            .is_some_and(|d| d.read_only)
        {
            return Err(KesticServiceErr::ReadOnlyDestination(
                backup.destination_id.as_str().to_string(),
            ));
        }
        if self.config.backup(&backup.id).is_some() {
            backup.id = BackupId::generate_unique(self.config.backups.iter().map(|b| &b.id))
                .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
        }
        let home = current_home_dir();
        backup.excludes.normalize_folders(home.as_deref());

        let detected = detect_source_with(
            &backup.source.path,
            home.as_deref(),
            self.mount_inspector.as_ref(),
        );
        if backup.source.kind == SourceKind::Folder && detected.kind == SourceKind::Drive {
            backup.source = detected;
        } else if backup.source.kind == SourceKind::Drive
            && backup.source.identity.is_none()
            && detected.kind == SourceKind::Drive
        {
            backup.source.identity = detected.identity;
            if backup.source.drive_label.is_none() {
                backup.source.drive_label = detected.drive_label;
            }
        }

        backup
            .validate()
            .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
        if matches!(backup.schedule, Schedule::OnConnect { .. })
            && self
                .config
                .destination(&backup.destination_id)
                .is_some_and(|d| !d.is_removable_or_legacy_media())
        {
            return Err(KesticServiceErr::InvalidInput(
                "on_connect schedule requires a removable destination".to_string(),
            ));
        }

        let new_id = backup.id.as_str().to_string();
        let backup_for_file = backup.clone();
        let mut next = self.config.clone();
        next.backups.push(backup);
        self.persist_config(next)?;
        self.ensure_baselines();
        let dest = self.config.destination(&backup_for_file.destination_id);
        write_exclude_file_for_destination(&self.state_dir, &backup_for_file, dest)
            .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
        Ok(new_id)
    }

    /// Saves `backup_json` when `revision` is the one of the saved backup; returns the new
    /// revision. Another revision (also an empty one) means the backup changed since the caller
    /// read it: `Conflict`, nothing saved.
    pub(crate) fn update_backup(
        &mut self,
        backup_json: &str,
        revision: &str,
    ) -> Result<String, KesticServiceErr> {
        let input: BackupInput = serde_json::from_str(backup_json)
            .map_err(|e| KesticServiceErr::InvalidInput(format!("invalid backup JSON: {e}")))?;
        let id = input
            .id
            .clone()
            .ok_or_else(|| KesticServiceErr::InvalidInput("backup id is required".to_string()))?;
        let home = current_home_dir();

        let idx = self
            .config
            .backups
            .iter()
            .position(|b| b.id == id)
            .ok_or_else(|| KesticServiceErr::NotFound(id.as_str().to_string()))?;

        let existing = &self.config.backups[idx];
        if revision_of(existing) != revision {
            return Err(KesticServiceErr::Conflict(format!(
                "backup {id} was changed meanwhile"
            )));
        }
        if self
            .config
            .destination(&input.destination_id)
            .is_some_and(|d| d.read_only)
        {
            return Err(KesticServiceErr::ReadOnlyDestination(
                input.destination_id.as_str().to_string(),
            ));
        }
        let old_schedule = existing.schedule.clone();
        let mut updated = input.apply_to_existing_unvalidated(existing);
        updated.excludes.normalize_folders(home.as_deref());
        let detected = detect_source_with(
            &updated.source.path,
            home.as_deref(),
            self.mount_inspector.as_ref(),
        );
        if updated.source.kind == SourceKind::Folder && detected.kind == SourceKind::Drive {
            updated.source = detected;
        } else if updated.source.kind == SourceKind::Drive
            && (updated.source.identity.is_none() || updated.source.path != existing.source.path)
            && detected.kind == SourceKind::Drive
        {
            updated.source.identity = detected.identity;
            if updated.source.drive_label.is_none() || updated.source.path != existing.source.path {
                updated.source.drive_label = detected.drive_label;
            }
        }

        updated
            .validate()
            .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
        if matches!(updated.schedule, Schedule::OnConnect { .. })
            && self
                .config
                .destination(&updated.destination_id)
                .is_some_and(|d| !d.is_removable_or_legacy_media())
        {
            return Err(KesticServiceErr::InvalidInput(
                "on_connect schedule requires a removable destination".to_string(),
            ));
        }

        let updated_for_file = updated.clone();
        let updated_schedule = updated.schedule.clone();
        let mut next = self.config.clone();
        next.backups[idx] = updated;
        self.persist_config(next)?;
        let dest = self.config.destination(&updated_for_file.destination_id);
        write_exclude_file_for_destination(&self.state_dir, &updated_for_file, dest)
            .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;

        if old_schedule != updated_schedule {
            let now = self.clock.now_utc();
            let _ = self.delete_pending_runs_cached(&updated_for_file.id);
            let mut rs = self.load_backup_runtime_state(&updated_for_file.id);
            self.ephemeral.armed_on_connect.remove(&updated_for_file.id);
            if matches!(
                updated_schedule,
                Schedule::ManualOnly | Schedule::OnConnect { .. }
            ) {
                scheduler::clear_backup_backoff(&mut rs);
                rs.last_overdue_notified_at = None;
                self.ephemeral.remove_queued_backup(&updated_for_file.id);
            } else {
                scheduler::anchor_backup_schedule_at(&mut rs, now);
            }
            let _ = self.store_backup_runtime_state(&updated_for_file.id, &rs);
        }
        Ok(revision_of(&self.config.backups[idx]))
    }

    pub(crate) fn rename_backup(
        &mut self,
        backup_id: &str,
        new_name: &str,
    ) -> Result<(), KesticServiceErr> {
        let id = parse_backup_id(backup_id)?;
        let mut next = self.config.clone();
        let backup = next
            .backups
            .iter_mut()
            .find(|b| b.id == id)
            .ok_or_else(|| KesticServiceErr::NotFound(backup_id.to_string()))?;
        backup
            .rename(new_name)
            .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
        self.persist_config(next)?;
        Ok(())
    }

    pub(crate) fn reassign_backup(
        &mut self,
        backup_id: &str,
        new_dest_id: &str,
    ) -> Result<(), KesticServiceErr> {
        let b_id = parse_backup_id(backup_id)?;
        let d_id = DestinationId::parse(new_dest_id)
            .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
        if self.config.destination(&d_id).is_some_and(|d| d.read_only) {
            return Err(KesticServiceErr::ReadOnlyDestination(
                d_id.as_str().to_string(),
            ));
        }
        let mut next = self.config.clone();
        next.reassign_backup(&b_id, &d_id)
            .map_err(|err| match err {
                ConfigError::Validation(msg) if msg.contains("not found") => {
                    KesticServiceErr::NotFound(msg)
                }
                ConfigError::Validation(msg) if msg.contains("on_connect") => {
                    KesticServiceErr::InvalidInput(msg)
                }
                other => map_config_err(other),
            })?;
        self.persist_config(next)?;
        self.ephemeral.armed_on_connect.remove(&b_id);
        let _ = self.delete_pending_runs_cached(&b_id);
        if let Some(backup_for_file) = self.config.backup(&b_id) {
            let dest = self.config.destination(&backup_for_file.destination_id);
            write_exclude_file_for_destination(&self.state_dir, backup_for_file, dest)
                .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
        }
        Ok(())
    }

    pub(crate) fn remove_backup(&mut self, backup_id: &str) -> Result<(), KesticServiceErr> {
        let id = parse_backup_id(backup_id)?;
        let mut next = self.config.clone();
        next.remove_backup(&id).map_err(|err| match err {
            ConfigError::Validation(msg) if msg.contains("not found") => {
                KesticServiceErr::NotFound(msg)
            }
            other => map_config_err(other),
        })?;
        self.persist_config(next)?;
        self.probes.source_availability.remove(&id);
        self.ephemeral.remove_queued_backup(&id);
        self.ephemeral.armed_on_connect.remove(&id);
        self.caches.runs.retain(|r| r.backup_id() != Some(&id));
        self.meta.remove_backup(&id);
        let _ = fs::remove_file(exclude_file_path(&self.state_dir, &id));
        if let Err(err) = self.clear_backup_state_cached(&id) {
            eprintln!("kestic-daemon: failed to clear history state for backup {id}: {err}");
        }
        Ok(())
    }

    /// Collects everything a run detail needs under the `DaemonCore` lock (no file I/O, no
    /// `restic version`); see [`get_run_detail_unlocked`].
    fn run_detail_snapshot(&self, run_id: &str) -> Result<RunDetailSnapshot, KesticServiceErr> {
        let id = super::error::parse_run_id(run_id)?;
        let run = if let Some(active) = self.claims.active_runs.get(&id) {
            active.run.clone()
        } else {
            self.history
                .get_run(&id)
                .map_err(|e| KesticServiceErr::Internal(e.to_string()))?
                .ok_or_else(|| KesticServiceErr::NotFound(run_id.to_string()))?
        };
        let backup = run
            .backup_id()
            .and_then(|bid| self.config.backup(bid).cloned());
        let destination = self.config.destination(run.destination_id()).cloned();
        Ok(RunDetailSnapshot {
            backup_name: backup.as_ref().map(|b| b.name.clone()),
            destination_name: destination
                .as_ref()
                .map_or_else(|| tr(&deleted_destination_message()), |d| d.name.clone()),
            run,
            backup,
            destination,
            provider: self.config.restic_provider.clone(),
            kestic_binary: self.kestic_binary.clone(),
            program_search_path: self.program_search_path(),
            state_dir: self.state_dir.clone(),
        })
    }

    pub(crate) fn check_nested_sources(
        &self,
        candidate_id: &str,
        candidate_path: &str,
        destination_id: &str,
    ) -> Result<Vec<NestedSourceConflict>, KesticServiceErr> {
        if candidate_path.trim().is_empty() || destination_id.trim().is_empty() {
            return Ok(Vec::new());
        }
        let d_id = DestinationId::parse(destination_id.trim())
            .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
        let c_id = if candidate_id.trim().is_empty() {
            None
        } else {
            Some(parse_backup_id(candidate_id.trim())?)
        };
        Ok(check_nested_sources_for_candidate(
            c_id.as_ref(),
            std::path::Path::new(candidate_path.trim()),
            &d_id,
            &self.config.backups,
        ))
    }

    pub(crate) fn lint_excludes(
        &self,
        excludes_json: &str,
    ) -> Result<Vec<ExcludeLintWarning>, KesticServiceErr> {
        let rules: ExcludeRules = serde_json::from_str(excludes_json)
            .map_err(|e| KesticServiceErr::InvalidInput(format!("invalid excludes JSON: {e}")))?;
        Ok(lint_exclude_rules(&rules))
    }

    pub(crate) fn test_exclude_path(
        &self,
        backup_id: &str,
        excludes_json: &str,
        test_path: &str,
    ) -> Result<ExcludePathTestResult, KesticServiceErr> {
        let b_id = parse_backup_id(backup_id)?;
        let backup = self
            .config
            .backup(&b_id)
            .ok_or_else(|| KesticServiceErr::NotFound(backup_id.to_string()))?;
        let rules: ExcludeRules = serde_json::from_str(excludes_json)
            .map_err(|e| KesticServiceErr::InvalidInput(format!("invalid excludes JSON: {e}")))?;
        let home = current_home_dir();
        Ok(evaluate_exclude_path(
            &rules,
            &backup.source.path,
            home.as_deref(),
            test_path,
        ))
    }

    /// Adds the rule `preview` (from [`format_exclude_rule_for_item`]) to the backup's
    /// exclusion rules, unless it is there already.
    fn add_exclude_rule(
        &mut self,
        backup_id: &str,
        preview: &ExcludeRulePreviewDto,
    ) -> Result<(), KesticServiceErr> {
        let b_id = parse_backup_id(backup_id)?;
        let idx = self
            .config
            .backups
            .iter()
            .position(|b| b.id == b_id)
            .ok_or_else(|| KesticServiceErr::NotFound(backup_id.to_string()))?;

        let mut next = self.config.clone();
        if preview.is_dir {
            if !next.backups[idx].excludes.folders.contains(&preview.rule) {
                next.backups[idx]
                    .excludes
                    .folders
                    .push(preview.rule.clone());
            }
        } else if !next.backups[idx].excludes.lines.contains(&preview.rule) {
            next.backups[idx].excludes.lines.push(preview.rule.clone());
        }
        next.backups[idx]
            .validate()
            .map_err(|e| KesticServiceErr::InvalidInput(e.to_string()))?;
        let updated_for_file = next.backups[idx].clone();
        self.persist_config(next)?;
        let dest = self.config.destination(&updated_for_file.destination_id);
        write_exclude_file_for_destination(&self.state_dir, &updated_for_file, dest)
            .map_err(|e| KesticServiceErr::Internal(e.to_string()))?;
        Ok(())
    }
}

/// Detects whether `path` is a folder or a drive. The mount table is read without the core's
/// lock, so a hanging mount blocks only this call.
pub(crate) fn detect_source_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    path: &str,
) -> Result<Source, KesticServiceErr> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(KesticServiceErr::InvalidInput(
            "source path must not be empty".to_string(),
        ));
    }
    let inspector = Arc::clone(&shared.lock_unpoisoned().mount_inspector);
    let home = current_home_dir();
    Ok(detect_source_with(
        std::path::Path::new(trimmed),
        home.as_deref(),
        inspector.as_ref(),
    ))
}

/// Lists mount points strictly below `source_path` using the daemon's `MountInspector` without
/// holding the core lock, so a hanging mount blocks only this call.
pub(crate) fn mounts_below_source_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    source_path: &str,
    one_file_system: bool,
) -> Result<Vec<kestic_core::mount::SourceMount>, KesticServiceErr> {
    let trimmed = source_path.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let inspector = Arc::clone(&shared.lock_unpoisoned().mount_inspector);
    let Ok(info) = inspector.read_mountinfo() else {
        return Ok(Vec::new());
    };
    Ok(kestic_core::mount::mounts_below_source(
        std::path::Path::new(trimmed),
        &info,
        one_file_system,
    ))
}

/// The exclusion rule for `item_path`: a folder rule for a directory, an expert rule line
/// otherwise, taken literally. Looks at the item on disk, so callers run it without the core's
/// lock.
pub(crate) fn format_exclude_rule_for_item(
    item_path: &str,
) -> Result<ExcludeRulePreviewDto, KesticServiceErr> {
    let trimmed = item_path.trim();
    if trimmed.is_empty() {
        return Err(KesticServiceErr::InvalidInput(
            "item path must not be empty".to_string(),
        ));
    }
    let is_dir = fs::metadata(trimmed).is_ok_and(|m| m.is_dir());
    if is_dir {
        let rule = normalize_folder_rule(trimmed, current_home_dir().as_deref());
        Ok(ExcludeRulePreviewDto {
            is_dir: true,
            rule,
            is_expert_rule: false,
        })
    } else {
        Ok(ExcludeRulePreviewDto {
            is_dir: false,
            rule: literal_exclude_pattern(trimmed),
            is_expert_rule: true,
        })
    }
}

/// Adds the exclusion rule for `item_path` to the backup `backup_id`. The item is looked at on
/// disk before the core's lock is taken; the lock is held only to change the config.
pub(crate) fn add_exclude_rule_for_item_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    backup_id: &str,
    item_path: &str,
) -> Result<(ExcludeRulePreviewDto, StatePublication), KesticServiceErr> {
    let preview = format_exclude_rule_for_item(item_path)?;
    let mut guard = shared.lock_unpoisoned();
    guard.add_exclude_rule(backup_id, &preview)?;
    Ok((preview, guard.state_publication()))
}

/// Run detail inputs captured under the `DaemonCore` lock.
struct RunDetailSnapshot {
    run: Run,
    backup_name: Option<String>,
    destination_name: String,
    backup: Option<Backup>,
    destination: Option<Destination>,
    provider: ResticProvider,
    kestic_binary: PathBuf,
    program_search_path: Option<std::ffi::OsString>,
    state_dir: PathBuf,
}

/// `GetRunDetail`: snapshots the run under the lock, then reads the log file and resolves
/// restic (transparent command) without holding the `DaemonCore` lock.
pub(crate) fn get_run_detail_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    run_id: &str,
) -> Result<RunDetailDto, KesticServiceErr> {
    let snap = {
        let guard = shared.lock_unpoisoned();
        guard.run_detail_snapshot(run_id)?
    };
    let log_lines: Vec<String> = match snap.run.log_path() {
        Some(path) => {
            fs::read_to_string(path).map_or_default(|s| s.lines().map(ToOwned::to_owned).collect())
        }
        None => Vec::new(),
    };
    let transparent_commands = build_transparent_commands(&snap);
    let run = snap.run;

    let mut error_action = None;
    let mut error_kind = None;
    let mut error_raw_detail = run.summary_message().map(str::to_owned);
    let mut unreadable_files = Vec::new();

    if matches!(run.kind(), RunKind::Restore { .. }) {
        error_kind = restore_error_kind(&run, &log_lines);
        if let Some(kind) = error_kind {
            error_action = restore_error_action(kind, run.exit_code());
        }
    } else if matches!(run.status(), RunStatus::Error | RunStatus::Warning) {
        unreadable_files = unreadable_items_from_lines(log_lines.iter().map(String::as_str));
        let transport = snap
            .destination
            .as_ref()
            .map_or(Transport::Other, |d| Transport::of(&d.kind));
        let detail = run_detail_error_info(&run, transport, &unreadable_files);
        error_action = detail.error_action;
        error_kind = detail.error_kind;
        if error_raw_detail.is_none() {
            error_raw_detail = detail.error_raw_detail;
        }
    }

    Ok(RunDetailDto {
        error_exit_code: error_kind.as_ref().and_then(|_| run.exit_code()),
        run,
        backup_name: snap.backup_name,
        destination_name: snap.destination_name,
        log_lines,
        transparent_commands,
        error_action,
        error_raw_detail,
        unreadable_files,
        error_kind,
    })
}

fn build_transparent_commands(snap: &RunDetailSnapshot) -> Vec<String> {
    let run = &snap.run;
    if !run.commands().is_empty() {
        return run
            .commands()
            .iter()
            .map(|c| {
                if let Some(dest) = &snap.destination {
                    let inv = parse_recorded_invocation(&c.executable, &c.args);
                    let mut spec = ResticCommandSpec::for_destination(
                        &inv.restic_binary,
                        &snap.kestic_binary,
                        dest,
                        inv.subcommand_args,
                    );
                    spec.low_priority = inv.low_priority;
                    spec.json_output = inv.json_output;
                    spec.to_transparent_shell_command()
                } else {
                    std::iter::once(c.executable.as_str())
                        .chain(c.args.iter().map(String::as_str))
                        .map(quote_shell)
                        .collect::<Vec<_>>()
                        .join(" ")
                }
            })
            .collect();
    }
    if let (Some(backup), Some(dest)) = (&snap.backup, &snap.destination)
        && let Ok(resolved) =
            resolve_and_check_in(&snap.provider, snap.program_search_path.as_deref())
    {
        return kestic_core::backup::build_backup_command_spec(
            backup,
            dest,
            &snap.state_dir,
            &resolved,
            &snap.kestic_binary,
        )
        .map_or_default(|s| vec![s.to_transparent_shell_command()]);
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::{RunDetailSnapshot, build_transparent_commands, format_exclude_rule_for_item};
    use kestic_core::clock::{Clock, FakeClock};
    use kestic_core::destination::sftp::{KnownHostsPaths, restic_options_for};
    use kestic_core::model::{Backup, CommandRecord, DestinationId, ResticProvider, Run, Source};
    use std::path::PathBuf;
    use std::process::Command;
    use time::macros::datetime;

    fn parse_argv_with_shell(shell: &str, cmd: &str) -> Vec<String> {
        let script = format!("set -- {cmd}; printf '%s\\0' \"$@\"");
        let out = Command::new(shell)
            .args(["-c", &script])
            .output()
            .expect("spawn shell");
        assert!(
            out.status.success(),
            "{shell} failed to parse command `{cmd}`: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let bytes = out.stdout.strip_suffix(b"\0").unwrap_or(&out.stdout);
        if bytes.is_empty() {
            return Vec::new();
        }
        bytes
            .split(|&b| b == 0)
            .map(|s| String::from_utf8(s.to_vec()).expect("utf8 arg"))
            .collect()
    }

    /// Issue #379: «exclude this item» for a file with `[ ] $` in its name writes an expert rule
    /// that matches exactly that file: (a) it is an expert rule, (b) the name is masked.
    #[test]
    fn issue_379_file_rule_takes_the_name_literally() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let file = dir.path().join("Beleg [1] $X.txt");
        std::fs::write(&file, b"x").expect("write file");
        let preview =
            format_exclude_rule_for_item(&file.to_string_lossy()).expect("format the rule");
        assert!(preview.is_expert_rule, "(a) expert rule");
        assert!(!preview.is_dir, "(a) not a folder rule");
        assert_eq!(
            preview.rule,
            format!("{}/Beleg \\[1\\] [$]X.txt", dir.path().display()),
            "(b) masked name"
        );
    }

    /// Issue #548 (#548-2 (a)): when a run's destination was deleted (`destination: None`), the
    /// History fallback quotes `executable` and every `arg` so `sh` and `bash` reconstruct the
    /// exact original argv (including spaces, shell metacharacters, SFTP `-o sftp.args=...`, and
    /// an empty `args` list without trailing whitespace).
    #[test]
    fn issue_548_history_fallback_quotes_executable_and_args_round_trip() {
        let clock = FakeClock::new(datetime!(2026-12-09 12:00:00 UTC));
        let dest_id = DestinationId::generate().expect("dest id");
        let backup = Backup::new("Home", Source::folder("/home/alice bob/My Docs"), dest_id)
            .expect("backup");
        let mut run = Run::new_backup(&clock, &backup).expect("run");

        let kh_paths = KnownHostsPaths {
            kestic: PathBuf::from("/home/alice bob/.local/share/kestic/known_hosts"),
            user: PathBuf::from("/home/alice bob/.ssh/known_hosts"),
            system: PathBuf::from("/etc/ssh/ssh_known_hosts"),
            ssh_config: None,
        };
        let sftp_opts = restic_options_for(&kh_paths).expect("sftp options");

        let executable = "/opt/my restic/bin/restic".to_string();
        let mut args = vec![
            "-r".to_string(),
            "sftp://alice@nas.local:22//srv/my repo".to_string(),
        ];
        args.extend(sftp_opts);
        args.extend([
            "--json".to_string(),
            "backup".to_string(),
            "--tag".to_string(),
            "a'b \"c\" $HOME".to_string(),
            "/home/alice bob/My Docs".to_string(),
        ]);
        run.push_command(CommandRecord {
            executable: executable.clone(),
            args: args.clone(),
            env_keys: vec!["RESTIC_PASSWORD_COMMAND".to_string()],
            started_at: clock.now_utc(),
            duration_ms: 150,
            exit_code: 0,
        });
        run.push_command(CommandRecord {
            executable: "/opt/my restic/bin/restic".to_string(),
            args: Vec::new(),
            env_keys: Vec::new(),
            started_at: clock.now_utc(),
            duration_ms: 10,
            exit_code: 0,
        });

        let snap = RunDetailSnapshot {
            run,
            backup_name: Some("Home".to_string()),
            destination_name: "Deleted SFTP".to_string(),
            backup: None,
            destination: None,
            provider: ResticProvider::System,
            kestic_binary: PathBuf::from("kestic"),
            program_search_path: None,
            state_dir: PathBuf::from("/tmp/kestic-state"),
        };

        let cmds = build_transparent_commands(&snap);
        assert_eq!(cmds.len(), 2, "(a) one formatted command per CommandRecord");
        for cmd in &cmds {
            assert!(
                !cmd.contains('\n'),
                "(a) fallback command must not contain unescaped newlines: {cmd:?}"
            );
        }
        assert_eq!(
            cmds[1], "'/opt/my restic/bin/restic'",
            "(a) empty args must not leave trailing whitespace"
        );

        let mut expected_argv = Vec::with_capacity(1 + args.len());
        expected_argv.push(executable);
        expected_argv.extend(args);
        for shell in ["sh", "bash"] {
            assert_eq!(
                parse_argv_with_shell(shell, &cmds[0]),
                expected_argv,
                "(a) {shell} must parse deleted-destination fallback back to exact argv: {}",
                cmds[0]
            );
            assert_eq!(
                parse_argv_with_shell(shell, &cmds[1]),
                vec!["/opt/my restic/bin/restic".to_string()],
                "(a) {shell} must parse zero-arg command back to exact executable"
            );
        }
    }

    #[test]
    fn issue_735_get_run_detail_exposes_restore_error_actions() {
        use super::get_run_detail_unlocked;
        use crate::service::DaemonCore;
        use crate::service::state::DaemonRunConfig;
        use kestic_core::clock::FakeClock;
        use kestic_core::model::{Destination, DestinationKind, RestoreStats};
        use kestic_core::restic::RecoveryAction;
        use kestic_core::secrets::InMemorySecretStore;
        use kestic_i18n::codes::{ErrorKind, RestoreOverwrite};
        use std::sync::{Arc, Mutex};
        use time::macros::datetime;

        let clock = FakeClock::new(datetime!(2026-12-21 10:00:00 UTC));
        let dest = Destination::new(
            "NAS",
            DestinationKind::Local {
                path: PathBuf::from("/srv/nas"),
            },
        )
        .expect("dest");

        let mut locked_run = Run::new_restore(&clock, dest.id.clone(), None).expect("restore");
        locked_run
            .set_restore_stats(RestoreStats {
                files_new: 0,
                files_overwritten: 0,
                files_kept: 0,
                bytes_restored: 0,
                target_dir: "/tmp/restore".to_string(),
                overwrite: RestoreOverwrite::Never,
                selection_count: 0,
                error_kind: Some(ErrorKind::Locked),
            })
            .expect("stats");
        locked_run
            .finish_error(&clock, Some(11), Some(ErrorKind::Locked))
            .expect("finish_error");

        let mut pw_run = Run::new_restore(&clock, dest.id.clone(), None).expect("restore");
        pw_run
            .set_restore_stats(RestoreStats {
                files_new: 0,
                files_overwritten: 0,
                files_kept: 0,
                bytes_restored: 0,
                target_dir: "/tmp/restore".to_string(),
                overwrite: RestoreOverwrite::Never,
                selection_count: 0,
                error_kind: Some(ErrorKind::WrongPassword),
            })
            .expect("stats");
        pw_run
            .finish_error(&clock, Some(12), Some(ErrorKind::WrongPassword))
            .expect("finish_error");

        let mut run_level_only = Run::new_restore(&clock, dest.id.clone(), None).expect("restore");
        run_level_only
            .set_restore_stats(RestoreStats {
                files_new: 0,
                files_overwritten: 0,
                files_kept: 0,
                bytes_restored: 0,
                target_dir: "/tmp/restore".to_string(),
                overwrite: RestoreOverwrite::Never,
                selection_count: 0,
                error_kind: None,
            })
            .expect("stats");
        run_level_only
            .finish_error(&clock, Some(11), Some(ErrorKind::Locked))
            .expect("finish_error");
        let run_level_id = run_level_only.id().as_str().to_string();

        let locked_id = locked_run.id().as_str().to_string();
        let pw_id = pw_run.id().as_str().to_string();

        let dir = tempfile::tempdir().expect("tempdir");
        let cfg = DaemonRunConfig {
            bus_name: kestic_test_support::bus::test_bus_name("Test.", "Issue735Restore"),
            config_path: Some(dir.path().join("config.toml")),
            state_dir: Some(dir.path().join("state")),
            clock: Arc::new(clock),
            secret_store: Some(Arc::new(InMemorySecretStore::new())),
            enable_system_monitors: false,
            enable_scheduler: false,
            enable_binary_watch: false,
            program_search_path: Some(std::ffi::OsString::new()),
            ..DaemonRunConfig::default()
        };
        let mut core = DaemonCore::new(&cfg).expect("DaemonCore::new");
        core.config.destinations.push(dest);
        core.history
            .upsert_run(&locked_run, &[])
            .expect("upsert locked_run");
        core.history
            .upsert_run(&pw_run, &[])
            .expect("upsert pw_run");
        core.history
            .upsert_run(&run_level_only, &[])
            .expect("upsert run_level_only");
        let shared = Arc::new(Mutex::new(core));

        let locked_detail =
            get_run_detail_unlocked(&shared, &locked_id).expect("locked restore detail");
        assert_eq!(locked_detail.error_kind, Some(ErrorKind::Locked));
        assert_eq!(
            locked_detail.error_action,
            Some(RecoveryAction::UnlockRepository)
        );

        let pw_detail = get_run_detail_unlocked(&shared, &pw_id).expect("pw restore detail");
        assert_eq!(pw_detail.error_kind, Some(ErrorKind::WrongPassword));
        assert_eq!(
            pw_detail.error_action,
            Some(RecoveryAction::UpdateStoredPassword)
        );

        let run_level_detail =
            get_run_detail_unlocked(&shared, &run_level_id).expect("run-level restore detail");
        assert_eq!(run_level_detail.error_kind, Some(ErrorKind::Locked));
        assert_eq!(
            run_level_detail.error_action,
            Some(RecoveryAction::UnlockRepository)
        );
        assert_eq!(
            super::restore_error_action(ErrorKind::IncompleteSnapshot, Some(3)),
            None
        );
    }
}
