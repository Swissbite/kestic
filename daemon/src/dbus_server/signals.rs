// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Signal queue, asynchronous D-Bus signal emitters, and blocking-task runner for `dbus_server`.

use super::KesticDbusV1Service;
use crate::dbus_api::{
    ActiveRunProgressDto, DaemonStateDto, KESTIC_OBJECT_PATH, KesticDbusError, to_json_arg,
};
use crate::monitors::list_known_networks;
use crate::removable_drives::list_removable_drives;
use crate::service::{DaemonCore, StatePublication, refresh_probe_unlocked};
use kestic_core::destination::types::destination_types;
use kestic_core::model::{BackupId, Run};
use kestic_core::secrets::SecretError;
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::BlockedReason;
use serde::Serialize;
use std::any::Any;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread;
use std::time::Duration;
use zbus::Connection;
use zbus::object_server::SignalEmitter;

impl KesticDbusV1Service {
    pub(super) fn new(core: Arc<Mutex<DaemonCore>>) -> Self {
        Self { core }
    }

    /// Runs `f` on a worker thread with the shared core, so a slow restic call never blocks the
    /// bus connection; the core's lock is only taken inside `f`. A panic in `f` becomes
    /// [`KesticDbusError::Internal`].
    pub(super) async fn blocking<T>(
        &self,
        f: impl FnOnce(&Arc<Mutex<DaemonCore>>) -> T + Send + 'static,
    ) -> Result<T, KesticDbusError>
    where
        T: Send + 'static,
    {
        let core = Arc::clone(&self.core);
        run_blocking_task(move || f(&core)).await
    }

    /// Runs `f` on the locked core, then publishes the resulting state. The lock is released
    /// before the first `await`.
    pub(super) async fn mutate<T, E>(
        &self,
        f: impl FnOnce(&mut DaemonCore) -> Result<T, E> + Send,
    ) -> Result<T, KesticDbusError>
    where
        KesticDbusError: From<E>,
    {
        let (out, publication) = {
            let mut guard = self.core.lock_unpoisoned();
            let out = f(&mut guard)?;
            (out, guard.state_publication())
        };
        publication.publish_async().await;
        Ok(out)
    }

    /// [`Self::mutate`] for methods that return nothing.
    pub(super) async fn mutate_unit<T, E>(
        &self,
        f: impl FnOnce(&mut DaemonCore) -> Result<T, E> + Send,
    ) -> Result<(), KesticDbusError>
    where
        KesticDbusError: From<E>,
    {
        self.mutate(f).await.map(drop)
    }

    /// Runs `f` on a worker thread and converts its error into [`KesticDbusError`].
    pub(super) async fn blocking_err<T, E>(
        &self,
        f: impl FnOnce(&Arc<Mutex<DaemonCore>>) -> Result<T, E> + Send + 'static,
    ) -> Result<T, KesticDbusError>
    where
        T: Send + 'static,
        E: Send + 'static,
        KesticDbusError: From<E>,
    {
        Ok(self.blocking(f).await??)
    }

    /// Runs `f` on a worker thread and serializes the result as JSON.
    pub(super) async fn blocking_json<T, E>(
        &self,
        f: impl FnOnce(&Arc<Mutex<DaemonCore>>) -> Result<T, E> + Send + 'static,
    ) -> Result<String, KesticDbusError>
    where
        T: Serialize + Send + 'static,
        E: Send + 'static,
        KesticDbusError: From<E>,
    {
        to_json_arg(&self.blocking_err(f).await?)
    }

    /// Runs `f` on a worker thread and publishes the returned state publication.
    pub(super) async fn blocking_publish<E>(
        &self,
        f: impl FnOnce(&Arc<Mutex<DaemonCore>>) -> Result<StatePublication, E> + Send + 'static,
    ) -> Result<(), KesticDbusError>
    where
        E: Send + 'static,
        KesticDbusError: From<E>,
    {
        let publication = self.blocking_err::<StatePublication, E>(f).await?;
        publication.publish_async().await;
        Ok(())
    }

