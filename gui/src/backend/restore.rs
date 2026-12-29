// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Snapshot lists of the restore area for [`super::qobject::KesticApp`]. The daemon calls run
//! off the Qt thread; `poll_restore` hands the results to QML.

use super::daemon_call::Lane;
use super::qobject;
use crate::backup::summary_texts::format_relative_time;
use crate::i18n::{daemon_unavailable_text, dbus_error_text, tr};
use crate::restore::restore_snapshots_model::{
    day_section, parse_time, snapshot_header_summary, snapshot_size_text,
};
use crate::state_cache::shared_state;
use crate::time_texts::{
    cached_daemon_now, format_datetime_display, format_day_group, format_time_short, to_local,
};
use crate::ui_texts::GuiText;
use cxx_qt_lib::QString;
use kestic_core::restore::mount::resolve_open_path;
use kestic_core::snapshot::ls::start_dir;
use kestic_core::sync::LockUnpoisoned;
use kestic_daemon::dbus_api::{
    ActiveMountDto, BackupSnapshotsDto, DestinationSnapshotsDto, KesticClient,
};
use kestic_i18n::codes::ErrorKind;
use std::collections::HashMap;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Mutex, OnceLock};

/// Target state that a cached backup snapshot preview is valid for.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct PreviewTarget {
    destination_id: String,
    last_run_id: String,
    destination_revision: String,
    last_maintenance_run_id: String,
    destination_reachable: bool,
}

impl PreviewTarget {
    /// Compares the destination and run state without invalidating cached 0-snapshot knowledge
    /// when a previously reachable destination goes offline.
    fn matches_snapshot_state(&self, other: &Self) -> bool {
        self.destination_id == other.destination_id
            && self.last_run_id == other.last_run_id
            && self.destination_revision == other.destination_revision
            && self.last_maintenance_run_id == other.last_maintenance_run_id
    }
}

/// Cached snapshot preview state for one backup in `BackupDetailPage`.
#[derive(Default)]
struct BackupPreviewEntry {
    loading: bool,
    generation: u64,
    target: PreviewTarget,
    result: Option<Result<BackupSnapshotsDto, String>>,
}

/// Decision for `prepare_preview_load`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreviewLoadAction {
    AlreadyLoading,
    CacheHit,
    Fetch(u64),
}

/// Returns whether `entry` is a valid cached preview hit for `target`.
/// When `retry_errors` is true (page open/revisit), errors and offline responses never hit;
/// when false (periodic `modelsUpdated` tick), an unchanged target does not re-fetch errors.
fn is_preview_cache_hit(
    entry: &BackupPreviewEntry,
    target: &PreviewTarget,
    retry_errors: bool,
) -> bool {
    if entry.target != *target {
        return false;
    }
    if retry_errors {
        matches!(&entry.result, Some(Ok(dto)) if dto.current_error.is_none())
    } else {
        entry.result.is_some()
    }
}

/// Decides whether `backup_id` should reuse the cache, wait for an in-flight request, or start
/// a new fetch (bumping `generation` if an in-flight request is for an outdated target).
fn prepare_preview_load(
    cache: &mut RestoreCache,
    backup_id: &str,
    target: PreviewTarget,
    retry_errors: bool,
) -> PreviewLoadAction {
    let entry = cache
        .backup_previews
        .entry(backup_id.to_string())
        .or_default();
    if entry.loading && entry.target == target {
        return PreviewLoadAction::AlreadyLoading;
    }
    if !entry.loading && is_preview_cache_hit(entry, &target, retry_errors) {
        return PreviewLoadAction::CacheHit;
    }
    entry.loading = true;
    entry.generation += 1;
    entry.target = target;
    entry.result = None;
    PreviewLoadAction::Fetch(entry.generation)
}

fn finished_run_key(status: kestic_core::model::RunStatus, id: &str) -> String {
    if matches!(
        status,
        kestic_core::model::RunStatus::Pending | kestic_core::model::RunStatus::Running
    ) {
        String::new()
    } else {
        id.to_string()
    }
}

