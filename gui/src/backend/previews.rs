// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Exclude lint/path testing, dry-run previews, retention previews, maintenance previews,
//! and source detection / nested-warning checks for [`super::qobject::KesticApp`].

use super::daemon_call::{Lane, send_to_daemon, take_forgotten};
use super::qobject;
use crate::backup::dto_builders::json_or;
use crate::backup::retention_texts::{RetentionPreviewView, retention_preview_view};
use crate::backup::summary_texts::format_bytes;
use crate::daemon_events::wake_gui;
use crate::i18n::{daemon_unavailable_text, dbus_error_text, tr_text};
use crate::qt_bridge::ffi::format_count;
use crate::state_cache::shared_state;
use crate::time_texts::format_datetime_display;
use cxx_qt_lib::QString;
use kestic_core::model::{ExcludeRules, RetentionPolicy};
use kestic_core::snapshot::foreign_cleanup::{ForeignBackupGroup, OrphanedMetaGroup};
use kestic_core::sync::LockUnpoisoned;
use kestic_daemon::dbus_api::{KesticClient, KesticDbusError, PreviewStatusDto};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

type Setter = fn(Pin<&mut qobject::KesticApp>, QString);

/// The property through which one kind of preview reports its error to QML.
struct PreviewSlots {
    error: Setter,
    error_kind: Option<Setter>,
    /// Cancels a preview of this kind in the daemon.
    cancel: fn(&KesticClient, &str) -> zbus::Result<()>,
}

const DRY_RUN: PreviewSlots = PreviewSlots {
    error: qobject::KesticApp::set_dry_run_error,
    error_kind: Some(qobject::KesticApp::set_dry_run_error_kind),
    cancel: |client, pid| client.cancel_backup_dry_run(pid).map(drop),
};

const RETENTION: PreviewSlots = PreviewSlots {
    error: qobject::KesticApp::set_retention_preview_error,
    error_kind: Some(qobject::KesticApp::set_retention_preview_error_kind),
    cancel: |client, pid| client.cancel_retention_preview(pid).map(drop),
};

const DELETE_SNAPSHOTS: PreviewSlots = PreviewSlots {
    error: qobject::KesticApp::set_delete_preview_error,
    error_kind: Some(qobject::KesticApp::set_delete_preview_error_kind),
    cancel: |client, pid| client.cancel_delete_snapshots_preview(pid).map(drop),
};

const FOREIGN_CLEANUP: PreviewSlots = PreviewSlots {
    error: qobject::KesticApp::set_foreign_cleanup_preview_error,
    error_kind: None,
    cancel: |client, pid| client.cancel_foreign_cleanup_preview(pid).map(drop),
};

impl qobject::KesticApp {
    /// Puts the preview into the error state with `text`.
    fn preview_failed(mut self: Pin<&mut Self>, slots: &PreviewSlots, text: &str) {
        (slots.error)(self.as_mut(), QString::from(text));
        if let Some(set_kind) = slots.error_kind {
            set_kind(self.as_mut(), QString::default());
        }
    }

    /// Starts a preview with `start`; the request answers with its id, or with an empty text
    /// after a failure.
    fn start_preview(
        mut self: Pin<&mut Self>,
        slots: &'static PreviewSlots,
        lane: Lane,
        start: impl FnOnce(&KesticClient) -> zbus::Result<String> + Send + 'static,
    ) -> i32 {
        (slots.error)(self.as_mut(), QString::from(""));
        let asked = Arc::new(AtomicI32::new(0));
        let asked_in_answer = Arc::clone(&asked);
        let request = self.request_daemon_with_cancel(
            lane,
            start,
            |_| false,
            move |app, started| match started {
                // The page that asked has gone: nobody follows the preview, so it stops.
                Ok(Ok(preview_id)) if take_forgotten(asked_in_answer.load(Ordering::SeqCst)) => {
                    send_to_daemon(Lane::Alone, move |client| {
                        if let Err(err) = (slots.cancel)(client, &preview_id) {
                            eprintln!("kestic: cancelling a preview nobody follows failed: {err}");
                        }
                    });
                    (false, String::new())
                }
                Ok(Ok(preview_id)) => (true, preview_id),
                Ok(Err(err)) => {
                    app.preview_failed(slots, &dbus_error_text(&err));
                    (false, String::new())
                }
                Err(_) => {
                    app.preview_failed(slots, &daemon_unavailable_text());
                    (false, String::new())
                }
            },
        );
        // The answer runs on the Qt thread after this returns, so it reads the id.
        asked.store(request, Ordering::SeqCst);
        request
    }

