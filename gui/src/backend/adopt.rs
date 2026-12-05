// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The page «Take Backups Over» of [`super::qobject::KesticApp`]: the backups on a destination
//! that this computer has not set up, taking them over, and the run that does it.

use super::daemon_call::Lane;
use super::{dbus_error_text, qobject};
use crate::destination::adopt_view::{
    DaemonClock, adopt_rows, adoption_progress, confirm_text, orphaned_count, orphaned_text,
};
use crate::i18n::{daemon_unavailable_text, tr};
use crate::state_cache::shared_state;
use crate::time_texts::cached_daemon_now;
use cxx_qt_lib::QString;
use kestic_core::maintenance::current_local_hostname;
use kestic_core::sync::LockUnpoisoned;
use kestic_daemon::dbus_api::AdoptableBackupsDto;
use kestic_i18n::codes::ErrorKind;
use std::pin::Pin;

fn listing_error_text(dto: &AdoptableBackupsDto) -> String {
    match dto.error_kind {
        None => String::new(),
        Some(ErrorKind::Unknown) => dto.error_detail.clone().unwrap_or_default(),
        Some(kind) => tr(&kind.message(None, false)),
    }
}

impl qobject::KesticApp {
    /// The backups on destination `dest_id` that this computer has not set up, as
    /// `{"rows": [AdoptRow…], "orphanedText": "…", "errorText": "…"}` in the request's result.
    /// The orphaned line is left empty when the snapshots of the destination cannot be listed.
    /// The daemon state is fetched with the list, so the age of each snapshot is judged against
    /// the daemon's current time, not one that is days old.
    pub fn adoptable_backups_json(self: Pin<&mut Self>, dest_id: &QString) -> i32 {
        let dest_id = dest_id.to_string();
        self.request_daemon_with(
            Lane::slow(&format!("adoptable:{dest_id}")),
            move |client| {
                let adoptable = client.list_adoptable_backups(&dest_id);
                let orphaned = adoptable
                    .as_ref()
                    .ok()
                    .filter(|dto| dto.error_kind.is_none())
                    .and_then(|_| client.list_destination_snapshots(&dest_id).ok())
                    .filter(|dto| dto.error_kind.is_none())
                    .map_or(0, |dto| orphaned_count(&dto));
                (adoptable, orphaned)
            },
            |_| true,
            |_, listed| {
                let (rows, orphaned, error) = match listed {
                    Ok((Ok(dto), orphaned)) => {
                        let clock = DaemonClock(cached_daemon_now());
                        let rows = adopt_rows(&dto, &current_local_hostname(), &clock);
                        (rows, orphaned, listing_error_text(&dto))
                    }
                    Ok((Err(err), _)) => (Vec::new(), 0, dbus_error_text(&err)),
                    Err(_) => (Vec::new(), 0, daemon_unavailable_text()),
                };
                let ok = error.is_empty();
                let answer = serde_json::json!({
                    "rows": rows,
                    "orphanedText": orphaned_text(orphaned),
                    "errorText": error,
                });
                (ok, answer.to_string())
            },
        )
    }

    /// Takes the backups `ids_json` (a JSON list of backup IDs) on destination `dest_id` over;
    /// the request's result is the ID of the run that does it, or why it could not start.
    pub fn adopt_backups(self: Pin<&mut Self>, dest_id: &QString, ids_json: &QString) -> i32 {
        let dest_id = dest_id.to_string();
        let ids: Vec<String> = serde_json::from_str(&ids_json.to_string()).unwrap_or_default();
        self.request_daemon(
            Lane::slow(&format!("adopt:{dest_id}")),
            move |client| {
                let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
                client.adopt_backups(&dest_id, &ids)
            },
            |_, started| match started {
                Ok(Ok(run_id)) => (true, run_id),
                Ok(Err(err)) => (false, dbus_error_text(&err)),
                Err(_) => (false, daemon_unavailable_text()),
            },
        )
    }

    /// The question in the confirmation of «Take Over» for `snapshot_count` snapshots.
    pub fn adopt_confirm_text(&self, snapshot_count: i32) -> QString {
        QString::from(&confirm_text(u64::try_from(snapshot_count).unwrap_or(0)))
    }

    /// Where the adoption run `run_id` on destination `dest_id` stands, as an
    /// [`crate::destination::adopt_view::AdoptProgress`] in JSON; an empty `run_id` finds
    /// the adoption that runs on the destination, if any.
    pub fn adoption_progress_json(&self, dest_id: &QString, run_id: &QString) -> QString {
        let guard = shared_state().lock_unpoisoned();
        let runs = guard.state.as_ref().map_or(&[][..], |s| &s.recent_runs[..]);
        let progress = adoption_progress(runs, &dest_id.to_string(), &run_id.to_string());
        QString::from(&serde_json::to_string(&progress).unwrap_or_default())
    }
}
