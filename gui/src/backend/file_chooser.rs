// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Root-scoped, 1-level async folder browser backend for the exclude folder picker.

use super::daemon_call::Lane;
use super::qobject;
use crate::i18n::i18n;
use cxx_qt_lib::QString;
#[cfg(test)]
pub(crate) use kestic_core::exclude_form::{
    ExcludeStatus, classify_exclude_status, is_within_picker_root,
};
use kestic_core::exclude_form::{
    FolderListingError, FolderPickerEntry, classify_exclude_status_with_pending,
    dir_escapes_via_symlink, is_within_picker_root as core_is_within_picker_root,
    list_subfolders_one_level as core_list_subfolders_one_level, resolve_picker_root,
    toggle_pending_exclude_rule,
};
use kestic_core::excludes::{has_excluded_descendant, merge_exclude_folders};
use kestic_core::mount::{current_home_dir, normalize_lexical_path};
use kestic_core::sync::LockUnpoisoned;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Mutex;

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

fn format_listing_error(err: FolderListingError) -> String {
    match err {
        FolderListingError::OutsideSource => {
            i18n("This folder is outside the backup source.").to_string()
        }
        FolderListingError::UnsupportedName => {
            i18n("This folder name is not supported in exclude rules.").to_string()
        }
        FolderListingError::Io(detail) => i18n("Could not open folder: %1").subs(&[&detail]),
    }
}

/// Lists direct subdirectories of `dir`, mapping domain errors to localized UI text.
pub(crate) fn list_subfolders_one_level(
    root: &Path,
    dir: &Path,
    home_dir: Option<&Path>,
) -> Result<Vec<FolderPickerEntry>, String> {
    core_list_subfolders_one_level(root, dir, home_dir).map_err(format_listing_error)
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
    let raw_within_root = core_is_within_picker_root(root, dir);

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
        Err(format_listing_error(FolderListingError::OutsideSource))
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