    /// Fetches the status of a preview with `fetch`; publishes it and answers the request with it
    /// as JSON (empty after a failure).
    fn poll_preview<T: Serialize + Send + 'static>(
        self: Pin<&mut Self>,
        slots: &'static PreviewSlots,
        preview_id: &QString,
        fetch: impl FnOnce(&KesticClient, &str) -> Result<PreviewStatusDto<T>, KesticDbusError>
        + Send
        + 'static,
    ) -> i32 {
        let pid = preview_id.to_string();
        if pid.is_empty() {
            return 0;
        }
        let lane = Lane::slow("preview-status");
        self.request_daemon_with(
            lane,
            move |client| fetch(client, &pid),
            |_| false,
            move |app, status| app.show_preview_status(slots, status),
        )
    }

    /// Publishes a fetched preview status; returns whether it arrived and its JSON.
    fn show_preview_status<T: Serialize>(
        mut self: Pin<&mut Self>,
        slots: &PreviewSlots,
        status: Result<Result<PreviewStatusDto<T>, KesticDbusError>, String>,
    ) -> (bool, String) {
        match status {
            Ok(Ok(status)) => {
                if let Some(kind) = status.error_kind {
                    let text = tr_text(&kind.text(status.error_detail.as_deref()));
                    (slots.error)(self.as_mut(), QString::from(&text));
                    if let Some(set_kind) = slots.error_kind {
                        set_kind(self.as_mut(), QString::from(kind.as_str()));
                    }
                } else if let Some(set_kind) = slots.error_kind {
                    set_kind(self.as_mut(), QString::default());
                }
                (true, json_or(&status, "{}"))
            }
            Ok(Err(err)) => {
                self.preview_failed(slots, &dbus_error_text(&err));
                (false, String::new())
            }
            Err(_) => {
                self.preview_failed(slots, &daemon_unavailable_text());
                (false, String::new())
            }
        }
    }
}

impl qobject::KesticApp {
    /// The exclude rule for `item_path` as JSON in the request's result (empty after a failure).
    pub(super) fn format_exclude_rule_for_item(self: Pin<&mut Self>, item_path: &QString) -> i32 {
        let path = item_path.to_string().trim().to_string();
        self.ask_daemon(Lane::Alone, move |client| {
            client
                .format_exclude_rule_for_item(&path)
                .ok()
                .map(|dto| json_or(&dto, "{}"))
        })
    }

    /// The warnings about `excludes_json` as a JSON list in the request's result (`[]` after a
    /// failure).
    pub(super) fn lint_excludes(self: Pin<&mut Self>, excludes_json: &QString) -> i32 {
        let excludes = serde_json::from_str::<ExcludeRules>(&excludes_json.to_string()).ok();
        self.ask_daemon(Lane::Alone, move |client| {
            let warnings = excludes.and_then(|e| client.lint_excludes(&e).ok());
            Some(warnings.map_or_else(|| "[]".to_string(), |w| json_or(&w, "[]")))
        })
    }

    /// Whether `test_path` would be excluded, as JSON in the request's result (empty after a
    /// failure).
    pub(super) fn test_exclude_path(
        self: Pin<&mut Self>,
        backup_id: &QString,
        excludes_json: &QString,
        test_path: &QString,
    ) -> i32 {
        let excludes = serde_json::from_str::<ExcludeRules>(&excludes_json.to_string()).ok();
        let (backup_id, test_path) = (backup_id.to_string(), test_path.to_string());
        self.ask_daemon(Lane::Alone, move |client| {
            let excludes = excludes?;
            client
                .test_exclude_path(&backup_id, &excludes, &test_path)
                .ok()
                .map(|res| json_or(&res, "{}"))
        })
    }

