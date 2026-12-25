// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! In-process daemon spawning, `Drop` guard, fast scheduler ticks, `TickClock`, and shared
//! daemon rigs (`DaemonRig`, `GuiSmokeRig`) for `daemon/tests/it/`.

use super::fakes::StdFakes;
use super::fixtures::{
    LocalBackupFixture, add_folder_backup, add_local_backup, add_local_destination,
};
use super::isolation::{
    ResticVariant, isolated_kestic_helper, isolated_secret_store, latest_variant,
};
use super::restic_spy::ResticWrapper;
use super::state_wait::{wait_for_bus_name_released, wait_for_file};
use kestic_core::clock::{Clock, FakeClock, SystemClock};
use kestic_core::diagnostics::JournalReader;
use kestic_core::model::{Backup, Destination, ResticProvider};
use kestic_core::mount::MountInspector;
use kestic_core::restore::mount::FuseMountDriver;
use kestic_core::schedule::scheduler::TimezoneSpec;
use kestic_core::secrets::SecretStore;
use kestic_core::snapshot::query_list::QueryLimits;
use kestic_daemon::dbus_api::{KESTIC_BUS_NAME, KESTIC_OBJECT_PATH, KesticClient};
use kestic_daemon::monitors::MonitorBusConfig;
use kestic_daemon::service::{DaemonOutcome, DaemonRunConfig, run_daemon};
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, ThreadId};
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

/// Upper bound for a test daemon to write its ready file. Generous because startup (SQLite with
/// fsync) can queue behind other tests' disk writeback under full `just verify` load; waits
/// return as soon as the file exists.
pub const DAEMON_READY_TIMEOUT: Duration = Duration::from_secs(20);

/// Default scheduler tick interval used by daemon integration test rigs (production uses 1 s).
pub const TEST_SCHEDULER_TICK_INTERVAL: Duration = Duration::from_millis(100);

/// Default timestamp used across GUI smoke and headless on-request rigs.
pub const DEFAULT_RIG_TIME: OffsetDateTime = datetime!(2026-12-01 10:00:00 UTC);

/// Connects a D-Bus client to the daemon under test on the current (private) session bus.
pub fn connect_default_client() -> zbus::Result<KesticClient> {
    KesticClient::connect(KESTIC_BUS_NAME, KESTIC_OBJECT_PATH)
}

/// Returns `(config.toml path, state dir)` of the daemon sandbox `sub` below `root`.
pub fn daemon_paths(root: &Path, sub: &str) -> (PathBuf, PathBuf) {
    let base = root.join(sub);
    (
        base.join("cfg").join("kestic").join("config.toml"),
        base.join("state").join("kestic"),
    )
}

/// Asks the in-process daemon behind `client` to quit, asserts a clean shutdown and waits until
/// it released the default bus name.
pub fn stop_daemon(
    client: &KesticClient,
    handle: thread::JoinHandle<Result<DaemonOutcome, String>>,
) {
    client.confirm_quit().expect("confirm quit");
    assert_eq!(
        handle.join().expect("join daemon"),
        Ok(DaemonOutcome::RanAndStopped)
    );
    wait_for_bus_name_released(client.connection(), KESTIC_BUS_NAME, Duration::from_secs(3));
}

/// Daemon configuration inside the isolated test tree `root`: config and state below `root`, the
/// isolated test keyring, the test `kestic` helper/binary, a ready file `<root>/daemon.ready`,
/// fast 100 ms scheduler ticks, and no JobView, portal inhibit or UI spawn.
pub fn sandbox_run_config(root: &Path) -> DaemonRunConfig {
    DaemonRunConfig {
        ready_file: Some(root.join("daemon.ready")),
        config_path: Some(root.join("cfg").join("kestic").join("config.toml")),
        state_dir: Some(root.join("state").join("kestic")),
        kestic_binary: Some(isolated_kestic_helper(root)),
        secret_store: Some(Arc::new(isolated_secret_store())),
        suppress_ui_spawn: true,
        enable_job_view: false,
        enable_portal_inhibit: false,
        scheduler_tick_interval: TEST_SCHEDULER_TICK_INTERVAL,
        ..Default::default()
    }
}

