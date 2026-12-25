// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The GUI's cache of the daemon state and the launch options, shared between the Qt thread
//! and the background threads.

use kestic_core::backup::default_state_dir;
use kestic_core::keys::recovery_kit::{
    KitHint, KitHintSnoozes, KitTestReminderInput, KitTestReminderSnoozes,
    is_kit_test_reminder_due, load_kit_hint_snoozes, load_kit_test_reminder_snoozes,
    prune_kit_hint_snoozes, prune_kit_test_reminder_snoozes, save_kit_hint_snoozes,
    save_kit_test_reminder_snoozes,
};
use kestic_core::model::{BackupId, DestinationKind};
use kestic_core::secrets::SecretValue;
use kestic_core::sync::LockUnpoisoned;
use kestic_daemon::dbus_api::{
    ActiveRunProgressDto, BackupSummaryDto, DaemonStateDto, KESTIC_BUS_NAME, KESTIC_OBJECT_PATH,
    RunDetailDto,
};
use kestic_i18n::codes::BlockedReason;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// An ordered window visibility request from a daemon signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowRequest {
    Show,
    Toggle,
}

/// A detail the window opens for a click on a button of a notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DetailRequest {
    /// The run detail; `fix` also runs the run's recovery action.
    Run {
        run_id: String,
        fix: bool,
    },
    Backup(String),
}

/// Runtime options passed from `main.rs` CLI parsing.
#[derive(Debug, Clone)]
pub(crate) struct GuiLaunchConfig {
    pub(crate) bus_name: String,
    pub(crate) object_path: String,
    pub(crate) no_autostart_daemon: bool,
    pub(crate) show_quit_dialog_on_start: bool,
    pub(crate) show_about_on_start: bool,
    /// Open the window on the tab «Restore» (`--show-restore`, tray «Restore Files…»).
    pub(crate) show_restore_on_start: bool,
    /// Open this detail (`--show-run <id> [--fix]`, `--show-backup <id>`).
    pub(crate) show_detail_on_start: Option<DetailRequest>,
    /// Read the window size of the last start and keep the current one
    /// (`$XDG_STATE_HOME/kestic/window.toml`).
    pub(crate) remember_window_geometry: bool,
}

impl Default for GuiLaunchConfig {
    fn default() -> Self {
        Self {
            bus_name: KESTIC_BUS_NAME.to_string(),
            object_path: KESTIC_OBJECT_PATH.to_string(),
            no_autostart_daemon: false,
            show_quit_dialog_on_start: false,
            show_about_on_start: false,
            show_restore_on_start: false,
            show_detail_on_start: None,
            remember_window_geometry: true,
        }
    }
}

pub(crate) struct SharedGuiState {
    pub(crate) launch: GuiLaunchConfig,
    pub(crate) daemon_reachable: bool,
    pub(crate) daemon_error: Option<String>,
    pub(crate) state: Option<DaemonStateDto>,
    /// When the GUI last received a valid `DaemonStateDto`.
    pub(crate) last_state_at: Option<time::OffsetDateTime>,
    pub(crate) active_progress: HashMap<String, ActiveRunProgressDto>,
    pub(crate) run_detail: Option<RunDetailDto>,
    /// The cached state or the reachability changed: show it in the window.
    pub(crate) state_fetched: bool,
    pub(crate) progress_dirty: bool,
    /// The GUI started the daemon and waits for it to take its bus name.
    pub(crate) daemon_starting: bool,
    /// The first state of the daemon is still on its way.
    pub(crate) first_fetch_pending: bool,
    /// The quit dialog opened before the first state arrived; that state names the running
    /// backup.
    pub(crate) quit_dialog_waits_for_state: bool,
    pub(crate) pending_blocked: Option<(String, BlockedReason)>,
    /// A blocked manual run whose message waits for the state fetched after it, so the message
    /// names the backup and its unmet conditions as they are now.
    pub(crate) blocked_after_refresh: Option<(String, BlockedReason)>,
    pub(crate) pending_window_requests: Vec<WindowRequest>,
    pub(crate) pending_show_about: bool,
    pub(crate) pending_show_restore: bool,
    pub(crate) pending_show_detail: Option<DetailRequest>,
    pub(crate) pending_quit: Option<(bool, String)>,
    pub(crate) maintenance_preview_seq: u64,
    pub(crate) maintenance_preview: Option<(u64, String, Result<String, String>)>,
    /// Incremented whenever the daemon becomes unreachable so an in-flight `GetState` reply
    /// cannot overwrite `daemon_reachable` back to `true`.
    pub(crate) reachability_epoch: u64,
    /// Monotonic sequence number for `GetState` requests so an older reply or error cannot
    /// overwrite a newer applied state in the same epoch.
    pub(crate) next_fetch_seq: u64,
    pub(crate) last_applied_fetch_seq: u64,
    /// The signal listener receives the daemon's signals (and has registered the GUI).
    pub(crate) listening: bool,
    /// When the overview hint of a destination without a recovery kit was put off; `None`
    /// until the kept file was read off the Qt thread.
    pub(crate) kit_hint_snoozes: Option<KitHintSnoozes>,
    /// When the periodic recovery kit test reminder was put off, keyed per destination with its
    /// active recovery key ID; `None` until read off the Qt thread.
    pub(crate) kit_test_reminder_snoozes: Option<KitTestReminderSnoozes>,
    /// The one user action that last failed because the password store is locked, resent once
    /// when unlocking succeeds.
    pub(crate) blocked_action: Option<BlockedAction>,
}

