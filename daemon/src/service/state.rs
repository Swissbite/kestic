// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Core daemon state (`DaemonCore`), configuration, availability/run cache, and state/tray DTO builders.

mod cache;
mod claims;
mod ephemeral;
pub(super) mod summary;

use self::cache::{ProbeCache, StateCaches};
use self::claims::DestinationClaims;
use self::ephemeral::EphemeralWorkflows;
use super::destination::availability::DestinationClaimGuard;
use super::destination::host_keys::{HostKeyOffers, SftpSetups};
use super::error::{KesticServiceErr, map_provider_err};
use super::meta::MetaTracker;
use super::restic_status::restic_status_with;
use super::restore::mount::ActiveMountEntry;
use super::restore::runner::RestoreClaim;
use super::run::supervision::SupervisionConfig;
use super::state::summary::StatePublication;
use crate::dbus_api::{
    ActiveRunProgressDto, BlockingStateDto, KESTIC_BUS_NAME, ResticStatusDto, SecretStoreStatusDto,
};
use crate::i18n::{DaemonTimeFormat, tr};
use crate::job_view::DEFAULT_JOB_VIEW_DEST;
use crate::monitors::{MonitorBusConfig, read_system_environment};
use crate::secrets::SecretServiceStore;
use crate::tray::{KesticTrayState, TrayHandle, TrayStatus};
use kestic_core::backup::default_state_dir;
use kestic_core::clock::{Clock, SystemClock};
use kestic_core::config::{AppConfig, load_optional_config, save_config};
use kestic_core::destination::sftp::{KnownHostsPathError, KnownHostsPaths};
use kestic_core::diagnostics::{JournalReader, SystemJournalReader};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, ResticProvider, Run, RunId, RunKind, RunStatus,
};
use kestic_core::mount::{MountInspector, SystemMountInspector};
use kestic_core::provider::{ResolvedRestic, ResticLocations, ResticProviderError};
use kestic_core::restic::{CancelHandle, ResticRuntime};
use kestic_core::restore::mount::{FuseMountDriver, SystemFuseMountDriver};
use kestic_core::run::errors::unreadable_items_from_lines;
use kestic_core::run::history::{HistoryError, RunHistory};
use kestic_core::schedule::scheduler::{
    SystemEnvironment, TimezoneSpec, UnmetPrecondition, clear_backup_backoff, format_local_hhmm,
};
use kestic_core::secrets::{SecretError, SecretStore};
use kestic_core::snapshot::query_list::QueryLimits;
use kestic_core::sync::LockUnpoisoned;
use kestic_core::time_text::slot_time;
use kestic_i18n::codes::{BlockingKind, InterruptionReason, PendingReasonCode};
use kestic_i18n::messages::{pause_message, unmet_conditions_message};
use std::collections::{HashMap, HashSet};
use std::env;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use time::OffsetDateTime;
use zbus::Connection;

/// Cache TTL for destination/source availability checks.
pub(super) const AVAILABILITY_CACHE_TTL_SECS: i64 = 60;

/// Cooldown before scheduled runs re-probe a locked password store or unusable restic
/// (`restic version` + Secret Service), so a blocking state is not re-probed on every tick.
const BLOCKING_PROBE_RETRY_SECS: i64 = 60;

/// Probe result tuple cached for the state DTO.
pub(super) type ProbeTuple = (
    ResticStatusDto,
    SecretStoreStatusDto,
    Option<BlockingStateDto>,
);

/// What a restic call needs from [`DaemonCore`], cloned out so the lock is released while the
/// call runs.
#[derive(Clone)]
pub(super) struct ResticDeps {
    pub(super) provider: ResticProvider,
    pub(super) kestic_binary: PathBuf,
    pub(super) secret_store: Arc<dyn SecretStore + Send + Sync>,
    pub(super) clock: Arc<dyn Clock>,
    /// `$XDG_RUNTIME_DIR`, where repository passwords pass to restic in private files.
    pub(super) runtime_dir: Option<PathBuf>,
    /// The ssh configuration file of every ssh call ([`DaemonRunConfig::ssh_config`]).
    pub(super) ssh_config: Option<PathBuf>,
    /// Override for `PATH` when discovering tools and `restic` in tests.
    pub(super) program_search_path: Option<OsString>,
}

impl ResticDeps {
    /// Runtime for the resolved restic binary, without a cache directory.
    pub(super) fn runtime<'a>(&'a self, resolved: &'a ResolvedRestic) -> ResticRuntime<'a> {
        ResticRuntime {
            resolved,
            kestic_binary: &self.kestic_binary,
            secret_store: self.secret_store.as_ref(),
            clock: self.clock.as_ref(),
            cache_dir: None,
            runtime_dir: self.runtime_dir.as_deref(),
            ssh_config: self.ssh_config.as_deref(),
        }
    }
}

/// Optional status override for D-Bus tests covering later daemon states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SimulatedOverallStatus {
    Overdue,
    Paused,
    Waiting,
    PausedAndWaiting,
    MaintenanceRunning,
    RestoreRunning,
}

