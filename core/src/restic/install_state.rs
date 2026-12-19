// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! State machine tracking the progress, cancellation, completion, and expiry of an app-managed
//! restic installation.

use crate::restic::install::{InstallObserver, InstallOutcome};
use crate::restic::release::InstallError;
pub use crate::snapshot::query_list::QueryState as InstallState;
use crate::sync::LockUnpoisoned;
use kestic_i18n::codes::{ResticInstallCode, ResticInstallOutcome, ResticInstallPhase};
use std::sync::{Arc, Mutex};
use time::OffsetDateTime;

/// How long a finished installation stays readable.
pub const KEEP_FINISHED: time::Duration = time::Duration::minutes(10);

/// Copy of [`InstallProgress`] suitable for building wire DTOs without holding a mutex.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallStatusSnapshot {
    pub state: InstallState,
    pub phase: ResticInstallPhase,
    pub version: Option<String>,
    pub bytes_done: u64,
    pub total_bytes: Option<u64>,
    pub outcome: Option<ResticInstallOutcome>,
    pub error_kind: Option<ResticInstallCode>,
    pub error_detail: Option<String>,
}

/// What an installation reported so far.
#[derive(Debug)]
pub struct InstallProgress {
    state: InstallState,
    phase: ResticInstallPhase,
    version: Option<String>,
    bytes_done: u64,
    total_bytes: Option<u64>,
    outcome: Option<ResticInstallOutcome>,
    error: Option<(ResticInstallCode, String)>,
    finished_at: Option<OffsetDateTime>,
}

impl Default for InstallProgress {
    fn default() -> Self {
        Self::new()
    }
}

impl InstallProgress {
    pub fn new() -> Self {
        Self {
            state: InstallState::Running,
            phase: ResticInstallPhase::FetchingRelease,
            version: None,
            bytes_done: 0,
            total_bytes: None,
            outcome: None,
            error: None,
            finished_at: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.state == InstallState::Running
    }

    pub fn snapshot(&self) -> InstallStatusSnapshot {
        InstallStatusSnapshot {
            state: self.state,
            phase: self.phase,
            version: self.version.clone(),
            bytes_done: self.bytes_done,
            total_bytes: self.total_bytes,
            outcome: self.outcome,
            error_kind: self.error.as_ref().map(|(code, _)| *code),
            error_detail: self.error.as_ref().map(|(_, detail)| detail.clone()),
        }
    }

    pub fn expired(&self, now: OffsetDateTime) -> bool {
        self.finished_at
            .is_some_and(|finished| now >= finished + KEEP_FINISHED)
    }

    /// Stops a running installation unless it already replaces the binary; true if it stopped.
    pub fn cancel(&mut self, now: OffsetDateTime) -> bool {
        if self.state != InstallState::Running || self.phase == ResticInstallPhase::Replacing {
            return false;
        }
        self.state = InstallState::Cancelled;
        self.finished_at = Some(now);
        true
    }

    /// Records the worker's result, unless the installation was cancelled meanwhile.
    pub fn finish(&mut self, result: Result<InstallOutcome, InstallError>, now: OffsetDateTime) {
        if self.state != InstallState::Running {
            return;
        }
        match result {
            Ok(InstallOutcome::Installed(version)) => {
                self.state = InstallState::Done;
                self.outcome = Some(ResticInstallOutcome::Installed);
                self.version = Some(version.to_string());
            }
            Ok(InstallOutcome::AlreadyCurrent(version)) => {
                self.state = InstallState::Done;
                self.outcome = Some(ResticInstallOutcome::AlreadyCurrent);
                self.version = Some(version.to_string());
            }
            Err(err) => match err.code() {
                Some(code) => {
                    self.state = InstallState::Error;
                    self.error = Some((code, err.detail()));
                }
                None => self.state = InstallState::Cancelled,
            },
        }
        self.finished_at = Some(now);
    }

    /// Marks a still-running installation as failed when its worker ended without a result.
    pub fn finish_unexpected(&mut self, now: OffsetDateTime) {
        if self.is_running() {
            self.finish(
                Err(InstallError::WriteFailed(
                    "the installation ended unexpectedly".to_string(),
                )),
                now,
            );
        }
    }

    pub fn set_phase(&mut self, phase: ResticInstallPhase) {
        if self.state == InstallState::Running {
            self.phase = phase;
            if phase == ResticInstallPhase::Downloading {
                self.bytes_done = 0;
                self.total_bytes = None;
            }
        }
    }

    pub fn set_version(&mut self, version: &str) {
        self.version = Some(version.to_string());
    }

    pub fn set_bytes(&mut self, done: u64, total: Option<u64>) {
        self.bytes_done = done;
        self.total_bytes = total;
    }

    pub fn begin_replace(&mut self) -> bool {
        if self.state != InstallState::Running {
            return false;
        }
        self.phase = ResticInstallPhase::Replacing;
        true
    }
}

/// Reports an installer worker's progress into its [`InstallProgress`].
pub struct InstallProgressObserver {
    progress: Arc<Mutex<InstallProgress>>,
}

impl InstallProgressObserver {
    pub fn new(progress: Arc<Mutex<InstallProgress>>) -> Self {
        Self { progress }
    }
}

impl InstallObserver for InstallProgressObserver {
    fn phase(&self, phase: ResticInstallPhase) {
        self.progress.lock_unpoisoned().set_phase(phase);
    }

    fn version(&self, version: &str) {
        self.progress.lock_unpoisoned().set_version(version);
    }

    fn bytes(&self, done: u64, total: Option<u64>) {
        self.progress.lock_unpoisoned().set_bytes(done, total);
    }

    fn cancelled(&self) -> bool {
        !self.progress.lock_unpoisoned().is_running()
    }

    fn begin_replace(&self) -> bool {
        self.progress.lock_unpoisoned().begin_replace()
    }
}

#[cfg(test)]
mod tests;