    /// Asks the daemon with `call`; the request answers with its text, or fails with an empty
    /// one when `call` gives none or the daemon cannot be reached.
    fn ask_daemon(
        self: Pin<&mut Self>,
        lane: Lane,
        call: impl FnOnce(&KesticClient) -> Option<String> + Send + 'static,
    ) -> i32 {
        self.request_daemon_with(
            lane,
            call,
            |_| false,
            |_, answer| match answer {
                Ok(Some(text)) => (true, text),
                Ok(None) | Err(_) => (false, String::new()),
            },
        )
    }

    pub(super) fn start_backup_dry_run(
        mut self: Pin<&mut Self>,
        backup_id: &QString,
        excludes_json: &QString,
    ) -> i32 {
        let excludes_opt = if excludes_json.to_string().trim().is_empty() {
            None
        } else {
            match serde_json::from_str::<ExcludeRules>(&excludes_json.to_string()) {
                Ok(e) => Some(e),
                Err(err) => {
                    self.as_mut().preview_failed(&DRY_RUN, &err.to_string());
                    return 0;
                }
            }
        };
        let backup_id = backup_id.to_string();
        let lane = Lane::slow(&format!("dry-run:{backup_id}"));
        self.start_preview(&DRY_RUN, lane, move |client| {
            client.start_backup_dry_run(&backup_id, excludes_opt.as_ref())
        })
    }

    pub(super) fn start_draft_backup_dry_run(
        self: Pin<&mut Self>,
        source_path: &QString,
        excludes_json: &QString,
        destination_local_path: &QString,
    ) -> i32 {
        let src = source_path.to_string();
        let excludes = excludes_json.to_string();
        let dest_local = destination_local_path.to_string();
        let lane = Lane::slow("dry-run:draft");
        self.start_preview(&DRY_RUN, lane, move |client| {
            client.start_draft_backup_dry_run(&src, &excludes, &dest_local)
        })
    }

    pub(super) fn poll_backup_dry_run(self: Pin<&mut Self>, preview_id: &QString) -> i32 {
        self.poll_preview(
            &DRY_RUN,
            preview_id,
            KesticClient::get_backup_dry_run_status,
        )
    }

    pub(super) fn start_delete_snapshots_preview(
        mut self: Pin<&mut Self>,
        destination_id: &QString,
        snapshot_ids_json: &QString,
    ) -> i32 {
        let ids: Vec<String> = match serde_json::from_str(&snapshot_ids_json.to_string()) {
            Ok(v) => v,
            Err(err) => {
                self.as_mut()
                    .preview_failed(&DELETE_SNAPSHOTS, &err.to_string());
                return 0;
            }
        };
        let dest_id = destination_id.to_string();
        let lane = Lane::slow(&format!("delete-preview:{dest_id}"));
        self.start_preview(&DELETE_SNAPSHOTS, lane, move |client| {
            client.start_delete_snapshots_preview(&dest_id, &ids)
        })
    }

    fn parse_preview_json<T: DeserializeOwned>(
        mut self: Pin<&mut Self>,
        slots: &'static PreviewSlots,
        json: &QString,
    ) -> Option<T> {
        match serde_json::from_str(&json.to_string()) {
            Ok(v) => Some(v),
            Err(err) => {
                self.as_mut().preview_failed(slots, &err.to_string());
                None
            }
        }
    }

    fn cancel_preview_quietly(slots: &'static PreviewSlots, preview_id: &QString) {
        let pid = preview_id.to_string();
        if pid.is_empty() {
            return;
        }
        send_to_daemon(Lane::Alone, move |client| {
            let _ = (slots.cancel)(client, &pid);
        });
    }

    fn cancel_preview_and_poll<T>(
        self: Pin<&mut Self>,
        slots: &'static PreviewSlots,
        preview_id: &QString,
        label: &'static str,
        poll: fn(&KesticClient, &str) -> Result<PreviewStatusDto<T>, KesticDbusError>,
    ) where
        T: Serialize + Send + 'static,
    {
        let pid = preview_id.to_string();
        if pid.is_empty() {
            return;
        }
        // Alone: a cancel never waits for the polls.
        self.call_daemon(
            Lane::Alone,
            move |client| {
                // A preview that ended meanwhile needs no cancel; the status tells.
                if let Err(err) = (slots.cancel)(client, &pid) {
                    eprintln!("kestic: cancelling {label} failed: {err}");
                }
                poll(client, &pid)
            },
            move |app, status| {
                app.show_preview_status(slots, status);
            },
        );
    }

