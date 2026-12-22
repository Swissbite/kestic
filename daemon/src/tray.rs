// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! StatusNotifierItem tray integration via `ksni 0.3.7`
//! (see `docs/spec/ui/tray-und-benachrichtigungen.md`).

use crate::dbus_api::{ActiveRunProgressDto, OverallStatusKind, RunKindCode};
use crate::i18n::{i18n, tr};
use kestic_core::keys::recovery_kit::{KitBlock, KitHint};
use kestic_core::schedule::scheduler::PauseDuration;
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::messages::{Label, active_run_message, all_backed_up_message};
use ksni::blocking::TrayMethods;
use ksni::menu::{MenuItem, StandardItem, SubMenu};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;

/// Status line of the active run: «‹Backup›: backing up · n%» for backups, maintenance
/// wording («Maintaining ‹Destination›») for destination maintenance (no backup id).
fn active_run_line(active: &ActiveRunProgressDto) -> String {
    tr(&active_run_message(&active.info()))
}

/// Mapped StatusNotifierItem visibility state per `docs/spec/ui/tray-und-benachrichtigungen.md`
/// (serialised as `"Passive"` | `"Active"` | `"NeedsAttention"` in `OverallStatusDto`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TrayStatus {
    Passive,
    Active,
    NeedsAttention,
}

impl From<TrayStatus> for ksni::Status {
    fn from(value: TrayStatus) -> Self {
        match value {
            TrayStatus::Passive => ksni::Status::Passive,
            TrayStatus::Active => ksni::Status::Active,
            TrayStatus::NeedsAttention => ksni::Status::NeedsAttention,
        }
    }
}

/// Action triggered by clicking the tray icon, a tray menu item or a notification button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TrayAction {
    StartBackup(String),
    /// Opens the run detail of a run; with `fix` the run detail carries out the action that
    /// fixes the run's error.
    OpenRun {
        run_id: String,
        fix: bool,
    },
    /// Opens the backup detail of a backup.
    OpenBackup(String),
    StartAllBackups,
    CancelRun(String),
    PauseGlobal(PauseDuration),
    ResumeGlobal,
    OpenWindow,
    ToggleWindow,
    /// Opens the main window on the tab «Restore».
    OpenRestore,
    /// Opens the mounted folder of an active FUSE mount.
    OpenMountedFolder(String),
    /// Unmounts an active FUSE mount by destination ID.
    UnmountDestination(String),
    /// Safely unmounts and powers off / ejects a removable destination by destination ID.
    EjectDestination(String),
    OpenAbout,
    RequestQuit,
}

/// Per-backup menu entry rendered inside `"Back Up Now"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayBackupItem {
    pub backup_id: String,
    pub label: String,
    pub(crate) enabled: bool,
}

/// Active FUSE mount entry shown in the tray menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayMountItem {
    pub destination_id: String,
    pub destination_name: String,
    pub open_path: String,
}

/// Computes `(TrayStatus, overlay_icon_name)` strictly following `docs/spec/ui/tray-und-benachrichtigungen.md`:
/// - Blocking state or Error -> `NeedsAttention` + `"state-error"`
/// - Overdue -> `NeedsAttention` + `"alarm-symbolic"`
/// - Warning -> `Active` + `"state-warning"`
/// - Running (Backup/Restore/Maintenance) -> `Active` + `"state-sync"`
/// - Paused -> `Active` + `"state-pause"`
/// - Waiting / Interrupted / Cancelled / NeverRun / ManualOnly / Ok -> `Passive` + `""`
///   unless `running` or `paused` forces at least `Active`.
pub(crate) fn compute_tray_presentation(
    worst_kind: OverallStatusKind,
    has_running_run: bool,
    is_paused: bool,
) -> (TrayStatus, &'static str) {
    match worst_kind {
        OverallStatusKind::Blocked | OverallStatusKind::Error => {
            (TrayStatus::NeedsAttention, "state-error")
        }
        OverallStatusKind::Overdue => (TrayStatus::NeedsAttention, "alarm-symbolic"),
        OverallStatusKind::Warning => (TrayStatus::Active, "state-warning"),
        OverallStatusKind::Running => (TrayStatus::Active, "state-sync"),
        OverallStatusKind::Paused => (TrayStatus::Active, "state-pause"),
        OverallStatusKind::Pending
        | OverallStatusKind::Interrupted
        | OverallStatusKind::Cancelled
        | OverallStatusKind::NeverRun
        | OverallStatusKind::ManualOnly
        | OverallStatusKind::Ok => {
            if has_running_run {
                (TrayStatus::Active, "state-sync")
            } else if is_paused {
                (TrayStatus::Active, "state-pause")
            } else {
                (TrayStatus::Passive, "")
            }
        }
    }
}

