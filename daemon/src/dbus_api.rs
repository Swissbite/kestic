// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Versioned D-Bus API v1 (`net.daester.Kestic1`) shared DTOs, error types, and client proxy
//! (`docs/spec/dbus-api.md`).

use kestic_core::backup::{BackupDryRunResult, ForgetPreviewResult};
use kestic_core::config::AppConfig;
use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::excludes::{ExcludeLintWarning, ExcludePathTestResult};
use kestic_core::keys::recovery_kit::{KitHint, KitHintInput, kit_hint};
use kestic_core::maintenance::PrunePreviewSummary;
use kestic_core::model::{
    Backup, Destination, DestinationId, ExcludeRules, MaintenanceSchedule, NestedSourceConflict,
    NotificationSettings, RetentionPolicy, Run, Source,
};
use kestic_core::provider::MIN_RESTIC_VERSION;
use kestic_core::restic::RecoveryAction;
pub use kestic_core::restore::RestoreTarget;
pub use kestic_core::restore::preview::RestorePreviewEntry as RestorePreviewEntryDto;
pub use kestic_core::restore::target::OriginalLocation as RestoreOriginalDto;
use kestic_core::schedule::scheduler::PauseDuration;
use kestic_core::secrets::SecretValue;
use kestic_core::snapshot::delete::DeleteSnapshotsPreview;
pub use kestic_core::snapshot::diff::DiffChange as DiffChangeDto;
pub use kestic_core::snapshot::find::{FindHit as FindHitDto, FindScope};
use kestic_core::snapshot::foreign_cleanup::ForeignCleanupPreview;
pub use kestic_core::snapshot::ls::LsEntry as LsEntryDto;
pub use kestic_core::snapshot::query_list::{PageFilter, PageRequest as SnapshotQueryPage};
use kestic_core::snapshot::{ResticSnapshot, SnapshotSummary};
use kestic_i18n::codes::{
    BlockedReason, BlockingKind, ConnectionNoteCode, ConnectionTestCode, DestinationUpdateOutcome,
    EjectOutcome, ErrorKind, PendingReasonCode, ResticInstallCode, ResticInstallOutcome,
    ResticInstallPhase, ResticPathProblem, ResticSourceCode, ResticStatusCode, ServiceErrorCode,
    SkipReason, SourceStatus,
};
pub use kestic_i18n::codes::{
    KeyRole, OverallStatusKind, RestoreNoteCode, RestoreOutcome, RestoreOverwrite,
    RestoreTargetCode, RunKindCode, RunProgressPhase, SnapshotChange, SnapshotQueryKind,
    TestRecoveryKitStatus,
};
use kestic_i18n::messages::{ActiveRunInfo, Message, OverallCounts, ResticStatusParams};

use crate::tray::TrayStatus;
use kestic_core::destination::types::DestinationTypeStatus;
use kestic_core::snapshot::query_list::ListPage;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use zbus::{Connection, DBusError, block_on};

/// Well-known session bus name used as the daemon single-instance lock.
pub const KESTIC_BUS_NAME: &str = "net.daester.Kestic";

/// Primary object path exported by the Kestic daemon.
pub const KESTIC_OBJECT_PATH: &str = "/net/daester/Kestic";

/// Versioned v1 D-Bus interface name.
pub const KESTIC_INTERFACE_V1: &str = "net.daester.Kestic1";

mod client;
pub mod proxy;
pub(crate) use client::to_json_arg;
pub use client::{KesticClient, KitActivation};

/// D-Bus error hierarchy under `net.daester.Kestic.Error.*`.
#[derive(DBusError, Debug, Clone)]
#[zbus(prefix = "net.daester.Kestic.Error")]
pub enum KesticDbusError {
    #[zbus(error)]
    ZBus(zbus::Error),
    InvalidInput(String),
    NotFound(String),
    InUse(String),
    ManualRunBlocked(String),
    DestinationUnreachable(String),
    WrongPassword(String),
    AuthFailed(String),
    SecretStoreLocked(String),
    ResticUnavailable(String),
    AlreadyRunning(String),
    LockInUse(String),
    DuplicateLocation(String),
    HostKeyUnknown(String),
    HostKeyChanged(String),
    PreviewRequired(String),
    RestoreRunning(String),
    KeyFlowFailed(String),
    Conflict(String),
    NotWritable(String),
    InvalidPassword(String),
    ReadOnlyDestination(String),
    FuseUnavailable(String),
    MountBusy(String),
    DriveBusy(String),
    Internal(String),
}