    fn execute_preview_action<E>(
        mut self: Pin<&mut Self>,
        slots: &'static PreviewSlots,
        call: impl FnOnce(&KesticClient) -> Result<String, E> + Send + 'static,
    ) -> i32
    where
        E: Clone + Into<KesticDbusError> + Send + 'static,
    {
        (slots.error)(self.as_mut(), QString::from(""));
        if let Some(set_kind) = slots.error_kind {
            set_kind(self.as_mut(), QString::default());
        }
        self.request_daemon_with_cancel(
            Lane::Alone,
            call,
            |_| false,
            move |mut app, res| match res {
                Ok(Ok(run_id)) => (true, run_id),
                Ok(Err(err)) => {
                    let msg = dbus_error_text(&err);
                    app.as_mut().preview_failed(slots, &msg);
                    (false, String::new())
                }
                Err(_) => {
                    let msg = daemon_unavailable_text();
                    app.as_mut().preview_failed(slots, &msg);
                    (false, String::new())
                }
            },
        )
    }

    pub(super) fn poll_delete_snapshots_preview(self: Pin<&mut Self>, preview_id: &QString) -> i32 {
        self.poll_preview(&DELETE_SNAPSHOTS, preview_id, delete_preview_status)
    }

    pub(super) fn delete_snapshots(
        mut self: Pin<&mut Self>,
        destination_id: &QString,
        snapshot_ids_json: &QString,
        preview_id: &QString,
    ) -> i32 {
        let Some(ids) = self
            .as_mut()
            .parse_preview_json::<Vec<String>>(&DELETE_SNAPSHOTS, snapshot_ids_json)
        else {
            return 0;
        };
        let dest_id = destination_id.to_string();
        let p_id = preview_id.to_string();
        self.execute_preview_action(&DELETE_SNAPSHOTS, move |client| {
            client.delete_snapshots(&dest_id, &ids, &p_id)
        })
    }

    pub(super) fn load_foreign_cleanup_inventory(
        self: Pin<&mut Self>,
        destination_id: &QString,
    ) -> i32 {
        let request_id = super::daemon_call::next_request_id();
        let dest_id = destination_id.to_string();
        let dest_id_for_signal = dest_id.clone();
        self.call_daemon(
            Lane::slow(&format!("foreign-inventory:{dest_id}")),
            move |client| client.get_foreign_cleanup_inventory(&dest_id),
            move |mut app, res| {
                if super::daemon_call::take_forgotten(request_id) {
                    return;
                }
                match res {
                    Ok(Ok(inv)) => {
                        let json = serde_json::to_string(&inv).unwrap_or_else(|_| "{}".to_string());
                        app.as_mut().foreign_cleanup_inventory_ready(
                            request_id,
                            QString::from(&dest_id_for_signal),
                            QString::from(&json),
                            QString::from(""),
                        );
                    }
                    Ok(Err(err)) => {
                        let msg = dbus_error_text(&err);
                        app.as_mut().foreign_cleanup_inventory_ready(
                            request_id,
                            QString::from(&dest_id_for_signal),
                            QString::from("{}"),
                            QString::from(&msg),
                        );
                    }
                    Err(_err) => {
                        let msg = daemon_unavailable_text();
                        app.as_mut().foreign_cleanup_inventory_ready(
                            request_id,
                            QString::from(&dest_id_for_signal),
                            QString::from("{}"),
                            QString::from(&msg),
                        );
                    }
                }
            },
        );
        request_id
    }

