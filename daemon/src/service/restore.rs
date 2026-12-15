// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Restore area: snapshot lists, snapshot queries (browse, search, compare), restore preview and
//! restore runs.

pub(super) mod mount;
mod preview;
pub(super) mod runner;
pub(super) mod snapshot_queries;
pub(super) mod snapshots;