/// One user action that failed with `secret_store_locked` and can run again once after
/// `UnlockSecretStore` succeeds.
pub(crate) enum BlockedAction {
    StartBackup {
        backup_id: String,
        override_conditions: bool,
    },
    StartAllBackups,
    TestDestination {
        fields_json: String,
        mode: String,
        repo_pw: SecretValue,
        backend_secrets_json: SecretValue,
    },
    ActivateKit {
        dest_id: String,
        passphrase: SecretValue,
        replaces_key_id: String,
    },
    RemoveKey {
        dest_id: String,
        key_id: String,
    },
}

impl SharedGuiState {
    fn new(launch: GuiLaunchConfig) -> Self {
        Self {
            launch,
            daemon_reachable: false,
            daemon_error: None,
            state: None,
            last_state_at: None,
            active_progress: HashMap::new(),
            run_detail: None,
            state_fetched: false,
            progress_dirty: false,
            daemon_starting: false,
            first_fetch_pending: true,
            quit_dialog_waits_for_state: false,
            pending_blocked: None,
            blocked_after_refresh: None,
            pending_window_requests: Vec::new(),
            pending_show_about: false,
            pending_show_restore: false,
            pending_show_detail: None,
            pending_quit: None,
            maintenance_preview_seq: 0,
            maintenance_preview: None,
            reachability_epoch: 0,
            next_fetch_seq: 0,
            last_applied_fetch_seq: 0,
            listening: false,
            kit_hint_snoozes: None,
            kit_test_reminder_snoozes: None,
            blocked_action: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn new_for_test() -> Self {
        Self::new(GuiLaunchConfig::default())
    }
}

/// Marks the daemon unreachable in `guard` and optionally advances `reachability_epoch`
/// (used when `NameOwnerChanged` / bus loss invalidates all in-flight `GetState` calls).
pub(crate) fn mark_unreachable_in(
    guard: &mut SharedGuiState,
    error: String,
    clear_first_fetch: bool,
    bump_epoch: bool,
) {
    if bump_epoch {
        guard.reachability_epoch = guard.reachability_epoch.wrapping_add(1);
    }
    guard.daemon_reachable = false;
    guard.daemon_error = Some(error);
    if clear_first_fetch {
        guard.first_fetch_pending = false;
    }
    guard.state_fetched = true;
}

static SHARED_STATE: OnceLock<Arc<Mutex<SharedGuiState>>> = OnceLock::new();

static LAUNCH_CONFIG: OnceLock<Mutex<GuiLaunchConfig>> = OnceLock::new();

pub(crate) fn set_launch_config(config: GuiLaunchConfig) {
    let lock = LAUNCH_CONFIG.get_or_init(|| Mutex::new(GuiLaunchConfig::default()));
    if let Ok(mut guard) = lock.lock() {
        *guard = config.clone();
    }
    if let Some(shared) = SHARED_STATE.get()
        && let Ok(mut guard) = shared.lock()
    {
        guard.launch = config;
    }
}

pub(crate) fn shared_state() -> &'static Arc<Mutex<SharedGuiState>> {
    SHARED_STATE.get_or_init(|| {
        let initial = LAUNCH_CONFIG
            .get()
            .and_then(|l| l.lock().ok().map(|g| g.clone()))
            .unwrap_or_default();
        Arc::new(Mutex::new(SharedGuiState::new(initial)))
    })
}

/// Kind of the cached destination `dest_id`, if the daemon state knows it.
pub(crate) fn cached_destination_kind(dest_id: &str) -> Option<DestinationKind> {
    let guard = shared_state().lock_unpoisoned();
    guard.state.as_ref().and_then(|s| {
        s.destinations
            .iter()
            .find(|d| d.destination.id.as_str() == dest_id.trim())
            .map(|d| d.destination.kind.clone())
    })
}

pub(crate) fn lookup_backup_summary<'a>(
    state: &'a DaemonStateDto,
    backup_id: &str,
) -> Option<&'a BackupSummaryDto> {
    BackupId::parse(backup_id)
        .ok()
        .and_then(|id| state.backups.iter().find(|b| b.backup.id == id))
}

/// One write of the «Later» file at a time; each takes the newest entries.
static KIT_HINT_FILE: Mutex<()> = Mutex::new(());

/// The destinations of `state` that have no recovery kit (an overview hint each).
fn destinations_without_kit(state: &DaemonStateDto) -> Vec<&str> {
    state
        .destinations
        .iter()
        .filter(|d| d.kit_hint(state.secret_store_status.locked) != KitHint::HasKit)
        .map(|d| d.destination.id.as_str())
        .collect()
}