    pub(super) fn start_foreign_cleanup_preview(
        mut self: Pin<&mut Self>,
        destination_id: &QString,
        foreign_backup_ids_json: &QString,
        orphaned_meta_old_ids_json: &QString,
    ) -> i32 {
        let Some(foreign_ids) = self
            .as_mut()
            .parse_preview_json::<Vec<String>>(&FOREIGN_CLEANUP, foreign_backup_ids_json)
        else {
            return 0;
        };
        let Some(orphaned_ids) = self
            .as_mut()
            .parse_preview_json::<Vec<String>>(&FOREIGN_CLEANUP, orphaned_meta_old_ids_json)
        else {
            return 0;
        };
        let dest_id = destination_id.to_string();
        let lane = Lane::slow(&format!("foreign-preview:{dest_id}"));
        self.start_preview(&FOREIGN_CLEANUP, lane, move |client| {
            client.start_foreign_cleanup_preview(&dest_id, &foreign_ids, &orphaned_ids)
        })
    }

    pub(super) fn poll_foreign_cleanup_preview(self: Pin<&mut Self>, preview_id: &QString) -> i32 {
        self.poll_preview(&FOREIGN_CLEANUP, preview_id, |client, pid| {
            let status = client.get_foreign_cleanup_preview_status(pid)?;
            let result = status.result.as_ref().map(|r| {
                let (has_estimated_freed, estimated_freed_text) = match r.estimated_freed_bytes {
                    Some(bytes) => (true, format_bytes(bytes)),
                    None => (false, String::new()),
                };
                ForeignCleanupPreviewView {
                    selected_foreign_backups: r.selected_foreign_backups.clone(),
                    selected_orphaned_meta: r.selected_orphaned_meta.clone(),
                    total_snapshot_count: r.total_snapshot_count,
                    has_estimated_freed,
                    estimated_freed_text,
                    transparent_command: r.transparent_command.clone(),
                }
            });
            Ok(PreviewStatusDto {
                preview_id: status.preview_id,
                state: status.state,
                result,
                error_kind: status.error_kind,
                error_detail: status.error_detail,
            })
        })
    }

    pub(super) fn execute_foreign_cleanup(
        mut self: Pin<&mut Self>,
        destination_id: &QString,
        foreign_backup_ids_json: &QString,
        orphaned_meta_old_ids_json: &QString,
        preview_id: &QString,
    ) -> i32 {
        let Some(foreign_ids) = self
            .as_mut()
            .parse_preview_json::<Vec<String>>(&FOREIGN_CLEANUP, foreign_backup_ids_json)
        else {
            return 0;
        };
        let Some(orphaned_ids) = self
            .as_mut()
            .parse_preview_json::<Vec<String>>(&FOREIGN_CLEANUP, orphaned_meta_old_ids_json)
        else {
            return 0;
        };
        let dest_id = destination_id.to_string();
        let p_id = preview_id.to_string();
        self.execute_preview_action(&FOREIGN_CLEANUP, move |client| {
            client.execute_foreign_cleanup(&dest_id, &foreign_ids, &orphaned_ids, &p_id)
        })
    }

    /// Cancels the dry run; its status shows what happened.
    pub(super) fn cancel_backup_dry_run(self: Pin<&mut Self>, preview_id: &QString) {
        self.cancel_preview_and_poll(
            &DRY_RUN,
            preview_id,
            "the dry run",
            KesticClient::get_backup_dry_run_status,
        );
    }

    pub(super) fn start_retention_preview(
        mut self: Pin<&mut Self>,
        backup_id: &QString,
        retention_json: &QString,
    ) -> i32 {
        let Some(retention) = self
            .as_mut()
            .parse_preview_json::<RetentionPolicy>(&RETENTION, retention_json)
        else {
            return 0;
        };
        let backup_id = backup_id.to_string();
        let lane = Lane::slow(&format!("retention-preview:{backup_id}"));
        self.start_preview(&RETENTION, lane, move |client| {
            client.start_retention_preview(&backup_id, &retention)
        })
    }

    /// Status of the retention preview with its result as the page shows it (translated
    /// reasons, local times, summary).
    pub(super) fn poll_retention_preview(self: Pin<&mut Self>, preview_id: &QString) -> i32 {
        self.poll_preview(&RETENTION, preview_id, retention_status)
    }

    /// Cancels the retention preview; its status shows what happened.
    pub(super) fn cancel_retention_preview(self: Pin<&mut Self>, preview_id: &QString) {
        self.cancel_preview_and_poll(
            &RETENTION,
            preview_id,
            "the retention preview",
            retention_status,
        );
    }

