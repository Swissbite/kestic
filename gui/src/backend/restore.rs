// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Snapshot lists of the restore area for [`super::qobject::KesticApp`]. The daemon calls run
//! off the Qt thread; `poll_restore` hands the results to QML.

use super::daemon_call::Lane;
use super::qobject;
use crate::i18n::{daemon_unavailable_text, dbus_error_text, tr};
use crate::state_cache::shared_state;
use kestic_core::sync::LockUnpoisoned;
use kestic_daemon::dbus_api::{BackupSnapshotsDto, DestinationSnapshotsDto, KesticClient};
use kestic_i18n::codes::ErrorKind;
use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Mutex, OnceLock};

/// Snapshot lists loaded for the restore area.
#[derive(Default)]
pub(crate) struct RestoreCache {
    /// All snapshots per destination ID, or the error text of the call.
    pub(crate) destinations: HashMap<String, Result<DestinationSnapshotsDto, String>>,
    /// Per destination ID, the names of its backups that are not configured here, by backup
    /// ID; asked for only while this computer has no backup of its own.
    pub(crate) described_names: HashMap<String, HashMap<String, String>>,
    /// The backup whose snapshots are loaded, and the result.
    pub(crate) backup_snapshots: Option<(String, Result<BackupSnapshotsDto, String>)>,
    overview_generation: u64,
    snapshots_generation: u64,
    /// Destinations of the current overview load that have not answered yet.
    overview_pending: usize,
    /// A destination answered since the last poll.
    overview_changed: bool,
    overview_done: bool,
    snapshots_done: bool,
}

impl RestoreCache {
    pub(crate) fn is_overview_loading(&self) -> bool {
        self.overview_pending > 0
    }
}

pub(crate) fn restore_cache() -> &'static Mutex<RestoreCache> {
    static CACHE: OnceLock<Mutex<RestoreCache>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

/// Whether this computer has no backup of its own.
pub(crate) fn without_own_backup() -> bool {
    shared_state()
        .lock_unpoisoned()
        .state
        .as_ref()
        .is_some_and(|s| s.backups.is_empty())
}

/// The names of the backups of `dto` that are not configured here, by backup ID, as their
/// metadata snapshots give them.
fn described_names(
    client: &KesticClient,
    dto: &DestinationSnapshotsDto,
) -> HashMap<String, String> {
    if dto.described.is_empty() {
        return HashMap::new();
    }
    client
        .list_adoptable_backups(&dto.destination_id)
        .map_or_else(
            |_| HashMap::new(),
            |listed| {
                listed
                    .backups
                    .into_iter()
                    .filter_map(|b| Some((b.backup_id, b.name?)))
                    .collect()
            },
        )
}

/// The IDs of the configured destinations, in config order.
pub(super) fn configured_destination_ids() -> Vec<String> {
    let guard = shared_state().lock_unpoisoned();
    guard.state.as_ref().map_or_else(Vec::new, |s| {
        s.config
            .destinations
            .iter()
            .map(|d| d.id.as_str().to_string())
            .collect()
    })
}

impl qobject::KesticApp {
    /// Clears cached destination listings so returning to the Restore tab never shows stale
    /// snapshot counts or hides «Other snapshots» discovery.
    pub(super) fn clear_restore_overview_cache(mut self: Pin<&mut Self>) {
        {
            let mut cache = restore_cache().lock_unpoisoned();
            cache.overview_generation += 1;
            cache.overview_pending = 0;
            cache.overview_done = false;
            cache.overview_changed = false;
            cache.destinations.clear();
            cache.described_names.clear();
        }
        self.as_mut().set_restore_overview_loading(false);
        self.as_mut().restore_overview_updated();
    }