impl KesticDbusError {
    /// Code of the error (its D-Bus name); the message is raw detail only (`dbus-api.md`).
    pub fn code(&self) -> ServiceErrorCode {
        match self {
            Self::ZBus(_) => ServiceErrorCode::DaemonUnreachable,
            Self::InvalidInput(_) => ServiceErrorCode::InvalidInput,
            Self::NotFound(_) => ServiceErrorCode::NotFound,
            Self::InUse(_) => ServiceErrorCode::InUse,
            Self::ManualRunBlocked(_) => ServiceErrorCode::ManualRunBlocked,
            Self::DestinationUnreachable(_) => ServiceErrorCode::DestinationUnreachable,
            Self::WrongPassword(_) => ServiceErrorCode::WrongPassword,
            Self::AuthFailed(_) => ServiceErrorCode::AuthFailed,
            Self::SecretStoreLocked(_) => ServiceErrorCode::SecretStoreLocked,
            Self::ResticUnavailable(_) => ServiceErrorCode::ResticUnavailable,
            Self::AlreadyRunning(_) => ServiceErrorCode::AlreadyRunning,
            Self::LockInUse(_) => ServiceErrorCode::LockInUse,
            Self::DuplicateLocation(_) => ServiceErrorCode::DuplicateLocation,
            Self::HostKeyUnknown(_) => ServiceErrorCode::HostKeyUnknown,
            Self::HostKeyChanged(_) => ServiceErrorCode::HostKeyChanged,
            Self::PreviewRequired(_) => ServiceErrorCode::PreviewRequired,
            Self::RestoreRunning(_) => ServiceErrorCode::RestoreRunning,
            Self::KeyFlowFailed(_) => ServiceErrorCode::KeyFlowFailed,
            Self::Conflict(_) => ServiceErrorCode::Conflict,
            Self::NotWritable(_) => ServiceErrorCode::NotWritable,
            Self::InvalidPassword(_) => ServiceErrorCode::InvalidPassword,
            Self::ReadOnlyDestination(_) => ServiceErrorCode::ReadOnlyDestination,
            Self::FuseUnavailable(_) => ServiceErrorCode::FuseUnavailable,
            Self::MountBusy(_) => ServiceErrorCode::MountBusy,
            Self::DriveBusy(_) => ServiceErrorCode::DriveBusy,
            Self::Internal(_) => ServiceErrorCode::Internal,
        }
    }

    /// Blocked reason of a `ManualRunBlocked` error (its message is the reason code).
    pub fn blocked_reason(&self) -> Option<BlockedReason> {
        match self {
            Self::ManualRunBlocked(code) => BlockedReason::parse(code),
            _ => None,
        }
    }
}

/// Restic binary probe state reported to GUI & Tray.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResticStatusDto {
    pub valid: bool,
    pub binary_path: Option<String>,
    pub version: Option<String>,
    /// Why restic is unusable (`None` while `valid`).
    pub error_kind: Option<ResticStatusCode>,
    pub found_version: Option<String>,
    /// Raw reason for `invalid_custom_path` / detail for `unreadable_version`.
    #[serde(default)]
    pub detail: Option<String>,
    /// Why the path of `invalid_custom_path` cannot be used.
    #[serde(default)]
    pub path_problem: Option<ResticPathProblem>,
    /// The configured restic source.
    #[serde(default = "default_restic_source")]
    pub source: ResticSourceCode,
    /// The restic in `PATH`, `None` when there is none.
    #[serde(default)]
    pub system: Option<ResticBinaryDto>,
    /// The restic managed by Kestic, `None` when it is not installed.
    #[serde(default)]
    pub app_managed: Option<ResticBinaryDto>,
    /// The app-managed restic is the source, but the system restic is now recent enough.
    #[serde(default)]
    pub offer_switch_to_system: bool,
    /// The installation of the app-managed restic that is running.
    #[serde(default)]
    pub install_id: Option<String>,
}

fn default_restic_source() -> ResticSourceCode {
    ResticSourceCode::Automatic
}

/// One restic binary Kestic found (`ResticStatusDto.system`, `.app_managed`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResticBinaryDto {
    pub path: String,
    /// The version it reports, also when it is too old; `None` when it cannot be read.
    pub version: Option<String>,
    /// It reports a version below the minimum.
    pub too_old: bool,
}

/// Secret store probe state reported to GUI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretStoreStatusDto {
    pub available: bool,
    pub locked: bool,
    /// Raw error of the password store (not translated).
    pub detail: Option<String>,
}

/// Blocking state rendered in the window header (`docs/spec/ui/zustaende.md`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockingStateDto {
    /// Parameters for `restic_unavailable` come from `ResticStatusDto`.
    pub kind: BlockingKind,
}

/// Cached destination reachability check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DestinationAvailabilityDto {
    pub destination_id: String,
    pub reachable: bool,
    pub detail: Option<String>,
    pub checked_at_unix: i64,
}

impl DestinationAvailabilityDto {
    /// Reachability of `destination_id` from the outcome of a preflight check.
    pub(crate) fn from_probe<E: std::fmt::Display>(
        destination_id: &DestinationId,
        probe: &Result<(), E>,
        checked_at_unix: i64,
    ) -> Self {
        Self {
            destination_id: destination_id.as_str().to_string(),
            reachable: probe.is_ok(),
            detail: probe.as_ref().err().map(ToString::to_string),
            checked_at_unix,
        }
    }
}

/// Combined availability of a backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupAvailabilityDto {
    pub backup_id: String,
    pub source_available: bool,
    pub destination_available: bool,
    pub available: bool,
    /// `source_unavailable` | `destination_unreachable` when `!available`.
    pub blocked_reason: Option<BlockedReason>,
    /// Source check code when the source is unavailable.
    #[serde(default)]
    pub source_status: Option<SourceStatus>,
}

/// Progress snapshot for an active run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveRunProgressDto {
    pub run_id: String,
    /// Backup, maintenance or restore.
    #[serde(default)]
    pub kind: RunKindCode,
    pub backup_id: Option<String>,
    pub backup_name: String,
    /// `scanning` until restic knows the total, then `scan_finished`.
    #[serde(default)]
    pub phase: RunProgressPhase,
    /// 0–100; 0 while scanning, never falls afterwards.
    pub percent_done: f64,
    pub bytes_done: u64,
    /// 0 while scanning.
    pub total_bytes: u64,
    #[serde(default)]
    pub files_done: u64,
    pub speed_bps: u64,
    /// 0 = unknown.
    pub seconds_remaining: u64,
    /// Count of restic JSON `error` lines received on stderr so far during the run.
    #[serde(default)]
    pub errors: u64,
}