/// Options for [`spawn_test_daemon`].
pub struct TestDaemonOpts<'a> {
    pub sub_name: &'a str,
    pub bus_name: &'a str,
    pub restic_bin: &'a Path,
    pub clock: Arc<dyn Clock>,
    /// Secret store of the daemon; defaults to the isolated test keyring.
    pub secret_store: Option<Arc<dyn SecretStore + Send + Sync>>,
    pub mount_inspector: Option<Arc<dyn MountInspector>>,
    pub mount_driver: Option<Arc<dyn FuseMountDriver>>,
    pub timezone: TimezoneSpec,
    pub enable_monitors: bool,
    pub enable_scheduler: bool,
    pub enable_job_view: bool,
    pub enable_portal_inhibit: bool,
    /// Skip the StatusNotifierWatcher check at startup.
    pub assume_sni_available: bool,
    /// `PATH` the daemon searches for `ssh` and `rclone`; `None` uses the test's own.
    pub program_search_path: Option<std::ffi::OsString>,
    /// Sets `restic_bin` as the custom restic source after the start (default); off keeps the
    /// source of an existing `config.toml`.
    pub set_restic_provider: bool,
    /// Memory limits for the lists of snapshot queries.
    pub query_limits: QueryLimits,
    /// The flag a `SIGTERM` handler of the test process sets (`install_stop_signal`).
    pub stop_signal: Option<Arc<AtomicBool>>,
    /// The program the daemon starts as GUI; `None` uses `kestic` and starts no GUI at all.
    pub gui_binary: Option<PathBuf>,
    /// The `-F` file of every ssh call of the daemon; `None` keeps the default of ssh.
    pub ssh_config: Option<PathBuf>,
    /// Whether the scheduler writes metadata snapshots (off by default in [`Self::new`];
    /// enabled in [`Self::with_meta_snapshots`] and [`DaemonRig::start_with_meta`]).
    pub enable_meta_snapshots: bool,
    /// Injectable journal reader for diagnostic export tests.
    pub journal_reader: Option<Arc<dyn JournalReader>>,
    /// Interval between scheduler ticks in the daemon event loop (defaults to 100 ms in tests).
    pub scheduler_tick_interval: Duration,
    /// Optional counter incremented once after each scheduler tick completes.
    pub scheduler_tick_counter: Option<Arc<AtomicU64>>,
}

impl<'a> TestDaemonOpts<'a> {
    /// Scheduler and system monitors on, JobView and portal off, Europe/Zurich time zone.
    pub fn new(
        sub_name: &'a str,
        bus_name: &'a str,
        restic_bin: &'a Path,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            sub_name,
            bus_name,
            restic_bin,
            clock,
            secret_store: None,
            mount_inspector: None,
            mount_driver: None,
            timezone: TimezoneSpec::Named("Europe/Zurich".to_string()),
            enable_monitors: true,
            enable_scheduler: true,
            enable_job_view: false,
            enable_portal_inhibit: false,
            assume_sni_available: true,
            program_search_path: None,
            set_restic_provider: true,
            query_limits: QueryLimits::default(),
            stop_signal: None,
            gui_binary: None,
            ssh_config: None,
            enable_meta_snapshots: false,
            journal_reader: None,
            scheduler_tick_interval: TEST_SCHEDULER_TICK_INTERVAL,
            scheduler_tick_counter: None,
        }
    }

    /// Like [`Self::new`], with metadata snapshots enabled to match [`DaemonRunConfig::default`].
    pub fn with_meta_snapshots(
        sub_name: &'a str,
        bus_name: &'a str,
        restic_bin: &'a Path,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            enable_meta_snapshots: true,
            ..Self::new(sub_name, bus_name, restic_bin, clock)
        }
    }

    /// Real clock, no scheduler and no system monitors: runs start on request only.
    pub fn on_request(sub_name: &'a str, bus_name: &'a str, restic_bin: &'a Path) -> Self {
        Self {
            enable_monitors: false,
            enable_scheduler: false,
            timezone: TimezoneSpec::System,
            ..Self::new(sub_name, bus_name, restic_bin, Arc::new(SystemClock))
        }
    }
}

/// Running in-process daemon thread plus its D-Bus client.
///
/// Must be stopped explicitly with [`Self::stop`] or [`Self::wait_stopped`]. Dropping a running
/// `TestDaemon` still stops and joins its thread cleanly so no background daemon leaks, and
/// panics when the thread is not already unwinding.
pub struct TestDaemon {
    pub client: KesticClient,
    pub state_dir: PathBuf,
    pub config_path: PathBuf,
    pub bus_name: String,
    handle: Option<thread::JoinHandle<Result<DaemonOutcome, String>>>,
}