/// Reads the kept «Later» entries of the kit hint once; call off the Qt thread, before the
/// first state is stored.
pub(crate) fn load_kit_hint_snoozes_once() {
    if shared_state().lock_unpoisoned().kit_hint_snoozes.is_some() {
        return;
    }
    let loaded = default_state_dir()
        .map_or_else(|_| KitHintSnoozes::new(), |dir| load_kit_hint_snoozes(&dir));
    shared_state()
        .lock_unpoisoned()
        .kit_hint_snoozes
        .get_or_insert(loaded);
}

/// Drops «Later» of destinations that have a kit or are gone in `guard`'s state; true when the
/// file needs writing ([`save_kit_hint_snoozes_now`]).
pub(crate) fn prune_cached_kit_hint_snoozes(guard: &mut SharedGuiState) -> bool {
    let Some(state) = guard.state.as_ref() else {
        return false;
    };
    let without_kit = destinations_without_kit(state);
    let snoozes = guard
        .kit_hint_snoozes
        .get_or_insert_with(KitHintSnoozes::new);
    prune_kit_hint_snoozes(snoozes, &without_kit)
}

/// Writes the cached «Later» entries to the state directory. Blocks on the file: call off the
/// Qt thread.
pub(crate) fn save_kit_hint_snoozes_now() {
    let _writing = KIT_HINT_FILE.lock_unpoisoned();
    let Some(snoozes) = shared_state().lock_unpoisoned().kit_hint_snoozes.clone() else {
        return;
    };
    let saved = default_state_dir()
        .map_err(std::io::Error::other)
        .and_then(|dir| save_kit_hint_snoozes(&dir, &snoozes));
    if let Err(err) = saved {
        eprintln!("kestic: cannot keep «Later» of the kit hint: {err}");
    }
}

/// One write of the recovery kit test reminder snooze file at a time.
static KIT_TEST_REMINDER_FILE: Mutex<()> = Mutex::new(());

/// Whether the periodic recovery kit test reminder is due for `summary` under `state` at `now`.
pub(crate) fn is_summary_kit_test_reminder_due(
    state: &DaemonStateDto,
    summary: &kestic_daemon::dbus_api::DestinationSummaryDto,
    now: time::OffsetDateTime,
) -> bool {
    let last_tested_at = summary
        .recovery_kit_last_tested_at_unix
        .and_then(|ts| time::OffsetDateTime::from_unix_timestamp(ts).ok());
    let kit_created = summary
        .destination
        .active_recovery_kit()
        .and_then(|a| a.created.as_deref());
    is_kit_test_reminder_due(
        &KitTestReminderInput {
            interval_months: state.config.recovery_kit_reminder_months,
            has_active_kit: summary.destination.has_recovery_kit(),
            read_only: summary.destination.read_only,
            kit_created,
            last_tested_at,
        },
        now,
    )
}

/// Reads the kept «Later» entries of the recovery kit test reminder once off the Qt thread.
pub(crate) fn load_kit_test_reminder_snoozes_once() {
    if shared_state()
        .lock_unpoisoned()
        .kit_test_reminder_snoozes
        .is_some()
    {
        return;
    }
    let loaded = default_state_dir().map_or_else(
        |_| KitTestReminderSnoozes::new(),
        |dir| load_kit_test_reminder_snoozes(&dir),
    );
    shared_state()
        .lock_unpoisoned()
        .kit_test_reminder_snoozes
        .get_or_insert(loaded);
}

/// Drops snooze entries whose `(dest_id, key_id)` is no longer due in `guard`'s state.
/// Returns `true` when the file needs writing.
pub(crate) fn prune_cached_kit_test_reminder_snoozes(guard: &mut SharedGuiState) -> bool {
    let Some(state) = guard.state.as_ref() else {
        return false;
    };
    let now = crate::time_texts::daemon_now(state);
    let due_keys: Vec<(&str, &str)> = state
        .destinations
        .iter()
        .filter(|d| is_summary_kit_test_reminder_due(state, d, now))
        .filter_map(|d| Some((d.destination.id.as_str(), d.destination.recovery_kit_key()?)))
        .collect();
    let snoozes = guard
        .kit_test_reminder_snoozes
        .get_or_insert_with(KitTestReminderSnoozes::new);
    prune_kit_test_reminder_snoozes(snoozes, &due_keys)
}

/// Writes cached recovery kit test reminder snoozes to the state directory off the Qt thread.
pub(crate) fn save_kit_test_reminder_snoozes_now() {
    let _writing = KIT_TEST_REMINDER_FILE.lock_unpoisoned();
    let Some(snoozes) = shared_state()
        .lock_unpoisoned()
        .kit_test_reminder_snoozes
        .clone()
    else {
        return;
    };
    let saved = default_state_dir()
        .map_err(std::io::Error::other)
        .and_then(|dir| save_kit_test_reminder_snoozes(&dir, &snoozes));
    if let Err(err) = saved {
        eprintln!("kestic: cannot keep «Later» of the kit test reminder: {err}");
    }
}
