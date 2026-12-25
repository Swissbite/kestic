// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Installation of the restic managed by Kestic (`StartResticInstall`,
//! `GetResticInstallStatus`, `CancelResticInstall`): one at a time, on a worker thread. Download
//! and checks run at once; the binary is replaced only when no restic runs
//! ([`ResticBinaryGate`]).

use super::error::KesticServiceErr;
use super::state::{DaemonCore, STOPPING, refresh_probe_unlocked};
use crate::dbus_api::ResticInstallStatusDto;
use kestic_core::clock::Clock;
use kestic_core::config::default_data_dir;
use kestic_core::model::RunId;
use kestic_core::provider::{ResticLocations, is_app_managed_active_source};
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::restic::install::{
    InstallOutcome, InstallProgress, InstallProgressObserver, InstallRequest, RemoveError,
    app_managed_binary, install_latest_observed, remove_app_managed, remove_leftovers,
};
use kestic_core::restic::release::{Arch, InstallError};
use kestic_core::sync::LockUnpoisoned;
use std::collections::HashMap;
use std::ffi::OsString;
use std::sync::{Arc, Mutex};
use std::thread;

fn install_status_dto(progress: &InstallProgress) -> ResticInstallStatusDto {
    let snap = progress.snapshot();
    ResticInstallStatusDto {
        state: snap.state.wire_name().to_string(),
        phase: snap.phase,
        version: snap.version,
        bytes_done: snap.bytes_done,
        total_bytes: snap.total_bytes,
        outcome: snap.outcome,
        error_kind: snap.error_kind,
        error_detail: snap.error_detail,
    }
}

pub(super) type InstallMap = HashMap<String, Arc<Mutex<InstallProgress>>>;

/// Marks the installation as failed if its worker ends without a result (a panic).
struct FinishGuard {
    progress: Arc<Mutex<InstallProgress>>,
    clock: Arc<dyn Clock>,
}

impl Drop for FinishGuard {
    fn drop(&mut self) {
        self.progress
            .lock_unpoisoned()
            .finish_unexpected(self.clock.now_utc());
    }
}

/// Removes the leftovers of an installation that was interrupted when an earlier daemon ended,
/// once: at the start or before this daemon's first installation, whichever comes first. Both
/// run under the `DaemonCore` lock, so the sweep never meets the temp file of a running
/// installation.
#[derive(Debug, Default)]
pub(super) struct LeftoverSweep {
    done: bool,
}

/// Removes the leftovers of an earlier daemon's interrupted installation unless this daemon did
/// already.
pub(super) fn remove_install_leftovers(shared: &Arc<Mutex<DaemonCore>>) {
    shared
        .lock_unpoisoned()
        .ephemeral
        .install_leftovers
        .run_once(default_data_dir().as_deref());
}

impl LeftoverSweep {
    /// Removes the leftovers in `dir` unless that happened already.
    pub(super) fn run_once(&mut self, dir: Option<&std::path::Path>) {
        if self.done {
            return;
        }
        self.done = true;
        let Some(dir) = dir else {
            return;
        };
        let cleanup = remove_leftovers(dir);
        for (path, err) in cleanup.failed {
            eprintln!(
                "kestic: could not remove {} from an interrupted restic installation: {err}",
                path.display()
            );
        }
    }
}

impl DaemonCore {
    fn forget_expired_installs(&mut self) {
        let now = self.clock.now_utc();
        self.ephemeral
            .restic_installs
            .retain(|_, progress| !progress.lock_unpoisoned().expired(now));
    }

    fn install(
        &mut self,
        install_id: &str,
    ) -> Result<Arc<Mutex<InstallProgress>>, KesticServiceErr> {
        self.forget_expired_installs();
        self.ephemeral
            .restic_installs
            .get(install_id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(install_id.to_string()))
    }

    pub(crate) fn get_restic_install_status(
        &mut self,
        install_id: &str,
    ) -> Result<ResticInstallStatusDto, KesticServiceErr> {
        Ok(install_status_dto(
            &self.install(install_id)?.lock_unpoisoned(),
        ))
    }

    /// The `install_id` of the installation that is running.
    pub(super) fn running_restic_install(&self) -> Option<String> {
        self.ephemeral
            .restic_installs
            .iter()
            .find(|(_, progress)| progress.lock_unpoisoned().is_running())
            .map(|(id, _)| id.clone())
    }

    /// Whether any restic installation worker is still running (ignoring finished/expired entries
    /// retained in `restic_installs` for status queries).
    pub(super) fn has_active_restic_install(&self) -> bool {
        self.ephemeral.restic_installs.values().any(|progress| {
            progress.lock_unpoisoned().is_running() || Arc::strong_count(progress) > 1
        })
    }

    /// Cancels every running installation, as `CancelResticInstall` would (the daemon stops).
    pub(super) fn cancel_running_restic_installs(&self) {
        let now = self.clock.now_utc();
        for progress in self.ephemeral.restic_installs.values() {
            let mut progress = progress.lock_unpoisoned();
            if progress.is_running() {
                progress.cancel(now);
            }
        }
    }

    pub(crate) fn cancel_restic_install(
        &mut self,
        install_id: &str,
    ) -> Result<(), KesticServiceErr> {
        let progress = self.install(install_id)?;
        let now = self.clock.now_utc();
        progress.lock_unpoisoned().cancel(now);
        Ok(())
    }
}