impl TestDaemon {
    /// Confirms quit over D-Bus and asserts a clean daemon shutdown with the bus name released.
    pub fn stop(mut self) {
        self.client.confirm_quit().expect("ConfirmQuit");
        let handle = self.handle.take().expect("daemon handle");
        assert_eq!(
            handle.join().expect("join daemon thread"),
            Ok(DaemonOutcome::RanAndStopped)
        );
        wait_for_bus_name_released(
            self.client.connection(),
            &self.bus_name,
            Duration::from_secs(5),
        );
    }

    /// The thread the daemon (its event loop) runs on.
    pub fn thread_id(&self) -> ThreadId {
        self.handle.as_ref().expect("daemon handle").thread().id()
    }

    /// Waits at most `limit` for the daemon thread to end by itself (after `SIGTERM`) and
    /// returns its outcome.
    pub fn wait_stopped(mut self, limit: Duration) -> Result<DaemonOutcome, String> {
        let handle = self.handle.take().expect("daemon handle");
        wait_until_within(limit, "the daemon thread ends", || handle.is_finished());
        handle.join().expect("join daemon thread")
    }
}

impl Drop for TestDaemon {
    fn drop(&mut self) {
        let Some(handle) = self.handle.take() else {
            return;
        };
        if !handle.is_finished() {
            let _ = self.client.confirm_quit();
        }
        let _ = handle.join();
        assert!(
            thread::panicking(),
            "TestDaemon (`{}`) was dropped without calling `.stop()` or `.wait_stopped()`",
            self.bus_name
        );
    }
}

/// Starts the daemon in-process (existing `config.toml` and history in the sandbox are honoured).
pub fn spawn_test_daemon(root: &Path, opts: TestDaemonOpts<'_>) -> TestDaemon {
    let (config_path, state_dir) = daemon_paths(root, opts.sub_name);
    let ready_file = root.join(opts.sub_name).join("daemon.ready");
    fs::create_dir_all(root.join(opts.sub_name)).expect("mkdir daemon sandbox");
    let _ = fs::remove_file(&ready_file);

    let run_cfg = DaemonRunConfig {
        bus_name: opts.bus_name.to_string(),
        assume_sni_available: opts.assume_sni_available,
        ready_file: Some(ready_file.clone()),
        config_path: Some(config_path.clone()),
        state_dir: Some(state_dir.clone()),
        suppress_ui_spawn: opts.gui_binary.is_none(),
        kestic_binary: Some(
            opts.gui_binary
                .unwrap_or_else(|| isolated_kestic_helper(root)),
        ),
        clock: opts.clock,
        secret_store: Some(
            opts.secret_store
                .unwrap_or_else(|| Arc::new(isolated_secret_store())),
        ),
        mount_inspector: opts.mount_inspector,
        mount_driver: opts.mount_driver,
        enable_job_view: opts.enable_job_view,
        enable_portal_inhibit: opts.enable_portal_inhibit,
        timezone: opts.timezone,
        monitor_bus: MonitorBusConfig {
            use_session_bus: true,
            enable_watcher: opts.enable_monitors,
            ..Default::default()
        },
        enable_system_monitors: opts.enable_monitors,
        enable_scheduler: opts.enable_scheduler,
        program_search_path: opts.program_search_path,
        query_limits: opts.query_limits,
        stop_signal: opts.stop_signal,
        ssh_config: opts.ssh_config,
        enable_meta_snapshots: opts.enable_meta_snapshots,
        journal_reader: opts.journal_reader,
        scheduler_tick_interval: opts.scheduler_tick_interval,
        scheduler_tick_counter: opts.scheduler_tick_counter,
        ..Default::default()
    };

    struct SpawnGuard {
        bus_name: String,
        handle: Option<thread::JoinHandle<Result<DaemonOutcome, String>>>,
    }

    impl Drop for SpawnGuard {
        fn drop(&mut self) {
            let Some(handle) = self.handle.take() else {
                return;
            };
            if handle.is_finished() {
                let _ = handle.join();
                return;
            }
            if let Ok(client) = KesticClient::connect(&self.bus_name, KESTIC_OBJECT_PATH)
                && client.confirm_quit().is_ok()
            {
                let _ = handle.join();
            }
        }
    }

    let mut guard = SpawnGuard {
        bus_name: opts.bus_name.to_string(),
        handle: Some(thread::spawn(move || run_daemon(&run_cfg))),
    };
    wait_for_file(&ready_file, DAEMON_READY_TIMEOUT);

    let client =
        KesticClient::connect(opts.bus_name, KESTIC_OBJECT_PATH).expect("connect KesticClient");
    if opts.set_restic_provider {
        let prov = client
            .set_restic_provider(&ResticProvider::Custom {
                path: opts.restic_bin.to_path_buf(),
            })
            .expect("set restic provider");
        assert!(prov.valid, "restic provider must be valid: {prov:?}");
    }
    TestDaemon {
        client,
        state_dir,
        config_path,
        bus_name: opts.bus_name.to_string(),
        handle: guard.handle.take(),
    }
}

