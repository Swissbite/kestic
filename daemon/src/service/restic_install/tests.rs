// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_i18n::codes::ResticInstallCode;
use time::OffsetDateTime;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-01 12:00:00 UTC);

/// A worker that ends without a result leaves an error, so a new installation can start.
#[test]
fn worker_without_result_ends_as_error() {
    let progress = Arc::new(Mutex::new(InstallProgress::new()));
    let clock: Arc<dyn Clock> = Arc::new(kestic_core::clock::FakeClock::new(START));
    let worker = {
        let progress = Arc::clone(&progress);
        thread::spawn(move || {
            let _guard = FinishGuard { progress, clock };
            panic!("worker fails");
        })
    };
    assert!(worker.join().is_err());
    let dto = install_status_dto(&progress.lock_unpoisoned());
    assert_eq!(dto.state, "error");
    assert_eq!(dto.error_kind, Some(ResticInstallCode::WriteFailed));
}

/// The sweep removes what an interrupted installation left, but only once. The start of the
/// daemon and the first `StartResticInstall` both call it under the `DaemonCore` lock, in either
/// order: the first call removes the leftover, and the temp file the installation writes after
/// its call survives the second one.
#[test]
fn leftover_sweep_runs_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let old = dir.path().join(".restic-download-0a1b");
    std::fs::write(&old, b"partial").expect("old temp file");
    let mut sweep = LeftoverSweep::default();
    sweep.run_once(Some(dir.path()));
    // (a) the leftover is gone
    assert!(!old.exists());

    let running = dir.path().join(".restic-download-2c3d");
    std::fs::write(&running, b"downloading").expect("temp file of a running installation");
    sweep.run_once(Some(dir.path()));
    // (b) the second call leaves the running installation alone
    assert!(running.exists());
}

/// What the settings show in German for a failed installation: the translated sentence of its
/// code and, under «Details», the raw detail.
fn german_details(err: InstallError) -> (String, String) {
    let mut progress = InstallProgress::new();
    progress.finish(Err(err), START);
    let dto = install_status_dto(&progress);
    let german = kestic_test_support::po::translations(&kestic_test_support::po::catalog(
        &kestic_test_support::workspace::workspace_root(),
    ));
    let msgid = dto.error_kind.expect("error code").message().msgid;
    (
        german.get(msgid).expect("German translation").clone(),
        dto.error_detail.unwrap_or_default(),
    )
}

/// AC-M6-30-4 (a): the German details of a failed restic download hold the translated sentence
/// and the raw text, none of Kestic's English sentences around it.
#[test]
fn ac_m6_30_4_install_error_details_are_raw_text_de() {
    // (a) the two errors of the review, as a German text snapshot
    assert_eq!(
        german_details(InstallError::Network(
            "https://api.github.com/repos/restic/restic/releases/latest: connection refused"
                .to_string()
        )),
        (
            "restic konnte nicht heruntergeladen werden. Prüfen Sie die Internetverbindung und \
             versuchen Sie es erneut."
                .to_string(),
            "https://api.github.com/repos/restic/restic/releases/latest: connection refused"
                .to_string()
        )
    );
    assert_eq!(
        german_details(InstallError::SignatureInvalid(
            "[GNUPG:] BADSIG 4F30B1D8 restic".to_string()
        )),
        (
            "Die Signatur des restic-Release ist nicht gültig. Es wurde nichts installiert."
                .to_string(),
            "[GNUPG:] BADSIG 4F30B1D8 restic".to_string()
        )
    );
    // (a) every other error: only its raw part, never the English sentence of its `Display`
    let raw = |text: &str| text.to_string();
    for (err, detail) in [
        (
            InstallError::HostNotAllowed(raw("https://evil.example/x")),
            "https://evil.example/x",
        ),
        (InstallError::AssetMissing(raw("SHA256SUMS")), "SHA256SUMS"),
        (
            InstallError::UnsupportedArchitecture(raw("riscv64")),
            "riscv64",
        ),
        (InstallError::GpgvMissing, ""),
        (
            InstallError::ChecksumMismatch(raw("restic_0.99.0_linux_amd64.bz2")),
            "restic_0.99.0_linux_amd64.bz2",
        ),
        (
            InstallError::VersionMismatch {
                expected: raw("0.99.0"),
                found: raw("0.98.0"),
            },
            "0.98.0 ≠ 0.99.0",
        ),
        (
            InstallError::TooOld {
                found: raw("0.17.3"),
                min: raw("0.18.0"),
            },
            "0.17.3 < 0.18.0",
        ),
        (
            InstallError::OlderThanInstalled {
                release: raw("0.18.0"),
                installed: raw("0.18.1"),
            },
            "0.18.0 < 0.18.1",
        ),
        (
            InstallError::WriteFailed(raw("No space left on device (os error 28)")),
            "No space left on device (os error 28)",
        ),
    ] {
        let english = err.to_string();
        let (sentence, shown) = german_details(err);
        assert!(!sentence.is_empty(), "German sentence for {english}");
        assert_eq!(shown, detail, "detail of «{english}»");
    }
}