    /// Runs `f` on a worker thread, publishes the returned state, and serializes the value as JSON.
    pub(super) async fn blocking_publish_json<T, E>(
        &self,
        f: impl FnOnce(&Arc<Mutex<DaemonCore>>) -> Result<(T, StatePublication), E> + Send + 'static,
    ) -> Result<String, KesticDbusError>
    where
        T: Serialize + Send + 'static,
        E: Send + 'static,
        KesticDbusError: From<E>,
    {
        let (val, publication) = self.blocking_err(f).await?;
        publication.publish_async().await;
        to_json_arg(&val)
    }

    /// Publishes the current state after a change made elsewhere.
    pub(super) async fn publish_current(&self) {
        let publication = self.core.lock_unpoisoned().state_publication();
        publication.publish_async().await;
    }

    pub(super) async fn unlock_secret_store_impl(&self) -> Result<bool, KesticDbusError> {
        let secret_store = {
            let guard = self.core.lock_unpoisoned();
            Arc::clone(&guard.secret_store)
        };
        let core_probe = Arc::clone(&self.core);
        let unlock_res = run_blocking_task(move || {
            let res = secret_store.unlock_interactive();
            refresh_probe_unlocked(&core_probe);
            res
        })
        .await?;

        self.publish_current().await;

        match unlock_res {
            Ok(()) => Ok(true),
            Err(SecretError::LockedOrPromptRequired(_)) => Ok(false),
            Err(err) => Err(KesticDbusError::SecretStoreLocked(err.to_string())),
        }
    }

    pub(super) async fn list_known_networks_impl(&self) -> Result<String, KesticDbusError> {
        let monitor_bus = self.core.lock_unpoisoned().monitor_bus.clone();
        to_json_arg(&run_blocking_task(move || list_known_networks(&monitor_bus)).await?)
    }

    pub(super) async fn list_destination_types_impl(&self) -> Result<String, KesticDbusError> {
        let search_path = self.core.lock_unpoisoned().program_search_path();
        to_json_arg(&run_blocking_task(move || destination_types(search_path.as_deref())).await?)
    }

    pub(super) async fn list_removable_drives_impl(&self) -> Result<String, KesticDbusError> {
        let monitor_bus = self.core.lock_unpoisoned().monitor_bus.clone();
        to_json_arg(&run_blocking_task(move || list_removable_drives(&monitor_bus)).await?)
    }

    pub(super) async fn format_exclude_rule_for_item_impl(
        &self,
        item_path: &str,
    ) -> Result<String, KesticDbusError> {
        let item = item_path.to_string();
        to_json_arg(
            &run_blocking_task(move || crate::service::format_exclude_rule_for_item(&item))
                .await??,
        )
    }

    pub(super) async fn test_destination_connection_impl(
        &self,
        form: DestinationForm,
    ) -> Result<String, KesticDbusError> {
        let res = self
            .blocking(move |c| {
                crate::service::test_destination_connection_unlocked(
                    c,
                    &form.dest_json,
                    &form.mode,
                    &form.repo_password,
                    &form.backend_secrets_json,
                )
            })
            .await?;
        to_json_arg(&res)
    }

    pub(super) async fn add_destination_impl(
        &self,
        form: DestinationForm,
    ) -> Result<String, KesticDbusError> {
        let (new_id, publication) = self
            .blocking_err(move |c| {
                crate::service::add_destination_unlocked(
                    c,
                    &form.dest_json,
                    &form.mode,
                    &form.repo_password,
                    &form.backend_secrets_json,
                )
            })
            .await?;
        publication.publish_async().await;
        Ok(new_id)
    }

