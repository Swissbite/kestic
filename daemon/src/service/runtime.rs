// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Daemon runtime loop (`run_daemon`), system monitor event handling, and tray action dispatch.

use super::backup::runner::start_backup_async;
use super::destination::availability::{
    apply_removable_probe_results, dispatch_uuid_mismatch_notices, drain_queued_backups_async,
    refresh_availability_unlocked, trigger_background_availability_probe,
};
use super::destination::connect::prune_expired_offers_locked;
use super::maintenance::start_all_backups_async;
use super::removable::probe_matches_current_dest;
use super::restore::runner;
use super::schedule::tick_scheduler_async;
use super::shutdown::{stop_after_confirm_quit, stop_after_signal, stop_requested};
use super::state::{
    AVAILABILITY_CACHE_TTL_SECS, DaemonCore, DaemonOutcome, DaemonRunConfig, Interruption,
};
use crate::binary_watch::{BinaryIdentity, BinaryStatus};
use crate::dbus_api::KESTIC_BUS_NAME;
use crate::dbus_server::{
    close_after_pending_replies, emit_quit_confirmation_requested, emit_show_about_requested,
    emit_show_backup_requested, emit_show_restore_requested, emit_show_run_requested,
    emit_show_window_requested, emit_toggle_window_requested, start_dbus_server,
};
use crate::i18n::{i18n, tr_text};
use crate::monitors::{SystemMonitorEvent, SystemMonitorHandle, read_system_environment};
use crate::notifications::{KesticEvent, send_configured_notification};
use crate::removable_drives::{list_removable_drives_optional, probe_local_destination};
use crate::single_instance::{InstanceAcquire, SingleInstanceLock};
use crate::tray::{KesticTrayState, TrayAction, TrayHandle};
use kestic_core::keys::files::KeyRuntimeDir;
use kestic_core::model::{BackupId, DestinationKind};
use kestic_core::mount::{check_source_status_with, current_home_dir};
use kestic_core::process::child_registry::ChildRegistry;
use kestic_core::process::hardening;
use kestic_core::restic::gate::ResticBinaryGate;
use kestic_core::schedule::scheduler::SystemEnvironment;
use kestic_core::sync::LockUnpoisoned;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use std::{env, fs, thread};
use zbus::Connection;

/// How long the shutdown waits for replies still under way before it leaves the connection.
const PENDING_REPLY_LIMIT: Duration = Duration::from_secs(2);
/// How long re-exec waits for any racing child processes to finish after closing the registry.
const REEXEC_DRAIN_DEADLINE: Duration = Duration::from_secs(10);
/// Short reap grace after `SIGKILL` during re-exec drain.
const REEXEC_REAP_GRACE: Duration = Duration::from_millis(1500);
const REEXEC_DRAIN_POLL: Duration = Duration::from_millis(25);
const HOUSEKEEPING_INTERVAL: Duration = Duration::from_secs(1);

fn effective_tick_interval(configured: Duration) -> Duration {
    configured.max(Duration::from_millis(1))
}

fn event_loop_step_wait(has_monitors_or_watch: bool, tick_interval: Duration) -> Duration {
    let base = if has_monitors_or_watch {
        Duration::from_millis(25)
    } else {
        Duration::from_millis(50)
    };
    base.min(tick_interval)
}

fn increment_tick_counter(config: &DaemonRunConfig) {
    if let Some(counter) = &config.scheduler_tick_counter {
        counter.fetch_add(1, Ordering::SeqCst);
    }
}

/// Whether the daemon has zero active work, zero running restic installations, zero
/// `ResticBinaryGate` read leases, and zero live registered child processes, so binary-replacement
/// re-exec will not destroy `kestic-spawner` underneath live children.
fn can_reexec_now(core: &DaemonCore, registry: &ChildRegistry) -> bool {
    !core.claims.has_any_active_work()
        && !core.has_active_restic_install()
        && ResticBinaryGate::global().readers() == 0
        && registry.live_count() == 0
}

/// Closes `registry` and drains any racing child processes before `cmd.exec()` replaces the
/// daemon process image (destroying `kestic-spawner`).
fn drain_children_before_reexec(core: &Arc<Mutex<DaemonCore>>, registry: &ChildRegistry) {
    registry.close();
    let deadline = Instant::now() + REEXEC_DRAIN_DEADLINE;
    let mut idle = false;
    loop {
        if registry.live_count() == 0
            && !core.lock_unpoisoned().claims.has_in_flight_runs_or_claims()
        {
            idle = true;
            break;
        }
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        thread::sleep(REEXEC_DRAIN_POLL.min(deadline - now));
    }
    if !idle {
        let killed = registry.kill_remaining();
        eprintln!(
            "kestic-daemon: child processes remained before re-exec; killed {killed} process(es)"
        );
        let reap_end = Instant::now() + REEXEC_REAP_GRACE;
        while registry.live_count() > 0 && Instant::now() < reap_end {
            thread::sleep(
                REEXEC_DRAIN_POLL.min(reap_end.saturating_duration_since(Instant::now())),
            );
        }
    }
}

