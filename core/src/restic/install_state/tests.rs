// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-01 12:00:00 UTC);

fn observer() -> (Arc<Mutex<InstallProgress>>, InstallProgressObserver) {
    let progress = Arc::new(Mutex::new(InstallProgress::new()));
    let observer = InstallProgressObserver::new(Arc::clone(&progress));
    (progress, observer)
}

/// A cancel before the `rename` wins: the installation must not replace the binary.
#[test]
fn cancel_before_replace_stops_the_replacement() {
    let (progress, observer) = observer();
    observer.phase(ResticInstallPhase::WaitingForRuns);
    // (a) the cancel takes effect
    assert!(progress.lock_unpoisoned().cancel(START));
    // (b) the worker may no longer replace
    assert!(observer.cancelled());
    assert!(!observer.begin_replace());
    // (c) its late result keeps the state cancelled
    progress.lock_unpoisoned().finish(
        Ok(InstallOutcome::Installed(
            "0.99.0".parse().expect("version"),
        )),
        START,
    );
    assert_eq!(
        progress.lock_unpoisoned().snapshot().state,
        InstallState::Cancelled
    );
}

/// A cancel that arrives once the binary is being replaced comes too late; the installation
/// ends as done.
#[test]
fn cancel_during_replace_comes_too_late() {
    let (progress, observer) = observer();
    assert!(observer.begin_replace());
    // (a) refused
    assert!(!progress.lock_unpoisoned().cancel(START));
    // (b) the result counts
    progress.lock_unpoisoned().finish(
        Ok(InstallOutcome::Installed(
            "0.99.0".parse().expect("version"),
        )),
        START,
    );
    let snap = progress.lock_unpoisoned().snapshot();
    assert_eq!(snap.state, InstallState::Done);
    assert_eq!(snap.outcome, Some(ResticInstallOutcome::Installed));
    assert_eq!(snap.phase, ResticInstallPhase::Replacing);
}

/// A finished installation stays readable for ten minutes after its end, however long it ran;
/// a running one never expires.
#[test]
fn finished_installs_expire_ten_minutes_after_their_end() {
    let mut progress = InstallProgress::new();
    // (a) running: no expiry
    assert!(!progress.expired(START + time::Duration::hours(5)));
    let end = START + time::Duration::hours(5);
    progress.finish(Err(InstallError::Network("offline".to_string())), end);
    // (b) readable until just before ten minutes after the end
    assert!(!progress.expired(end + time::Duration::seconds(599)));
    // (c) gone after
    assert!(progress.expired(end + KEEP_FINISHED));
    let snap = progress.snapshot();
    assert_eq!(snap.state, InstallState::Error);
    assert_eq!(snap.error_kind, Some(ResticInstallCode::Network));
    assert_eq!(snap.error_detail.as_deref(), Some("offline"));
}

#[test]
fn downloading_phase_resets_byte_counters_and_finish_unexpected_fails_running() {
    let mut progress = InstallProgress::new();
    progress.set_bytes(42, Some(100));
    progress.set_phase(ResticInstallPhase::Downloading);
    let snap = progress.snapshot();
    assert_eq!(snap.bytes_done, 0);
    assert_eq!(snap.total_bytes, None);

    progress.finish_unexpected(START);
    let snap = progress.snapshot();
    assert_eq!(snap.state, InstallState::Error);
    assert_eq!(snap.error_kind, Some(ResticInstallCode::WriteFailed));
    assert_eq!(
        snap.error_detail.as_deref(),
        Some("the installation ended unexpectedly")
    );
}
