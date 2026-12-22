// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The GUI's connection to the daemon: the session-bus connection, the client, starting the
//! daemon when it does not run, and fetching its state into the cache.

use crate::daemon_events;
use crate::i18n::i18n;
use crate::state_cache::{
    SharedGuiState, load_kit_hint_snoozes_once, load_kit_test_reminder_snoozes_once,
    mark_unreachable_in, prune_cached_kit_hint_snoozes, prune_cached_kit_test_reminder_snoozes,
    save_kit_hint_snoozes_now, save_kit_test_reminder_snoozes_now, shared_state,
};
use kestic_core::model::{Run, RunStatus};
use kestic_core::sync::LockUnpoisoned;
use kestic_daemon::dbus_api::{
    ActiveRunProgressDto, BackupSummaryDto, DaemonStateDto, KESTIC_BUS_NAME, KesticClient,
};
use std::collections::{HashMap, HashSet};
use std::env;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

/// The GUI's one session-bus connection: every daemon call and the signal listener use it.
static GUI_CONNECTION: Mutex<Option<zbus::Connection>> = Mutex::new(None);

/// The GUI's session-bus connection; opened on first use and kept for the whole session. A
/// failed attempt is not cached, so the next call tries again.
pub(crate) fn gui_connection() -> zbus::Result<zbus::Connection> {
    if let Some(conn) = GUI_CONNECTION.lock_unpoisoned().as_ref() {
        return Ok(conn.clone());
    }
    let conn = zbus::block_on(zbus::Connection::session())?;
    let mut slot = GUI_CONNECTION.lock_unpoisoned();
    Ok(slot.get_or_insert(conn).clone())
}

/// Forgets the GUI's connection after it was lost; the next call opens a new one.
pub(crate) fn drop_gui_connection() {
    *GUI_CONNECTION.lock_unpoisoned() = None;
}

/// A daemon client on the GUI's connection.
pub(crate) fn make_client() -> Result<KesticClient, String> {
    let conn = gui_connection().map_err(|e| e.to_string())?;
    let guard = shared_state().lock_unpoisoned();
    Ok(KesticClient::from_connection(
        conn,
        &guard.launch.bus_name,
        &guard.launch.object_path,
    ))
}

/// Starts the background threads that follow the daemon and has its state loaded in the
/// background. A daemon that is not running yet is started in the background too, so the window
/// shows at once.
pub(crate) fn initialize_and_sync() {
    daemon_events::start();
    let no_autostart = shared_state().lock_unpoisoned().launch.no_autostart_daemon;
    if no_autostart {
        // Nothing to start: fetch state (or report daemon missing) off the Qt thread.
        daemon_events::request_refresh();
        return;
    }
    let owned = make_client().is_ok_and(|c| c.is_bus_owned().unwrap_or(false));
    if owned {
        // The refresher fetches the first state; meanwhile the window shows that it loads.
        daemon_events::request_refresh();
    } else {
        daemon_events::start_daemon_in_background();
    }
}

fn mark_daemon_unreachable(error: String) {
    let mut guard = shared_state().lock_unpoisoned();
    mark_unreachable_in(&mut guard, error, true, true);
}

/// Ensures the daemon is running (spawning `kestic daemon` without `--autostart` when needed,
/// and waiting for it) and loads its state. It waits, so the Qt thread calls it only when the
/// daemon already runs.
pub(crate) fn ensure_daemon_and_refresh() {
    let launch = {
        let guard = shared_state().lock_unpoisoned();
        guard.launch.clone()
    };

    let client = match make_client() {
        Ok(c) => c,
        Err(err) => {
            mark_daemon_unreachable(err);
            return;
        }
    };

    let mut owned = client.is_bus_owned().unwrap_or(false);
    if !owned && !launch.no_autostart_daemon {
        let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("kestic"));
        let mut cmd = Command::new(&exe);
        cmd.arg("daemon");
        if launch.bus_name != KESTIC_BUS_NAME {
            cmd.arg("--bus-name").arg(&launch.bus_name);
        }
        // stderr is inherited so the daemon's lifecycle messages reach the session journal.
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());

        match cmd.spawn() {
            Ok(mut child) => owned = wait_for_daemon(&client, &mut child),
            Err(err) => {
                mark_daemon_unreachable(err.to_string());
                return;
            }
        }
    }

    if !owned {
        mark_daemon_unreachable(i18n("The background service did not start.").to_string());
        return;
    }

    refresh_state_now();
}

/// Longest wait for a started daemon to take its bus name; a slow disk or a busy machine may
/// need seconds.
const DAEMON_START_LIMIT: Duration = Duration::from_secs(60);

