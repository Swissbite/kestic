// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Plasma progress notification client via `org.kde.JobViewServerV2` / `org.kde.JobViewV3`.

use crate::monitors::StopSignal;
use std::collections::HashMap;
use zbus::export::ordered_stream::OrderedStreamExt;
use zbus::proxy::{Builder as ProxyBuilder, CacheProperties};
use zbus::{Connection, OwnedObjectPath, Proxy, Variant, block_on};

/// `KJob::Killable` capability flag so Plasma displays the Cancel ("Abbrechen") action.
pub const CAPABILITY_KILLABLE: i32 = 1;

/// Default D-Bus service name for Plasma's job view server.
pub(crate) const DEFAULT_JOB_VIEW_DEST: &str = "org.kde.JobViewServer";

/// Object path of the job view server.
const JOB_VIEW_SERVER_PATH: &str = "/JobViewServer";

/// Target folder metadata reported to Plasma's job view (`labelName0`, `label0`, `destUrl`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JobDestination {
    /// Localized field label (e.g. «Folder» / «Ordner»).
    pub(crate) label_name: String,
    /// Display path shown next to the label (shortened with `~` under `$HOME`).
    pub(crate) display_path: String,
    /// Percent-encoded `file://` URL of the target folder for Plasma's folder link.
    pub(crate) dest_url: String,
}

fn insert_destination<'a>(
    map: &mut HashMap<&'static str, Variant<'a>>,
    destination: Option<&'a JobDestination>,
) {
    if let Some(dest) = destination {
        map.insert("labelName0", Variant::from(dest.label_name.as_str()));
        map.insert("label0", Variant::from(dest.display_path.as_str()));
        map.insert("destUrl", Variant::from(dest.dest_url.as_str()));
    }
}

/// Active handle to a registered Plasma job view (`org.kde.JobViewV3`).
pub struct JobViewHandle {
    /// Kept alive for the handle's lifetime so Plasma's `kuiserver` does not drop the job view.
    _conn: Connection,
    view_proxy: Proxy<'static>,
    destination: Option<JobDestination>,
    terminated: bool,
}

/// Progress snapshot reported to `org.kde.JobViewV3.update`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JobProgress {
    pub(crate) percent: u32,
    pub(crate) processed_bytes: u64,
    pub(crate) total_bytes: u64,
    pub(crate) speed_bytes_per_sec: u64,
    pub(crate) info_message: String,
    pub(crate) elapsed_ms: u64,
}

impl JobViewHandle {
    /// Requests a new job view on the specified D-Bus destination (allows pointing at a test fake).
    pub fn request(
        dest: &str,
        desktop_entry: &str,
        title: &str,
        capabilities: i32,
    ) -> zbus::Result<Self> {
        Self::request_with_destination(dest, desktop_entry, title, capabilities, None)
    }

    /// Requests a new job view with optional target folder metadata (`labelName0`, `label0`,
    /// `destUrl`) sent in `requestView` hints and every subsequent `update`.
    pub(crate) fn request_with_destination(
        dest: &str,
        desktop_entry: &str,
        title: &str,
        capabilities: i32,
        destination: Option<JobDestination>,
    ) -> zbus::Result<Self> {
        let dest_owned = dest.to_string();
        let entry_owned = desktop_entry.to_string();
        let title_owned = title.to_string();
        let dest_for_hints = destination.clone();

        let (conn, view_proxy) = block_on(async move {
            let conn = Connection::session().await?;
            let server_proxy = ProxyBuilder::<'_, Proxy<'_>>::new(&conn)
                .destination(dest_owned.as_str())
                .path(JOB_VIEW_SERVER_PATH)
                .interface("org.kde.JobViewServerV2")
                .cache_properties(CacheProperties::No)
                .build()
                .await?;

            let mut hints: HashMap<&str, Variant<'_>> = HashMap::new();
            hints.insert("immediate", Variant::from(true));
            hints.insert("title", Variant::from(title_owned.as_str()));
            insert_destination(&mut hints, dest_for_hints.as_ref());

            let view_path: OwnedObjectPath = server_proxy
                .call("requestView", &(entry_owned.as_str(), capabilities, hints))
                .await?;
            let view_proxy = ProxyBuilder::<'_, Proxy<'static>>::new(&conn)
                .destination(dest_owned)
                .path(view_path)
                .interface("org.kde.JobViewV3")
                .cache_properties(CacheProperties::No)
                .build()
                .await?;
            Ok::<_, zbus::Error>((conn, view_proxy))
        })?;

        Ok(Self {
            _conn: conn,
            view_proxy,
            destination,
            terminated: false,
        })
    }

