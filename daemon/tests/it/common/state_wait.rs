// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! State polling, D-Bus signal collection, error-name assertions, runtime-state queries, and
//! revision-aware update helpers for `daemon/tests/it/`.

use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, Run, RunConditions, RunStatus,
};
use kestic_core::run::history::{BackupRuntimeState, RunHistory};
use kestic_daemon::dbus_api::{
    ActiveRunProgressDto, BackendSecrets, BackupSummaryDto, DaemonStateDto, DestinationSummaryDto,
    DestinationUpdateResultDto, KesticClient,
};
use kestic_test_support::wait::{
    try_poll_every, try_poll_within, wait_for_value, wait_until_within,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;
use zbus::{Connection, block_on};

/// Polls until `ready_file` appears on disk.
pub fn wait_for_file(path: &Path, timeout: Duration) {
    wait_until_within(timeout, &format!("file {}", path.display()), || {
        path.exists()
    });
}

/// Polls `org.freedesktop.DBus.NameHasOwner` until `bus_name` is no longer owned.
pub fn wait_for_bus_name_released(conn: &Connection, bus_name: &str, timeout: Duration) {
    wait_until_within(
        timeout,
        &format!("D-Bus name `{bus_name}` to be released"),
        || {
            let owned = block_on(async {
                conn.call_method(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    Some("org.freedesktop.DBus"),
                    "NameHasOwner",
                    &(bus_name,),
                )
                .await
                .ok()?
                .body()
                .deserialize::<bool>()
                .ok()
            })
            .unwrap_or(false);
            !owned
        },
    );
}

/// Captured D-Bus signal from `net.daester.Kestic1`.
#[derive(Debug, Clone)]
pub enum CapturedKesticSignal {
    StatusChanged(String),
    RunUpdated(String),
    RunProgress(ActiveRunProgressDto),
    ManualRunBlocked {
        backup_id: String,
        reason: String,
    },
    ShowWindowRequested,
    ToggleWindowRequested,
    ShowAboutRequested,
    ShowRestoreRequested,
    ShowRunRequested {
        run_id: String,
        fix: bool,
    },
    ShowBackupRequested(String),
    QuitConfirmationRequested {
        has_running_run: bool,
        running_backup_name: String,
    },
}

/// Subscribes synchronously to all signals on `net.daester.Kestic1` before actions trigger,
/// collecting them in arrival order on a background thread.
pub struct KesticSignalCollector {
    signals: Arc<Mutex<Vec<CapturedKesticSignal>>>,
    stop: Arc<AtomicBool>,
    stop_waker: Arc<Mutex<Option<std::task::Waker>>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl KesticSignalCollector {
    pub fn start(bus_name: &str, object_path: &str, interface_name: &str) -> Self {
        use zbus::export::ordered_stream::OrderedStreamExt;

        let bus_owned = bus_name.to_string();
        let path_owned = object_path.to_string();
        let iface_owned = interface_name.to_string();

        let (tx_ready, rx_ready) = mpsc::channel::<()>();
        let signals = Arc::new(Mutex::new(Vec::new()));
        let signals_bg = Arc::clone(&signals);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let stop_waker: Arc<Mutex<Option<std::task::Waker>>> = Arc::new(Mutex::new(None));
        let stop_waker_bg = Arc::clone(&stop_waker);

        let handle = thread::spawn(move || {
            block_on(async move {
                let conn = Connection::session().await.expect("signal session conn");
                let proxy = zbus::Proxy::new(
                    &conn,
                    bus_owned.as_str(),
                    path_owned.as_str(),
                    iface_owned.as_str(),
                )
                .await
                .expect("signal proxy");
                let mut stream = proxy
                    .receive_all_signals()
                    .await
                    .expect("subscribe receive_all_signals");
                let _ = tx_ready.send(());

                while !stop_bg.load(Ordering::SeqCst) {
                    let next_msg = {
                        let mut fut = std::pin::pin!(stream.next());
                        std::future::poll_fn(|cx| {
                            if stop_bg.load(Ordering::SeqCst) {
                                return std::task::Poll::Ready(None);
                            }
                            *stop_waker_bg.lock().expect("lock stop waker") =
                                Some(cx.waker().clone());
                            if stop_bg.load(Ordering::SeqCst) {
                                return std::task::Poll::Ready(None);
                            }
                            fut.as_mut().poll(cx)
                        })
                        .await
                    };

                    let Some(msg) = next_msg else {
                        break;
                    };
                    let header = msg.header();
                    let member = header.member().map_or("", |m| m.as_str());
                    let parsed = match member {
                        "StatusChanged" => msg
                            .body()
                            .deserialize::<String>()
                            .ok()
                            .map(CapturedKesticSignal::StatusChanged),
                        "RunUpdated" => msg
                            .body()
                            .deserialize::<String>()
                            .ok()
                            .map(CapturedKesticSignal::RunUpdated),
                        "RunProgress" => msg
                            .body()
                            .deserialize::<String>()
                            .ok()
                            .and_then(|json| serde_json::from_str(&json).ok())
                            .map(CapturedKesticSignal::RunProgress),
                        "ManualRunBlocked" => {
                            msg.body().deserialize::<(String, String)>().ok().map(
                                |(backup_id, reason)| CapturedKesticSignal::ManualRunBlocked {
                                    backup_id,
                                    reason,
                                },
                            )
                        }
                        "ShowWindowRequested" => Some(CapturedKesticSignal::ShowWindowRequested),
                        "ToggleWindowRequested" => {
                            Some(CapturedKesticSignal::ToggleWindowRequested)
                        }
                        "ShowAboutRequested" => Some(CapturedKesticSignal::ShowAboutRequested),
                        "ShowRestoreRequested" => Some(CapturedKesticSignal::ShowRestoreRequested),
                        "ShowRunRequested" => {
                            msg.body()
                                .deserialize::<(String, bool)>()
                                .ok()
                                .map(|(run_id, fix)| CapturedKesticSignal::ShowRunRequested {
                                    run_id,
                                    fix,
                                })
                        }
                        "ShowBackupRequested" => msg
                            .body()
                            .deserialize::<String>()
                            .ok()
                            .map(CapturedKesticSignal::ShowBackupRequested),
                        "QuitConfirmationRequested" => {
                            msg.body().deserialize::<(bool, String)>().ok().map(
                                |(has_running_run, running_backup_name)| {
                                    CapturedKesticSignal::QuitConfirmationRequested {
                                        has_running_run,
                                        running_backup_name,
                                    }
                                },
                            )
                        }
                        _ => None,
                    };
                    if let Some(sig) = parsed {
                        signals_bg.lock().expect("lock signals").push(sig);
                    }
                }
            });
        });

        rx_ready
            .recv_timeout(Duration::from_secs(5))
            .expect("signal collector ready");

        Self {
            signals,
            stop,
            stop_waker,
            handle: Some(handle),
        }
    }

    pub fn snapshot(&self) -> Vec<CapturedKesticSignal> {
        self.signals.lock().expect("lock signals").clone()
    }

    pub fn clear(&self) {
        self.signals.lock().expect("lock signals").clear();
    }

    pub fn wait_until<F>(&self, timeout: Duration, mut pred: F) -> Vec<CapturedKesticSignal>
    where
        F: FnMut(&[CapturedKesticSignal]) -> bool,
    {
        try_poll_within(timeout, || {
            let snap = self.snapshot();
            pred(&snap).then_some(snap)
        })
        .unwrap_or_else(|| {
            panic!(
                "timed out waiting for expected D-Bus signal; captured so far: {:?}",
                self.snapshot()
            )
        })
    }
}

impl Drop for KesticSignalCollector {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(w) = self.stop_waker.lock().expect("lock stop waker").take() {
            w.wake();
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Polls `GetState` until `pred` holds; fails with a state dump after `timeout`.
pub fn wait_for_state<F>(
    client: &KesticClient,
    timeout: Duration,
    label: &str,
    mut pred: F,
) -> DaemonStateDto
where
    F: FnMut(&DaemonStateDto) -> bool,
{
    let found = try_poll_every(timeout, Duration::from_millis(50), || {
        let state = client.get_state().expect("GetState");
        pred(&state).then_some(state)
    });
    found.unwrap_or_else(|| {
        let state = client.get_state().expect("GetState");
        panic!(
            "timed out waiting for condition ({label}); last overall={:?}\n  blocking={:?}, \
             secret store available={} locked={}, restic={:?}\n  backups={:?}",
            state.overall,
            state.blocking,
            state.secret_store_status.available,
            state.secret_store_status.locked,
            state.restic_status,
            state
                .backups
                .iter()
                .map(|b| (
                    &b.backup.name,
                    &b.pending_primary_code,
                    b.is_paused,
                    b.is_overdue,
                    b.has_error,
                    b.active_run.as_ref().map(Run::status),
                    b.last_run
                        .as_ref()
                        .map(|r| (r.status(), r.summary_message())),
                ))
                .collect::<Vec<_>>()
        )
    })
}

/// Waits until `run_id` appears in `recent_runs` with a terminal status and returns it.
pub fn wait_for_run_finished(client: &KesticClient, run_id: &str, timeout: Duration) -> Run {
    let st = wait_for_state(client, timeout, "run finished", |s| {
        s.recent_runs
            .iter()
            .find(|r| r.id().as_str() == run_id)
            .is_some_and(|r| !matches!(r.status(), RunStatus::Pending | RunStatus::Running))
    });
    st.recent_runs
        .into_iter()
        .find(|r| r.id().as_str() == run_id)
        .expect("run present")
}

/// Polls `GetRunDetail` until `run_id` reaches a terminal status and returns that status.
pub fn wait_run_status(client: &KesticClient, run_id: &str, timeout: Duration) -> RunStatus {
    wait_until_within(timeout, "run finishes", || {
        client
            .get_run_detail(run_id)
            .is_ok_and(|d| !matches!(d.run.status(), RunStatus::Pending | RunStatus::Running))
    });
    client
        .get_run_detail(run_id)
        .expect("run detail")
        .run
        .status()
}

/// Run conditions with both AC-power and network checks turned off.
pub fn no_run_conditions() -> RunConditions {
    RunConditions {
        require_ac_power: false,
        require_network: false,
        ..RunConditions::default()
    }
}

pub fn backup_summary<'a>(state: &'a DaemonStateDto, id: &BackupId) -> &'a BackupSummaryDto {
    state
        .backups
        .iter()
        .find(|b| &b.backup.id == id)
        .expect("backup summary present")
}

pub fn dest_summary<'a>(
    state: &'a DaemonStateDto,
    dest_id: &DestinationId,
) -> &'a DestinationSummaryDto {
    state
        .destinations
        .iter()
        .find(|d| &d.destination.id == dest_id)
        .expect("destination summary present")
}

