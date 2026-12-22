// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Restoring files from a snapshot with `restic restore`: the selection becomes one folder of
//! the snapshot (`<snapshot>:<folder>`) plus one escaped `--include` per selected entry, and
//! every call names `--overwrite` explicitly. This module is the only place that builds the
//! arguments of `restic restore`.

pub mod mount;
mod plan;
pub mod preview;
pub mod target;

pub(crate) use plan::restore_args_raw;
pub use plan::{
    EntryKind, ProbeCollector, ResolvedPlan, RestoreCall, RestorePlan, RestoreRun,
    RestoreRunResult, RestoreStreamEvent, RestoreTarget, RestoreTargetKind, escape_glob,
    execute_restore, folder_instead_of_large, folder_instead_of_unmatchable, normalize_selection,
    plan_restore, probe_path, resolve_plan, restore_args, selection_is_whole_folder,
    selection_with_folders_instead, top_folder_seen_from,
};
use plan::{RestoreLine, check_restore_succeeded, parse_restore_line, selected_paths};
