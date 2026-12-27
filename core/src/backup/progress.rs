// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Turns the `status` lines of `restic backup --json` into progress that does not jump
//! (`docs/spec/restic-integration.md` «Fortschritt beim Sichern»).
//!
//! restic finds files and backs them up at the same time, so `total_bytes` grows during the
//! run and `percent_done` can fall. The scan is over once restic sends `seconds_remaining`;
//! only then the percentage is valid. Until then the run is in phase `scanning` and shows the
//! amount looked through instead of a percentage.

use crate::restic::ResticStatusMessage;
use kestic_i18n::codes::RunProgressPhase;

/// Progress of a running backup as shown to the user.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BackupProgress {
    pub phase: RunProgressPhase,
    /// 0–100; 0 while scanning, never falls once the scan is finished.
    pub percent_done: f64,
    /// Bytes looked through so far.
    pub bytes_done: u64,
    /// Total bytes; 0 while scanning (the total still grows).
    pub total_bytes: u64,
    /// Files looked through so far.
    pub files_done: u64,
    /// Bytes per second after the scan; 0 while scanning or when unknown.
    pub speed_bps: u64,
    /// Seconds left after the scan; `None` when restic does not know.
    pub seconds_remaining: Option<u64>,
}

/// Keeps the phase and the highest percentage shown across the `status` lines of one run.
#[derive(Debug, Clone, Default)]
pub struct BackupProgressTracker {
    phase: RunProgressPhase,
    shown_percent: f64,
}

impl BackupProgressTracker {
    /// Tracker for a new run (phase `scanning`).
    pub fn new() -> Self {
        Self::default()
    }

    /// Current phase.
    #[cfg(test)]
    fn phase(&self) -> RunProgressPhase {
        self.phase
    }

    /// Progress for one `status` line.
    pub fn update(&mut self, status: &ResticStatusMessage) -> BackupProgress {
        let seconds_remaining = status.seconds_remaining.filter(|s| *s > 0);
        if seconds_remaining.is_some() {
            self.phase = RunProgressPhase::ScanFinished;
        }
        let bytes_done = status.bytes_done.unwrap_or(0);
        let files_done = status.files_done.unwrap_or(0);
        match self.phase {
            RunProgressPhase::Scanning => BackupProgress {
                phase: RunProgressPhase::Scanning,
                bytes_done,
                files_done,
                ..BackupProgress::default()
            },
            RunProgressPhase::ScanFinished => {
                let percent = (status.percent_done * 100.0).clamp(0.0, 100.0);
                self.shown_percent = self.shown_percent.max(percent);
                let total_bytes = status.total_bytes.unwrap_or(0);
                let speed_bps = match seconds_remaining {
                    Some(sr) => {
                        let remaining = total_bytes.saturating_sub(bytes_done);
                        if remaining > 0 {
                            (remaining / sr).max(1)
                        } else {
                            0
                        }
                    }
                    None => 0,
                };
                BackupProgress {
                    phase: RunProgressPhase::ScanFinished,
                    percent_done: self.shown_percent,
                    bytes_done,
                    total_bytes,
                    files_done,
                    speed_bps,
                    seconds_remaining,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