/// Overall system + tray status summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OverallStatusDto {
    pub kind: OverallStatusKind,
    pub(crate) tray_status: TrayStatus,
    pub(crate) overlay_icon: String,
    pub(crate) failed_count: usize,
    pub(crate) warning_count: usize,
    pub overdue_count: usize,
    pub(crate) running_count: usize,
    pub(crate) waiting_count: usize,
    pub paused: bool,
    #[serde(default)]
    pub now_unix: i64,
    #[serde(default)]
    pub paused_since_unix: Option<i64>,
    #[serde(default)]
    pub paused_until_unix: Option<i64>,
    #[serde(default)]
    pub(crate) next_scheduled_backup_name: Option<String>,
    #[serde(default)]
    pub next_scheduled_at_unix: Option<i64>,
    pub active_run_progress: Option<ActiveRunProgressDto>,
    pub backups_have_attention: bool,
    pub destinations_have_attention: bool,
}

/// Enriched backup item returned in `DaemonStateDto`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSummaryDto {
    pub backup: Backup,
    /// Check value over the saved backup (`dbus-api.md` §Revision); `UpdateBackup` takes it.
    pub revision: String,
    pub destination_name: String,
    pub last_run: Option<Run>,
    pub active_run: Option<Run>,
    pub availability: BackupAvailabilityDto,
    pub has_error: bool,
    pub is_overdue: bool,
    pub error_action: Option<RecoveryAction>,
    /// Cause of the last run's error or warning.
    #[serde(default)]
    pub error_kind: Option<ErrorKind>,
    /// Raw restic/daemon text of the last run's error (detail for `error_kind`).
    #[serde(default)]
    pub error_detail: Option<String>,
    /// restic exit code of the last run's error, if restic ran.
    #[serde(default)]
    pub error_exit_code: Option<i32>,
    pub unreadable_files: Vec<String>,
    #[serde(default)]
    pub pending_forget: bool,
    #[serde(default)]
    pub nested_warnings: Vec<NestedSourceConflict>,
    #[serde(default)]
    pub exclude_lint_warnings: Vec<ExcludeLintWarning>,
    #[serde(default)]
    pub is_paused: bool,
    #[serde(default)]
    pub paused_since_unix: Option<i64>,
    #[serde(default)]
    pub paused_until_unix: Option<i64>,
    #[serde(default)]
    pub next_scheduled_at_unix: Option<i64>,
    /// Why the due backup waits (first of `pending_reason_codes`).
    #[serde(default)]
    pub pending_primary_code: Option<PendingReasonCode>,
    #[serde(default)]
    pub pending_reason_codes: Vec<PendingReasonCode>,
    /// Next retry time while a `backoff` reason is listed.
    #[serde(default)]
    pub pending_retry_at_unix: Option<i64>,
    #[serde(default)]
    pub missed_slots_count: usize,
    /// End of the newest backup run of this backup with status Ok or Warning (a warning still
    /// made its snapshot); `None` without one. Read from the run history.
    #[serde(default)]
    pub last_success_at_unix: Option<i64>,
    /// The snapshot of that last success was missing from the latest snapshot list of the
    /// destination (`ListBackupSnapshots`, `ListDestinationSnapshots`), e.g. after a `forget`
    /// from outside; `false` until such a list was read since the daemon started.
    #[serde(default)]
    pub last_snapshot_missing: bool,
    #[serde(default)]
    pub has_unmet_run_condition: bool,
    /// Run conditions not met right now (`on_battery` | `no_network` | `metered` |
    /// `wrong_network`); the allowed networks come from the backup's run conditions.
    #[serde(default)]
    pub unmet_run_conditions: Vec<PendingReasonCode>,
    /// Battery level while `on_battery` is listed.
    #[serde(default)]
    pub battery_percent: Option<u8>,
    /// The destination does not hold the current metadata snapshot of this backup yet
    /// («Metadaten ausstehend»).
    #[serde(default)]
    pub meta_pending: bool,
}

/// Enriched destination item returned in `DaemonStateDto`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DestinationSummaryDto {
    pub destination: Destination,
    /// Check value over the saved destination; `UpdateDestination` takes it.
    pub revision: String,
    pub backup_count: usize,
    pub availability: DestinationAvailabilityDto,
    pub password_rejected: bool,
    pub has_stale_lock: bool,
    pub has_problem: bool,
    #[serde(default)]
    pub next_prune_at_unix: Option<i64>,
    #[serde(default)]
    pub next_check_at_unix: Option<i64>,
    #[serde(default)]
    pub last_prune_at_unix: Option<i64>,
    #[serde(default)]
    pub last_check_at_unix: Option<i64>,
    #[serde(default)]
    pub last_maintenance_run: Option<Run>,
    #[serde(default)]
    pub maintenance_running: bool,
    #[serde(default)]
    pub pending_forget_count: usize,
    #[serde(default)]
    pub stale_lock_count: usize,
    /// Why due maintenance waits («pending»): `destination_unreachable` |
    /// `on_battery` | `metered` | `queue` | `backoff` (same codes as backup pending reasons).
    #[serde(default)]
    pub maintenance_pending_reason: Option<PendingReasonCode>,
    /// Next maintenance retry while `maintenance_pending_reason` is `backoff`.
    #[serde(default)]
    pub maintenance_retry_at_unix: Option<i64>,
    /// The ID of the repository at the destination, as last read; `None` until one was read.
    #[serde(default)]
    pub repository_id: Option<String>,
    /// The format version of that repository (`restic cat config`), only while the destination
    /// is reachable.
    #[serde(default)]
    pub repository_format_version: Option<u8>,
    /// Whether any backup, maintenance, metadata, key-flow, or restore claim is active on this destination.
    #[serde(default)]
    pub busy: bool,
    /// Last Unix timestamp when this removable destination was observed connected/mounted.
    #[serde(default)]
    pub last_connected_at_unix: Option<i64>,
    /// Last successful manual recovery kit test timestamp, populated only when matching the
    /// active `recovery_kit_key_id`.
    #[serde(default)]
    pub recovery_kit_last_tested_at_unix: Option<i64>,
    /// Whether a removable destination currently has a filesystem UUID mismatch at its mount point.
    #[serde(default)]
    pub uuid_mismatch: bool,
}