/// Configuration for starting the Kestic daemon.
#[derive(Clone)]
pub struct DaemonRunConfig {
    pub bus_name: String,
    pub assume_sni_available: bool,
    pub tray_state: KesticTrayState,
    pub ready_file: Option<PathBuf>,
    pub duration: Option<Duration>,
    pub config_path: Option<PathBuf>,
    pub state_dir: Option<PathBuf>,
    pub kestic_binary: Option<PathBuf>,
    pub clock: Arc<dyn Clock>,
    pub secret_store: Option<Arc<dyn SecretStore + Send + Sync>>,
    pub mount_inspector: Option<Arc<dyn MountInspector>>,
    pub mount_driver: Option<Arc<dyn FuseMountDriver>>,
    pub suppress_ui_spawn: bool,
    pub enable_job_view: bool,
    pub job_view_dest: String,
    pub enable_portal_inhibit: bool,
    pub simulated_status: Option<SimulatedOverallStatus>,
    pub timezone: TimezoneSpec,
    pub monitor_bus: MonitorBusConfig,
    pub enable_system_monitors: bool,
    pub enable_scheduler: bool,
    pub enable_binary_watch: bool,
    pub binary_watch_args: Option<Vec<String>>,
    /// `PATH` searched for the programs of the destination types (`ListDestinationTypes`);
    /// `None` uses the daemon's own `PATH`.
    pub program_search_path: Option<OsString>,
    /// Memory limits for the lists of snapshot queries.
    pub query_limits: QueryLimits,
    /// Set on `SIGTERM` ([`super::install_stop_signal`]); the daemon then stops its runs and
    /// ends. `None` without a handler.
    pub stop_signal: Option<Arc<AtomicBool>>,
    /// A configuration file every ssh call of the daemon reads instead of the user's
    /// (see [`KnownHostsPaths::ssh_config`]); `None` reads the user's.
    pub ssh_config: Option<PathBuf>,
    /// The scheduler writes the metadata snapshot of every backup to its destination.
    pub enable_meta_snapshots: bool,
    /// Injectable journal reader for diagnostic exports (`None` uses `SystemJournalReader`).
    pub journal_reader: Option<Arc<dyn JournalReader>>,
    /// Interval between scheduler ticks in the daemon event loop (defaults to 1 s).
    pub scheduler_tick_interval: Duration,
    /// Optional counter incremented once after each scheduler tick completes.
    pub scheduler_tick_counter: Option<Arc<AtomicU64>>,
}

impl Default for DaemonRunConfig {
    fn default() -> Self {
        Self {
            bus_name: KESTIC_BUS_NAME.to_string(),
            assume_sni_available: true,
            tray_state: KesticTrayState {
                status: TrayStatus::Passive,
                ..Default::default()
            },
            ready_file: None,
            duration: None,
            config_path: None,
            state_dir: None,
            kestic_binary: None,
            clock: Arc::new(SystemClock),
            secret_store: None,
            mount_inspector: None,
            mount_driver: None,
            suppress_ui_spawn: false,
            enable_job_view: true,
            job_view_dest: DEFAULT_JOB_VIEW_DEST.to_string(),
            enable_portal_inhibit: true,
            simulated_status: None,
            timezone: TimezoneSpec::System,
            monitor_bus: MonitorBusConfig::default(),
            enable_system_monitors: false,
            enable_scheduler: false,
            enable_binary_watch: false,
            binary_watch_args: None,
            program_search_path: None,
            query_limits: QueryLimits::default(),
            stop_signal: None,
            ssh_config: None,
            enable_meta_snapshots: true,
            journal_reader: None,
            scheduler_tick_interval: Duration::from_secs(1),
            scheduler_tick_counter: None,
        }
    }
}

/// Outcome of running [`super::run_daemon`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonOutcome {
    /// Another daemon already owned the D-Bus name; this instance exited cleanly.
    AlreadyRunning,
    /// This instance acquired the D-Bus lock and ran until requested to stop.
    RanAndStopped,
}

/// The detail of a request refused because the daemon is stopping.
pub(super) const STOPPING: &str = "the daemon is stopping";

/// Why the daemon stopped a run: it ends as `Interrupted`, not as cancelled by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::service) enum Interruption {
    /// The system goes to sleep.
    Sleep,
    /// The daemon got `SIGTERM` (logout, shutdown).
    Stop,
}

impl Interruption {
    /// Language-independent interruption code persisted on the run.
    pub(super) fn reason(self) -> InterruptionReason {
        match self {
            Self::Sleep => InterruptionReason::Sleep,
            Self::Stop => InterruptionReason::Stop,
        }
    }

    /// The run's summary, in the daemon's language.
    pub(super) fn summary(self) -> String {
        tr(&self.reason().message())
    }
}

pub(in crate::service) struct ActiveRunEntry {
    pub(super) run: Run,
    pub(super) backup_id: Option<BackupId>,
    pub(super) backup_name: String,
    pub(super) progress: ActiveRunProgressDto,
    pub(super) cancel: CancelHandle,
    /// Why the run was stopped by the daemon, not the user (it ends as `Interrupted`).
    pub(in crate::service) interruption: Option<Interruption>,
    /// The run holds the exclusive repository lock (a backup's `forget`).
    pub(super) exclusive: bool,
}

impl ActiveRunEntry {
    pub(super) fn is_restore(&self) -> bool {
        matches!(self.run.kind(), RunKind::Restore { .. })
    }

    pub(super) fn is_meta(&self) -> bool {
        matches!(self.run.kind(), RunKind::Meta { .. })
    }

    /// A metadata run outside its `forget` lets a backup start beside it.
    pub(super) fn admits_backup(&self) -> bool {
        self.is_restore() || (self.is_meta() && !self.exclusive)
    }
}