/// Runs the Kestic daemon service loop (`SingleInstanceLock` + `net.daester.Kestic1` + `TrayHandle`).
pub fn run_daemon(config: &DaemonRunConfig) -> Result<DaemonOutcome, String> {
    // Passphrases and new passwords pass through this process during key flows.
    if let Err(e) = hardening::harden_process() {
        eprintln!("kestic-daemon: could not protect the process memory: {e}");
    }
    let core = Arc::new(Mutex::new(DaemonCore::new(config)?));
    // `SIGTERM` during the start: nothing runs yet, so there is nothing to stop.
    if stop_requested(config.stop_signal.as_ref()) {
        eprintln!("kestic-daemon: SIGTERM before the start completed; exiting");
        return Ok(DaemonOutcome::RanAndStopped);
    }
    let (quit_tx, quit_rx) = mpsc::channel();
    let (action_tx, action_rx) = mpsc::channel();

    {
        let mut guard = core.lock_unpoisoned();
        guard.quit_tx = Some(quit_tx.clone());
    }

    let lock = match start_dbus_server(&config.bus_name, Arc::clone(&core))? {
        InstanceAcquire::Acquired(lock) => lock,
        InstanceAcquire::AlreadyRunning => return Ok(DaemonOutcome::AlreadyRunning),
    };
    // Only the daemon that holds the bus name installs restic, so what an earlier one left
    // behind can go; a daemon that lost the name must not touch a running installation.
    super::restic_install::remove_install_leftovers(&core);
    // Likewise only the name-holding daemon looks at the key-flow files of an earlier one.
    super::recovery_kit::inspect_key_flow_files(&core);
    super::restore::mount::cleanup_orphaned_mounts_on_startup(&core.lock_unpoisoned());

    eprintln!(
        "{}",
        crate::startup_line(&crate::log_label(), std::process::id())
    );

    let conn = lock.connection().clone();
    let (_, initial_tray_state) = {
        let mut guard = core.lock_unpoisoned();
        guard.conn = Some(conn.clone());
        guard.build_state_and_tray()
    };

    let core_for_about = Arc::downgrade(&core);
    // Opening the menu shows the cached availability at once; a check that is due runs in the
    // background and publishes its result, which updates the open menu.
    let about_to_show_hook: Arc<dyn Fn() -> Option<KesticTrayState> + Send + Sync> =
        Arc::new(move || {
            let core_for_about = core_for_about.upgrade()?;
            if core_for_about.lock_unpoisoned().stopping() {
                return None;
            }
            super::restore::mount::reap_dead_mounts(&core_for_about);
            trigger_background_availability_probe(Arc::clone(&core_for_about));
            let guard = core_for_about.lock_unpoisoned();
            if guard.stopping() {
                return None;
            }
            Some(guard.build_state_and_tray().1)
        });

    let tray = Arc::new(
        TrayHandle::spawn_with_actions(
            initial_tray_state,
            config.assume_sni_available,
            Some(action_tx.clone()),
            Some(quit_tx),
            Some(about_to_show_hook),
        )
        .map_err(|err| format!("failed to register StatusNotifierItem tray: {err}"))?,
    );

    {
        let mut guard = core.lock_unpoisoned();
        guard.tray = Some(Arc::clone(&tray));
    }

    if let Some(ready_path) = &config.ready_file {
        fs::write(ready_path, "ready\n")
            .map_err(|err| format!("failed to write ready file {}: {err}", ready_path.display()))?;
    }

    let mut monitor_rx_and_handle: Option<(
        mpsc::Receiver<SystemMonitorEvent>,
        SystemMonitorHandle,
    )> = if config.enable_system_monitors {
        let (mon_tx, mon_rx) = mpsc::channel();
        let handle = SystemMonitorHandle::start(config.monitor_bus.clone(), mon_tx, None);
        Some((mon_rx, handle))
    } else {
        None
    };

    let bin_identity = if config.enable_binary_watch {
        BinaryIdentity::capture_current().ok()
    } else {
        None
    };

    // Clicks on notification buttons reach the event loop like clicks in the tray.
    crate::notifications::install_action_router(action_tx);

    if config.enable_scheduler {
        tick_scheduler_async(&core);
        increment_tick_counter(config);
    }

    let loop_exit = run_daemon_event_loop(DaemonLoopContext {
        core: &core,
        conn: &conn,
        config,
        action_rx: &action_rx,
        quit_rx: &quit_rx,
        monitor_rx: monitor_rx_and_handle.as_ref().map(|(rx, _)| rx),
        bin_identity: bin_identity.as_ref(),
    });

    // After `SIGTERM` restic is stopped first: the deadline counts from the signal.
    let pending_exec_path = match loop_exit {
        LoopExit::Signal(signal_at) => {
            stop_after_signal(&core, signal_at);
            None
        }
        LoopExit::Reexec(path) => Some(path),
        LoopExit::Stop => {
            stop_after_confirm_quit(&core);
            None
        }
    };

    crate::notifications::uninstall_action_router();
    while action_rx.try_recv().is_ok() {}

    if let Some((_, handle)) = monitor_rx_and_handle.take() {
        handle.stop();
    }

    shutdown_daemon_and_maybe_reexec(&core, lock, conn, &tray, config, pending_exec_path)
}