    pub(super) async fn update_destination_impl(
        &self,
        form: DestinationForm,
        verify_connection: bool,
        revision: String,
    ) -> Result<String, KesticDbusError> {
        self.blocking_publish_json(move |c| {
            crate::service::update_destination_unlocked(
                c,
                &form.dest_json,
                &form.mode,
                &form.repo_password,
                &form.backend_secrets_json,
                verify_connection,
                &revision,
            )
        })
        .await
    }
}

/// Closes `conn` once every other handle of it is gone, waiting at most `limit`; returns whether
/// it closed in time. A method call holds a handle until its reply has been written, so the reply
/// to the call that stopped the daemon, such as `ConfirmQuit`, still reaches its caller instead of
/// `NoReply`. After `limit` the connection closes as its last handle goes, at the latest when the
/// process ends.
pub(crate) fn close_after_pending_replies(conn: Connection, limit: Duration) -> bool {
    let (closed_tx, closed_rx) = mpsc::channel();
    thread::spawn(move || {
        zbus::block_on(conn.graceful_shutdown());
        // The receiver is gone when the wait timed out; nobody is left to tell.
        closed_tx.send(()).ok();
    });
    closed_rx.recv_timeout(limit).is_ok()
}

/// Runs `f` on its own thread and waits for it without blocking the bus connection. A panic in
/// `f` ends the wait with [`KesticDbusError::Internal`], so the caller gets an answer instead of
/// waiting for its D-Bus timeout.
pub(super) async fn run_blocking_task<T, F>(f: F) -> Result<T, KesticDbusError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    type Slot<T> = (Option<Result<T, KesticDbusError>>, Option<std::task::Waker>);
    let state: Arc<Mutex<Slot<T>>> = Arc::new(Mutex::new((None, None)));
    let state_bg = Arc::clone(&state);
    thread::spawn(move || {
        let value = panic::catch_unwind(AssertUnwindSafe(f)).map_err(|payload| {
            KesticDbusError::Internal(format!(
                "background task panicked: {}",
                panic_message(payload.as_ref())
            ))
        });
        let waker = {
            let mut guard = state_bg.lock_unpoisoned();
            guard.0 = Some(value);
            guard.1.take()
        };
        if let Some(w) = waker {
            w.wake();
        }
    });
    std::future::poll_fn(move |cx| {
        let mut guard = state.lock_unpoisoned();
        if let Some(val) = guard.0.take() {
            std::task::Poll::Ready(val)
        } else {
            guard.1 = Some(cx.waker().clone());
            std::task::Poll::Pending
        }
    })
    .await
}

/// The text of a panic payload (`panic!` with a literal or a formatted message).
fn panic_message(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic")
}

pub(crate) async fn emit_status_changed_async(conn: &Connection, state_dto: &DaemonStateDto) {
    if let Ok(json) = serde_json::to_string(&state_dto.overall)
        && let Ok(emitter) = SignalEmitter::new(conn, KESTIC_OBJECT_PATH)
    {
        let _ = KesticDbusV1Service::status_changed(&emitter, &json).await;
    }
}

type SignalJob = Box<dyn FnOnce() + Send>;

/// Queue of the single signal thread. One thread sends every signal in the order it was
/// queued, so the signals of one run (`RunProgress`, `RunUpdated`) arrive in the order they
/// were emitted and a display never jumps back.
fn signal_queue() -> &'static mpsc::Sender<SignalJob> {
    static QUEUE: OnceLock<mpsc::Sender<SignalJob>> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<SignalJob>();
        thread::spawn(move || {
            for job in rx {
                job();
            }
        });
        tx
    })
}