/// Result returned as JSON by `TestRecoveryKit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestRecoveryKitResultDto {
    pub status: TestRecoveryKitStatus,
    #[serde(default)]
    pub matched_key_id: Option<String>,
    #[serde(default)]
    pub tested_at_unix: Option<i64>,
    #[serde(default)]
    pub error_kind: Option<ErrorKind>,
    #[serde(default)]
    pub error_detail: Option<String>,
}

impl DestinationSummaryDto {
    /// Whether this destination needs the «kit missing» hint and whether «Create Kit…» can
    /// start, from its recorded kit, its reachability and stored password, and the password
    /// store; the overview and the tray show the same.
    pub fn kit_hint(&self, secret_store_locked: bool) -> KitHint {
        kit_hint(&KitHintInput {
            recovery_kit_key_id: self.destination.recovery_kit_key(),
            read_only: self.destination.read_only,
            reachable: self.availability.reachable,
            secret_store_locked,
            password_rejected: self.password_rejected,
        })
    }
}

/// Full daemon state snapshot returned by `GetState`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DaemonStateDto {
    pub daemon_version: String,
    /// Build commit of the daemon binary (see [`crate::build_commit`]). Empty from a daemon that
    /// does not report it yet.
    #[serde(default)]
    pub daemon_build_commit: String,
    pub has_config_file: bool,
    pub(crate) config_load_error: Option<String>,
    pub config: AppConfig,
    pub restic_status: ResticStatusDto,
    pub secret_store_status: SecretStoreStatusDto,
    pub blocking: Option<BlockingStateDto>,
    pub overall: OverallStatusDto,
    pub backups: Vec<BackupSummaryDto>,
    pub destinations: Vec<DestinationSummaryDto>,
    pub recent_runs: Vec<Run>,
    #[serde(default)]
    pub active_mounts: Vec<ActiveMountDto>,
}

/// Active read-only FUSE mount reported in `DaemonStateDto`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveMountDto {
    pub destination_id: String,
    pub destination_name: String,
    pub mount_point: String,
    pub open_path: String,
    pub snapshot_id: Option<String>,
    pub snapshot_short_id: Option<String>,
    pub backup_id: Option<String>,
    pub backup_name: Option<String>,
    pub mounted_at_unix: i64,
}

/// Result of `MountDestination`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MountDestinationResultDto {
    pub destination_id: String,
    pub mount_point: String,
    pub open_path: String,
}

/// Detailed run view returned by `GetRunDetail`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunDetailDto {
    pub run: Run,
    pub backup_name: Option<String>,
    pub destination_name: String,
    pub log_lines: Vec<String>,
    pub transparent_commands: Vec<String>,
    pub error_action: Option<RecoveryAction>,
    pub error_raw_detail: Option<String>,
    pub unreadable_files: Vec<String>,
    /// Cause of the error (see [`BackupSummaryDto::error_kind`]); detail: `error_raw_detail`.
    #[serde(default)]
    pub error_kind: Option<ErrorKind>,
    #[serde(default)]
    pub error_exit_code: Option<i32>,
}

/// Compact snapshot DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotSummaryDto {
    pub id: String,
    pub short_id: String,
    pub time: String,
    pub hostname: String,
    pub paths: Vec<String>,
    pub tags: Vec<String>,
    pub total_bytes_processed: Option<u64>,
    pub total_files_processed: Option<u64>,
    /// Data newly written by the snapshot; `null` without it in the summary.
    #[serde(default)]
    pub data_added: Option<u64>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    uid: Option<u32>,
    /// Seconds the backup took; `null` without a usable `backup_start` and `backup_end`.
    #[serde(default)]
    pub duration_seconds: Option<u64>,
}

impl From<ResticSnapshot> for SnapshotSummaryDto {
    fn from(s: ResticSnapshot) -> Self {
        let summary = s.summary.as_ref();
        Self {
            short_id: s.short_id.unwrap_or_else(|| s.id.short().to_string()),
            total_bytes_processed: summary.and_then(|x| x.total_bytes_processed),
            total_files_processed: summary.and_then(|x| x.total_files_processed),
            data_added: summary.and_then(|x| x.data_added),
            duration_seconds: summary.and_then(SnapshotSummary::duration_seconds),
            id: s.id.as_str().to_string(),
            time: s.time,
            hostname: s.hostname.unwrap_or_default(),
            paths: s.paths,
            tags: s.tags,
            username: s.username,
            uid: s.uid,
        }
    }
}

/// Number of snapshots of one configured backup in a destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSnapshotCountDto {
    pub backup_id: String,
    pub backup_name: String,
    pub count: u64,
    /// Time of the newest snapshot; `null` without snapshots.
    pub latest_time: Option<String>,
}