/// Reads the `PreviewTarget` for `backup_id` from `state`.
fn backup_preview_target_in_state(
    state: &kestic_daemon::dbus_api::DaemonStateDto,
    backup_id: &str,
) -> PreviewTarget {
    let Some(backup) = state
        .backups
        .iter()
        .find(|b| b.backup.id.as_str() == backup_id)
    else {
        return PreviewTarget::default();
    };
    let dest_id = backup.backup.destination_id.as_str();
    let dest = state
        .destinations
        .iter()
        .find(|d| d.destination.id.as_str() == dest_id);
    PreviewTarget {
        destination_id: dest_id.to_string(),
        last_run_id: backup
            .last_run
            .as_ref()
            .map_or_default(|r| finished_run_key(r.status(), r.id().as_str())),
        destination_revision: dest.map_or_default(|d| d.revision.clone()),
        last_maintenance_run_id: dest
            .and_then(|d| d.last_maintenance_run.as_ref())
            .map_or_default(|r| finished_run_key(r.status(), r.id().as_str())),
        destination_reachable: dest.is_some_and(|d| d.availability.reachable),
    }
}

/// Reads the current `PreviewTarget` for `backup_id` from `shared_state()`.
fn backup_preview_target(backup_id: &str) -> PreviewTarget {
    let guard = shared_state().lock_unpoisoned();
    let Some(state) = guard.state.as_ref() else {
        return PreviewTarget::default();
    };
    backup_preview_target_in_state(state, backup_id)
}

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
    /// Last successful snapshot list per `(backup_id, destination_id)` with the time it was loaded.
    pub(crate) last_known_backup_snapshots:
        HashMap<(String, String), (BackupSnapshotsDto, time::OffsetDateTime)>,
    /// Per-backup snapshot preview cache for `BackupDetailPage` (independent of
    /// `backup_snapshots` and `RestoreSnapshotsModel`).
    backup_previews: HashMap<String, BackupPreviewEntry>,
    overview_generation: u64,
    snapshots_generation: u64,
    /// Destinations of the current overview load that have not answered yet.
    overview_pending: usize,
    /// A destination answered since the last poll.
    overview_changed: bool,
    overview_done: bool,
    pub(crate) snapshots_done: bool,
    /// Backup IDs whose `BackupDetailPage` snapshot preview changed since the last poll.
    preview_changed: Vec<String>,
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
        self.as_mut()
            .set_restore_snapshots_error_icon(cxx_qt_lib::QString::default());
        self.as_mut()
            .set_restore_snapshots_stale_marker(cxx_qt_lib::QString::default());
        self.as_mut().set_restore_snapshots_stale(false);
        self.as_mut().restore_snapshots_updated();
        let asked = backup_id.clone();
        let dest_id = backup_destination_id(&asked);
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
                    if let Ok(ref dto) = result
                        && dto.current_error.is_none()
                        && !dest_id.is_empty()
                    {
                        cache.last_known_backup_snapshots.insert(
                            (backup_id.clone(), dest_id),
                            (dto.clone(), crate::time_texts::current_now()),
                        );
                    }
                    cache.backup_snapshots = Some((backup_id, result));
                    cache.snapshots_done = true;
                }
                drop(cache);
                app.poll_restore();
            },
        );
    }

    /// Loads the compact 2-snapshot preview for `BackupDetailPage` (cached per `backup_id`,
    /// independent of `RestoreSnapshotsModel`).
    pub(super) fn load_backup_snapshot_preview(
        self: Pin<&mut Self>,
        backup_id: &cxx_qt_lib::QString,
    ) {
        self.load_backup_snapshot_preview_with_mode(backup_id, true);
    }

    /// Refreshes the snapshot preview only if `PreviewTarget` changed (used on `modelsUpdated`
    /// so periodic ticks do not re-spawn failing/offline calls).
    pub(super) fn refresh_backup_snapshot_preview_if_changed(
        self: Pin<&mut Self>,
        backup_id: &cxx_qt_lib::QString,
    ) {
        self.load_backup_snapshot_preview_with_mode(backup_id, false);
    }

    fn load_backup_snapshot_preview_with_mode(
        mut self: Pin<&mut Self>,
        backup_id: &cxx_qt_lib::QString,
        retry_errors: bool,
    ) {
        let id = backup_id.to_string();
        if id.is_empty() {
            return;
        }
        let target = backup_preview_target(&id);
        let action = {
            let mut cache = restore_cache().lock_unpoisoned();
            prepare_preview_load(&mut cache, &id, target, retry_errors)
        };
        let generation = match action {
            PreviewLoadAction::AlreadyLoading => return,
            PreviewLoadAction::CacheHit => {
                if retry_errors {
                    self.as_mut()
                        .backup_snapshot_preview_updated(cxx_qt_lib::QString::from(&id));
                }
                return;
            }
            PreviewLoadAction::Fetch(next_gen) => next_gen,
        };
        self.as_mut()
            .backup_snapshot_preview_updated(cxx_qt_lib::QString::from(&id));
        let asked = id.clone();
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
                if let Some(entry) = cache.backup_previews.get_mut(&id)
                    && entry.generation == generation
                {
                    entry.loading = false;
                    entry.result = Some(result);
                    if !cache.preview_changed.contains(&id) {
                        cache.preview_changed.push(id);
                    }
                }
                drop(cache);
                app.poll_restore();
            },
        );
    }

    /// Hands finished snapshot lists to QML (called by `poll_events`).
    pub(super) fn poll_restore(mut self: Pin<&mut Self>) {
        let (overview_changed, overview_done, snapshots_done, preview_changed) = {
            let mut cache = restore_cache().lock_unpoisoned();
            (
                std::mem::take(&mut cache.overview_changed),
                std::mem::take(&mut cache.overview_done),
                std::mem::take(&mut cache.snapshots_done),
                std::mem::take(&mut cache.preview_changed),
            )
        };
        if overview_done {
            self.as_mut().set_restore_overview_loading(false);
        }
        if overview_changed || overview_done {
            self.as_mut().restore_overview_updated();
        }
        if snapshots_done {
            let outcome = snapshot_load_outcome();
            if !outcome.backup_id.is_empty() {
                restore_cache()
                    .lock_unpoisoned()
                    .backup_previews
                    .remove(&outcome.backup_id);
            }
            self.as_mut().set_restore_snapshots_loading(false);
            self.as_mut()
                .set_restore_snapshots_backup_id(cxx_qt_lib::QString::from(&outcome.backup_id));
            self.as_mut()
                .set_restore_snapshots_error(cxx_qt_lib::QString::from(&outcome.error));
            self.as_mut()
                .set_restore_snapshots_error_kind(cxx_qt_lib::QString::from(outcome.kind));
            self.as_mut()
                .set_restore_snapshots_error_icon(cxx_qt_lib::QString::from(outcome.icon));
            self.as_mut()
                .set_restore_snapshots_stale_marker(cxx_qt_lib::QString::from(
                    &outcome.stale_marker,
                ));
            self.as_mut().set_restore_snapshots_stale(outcome.stale);
            self.as_mut().restore_snapshots_updated();
        }
        for id in preview_changed {
            self.as_mut()
                .backup_snapshot_preview_updated(cxx_qt_lib::QString::from(&id));
        }
    }

    pub(super) fn mount_destination(
        mut self: Pin<&mut Self>,
        destination_id: &QString,
        snapshot_id: &QString,
    ) {
        let dest = destination_id.to_string();
        let snap = snapshot_id.to_string();
        if dest.is_empty() {
            return;
        }
        let dest_name = {
            let guard = shared_state().lock_unpoisoned();
            guard
                .state
                .as_ref()
                .and_then(|s| {
                    s.destinations
                        .iter()
                        .find(|d| d.destination.id.as_str() == dest)
                        .map(|d| d.destination.name.clone())
                })
                .unwrap_or_default()
        };
        self.as_mut().set_mount_busy(true);
        self.as_mut().set_mount_error_text(QString::from(""));
        self.as_mut().call_daemon(
            Lane::Alone,
            move |client| {
                client
                    .mount_destination(&dest, &snap)
                    .map(|dto| {
                        let banner_open_path = resolve_open_path(Path::new(&dto.mount_point), None)
                            .to_string_lossy()
                            .into_owned();
                        (dto, banner_open_path)
                    })
                    .map_err(|e| tr(&e.code().message()))
            },
            move |mut app, res| {
                app.as_mut().set_mount_busy(false);
                match res {
                    Ok(Ok((dto, banner_open_path))) => {
                        let mounts = {
                            let mut guard = shared_state().lock_unpoisoned();
                            if let Some(state) = guard.state.as_mut() {
                                if let Some(existing) = state
                                    .active_mounts
                                    .iter_mut()
                                    .find(|m| m.destination_id == dto.destination_id)
                                {
                                    existing.mount_point = dto.mount_point.clone();
                                    existing.open_path = banner_open_path;
                                } else {
                                    state.active_mounts.push(ActiveMountDto {
                                        destination_id: dto.destination_id,
                                        destination_name: dest_name,
                                        mount_point: dto.mount_point,
                                        open_path: banner_open_path,
                                        snapshot_id: None,
                                        snapshot_short_id: None,
                                        backup_id: None,
                                        backup_name: None,
                                        mounted_at_unix: 0,
                                    });
                                }
                                state.active_mounts.clone()
                            } else {
                                vec![ActiveMountDto {
                                    destination_id: dto.destination_id,
                                    destination_name: dest_name,
                                    mount_point: dto.mount_point,
                                    open_path: banner_open_path,
                                    snapshot_id: None,
                                    snapshot_short_id: None,
                                    backup_id: None,
                                    backup_name: None,
                                    mounted_at_unix: 0,
                                }]
                            }
                        };
                        app.as_mut().apply_active_mounts(&mounts);
                        app.as_mut().set_mount_error_text(QString::from(""));
                        app.as_mut().set_mount_just_succeeded(true);
                        app.as_mut()
                            .mount_open_folder_requested(QString::from(&dto.open_path));
                    }
                    Ok(Err(msg)) | Err(msg) => {
                        app.as_mut().set_mount_error_text(QString::from(&msg));
                        app.as_mut().set_mount_just_succeeded(false);
                    }
                }
            },
        );
    }

    pub(super) fn unmount_destination(mut self: Pin<&mut Self>, destination_id: &QString) {
        let dest = destination_id.to_string();
        if dest.is_empty() {
            return;
        }
        let dest_for_cb = dest.clone();
        self.as_mut().set_mount_busy(true);
        self.as_mut()
            .set_mount_busy_destination_id(QString::from(""));
        self.as_mut().call_daemon(
            Lane::Alone,
            move |client| match client.unmount_destination(&dest) {
                Ok(()) => Ok(()),
                Err(kestic_daemon::dbus_api::KesticDbusError::MountBusy(_)) => Err(None),
                Err(e) => Err(Some(tr(&e.code().message()))),
            },
            move |mut app, res| {
                app.as_mut().set_mount_busy(false);
                match res {
                    Ok(Ok(())) => finish_unmount_success(app, &dest_for_cb),
                    Ok(Err(None)) => {
                        app.as_mut().set_mount_error_text(QString::from(""));
                        app.as_mut()
                            .set_mount_busy_destination_id(QString::from(&dest_for_cb));
                    }
                    Ok(Err(Some(msg))) | Err(msg) => {
                        app.as_mut().set_mount_error_text(QString::from(&msg));
                    }
                }
            },
        );
    }

    pub(super) fn force_unmount_destination(mut self: Pin<&mut Self>, destination_id: &QString) {
        let dest = destination_id.to_string();
        if dest.is_empty() {
            return;
        }
        let dest_for_cb = dest.clone();
        self.as_mut().set_mount_busy(true);
        self.as_mut()
            .set_mount_busy_destination_id(QString::from(""));
        self.as_mut().call_daemon(
            Lane::Alone,
            move |client| {
                client
                    .force_unmount_destination(&dest)
                    .map_err(|e| tr(&e.code().message()))
            },
            move |mut app, res| {
                app.as_mut().set_mount_busy(false);
                match res {
                    Ok(Ok(())) => finish_unmount_success(app, &dest_for_cb),
                    Ok(Err(msg)) | Err(msg) => {
                        app.as_mut().set_mount_error_text(QString::from(&msg));
                    }
                }
            },
        );
    }

    pub(super) fn dismiss_mount_busy_prompt(mut self: Pin<&mut Self>) {
        self.as_mut()
            .set_mount_busy_destination_id(QString::from(""));
    }

    pub(super) fn clear_mount_feedback(mut self: Pin<&mut Self>) {
        self.as_mut().set_mount_error_text(QString::from(""));
        self.as_mut().set_mount_just_succeeded(false);
    }
}