/// Core stateful daemon engine shared between D-Bus interface methods, tray actions, and unit tests.
pub struct DaemonCore {
    pub(super) config_path: PathBuf,
    pub(super) state_dir: PathBuf,
    pub(super) kestic_binary: PathBuf,
    /// `$XDG_RUNTIME_DIR` of the session, read once at start.
    pub(super) runtime_dir: Option<PathBuf>,
    /// [`DaemonRunConfig::ssh_config`].
    pub(super) ssh_config: Option<PathBuf>,
    pub(super) clock: Arc<dyn Clock>,
    pub(crate) secret_store: Arc<dyn SecretStore + Send + Sync>,
    pub(super) mount_inspector: Arc<dyn MountInspector>,
    pub(in crate::service) mount_driver: Arc<dyn FuseMountDriver>,
    pub(in crate::service) active_mounts: HashMap<DestinationId, ActiveMountEntry>,
    pub(in crate::service) unmounting_mounts:
        HashMap<DestinationId, crate::dbus_api::ActiveMountDto>,
    pub(in crate::service) journal_reader: Arc<dyn JournalReader>,
    pub(super) config: AppConfig,
    pub(in crate::service) has_config_file: bool,
    pub(super) config_load_error: Option<String>,
    pub(super) history: RunHistory,
    pub(in crate::service) caches: StateCaches,
    pub(in crate::service) probes: ProbeCache,
    pub(in crate::service) claims: DestinationClaims,
    pub(in crate::service) ephemeral: EphemeralWorkflows,
    /// Per-daemon store for pending SFTP host-key confirmation offers (never locked while holding
    /// `DaemonCore` or across probe/disk I/O).
    pub(in crate::service) host_key_offers: Arc<Mutex<HostKeyOffers>>,
    /// The local day the scheduler last saw. Texts name days relative to today («tomorrow
    /// 12:00»), so a new day rebuilds the state for tray and GUI.
    pub(super) texts_day: Option<kestic_core::time_text::Date>,
    pub(super) sleep_in_progress: bool,
    pub(super) window_active: bool,
    pub(super) window_page: String,
    /// The hint on the first close of the window is on its way to the notification server.
    pub(super) close_hint_in_flight: bool,
    pub(crate) registered_gui_sender: Option<String>,
    simulated_status: Option<SimulatedOverallStatus>,
    icon_theme_path: String,
    pub(super) enable_job_view: bool,
    pub(super) job_view_dest: String,
    pub(super) enable_portal_inhibit: bool,
    pub(super) suppress_ui_spawn: bool,
    pub(super) timezone: TimezoneSpec,
    pub(crate) monitor_bus: MonitorBusConfig,
    program_search_path: Option<OsString>,
    pub(super) enable_system_monitors: bool,
    pub(in crate::service) enable_scheduler: bool,
    pub(super) system_env: SystemEnvironment,
    pub(super) sleep_interrupted_backups: HashSet<BackupId>,
    pub(super) conn: Option<Connection>,
    pub(super) tray: Option<Arc<TrayHandle>>,
    pub(super) shutdown_flag: Arc<AtomicBool>,
    /// The flag of the `SIGTERM` handler, if one is installed.
    stop_signal: Option<Arc<AtomicBool>>,
    pub(super) quit_tx: Option<mpsc::Sender<()>>,
    pub(super) meta: MetaTracker,
}

impl DaemonCore {
    /// Initializes daemon state, opens SQLite `RunHistory`, recovers stuck `Running` runs as
    /// `Interrupted`, initializes baselines, and loads `config.toml` if present.
    pub fn new(run_config: &DaemonRunConfig) -> Result<Self, String> {
        let config_path = match &run_config.config_path {
            Some(p) => p.clone(),
            None => kestic_core::config::default_config_path().map_err(|e| e.to_string())?,
        };
        let state_dir = match &run_config.state_dir {
            Some(d) => d.clone(),
            None => default_state_dir().map_err(|e| e.to_string())?,
        };
        let kestic_binary = match &run_config.kestic_binary {
            Some(p) => p.clone(),
            None => env::current_exe().unwrap_or_else(|_| PathBuf::from("kestic")),
        };

        let secret_store: Arc<dyn SecretStore + Send + Sync> = match &run_config.secret_store {
            Some(store) => Arc::clone(store),
            None => Arc::new(SecretServiceStore::default()),
        };

        let mount_inspector: Arc<dyn MountInspector> = run_config
            .mount_inspector
            .clone()
            .unwrap_or_else(|| Arc::new(SystemMountInspector));

        let mount_driver: Arc<dyn FuseMountDriver> = run_config
            .mount_driver
            .clone()
            .unwrap_or_else(|| Arc::new(SystemFuseMountDriver));

        let journal_reader: Arc<dyn JournalReader> = run_config
            .journal_reader
            .clone()
            .unwrap_or_else(|| Arc::new(SystemJournalReader::new()));

        let history = RunHistory::open(&state_dir).map_err(|e| e.to_string())?;
        // any runs left in `running` state from a hard crash/kill become `interrupted`.
        if let Err(err) = history.mark_interrupted_on_startup(run_config.clock.as_ref()) {
            eprintln!("kestic-daemon: failed to mark interrupted runs on startup: {err}");
        }
        let runs_cache = history.list_runs().unwrap_or_default();
        let meta = MetaTracker::load(run_config.enable_meta_snapshots, &history);

        let (config, has_config_file, config_load_error) = match load_optional_config(&config_path)
        {
            Ok(Some(cfg)) => (cfg, true, None),
            Ok(None) => (AppConfig::default(), false, None),
            Err(err) => (
                AppConfig::default(),
                config_path.exists(),
                Some(err.to_string()),
            ),
        };

        let run_unreadable_cache = load_run_unreadable_cache(&runs_cache, &config);

        let system_env = if run_config.enable_system_monitors {
            read_system_environment(&run_config.monitor_bus)
        } else {
            SystemEnvironment::desktop_connected()
        };

        let cached_probe = probe_restic_and_secrets_raw(
            &config.restic_provider,
            secret_store.as_ref(),
            run_config.program_search_path.as_deref(),
        );

        let mut core = Self {
            config_path,
            state_dir,
            kestic_binary,
            runtime_dir: std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
            ssh_config: run_config.ssh_config.clone(),
            clock: Arc::clone(&run_config.clock),
            secret_store,
            mount_inspector,
            mount_driver,
            active_mounts: HashMap::new(),
            unmounting_mounts: HashMap::new(),
            journal_reader,
            config,
            has_config_file,
            config_load_error,
            history,
            caches: StateCaches::new(runs_cache, run_unreadable_cache),
            probes: ProbeCache::new(cached_probe),
            claims: DestinationClaims::default(),
            ephemeral: EphemeralWorkflows::new(run_config.query_limits),
            host_key_offers: Arc::new(Mutex::new(HostKeyOffers::default())),
            texts_day: None,
            sleep_in_progress: false,
            window_active: false,
            window_page: String::new(),
            close_hint_in_flight: false,
            registered_gui_sender: None,
            simulated_status: run_config.simulated_status,
            icon_theme_path: run_config.tray_state.icon_theme_path.clone(),
            enable_job_view: run_config.enable_job_view,
            job_view_dest: run_config.job_view_dest.clone(),
            enable_portal_inhibit: run_config.enable_portal_inhibit,
            suppress_ui_spawn: run_config.suppress_ui_spawn,
            timezone: run_config.timezone.clone(),
            monitor_bus: run_config.monitor_bus.clone(),
            program_search_path: run_config.program_search_path.clone(),
            enable_system_monitors: run_config.enable_system_monitors,
            enable_scheduler: run_config.enable_scheduler,
            system_env,
            sleep_interrupted_backups: HashSet::new(),
            conn: None,
            tray: None,
            shutdown_flag: Arc::new(AtomicBool::new(false)),
            stop_signal: run_config.stop_signal.clone(),
            quit_tx: None,
            meta,
        };
        core.load_state_caches();
        core.clear_stale_on_connect_pending_runs();
        core.ensure_baselines();
        core.refresh_availability_if_needed(true);
        Ok(core)
    }