/// Why the event loop ended.
enum LoopExit {
    /// Quit, the run duration, or the shutdown flag.
    Stop,
    /// The binary was replaced; the daemon starts the new one.
    Reexec(PathBuf),
    /// `SIGTERM`, noticed at this instant.
    Signal(Instant),
}

#[derive(Clone, Copy)]
struct DaemonLoopContext<'a> {
    core: &'a Arc<Mutex<DaemonCore>>,
    conn: &'a Connection,
    config: &'a DaemonRunConfig,
    action_rx: &'a mpsc::Receiver<TrayAction>,
    quit_rx: &'a mpsc::Receiver<()>,
    monitor_rx: Option<&'a mpsc::Receiver<SystemMonitorEvent>>,
    bin_identity: Option<&'a BinaryIdentity>,
}

struct DaemonLoopState {
    deadline: Option<Instant>,
    last_sched_tick: Instant,
    last_housekeeping: Instant,
    last_bin_check: Instant,
    last_network_reconnect_probe: Option<time::OffsetDateTime>,
}

fn run_daemon_event_loop(ctx: DaemonLoopContext<'_>) -> LoopExit {
    let DaemonLoopContext {
        core,
        conn,
        config,
        action_rx,
        quit_rx,
        monitor_rx,
        bin_identity,
    } = ctx;
    let tick_interval = effective_tick_interval(config.scheduler_tick_interval);
    let now = Instant::now();
    let mut state = DaemonLoopState {
        deadline: config.duration.map(|d| now + d),
        last_sched_tick: now,
        last_housekeeping: now,
        last_bin_check: now,
        last_network_reconnect_probe: None,
    };

    loop {
        // Checked first, so a replaced binary is not started after the signal.
        if stop_requested(config.stop_signal.as_ref()) {
            eprintln!("kestic-daemon: event loop ends: SIGTERM received");
            return LoopExit::Signal(Instant::now());
        }
        while let Ok(action) = action_rx.try_recv() {
            handle_tray_action(core, conn, config, action);
        }

        if let Some(mon_rx) = monitor_rx {
            while let Ok(ev) = mon_rx.try_recv() {
                handle_system_monitor_event(
                    core,
                    config,
                    ev,
                    &mut state.last_network_reconnect_probe,
                );
            }
        }

        if state.last_housekeeping.elapsed() >= HOUSEKEEPING_INTERVAL {
            state.last_housekeeping = Instant::now();
            super::restore::mount::reap_dead_mounts(core);
            prune_expired_offers_locked(core);
            if !config.enable_scheduler {
                increment_tick_counter(config);
            }
        }

        if config.enable_scheduler && state.last_sched_tick.elapsed() >= tick_interval {
            state.last_sched_tick = Instant::now();
            tick_scheduler_async(core);
            increment_tick_counter(config);
        }

        if let Some(bin_id) = bin_identity
            && state.last_bin_check.elapsed() >= Duration::from_millis(500)
        {
            state.last_bin_check = Instant::now();
            if let BinaryStatus::Replaced(reason) = bin_id.check() {
                let may_reexec = {
                    let guard = core.lock_unpoisoned();
                    if can_reexec_now(&guard, ChildRegistry::global()) {
                        guard.shutdown_flag.store(true, Ordering::SeqCst);
                        true
                    } else {
                        false
                    }
                };
                if may_reexec {
                    eprintln!(
                        "{}: event loop ends: binary replaced ({}), re-executing",
                        crate::log_label(),
                        reason.as_str()
                    );
                    return LoopExit::Reexec(bin_id.exe_path().to_path_buf());
                }
            }
        }

        if core.lock_unpoisoned().shutdown_flag.load(Ordering::SeqCst) {
            eprintln!("kestic-daemon: event loop ends: shutdown requested");
            return LoopExit::Stop;
        }

        let step_wait = event_loop_step_wait(
            monitor_rx.is_some() || bin_identity.is_some(),
            tick_interval,
        );

        if let Some(end) = state.deadline {
            let now = Instant::now();
            if now >= end {
                eprintln!("kestic-daemon: event loop ends: run duration elapsed");
                return LoopExit::Stop;
            }
            let wait = (end - now).min(step_wait);
            if quit_rx.recv_timeout(wait).is_ok() {
                eprintln!("kestic-daemon: event loop ends: quit requested");
                return LoopExit::Stop;
            }
        } else if quit_rx.recv_timeout(step_wait).is_ok() {
            eprintln!("kestic-daemon: event loop ends: quit requested");
            return LoopExit::Stop;
        }
    }
}