/// Waits until the started daemon owns its bus name (`true`), or until it exited or the limit
/// passed (`false`). A daemon that ended because another one took the name in the meantime
/// counts as started.
fn wait_for_daemon(client: &KesticClient, child: &mut std::process::Child) -> bool {
    let deadline = Instant::now() + DAEMON_START_LIMIT;
    loop {
        if client.is_bus_owned().unwrap_or(false) {
            return true;
        }
        if matches!(child.try_wait(), Ok(Some(_))) {
            return client.is_bus_owned().unwrap_or(false);
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Drops the progress of runs that ended. Still active are the run of each backup and every run
/// the state lists as running: a restore or a maintenance also runs beside a backup, and only
/// one run is the overall progress. That one is added when its progress has not arrived yet.
fn retain_active_progress(
    progress: &mut HashMap<String, ActiveRunProgressDto>,
    backups: &[BackupSummaryDto],
    recent_runs: &[Run],
    overall: Option<&ActiveRunProgressDto>,
) {
    let active_ids: HashSet<&str> = backups
        .iter()
        .filter_map(|b| b.active_run.as_ref())
        .chain(
            recent_runs
                .iter()
                .filter(|r| r.status() == RunStatus::Running),
        )
        .map(|r| r.id().as_str())
        .collect();
    progress.retain(|id, _| active_ids.contains(id.as_str()));
    if let Some(p) = overall {
        progress
            .entry(p.run_id.clone())
            .or_insert_with(|| p.clone());
    }
}

fn apply_fetched_state_to(
    guard: &mut SharedGuiState,
    state: DaemonStateDto,
    epoch_before: u64,
    fetch_seq: u64,
) -> Option<(bool, bool, bool, bool)> {
    if guard.reachability_epoch != epoch_before || fetch_seq <= guard.last_applied_fetch_seq {
        if !guard.daemon_reachable && guard.first_fetch_pending {
            guard.first_fetch_pending = false;
            guard.state_fetched = true;
        }
        return None;
    }
    let was_reachable = guard.daemon_reachable;
    guard.last_applied_fetch_seq = fetch_seq;
    guard.daemon_reachable = true;
    guard.daemon_error = None;
    retain_active_progress(
        &mut guard.active_progress,
        &state.backups,
        &state.recent_runs,
        state.overall.active_run_progress.as_ref(),
    );
    let is_unblocked = state.blocking.is_none();
    guard.state = Some(state);
    if is_unblocked {
        guard.last_state_at = Some(crate::time_texts::current_now());
    }
    let snoozes_changed = prune_cached_kit_hint_snoozes(guard);
    let reminder_snoozes_changed = prune_cached_kit_test_reminder_snoozes(guard);
    guard.first_fetch_pending = false;
    guard.state_fetched = true;
    Some((
        !was_reachable,
        guard.listening,
        snoozes_changed,
        reminder_snoozes_changed,
    ))
}

fn apply_fetch_error_to(
    guard: &mut SharedGuiState,
    error: String,
    epoch_before: u64,
    fetch_seq: u64,
) -> bool {
    if guard.reachability_epoch != epoch_before || fetch_seq <= guard.last_applied_fetch_seq {
        if !guard.daemon_reachable && guard.first_fetch_pending {
            guard.first_fetch_pending = false;
            guard.state_fetched = true;
        }
        return false;
    }
    guard.last_applied_fetch_seq = fetch_seq;
    mark_unreachable_in(guard, error, true, false);
    true
}

pub(crate) fn refresh_state_now() {
    daemon_events::start();
    let (epoch_before, fetch_seq) = {
        let mut guard = shared_state().lock_unpoisoned();
        guard.next_fetch_seq = guard.next_fetch_seq.wrapping_add(1);
        (guard.reachability_epoch, guard.next_fetch_seq)
    };
    let client = match make_client() {
        Ok(c) => c,
        Err(err) => {
            let applied = {
                let mut guard = shared_state().lock_unpoisoned();
                apply_fetch_error_to(&mut guard, err, epoch_before, fetch_seq)
            };
            if applied {
                daemon_events::retry_while_unreachable();
            }
            return;
        }
    };

    match client.get_state() {
        Ok(state) => {
            load_kit_hint_snoozes_once();
            load_kit_test_reminder_snoozes_once();
            let applied = {
                let mut guard = shared_state().lock_unpoisoned();
                apply_fetched_state_to(&mut guard, state, epoch_before, fetch_seq)
            };
            let Some((became_reachable, listening, snoozes_changed, reminder_snoozes_changed)) =
                applied
            else {
                return;
            };
            if snoozes_changed {
                save_kit_hint_snoozes_now();
            }
            if reminder_snoozes_changed {
                save_kit_test_reminder_snoozes_now();
            }
            // A daemon that (re)appeared learns that this GUI is open; before the listener
            // receives signals, the listener registers the GUI itself.
            if became_reachable && listening {
                let _ = client.register_gui();
            }
        }
        Err(err) => {
            let applied = {
                let mut guard = shared_state().lock_unpoisoned();
                apply_fetch_error_to(&mut guard, err.to_string(), epoch_before, fetch_seq)
            };
            if applied {
                daemon_events::retry_while_unreachable();
            }
        }
    }
}

#[cfg(test)]
mod tests;