    /// Clears stale `Pending` backup rows and persisted backoff state of `Schedule::OnConnect`
    /// backups left over from a prior daemon process, since `OnConnect` arming lives only in
    /// memory for the current mount session.
    fn clear_stale_on_connect_pending_runs(&mut self) {
        let ids: Vec<BackupId> = self
            .config
            .backups
            .iter()
            .filter(|b| matches!(b.schedule, kestic_core::model::Schedule::OnConnect { .. }))
            .map(|b| b.id.clone())
            .collect();
        for id in ids {
            let _ = self.delete_pending_runs_cached(&id);
            let mut rs = self.load_backup_runtime_state(&id);
            if rs.backoff_attempt > 0
                || rs.backoff_until.is_some()
                || rs.backoff_kind.is_some()
                || rs.last_failure_at.is_some()
            {
                clear_backup_backoff(&mut rs);
                let _ = self.store_backup_runtime_state(&id, &rs);
            }
        }
    }

    /// The destination the backup with `id` writes to.
    pub(super) fn backup_destination(
        &self,
        id: &BackupId,
    ) -> Result<Destination, KesticServiceErr> {
        let backup = self
            .config
            .backup(id)
            .ok_or_else(|| KesticServiceErr::NotFound(id.as_str().to_string()))?;
        self.config
            .destination(&backup.destination_id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(backup.destination_id.as_str().to_string()))
    }

    /// The backup with `id` and the destination it writes to.
    pub(super) fn backup_with_destination(
        &self,
        id: &BackupId,
    ) -> Result<(Backup, Destination), KesticServiceErr> {
        let backup = self
            .config
            .backup(id)
            .cloned()
            .ok_or_else(|| KesticServiceErr::NotFound(id.as_str().to_string()))?;
        let dest = self
            .config
            .destination(&backup.destination_id)
            .cloned()
            .ok_or_else(|| {
                KesticServiceErr::NotFound(backup.destination_id.as_str().to_string())
            })?;
        Ok((backup, dest))
    }

    /// The `PATH` the daemon starts restic with: the configured one, else its own.
    pub(crate) fn program_search_path(&self) -> Option<OsString> {
        self.program_search_path
            .clone()
            .or_else(|| std::env::var_os("PATH"))
    }

    pub(super) fn restic_deps(&self) -> ResticDeps {
        ResticDeps {
            provider: self.config.restic_provider.clone(),
            kestic_binary: self.kestic_binary.clone(),
            secret_store: Arc::clone(&self.secret_store),
            clock: Arc::clone(&self.clock),
            runtime_dir: self.runtime_dir.clone(),
            ssh_config: self.ssh_config.clone(),
            program_search_path: self.program_search_path.clone(),
        }
    }

    /// The `known_hosts` files of this process with the daemon's ssh configuration file.
    pub(super) fn known_hosts_paths(&self) -> Result<KnownHostsPaths, KnownHostsPathError> {
        KnownHostsPaths::from_env().map(|paths| paths.with_ssh_config(self.ssh_config.as_deref()))
    }

    pub(super) fn supervision_config(&self) -> SupervisionConfig {
        SupervisionConfig {
            enable_job_view: self.enable_job_view,
            job_view_dest: self.job_view_dest.clone(),
            enable_portal_inhibit: self.enable_portal_inhibit,
            monitor_bus: self.monitor_bus.clone(),
            enable_system_monitors: self.enable_system_monitors,
        }
    }

    pub fn history(&self) -> &RunHistory {
        &self.history
    }

    /// Whether a backup or maintenance run holds or claims `dest_id`. Restores and metadata
    /// runs keep their own accounting: they run beside backups ([`Self::has_active_meta`]).
    pub(super) fn is_destination_busy(&self, dest_id: &DestinationId) -> bool {
        self.claims.is_destination_busy(dest_id)
    }