fn shutdown_daemon_and_maybe_reexec(
    core: &Arc<Mutex<DaemonCore>>,
    lock: SingleInstanceLock,
    conn: Connection,
    tray: &TrayHandle,
    config: &DaemonRunConfig,
    pending_exec_path: Option<PathBuf>,
) -> Result<DaemonOutcome, String> {
    if let Ok(dir) = KeyRuntimeDir::from_env() {
        dir.remove_own_password_files();
    }
    {
        let mut guard = core.lock_unpoisoned();
        // Runs cancelled by shutdown are interrupted, not user-cancelled (no slot handling).
        guard.shutdown_flag.store(true, Ordering::SeqCst);
        guard.cancel_any_active_run();
        guard.cancel_running_restic_installs();
        guard.drop_pending_restores();
        guard.tray = None;
        guard.conn = None;
    }

    tray.shutdown();
    let _ = zbus::block_on(conn.release_name(config.bus_name.as_str()));
    drop(lock);
    if !close_after_pending_replies(conn, PENDING_REPLY_LIMIT) {
        eprintln!(
            "kestic-daemon: D-Bus connection still in use after {}s; it closes with its last user",
            PENDING_REPLY_LIMIT.as_secs()
        );
    }

    // A `SIGTERM` that arrived after the loop ended — or while draining children — still wins over
    // the restart.
    if let Some(exe_path) =
        pending_exec_path.filter(|_| !stop_requested(config.stop_signal.as_ref()))
    {
        drain_children_before_reexec(core, ChildRegistry::global());
        if stop_requested(config.stop_signal.as_ref()) {
            eprintln!("kestic-daemon: stopped");
            return Ok(DaemonOutcome::RanAndStopped);
        }
        use std::os::unix::process::CommandExt;
        let mut cmd = Command::new(&exe_path);
        if let Some(args) = &config.binary_watch_args {
            cmd.args(args);
        } else {
            cmd.args(env::args_os().skip(1));
        }
        let err = cmd.exec();
        return Err(format!(
            "failed to exec replaced binary {}: {err}",
            exe_path.display()
        ));
    }

    eprintln!("kestic-daemon: stopped");
    Ok(DaemonOutcome::RanAndStopped)
}

fn handle_system_monitor_event(
    core: &Arc<Mutex<DaemonCore>>,
    config: &DaemonRunConfig,
    ev: SystemMonitorEvent,
    last_network_reconnect_probe: &mut Option<time::OffsetDateTime>,
) {
    match ev {
        SystemMonitorEvent::EnvironmentChanged(new_env) => {
            handle_environment_changed(core, config, new_env, last_network_reconnect_probe);
        }
        SystemMonitorEvent::MountChanged => {
            handle_mount_changed(core, config);
        }
        SystemMonitorEvent::PrepareForSleep(going_to_sleep) => {
            handle_prepare_for_sleep(core, config, going_to_sleep);
        }
    }
}

fn should_force_network_probe(
    old_env: &SystemEnvironment,
    new_env: &SystemEnvironment,
    now: time::OffsetDateTime,
    last_probe: &mut Option<time::OffsetDateTime>,
) -> bool {
    let network_switched = new_env.network_connected
        && (!old_env.network_connected
            || old_env.network_metered != new_env.network_metered
            || old_env.active_networks != new_env.active_networks);
    if !network_switched {
        return false;
    }
    let cooldown_elapsed = match *last_probe {
        None => true,
        Some(prev) => (now - prev) > time::Duration::seconds(AVAILABILITY_CACHE_TTL_SECS),
    };
    if cooldown_elapsed {
        *last_probe = Some(now);
    }
    cooldown_elapsed
}

