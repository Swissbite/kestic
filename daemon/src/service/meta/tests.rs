// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::service::state::DaemonRunConfig;
use kestic_core::model::DestinationKind;
use std::sync::atomic::Ordering;

/// AC-M1-12-3: when `shutdown_flag` is set, `MetaDispatchGuard::drop` clears
/// `meta_dispatching` and exits without calling `state_publication()`.
#[test]
fn ac_m1_12_3_meta_dispatch_guard_clears_claim_and_bails_when_stopping() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        ..Default::default()
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    core.config.destinations.push(dest.clone());
    let shared = Arc::new(Mutex::new(core));
    let dispatch_guard = {
        let mut guard = shared.lock_unpoisoned();
        let dg = MetaDispatchGuard::acquire(&mut guard, &shared, dest.id.clone());
        guard.shutdown_flag.store(true, Ordering::SeqCst);
        dg
    };
    drop(dispatch_guard);
    assert!(
        !shared
            .lock_unpoisoned()
            .claims
            .meta_dispatching
            .contains(&dest.id),
        "meta_dispatching must still be cleared on drop while stopping"
    );
}

/// AC-M9-706-3: `execute_recheck_listing` and `probe_and_apply_removable_for_meta` abort before
/// invoking `restic` on a UUID-mismatched removable drive, record `dest_uuid_mismatch`,
/// preserve `availability.detail`, re-queue `recheck_due`, and clear `meta_dispatching`.
#[test]
fn ac_m9_706_3_recheck_listing_aborts_on_uuid_mismatch_without_restic() {
    use crate::removable_drives::probe_local_destination;
    use kestic_core::clock::SystemClock;
    use kestic_core::model::{Backup, Source};
    use kestic_core::mount::MountInspector;
    use kestic_core::secrets::{InMemorySecretStore, SecretStore};
    use std::path::Path;

    struct MismatchMountInspector {
        mount_point: String,
    }

    impl MountInspector for MismatchMountInspector {
        fn read_mountinfo(&self) -> std::io::Result<String> {
            Ok(format!(
                "100 1 8:17 / {} rw,relatime shared:1 - ext4 /dev/sdb1 rw\n",
                self.mount_point
            ))
        }

        fn fs_uuid_for_device(
            &self,
            _mount_source: &str,
            _major_minor: &str,
        ) -> Option<(String, Option<String>)> {
            Some((
                "uuid-foreign-recheck".to_string(),
                Some("Decoy".to_string()),
            ))
        }
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let mount_dir = dir.path().join("media/Drive");
    let repo_dir = mount_dir.join("repo");
    let src_dir = dir.path().join("src");
    let marker = dir.path().join("restic-ran");
    let fake_restic = dir.path().join("fake-restic");
    std::fs::create_dir_all(&repo_dir).expect("mkdir repo");
    std::fs::create_dir_all(&src_dir).expect("mkdir src");
    std::fs::write(
        &fake_restic,
        format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
    )
    .expect("write fake restic");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&fake_restic).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&fake_restic, perms).expect("chmod");
    }

    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        ..Default::default()
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    let inspector = MismatchMountInspector {
        mount_point: mount_dir.to_string_lossy().into_owned(),
    };
    let mut dest =
        Destination::new("USB", DestinationKind::Local { path: repo_dir }).expect("dest");
    dest.is_removable = true;
    dest.fs_uuid = Some("uuid-expected-recheck".to_string());
    dest.mount_relative_path = Some(std::path::PathBuf::from("repo"));
    let backup = Backup::new("Photos", Source::folder(src_dir), dest.id.clone()).expect("bk");
    core.config.destinations.push(dest.clone());
    core.config.backups.push(backup.clone());
    let shared = Arc::new(Mutex::new(core));
    let dispatch_guard = {
        let mut guard = shared.lock_unpoisoned();
        MetaDispatchGuard::acquire(&mut guard, &shared, dest.id.clone())
    };
    let probe = probe_local_destination(&dest, None, &inspector, 1_700_000_000);
    let unreachable = {
        let mut guard = shared.lock_unpoisoned();
        let now = guard.clock.now_utc();
        let (_notices, unreachable) =
            apply_single_removable_probe(&mut guard, &dest.id, probe, now, false);
        unreachable.is_some()
    };
    assert!(unreachable, "mismatch probe must report unreachable");

    let resolved =
        kestic_core::provider::resolved_from_report(&fake_restic.to_string_lossy(), "0.20.0")
            .expect("resolved");
    let clock = SystemClock;
    let secrets = InMemorySecretStore::default();
    let runtime = ResticRuntime {
        resolved: &resolved,
        kestic_binary: Path::new("/bin/false"),
        secret_store: &secrets as &dyn SecretStore,
        clock: &clock,
        ssh_config: None,
        cache_dir: None,
        runtime_dir: None,
    };
    execute_recheck_listing(
        &shared,
        &backup.id,
        &dest,
        &runtime,
        dispatch_guard,
        false,
        unreachable,
    );

    assert!(!marker.exists(), "restic must not run on UUID mismatch");
    let guard = shared.lock_unpoisoned();
    assert!(!guard.claims.meta_dispatching.contains(&dest.id));
    assert!(guard.probes.dest_uuid_mismatch.contains(&dest.id));
    assert!(
        guard
            .meta
            .recheck_due
            .contains(&(backup.id, dest.id.clone())),
        "unreachable recheck must remain queued in recheck_due"
    );
    let avail = guard
        .probes
        .dest_availability
        .get(&dest.id)
        .expect("availability recorded");
    assert!(!avail.reachable);
    assert!(avail.detail.is_some());
}
