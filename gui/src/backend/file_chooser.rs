// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Root-scoped, 1-level async folder browser backend for the exclude folder picker.

use super::daemon_call::Lane;
use super::qobject;
use crate::i18n::i18n;
use cxx_qt_lib::QString;
use kestic_core::excludes::{
    expand_folder_rule_path, has_excluded_descendant, merge_exclude_folders, normalize_folder_rule,
};
use kestic_core::mount::{current_home_dir, normalize_lexical_path};
use kestic_core::sync::LockUnpoisoned;
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::Mutex;

/// Exclusion status of a folder relative to already configured exclude rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ExcludeStatus {
    Available,
    AlreadyExcluded,
    ParentExcluded,
}

/// Single direct subdirectory entry returned by the 1-level folder browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FolderPickerEntry {
    pub(crate) name: String,
    pub(crate) path: String,
    pub(crate) rule: String,
    pub(crate) is_hidden: bool,
    pub(crate) status: ExcludeStatus,
}

/// JSON payload delivered to QML for a folder-listing request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FolderListingReply {
    pub(crate) generation: u64,
    pub(crate) root: String,
    pub(crate) dir: String,
    pub(crate) entries: Vec<FolderPickerEntry>,
    pub(crate) from_cache: bool,
    pub(crate) error: String,
}

fn expand_home_prefix(raw: &str, home_dir: Option<&Path>) -> PathBuf {
    expand_folder_rule_path(raw, home_dir)
}

/// Resolves the scoped root directory for the exclude picker from `source_path`,
/// falling back to the nearest existing non-root ancestor directory or `home_dir`.
pub(crate) fn resolve_picker_root(source_path: &str, home_dir: Option<&Path>) -> PathBuf {
    if !source_path.trim().is_empty() {
        let raw = if Path::new(source_path).is_dir() {
            source_path
        } else {
            source_path.trim_start()
        };
        let candidate = if let Some(home) = home_dir
            && (raw == "~" || raw.starts_with("~/"))
        {
            let rest = raw.strip_prefix("~/").unwrap_or("");
            if rest.is_empty() {
                normalize_lexical_path(home)
            } else {
                normalize_lexical_path(&home.join(rest))
            }
        } else {
            expand_home_prefix(raw, home_dir)
        };
        if candidate == Path::new("/") {
            return PathBuf::from("/");
        }
        if candidate.is_absolute() {
            for ancestor in candidate.ancestors().take_while(|p| *p != Path::new("/")) {
                if ancestor.is_dir() {
                    return normalize_lexical_path(ancestor);
                }
            }
        }
    }
    if let Some(home) = home_dir
        && home.is_dir()
    {
        return normalize_lexical_path(home);
    }
    PathBuf::from("/")
}

/// Returns `true` when `candidate` is lexically inside `root` (or equal to `root`),
/// rejecting `..` traversal and paths outside `root`.
pub(crate) fn is_within_picker_root(root: &Path, candidate: &Path) -> bool {
    if candidate
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return false;
    }
    let norm_root = normalize_lexical_path(root);
    let norm_candidate = normalize_lexical_path(candidate);
    norm_candidate.starts_with(&norm_root)
}

/// Classifies `rule` against `existing_rules` as available, already excluded, or parent excluded.
pub(crate) fn classify_exclude_status(
    rule: &str,
    existing_rules: &[String],
    home_dir: Option<&Path>,
) -> ExcludeStatus {
    if rule.is_empty() {
        return ExcludeStatus::Available;
    }
    let expanded_rule = expand_home_prefix(rule, home_dir);
    let mut parent_excluded = false;

    for existing in existing_rules {
        if existing.trim().is_empty() {
            continue;
        }
        let trimmed = existing.trim_start();
        let norm_existing = normalize_folder_rule(trimmed, home_dir);
        let expanded_existing = expand_home_prefix(&norm_existing, home_dir);
        if expanded_rule == expanded_existing {
            return ExcludeStatus::AlreadyExcluded;
        }
        if expanded_rule.starts_with(&expanded_existing) {
            parent_excluded = true;
        }
    }

    if parent_excluded {
        ExcludeStatus::ParentExcluded
    } else {
        ExcludeStatus::Available
    }
}