fn handle_environment_changed(
    core: &Arc<Mutex<DaemonCore>>,
    config: &DaemonRunConfig,
    new_env: SystemEnvironment,
    last_network_reconnect_probe: &mut Option<time::OffsetDateTime>,
) {
    let (publication, network_changed, force_probe) = {
        let mut guard = core.lock_unpoisoned();
        let old_env = guard.system_env.clone();
        let network_changed = old_env.network_connected != new_env.network_connected
            || old_env.network_metered != new_env.network_metered
            || old_env.active_networks != new_env.active_networks;
        let now = guard.clock.now_utc();
        let force_probe = if network_changed {
            should_force_network_probe(&old_env, &new_env, now, last_network_reconnect_probe)
        } else {
            false
        };
        guard.system_env = new_env;
        (guard.state_publication(), network_changed, force_probe)
    };
    publication.publish();

    if network_changed {
        let core_bg = Arc::clone(core);
        let enable_scheduler = config.enable_scheduler;
        thread::spawn(move || {
            if core_bg.lock_unpoisoned().stopping() {
                return;
            }
            let _ = refresh_availability_unlocked(&core_bg, force_probe);
            let publication = {
                let mut guard = core_bg.lock_unpoisoned();
                if guard.stopping() {
                    return;
                }
                guard.clear_network_backoff_for_reachable_destinations();
                guard.state_publication()
            };
            publication.publish();
            if enable_scheduler && !core_bg.lock_unpoisoned().stopping() {
                tick_scheduler_async(&core_bg);
            }
        });
    } else if config.enable_scheduler {
        tick_scheduler_async(core);
    }
}

fn handle_mount_changed(core: &Arc<Mutex<DaemonCore>>, config: &DaemonRunConfig) {
    let core_bg = Arc::clone(core);
    let enable_scheduler = config.enable_scheduler;
    thread::spawn(move || {
        let (backups, destinations, mount_inspector, clock, monitor_bus, my_gen, prev_seqs) = {
            let mut guard = core_bg.lock_unpoisoned();
            if guard.stopping() {
                return;
            }
            guard.probes.mount_probe_generation =
                guard.probes.mount_probe_generation.wrapping_add(1);
            let prev_seqs: HashMap<_, _> = guard
                .config
                .destinations
                .iter()
                .map(|d| (d.id.clone(), guard.probes.dest_availability_seq(&d.id)))
                .collect();
            (
                guard.config.backups.clone(),
                guard.config.destinations.clone(),
                Arc::clone(&guard.mount_inspector),
                Arc::clone(&guard.clock),
                guard.monitor_bus.clone(),
                guard.probes.mount_probe_generation,
                prev_seqs,
            )
        };
        let home = current_home_dir();
        let mut source_updates = Vec::with_capacity(backups.len());
        for backup in &backups {
            let status =
                check_source_status_with(backup, home.as_deref(), mount_inspector.as_ref());
            source_updates.push((backup.id.clone(), status));
        }
        let now = clock.now_utc();
        let now_unix = now.unix_timestamp();
        let has_local = destinations
            .iter()
            .any(|d| matches!(d.kind, DestinationKind::Local { .. }));
        let mounted_drives = has_local
            .then(|| list_removable_drives_optional(&monitor_bus))
            .flatten();
        let mut local_probes = Vec::new();
        for dest in &destinations {
            if matches!(dest.kind, DestinationKind::Local { .. }) {
                let probe = probe_local_destination(
                    dest,
                    mounted_drives.as_deref(),
                    mount_inspector.as_ref(),
                    now_unix,
                );
                local_probes.push((dest.clone(), probe));
            }
        }
        let (publication, notices, notif_settings) = {
            let mut guard = core_bg.lock_unpoisoned();
            if guard.stopping()
                || my_gen.wrapping_sub(guard.probes.last_applied_mount_generation)
                    > (i64::MAX as u64)
            {
                return;
            }
            guard.probes.last_applied_mount_generation = my_gen;
            for (id, status) in source_updates {
                guard.probes.source_availability.insert(id, status);
            }
            let mut eligible_probes = Vec::new();
            for (snap_dest, probe) in local_probes {
                let expected_seq = prev_seqs.get(&snap_dest.id).copied().unwrap_or(0);
                let still_current = guard
                    .config
                    .destinations
                    .iter()
                    .any(|d| probe_matches_current_dest(d, &snap_dest, &probe));
                if !still_current {
                    continue;
                }
                if guard.claims.destination_in_use(&snap_dest.id) {
                    if probe.is_removable {
                        guard.probes.removable_reprobe_pending.insert(snap_dest.id);
                    }
                    continue;
                }
                if guard.probes.dest_availability_seq(&snap_dest.id) == expected_seq {
                    eligible_probes.push((snap_dest.id, probe));
                }
            }
            let notices =
                apply_removable_probe_results(&mut guard, eligible_probes, now, true).notices;
            (
                guard.state_publication(),
                notices,
                guard.config.notifications.clone(),
            )
        };
        dispatch_uuid_mismatch_notices(notices, notif_settings);
        publication.publish();
        if enable_scheduler {
            tick_scheduler_async(&core_bg);
        }
    });
}

