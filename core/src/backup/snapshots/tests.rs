// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{Priority, SnapshotListAccess, run_reading, run_streaming_at};
use crate::backup::BackupRunError;
use crate::clock::FakeClock;
use crate::model::{Destination, DestinationKind};
use crate::provider::ResolvedRestic;
use crate::restic::CancelHandle;
use crate::secrets::InMemorySecretStore;

/// A restic call cancelled before it starts spawns no process: with a restic binary that
/// does not exist, it ends as cancelled, not with the error of a failed start.
#[test]
fn cancelled_call_starts_no_restic() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let resolved = ResolvedRestic {
        binary: tmp.path().join("no-such-restic"),
        version: semver::Version::new(0, 18, 0),
    };
    let dest = Destination::new(
        "NAS",
        DestinationKind::Local {
            path: tmp.path().join("repo"),
        },
    )
    .expect("dest");
    let store = InMemorySecretStore::default();
    let clock = FakeClock::new(time::macros::datetime!(2026-11-15 14:32:00 UTC));
    let kestic_bin = tmp.path().join("kestic");
    let access = SnapshotListAccess {
        destination: &dest,
        resolved: &resolved,
        kestic_binary: &kestic_bin,
        secret_store: &store,
        clock: &clock,
        extra_env: &[],
        runtime_dir: Some(kestic_test_support::runtime_dir::private_runtime_dir()),
        ssh_config: None,
    };
    let cancel = CancelHandle::new();
    cancel.cancel();
    let streamed = run_streaming_at(
        &access,
        vec!["version".to_string()],
        Priority::Low,
        Some(&cancel),
        &mut |_| {},
    );
    assert!(
        matches!(streamed, Err(BackupRunError::Cancelled)),
        "streaming: {:?}",
        streamed.map(|r| r.exit_code)
    );
    let read = run_reading(
        &access,
        vec!["version".to_string()],
        Some(&cancel),
        &mut |_| {},
    );
    assert!(
        matches!(read, Err(BackupRunError::Cancelled)),
        "reading: {:?}",
        read.map(|r| r.exit_code)
    );
}