/// Classifies `rule` against both saved `existing_rules` and in-dialog `pending_rules`.
/// A strict ancestor in `pending_rules` yields [`ExcludeStatus::ParentExcluded`], while an exact
/// match in `pending_rules` stays [`ExcludeStatus::Available`] so the user can uncheck it.
pub(crate) fn classify_exclude_status_with_pending(
    rule: &str,
    existing_rules: &[String],
    pending_rules: &[String],
    home_dir: Option<&Path>,
) -> ExcludeStatus {
    let saved_status = classify_exclude_status(rule, existing_rules, home_dir);
    if saved_status != ExcludeStatus::Available || rule.is_empty() {
        return saved_status;
    }
    let expanded_rule = expand_home_prefix(rule, home_dir);
    for pending in pending_rules {
        if pending.trim().is_empty() {
            continue;
        }
        let trimmed = pending.trim_start();
        let norm_pending = normalize_folder_rule(trimmed, home_dir);
        let expanded_pending = expand_home_prefix(&norm_pending, home_dir);
        if expanded_rule != expanded_pending && expanded_rule.starts_with(&expanded_pending) {
            return ExcludeStatus::ParentExcluded;
        }
    }
    ExcludeStatus::Available
}

/// Toggles `rule` inside the in-dialog pending selection list. Adding a parent folder prunes any
/// already-pending strict descendants beneath it.
pub(crate) fn toggle_pending_exclude_rule(
    pending_rules: &[String],
    rule: &str,
    home_dir: Option<&Path>,
) -> Vec<String> {
    if rule.trim().is_empty() {
        return pending_rules.to_vec();
    }
    let trimmed = rule.trim_start();
    let norm_rule = normalize_folder_rule(trimmed, home_dir);
    let stored_rule = if norm_rule.is_empty() {
        trimmed.to_string()
    } else {
        norm_rule
    };
    let expanded_rule = expand_home_prefix(&stored_rule, home_dir);

    let already_selected = pending_rules.iter().any(|existing| {
        if existing.trim().is_empty() {
            return false;
        }
        let norm_existing = normalize_folder_rule(existing.trim_start(), home_dir);
        expand_home_prefix(&norm_existing, home_dir) == expanded_rule
    });

    if already_selected {
        return pending_rules
            .iter()
            .filter(|existing| {
                if existing.trim().is_empty() {
                    return false;
                }
                let norm_existing = normalize_folder_rule(existing.trim_start(), home_dir);
                expand_home_prefix(&norm_existing, home_dir) != expanded_rule
            })
            .cloned()
            .collect();
    }

    let mut out: Vec<String> = pending_rules
        .iter()
        .filter(|existing| {
            if existing.trim().is_empty() {
                return false;
            }
            let norm_existing = normalize_folder_rule(existing.trim_start(), home_dir);
            let expanded_existing = expand_home_prefix(&norm_existing, home_dir);
            !(expanded_existing != expanded_rule && expanded_existing.starts_with(&expanded_rule))
        })
        .cloned()
        .collect();
    out.push(stored_rule);
    out
}

fn dir_escapes_via_symlink(norm_root: &Path, norm_dir: &Path) -> bool {
    if let Ok(rel) = norm_dir.strip_prefix(norm_root) {
        let mut acc = norm_root.to_path_buf();
        for comp in rel.components() {
            acc.push(comp);
            if fs::symlink_metadata(&acc).is_ok_and(|m| m.file_type().is_symlink()) {
                return true;
            }
        }
    }
    if let (Ok(canon_root), Ok(canon_dir)) =
        (fs::canonicalize(norm_root), fs::canonicalize(norm_dir))
        && !canon_dir.starts_with(&canon_root)
    {
        return true;
    }
    false
}

fn is_real_directory(entry: &fs::DirEntry) -> bool {
    match entry.file_type() {
        Ok(ft) => {
            if ft.is_symlink() || ft.is_file() {
                false
            } else if ft.is_dir() {
                true
            } else {
                // DT_UNKNOWN or special entry: fall back to symlink_metadata (never follows symlinks).
                fs::symlink_metadata(entry.path()).is_ok_and(|meta| meta.is_dir())
            }
        }
        Err(_) => false,
    }
}