    /// Whether a run or key flow on `dest_id` holds the exclusive lock (key flow, maintenance,
    /// or a backup in its `forget`); a restore waits for it.
    pub(super) fn has_exclusive_run(&self, dest_id: &DestinationId) -> bool {
        self.claims.has_exclusive_run(dest_id)
    }

    /// Marks run `run_id` as holding the exclusive lock unless a restore runs on `dest_id`;
    /// returns whether it may go on.
    pub(super) fn claim_exclusive_phase(
        &mut self,
        run_id: &RunId,
        dest_id: &DestinationId,
    ) -> bool {
        self.claims.claim_exclusive_phase(run_id, dest_id)
    }

    pub(super) fn upsert_run_cached(
        &mut self,
        run: &Run,
        secrets: &[&str],
    ) -> Result<(), HistoryError> {
        self.caches.upsert_run(&mut self.history, run, secrets)
    }

    pub(super) fn delete_pending_runs_cached(
        &mut self,
        backup_id: &BackupId,
    ) -> Result<(), HistoryError> {
        self.caches.delete_pending_runs(&self.history, backup_id)
    }

    pub(super) fn last_successful_backup_at_cached(
        &self,
        backup_id: &BackupId,
    ) -> Option<OffsetDateTime> {
        self.caches.last_successful_backup_at(backup_id)
    }

    pub(super) fn ensure_baselines(&mut self) {
        let now = self.clock.now_utc();
        let backup_ids: Vec<BackupId> = self.config.backups.iter().map(|b| b.id.clone()).collect();
        for id in &backup_ids {
            let mut rs = self.load_backup_runtime_state(id);
            if rs.baseline_at.is_none() {
                rs.baseline_at = Some(now);
                let _ = self.store_backup_runtime_state(id, &rs);
            }
        }
        let dest_ids: Vec<DestinationId> = self
            .config
            .destinations
            .iter()
            .map(|d| d.id.clone())
            .collect();
        for id in &dest_ids {
            let mut ds = self.load_destination_maintenance_state(id);
            if ds.baseline_at.is_none() {
                ds.baseline_at = Some(now);
                let _ = self.store_destination_maintenance_state(id, &ds);
            }
        }
    }

    /// Stores a fresh probe result; a blocking result arms the scheduled re-probe cooldown
    /// ([`BLOCKING_PROBE_RETRY_SECS`]), a clean result clears it.
    pub(super) fn record_probe(&mut self, probe: ProbeTuple) {
        self.probes.record_probe(probe, self.clock.now_utc());
    }

    /// Whether scheduled starts must wait because the last probe found a blocking state
    /// (locked password store / unusable restic) and its re-probe cooldown is still running.
    pub(super) fn scheduled_probe_blocked(&self, now: OffsetDateTime) -> bool {
        self.probes.scheduled_probe_blocked(now)
    }

    fn format_pause_label(
        &self,
        paused_since: OffsetDateTime,
        paused_until: Option<OffsetDateTime>,
        now: OffsetDateTime,
    ) -> String {
        let since_str = format_local_hhmm(paused_since, &self.timezone);
        let until_str =
            paused_until.map(|until| slot_time(until, now, &self.timezone, &DaemonTimeFormat));
        tr(&pause_message(&since_str, until_str.as_deref()))
    }

    /// Daemon-language «Condition not met: …» for the unmet preconditions (notifications, run
    /// history of skipped backups).
    pub(super) fn localized_unmet_conditions(&self, items: &[UnmetPrecondition]) -> String {
        let parts: Vec<String> = items
            .iter()
            .map(|item| {
                let allowed = match item {
                    UnmetPrecondition::AllowedNetworkMismatch { allowed } => allowed.as_slice(),
                    _ => &[],
                };
                tr(&PendingReasonCode::from(item)
                    .condition_message(self.system_env.battery_percent, allowed))
            })
            .collect();
        tr(&unmet_conditions_message(&parts.join(", ")))
    }

    /// Daemon-language «Waiting: …» line of an unmet precondition (run history).
    pub(super) fn localized_pending_reason(
        &self,
        item: &UnmetPrecondition,
        backoff_until: Option<OffsetDateTime>,
        now: OffsetDateTime,
    ) -> String {
        let hint =
            backoff_until.map_or_default(|u| slot_time(u, now, &self.timezone, &DaemonTimeFormat));
        tr(&PendingReasonCode::from(item).waiting_message(&hint))
    }

    pub(super) fn persist_config(&mut self, next: AppConfig) -> Result<(), KesticServiceErr> {
        if let Some(ref load_err) = self.config_load_error {
            return Err(KesticServiceErr::InvalidInput(format!(
                "refusing to overwrite incompatible config.toml: {load_err}"
            )));
        }
        save_config(&self.config_path, &next).map_err(super::error::map_config_err)?;
        self.config = next;
        self.has_config_file = true;
        self.probes.last_availability_check = None;
        Ok(())
    }

    pub(crate) fn set_window_active_state(&mut self, active: bool, page: &str) {
        self.window_active = active;
        self.window_page = page.to_string();
    }

    pub(crate) fn set_expert_mode(&mut self, enabled: bool) -> Result<(), KesticServiceErr> {
        let mut next = self.config.clone();
        next.expert_mode = enabled;
        self.persist_config(next)
    }

    pub(crate) fn set_recovery_kit_reminder(
        &mut self,
        interval_months: u32,
    ) -> Result<(), KesticServiceErr> {
        if !kestic_core::config::is_valid_recovery_kit_reminder_months(interval_months) {
            return Err(KesticServiceErr::InvalidInput(format!(
                "recovery_kit_reminder_months must be 0, 6, or 12, got {interval_months}"
            )));
        }
        let mut next = self.config.clone();
        next.recovery_kit_reminder_months = interval_months;
        self.persist_config(next)
    }