    /// Pushes a progress update via `org.kde.JobViewV3.update`.
    pub(crate) fn update(&self, progress: &JobProgress) -> zbus::Result<()> {
        block_on(async {
            let mut props: HashMap<&str, Variant<'_>> = HashMap::new();
            props.insert("percent", Variant::from(progress.percent));
            props.insert("processedBytes", Variant::from(progress.processed_bytes));
            props.insert("totalBytes", Variant::from(progress.total_bytes));
            props.insert("speed", Variant::from(progress.speed_bytes_per_sec));
            props.insert("elapsedTime", Variant::from(progress.elapsed_ms));
            props.insert("infoMessage", Variant::from(progress.info_message.as_str()));
            insert_destination(&mut props, self.destination.as_ref());

            self.view_proxy.call_noreply("update", &(props,)).await
        })
    }

    /// Terminates the job view cleanly (`error_code = 0` for success).
    pub fn terminate(mut self, error_code: u32, error_message: &str) -> zbus::Result<()> {
        self.terminate_inner(error_code, error_message)
    }

    /// Spawns a background listener for `org.kde.JobViewV3.cancelRequested` that invokes `on_cancel`
    /// if Plasma's notification cancel button is pressed. Call [`JobViewCancelGuard::stop`] when done.
    ///
    /// The subscription is in place when this returns and stays until the guard stops, so no
    /// cancel request is lost between start and stop.
    pub fn start_cancel_watcher<F>(&self, on_cancel: F) -> JobViewCancelGuard
    where
        F: Fn() + Send + 'static,
    {
        let stop = StopSignal::default();
        let subscribed = block_on(self.view_proxy.receive_signal("cancelRequested"));
        let mut stream = match subscribed {
            Ok(stream) => stream,
            Err(err) => {
                eprintln!("kestic-daemon: cancel in the Plasma progress view unavailable: {err}");
                return JobViewCancelGuard { stop, handle: None };
            }
        };

        let stop_bg = stop.clone();
        // The stop request wakes the wait: the thread waits for a message or the stop, whichever
        // comes first.
        let handle = std::thread::spawn(move || {
            match block_on(stop_bg.until_stopped(stream.next())) {
                Some(Some(_)) => on_cancel(),
                Some(None) => {
                    eprintln!(
                        "kestic-daemon: the Plasma progress view stopped sending cancel requests"
                    );
                }
                None => {}
            }
        });

        JobViewCancelGuard {
            stop,
            handle: Some(handle),
        }
    }

    fn terminate_inner(&mut self, error_code: u32, error_message: &str) -> zbus::Result<()> {
        if self.terminated {
            return Ok(());
        }
        self.terminated = true;
        block_on(async {
            let hints: HashMap<&str, Variant<'_>> = HashMap::new();
            self.view_proxy
                .call_noreply("terminate", &(error_code, error_message, hints))
                .await
        })
    }
}

/// Guard for stopping the background `JobViewV3.cancelRequested` listener.
pub struct JobViewCancelGuard {
    stop: StopSignal,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl JobViewCancelGuard {
    pub fn stop(mut self) {
        self.stop.stop();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for JobViewCancelGuard {
    fn drop(&mut self) {
        self.stop.stop();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for JobViewHandle {
    fn drop(&mut self) {
        if !self.terminated {
            let _ = self.terminate_inner(0, "");
        }
    }
}