/// The kind of a D-Bus call error, without its message: the error name of a method error.
pub fn dbus_error_kind(err: &zbus::Error) -> &str {
    match err {
        zbus::Error::MethodError(name, _, _) => name.as_str(),
        zbus::Error::FDO(_) => "zbus::Error::FDO(..)",
        zbus::Error::InputOutput(_) => "zbus::Error::InputOutput(..)",
        _ => "another zbus::Error",
    }
}

/// Asserts that a D-Bus call failed with the given `net.daester.Kestic.Error.*` name.
pub fn assert_dbus_error_name(err: &zbus::Error, expected_name: &str) {
    assert_eq!(
        dbus_error_kind(err),
        expected_name,
        "expected the D-Bus error `{expected_name}`"
    );
}

/// Number of runs of the backup that actually executed (neither pending nor still running).
pub fn executed_runs(state: &DaemonStateDto, bid: &BackupId) -> usize {
    state
        .recent_runs
        .iter()
        .filter(|r| r.backup_id() == Some(bid))
        .filter(|r| !matches!(r.status(), RunStatus::Pending))
        .count()
}

/// Number of runs in the history below `state_dir` that satisfy `pred`.
pub fn count_runs(state_dir: &Path, mut pred: impl FnMut(&Run) -> bool) -> usize {
    RunHistory::open(state_dir)
        .expect("open history")
        .list_runs()
        .expect("list runs")
        .iter()
        .filter(|r| pred(r))
        .count()
}