    /// Cancels the active run `run_id`, or a restore that still waits for maintenance (it ends
    /// as cancelled without starting).
    pub(crate) fn cancel_run(&mut self, run_id: &str) -> Result<(), KesticServiceErr> {
        let id = super::error::parse_run_id(run_id)?;
        if let Some(entry) = self.claims.active_runs.get(&id) {
            if let Some(bid) = &entry.backup_id {
                self.ephemeral.armed_on_connect.remove(bid);
            }
            entry.cancel.cancel();
            return Ok(());
        }
        if self.cancel_pending_restore(&id) {
            return Ok(());
        }
        Err(KesticServiceErr::NotFound(run_id.to_string()))
    }

    pub(super) fn cancel_any_active_run(&self) -> bool {
        self.claims.cancel_all()
    }

    /// Whether the daemon is stopping: nothing new starts. Also true from the moment `SIGTERM`
    /// arrives, before the event loop notices it.
    pub(super) fn stopping(&self) -> bool {
        self.shutdown_flag.load(Ordering::SeqCst) || self.signal_received()
    }

    /// Whether `SIGTERM` has arrived.
    fn signal_received(&self) -> bool {
        self.stop_signal
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::SeqCst))
    }

    pub(crate) fn request_shutdown(&mut self) {
        self.claims.interrupt_and_cancel_all(Interruption::Stop);
        self.shutdown_flag.store(true, Ordering::SeqCst);
        if let Some(tx) = &self.quit_tx {
            let _ = tx.send(());
        }
    }
}

/// Parses the unreadable items of the last finished run of every configured backup from its
/// log file (startup only, before the `DaemonCore` is shared).
fn load_run_unreadable_cache(runs: &[Run], config: &AppConfig) -> HashMap<RunId, Vec<String>> {
    let mut cache = HashMap::new();
    for backup in &config.backups {
        let last = runs.iter().find(|r| {
            r.is_backup_run_of(&backup.id)
                && !matches!(r.status(), RunStatus::Pending | RunStatus::Running)
        });
        if let Some(run) = last
            && run.status() == RunStatus::Warning
            && let Some(path) = run.log_path()
            && std::fs::metadata(path).is_ok_and(|m| m.is_file())
            && let Ok(content) = std::fs::read_to_string(path)
        {
            cache.insert(
                run.id().clone(),
                unreadable_items_from_lines(content.lines()),
            );
        }
    }
    cache
}

fn probe_restic_and_secrets_raw(
    provider: &ResticProvider,
    secret_store: &dyn SecretStore,
    search_path: Option<&std::ffi::OsStr>,
) -> ProbeTuple {
    probe_restic_and_secrets_resolved(provider, secret_store, search_path).0
}

/// Probes restic and the password store once, returning the probe tuple and, if usable,
/// the resolved restic binary.
fn probe_restic_and_secrets_resolved(
    provider: &ResticProvider,
    secret_store: &dyn SecretStore,
    search_path: Option<&std::ffi::OsStr>,
) -> (ProbeTuple, Result<ResolvedRestic, ResticProviderError>) {
    probe_restic_and_secrets_with(
        provider,
        &ResticLocations::from_search_path(search_path),
        secret_store,
    )
}

/// [`probe_restic_and_secrets_resolved`] with the system and the app-managed restic at
/// `locations`.
pub(super) fn probe_restic_and_secrets_with(
    provider: &ResticProvider,
    locations: &ResticLocations,
    secret_store: &dyn SecretStore,
) -> (ProbeTuple, Result<ResolvedRestic, ResticProviderError>) {
    let (restic_status, resolved_res) = restic_status_with(provider, locations);

    let secret_status = match secret_store.check_availability() {
        Ok(()) => SecretStoreStatusDto {
            available: true,
            locked: false,
            detail: None,
        },
        Err(SecretError::LockedOrPromptRequired(msg)) => SecretStoreStatusDto {
            available: false,
            locked: true,
            detail: Some(msg),
        },
        Err(err) => SecretStoreStatusDto {
            available: false,
            locked: false,
            detail: Some(err.to_string()),
        },
    };

    let blocking = blocking_state(&restic_status, &secret_status);

    ((restic_status, secret_status, blocking), resolved_res)
}

/// The blocking state: a locked password store first, then an unusable restic.
fn blocking_state(
    restic_status: &ResticStatusDto,
    secret_status: &SecretStoreStatusDto,
) -> Option<BlockingStateDto> {
    let kind = if !secret_status.available {
        BlockingKind::SecretStoreLocked
    } else if !restic_status.valid {
        BlockingKind::ResticUnavailable
    } else {
        return None;
    };
    Some(BlockingStateDto { kind })
}

/// Checks the system and the app-managed restic again and stores the new restic status; the
/// password store keeps its last status.
pub(super) fn refresh_restic_probe_unlocked(shared: &Arc<Mutex<DaemonCore>>) {
    let (provider, search_path) = {
        let guard = shared.lock_unpoisoned();
        (
            guard.config.restic_provider.clone(),
            guard.program_search_path.clone(),
        )
    };
    let (restic_status, _) = restic_status_with(
        &provider,
        &ResticLocations::from_search_path(search_path.as_deref()),
    );
    let mut guard = shared.lock_unpoisoned();
    // A source set meanwhile was checked by its own call.
    if guard.config.restic_provider != provider {
        return;
    }
    let secret_status = guard.probes.cached_probe.1.clone();
    let blocking = blocking_state(&restic_status, &secret_status);
    guard.record_probe((restic_status, secret_status, blocking));
}

/// Error for a locked password store; `detail` is the reason the probe reported.
fn secret_store_locked(detail: Option<String>) -> KesticServiceErr {
    KesticServiceErr::SecretStoreLocked(
        detail.unwrap_or_else(|| "password store is locked".to_string()),
    )
}