fn handle_prepare_for_sleep(
    core: &Arc<Mutex<DaemonCore>>,
    config: &DaemonRunConfig,
    going_to_sleep: bool,
) {
    if going_to_sleep {
        // interrupt running jobs cleanly, lock scheduler until wake, and mark for resume.
        let publication = {
            let mut guard = core.lock_unpoisoned();
            guard.sleep_in_progress = true;
            let running_ids: Vec<BackupId> = guard
                .claims
                .active_runs
                .values()
                .filter_map(|e| e.backup_id.clone())
                .collect();
            let queued_ids: Vec<BackupId> =
                guard.ephemeral.queued_backups.iter().cloned().collect();
            for entry in guard.claims.active_runs.values_mut() {
                entry.interruption.get_or_insert(Interruption::Sleep);
            }
            for bid in running_ids.into_iter().chain(queued_ids) {
                guard.sleep_interrupted_backups.insert(bid);
            }
            guard.cancel_any_active_run();
            guard.state_publication()
        };
        publication.publish();
    } else {
        // re-read environment, refresh availability, unlock, and catch up.
        let core_bg = Arc::clone(core);
        let enable_monitors = config.enable_system_monitors;
        let monitor_bus = config.monitor_bus.clone();
        let enable_scheduler = config.enable_scheduler;
        thread::spawn(move || {
            if core_bg.lock_unpoisoned().stopping() {
                return;
            }
            let new_env = if enable_monitors {
                read_system_environment(&monitor_bus)
            } else {
                SystemEnvironment::desktop_connected()
            };
            let _ = refresh_availability_unlocked(&core_bg, true);
            let publication = {
                let mut guard = core_bg.lock_unpoisoned();
                if guard.stopping() {
                    return;
                }
                guard.system_env = new_env;
                guard.sleep_in_progress = false;
                guard.state_publication()
            };
            publication.publish();
            if core_bg.lock_unpoisoned().stopping() {
                return;
            }
            drain_queued_backups_async(&core_bg);
            runner::start_all_pending_restores(&core_bg);
            if enable_scheduler {
                tick_scheduler_async(&core_bg);
            }
        });
    }
}

fn check_gui_sender_alive(conn: &Connection, sender: &str) -> Result<bool, zbus::Error> {
    let bus_name = zbus::names::BusName::try_from(sender)
        .map_err(|e| zbus::Error::Failure(format!("invalid bus name `{sender}`: {e}")))?;
    zbus::block_on(async move {
        let proxy = zbus::fdo::DBusProxy::new(conn).await?;
        proxy.name_has_owner(bus_name).await.map_err(Into::into)
    })
}

fn is_gui_live(core: &Arc<Mutex<DaemonCore>>, conn: &Connection) -> bool {
    let sender_opt = {
        let guard = core.lock_unpoisoned();
        guard.registered_gui_sender.clone()
    };
    let Some(sender) = sender_opt else {
        let mut guard = core.lock_unpoisoned();
        guard.window_active = false;
        return false;
    };
    match check_gui_sender_alive(conn, &sender) {
        Ok(true) => true,
        Ok(false) | Err(_) => {
            let mut guard = core.lock_unpoisoned();
            if guard.registered_gui_sender.as_deref() == Some(sender.as_str()) {
                guard.registered_gui_sender = None;
                guard.window_active = false;
            }
            false
        }
    }
}

/// What a GUI started from the tray or a notification shows first.
#[derive(Debug, Clone)]
enum GuiStart {
    Window,
    Restore,
    About,
    ConfirmQuit,
    Run { run_id: String, fix: bool },
    Backup(String),
}