/// Lists direct subdirectories of `dir` (1-level `read_dir`, skipping files and symlinks),
/// sorted case-insensitively.
pub(crate) fn list_subfolders_one_level(
    root: &Path,
    dir: &Path,
    home_dir: Option<&Path>,
) -> Result<Vec<FolderPickerEntry>, String> {
    if !is_within_picker_root(root, dir) {
        return Err(i18n("This folder is outside the backup source.").to_string());
    }
    let norm_root = normalize_lexical_path(root);
    let norm_dir = normalize_lexical_path(dir);
    if norm_dir.to_string_lossy().contains(['\n', '\r', '\0']) {
        return Err(i18n("This folder name is not supported in exclude rules.").to_string());
    }
    if dir_escapes_via_symlink(&norm_root, &norm_dir) {
        return Err(i18n("This folder is outside the backup source.").to_string());
    }
    let read_dir = fs::read_dir(&norm_dir)
        .map_err(|err| i18n("Could not open folder: %1").subs(&[&err.to_string()]))?;

    let mut entries = Vec::new();
    for item in read_dir {
        let Ok(entry) = item else {
            continue;
        };
        if !is_real_directory(&entry) {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name.contains(['\n', '\r', '\0']) {
            continue;
        }
        let path_buf = entry.path();
        let path_str = path_buf.to_string_lossy().into_owned();
        let rule = normalize_folder_rule(&path_str, home_dir);
        entries.push(FolderPickerEntry {
            is_hidden: name.starts_with('.'),
            name,
            path: path_str,
            rule,
            status: ExcludeStatus::Available,
        });
    }

    entries.sort_by_cached_key(|entry| (entry.name.to_lowercase(), entry.name.clone()));
    Ok(entries)
}

/// Per-dialog RAM session cache and generation tracker for the exclude folder picker.
#[derive(Default)]
pub(crate) struct FolderPickerSession {
    latest_generation: u64,
    cache: HashMap<PathBuf, Vec<FolderPickerEntry>>,
}

impl FolderPickerSession {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn reset(&mut self) -> u64 {
        self.cache.clear();
        self.latest_generation += 1;
        self.latest_generation
    }

    pub(crate) fn close(&mut self) {
        self.cache.clear();
        self.latest_generation += 1;
    }

    pub(crate) fn next_generation(&mut self) -> u64 {
        self.latest_generation += 1;
        self.latest_generation
    }

    pub(crate) fn cached_entries(&self, dir: &Path) -> Option<&[FolderPickerEntry]> {
        self.cache.get(dir).map(Vec::as_slice)
    }

    pub(crate) fn store_if_current(
        &mut self,
        generation: u64,
        dir: PathBuf,
        entries: Vec<FolderPickerEntry>,
    ) -> bool {
        if generation != self.latest_generation {
            return false;
        }
        self.cache.insert(dir, entries);
        true
    }
}

static PICKER_SESSION: Mutex<Option<FolderPickerSession>> = Mutex::new(None);

fn with_session<T>(f: impl FnOnce(&mut FolderPickerSession) -> T) -> T {
    let mut guard = PICKER_SESSION.lock_unpoisoned();
    let session = guard.get_or_insert_with(FolderPickerSession::new);
    f(session)
}

fn classify_entries(
    entries: &[FolderPickerEntry],
    existing_rules: &[String],
    pending_rules: &[String],
    home_dir: Option<&Path>,
) -> Vec<FolderPickerEntry> {
    entries
        .iter()
        .map(|entry| {
            let mut classified = entry.clone();
            classified.status = classify_exclude_status_with_pending(
                &entry.rule,
                existing_rules,
                pending_rules,
                home_dir,
            );
            classified
        })
        .collect()
}

/// Fetches `dir` within `root` for `generation`, using the RAM cache on hit or `read_dir` on miss,
/// and discarding stale generations.
pub(crate) fn fetch_picker_dir(
    session_mutex: &Mutex<Option<FolderPickerSession>>,
    generation: u64,
    root: &Path,
    dir: &Path,
    existing_rules: &[String],
    pending_rules: &[String],
    home_dir: Option<&Path>,
) -> Option<FolderListingReply> {
    let norm_root = normalize_lexical_path(root);
    let norm_dir = normalize_lexical_path(dir);
    let raw_within_root = is_within_picker_root(root, dir);

    {
        let mut guard = session_mutex.lock_unpoisoned();
        let session = guard.get_or_insert_with(FolderPickerSession::new);
        if generation < session.latest_generation {
            return None;
        }
        if raw_within_root
            && !dir_escapes_via_symlink(&norm_root, &norm_dir)
            && let Some(cached) = session.cached_entries(&norm_dir)
        {
            return Some(FolderListingReply {
                generation,
                root: norm_root.to_string_lossy().into_owned(),
                dir: norm_dir.to_string_lossy().into_owned(),
                entries: classify_entries(cached, existing_rules, pending_rules, home_dir),
                from_cache: true,
                error: String::new(),
            });
        }
    }

    let listing = if raw_within_root {
        list_subfolders_one_level(&norm_root, &norm_dir, home_dir)
    } else {
        Err(i18n("This folder is outside the backup source.").to_string())
    };

    let mut guard = session_mutex.lock_unpoisoned();
    let session = guard.get_or_insert_with(FolderPickerSession::new);
    if generation < session.latest_generation {
        return None;
    }

    match listing {
        Ok(raw_entries) => {
            session.store_if_current(generation, norm_dir.clone(), raw_entries.clone());
            Some(FolderListingReply {
                generation,
                root: norm_root.to_string_lossy().into_owned(),
                dir: norm_dir.to_string_lossy().into_owned(),
                entries: classify_entries(&raw_entries, existing_rules, pending_rules, home_dir),
                from_cache: false,
                error: String::new(),
            })
        }
        Err(error) => Some(FolderListingReply {
            generation,
            root: norm_root.to_string_lossy().into_owned(),
            dir: norm_dir.to_string_lossy().into_owned(),
            entries: Vec::new(),
            from_cache: false,
            error,
        }),
    }
}

impl qobject::KesticApp {
    /// Opens a fresh exclude folder picker session for `source_path` and lists the scoped root
    /// off the Qt thread, delivering [`FolderListingReply`] JSON via `daemonCallDone`.
    pub(super) fn open_exclude_folder_picker(
        self: Pin<&mut Self>,
        source_path: &QString,
        existing_json: &QString,
    ) -> i32 {
        let source = source_path.to_string();
        let existing: Vec<String> =
            serde_json::from_str(&existing_json.to_string()).unwrap_or_default();
        let generation = with_session(FolderPickerSession::reset);
        self.run_background_answer(Lane::Alone, move || {
            let home = current_home_dir();
            let root = resolve_picker_root(&source, home.as_deref());
            let Some(reply) = fetch_picker_dir(
                &PICKER_SESSION,
                generation,
                &root,
                &root,
                &existing,
                &[],
                home.as_deref(),
            ) else {
                return (false, String::new());
            };
            (true, serde_json::to_string(&reply).unwrap_or_default())
        })
    }

    /// Lists direct subfolders of `dir` inside `root` off the Qt thread.
    pub(super) fn list_exclude_subfolders(
        self: Pin<&mut Self>,
        root: &QString,
        dir: &QString,
        existing_json: &QString,
        pending_json: &QString,
    ) -> i32 {
        let root_path = PathBuf::from(root.to_string());
        let dir_path = PathBuf::from(dir.to_string());
        let existing: Vec<String> =
            serde_json::from_str(&existing_json.to_string()).unwrap_or_default();
        let pending: Vec<String> =
            serde_json::from_str(&pending_json.to_string()).unwrap_or_default();
        let generation = with_session(FolderPickerSession::next_generation);
        self.run_background_answer(Lane::Alone, move || {
            let home = current_home_dir();
            let Some(reply) = fetch_picker_dir(
                &PICKER_SESSION,
                generation,
                &root_path,
                &dir_path,
                &existing,
                &pending,
                home.as_deref(),
            ) else {
                return (false, String::new());
            };
            (true, serde_json::to_string(&reply).unwrap_or_default())
        })
    }

    /// Toggles `rule` in `pending_json`, pruning nested children when a parent is selected.
    pub(super) fn toggle_pending_exclude_rule(
        &self,
        pending_json: &QString,
        rule: &QString,
    ) -> QString {
        let pending: Vec<String> =
            serde_json::from_str(&pending_json.to_string()).unwrap_or_default();
        let home = current_home_dir();
        let next = toggle_pending_exclude_rule(&pending, &rule.to_string(), home.as_deref());
        let json = serde_json::to_string(&next).unwrap_or_else(|_| "[]".to_string());
        QString::from(&json)
    }

    /// Clears the per-dialog RAM cache and invalidates in-flight folder loads.
    pub(super) fn close_exclude_folder_picker(&self) {
        with_session(FolderPickerSession::close);
    }

    /// Normalizes and deduplicates `candidates_json` against `existing_json`.
    pub(super) fn merge_exclude_folders(
        &self,
        existing_json: &QString,
        candidates_json: &QString,
    ) -> QString {
        let existing: Vec<String> =
            serde_json::from_str(&existing_json.to_string()).unwrap_or_default();
        let candidates: Vec<String> =
            serde_json::from_str(&candidates_json.to_string()).unwrap_or_default();
        let home = current_home_dir();
        let merged = merge_exclude_folders(&existing, &candidates, home.as_deref());
        let json = serde_json::to_string(&merged).unwrap_or_else(|_| "[]".to_string());
        QString::from(&json)
    }

    /// Returns `true` when any rule in `existing_json` or `pending_json` is a strict descendant
    /// of `rule`.
    pub(super) fn has_excluded_descendant(
        &self,
        existing_json: &QString,
        pending_json: &QString,
        rule: &QString,
    ) -> bool {
        let existing: Vec<String> =
            serde_json::from_str(&existing_json.to_string()).unwrap_or_default();
        let pending: Vec<String> =
            serde_json::from_str(&pending_json.to_string()).unwrap_or_default();
        let home = current_home_dir();
        has_excluded_descendant(&rule.to_string(), &existing, &pending, home.as_deref())
    }
}

#[cfg(test)]
mod tests;