/// Probes the password store and restic (one `restic version`) before a call that needs both.
///
/// Returns the probe for caching and the resolved restic, or the error to report: a locked
/// store takes precedence over a restic problem.
pub(super) fn probe_for_run(
    provider: &ResticProvider,
    secret_store: &dyn SecretStore,
    search_path: Option<&std::ffi::OsStr>,
) -> (ProbeTuple, Result<ResolvedRestic, KesticServiceErr>) {
    let (probe, resolved) = probe_restic_and_secrets_resolved(provider, secret_store, search_path);
    let result = match resolved {
        Ok(resolved) if probe.1.available => Ok(resolved),
        Err(err) if probe.1.available => Err(map_provider_err(&err)),
        _ => Err(secret_store_locked(probe.1.detail.clone())),
    };
    (probe, result)
}

/// Resolves the restic binary for a preview run; on failure the probe is cached for the
/// scheduler's re-probe cooldown.
pub(super) fn resolve_restic_recording_probe(
    shared: &Arc<Mutex<DaemonCore>>,
    deps: &ResticDeps,
) -> Result<ResolvedRestic, KesticServiceErr> {
    let (probe, resolved) = probe_for_run(
        &deps.provider,
        deps.secret_store.as_ref(),
        deps.program_search_path.as_deref(),
    );
    resolved.inspect_err(|_| shared.lock_unpoisoned().record_probe(probe))
}

/// Probes the password store and restic before a backup/maintenance run (one `restic version`).
///
/// On failure the probe is cached (arming the scheduled re-probe cooldown), the destination
/// claim is released, and the matching error is returned.
pub(super) fn probe_before_run(
    shared: &Arc<Mutex<DaemonCore>>,
    provider: &ResticProvider,
    secret_store: &dyn SecretStore,
    dest_id: &DestinationId,
    claim_guard: &mut DestinationClaimGuard,
) -> Result<(ProbeTuple, ResolvedRestic), KesticServiceErr> {
    let search_path = shared.lock_unpoisoned().program_search_path.clone();
    let (probe, result) = probe_for_run(provider, secret_store, search_path.as_deref());
    match result {
        Ok(resolved) => Ok((probe, resolved)),
        Err(err) => {
            {
                let mut guard = shared.lock_unpoisoned();
                guard.record_probe(probe);
                guard.release_claim(dest_id, claim_guard);
            }
            super::removable::trigger_pending_removable_reprobe(shared, dest_id);
            Err(err)
        }
    }
}

pub(crate) fn refresh_probe_unlocked(shared: &Arc<Mutex<DaemonCore>>) {
    let (provider, secret_store, search_path) = {
        let guard = shared.lock_unpoisoned();
        (
            guard.config.restic_provider.clone(),
            Arc::clone(&guard.secret_store),
            guard.program_search_path.clone(),
        )
    };
    let probe =
        probe_restic_and_secrets_raw(&provider, secret_store.as_ref(), search_path.as_deref());
    let mut guard = shared.lock_unpoisoned();
    guard.record_probe(probe);
}