/// A [`FakeClock`] paired with an exact tick counter updated by the daemon event loop via
/// [`DaemonRunConfig::scheduler_tick_counter`].
pub struct TickClock {
    fake: FakeClock,
    ticks: Arc<AtomicU64>,
}

impl TickClock {
    pub fn new(start: OffsetDateTime) -> Self {
        Self {
            fake: FakeClock::new(start),
            ticks: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Returns the shared counter incremented once after each scheduler tick completes.
    pub fn tick_counter(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.ticks)
    }

    /// Retained for compatibility with existing callers; [`Self::tick_counter`] drives exact
    /// tick counts without thread-based clock heuristics.
    pub fn count_ticks_of(&self, _thread: ThreadId) {}

    /// Completed scheduler ticks observed so far.
    pub fn ticks(&self) -> u64 {
        self.ticks.load(Ordering::SeqCst)
    }

    /// Waits until the scheduler has completed `n` more ticks, so the `n - 1` ticks after the
    /// call ran completely (a quiet window measured in ticks instead of seconds).
    pub fn wait_ticks(&self, n: u64) {
        let target = self.ticks() + n;
        wait_until_within(
            Duration::from_secs(n + 15),
            &format!("{n} more scheduler ticks"),
            || self.ticks() >= target,
        );
    }
}

impl std::ops::Deref for TickClock {
    type Target = FakeClock;