/// Snapshots of a backup ID that is neither configured nor described by a metadata snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrphanedBackupDto {
    pub backup_id: String,
    pub count: u64,
    pub latest_time: Option<String>,
    pub latest_hostname: Option<String>,
    pub snapshots: Vec<SnapshotSummaryDto>,
}

/// Snapshots of a backup ID that is not configured here but described by a metadata snapshot of
/// the destination: the backup can still be taken over, so they are not orphaned. Same fields
/// as an orphaned backup.
pub type DescribedBackupDto = OrphanedBackupDto;

/// Result of `ListDestinationSnapshots`: all snapshots of a destination, sorted, newest first,
/// without metadata snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DestinationSnapshotsDto {
    pub destination_id: String,
    /// Why the snapshots could not be listed; detail: `error_detail`.
    pub error_kind: Option<ErrorKind>,
    pub error_detail: Option<String>,
    pub backups: Vec<BackupSnapshotCountDto>,
    pub unassigned: Vec<SnapshotSummaryDto>,
    pub orphaned: Vec<OrphanedBackupDto>,
    #[serde(default)]
    pub described: Vec<DescribedBackupDto>,
}

/// A backup of another computer that `ListAdoptableBackups` offers to take over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptableBackupDto {
    pub backup_id: String,
    /// Name from the metadata snapshot; `null` when it cannot be read.
    pub name: Option<String>,
    /// Source folder as the other computer saved it.
    pub source: Option<String>,
    /// Source folder on this computer (mapped to the user's home where it lay in another one).
    pub mapped_source: Option<String>,
    /// Snapshots whose only backup ID is this backup's.
    pub snapshot_count: u64,
    pub latest_time: Option<String>,
    pub latest_hostname: Option<String>,
    /// Why the metadata snapshot cannot be read; such a backup cannot be taken over.
    pub unreadable: Option<String>,
}

/// Result of `ListAdoptableBackups`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptableBackupsDto {
    pub destination_id: String,
    /// Why the destination could not be read; detail: `error_detail`.
    pub error_kind: Option<ErrorKind>,
    pub error_detail: Option<String>,
    pub backups: Vec<AdoptableBackupDto>,
}

/// The Kestic backups of one host in `GetRepositorySummary`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryHostDto {
    pub hostname: String,
    /// Backups whose newest snapshot the host wrote.
    pub backup_count: u64,
    /// The host is the computer the daemon runs on.
    pub this_computer: bool,
}

/// Result of `GetRepositorySummary`: what the repository of a destination holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositorySummaryDto {
    pub destination_id: String,
    /// Why the snapshots could not be listed; detail: `error_detail`. The counts are then 0.
    pub error_kind: Option<ErrorKind>,
    pub error_detail: Option<String>,
    /// The repository ID Kestic recorded for the destination; `null` when none is known.
    pub repository_id: Option<String>,
    /// Snapshots without Kestic's metadata snapshots.
    pub snapshot_count: u64,
    /// Hosts with at least one Kestic backup, sorted by host name.
    pub hosts: Vec<RepositoryHostDto>,
    /// Snapshots without exactly one Kestic backup ID.
    pub untagged_count: u64,
}

/// Earlier snapshots on a previously assigned, still configured destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviousDestinationSnapshotsDto {
    pub destination_id: String,
    pub destination_name: String,
    pub snapshots: Vec<SnapshotSummaryDto>,
}

/// Result of `ListBackupSnapshots`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupSnapshotsDto {
    pub backup_id: String,
    pub current_destination_name: String,
    pub current_snapshots: Vec<SnapshotSummaryDto>,
    pub current_error: Option<String>,
    /// Error code of `current_error`.
    #[serde(default)]
    pub current_error_kind: Option<ErrorKind>,
    pub previous_destinations: Vec<PreviousDestinationSnapshotsDto>,
}

/// Entry of `ListDestinationTypes`: a destination type and whether it is ready.
pub type DestinationTypeDto = DestinationTypeStatus;

/// Request of `StartSnapshotQuery`: the kind, the destination and the fields of that kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotQueryRequest {
    pub kind: SnapshotQueryKind,
    pub destination_id: String,
    /// `ls`: the full snapshot ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    /// `ls`: the absolute folder to list (one level, never recursive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// `find`: the text to search for in the paths, taken literally, any case.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pattern: Option<String>,
    /// `find`: the snapshots to search.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) scope: Option<FindScope>,
    /// `diff`: the full ID of the snapshot compared from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) from_snapshot_id: Option<String>,
    /// `diff`: the full ID of the snapshot compared to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) to_snapshot_id: Option<String>,
    /// `restore_preview`: absolute snapshot paths to restore; empty = everything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<Vec<String>>,
    /// `restore_preview`: the target; without it the daemon takes the suggested new folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<RestoreTarget>,
    /// `restore_preview`: what happens to existing files (default `never`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overwrite: Option<RestoreOverwrite>,
}

impl SnapshotQueryRequest {
    fn base(kind: SnapshotQueryKind, destination_id: &str) -> Self {
        Self {
            kind,
            destination_id: destination_id.to_string(),
            snapshot_id: None,
            dir: None,
            pattern: None,
            scope: None,
            from_snapshot_id: None,
            to_snapshot_id: None,
            selection: None,
            target: None,
            overwrite: None,
        }
    }

    /// Lists `dir` of snapshot `snapshot_id` (one level).
    pub fn ls(destination_id: &str, snapshot_id: &str, dir: &str) -> Self {
        Self {
            snapshot_id: Some(snapshot_id.to_string()),
            dir: Some(dir.to_string()),
            ..Self::base(SnapshotQueryKind::Ls, destination_id)
        }
    }