fn finish_unmount_success(mut app: Pin<&mut qobject::KesticApp>, dest_id: &str) {
    let mut mounts = {
        let mut guard = shared_state().lock_unpoisoned();
        if let Some(state) = guard.state.as_mut() {
            state.active_mounts.retain(|m| m.destination_id != dest_id);
        }
        guard
            .state
            .as_ref()
            .map_or_default(|s| s.active_mounts.clone())
    };
    mounts.retain(|m| m.destination_id != dest_id);
    app.as_mut().apply_active_mounts(&mounts);
    app.as_mut().set_mount_error_text(QString::from(""));
    app.as_mut()
        .set_mount_busy_destination_id(QString::from(""));
    app.as_mut().set_mount_just_succeeded(false);
}

struct SnapshotLoadOutcome {
    backup_id: String,
    error: String,
    kind: &'static str,
    icon: &'static str,
    stale_marker: String,
    stale: bool,
}

fn backup_destination_id(backup_id: &str) -> String {
    let guard = shared_state().lock_unpoisoned();
    guard
        .state
        .as_ref()
        .and_then(|s| crate::state_cache::lookup_backup_summary(s, backup_id))
        .map_or_default(|b| b.backup.destination_id.as_str().to_string())
}

fn backup_destination_info(
    backup_id: &str,
) -> (
    String,
    Option<kestic_core::model::DestinationKind>,
    Option<String>,
    bool,
) {
    let guard = shared_state().lock_unpoisoned();
    let Some(state) = guard.state.as_ref() else {
        return (String::new(), None, None, false);
    };
    let Some(backup) = crate::state_cache::lookup_backup_summary(state, backup_id) else {
        return (String::new(), None, None, false);
    };
    let dest_id = backup.backup.destination_id.as_str().to_string();
    let dest = state
        .destinations
        .iter()
        .find(|d| d.destination.id == backup.backup.destination_id);
    match dest {
        Some(d) => (
            dest_id,
            Some(d.destination.kind.clone()),
            Some(d.destination.name.clone()),
            d.destination.is_removable,
        ),
        None => (dest_id, None, None, false),
    }
}