    pub(super) fn preview_destination_maintenance(mut self: Pin<&mut Self>, dest_id: &QString) {
        let dest = dest_id.to_string();
        self.as_mut().set_maintenance_preview_loading(true);
        self.as_mut().set_last_action_error(QString::from(""));
        let seq = {
            let mut guard = shared_state().lock_unpoisoned();
            guard.maintenance_preview_seq = guard.maintenance_preview_seq.wrapping_add(1);
            guard.maintenance_preview = None;
            guard.maintenance_preview_seq
        };
        let asked = dest.clone();
        self.call_daemon(
            Lane::Alone,
            move |client| {
                client
                    .preview_destination_maintenance(&asked)
                    .map(|summary| json_or(&summary, "{}"))
                    .map_err(|err| dbus_error_text(&err))
            },
            move |_, result| {
                let outcome = result.unwrap_or_else(|_| Err(daemon_unavailable_text()));
                let mut guard = shared_state().lock_unpoisoned();
                if guard.maintenance_preview_seq == seq {
                    guard.maintenance_preview = Some((seq, dest, outcome));
                    wake_gui();
                }
            },
        );
    }

    /// What the daemon finds at `path` (`DetectedSourceDto`) as JSON in the request's result
    /// (empty after a failure).
    pub(super) fn detect_source(self: Pin<&mut Self>, path: &QString) -> i32 {
        let path = path.to_string().trim().to_string();
        self.ask_daemon(Lane::Alone, move |client| {
            client
                .detect_source(&path)
                .ok()
                .map(|src| json_or(&src, "{}"))
        })
    }

    /// Mount points strictly below `source_path` (`Vec<SourceMount>`) as JSON in the request's
    /// result (`"[]"` after a failure).
    pub(super) fn mounts_below_source(
        self: Pin<&mut Self>,
        source_path: &QString,
        one_file_system: bool,
    ) -> i32 {
        let path = source_path.to_string().trim().to_string();
        self.ask_daemon(Lane::Alone, move |client| {
            let mounts = client.mounts_below_source(&path, one_file_system).ok();
            Some(mounts.map_or_else(|| "[]".to_string(), |m| json_or(&m, "[]")))
        })
    }

    /// The backups whose sources overlap the candidate's, as a JSON list in the request's result
    /// (`[]` after a failure).
    pub(super) fn check_nested_sources(
        self: Pin<&mut Self>,
        candidate_id: &QString,
        candidate_path: &QString,
        destination_id: &QString,
    ) -> i32 {
        let candidate_id = candidate_id.to_string();
        let candidate_path = candidate_path.to_string().trim().to_string();
        let destination_id = destination_id.to_string().trim().to_string();
        self.ask_daemon(Lane::Alone, move |client| {
            let conflicts = client
                .check_nested_sources(&candidate_id, &candidate_path, &destination_id)
                .ok();
            Some(conflicts.map_or_else(|| "[]".to_string(), |c| json_or(&c, "[]")))
        })
    }
}

/// Status of the retention preview `pid` with its result as the page shows it (translated
/// reasons, local times, summary).
fn retention_status(
    client: &KesticClient,
    pid: &str,
) -> Result<PreviewStatusDto<RetentionPreviewView>, KesticDbusError> {
    let status = client.get_retention_preview_status(pid)?;
    Ok(PreviewStatusDto {
        preview_id: status.preview_id,
        state: status.state,
        result: status.result.as_ref().map(retention_preview_view),
        error_kind: status.error_kind,
        error_detail: status.error_detail,
    })
}

#[derive(Clone, Serialize)]
struct ForeignCleanupPreviewView {
    selected_foreign_backups: Vec<ForeignBackupGroup>,
    selected_orphaned_meta: Vec<OrphanedMetaGroup>,
    total_snapshot_count: usize,
    has_estimated_freed: bool,
    estimated_freed_text: String,
    transparent_command: String,
}

#[derive(Clone, Serialize)]
struct DeleteSnapshotViewRow {
    snapshot_id: String,
    short_id: String,
    time_display: String,
    backup_name: String,
}

#[derive(Clone, Serialize)]
struct DeleteBackupWarningView {
    backup_name: String,
    total_snapshots: usize,
}