pub(crate) fn set_restic_provider_unlocked(
    shared: &Arc<Mutex<DaemonCore>>,
    provider_json: &str,
) -> Result<(ResticStatusDto, StatePublication), KesticServiceErr> {
    let provider: ResticProvider = serde_json::from_str(provider_json)
        .map_err(|e| KesticServiceErr::InvalidInput(format!("invalid provider JSON: {e}")))?;
    let (secret_store, search_path) = {
        let guard = shared.lock_unpoisoned();
        (
            Arc::clone(&guard.secret_store),
            guard.program_search_path.clone(),
        )
    };
    let locations = ResticLocations::from_search_path(search_path.as_deref());
    let (probe, resolved) =
        probe_restic_and_secrets_with(&provider, &locations, secret_store.as_ref());
    let not_installed = || {
        KesticServiceErr::InvalidInput("the restic managed by Kestic is not installed".to_string())
    };
    let binary = match resolved {
        Ok(resolved) => resolved.binary,
        Err(_) if provider == ResticProvider::AppManaged && probe.0.app_managed.is_none() => {
            return Err(not_installed());
        }
        Err(err) => return Err(map_provider_err(&err)),
    };
    let mut restic_status = probe.0.clone();

    let mut guard = shared.lock_unpoisoned();
    // `RemoveAppManagedRestic` deletes under this lock, so a binary removed since the check
    // above is gone by now; a link to it then points nowhere.
    if !binary.exists() {
        return Err(if provider == ResticProvider::AppManaged {
            not_installed()
        } else {
            KesticServiceErr::ResticUnavailable(format!("{} was removed", binary.display()))
        });
    }
    let mut next = guard.config.clone();
    next.restic_provider = provider;
    guard.persist_config(next)?;
    guard.record_probe(probe);
    restic_status.install_id = guard.running_restic_install();
    Ok((restic_status, guard.state_publication()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kestic_core::clock::FakeClock;
    use kestic_core::model::{DestinationKind, PendingReason, Schedule, Source, TimeOfDay};
    use kestic_core::run::history::{BackoffKind, BackupRuntimeState};

    /// AC-M9-706-4: daemon startup clears both stale `Pending` rows and persisted backoff state
    /// for `Schedule::OnConnect` backups so an interrupted prior run cannot surface a phantom
    /// `PendingReasonCode::Backoff` + `pending_retry_at_unix` after restart, while leaving
    /// non-`OnConnect` backups' persisted backoff intact.
    #[test]
    fn ac_m9_706_4_startup_clears_stale_on_connect_pending_runs_and_backoff_state() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config_path = dir.path().join("config.toml");
        let state_dir = dir.path().join("state");
        let usb_repo = dir.path().join("usb/repo");
        let local_repo = dir.path().join("local/repo");
        let src_dir = dir.path().join("src");
        std::fs::create_dir_all(&usb_repo).expect("mkdir usb");
        std::fs::create_dir_all(&local_repo).expect("mkdir local");
        std::fs::create_dir_all(&src_dir).expect("mkdir src");

        let mut usb =
            Destination::new("USB", DestinationKind::Local { path: usb_repo }).expect("usb dest");
        usb.is_removable = true;
        usb.fs_uuid = Some("uuid-restart".to_string());
        let local = Destination::new("Local", DestinationKind::Local { path: local_repo })
            .expect("local dest");

        let mut on_connect_bk = Backup::new(
            "OnConnectBk",
            Source::folder(src_dir.clone()),
            usb.id.clone(),
        )
        .expect("on_connect backup");
        on_connect_bk.schedule = Schedule::OnConnect {
            min_interval_hours: 24,
        };
        let mut daily_bk =
            Backup::new("DailyBk", Source::folder(src_dir), local.id.clone()).expect("daily");
        daily_bk.schedule = Schedule::Daily {
            time: TimeOfDay::NOON,
        };

        let app_cfg = AppConfig {
            destinations: vec![usb, local],
            backups: vec![on_connect_bk.clone(), daily_bk.clone()],
            ..Default::default()
        };
        save_config(&config_path, &app_cfg).expect("save config");

        let now = time::macros::datetime!(2026-12-01 12:00:00 UTC);
        let clock = FakeClock::new(now);
        let mut history = RunHistory::open(&state_dir).expect("open history");

        // Prior interrupted run + stale pending backoff row + persisted backoff state.
        let mut interrupted =
            Run::new_backup(&clock, &on_connect_bk).expect("new interrupted backup run");
        interrupted
            .finish_interrupted(&clock, None, Some(InterruptionReason::Stop))
            .expect("finish interrupted");
        history
            .upsert_run(&interrupted, &[])
            .expect("upsert interrupted");

        let stale_pending = Run::new_pending_backup(&clock, &on_connect_bk, PendingReason::Backoff)
            .expect("new pending backup run");
        history
            .upsert_run(&stale_pending, &[])
            .expect("upsert stale pending");

        let backoff_state = BackupRuntimeState {
            backoff_attempt: 2,
            backoff_until: Some(now + time::Duration::minutes(15)),
            backoff_kind: Some(BackoffKind::Lock),
            last_failure_at: Some(now),
            ..Default::default()
        };
        history
            .upsert_backup_runtime_state(&on_connect_bk.id, &backoff_state)
            .expect("persist on_connect backoff");
        history
            .upsert_backup_runtime_state(&daily_bk.id, &backoff_state)
            .expect("persist daily backoff");
        drop(history);

        // Restart daemon.
        let run_cfg = DaemonRunConfig {
            config_path: Some(config_path),
            state_dir: Some(state_dir),
            clock: Arc::new(FakeClock::new(now + time::Duration::seconds(30))),
            enable_scheduler: false,
            enable_system_monitors: false,
            ..Default::default()
        };
        let mut core = DaemonCore::new(&run_cfg).expect("restart core");

        // Stale pending run for OnConnect must be deleted.
        let has_pending = core
            .history
            .list_runs()
            .expect("list runs")
            .iter()
            .any(|r| r.is_backup_run_of(&on_connect_bk.id) && r.status() == RunStatus::Pending);
        assert!(
            !has_pending,
            "stale OnConnect Pending row must be removed on daemon startup"
        );

        // Persisted and cached backoff state for OnConnect must be cleared.
        let persisted_oc = core
            .history
            .get_backup_runtime_state(&on_connect_bk.id)
            .expect("get persisted on_connect state");
        assert_eq!(persisted_oc.backoff_attempt, 0);
        assert_eq!(persisted_oc.backoff_until, None);
        assert_eq!(persisted_oc.backoff_kind, None);
        assert_eq!(persisted_oc.last_failure_at, None);

        let cached_oc = core.load_backup_runtime_state(&on_connect_bk.id);
        assert_eq!(cached_oc.backoff_attempt, 0);
        assert_eq!(cached_oc.backoff_until, None);
        assert_eq!(cached_oc.backoff_kind, None);
        assert_eq!(cached_oc.last_failure_at, None);

        // State DTO must not surface a phantom PendingReasonCode::Backoff or retry timestamp.
        let state_dto = core.state_publication();
        let oc_summary = state_dto
            .state_dto()
            .backups
            .iter()
            .find(|b| b.backup.id == on_connect_bk.id)
            .expect("on_connect summary");
        assert_ne!(
            oc_summary.pending_primary_code,
            Some(PendingReasonCode::Backoff),
            "restarted daemon must not surface phantom Backoff for unarmed OnConnect backup"
        );
        assert!(
            !oc_summary
                .pending_reason_codes
                .contains(&PendingReasonCode::Backoff),
            "pending_reason_codes must not contain Backoff after restart"
        );
        assert_eq!(
            oc_summary.pending_retry_at_unix, None,
            "pending_retry_at_unix must be None after restart for unarmed OnConnect backup"
        );

        // Non-OnConnect backup must keep its persisted backoff state across restart.
        let persisted_daily = core
            .history
            .get_backup_runtime_state(&daily_bk.id)
            .expect("get persisted daily state");
        assert_eq!(persisted_daily.backoff_attempt, 2);
        assert_eq!(
            persisted_daily.backoff_until,
            Some(now + time::Duration::minutes(15))
        );
        assert_eq!(persisted_daily.backoff_kind, Some(BackoffKind::Lock));
        assert_eq!(persisted_daily.last_failure_at, Some(now));
    }
}