/// Outcome of the last snapshot list load: the backup ID, error text (code text or raw detail),
/// error kind code, banner icon, and optional stale-cache marker.
fn snapshot_load_outcome() -> SnapshotLoadOutcome {
    let snapshot_entry = {
        let cache = restore_cache().lock_unpoisoned();
        cache.backup_snapshots.clone()
    };
    match snapshot_entry {
        Some((backup_id, Ok(dto))) => {
            if dto.current_error_kind == Some(ErrorKind::DestinationUnreachable) {
                let (dest_id, dest_kind, dest_name, dest_is_removable) =
                    backup_destination_info(&backup_id);
                let last_loaded_at = {
                    let cache = restore_cache().lock_unpoisoned();
                    cache
                        .last_known_backup_snapshots
                        .get(&(backup_id.clone(), dest_id))
                        .map(|(_, ts)| *ts)
                };
                let banner = offline_snapshot_banner(
                    dto.current_error_kind,
                    dest_is_removable,
                    dest_kind.as_ref(),
                    dest_name.as_deref(),
                    last_loaded_at,
                    crate::time_texts::current_now(),
                );
                return SnapshotLoadOutcome {
                    backup_id,
                    error: banner.message,
                    kind: ErrorKind::DestinationUnreachable.as_str(),
                    icon: banner.icon,
                    stale: last_loaded_at.is_some(),
                    stale_marker: banner.stale_marker,
                };
            }
            let error = dto.current_error.as_ref().map_or_else(String::new, |raw| {
                match dto.current_error_kind {
                    Some(kind) if kind != ErrorKind::Unknown => tr(&kind.message(None, false)),
                    _ => raw.clone(),
                }
            });
            let kind = dto.current_error_kind.map_or("", |k| k.as_str());
            SnapshotLoadOutcome {
                backup_id,
                error,
                kind,
                icon: "",
                stale_marker: String::new(),
                stale: false,
            }
        }
        Some((backup_id, Err(err))) => SnapshotLoadOutcome {
            backup_id,
            error: err,
            kind: "",
            icon: "",
            stale_marker: String::new(),
            stale: false,
        },
        None => SnapshotLoadOutcome {
            backup_id: String::new(),
            error: String::new(),
            kind: "",
            icon: "",
            stale_marker: String::new(),
            stale: false,
        },
    }
}

