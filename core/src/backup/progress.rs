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
mod tests {
    use super::*;

    fn status(percent: f64, remaining: Option<u64>) -> ResticStatusMessage {
        ResticStatusMessage {
            percent_done: percent,
            bytes_done: Some(10),
            total_bytes: Some(20),
            files_done: Some(3),
            seconds_elapsed: Some(2),
            seconds_remaining: remaining,
            ..ResticStatusMessage::default()
        }
    }

    #[test]
    fn zero_seconds_remaining_does_not_end_the_scan() {
        let mut t = BackupProgressTracker::new();
        let p = t.update(&status(0.5, Some(0)));
        assert_eq!(p.phase, RunProgressPhase::Scanning);
        assert_eq!(p.percent_done, 0.0);
        assert_eq!(p.total_bytes, 0);
        assert_eq!(p.speed_bps, 0);
    }

    #[test]
    fn scan_stays_finished_without_seconds_remaining() {
        let mut t = BackupProgressTracker::new();
        t.update(&status(0.5, Some(3)));
        let p = t.update(&status(0.6, None));
        assert_eq!(t.phase(), RunProgressPhase::ScanFinished);
        assert_eq!(p.percent_done, 60.0);
        assert_eq!(p.seconds_remaining, None);
    }

    #[test]
    fn percent_above_one_is_capped_at_hundred() {
        let mut t = BackupProgressTracker::new();
        let p = t.update(&status(1.2, Some(1)));
        assert_eq!(p.percent_done, 100.0);
    }

    #[test]
    fn speed_in_scan_finished_matches_seconds_remaining() {
        // #569 AC (a)
        let mut t = BackupProgressTracker::new();
        let st = ResticStatusMessage {
            percent_done: 0.5,
            bytes_done: Some(10),
            total_bytes: Some(20),
            files_done: Some(3),
            seconds_elapsed: Some(2),
            seconds_remaining: Some(4),
            ..ResticStatusMessage::default()
        };
        let p = t.update(&st);
        assert_eq!(p.speed_bps, 2);
        assert_eq!(p.seconds_remaining, Some(4));
        assert_eq!(p.total_bytes, 20);

        // Sub-1 B/s remaining rate clamps to >= 1 when remaining bytes > 0.
        let tiny = ResticStatusMessage {
            percent_done: 0.9,
            bytes_done: Some(95),
            total_bytes: Some(100),
            files_done: Some(3),
            seconds_elapsed: Some(1),
            seconds_remaining: Some(10),
            ..ResticStatusMessage::default()
        };
        let p_tiny = t.update(&tiny);
        assert_eq!(p_tiny.speed_bps, 1);
    }

    #[test]
    fn speed_reflects_slowdown_after_fast_initial_scan() {
        // #569 AC (a): fast initial scan of unchanged files followed by slow upload.
        let mut t = BackupProgressTracker::new();
        let fast_scan = ResticStatusMessage {
            percent_done: 0.54,
            bytes_done: Some(29_900_000_000),
            total_bytes: Some(55_100_000_000),
            files_done: Some(100_000),
            seconds_elapsed: Some(180),
            seconds_remaining: Some(520),
            ..ResticStatusMessage::default()
        };
        let p = t.update(&fast_scan);
        let remaining_bytes = 55_100_000_000_u64 - 29_900_000_000_u64;
        let expected_speed = remaining_bytes / 520;
        assert_eq!(p.speed_bps, expected_speed);
        let plasma_eta = remaining_bytes / p.speed_bps;
        assert!((519..=521).contains(&plasma_eta));
    }

    #[test]
    fn speed_is_zero_when_seconds_remaining_is_none_or_no_bytes_remain() {
        // #569 AC (b): ScanFinished with seconds_remaining = None -> speed_bps = 0.
        let mut t = BackupProgressTracker::new();
        t.update(&status(0.5, Some(4)));
        let p_none = t.update(&status(0.9, None));
        assert_eq!(p_none.phase, RunProgressPhase::ScanFinished);
        assert_eq!(p_none.speed_bps, 0);
        assert_eq!(p_none.seconds_remaining, None);

        // Some(0) in ScanFinished is also treated as unknown -> speed_bps = 0.
        let p_zero = t.update(&status(0.95, Some(0)));
        assert_eq!(p_zero.phase, RunProgressPhase::ScanFinished);
        assert_eq!(p_zero.speed_bps, 0);
        assert_eq!(p_zero.seconds_remaining, None);

        // Also 0 when total_bytes <= bytes_done (no remaining bytes) even if seconds_remaining > 0.
        let done = ResticStatusMessage {
            percent_done: 1.0,
            bytes_done: Some(25),
            total_bytes: Some(20),
            files_done: Some(3),
            seconds_elapsed: Some(2),
            seconds_remaining: Some(3),
            ..ResticStatusMessage::default()
        };
        let p_done = t.update(&done);
        assert_eq!(p_done.speed_bps, 0);
    }
}