    /// Searches the snapshots of `scope` for paths that contain `text`.
    pub fn find(destination_id: &str, scope: FindScope, text: &str) -> Self {
        Self {
            pattern: Some(text.to_string()),
            scope: Some(scope),
            ..Self::base(SnapshotQueryKind::Find, destination_id)
        }
    }

    /// Compares snapshot `from` with snapshot `to`.
    pub fn diff(destination_id: &str, from: &str, to: &str) -> Self {
        Self {
            from_snapshot_id: Some(from.to_string()),
            to_snapshot_id: Some(to.to_string()),
            ..Self::base(SnapshotQueryKind::Diff, destination_id)
        }
    }

    /// Previews restoring `selection` of `snapshot_id` into `target` (`None` = the suggested
    /// new folder).
    pub fn restore_preview(
        destination_id: &str,
        snapshot_id: &str,
        selection: &[String],
        target: Option<RestoreTarget>,
        overwrite: RestoreOverwrite,
    ) -> Self {
        Self {
            snapshot_id: Some(snapshot_id.to_string()),
            selection: Some(selection.to_vec()),
            target,
            overwrite: Some(overwrite),
            ..Self::base(SnapshotQueryKind::RestorePreview, destination_id)
        }
    }
}

/// A page of a query list (`ListPageDto`): the page, its offset, all entries of the query,
/// those matching the filter, and whether the list was too large to hold.
pub type ListPageDto<T> = ListPage<T>;

/// Result of an `ls` query: one folder level of a snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LsResultDto {
    pub dir: String,
    /// From the first node; restic lists nothing for a missing folder.
    pub dir_exists: bool,
    pub entries: ListPageDto<LsEntryDto>,
}

/// Result of a `find` query: the hits, newest snapshot first and by path; `total` 0 means «no
/// hits».
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindResultDto {
    pub hits: ListPageDto<FindHitDto>,
    /// Number of snapshots with at least one hit.
    pub snapshots_matched: u64,
}

/// Result of a `diff` query: the changed paths by path, and the counts of the whole comparison
/// (independent of the filter).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffResultDto {
    pub changes: ListPageDto<DiffChangeDto>,
    pub added_files: u64,
    pub removed_files: u64,
    pub changed_files: u64,
    pub bytes_added: u64,
    pub bytes_removed: u64,
    /// restic reported no change («no differences»).
    pub identical: bool,
}

/// What the daemon suggests as target of a restore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreSuggestionDto {
    /// The suggested new folder (`~/Restored/<backup> <time>`).
    pub new_folder: String,
    pub original: RestoreOriginalDto,
}

/// The daemon's check of a restore target; `detail` is the resolved folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreTargetCheckDto {
    pub code: RestoreTargetCode,
    pub detail: String,
}

/// The target a preview used, with its check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestorePreviewTargetDto {
    #[serde(flatten)]
    pub target: RestoreTarget,
    pub check: RestoreTargetCheckDto,
}

/// Result of a `restore_preview` query. At the default target (a new, empty folder) no dry run
/// runs: the counts and `entries` stay empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestorePreviewResultDto {
    pub suggestion: RestoreSuggestionDto,
    pub target: RestorePreviewTargetDto,
    pub new_files: u64,
    pub overwritten_files: u64,
    pub kept_files: u64,
    pub identical_files: u64,
    pub bytes_to_write: u64,
    pub entries: ListPageDto<RestorePreviewEntryDto>,
    pub notes: Vec<RestoreNoteCode>,
    #[serde(default)]
    pub mount_warnings: Vec<String>,
}

/// Request of `StartRestore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreRequest {
    pub destination_id: String,
    pub snapshot_id: String,
    /// Absolute snapshot paths; empty = everything.
    #[serde(default)]
    pub selection: Vec<String>,
    pub target: RestoreTarget,
    #[serde(default)]
    pub overwrite: RestoreOverwrite,
    /// `query_id` of a finished `restore_preview` with the same parameters.
    #[serde(default)]
    pub preview_id: Option<String>,
}

/// Result of a finished snapshot query, tagged with its kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SnapshotQueryResultDto {
    Ls(LsResultDto),
    Find(FindResultDto),
    Diff(DiffResultDto),
    RestorePreview(Box<RestorePreviewResultDto>),
}

/// Status of a snapshot query (`GetSnapshotQueryStatus`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotQueryStatusDto {
    /// `"running"` | `"done"` | `"cancelled"` | `"error"`
    pub state: String,
    /// Cause while `state == "error"`.
    pub error_kind: Option<ErrorKind>,
    /// Raw error text (shown for `unknown`).
    pub error_detail: Option<String>,
    /// Only once the query is done.
    pub result: Option<SnapshotQueryResultDto>,
}

/// Repository setup mode detected by `TestDestinationConnection(..., "probe", ...)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectedSetupMode {
    Init,
    Connect,
}

/// Result of `TestDestinationConnection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionTestResultDto {
    pub ok: bool,
    pub error_kind: Option<ConnectionTestCode>,
    /// Raw error detail, or the parameter of the code's text (e.g. the destination name for
    /// `duplicate_location`).
    pub detail: String,
    /// Warnings of a successful test that the user confirms before adding the destination.
    #[serde(default)]
    pub notes: Vec<ConnectionNoteCode>,
    /// The program that is not installed, with `program_missing`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// The host key to confirm, with `unknown_host_key`; with `host_key_changed` the new key
    /// when only Kestic's own `known_hosts` has the old one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_key: Option<Box<HostKeyDto>>,
    /// Detected repository mode when `mode = "probe"` is used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_mode: Option<DetectedSetupMode>,
}

