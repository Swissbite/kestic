// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Tolerant restic snapshot JSON parser.

pub mod delete;
pub mod diff;
pub mod find;
pub mod foreign_cleanup;
pub mod list;
pub mod ls;
pub mod presence;
pub mod query_list;
mod types;

pub use types::{
    BACKUP_TAG_PREFIX, ResticSnapshot, SnapshotId, SnapshotSize, SnapshotSummary, short_id,
    sort_newest_first,
};
pub(crate) use types::{META_TAG_PREFIX, deserialize_null_default};