/// What the worker needs.
struct InstallWorker {
    shared: Arc<Mutex<DaemonCore>>,
    progress: Arc<Mutex<InstallProgress>>,
    clock: Arc<dyn Clock>,
    search_path: Option<OsString>,
}

/// `StartResticInstall`: registers the installation and runs it on a worker thread; refused
/// while another one runs.
pub(crate) fn start_restic_install_async(
    shared: &Arc<Mutex<DaemonCore>>,
) -> Result<String, KesticServiceErr> {
    let (install_id, worker) = {
        let mut guard = shared.lock_unpoisoned();
        guard.forget_expired_installs();
        // A call that arrives right after the bus name was taken may come before the sweep at
        // the start; then it sweeps here, before its worker writes a temp file.
        guard
            .ephemeral
            .install_leftovers
            .run_once(default_data_dir().as_deref());
        if guard.stopping() {
            return Err(KesticServiceErr::Internal(STOPPING.to_string()));
        }
        let running = guard
            .ephemeral
            .restic_installs
            .values()
            .any(|progress| progress.lock_unpoisoned().is_running());
        if running {
            return Err(KesticServiceErr::AlreadyRunning(
                "a restic installation is already running".to_string(),
            ));
        }
        let install_id = RunId::generate()
            .map(|id| id.as_str().to_string())
            .map_err(|err| KesticServiceErr::Internal(err.to_string()))?;
        let progress = Arc::new(Mutex::new(InstallProgress::new()));
        guard
            .ephemeral
            .restic_installs
            .insert(install_id.clone(), Arc::clone(&progress));
        let worker = InstallWorker {
            shared: Arc::clone(shared),
            progress,
            clock: Arc::clone(&guard.clock),
            search_path: guard.program_search_path(),
        };
        (install_id, worker)
    };
    thread::spawn(move || run_install(&worker));
    Ok(install_id)
}

fn run_install(worker: &InstallWorker) {
    let _guard = FinishGuard {
        progress: Arc::clone(&worker.progress),
        clock: Arc::clone(&worker.clock),
    };
    let result = Arch::host().and_then(|arch| {
        let dir = default_data_dir().ok_or_else(|| {
            InstallError::WriteFailed("neither XDG_DATA_HOME nor HOME is set".to_string())
        })?;
        let request = InstallRequest {
            data_dir: &dir,
            arch,
            search_path: worker.search_path.as_deref(),
        };
        let observer = InstallProgressObserver::new(Arc::clone(&worker.progress));
        install_latest_observed(&request, ResticBinaryGate::global(), &observer)
    });
    if let Err(err) = &result {
        eprintln!("kestic: restic installation: {err}");
    }
    let installed = matches!(result, Ok(InstallOutcome::Installed(_)));
    if installed {
        // The restic in use may be the one just installed: check it again before the
        // installation reports its end, so a GUI that reads the state then sees the new one.
        refresh_probe_unlocked(&worker.shared);
    }
    worker
        .progress
        .lock_unpoisoned()
        .finish(result, worker.clock.now_utc());
    if installed {
        publish_state(&worker.shared);
    }
}

/// `RemoveAppManagedRestic`: deletes the app-managed restic at once. Refused with `InUse` while
/// it is the restic in use (its source, «Automatic» without a usable system restic, a system
/// restic that links to it, or a custom path to it) or a restic process may run it; removing a
/// missing binary changes nothing.
pub(crate) fn remove_app_managed_restic(
    shared: &Arc<Mutex<DaemonCore>>,
) -> Result<(), KesticServiceErr> {
    let Some(dir) = default_data_dir() else {
        return Ok(());
    };
    let binary = app_managed_binary(&dir);
    if matches!(
        binary.symlink_metadata(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound
    ) {
        return Ok(());
    }
    let (mut provider, search_path) = {
        let guard = shared.lock_unpoisoned();
        (
            guard.config.restic_provider.clone(),
            guard.program_search_path(),
        )
    };
    let removed = loop {
        // The check runs restic, so it runs without the lock; the removal then holds the lock,
        // and a source chosen meanwhile is checked again. `SetResticProvider` checks under the
        // same lock that the binary it chose still exists.
        if is_app_managed_active_source(
            &provider,
            &binary,
            &ResticLocations::from_search_path(search_path.as_deref()),
        ) {
            return Err(KesticServiceErr::InUse(
                "the restic managed by Kestic is the restic in use".to_string(),
            ));
        }
        let guard = shared.lock_unpoisoned();
        if guard.config.restic_provider == provider {
            break remove_app_managed(&dir, ResticBinaryGate::global());
        }
        provider = guard.config.restic_provider.clone();
    };
    match removed {
        Ok(_) => {}
        Err(RemoveError::InUse) => {
            return Err(KesticServiceErr::InUse(
                "a restic process uses the restic managed by Kestic".to_string(),
            ));
        }
        Err(RemoveError::NotWritable { folder, .. }) => {
            return Err(KesticServiceErr::NotWritable(
                folder.to_string_lossy().into_owned(),
            ));
        }
        Err(RemoveError::Io(err)) => return Err(KesticServiceErr::Internal(err.to_string())),
    }
    refresh_probe_unlocked(shared);
    publish_state(shared);
    Ok(())
}

/// Sends the current state to the tray and as `StatusChanged`.
fn publish_state(shared: &Arc<Mutex<DaemonCore>>) {
    let publication = shared.lock_unpoisoned().state_publication();
    publication.publish();
}

#[cfg(test)]
mod tests;