/// Why «Create Recovery Kit…» is disabled, as the overview names it too.
fn kit_block_text(block: KitBlock) -> String {
    tr(&block.message())
}

/// Snapshot of tray metadata and menu state presented via `org.kde.StatusNotifierItem`.
#[derive(Debug, Clone)]
pub struct KesticTrayState {
    pub status: TrayStatus,
    pub icon_name: String,
    pub icon_theme_path: String,
    pub overlay_icon_name: String,
    pub tooltip_title: String,
    pub tooltip_description: String,
    pub status_line: String,
    pub running_run: Option<ActiveRunProgressDto>,
    pub paused_line: Option<String>,
    pub next_backup_line: Option<String>,
    pub global_paused: bool,
    pub backups: Vec<TrayBackupItem>,
    pub active_mounts: Vec<TrayMountItem>,
    pub blocking_active: bool,
    /// «Create Recovery Kit…» over all destinations (see [`combined_kit_hint`]).
    pub recovery_kit: KitHint,
}

impl Default for KesticTrayState {
    fn default() -> Self {
        Self {
            status: TrayStatus::Passive,
            icon_name: "kestic-symbolic".to_string(),
            icon_theme_path: String::new(),
            overlay_icon_name: String::new(),
            tooltip_title: "Kestic".to_string(),
            tooltip_description: tr(&all_backed_up_message()),
            status_line: tr(&all_backed_up_message()),
            running_run: None,
            paused_line: None,
            next_backup_line: None,
            global_paused: false,
            backups: Vec::new(),
            active_mounts: Vec::new(),
            blocking_active: false,
            recovery_kit: KitHint::HasKit,
        }
    }
}

type AboutToShowHook = Arc<dyn Fn() -> Option<KesticTrayState> + Send + Sync>;

struct KesticTray {
    state: KesticTrayState,
    action_tx: Option<mpsc::Sender<TrayAction>>,
    quit_tx: Option<mpsc::Sender<()>>,
    about_to_show: Option<AboutToShowHook>,
}

impl KesticTray {
    fn emit(&self, action: TrayAction) {
        if let Some(tx) = &self.action_tx {
            let _ = tx.send(action);
        } else if matches!(action, TrayAction::RequestQuit)
            && let Some(tx) = &self.quit_tx
        {
            let _ = tx.send(());
        }
    }