/// Appends a signal to the shared queue of the single signal thread; callers never wait for
/// the bus. A signal nobody receives is not an error worth reporting, so the result is
/// dropped. A bus write that hangs holds back every signal queued after it.
fn queue_signal(
    conn: &Connection,
    emit: impl AsyncFnOnce(&SignalEmitter<'_>) -> zbus::Result<()> + Send + 'static,
) {
    let conn = conn.clone();
    let _ = signal_queue().send(Box::new(move || {
        let _ = zbus::block_on(async move {
            let emitter = SignalEmitter::new(&conn, KESTIC_OBJECT_PATH)?;
            emit(&emitter).await
        });
    }));
}

/// The destination form fields of a D-Bus call, owned so they can move into a blocking task.
pub(super) struct DestinationForm {
    pub(super) dest_json: String,
    pub(super) mode: String,
    pub(super) repo_password: String,
    pub(super) backend_secrets_json: String,
}

impl DestinationForm {
    pub(super) fn new(
        dest_json: &str,
        mode: &str,
        repo_password: &str,
        backend_secrets_json: &str,
    ) -> Self {
        Self {
            dest_json: dest_json.to_string(),
            mode: mode.to_string(),
            repo_password: repo_password.to_string(),
            backend_secrets_json: backend_secrets_json.to_string(),
        }
    }
}

pub(crate) fn emit_status_changed(conn: &Connection, state_dto: &DaemonStateDto) {
    if let Ok(json) = serde_json::to_string(&state_dto.overall) {
        queue_signal(conn, async move |emitter| {
            KesticDbusV1Service::status_changed(emitter, &json).await
        });
    }
}

pub(crate) fn emit_run_updated(conn: &Connection, run: &Run) {
    if let Ok(json) = serde_json::to_string(run) {
        queue_signal(conn, async move |emitter| {
            KesticDbusV1Service::run_updated(emitter, &json).await
        });
    }
}

pub(crate) fn emit_run_progress(conn: &Connection, progress: &ActiveRunProgressDto) {
    if let Ok(json) = serde_json::to_string(progress) {
        queue_signal(conn, async move |emitter| {
            KesticDbusV1Service::run_progress(emitter, &json).await
        });
    }
}

pub(crate) fn emit_manual_run_blocked(
    conn: &Connection,
    backup_id: &BackupId,
    reason: BlockedReason,
) {
    let bid = backup_id.as_str().to_string();
    let reason = reason.as_str();
    queue_signal(conn, async move |emitter| {
        KesticDbusV1Service::manual_run_blocked(emitter, &bid, reason).await
    });
}

pub(crate) fn emit_show_window_requested(conn: &Connection) {
    queue_signal(conn, async move |emitter| {
        KesticDbusV1Service::show_window_requested(emitter).await
    });
}

pub(crate) fn emit_toggle_window_requested(conn: &Connection) {
    queue_signal(conn, async move |emitter| {
        KesticDbusV1Service::toggle_window_requested(emitter).await
    });
}

pub(crate) fn emit_show_about_requested(conn: &Connection) {
    queue_signal(conn, async move |emitter| {
        KesticDbusV1Service::show_about_requested(emitter).await
    });
}

pub(crate) fn emit_show_restore_requested(conn: &Connection) {
    queue_signal(conn, async move |emitter| {
        KesticDbusV1Service::show_restore_requested(emitter).await
    });
}

pub(crate) fn emit_show_run_requested(conn: &Connection, run_id: &str, fix: bool) {
    let run_id = run_id.to_string();
    queue_signal(conn, async move |emitter| {
        KesticDbusV1Service::show_run_requested(emitter, &run_id, fix).await
    });
}

pub(crate) fn emit_show_backup_requested(conn: &Connection, backup_id: &str) {
    let backup_id = backup_id.to_string();
    queue_signal(conn, async move |emitter| {
        KesticDbusV1Service::show_backup_requested(emitter, &backup_id).await
    });
}

pub(crate) fn emit_quit_confirmation_requested(
    conn: &Connection,
    has_running_run: bool,
    running_backup_name: &str,
) {
    let name = running_backup_name.to_string();
    queue_signal(conn, async move |emitter| {
        KesticDbusV1Service::quit_confirmation_requested(emitter, has_running_run, &name).await
    });
}