/// Result of `UpdateDestination`: saved, or another repository at the edited connection, with
/// the destination's revision afterwards (the new one when saved).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DestinationUpdateResultDto {
    pub outcome: DestinationUpdateOutcome,
    pub revision: String,
}

/// One repository key entry returned by `ConnectDestination` (`ConnectDestinationResultDto.keys`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyEntryDto {
    pub id: String,
    pub(crate) user_name: String,
    pub(crate) host_name: String,
    pub(crate) created: String,
    pub current: bool,
    pub role: KeyRole,
}

/// Result of `ConnectDestination` for connecting an existing repository on a new computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectDestinationResultDto {
    pub destination_id: String,
    pub used_recovery_passphrase: bool,
    pub new_daily_key_added: bool,
    pub read_only: bool,
    pub password_via_env: bool,
    pub old_daily_key: Option<KeyEntryDto>,
    pub keys: Vec<KeyEntryDto>,
    pub removal_token: Option<String>,
}

/// Host key of an SFTP server that no `known_hosts` file knows yet (`unknown_host_key`);
/// `TrustHostKey(host_key_id)` adds exactly this key to Kestic's `known_hosts`. With
/// `host_key_changed` it is the new key of a server whose old key only Kestic's `known_hosts`
/// has (`old_key_type`, `old_fingerprint_sha256`); `ReplaceHostKey(host_key_id)` puts it in
/// place of the old one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostKeyDto {
    pub host_key_id: String,
    pub host: String,
    pub port: u16,
    pub key_type: String,
    pub fingerprint_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_key_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_fingerprint_sha256: Option<String>,
}

/// `backend_secrets_json` of `TestDestinationConnection`, `AddDestination` and
/// `UpdateDestination`: the backend credentials entered in the form. An empty field keeps the
/// saved value when editing. The values go only into the password store and into the
/// environment of restic.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendSecrets {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rest_password: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub s3_access_key_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub s3_secret_access_key: String,
    /// Values of the secret variables of a generic destination, by variable name.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub env: std::collections::BTreeMap<String, String>,
}

impl std::fmt::Debug for BackendSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BackendSecrets([REDACTED])")
    }
}

impl BackendSecrets {
    /// Only the REST server password.
    pub fn rest(password: &str) -> Self {
        Self {
            rest_password: password.to_string(),
            ..Self::default()
        }
    }

    /// Only the secret variables of a generic destination.
    pub fn env(values: &[(&str, &str)]) -> Self {
        Self {
            env: values
                .iter()
                .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
                .collect(),
            ..Self::default()
        }
    }

    /// Only the S3 keys.
    pub fn s3(access_key_id: &str, secret_access_key: &str) -> Self {
        Self {
            s3_access_key_id: access_key_id.to_string(),
            s3_secret_access_key: secret_access_key.to_string(),
            ..Self::default()
        }
    }

    /// Parses `backend_secrets_json`; an empty string means no credentials.
    pub fn parse(json: &str) -> Result<Self, String> {
        if json.trim().is_empty() {
            return Ok(Self::default());
        }
        // serde's message can quote the input, which holds secrets: only say where it failed.
        serde_json::from_str(json).map_err(|e| {
            format!(
                "invalid backend secrets JSON ({:?} error at line {} column {})",
                e.classify(),
                e.line(),
                e.column()
            )
        })
    }

    /// The entered values by password store kind; empty fields are left out.
    pub(crate) fn credentials(&self) -> BackendCredentials {
        use kestic_core::secrets::SecretKind;
        let mut creds = BackendCredentials::none();
        for (kind, value) in [
            (SecretKind::Rest, &self.rest_password),
            (SecretKind::S3AccessKey, &self.s3_access_key_id),
            (SecretKind::S3SecretKey, &self.s3_secret_access_key),
        ] {
            creds.set(kind, Some(SecretValue::from_str_secret(value.as_str())));
        }
        for (name, value) in &self.env {
            if let Ok(kind) = SecretKind::generic_env(name) {
                creds.set(kind, Some(SecretValue::from_str_secret(value.as_str())));
            }
        }
        creds
    }
}

/// Entry of `ListRemovableDrives`: a mounted removable drive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovableDriveDto {
    /// Filesystem label; empty when the filesystem has none.
    pub label: String,
    pub mount_point: String,
    /// Filesystem UUID; empty when unknown.
    pub fs_uuid: String,
    pub size_bytes: u64,
}

/// Result of `EjectDestination`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EjectDestinationResultDto {
    pub outcome: EjectOutcome,
}

/// Skipped backup reason returned by `StartAllBackups`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedBackupDto {
    pub backup_id: String,
    pub backup_name: String,
    pub reason: SkipReason,
    /// Cause for `permanent_error` (last run's `error_kind`) and `error` (`secret_store_locked`
    /// | `restic_unavailable` | `auth_failed` | `wrong_password` | `destination_unreachable` |
    /// `unknown`).
    #[serde(default)]
    pub error_kind: Option<ErrorKind>,
    /// Raw start error for `reason == error` (shown when `error_kind` is `unknown`).
    #[serde(default)]
    pub error_detail: Option<String>,
}

/// Summary returned by `StartAllBackups`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartAllResultDto {
    pub started_run_ids: Vec<String>,
    pub skipped: Vec<SkippedBackupDto>,
    #[serde(default)]
    pub queued_backup_ids: Vec<String>,
}