#[derive(Clone, Serialize)]
struct DeleteSnapshotsPreviewView {
    snapshots: Vec<DeleteSnapshotViewRow>,
    estimated_freed_text: String,
    has_estimated_freed: bool,
    removes_all_for_backups: Vec<DeleteBackupWarningView>,
    transparent_command: String,
}

fn delete_preview_status(
    client: &KesticClient,
    pid: &str,
) -> Result<PreviewStatusDto<DeleteSnapshotsPreviewView>, KesticDbusError> {
    let status = client.get_delete_snapshots_preview_status(pid)?;
    let result = status.result.as_ref().map(|r| {
        let snapshots = r
            .snapshots
            .iter()
            .map(|s| DeleteSnapshotViewRow {
                snapshot_id: s.snapshot_id.clone(),
                short_id: s.short_id.clone(),
                time_display: OffsetDateTime::parse(&s.time, &Rfc3339)
                    .map_or_else(|_| s.time.clone(), format_datetime_display),
                backup_name: s.backup_name.clone(),
            })
            .collect();
        let removes_all_for_backups = r
            .removes_all_for_backups
            .iter()
            .map(|w| DeleteBackupWarningView {
                backup_name: w.backup_name.clone(),
                total_snapshots: w.total_snapshots,
            })
            .collect();
        let (has_estimated_freed, estimated_freed_text) = match r.estimated_freed_bytes {
            Some(bytes) => (true, format_bytes(bytes)),
            None => (false, String::new()),
        };
        DeleteSnapshotsPreviewView {
            snapshots,
            estimated_freed_text,
            has_estimated_freed,
            removes_all_for_backups,
            transparent_command: r.transparent_command.clone(),
        }
    });
    Ok(PreviewStatusDto {
        preview_id: status.preview_id,
        state: status.state,
        result,
        error_kind: status.error_kind,
        error_detail: status.error_detail,
    })
}

fn clamp_f64_to_u64(value: f64) -> u64 {
    let trunc = value.trunc();
    if trunc.is_nan() || trunc <= 0.0 {
        0
    } else if !trunc.is_finite() || trunc >= u64::MAX as f64 {
        u64::MAX
    } else {
        format!("{trunc:.0}").parse::<u64>().unwrap_or(u64::MAX)
    }
}

fn format_count_f64(count: f64) -> String {
    let rounded = count.round();
    let clamped = if rounded.is_nan() || rounded <= 0.0 {
        0
    } else if !rounded.is_finite() || rounded >= i64::MAX as f64 {
        i64::MAX
    } else {
        format!("{rounded:.0}").parse::<i64>().unwrap_or(i64::MAX)
    };
    format_count(clamped)
}

impl crate::gui_helpers::GuiHelpersRust {
    /// A size as the models show it, for the sizes QML gets as JS numbers.
    pub(crate) fn format_bytes(&self, bytes: f64) -> QString {
        QString::from(&format_bytes(clamp_f64_to_u64(bytes)))
    }

    /// A count with the digit grouping of the locale, for the counts QML gets as JS numbers.
    pub(crate) fn format_count(&self, count: f64) -> QString {
        QString::from(&format_count_f64(count))
    }

    pub(crate) fn cancel_delete_snapshots_preview(&self, preview_id: &QString) {
        qobject::KesticApp::cancel_preview_quietly(&DELETE_SNAPSHOTS, preview_id);
    }

    pub(crate) fn cancel_foreign_cleanup_preview(&self, preview_id: &QString) {
        qobject::KesticApp::cancel_preview_quietly(&FOREIGN_CLEANUP, preview_id);
    }

    pub(crate) fn is_run_finished(&self, run_id: &QString) -> bool {
        let id = run_id.to_string();
        let guard = shared_state().lock_unpoisoned();
        guard
            .state
            .as_ref()
            .and_then(|s| s.recent_runs.iter().find(|r| r.id().as_str() == id))
            .is_some_and(|r| {
                !matches!(
                    r.status(),
                    kestic_core::model::RunStatus::Pending | kestic_core::model::RunStatus::Running
                )
            })
    }

