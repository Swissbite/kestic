// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! What keeps a running backup or maintenance visible and alive: the logind sleep inhibitor, the
//! portal inhibit, the Plasma job view and its cancel watcher.

use crate::i18n::tr;
use crate::inhibit::PortalInhibitGuard;
use crate::job_view::{
    CAPABILITY_KILLABLE, JobDestination, JobProgress, JobViewCancelGuard, JobViewHandle,
};
use crate::monitors::{LogindSleepInhibitor, MonitorBusConfig};
use crate::notifications::KESTIC_DESKTOP_ENTRY;
use crate::service::state::DaemonCore;
use kestic_core::clock::Clock;
use kestic_core::model::{Run, RunId, RunStatus};
use kestic_core::restic::CancelHandle;
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::{ErrorKind, InterruptionReason, RunKindCode, RunProgressPhase};
use kestic_i18n::messages::{ActiveRunInfo, active_run_message, rounded_percent};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Run progress values shown in Plasma's job view.
pub(in crate::service) struct JobViewProgress<'a> {
    pub(in crate::service) name: &'a str,
    pub(in crate::service) kind: RunKindCode,
    pub(in crate::service) phase: RunProgressPhase,
    pub(in crate::service) percent_done: f64,
    pub(in crate::service) bytes_done: u64,
    pub(in crate::service) total_bytes: u64,
    pub(in crate::service) speed_bps: u64,
    pub(in crate::service) elapsed_secs: u64,
    pub(in crate::service) errors: u64,
}

/// Reports a run's progress to Plasma's job view; without a total, `processed_bytes` stays 0 so
/// Plasma does not show «n B of 0 B».
pub(in crate::service) fn update_job_view(jv: &JobViewHandle, p: &JobViewProgress<'_>) {
    let processed_bytes = match p.phase {
        RunProgressPhase::Scanning => 0,
        RunProgressPhase::ScanFinished => p.bytes_done,
    };
    let _ = jv.update(&JobProgress {
        percent: u32::from(rounded_percent(p.percent_done)),
        processed_bytes,
        total_bytes: p.total_bytes,
        speed_bytes_per_sec: p.speed_bps,
        info_message: tr(&active_run_message(&ActiveRunInfo {
            name: p.name,
            kind: p.kind,
            phase: p.phase,
            percent_done: p.percent_done,
            errors: p.errors,
        })),
        elapsed_ms: p.elapsed_secs * 1000,
    });
}

/// The daemon switches a run's supervision depends on, cloned out of the `DaemonCore`.
#[derive(Clone)]
pub(in crate::service) struct SupervisionConfig {
    pub(in crate::service) enable_job_view: bool,
    pub(in crate::service) job_view_dest: String,
    pub(in crate::service) enable_portal_inhibit: bool,
    pub(in crate::service) monitor_bus: MonitorBusConfig,
    pub(in crate::service) enable_system_monitors: bool,
}

/// The inhibitors and job view of one run.
///
/// Fields drop in declaration order: cancel watcher, job view, portal inhibit, logind inhibitor.
pub(in crate::service) struct RunSupervision {
    cancel_guard: Option<JobViewCancelGuard>,
    pub(in crate::service) job_view: Option<JobViewHandle>,
    _portal_inhibit: Option<PortalInhibitGuard>,
    pub(in crate::service) logind: Option<LogindSleepInhibitor>,
}

impl RunSupervision {
    /// Takes the inhibitors, opens the job view titled `title` and lets its cancel button
    /// cancel `cancel`.
    pub(in crate::service) fn start(
        config: &SupervisionConfig,
        title: &str,
        cancel: &CancelHandle,
    ) -> Self {
        Self::start_with_destination(config, title, cancel, None)
    }

    /// Like [`Self::start`], additionally passing target folder metadata to Plasma's job view.
    pub(in crate::service) fn start_with_destination(
        config: &SupervisionConfig,
        title: &str,
        cancel: &CancelHandle,
        destination: Option<JobDestination>,
    ) -> Self {
        let logind = config
            .enable_system_monitors
            .then(|| LogindSleepInhibitor::acquire(&config.monitor_bus))
            .flatten();
        let portal_inhibit = config
            .enable_portal_inhibit
            .then(|| PortalInhibitGuard::acquire_default(title).ok())
            .flatten();
        let job_view = config
            .enable_job_view
            .then(|| {
                JobViewHandle::request_with_destination(
                    &config.job_view_dest,
                    KESTIC_DESKTOP_ENTRY,
                    title,
                    CAPABILITY_KILLABLE,
                    destination,
                )
                .ok()
            })
            .flatten();
        let cancel_guard = job_view.as_ref().map(|jv| {
            let cancel_for_jv = cancel.clone();
            jv.start_cancel_watcher(move || cancel_for_jv.cancel())
        });
        Self {
            cancel_guard,
            job_view,
            _portal_inhibit: portal_inhibit,
            logind,
        }
    }

    /// Stops listening for the job view's cancel button.
    pub(in crate::service) fn stop_cancel_watcher(&mut self) {
        drop(self.cancel_guard.take());
    }

    /// Terminates the Plasma job view if one is active for this run.
    pub(in crate::service) fn terminate_job_view(&mut self, status: RunStatus, summary: &str) {
        if let Some(jv) = self.job_view.take() {
            let code = if status == RunStatus::Ok { 0 } else { 1 };
            let _ = jv.terminate(code, summary);
        }
    }
}

/// Applies the terminal state transition corresponding to `status` on `run`, logging unexpected
/// transition errors under `context`.
pub(in crate::service) fn finish_run_with_status(
    run: &mut Run,
    clock: &dyn Clock,
    status: RunStatus,
    exit_code: Option<i32>,
    error_kind: Option<ErrorKind>,
    interruption_reason: Option<InterruptionReason>,
    context: &str,
) {
    let res = match status {
        RunStatus::Ok => run.finish_ok(clock, exit_code),
        RunStatus::Warning => run.finish_warning(clock, exit_code, error_kind),
        RunStatus::Error => run.finish_error(clock, exit_code, error_kind),
        RunStatus::Cancelled => run.finish_cancelled(clock, exit_code),
        RunStatus::Interrupted => run.finish_interrupted(clock, exit_code, interruption_reason),
        RunStatus::Pending | RunStatus::Running => Ok(()),
    };
    if let Err(err) = res {
        eprintln!("kestic-daemon: unexpected {context} run state transition: {err}");
    }
}

/// Writes redacted timed log lines for `run_id`, returning `None` if writing fails (logging to
/// stderr under `context`).
pub(in crate::service) fn write_run_log_best_effort(
    shared: &Arc<Mutex<DaemonCore>>,
    run_id: &RunId,
    lines: &[String],
    secret_strs: &[&str],
    context: &str,
) -> Option<PathBuf> {
    let guard = shared.lock_unpoisoned();
    match guard.history.write_redacted_log(run_id, lines, secret_strs) {
        Ok(path) => Some(path),
        Err(err) => {
            eprintln!("kestic-daemon: failed to write {context} log for run {run_id}: {err}");
            None
        }
    }
}