/// Reads the persisted scheduling/backoff state of `backup_id` from the daemon's `history.db`.
pub fn runtime_state(state_dir: &Path, backup_id: &BackupId) -> BackupRuntimeState {
    RunHistory::open(state_dir)
        .expect("open history")
        .get_backup_runtime_state(backup_id)
        .expect("backup runtime state")
}

/// Waits until the persisted backoff `attempt` counter of the backup equals `attempt`.
pub fn wait_for_backoff_attempt(
    state_dir: &Path,
    backup_id: &BackupId,
    attempt: u32,
    timeout: Duration,
) -> BackupRuntimeState {
    wait_for_value(
        timeout,
        &format!("backoff attempt {attempt}"),
        || runtime_state(state_dir, backup_id),
        |rs| rs.backoff_attempt == attempt,
    )
}

/// The revisions of a backup or destination as `GetState` reports them now.
pub fn backup_revision(client: &KesticClient, backup: &Backup) -> String {
    client
        .get_state()
        .ok()
        .and_then(|s| {
            s.backups
                .into_iter()
                .find(|b| b.backup.id == backup.id)
                .map(|b| b.revision)
        })
        .unwrap_or_default()
}

pub fn destination_revision(client: &KesticClient, dest: &Destination) -> String {
    client
        .get_state()
        .ok()
        .and_then(|s| {
            s.destinations
                .into_iter()
                .find(|d| d.destination.id == dest.id)
                .map(|d| d.revision)
        })
        .unwrap_or_default()
}