    pub(crate) fn retention_preset_json(&self, preset_name: &QString) -> QString {
        let policy = match preset_name.to_string().as_str() {
            "economical" => RetentionPolicy::economical(),
            "long" => RetentionPolicy::long(),
            _ => RetentionPolicy::standard(),
        };
        QString::from(&json_or(&policy, "{}"))
    }
}

#[cfg(test)]
mod tests {
    use super::{clamp_f64_to_u64, format_count_f64};
    use crate::backup::summary_texts::format_bytes;
    use crate::qt_bridge::ffi::format_count;

    const CHILD: &str = "KESTIC_TEST_PREVIEWS_CHILD";

    fn run_child(name: &str, lc_all: &str, lang: &str) {
        let exe = std::env::current_exe().expect("test binary");
        let output = std::process::Command::new(exe)
            .args(["--exact", name, "--nocapture", "--test-threads=1"])
            .env(CHILD, lc_all)
            .env("LC_ALL", lc_all)
            .env("LANG", "en_US.UTF-8")
            .env("LANGUAGE", lang)
            .output()
            .expect("child test");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "child with {lc_all}/{lang} failed: {stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn ac_632_format_count_groups_digits_by_locale() {
        let Some(locale) = std::env::var_os(CHILD) else {
            for (lc_all, lang) in [
                ("en_US.UTF-8", "en"),
                ("de_DE.UTF-8", "de"),
                ("de_CH.UTF-8", "de_CH"),
            ] {
                run_child(
                    "backend::previews::tests::ac_632_format_count_groups_digits_by_locale",
                    lc_all,
                    lang,
                );
            }
            return;
        };
        let locale = locale.to_string_lossy();
        assert_eq!(format_count_f64(0.0), "0", "(a) zero in {locale}");
        assert_eq!(
            format_count_f64(-5.0),
            "0",
            "(a) negative clamped in {locale}"
        );
        assert_eq!(
            format_count_f64(f64::NAN),
            "0",
            "(a) NaN clamped in {locale}"
        );
        assert_eq!(format_count_f64(42.0), "42", "(a) small number in {locale}");
        assert_eq!(clamp_f64_to_u64(0.0), 0);
        assert_eq!(clamp_f64_to_u64(-5.0), 0);
        assert_eq!(clamp_f64_to_u64(f64::NAN), 0);
        assert_eq!(clamp_f64_to_u64(f64::NEG_INFINITY), 0);
        assert_eq!(clamp_f64_to_u64(42.9), 42);
        assert_eq!(clamp_f64_to_u64(1e308), u64::MAX);
        assert_eq!(clamp_f64_to_u64(u64::MAX as f64), u64::MAX);

        let grouped = format_count_f64(1234.0);
        match locale.as_ref() {
            "en_US.UTF-8" => assert_eq!(grouped, "1,234", "(a) EN grouping"),
            "de_DE.UTF-8" => assert_eq!(grouped, "1.234", "(a) DE grouping"),
            "de_CH.UTF-8" => assert_eq!(grouped, "1'234", "(a) de_CH grouping"),
            other => panic!("unexpected locale {other}"),
        }
        assert_ne!(grouped, "1234", "(a) >=1000 must be grouped in {locale}");
        let expected_max_count = format_count(i64::MAX);
        let expected_max_bytes = format_bytes(u64::MAX);
        for huge_count in [
            9_223_372_036_854_775_808.0_f64,
            u64::MAX as f64,
            1e308_f64,
            f64::INFINITY,
        ] {
            assert_eq!(
                format_count_f64(huge_count),
                expected_max_count,
                "(a) large/infinite count {huge_count} must saturate to i64::MAX in {locale}"
            );
        }
        assert_eq!(
            clamp_f64_to_u64(9_223_372_036_854_775_808.0_f64),
            9_223_372_036_854_775_808,
            "(a) 2^63 fits in u64 without truncating"
        );
        for huge_bytes in [u64::MAX as f64, 1e308_f64, f64::INFINITY] {
            assert_eq!(
                format_bytes(clamp_f64_to_u64(huge_bytes)),
                expected_max_bytes,
                "(a) large/infinite bytes {huge_bytes} must saturate to u64::MAX in {locale}"
            );
        }
    }
}