    /// Loads the snapshots of every destination for the backup list of the restore area. Each
    /// destination is asked in its own thread, so a slow or unreachable one does not hold back
    /// the counts of the others.
    pub(super) fn load_restore_overview(mut self: Pin<&mut Self>) {
        let dest_ids = configured_destination_ids();
        let generation = {
            let mut cache = restore_cache().lock_unpoisoned();
            cache.overview_generation += 1;
            cache.overview_pending = dest_ids.len();
            cache.overview_done = dest_ids.is_empty();
            cache.overview_changed = false;
            cache.destinations.clear();
            cache.described_names.clear();
            cache.overview_generation
        };
        self.as_mut()
            .set_restore_overview_loading(!dest_ids.is_empty());
        self.as_mut().restore_overview_updated();
        for id in dest_ids {
            let asked = id.clone();
            self.as_mut().call_daemon(
                Lane::Alone,
                move |client| {
                    let listed = client
                        .list_destination_snapshots(&asked)
                        .map_err(|e| dbus_error_text(&e));
                    let names = match &listed {
                        Ok(dto) if dto.error_kind.is_none() => described_names(client, dto),
                        _ => HashMap::new(),
                    };
                    (listed, names)
                },
                move |app, listed| {
                    let (result, names) =
                        listed.unwrap_or_else(|_| (Err(daemon_unavailable_text()), HashMap::new()));
                    let mut cache = restore_cache().lock_unpoisoned();
                    if cache.overview_generation == generation {
                        cache.described_names.insert(id.clone(), names);
                        cache.destinations.insert(id, result);
                        cache.overview_pending -= 1;
                        cache.overview_changed = true;
                        cache.overview_done = cache.overview_pending == 0;
                    }
                    drop(cache);
                    app.poll_restore();
                },
            );
        }
    }

    /// Loads the snapshots of `backup_id` for the snapshot list of the restore area.
    pub(super) fn load_restore_snapshots(
        mut self: Pin<&mut Self>,
        backup_id: &cxx_qt_lib::QString,
    ) {
        let backup_id = backup_id.to_string();
        let generation = {
            let mut cache = restore_cache().lock_unpoisoned();
            cache.snapshots_generation += 1;
            cache.snapshots_done = false;
            cache.backup_snapshots = None;
            cache.snapshots_generation
        };
        self.as_mut().set_restore_snapshots_loading(true);
        self.as_mut()
            .set_restore_snapshots_error(cxx_qt_lib::QString::from(""));
        self.as_mut()
            .set_restore_snapshots_error_kind(cxx_qt_lib::QString::default());
        self.as_mut().restore_snapshots_updated();
        let asked = backup_id.clone();
        self.call_daemon(
            Lane::Alone,
            move |client| {
                client
                    .list_backup_snapshots(&asked)
                    .map_err(|e| dbus_error_text(&e))
            },
            move |app, listed| {
                let result = listed.unwrap_or_else(|_| Err(daemon_unavailable_text()));
                let mut cache = restore_cache().lock_unpoisoned();
                if cache.snapshots_generation == generation {
                    cache.backup_snapshots = Some((backup_id, result));
                    cache.snapshots_done = true;
                }
                drop(cache);
                app.poll_restore();
            },
        );
    }

    /// Hands finished snapshot lists to QML (called by `poll_events`).
    pub(super) fn poll_restore(mut self: Pin<&mut Self>) {
        let (overview_changed, overview_done, snapshots_done) = {
            let mut cache = restore_cache().lock_unpoisoned();
            (
                std::mem::take(&mut cache.overview_changed),
                std::mem::take(&mut cache.overview_done),
                std::mem::take(&mut cache.snapshots_done),
            )
        };
        if overview_done {
            self.as_mut().set_restore_overview_loading(false);
        }
        if overview_changed || overview_done {
            self.as_mut().restore_overview_updated();
        }
        if snapshots_done {
            let (backup_id, error, kind) = snapshot_load_outcome();
            self.as_mut().set_restore_snapshots_loading(false);
            self.as_mut()
                .set_restore_snapshots_backup_id(cxx_qt_lib::QString::from(&backup_id));
            self.as_mut()
                .set_restore_snapshots_error(cxx_qt_lib::QString::from(&error));
            self.as_mut()
                .set_restore_snapshots_error_kind(cxx_qt_lib::QString::from(kind));
            self.as_mut().restore_snapshots_updated();
        }
    }
}

/// Outcome of the last snapshot list load: the backup ID, error text (code text or raw detail),
/// and error kind code.
fn snapshot_load_outcome() -> (String, String, &'static str) {
    match &restore_cache().lock_unpoisoned().backup_snapshots {
        Some((backup_id, Ok(dto))) => {
            let error = dto.current_error.as_ref().map_or_else(String::new, |raw| {
                match dto.current_error_kind {
                    Some(kind) if kind != ErrorKind::Unknown => tr(&kind.message(None, false)),
                    _ => raw.clone(),
                }
            });
            let kind = dto.current_error_kind.map_or("", |k| k.as_str());
            (backup_id.clone(), error, kind)
        }
        Some((backup_id, Err(err))) => (backup_id.clone(), err.clone(), ""),
        None => (String::new(), String::new(), ""),
    }
}