/// The save calls with the current revision.
pub trait UpdateNow {
    fn update_backup_now(&self, backup: &Backup) -> zbus::Result<String>;

    fn update_destination_now(
        &self,
        dest: &Destination,
        mode: &str,
        repo_password: &str,
        backend: &BackendSecrets,
        verify_connection: bool,
    ) -> zbus::Result<DestinationUpdateResultDto>;
}

impl UpdateNow for KesticClient {
    fn update_backup_now(&self, backup: &Backup) -> zbus::Result<String> {
        self.update_backup(backup, &backup_revision(self, backup))
    }

    fn update_destination_now(
        &self,
        dest: &Destination,
        mode: &str,
        repo_password: &str,
        backend: &BackendSecrets,
        verify_connection: bool,
    ) -> zbus::Result<DestinationUpdateResultDto> {
        let revision = destination_revision(self, dest);
        self.update_destination(
            dest,
            mode,
            repo_password,
            backend,
            verify_connection,
            &revision,
        )
    }
}

/// Returns `true` if the current process holds an open file descriptor pointing to `dir`.
pub fn has_open_fd_for(dir: &Path) -> bool {
    let Ok(canonical) = fs::canonicalize(dir) else {
        return false;
    };
    let Ok(entries) = fs::read_dir("/proc/self/fd") else {
        return false;
    };
    entries.flatten().any(|entry| {
        fs::read_link(entry.path())
            .ok()
            .and_then(|target| fs::canonicalize(target).ok())
            .is_some_and(|target| target == canonical)
    })
}