    fn build_status_header_items(&self) -> Vec<MenuItem<Self>> {
        let mut items: Vec<MenuItem<Self>> = vec![
            StandardItem {
                label: self.state.status_line.clone(),
                enabled: false,
                ..Default::default()
            }
            .into(),
        ];

        // With a single run the headline already is the run line: show it only once.
        if let Some(active) = &self.state.running_run
            && let label = active_run_line(active)
            && label != self.state.status_line
        {
            items.push(
                StandardItem {
                    label,
                    icon_name: "state-sync".to_string(),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
        }

        if let Some(paused_line) = &self.state.paused_line {
            items.push(
                StandardItem {
                    label: paused_line.clone(),
                    icon_name: "state-pause".to_string(),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
        }

        if let Some(next_line) = &self.state.next_backup_line {
            items.push(
                StandardItem {
                    label: next_line.clone(),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
        }

        items
    }

    fn build_backup_now_submenu(&self) -> MenuItem<Self> {
        // "Back Up Now" submenu
        let mut backup_submenu: Vec<MenuItem<Self>> = Vec::new();
        let any_enabled =
            !self.state.blocking_active && self.state.backups.iter().any(|b| b.enabled);
        backup_submenu.push(
            StandardItem {
                label: tr(&Label::AllBackups.message()),
                icon_name: "media-playback-start".to_string(),
                enabled: any_enabled,
                activate: Box::new(|this: &mut Self| {
                    this.emit(TrayAction::StartAllBackups);
                }),
                ..Default::default()
            }
            .into(),
        );
        if !self.state.backups.is_empty() {
            backup_submenu.push(MenuItem::Separator);
            for entry in &self.state.backups {
                let id = entry.backup_id.clone();
                backup_submenu.push(
                    StandardItem {
                        label: entry.label.clone(),
                        enabled: !self.state.blocking_active && entry.enabled,
                        activate: Box::new(move |this: &mut Self| {
                            this.emit(TrayAction::StartBackup(id.clone()));
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
            }
        }

        SubMenu {
            label: tr(&Label::BackUpNow.message()),
            icon_name: "media-playback-start".to_string(),
            enabled: !self.state.blocking_active && !self.state.backups.is_empty(),
            submenu: backup_submenu,
            ..Default::default()
        }
        .into()
    }

    fn build_schedule_pause_item(&self) -> MenuItem<Self> {
        // Pause / Resume Schedules
        if self.state.global_paused {
            StandardItem {
                label: tr(&Label::ResumeSchedules.message()),
                icon_name: "media-playback-start".to_string(),
                activate: Box::new(|this: &mut Self| {
                    this.emit(TrayAction::ResumeGlobal);
                }),
                ..Default::default()
            }
            .into()
        } else {
            SubMenu {
                label: tr(&Label::PauseSchedules.message()),
                icon_name: "media-playback-pause".to_string(),
                submenu: vec![
                    StandardItem {
                        label: tr(&Label::PauseOneHour.message()),
                        activate: Box::new(|this: &mut Self| {
                            this.emit(TrayAction::PauseGlobal(PauseDuration::Hours { hours: 1 }));
                        }),
                        ..Default::default()
                    }
                    .into(),
                    StandardItem {
                        label: tr(&Label::PauseThreeHours.message()),
                        activate: Box::new(|this: &mut Self| {
                            this.emit(TrayAction::PauseGlobal(PauseDuration::Hours { hours: 3 }));
                        }),
                        ..Default::default()
                    }
                    .into(),
                    StandardItem {
                        label: tr(&Label::PauseUntilTomorrow.message()),
                        activate: Box::new(|this: &mut Self| {
                            this.emit(TrayAction::PauseGlobal(PauseDuration::UntilTomorrow));
                        }),
                        ..Default::default()
                    }
                    .into(),
                    StandardItem {
                        label: tr(&Label::PauseUntilResume.message()),
                        activate: Box::new(|this: &mut Self| {
                            this.emit(TrayAction::PauseGlobal(PauseDuration::Indefinite));
                        }),
                        ..Default::default()
                    }
                    .into(),
                ],
                ..Default::default()
            }
            .into()
        }
    }

    /// Version and build commit of the daemon; opens «About Kestic» in the GUI.
    fn build_info_item() -> MenuItem<Self> {
        StandardItem {
            label: crate::build_id().product_line(),
            activate: Box::new(|this: &mut Self| {
                this.emit(TrayAction::OpenAbout);
            }),
            ..Default::default()
        }
        .into()
    }

    fn build_cancel_item(&self) -> MenuItem<Self> {
        // A restore is cancelled in the window; the entry names backups only. The active run
        // is a backup whenever one runs beside a restore.
        let running_id = self
            .state
            .running_run
            .as_ref()
            .filter(|r| r.kind != RunKindCode::Restore)
            .map(|r| r.run_id.clone());
        StandardItem {
            label: i18n("Cancel Running Backup").into(),
            icon_name: "process-stop".to_string(),
            enabled: running_id.is_some(),
            activate: Box::new(move |this: &mut Self| {
                if let Some(ref run_id) = running_id {
                    this.emit(TrayAction::CancelRun(run_id.clone()));
                }
            }),
            ..Default::default()
        }
        .into()
    }
}

impl ksni::Tray for KesticTray {
    fn id(&self) -> String {
        "kestic".to_string()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    fn title(&self) -> String {
        "Kestic".to_string()
    }

    fn status(&self) -> ksni::Status {
        self.state.status.into()
    }

    fn icon_theme_path(&self) -> String {
        self.state.icon_theme_path.clone()
    }

    fn icon_name(&self) -> String {
        self.state.icon_name.clone()
    }

    fn overlay_icon_name(&self) -> String {
        self.state.overlay_icon_name.clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            icon_name: self.state.icon_name.clone(),
            icon_pixmap: Vec::new(),
            title: self.state.tooltip_title.clone(),
            description: self.state.tooltip_description.clone(),
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.emit(TrayAction::ToggleWindow);
    }

    fn menu_about_to_show(&mut self) {
        if let Some(hook) = &self.about_to_show
            && let Some(fresh) = hook()
        {
            self.state = fresh;
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        self.build_menu()
    }
}

impl KesticTray {
    /// «Restore Files…»: always enabled; without a destination the main window opens the
    /// «Connect Existing Backup…» wizard and lands in «Restore» after connecting.
    fn build_restore_item(&self) -> MenuItem<Self> {
        StandardItem {
            label: i18n("Restore Files…").to_string(),
            icon_name: "document-revert".to_string(),
            enabled: true,
            activate: Box::new(|this: &mut Self| {
                this.emit(TrayAction::OpenRestore);
            }),
            ..Default::default()
        }
        .into()
    }

    fn push_active_mount_items(&self, items: &mut Vec<MenuItem<Self>>) {
        for mount in &self.state.active_mounts {
            let open_path = mount.open_path.clone();
            items.push(
                StandardItem {
                    label: i18n("Open Mounted Folder (%1)").subs(&[&mount.destination_name]),
                    icon_name: "folder-open".to_string(),
                    enabled: true,
                    activate: Box::new(move |this: &mut Self| {
                        this.emit(TrayAction::OpenMountedFolder(open_path.clone()));
                    }),
                    ..Default::default()
                }
                .into(),
            );
            let dest_id = mount.destination_id.clone();
            items.push(
                StandardItem {
                    label: i18n("Unmount (%1)").subs(&[&mount.destination_name]),
                    icon_name: "media-eject".to_string(),
                    enabled: true,
                    activate: Box::new(move |this: &mut Self| {
                        this.emit(TrayAction::UnmountDestination(dest_id.clone()));
                    }),
                    ..Default::default()
                }
                .into(),
            );
        }
    }

    /// «Create Recovery Kit…»: enabled when a destination without a kit can get one now; it
    /// opens the window, whose overview leads to the kit. Blocked, it names the reason; with no
    /// kit missing it is disabled without one.
    fn build_kit_item(&self) -> MenuItem<Self> {
        let label = match self.state.recovery_kit {
            KitHint::Blocked(block) => {
                i18n("Create Recovery Kit… (%1)").subs(&[&kit_block_text(block)])
            }
            KitHint::Missing | KitHint::HasKit => i18n("Create Recovery Kit…").to_string(),
        };
        StandardItem {
            label,
            icon_name: "dialog-password".to_string(),
            enabled: self.state.recovery_kit == KitHint::Missing,
            activate: Box::new(|this: &mut Self| {
                this.emit(TrayAction::OpenWindow);
            }),
            ..Default::default()
        }
        .into()
    }

    fn build_menu(&self) -> Vec<MenuItem<Self>> {
        let mut items = self.build_status_header_items();
        items.push(MenuItem::Separator);
        items.push(self.build_backup_now_submenu());
        items.push(self.build_schedule_pause_item());
        items.push(self.build_cancel_item());
        items.push(MenuItem::Separator);
        items.push(self.build_kit_item());
        items.push(MenuItem::Separator);
        items.push(
            StandardItem {
                label: i18n("Open Kestic").into(),
                icon_name: "kestic".to_string(),
                activate: Box::new(|this: &mut Self| {
                    this.emit(TrayAction::OpenWindow);
                }),
                ..Default::default()
            }
            .into(),
        );
        items.push(self.build_restore_item());
        self.push_active_mount_items(&mut items);
        items.push(MenuItem::Separator);
        items.push(
            StandardItem {
                label: i18n("Quit Kestic…").into(),
                icon_name: "application-exit".to_string(),
                activate: Box::new(|this: &mut Self| {
                    this.emit(TrayAction::RequestQuit);
                }),
                ..Default::default()
            }
            .into(),
        );
        items.push(MenuItem::Separator);
        items.push(Self::build_info_item());
        items
    }
}

/// Latest tray state waiting for the updater thread, plus its stop flag.
#[derive(Default)]
struct PendingTrayState {
    next: Option<KesticTrayState>,
    stop: bool,
}

/// Handle controlling a running Kestic `StatusNotifierItem` service.
///
/// `ksni` holds its tray lock while the menu hook runs, and the hook reads the daemon state.
/// Callers that hold the daemon state lock must therefore never wait for the tray lock:
/// `TrayHandle::set_full_state` only hands the snapshot to an updater thread.
pub struct TrayHandle {
    inner: ksni::blocking::Handle<KesticTray>,
    pending: Arc<(Mutex<PendingTrayState>, Condvar)>,
    updater: Mutex<Option<thread::JoinHandle<()>>>,
    shutdown_lock: Mutex<()>,
    shut_down: AtomicBool,
}

impl TrayHandle {
    /// Spawns the `ksni` SNI service that only knows the optional `quit_tx` channel.
    pub fn spawn(
        state: KesticTrayState,
        assume_sni_available: bool,
        quit_tx: Option<mpsc::Sender<()>>,
    ) -> Result<Self, ksni::Error> {
        Self::spawn_with_actions(state, assume_sni_available, None, quit_tx, None)
    }

    /// Spawns the `ksni` SNI service wired to full daemon actions and `menu_about_to_show` hook.
    pub(crate) fn spawn_with_actions(
        state: KesticTrayState,
        assume_sni_available: bool,
        action_tx: Option<mpsc::Sender<TrayAction>>,
        quit_tx: Option<mpsc::Sender<()>>,
        about_to_show: Option<AboutToShowHook>,
    ) -> Result<Self, ksni::Error> {
        let tray = KesticTray {
            state,
            action_tx,
            quit_tx,
            about_to_show,
        };
        let inner = if assume_sni_available {
            tray.assume_sni_available(true).spawn()?
        } else {
            tray.spawn()?
        };
        let pending = Arc::new((Mutex::new(PendingTrayState::default()), Condvar::new()));
        let updater = {
            let inner = inner.clone();
            let pending = Arc::clone(&pending);
            thread::spawn(move || run_tray_updater(&inner, &pending))
        };
        Ok(Self {
            inner,
            pending,
            updater: Mutex::new(Some(updater)),
            shutdown_lock: Mutex::new(()),
            shut_down: AtomicBool::new(false),
        })
    }

    /// Replaces the complete tray state snapshot (`Status`, overlay, tooltip, and menu entries).
    ///
    /// Returns at once; the updater thread applies the latest snapshot (older ones are dropped).
    pub fn set_full_state(&self, next: KesticTrayState) {
        let (slot, wake) = &*self.pending;
        slot.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .next = Some(next);
        wake.notify_one();
    }

    /// Applies the last pending snapshot, then gracefully shuts down the `ksni` D-Bus service.
    /// Safe to call concurrently through a shared `Arc<TrayHandle>` and idempotent on repeated calls.
    pub fn shutdown(&self) {
        let _guard = self.shutdown_lock.lock_unpoisoned();
        self.stop_updater();
        if !self.shut_down.swap(true, Ordering::SeqCst) {
            self.inner.shutdown().wait();
        }
    }

    /// Whether the underlying `ksni` handle has been shut down.
    pub fn is_closed(&self) -> bool {
        self.inner.is_closed()
    }

    fn stop_updater(&self) {
        let (slot, wake) = &*self.pending;
        slot.lock_unpoisoned().stop = true;
        wake.notify_one();
        let handle = self.updater.lock_unpoisoned().take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        self.stop_updater();
    }
}

/// Applies pending snapshots until stopped; runs without any daemon lock held.
fn run_tray_updater(
    inner: &ksni::blocking::Handle<KesticTray>,
    pending: &(Mutex<PendingTrayState>, Condvar),
) {
    let (slot, wake) = pending;
    loop {
        let (next, stop) = {
            let mut guard = slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            while guard.next.is_none() && !guard.stop {
                guard = wake
                    .wait(guard)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            (guard.next.take(), guard.stop)
        };
        if let Some(next) = next {
            inner.update(|tray| {
                tray.state = next;
            });
        }
        if stop {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dbus_api::RunProgressPhase;

    fn header_labels(state: KesticTrayState) -> Vec<String> {
        let tray = KesticTray {
            state,
            action_tx: None,
            quit_tx: None,
            about_to_show: None,
        };
        tray.build_status_header_items()
            .into_iter()
            .filter_map(|item| match item {
                MenuItem::Standard(s) => Some(s.label),
                _ => None,
            })
            .collect()
    }

    fn running(name: &str, percent: f64) -> ActiveRunProgressDto {
        ActiveRunProgressDto {
            kind: kestic_i18n::codes::RunKindCode::Backup,
            run_id: "r1".to_string(),
            backup_id: Some("b1".to_string()),
            backup_name: name.to_string(),
            phase: RunProgressPhase::ScanFinished,
            percent_done: percent,
            bytes_done: 0,
            total_bytes: 0,
            files_done: 0,
            speed_bps: 0,
            seconds_remaining: 0,
            errors: 0,
        }
    }

    /// With one running backup the menu lists «quelle: backing up · 46%» once, not in both
    /// headline and run line.
    #[test]
    fn acceptance_single_running_backup_is_listed_once() {
        let run = running("quelle", 46.0);
        let headline = active_run_line(&run);
        let labels = header_labels(KesticTrayState {
            status_line: headline.clone(),
            running_run: Some(run),
            ..KesticTrayState::default()
        });

        assert_eq!(labels.iter().filter(|l| **l == headline).count(), 1);
    }

    /// The run line stays when the headline says something else (e.g. a failed backup).
    #[test]
    fn acceptance_run_line_stays_below_a_different_headline() {
        let run = running("quelle", 40.0);
        let run_line = active_run_line(&run);
        let labels = header_labels(KesticTrayState {
            status_line: "1 backup failed".to_string(),
            running_run: Some(run),
            ..KesticTrayState::default()
        });

        assert_eq!(labels, vec!["1 backup failed".to_string(), run_line]);
    }

    #[test]
    fn ac_m8_552_5_tray_active_mount_items() {
        let (tx, _rx) = mpsc::channel();
        let tray = KesticTray {
            state: KesticTrayState {
                active_mounts: vec![TrayMountItem {
                    destination_id: "22222222".to_string(),
                    destination_name: "NAS".to_string(),
                    open_path: "/run/user/1000/kestic/mounts/22222222/ids/a1b2c3d4".to_string(),
                }],
                ..KesticTrayState::default()
            },
            action_tx: Some(tx),
            quit_tx: None,
            about_to_show: None,
        };
        let items = tray.build_menu();
        let labels: Vec<String> = items
            .into_iter()
            .filter_map(|item| match item {
                MenuItem::Standard(std_item) => Some(std_item.label),
                _ => None,
            })
            .collect();
        assert!(
            labels
                .iter()
                .any(|l| l.contains("NAS") && l.contains("Open"))
        );
        assert!(
            labels
                .iter()
                .any(|l| l.contains("NAS") && l.contains("Unmount"))
        );
    }
}
