// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Restore area: the list models of the restore pages and their paged snapshot queries.

#[macro_use]
pub(super) mod snapshot_query;

pub(super) mod restore_backups_model;
pub(super) mod restore_groups_model;
pub(super) mod restore_preview_model;
pub(super) mod restore_snapshots_model;
pub(super) mod snapshot_browse_model;
pub(super) mod snapshot_diff_model;
pub(super) mod snapshot_search_model;