/// Records `(dest_busy, has_open_fd)` on every `StatusChanged` signal for strict
/// `RemovableDirGuard` drop-ordering assertions.
pub struct StatusChangedFdProbe {
    events: Arc<Mutex<Vec<(bool, bool)>>>,
    stop: Arc<AtomicBool>,
    stop_waker: Arc<Mutex<Option<std::task::Waker>>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl StatusChangedFdProbe {
    pub fn start(
        bus_name: &str,
        object_path: &str,
        interface_name: &str,
        dest_id: DestinationId,
        watch_dir: PathBuf,
    ) -> Self {
        use zbus::export::ordered_stream::OrderedStreamExt;

        let bus_owned = bus_name.to_string();
        let path_owned = object_path.to_string();
        let iface_owned = interface_name.to_string();
        let (tx_ready, rx_ready) = mpsc::channel::<()>();
        let events = Arc::new(Mutex::new(Vec::new()));
        let events_bg = Arc::clone(&events);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let stop_waker: Arc<Mutex<Option<std::task::Waker>>> = Arc::new(Mutex::new(None));
        let stop_waker_bg = Arc::clone(&stop_waker);

        let handle = thread::spawn(move || {
            block_on(async move {
                let conn = Connection::session().await.expect("fd probe session conn");
                let proxy = zbus::Proxy::new(
                    &conn,
                    bus_owned.as_str(),
                    path_owned.as_str(),
                    iface_owned.as_str(),
                )
                .await
                .expect("fd probe proxy");
                let mut stream = proxy
                    .receive_all_signals()
                    .await
                    .expect("subscribe receive_all_signals");
                let _ = tx_ready.send(());

                while !stop_bg.load(Ordering::SeqCst) {
                    let next_msg = {
                        let mut fut = std::pin::pin!(stream.next());
                        std::future::poll_fn(|cx| {
                            if stop_bg.load(Ordering::SeqCst) {
                                return std::task::Poll::Ready(None);
                            }
                            *stop_waker_bg.lock().expect("lock stop waker") =
                                Some(cx.waker().clone());
                            if stop_bg.load(Ordering::SeqCst) {
                                return std::task::Poll::Ready(None);
                            }
                            fut.as_mut().poll(cx)
                        })
                        .await
                    };
                    let Some(msg) = next_msg else {
                        break;
                    };
                    let header = msg.header();
                    if header.member().map_or("", |m| m.as_str()) != "StatusChanged" {
                        continue;
                    }
                    let busy = proxy
                        .call::<_, _, String>("GetState", &())
                        .await
                        .ok()
                        .and_then(|json| serde_json::from_str::<DaemonStateDto>(&json).ok())
                        .and_then(|dto| {
                            dto.destinations
                                .iter()
                                .find(|d| d.destination.id == dest_id)
                                .map(|d| d.busy)
                        });
                    let has_fd = has_open_fd_for(&watch_dir);
                    if let Some(busy) = busy {
                        events_bg
                            .lock()
                            .expect("lock fd events")
                            .push((busy, has_fd));
                    }
                }
            });
        });

        rx_ready
            .recv_timeout(Duration::from_secs(5))
            .expect("fd probe ready");
        Self {
            events,
            stop,
            stop_waker,
            handle: Some(handle),
        }
    }

    pub fn clear(&self) {
        self.events.lock().expect("lock fd events").clear();
    }

    /// Waits until `StatusChanged` has been observed with `busy == true`.
    pub fn wait_for_busy(&self, timeout: Duration, label: &str) {
        try_poll_within(timeout, || {
            let guard = self.events.lock().expect("lock fd events");
            guard.iter().any(|(busy, _)| *busy).then_some(())
        })
        .unwrap_or_else(|| {
            let ev = self.events.lock().expect("lock fd events").clone();
            panic!("[{label}] timed out waiting for busy StatusChanged; events: {ev:?}");
        });
    }

    /// Waits until `StatusChanged` has been observed with `busy == true` and asserts that the
    /// first busy `StatusChanged` already observed `has_open_fd == true`.
    pub fn assert_first_busy_has_fd(&self, timeout: Duration, label: &str) {
        let first_busy = try_poll_within(timeout, || {
            let guard = self.events.lock().expect("lock fd events");
            guard.iter().find(|(busy, _)| *busy).copied()
        })
        .unwrap_or_else(|| {
            let ev = self.events.lock().expect("lock fd events").clone();
            panic!("[{label}] timed out waiting for busy StatusChanged; events: {ev:?}");
        });
        assert!(
            first_busy.1,
            "[{label}] RemovableDirGuard FD was not open on first StatusChanged(busy == true)"
        );
    }

    /// Waits for `busy == true` followed by `busy == false` and asserts that the first
    /// `StatusChanged(busy == false)` already observed `has_open_fd == false`.
    pub fn assert_first_idle_has_no_fd(&self, timeout: Duration, label: &str) {
        let first_idle = try_poll_within(timeout, || {
            let guard = self.events.lock().expect("lock fd events");
            let seen_busy = guard.iter().position(|(busy, _)| *busy)?;
            guard[seen_busy + 1..]
                .iter()
                .find(|(busy, _)| !*busy)
                .copied()
        })
        .unwrap_or_else(|| {
            let ev = self.events.lock().expect("lock fd events").clone();
            panic!("[{label}] timed out waiting for busy->idle StatusChanged; events: {ev:?}");
        });
        assert!(
            !first_idle.1,
            "[{label}] RemovableDirGuard FD was still open on first StatusChanged(busy == false)"
        );
    }
}

impl Drop for StatusChangedFdProbe {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(waker) = self.stop_waker.lock().expect("lock stop waker").take() {
            waker.wake();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
