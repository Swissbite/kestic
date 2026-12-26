// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use time::macros::datetime;

fn env(connected: bool, metered: bool, active: &[&str]) -> SystemEnvironment {
    SystemEnvironment {
        network_connected: connected,
        network_metered: metered,
        active_networks: active.iter().map(|s| (*s).to_string()).collect(),
        ..SystemEnvironment::desktop_connected()
    }
}

#[test]
fn should_force_network_probe_handles_wifi_switch_metered_and_debounce() {
    let t0 = datetime!(2026-12-01 10:00:00 UTC);
    let mut last = None;

    // Offline -> online forces probe and records timestamp.
    assert!(should_force_network_probe(
        &env(false, false, &[]),
        &env(true, false, &["Office"]),
        t0,
        &mut last,
    ));
    assert_eq!(last, Some(t0));

    // Rapid Wi-Fi switch within 60 s cooldown is debounced.
    assert!(!should_force_network_probe(
        &env(true, false, &["Office"]),
        &env(true, false, &["Home"]),
        t0 + time::Duration::seconds(30),
        &mut last,
    ));
    assert_eq!(last, Some(t0));

    // Wi-Fi-to-Wi-Fi switch after cooldown forces probe even while staying connected.
    let t1 = t0 + time::Duration::seconds(61);
    assert!(should_force_network_probe(
        &env(true, false, &["Office"]),
        &env(true, false, &["Home"]),
        t1,
        &mut last,
    ));
    assert_eq!(last, Some(t1));

    // Metered transition after cooldown forces probe even while staying connected.
    let t2 = t1 + time::Duration::seconds(61);
    assert!(should_force_network_probe(
        &env(true, true, &["Home"]),
        &env(true, false, &["Home"]),
        t2,
        &mut last,
    ));
    assert_eq!(last, Some(t2));

    // Identical network state does not force probe.
    let t3 = t2 + time::Duration::seconds(61);
    assert!(!should_force_network_probe(
        &env(true, false, &["Home"]),
        &env(true, false, &["Home"]),
        t3,
        &mut last,
    ));

    // Going offline does not force probe.
    assert!(!should_force_network_probe(
        &env(true, false, &["Home"]),
        &env(false, false, &[]),
        t3,
        &mut last,
    ));
}

/// AC-M3-11-2 (#771-1.1): `can_reexec_now` defers while a registered child is live, while a
/// `ResticBinaryGate` read lease is held, or while a restic installation is running, and
/// allows re-exec once a finished installation remains only for status retention.
#[test]
fn ac_771_1_1_reexec_defers_while_live_children_gate_or_installs_active() {
    use kestic_core::restic::install::InstallProgress;

    let dir = tempfile::tempdir().expect("tempdir");
    let cfg = DaemonRunConfig {
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        ..Default::default()
    };
    let mut core = DaemonCore::new(&cfg).expect("daemon core");
    let registry = ChildRegistry::default();
    assert!(can_reexec_now(&core, &registry));

    // Active ResticBinaryGate read lease defers re-exec.
    let gate_lease = ResticBinaryGate::global().read();
    assert!(
        !can_reexec_now(&core, &registry),
        "re-exec must defer while ResticBinaryGate read lease is held"
    );
    drop(gate_lease);
    assert!(can_reexec_now(&core, &registry));

    // Running restic install defers re-exec; finished entry kept for KEEP_FINISHED does not.
    let progress = Arc::new(Mutex::new(InstallProgress::new()));
    core.ephemeral
        .restic_installs
        .insert("inst-1".to_owned(), Arc::clone(&progress));
    assert!(
        !can_reexec_now(&core, &registry),
        "re-exec must defer while restic install is running"
    );
    progress.lock_unpoisoned().cancel(core.clock.now_utc());
    // Still held by a worker Arc clone -> defers until worker drops its Arc.
    assert!(
        !can_reexec_now(&core, &registry),
        "re-exec must defer while install worker still holds progress Arc"
    );
    drop(progress);
    assert!(
        can_reexec_now(&core, &registry),
        "finished restic install retained in map must not permanently block re-exec"
    );

    // Live child in ChildRegistry defers re-exec until reaped.
    let fake_restic = dir.path().join("fake-restic.sh");
    std::fs::write(&fake_restic, "#!/bin/sh\nsleep 5\n").expect("write fake restic");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake_restic, std::fs::Permissions::from_mode(0o755))
            .expect("chmod fake restic");
    }
    let dest = kestic_core::model::Destination::new(
        "Local",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    let cancel = kestic_core::restic::CancelHandle::new();
    let cancel_bg = cancel.clone();
    let fake_restic_bg = fake_restic;
    let clock = Arc::clone(&core.clock);
    let handle = thread::spawn(move || {
        let mut spec = kestic_core::restic::ResticCommandSpec::for_destination(
            fake_restic_bg.clone(),
            &fake_restic_bg,
            &dest,
            vec!["version".to_owned()],
        );
        spec.json_output = false;
        let _ = kestic_core::restic::run_restic(
            &spec,
            &dest,
            None,
            clock.as_ref(),
            Some(&cancel_bg),
            &[],
            |_| {},
        );
    });
    kestic_test_support::wait::wait_until_within(
        Duration::from_secs(5),
        "child registered in ChildRegistry",
        || ChildRegistry::global().live_count() > 0,
    );
    assert!(
        !can_reexec_now(&core, ChildRegistry::global()),
        "re-exec must defer while ChildRegistry::global().live_count() > 0"
    );
    cancel.cancel();
    handle.join().expect("join fake restic thread");
    assert_eq!(ChildRegistry::global().live_count(), 0);
    assert!(can_reexec_now(&core, ChildRegistry::global()));
}

#[test]
fn scheduler_tick_interval_defaults_and_clamping() {
    let defaults = DaemonRunConfig::default();
    assert_eq!(defaults.scheduler_tick_interval, Duration::from_secs(1));
    assert!(defaults.scheduler_tick_counter.is_none());
    assert_eq!(
        effective_tick_interval(Duration::ZERO),
        Duration::from_millis(1)
    );
    assert_eq!(
        effective_tick_interval(Duration::from_nanos(100)),
        Duration::from_millis(1)
    );
    assert_eq!(
        effective_tick_interval(Duration::from_millis(100)),
        Duration::from_millis(100)
    );
    assert_eq!(
        event_loop_step_wait(true, Duration::from_millis(10)),
        Duration::from_millis(10)
    );
    assert_eq!(
        event_loop_step_wait(false, Duration::from_millis(10)),
        Duration::from_millis(10)
    );
    assert_eq!(
        event_loop_step_wait(true, Duration::from_millis(100)),
        Duration::from_millis(25)
    );
    assert_eq!(
        event_loop_step_wait(false, Duration::from_millis(100)),
        Duration::from_millis(50)
    );
}