/// Result of `CheckAvailability`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvailabilitySnapshotDto {
    pub checked_at_unix: Option<i64>,
    pub backups: Vec<BackupAvailabilityDto>,
    pub destinations: Vec<DestinationAvailabilityDto>,
}

impl ActiveRunProgressDto {
    /// The active run as input for the shared texts in `kestic_i18n::messages` (a run without
    /// backup id is destination maintenance).
    pub fn info(&self) -> ActiveRunInfo<'_> {
        ActiveRunInfo {
            name: &self.backup_name,
            kind: self.kind,
            phase: self.phase,
            percent_done: self.percent_done,
            errors: self.errors,
        }
    }
}

impl DestinationSummaryDto {
    /// Whether this destination has a problem named in the overall headline: saved password
    /// rejected, failed maintenance or check, or a stale lock (missing recovery kit excluded).
    pub fn has_headline_problem(&self) -> bool {
        let maint_failed = self
            .last_maintenance_run
            .as_ref()
            .is_some_and(|r| r.status() == kestic_core::model::RunStatus::Error);
        self.password_rejected || self.has_stale_lock || maint_failed
    }
}

impl OverallStatusDto {
    /// Counts behind the headline (`kestic_i18n::messages::overall_headline`).
    pub fn counts(&self, backups: usize, destinations: &[DestinationSummaryDto]) -> OverallCounts {
        let destination_problems = destinations
            .iter()
            .filter(|d| d.has_headline_problem())
            .count();
        OverallCounts {
            kind: self.kind,
            failed: self.failed_count,
            overdue: self.overdue_count,
            destination_problems,
            warning: self.warning_count,
            waiting: self.waiting_count,
            backups,
            paused: self.paused,
        }
    }

    /// The active run, if any, for headline and subtitle.
    pub fn active_run_info(&self) -> Option<ActiveRunInfo<'_>> {
        self.active_run_progress
            .as_ref()
            .map(ActiveRunProgressDto::info)
    }
}

impl ResticStatusDto {
    /// Parameters of the restic status texts; `min_version` is the version Kestic needs.
    fn text_params<'a>(&'a self, min_version: &'a str) -> ResticStatusParams<'a> {
        ResticStatusParams {
            binary_path: self.binary_path.as_deref(),
            found_version: self.found_version.as_deref(),
            detail: self.detail.as_deref(),
            path_problem: self.path_problem,
            min_version,
        }
    }

    /// Why restic is unusable, `None` while it is usable.
    pub fn error_message(&self) -> Option<Message> {
        let min = MIN_RESTIC_VERSION.to_string();
        self.error_kind
            .map(|code| code.message(&self.text_params(&min)))
    }
}

/// Blocking-state text from `BlockingStateDto.kind` and the `ResticStatusDto` parameters.
pub fn blocking_message(
    blocking: Option<&BlockingStateDto>,
    restic: &ResticStatusDto,
) -> Option<Message> {
    blocking.map(|b| b.kind.message(restic.error_message()))
}

/// Status of an asynchronous preview (`GetBackupDryRunStatus`, `GetRetentionPreviewStatus`);
/// `T` is the result of the finished preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewStatusDto<T> {
    pub preview_id: String,
    /// `"running"` | `"done"` | `"cancelled"` | `"error"`
    pub state: String,
    pub result: Option<T>,
    /// Cause while `state == "error"`.
    pub error_kind: Option<ErrorKind>,
    /// Raw error text (shown for `unknown`).
    pub error_detail: Option<String>,
}

/// Status of an installation of the restic managed by Kestic (`GetResticInstallStatus`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResticInstallStatusDto {
    /// `"running"` | `"done"` | `"cancelled"` | `"error"`
    pub state: String,
    /// The last step reached (also after the end).
    pub phase: ResticInstallPhase,
    /// Release version, once known.
    pub version: Option<String>,
    /// Bytes of the file being downloaded so far.
    pub bytes_done: u64,
    /// Size of that file, if the server says.
    pub total_bytes: Option<u64>,
    /// Set while `state == "done"`.
    pub outcome: Option<ResticInstallOutcome>,
    /// Cause while `state == "error"`.
    pub error_kind: Option<ResticInstallCode>,
    /// Raw error text (English).
    pub error_detail: Option<String>,
}

/// Dry-run preview status returned by `GetBackupDryRunStatus`.
pub(crate) type BackupDryRunStatusDto = PreviewStatusDto<BackupDryRunResult>;

/// Retention preview status returned by `GetRetentionPreviewStatus`.
pub(crate) type RetentionPreviewStatusDto = PreviewStatusDto<ForgetPreviewResult>;

/// Delete-snapshots preview status returned by `GetDeleteSnapshotsPreviewStatus`.
pub type DeleteSnapshotsPreviewStatusDto = PreviewStatusDto<DeleteSnapshotsPreview>;

/// Foreign cleanup preview status returned by `GetForeignCleanupPreviewStatus`.
pub type ForeignCleanupPreviewStatusDto = PreviewStatusDto<ForeignCleanupPreview>;

/// Preview of the exclude rule generated for an unreadable path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcludeRulePreviewDto {
    pub is_dir: bool,
    pub rule: String,
    pub(crate) is_expert_rule: bool,
}

/// Redacted diagnostic report and suggested filename returned by `ExportDiagnostics`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticExportDto {
    pub suggested_filename: String,
    pub report: String,
}

#[cfg(test)]
mod tests;