impl GuiStart {
    /// The GUI command-line arguments for this start.
    fn args(&self) -> Vec<&str> {
        match self {
            Self::Window => Vec::new(),
            Self::Restore => vec!["--show-restore"],
            Self::About => vec!["--show-about"],
            Self::ConfirmQuit => vec!["--confirm-quit"],
            Self::Run { run_id, fix: false } => vec!["--show-run", run_id],
            Self::Run { run_id, fix: true } => vec!["--show-run", run_id, "--fix"],
            Self::Backup(backup_id) => vec!["--show-backup", backup_id],
        }
    }
}

fn spawn_gui_process(kestic_binary: &std::path::Path, bus_name: &str, start: &GuiStart) {
    let mut cmd = Command::new(kestic_binary);
    if bus_name != KESTIC_BUS_NAME {
        cmd.arg("--bus-name").arg(bus_name);
    }
    cmd.args(start.args());
    // stderr stays the daemon's, so GUI warnings land in the same journal as the daemon's own.
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());
    if let Ok(mut child) = cmd.spawn() {
        thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// Starts a GUI that shows `start` first, unless one is registered (`gui_live`; it got the
/// matching signal) or GUI starts are suppressed.
fn spawn_gui_unless_live(
    core: &Arc<Mutex<DaemonCore>>,
    config: &DaemonRunConfig,
    gui_live: bool,
    start: &GuiStart,
) {
    let (kestic_binary, suppress) = {
        let guard = core.lock_unpoisoned();
        (
            guard.kestic_binary.clone(),
            guard.suppress_ui_spawn || config.suppress_ui_spawn,
        )
    };
    if !gui_live && !suppress {
        spawn_gui_process(&kestic_binary, &config.bus_name, start);
    }
}

fn handle_tray_action(
    core: &Arc<Mutex<DaemonCore>>,
    conn: &Connection,
    config: &DaemonRunConfig,
    action: TrayAction,
) {
    match action {
        TrayAction::StartBackup(backup_id) => {
            let core_bg = Arc::clone(core);
            thread::spawn(move || {
                let _ = start_backup_async(&core_bg, &backup_id);
            });
        }
        TrayAction::StartAllBackups => {
            let core_bg = Arc::clone(core);
            thread::spawn(move || {
                let res = start_all_backups_async(&core_bg);
                if !res.skipped.is_empty() {
                    let notif_settings = {
                        let guard = core_bg.lock_unpoisoned();
                        guard.config.notifications.clone()
                    };
                    let summary: Vec<String> = res
                        .skipped
                        .iter()
                        .map(|s| {
                            let reason =
                                tr_text(&s.reason.text(s.error_kind, s.error_detail.as_deref()));
                            format!("• {}: {reason}", s.backup_name)
                        })
                        .collect();
                    let title = i18n("Some backups were skipped").to_string();
                    let body = summary.join("\n");
                    let _ = send_configured_notification(
                        &notif_settings,
                        KesticEvent::ManualRunBlocked,
                        &title,
                        &body,
                        &[],
                    );
                }
            });
        }
        TrayAction::CancelRun(run_id) => {
            let mut guard = core.lock_unpoisoned();
            let _ = guard.cancel_run(&run_id);
        }
        TrayAction::PauseGlobal(duration) => {
            if let Ok(dur_json) = serde_json::to_string(&duration) {
                let publication = {
                    let mut guard = core.lock_unpoisoned();
                    guard
                        .pause_global(&dur_json)
                        .is_ok()
                        .then(|| guard.state_publication())
                };
                if let Some(publication) = publication {
                    publication.publish();
                }
            }
        }
        TrayAction::ResumeGlobal => {
            let publication = {
                let mut guard = core.lock_unpoisoned();
                guard
                    .resume_global()
                    .is_ok()
                    .then(|| guard.state_publication())
            };
            if let Some(publication) = publication {
                publication.publish();
            }
            let core_bg = Arc::clone(core);
            thread::spawn(move || {
                drain_queued_backups_async(&core_bg);
            });
        }
        TrayAction::OpenWindow => {
            open_gui(core, conn, config, &GuiStart::Window, |c| {
                emit_show_window_requested(c);
            });
        }
        TrayAction::ToggleWindow => {
            open_gui(core, conn, config, &GuiStart::Window, |c| {
                emit_toggle_window_requested(c);
            });
        }
        TrayAction::OpenRestore => {
            open_gui(core, conn, config, &GuiStart::Restore, |c| {
                // A GUI that does not know `ShowRestoreRequested` yet still shows its window.
                emit_show_window_requested(c);
                emit_show_restore_requested(c);
            });
        }
        TrayAction::OpenMountedFolder(path) => {
            thread::spawn(move || {
                if let Ok(mut child) = Command::new("xdg-open")
                    .arg(&path)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                {
                    let _ = child.wait();
                }
            });
        }
        TrayAction::UnmountDestination(dest_id) => {
            let shared = Arc::clone(core);
            thread::spawn(move || {
                if super::restore::mount::unmount_destination(&shared, &dest_id).is_err() {
                    eprintln!("kestic-daemon: tray unmount for {dest_id} failed");
                }
            });
        }
        TrayAction::EjectDestination(dest_id) => {
            eject_destination_from_tray(core, dest_id);
        }
        TrayAction::OpenAbout => {
            open_gui(core, conn, config, &GuiStart::About, |c| {
                // A GUI that does not know `ShowAboutRequested` yet still shows its window.
                emit_show_window_requested(c);
                emit_show_about_requested(c);
            });
        }
        TrayAction::OpenRun { run_id, fix } => {
            let start = GuiStart::Run {
                run_id: run_id.clone(),
                fix,
            };
            open_gui(core, conn, config, &start, |c| {
                emit_show_window_requested(c);
                emit_show_run_requested(c, &run_id, fix);
            });
        }
        TrayAction::OpenBackup(backup_id) => {
            let start = GuiStart::Backup(backup_id.clone());
            open_gui(core, conn, config, &start, |c| {
                emit_show_window_requested(c);
                emit_show_backup_requested(c, &backup_id);
            });
        }
        TrayAction::RequestQuit => {
            // Never terminate immediately; ask user via warning confirmation first.
            let (has_running, running_name) = {
                let guard = core.lock_unpoisoned();
                let first_active = guard.claims.active_runs.values().find(|e| !e.is_meta());
                (
                    first_active.is_some(),
                    first_active.map_or_default(|a| a.backup_name.clone()),
                )
            };
            open_gui(core, conn, config, &GuiStart::ConfirmQuit, |c| {
                emit_quit_confirmation_requested(c, has_running, &running_name);
            });
        }
    }
}

fn eject_destination_from_tray(core: &Arc<Mutex<DaemonCore>>, dest_id: String) {
    use crate::dbus_api::KesticDbusError;
    use crate::i18n::tr;
    use crate::notifications::send_configured_notification;
    use kestic_core::model::DestinationId;
    use kestic_i18n::codes::EjectOutcome;

    let shared = Arc::clone(core);
    thread::spawn(move || {
        let result = super::eject_destination(&shared, &dest_id);
        let needs_notice = matches!(
            result,
            Err(_)
                | Ok(crate::dbus_api::EjectDestinationResultDto {
                    outcome: EjectOutcome::UnmountedOtherVolumesMounted
                })
        );
        if !needs_notice {
            return;
        }
        let (drive_name, notif_settings) = {
            let guard = shared.lock_unpoisoned();
            let label = DestinationId::parse(&dest_id)
                .ok()
                .and_then(|id| guard.config.destination(&id))
                .map_or_else(
                    || dest_id.clone(),
                    |d| {
                        d.drive_label
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or(&d.name)
                            .to_string()
                    },
                );
            (label, guard.config.notifications.clone())
        };
        match result {
            Ok(dto) if dto.outcome == EjectOutcome::UnmountedOtherVolumesMounted => {
                let summary = i18n("Backup partition on “%1” unmounted").subs(&[&drive_name]);
                let body = i18n("Other partitions on the drive are still mounted.").to_string();
                let _ = send_configured_notification(
                    &notif_settings,
                    KesticEvent::RemovableBackupFinished,
                    &summary,
                    &body,
                    &[],
                );
            }
            Ok(_) => {}
            Err(err) => {
                let code = KesticDbusError::from(err).code();
                let summary = i18n("Could not safely remove “%1”").subs(&[&drive_name]);
                let body = tr(&code.message());
                let _ = send_configured_notification(
                    &notif_settings,
                    KesticEvent::ManualRunBlocked,
                    &summary,
                    &body,
                    &[],
                );
            }
        }
    });
}

fn open_gui(
    core: &Arc<Mutex<DaemonCore>>,
    conn: &Connection,
    config: &DaemonRunConfig,
    start: &GuiStart,
    emit: impl FnOnce(&Connection),
) {
    let gui_live = is_gui_live(core, conn);
    emit(conn);
    spawn_gui_unless_live(core, config, gui_live, start);
}

#[cfg(test)]
mod tests {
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
}