/// One row of the compact snapshot preview in `BackupDetailPage`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct BackupSnapshotPreviewRow {
    snapshot_id: String,
    destination_id: String,
    label: String,
    date_time: String,
    start_dir: String,
    header_summary: String,
    tags: String,
}

/// Snapshot preview state for one backup in `BackupDetailPage`.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct BackupSnapshotPreview {
    loading: bool,
    total_count: usize,
    rows: Vec<BackupSnapshotPreviewRow>,
}

/// Formats the timestamp of a preview row concisely (e.g. «Today 12:00» or «11/10/2026 12:00»).
fn preview_when_text(
    t: Option<time::OffsetDateTime>,
    raw_time: &str,
    now: time::OffsetDateTime,
) -> String {
    let Some(t) = t else {
        return raw_time.to_string();
    };
    let date = to_local(t).date();
    let today = to_local(now).date();
    if date == today || today.previous_day() == Some(date) {
        return format!("{} {}", format_day_group(t, now), format_time_short(t));
    }
    day_section(t, now).0
}

/// Builds the 2-row snapshot preview for `dto` on `destination_id`.
fn build_backup_snapshot_preview(
    dto: &Result<BackupSnapshotsDto, String>,
    destination_id: &str,
    now: time::OffsetDateTime,
) -> BackupSnapshotPreview {
    let Ok(dto) = dto else {
        return BackupSnapshotPreview::default();
    };
    if dto.current_error.is_some() {
        return BackupSnapshotPreview::default();
    }
    let total_count = dto.current_snapshots.len();
    let rows = dto
        .current_snapshots
        .iter()
        .take(2)
        .map(|s| {
            let parsed = parse_time(s);
            let when = preview_when_text(parsed, &s.time, now);
            let size = snapshot_size_text(s);
            let date_time = parsed.map_or_else(|| s.time.clone(), format_datetime_display);
            BackupSnapshotPreviewRow {
                snapshot_id: s.id.clone(),
                destination_id: destination_id.to_string(),
                label: GuiText::TwoParts.with_args(&[&when, &size]),
                date_time,
                start_dir: start_dir(&s.paths),
                header_summary: snapshot_header_summary(s),
                tags: s.tags.join(", "),
            }
        })
        .collect();
    BackupSnapshotPreview {
        loading: false,
        total_count,
        rows,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SnapshotOfflineOutcome {
    message: String,
    icon: &'static str,
    stale_marker: String,
}

fn is_removable_local_destination(
    is_removable: bool,
    kind: Option<&kestic_core::model::DestinationKind>,
) -> bool {
    is_removable
        || matches!(
            kind,
            Some(kestic_core::model::DestinationKind::Local { path })
                if kestic_core::removable::is_legacy_removable_mount_path(path)
        )
}

fn offline_snapshot_banner(
    kind: Option<ErrorKind>,
    is_removable: bool,
    dest_kind: Option<&kestic_core::model::DestinationKind>,
    dest_name: Option<&str>,
    last_loaded_at: Option<time::OffsetDateTime>,
    now: time::OffsetDateTime,
) -> SnapshotOfflineOutcome {
    let (message, icon) = if kind == Some(ErrorKind::DestinationUnreachable) {
        if is_removable_local_destination(is_removable, dest_kind)
            && let Some(label) = dest_name.filter(|n| !n.is_empty())
        {
            (
                crate::i18n::i18n("Plug in drive ‘%1’ to see the snapshots").subs(&[label]),
                "drive-removable-media",
            )
        } else {
            (
                tr(&ErrorKind::DestinationUnreachable.message(None, false)),
                "network-disconnect",
            )
        }
    } else {
        (String::new(), "")
    };
    let stale_marker = last_loaded_at
        .map_or_default(|ts| GuiText::AsOf.with_args(&[&format_relative_time(ts, now)]));
    SnapshotOfflineOutcome {
        message,
        icon,
        stale_marker,
    }
}

impl crate::gui_helpers::GuiHelpersRust {
    /// Returns whether Kestic knows for certain that `backup_id` currently has no snapshots on
    /// its destination.
    pub(crate) fn backup_known_to_have_no_snapshots(
        &self,
        backup_id: &cxx_qt_lib::QString,
    ) -> bool {
        let id = backup_id.to_string();
        let Some(inputs) = ({
            let guard = shared_state().lock_unpoisoned();
            guard
                .state
                .as_ref()
                .and_then(|state| backup_snapshot_knowledge_inputs(state, &id))
        }) else {
            return false;
        };
        let cache = restore_cache().lock_unpoisoned();
        is_backup_known_to_have_no_snapshots(
            &id,
            inputs.last_success_at_unix,
            inputs.last_snapshot_missing,
            inputs.has_active_run,
            &inputs.target,
            &cache,
        )
    }

    /// Returns the cached snapshot preview JSON for `backup_id`.
    pub(crate) fn backup_snapshot_preview_json(
        &self,
        backup_id: &cxx_qt_lib::QString,
    ) -> cxx_qt_lib::QString {
        let id = backup_id.to_string();
        let now = cached_daemon_now();
        let preview = {
            let cache = restore_cache().lock_unpoisoned();
            match cache.backup_previews.get(&id) {
                Some(entry) if entry.loading && entry.result.is_none() => BackupSnapshotPreview {
                    loading: true,
                    total_count: 0,
                    rows: Vec::new(),
                },
                Some(entry) => match &entry.result {
                    Some(res) => {
                        build_backup_snapshot_preview(res, &entry.target.destination_id, now)
                    }
                    None => BackupSnapshotPreview::default(),
                },
                None => BackupSnapshotPreview::default(),
            }
        };
        let json = serde_json::to_string(&preview).unwrap_or_else(|_| "{}".to_string());
        cxx_qt_lib::QString::from(&json)
    }
}

/// Snapshot-knowledge inputs extracted from `DaemonStateDto` for one backup.
struct BackupSnapshotKnowledgeInputs {
    last_success_at_unix: Option<i64>,
    last_snapshot_missing: bool,
    has_active_run: bool,
    target: PreviewTarget,
}

/// Extracts snapshot-knowledge inputs for `backup_id` from `state`, returning `None` if the
/// backup is not present in `state`.
fn backup_snapshot_knowledge_inputs(
    state: &kestic_daemon::dbus_api::DaemonStateDto,
    backup_id: &str,
) -> Option<BackupSnapshotKnowledgeInputs> {
    let b = state
        .backups
        .iter()
        .find(|b| b.backup.id.as_str() == backup_id)?;
    let has_active_run = b.active_run.is_some()
        || b.last_run.as_ref().is_some_and(|r| {
            matches!(
                r.status(),
                kestic_core::model::RunStatus::Pending | kestic_core::model::RunStatus::Running
            )
        });
    Some(BackupSnapshotKnowledgeInputs {
        last_success_at_unix: b.last_success_at_unix,
        last_snapshot_missing: b.last_snapshot_missing,
        has_active_run,
        target: backup_preview_target_in_state(state, backup_id),
    })
}

/// Returns whether Kestic knows for certain that `backup_id` has 0 snapshots on
/// its destination.
fn is_backup_known_to_have_no_snapshots(
    backup_id: &str,
    last_success_at_unix: Option<i64>,
    last_snapshot_missing: bool,
    has_active_run: bool,
    expected_target: &PreviewTarget,
    cache: &RestoreCache,
) -> bool {
    if has_active_run || last_success_at_unix.is_some() {
        return false;
    }
    if last_snapshot_missing {
        return true;
    }
    if let Some(entry) = cache.backup_previews.get(backup_id)
        && entry.target.matches_snapshot_state(expected_target)
        && let Some(Ok(dto)) = &entry.result
        && dto.current_error.is_none()
    {
        return dto.current_snapshots.is_empty();
    }
    false
}

#[cfg(test)]
mod tests;