    fn deref(&self) -> &FakeClock {
        &self.fake
    }
}

impl Clock for TickClock {
    fn now_utc(&self) -> OffsetDateTime {
        self.fake.now_utc()
    }
}

/// A daemon running behind a [`ResticWrapper`] around the variant's restic, with a fake clock
/// that counts the daemon's scheduler ticks.
pub struct DaemonRig {
    pub daemon: TestDaemon,
    pub clock: Arc<TickClock>,
    pub wrapper: ResticWrapper,
    pub variant: ResticVariant,
    pub root: PathBuf,
    /// Sandbox sub-directory name of this variant/base below `root`.
    pub sub: String,
}

impl DaemonRig {
    /// Starts the daemon (default options with the scheduler on) at fake time `start`;
    /// `configure` adjusts the options before the spawn.
    pub fn start(
        root: &Path,
        variant: &ResticVariant,
        base: &str,
        start: OffsetDateTime,
        configure: impl FnOnce(&mut TestDaemonOpts<'_>),
    ) -> Self {
        Self::start_on(
            root,
            variant,
            &variant.sub(base),
            &variant.bus_name(base),
            start,
            configure,
        )
    }

    /// Like [`Self::start`], with metadata snapshots enabled to match [`DaemonRunConfig::default`].
    pub fn start_with_meta(
        root: &Path,
        variant: &ResticVariant,
        base: &str,
        start: OffsetDateTime,
        configure: impl FnOnce(&mut TestDaemonOpts<'_>),
    ) -> Self {
        Self::start(root, variant, base, start, |o| {
            o.enable_meta_snapshots = true;
            configure(o);
        })
    }

    /// Like [`Self::start`], but with an explicit sandbox sub-directory `sub` below `root` and
    /// session-bus name `bus` (for example the real bus name a GUI process connects to).
    pub fn start_on(
        root: &Path,
        variant: &ResticVariant,
        sub: &str,
        bus: &str,
        start: OffsetDateTime,
        configure: impl FnOnce(&mut TestDaemonOpts<'_>),
    ) -> Self {
        let wrapper = ResticWrapper::create(&root.join(sub).join("wrapper"), &variant.bin);
        let clock = Arc::new(TickClock::new(start));
        let mut opts = TestDaemonOpts::new(sub, bus, &wrapper.path, Arc::clone(&clock) as _);
        opts.scheduler_tick_counter = Some(clock.tick_counter());
        configure(&mut opts);
        let daemon = spawn_test_daemon(root, opts);
        Self {
            daemon,
            clock,
            wrapper,
            variant: variant.clone(),
            root: root.to_path_buf(),
            sub: sub.to_string(),
        }
    }

    /// Adds a local destination `name` below the sandbox of this rig ([`add_local_destination`]).
    pub fn add_destination(
        &self,
        name: &str,
        configure: impl FnOnce(&mut Destination),
    ) -> Destination {
        let repo_dir = self.root.join(&self.sub).join(format!("repo-{name}"));
        add_local_destination(
            &self.daemon.client,
            &self.variant.bin,
            &repo_dir,
            name,
            configure,
        )
        .0
    }

    /// Adds a daily 12:00 backup `name` with a one-file source to `dest` ([`add_folder_backup`]).
    pub fn add_backup_to(
        &self,
        dest: &Destination,
        name: &str,
        configure: impl FnOnce(&mut Backup),
    ) -> Backup {
        let src_dir = self.root.join(&self.sub).join(format!("src-{name}"));
        add_folder_backup(&self.daemon.client, &src_dir, &dest.id, name, configure)
    }

    /// Adds a local destination and a daily 12:00 backup `name` ([`add_local_backup`]).
    pub fn add_backup(
        &self,
        name: &str,
        configure: impl FnOnce(&mut Backup),
    ) -> LocalBackupFixture {
        add_local_backup(
            &self.daemon.client,
            &self.variant.bin,
            &self.root,
            &self.sub,
            name,
            configure,
        )
    }
}

/// Offscreen GUI smoke daemon paired with standard D-Bus system fakes (`UPower`,
/// `NetworkManager`, `logind`, `UDisks2`, `JobView`, `PortalInhibit`).
pub struct GuiSmokeRig {
    pub rig: DaemonRig,
    pub _fakes: StdFakes,
}

impl GuiSmokeRig {
    /// Starts the daemon on [`KESTIC_BUS_NAME`] at [`DEFAULT_RIG_TIME`] with the scheduler off.
    pub fn start(root: &Path) -> Self {
        Self::start_with(root, DEFAULT_RIG_TIME, |o| {
            o.enable_scheduler = false;
        })
    }

    /// Starts the daemon on [`KESTIC_BUS_NAME`] at `at` with custom [`TestDaemonOpts`].
    pub fn start_with(
        root: &Path,
        at: OffsetDateTime,
        configure: impl FnOnce(&mut TestDaemonOpts),
    ) -> Self {
        let fakes = StdFakes::start();
        let rig = DaemonRig::start_on(root, &latest_variant(), "", KESTIC_BUS_NAME, at, configure);
        Self { rig, _fakes: fakes }
    }

    pub fn stop(self) {
        self.rig.daemon.stop();
    }
}

/// Starts a [`DaemonRig`] on [`KESTIC_BUS_NAME`] at [`DEFAULT_RIG_TIME`] with default options.
pub fn start_gui_rig(root: &Path) -> DaemonRig {
    start_gui_rig_with(root, |_| {})
}

/// Starts a [`DaemonRig`] on [`KESTIC_BUS_NAME`] at [`DEFAULT_RIG_TIME`] with custom options.
pub fn start_gui_rig_with(root: &Path, configure: impl FnOnce(&mut TestDaemonOpts)) -> DaemonRig {
    DaemonRig::start_on(
        root,
        &latest_variant(),
        "",
        KESTIC_BUS_NAME,
        DEFAULT_RIG_TIME,
        configure,
    )
}

/// Starts a headless [`DaemonRig`] at [`DEFAULT_RIG_TIME`] with system monitors and scheduler off.
pub fn start_on_request_rig(
    root: &Path,
    variant: &ResticVariant,
    base: &str,
    configure: impl FnOnce(&mut TestDaemonOpts),
) -> DaemonRig {
    DaemonRig::start(root, variant, base, DEFAULT_RIG_TIME, |o| {
        o.enable_monitors = false;
        o.enable_scheduler = false;
        configure(o);
    })
}

/// Number of scheduler ticks (1 s each) to wait so an expected absence is meaningful.
const SETTLE: Duration = Duration::from_millis(2300);

/// Deprecated transition helper (removed in Wave 5): sleeps long enough for at least two
/// scheduler ticks plus asynchronous worker completion. Prefer `wait_ticks` or state polling.
pub fn settle() {
    thread::sleep(SETTLE);
}
