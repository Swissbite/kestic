// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Execution records (`Run`), kind-coupled payloads (`RunPayload`), and validated lifecycle state
//! transitions (`RunState`).

use crate::clock::Clock;
use crate::model::{Backup, BackupId, DestinationId, ModelError, RunId, SnapshotId};
use kestic_i18n::codes::{ErrorKind, InterruptionReason, RestoreOverwrite};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::path::{Path, PathBuf};
use time::OffsetDateTime;

/// Kind of a [`Run`] (glossary: `RunKind`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RunKind {
    /// Backup run (`backup` -> `forget`), always tied to a specific [`BackupId`].
    Backup { backup_id: BackupId },
    /// Destination maintenance (`forget`, `prune`, `check`), tied only to a [`DestinationId`].
    Maintenance,
    /// Restore run, tied to a [`DestinationId`] and optionally a [`BackupId`].
    Restore {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backup_id: Option<BackupId>,
    },
    /// Metadata snapshot run of a [`DestinationId`], with the [`BackupId`] whose document it
    /// writes; the record of a backup skipped by «Back Up All Now» has none.
    Meta {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backup_id: Option<BackupId>,
    },
}

/// Adds `wire_name` / `from_wire_name` to an enum whose serde names are the strings stored in
/// the history database.
macro_rules! wire_names {
    ($name:ident { $($variant:ident => $wire:literal),+ $(,)? }) => {
        impl $name {
            /// String stored in the history database.
            pub fn wire_name(self) -> &'static str {
                match self {
                    $(Self::$variant => $wire),+
                }
            }

            /// Parses a stored string; `None` when unknown.
            pub(crate) fn from_wire_name(name: &str) -> Option<Self> {
                match name {
                    $($wire => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

/// Lifecycle state tag of a [`Run`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    /// Due, waiting to start (`ausstehend`).
    Pending,
    /// Currently executing (`läuft`).
    Running,
    /// Completed successfully (`ok`).
    Ok,
    /// Completed with warnings, e.g., restic exit 3 (`Warnung`).
    Warning,
    /// Failed (`Fehler`).
    Error,
    /// Cancelled by user via SIGTERM (`abgebrochen`).
    Cancelled,
    /// Interrupted by logout, shutdown, suspend, or process kill (`unterbrochen`).
    Interrupted,
}

wire_names!(RunStatus {
    Pending => "pending",
    Running => "running",
    Ok => "ok",
    Warning => "warning",
    Error => "error",
    Cancelled => "cancelled",
    Interrupted => "interrupted",
});

/// Reason a [`Run`] is in [`RunStatus::Pending`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PendingReason {
    ConditionNotMet,
    SourceUnavailable,
    DestinationUnreachable,
    Queued,
    Backoff,
}

wire_names!(PendingReason {
    ConditionNotMet => "condition_not_met",
    SourceUnavailable => "source_unavailable",
    DestinationUnreachable => "destination_unreachable",
    Queued => "queued",
    Backoff => "backoff",
});

/// Record of an executed restic invocation for a [`Run`].
///
/// Must never contain plaintext secret values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandRecord {
    pub executable: String,
    pub args: Vec<String>,
    pub env_keys: Vec<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    pub duration_ms: u64,
    pub exit_code: i32,
}

fn deserialize_opt_snapshot_id<'de, D>(deserializer: D) -> Result<Option<SnapshotId>, D::Error>
where
    D: Deserializer<'de>,
{
    let Some(raw) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None);
    };
    if raw.trim().is_empty() {
        return Ok(None);
    }
    SnapshotId::parse(raw)
        .map(Some)
        .map_err(serde::de::Error::custom)
}

/// Summary statistics parsed from restic `--json` output.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunStats {
    pub files_new: u64,
    pub files_changed: u64,
    pub files_unmodified: u64,
    pub dirs_new: u64,
    pub dirs_changed: u64,
    pub dirs_unmodified: u64,
    pub data_added: u64,
    pub total_files_processed: u64,
    pub total_bytes_processed: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_opt_snapshot_id"
    )]
    pub snapshot_id: Option<SnapshotId>,
}

impl RunStats {
    /// Parses `runs.stats_json` from SQLite while tolerating legacy rows whose `snapshot_id` was
    /// rewritten with `"***REDACTED***"` by older Kestic versions (discarding that redacted text
    /// to `None` instead of failing `RunHistory::list_runs`).
    pub(crate) fn from_sqlite_json(raw: &str) -> Result<Self, serde_json::Error> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct LegacyRunStats {
            files_new: u64,
            files_changed: u64,
            files_unmodified: u64,
            dirs_new: u64,
            dirs_changed: u64,
            dirs_unmodified: u64,
            data_added: u64,
            total_files_processed: u64,
            total_bytes_processed: u64,
            snapshot_id: Option<String>,
        }
        let legacy: LegacyRunStats = serde_json::from_str(raw)?;
        let snapshot_id = match legacy.snapshot_id {
            None => None,
            Some(s) if s.trim().is_empty() || s.contains("***REDACTED***") => None,
            Some(s) => Some(SnapshotId::parse(s).map_err(serde::de::Error::custom)?),
        };
        Ok(Self {
            files_new: legacy.files_new,
            files_changed: legacy.files_changed,
            files_unmodified: legacy.files_unmodified,
            dirs_new: legacy.dirs_new,
            dirs_changed: legacy.dirs_changed,
            dirs_unmodified: legacy.dirs_unmodified,
            data_added: legacy.data_added,
            total_files_processed: legacy.total_files_processed,
            total_bytes_processed: legacy.total_bytes_processed,
            snapshot_id,
        })
    }
}

/// Snapshots the retention of a maintenance run removed for one backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaintenanceForget {
    pub backup_id: BackupId,
    /// Number of snapshots the successful `forget <id…>` was given (0 without one); `None` in
    /// runs recorded before, whose `forget` output held no readable result.
    #[serde(default)]
    pub removed_snapshots: Option<u64>,
}

/// Outcome of `restic check --json` (its `summary` message).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CheckSummary {
    pub num_errors: u64,
}

/// Result of a maintenance run: pending `forget`s, then `prune`, then `check`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaintenanceStats {
    /// One entry per backup whose pending `forget` succeeded, in run order.
    pub forgets: Vec<MaintenanceForget>,
    /// `prune` ran and exited 0.
    pub pruned: bool,
    /// Bytes `prune` freed; `None` when its output held no readable size.
    pub freed_bytes: Option<u64>,
    /// `check` ran and exited 0.
    pub checked: bool,
    /// Parsed `check` summary, also present when `check` found errors.
    pub check: Option<CheckSummary>,
}

/// What a successful maintenance run did, for its status line («Aufgeräumt und geprüft»).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaintenanceOutcome {
    CleanedUpAndVerified,
    CleanedUp,
    Verified,
    /// Only pending `forget`s ran.
    RetentionOnly,
}

impl MaintenanceStats {
    /// Which maintenance steps completed successfully.
    pub fn outcome(&self) -> MaintenanceOutcome {
        match (self.pruned, self.checked) {
            (true, true) => MaintenanceOutcome::CleanedUpAndVerified,
            (true, false) => MaintenanceOutcome::CleanedUp,
            (false, true) => MaintenanceOutcome::Verified,
            (false, false) => MaintenanceOutcome::RetentionOnly,
        }
    }
}

/// Result of a restore run (`RestoreStats`, stored in `runs.stats_json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RestoreStats {
    /// Files that did not exist at the target before.
    pub files_new: u64,
    pub files_overwritten: u64,
    /// Existing, different files that stayed (from the preview).
    pub files_kept: u64,
    pub bytes_restored: u64,
    pub target_dir: String,
    pub overwrite: RestoreOverwrite,
    /// Number of selected entries (0 = the whole snapshot).
    pub selection_count: u64,
    /// Why a failed restore failed; `None` otherwise and in rows stored before it existed.
    pub error_kind: Option<ErrorKind>,
}

/// Kind-specific execution payload of a [`Run`], structurally coupled to [`RunKind`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunPayload {
    Backup {
        backup_id: BackupId,
        stats: Option<RunStats>,
    },
    Maintenance {
        stats: Option<MaintenanceStats>,
    },
    Restore {
        backup_id: Option<BackupId>,
        stats: Option<RestoreStats>,
    },
    Meta {
        backup_id: Option<BackupId>,
    },
}

/// Timing and exit code recorded when a scheduled run attempt was deferred back to `Pending`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeferredAttempt {
    pub finished_at: Option<OffsetDateTime>,
    pub duration_ms: Option<u64>,
    pub exit_code: Option<i32>,
}

/// Completion metadata of a terminal [`Run`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunCompletion {
    pub finished_at: Option<OffsetDateTime>,
    pub duration_ms: Option<u64>,
    pub exit_code: Option<i32>,
}

/// Lifecycle state of a [`Run`], making illegal combinations of status, `pending_reason`,
/// `finished_at`, `error_kind`, and `interruption_reason` unrepresentable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunState {
    Pending {
        reason: PendingReason,
        last_attempt: Option<DeferredAttempt>,
    },
    Running,
    Ok(RunCompletion),
    Warning {
        completion: RunCompletion,
        error_kind: Option<ErrorKind>,
    },
    Error {
        completion: RunCompletion,
        error_kind: Option<ErrorKind>,
    },
    Cancelled(RunCompletion),
    Interrupted {
        completion: RunCompletion,
        reason: Option<InterruptionReason>,
    },
}

impl RunState {
    fn status(&self) -> RunStatus {
        match self {
            Self::Pending { .. } => RunStatus::Pending,
            Self::Running => RunStatus::Running,
            Self::Ok(_) => RunStatus::Ok,
            Self::Warning { .. } => RunStatus::Warning,
            Self::Error { .. } => RunStatus::Error,
            Self::Cancelled(_) => RunStatus::Cancelled,
            Self::Interrupted { .. } => RunStatus::Interrupted,
        }
    }

    fn is_terminal(&self) -> bool {
        !matches!(self, Self::Pending { .. } | Self::Running)
    }

    fn pending_reason(&self) -> Option<PendingReason> {
        match self {
            Self::Pending { reason, .. } => Some(*reason),
            _ => None,
        }
    }

    fn finished_at(&self) -> Option<OffsetDateTime> {
        match self {
            Self::Pending { last_attempt, .. } => last_attempt.as_ref().and_then(|a| a.finished_at),
            Self::Running => None,
            Self::Ok(c)
            | Self::Warning { completion: c, .. }
            | Self::Error { completion: c, .. }
            | Self::Cancelled(c)
            | Self::Interrupted { completion: c, .. } => c.finished_at,
        }
    }

    fn duration_ms(&self) -> Option<u64> {
        match self {
            Self::Pending { last_attempt, .. } => last_attempt.as_ref().and_then(|a| a.duration_ms),
            Self::Running => None,
            Self::Ok(c)
            | Self::Warning { completion: c, .. }
            | Self::Error { completion: c, .. }
            | Self::Cancelled(c)
            | Self::Interrupted { completion: c, .. } => c.duration_ms,
        }
    }

    fn exit_code(&self) -> Option<i32> {
        match self {
            Self::Pending { last_attempt, .. } => last_attempt.as_ref().and_then(|a| a.exit_code),
            Self::Running => None,
            Self::Ok(c)
            | Self::Warning { completion: c, .. }
            | Self::Error { completion: c, .. }
            | Self::Cancelled(c)
            | Self::Interrupted { completion: c, .. } => c.exit_code,
        }
    }

    fn error_kind(&self) -> Option<ErrorKind> {
        match self {
            Self::Warning { error_kind, .. } | Self::Error { error_kind, .. } => *error_kind,
            _ => None,
        }
    }

    fn interruption_reason(&self) -> Option<InterruptionReason> {
        match self {
            Self::Interrupted { reason, .. } => *reason,
            _ => None,
        }
    }
}

/// Single execution record (glossary: `Run`).
///
/// Fields are private so kind-specific payloads and lifecycle state transitions stay consistent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    id: RunId,
    destination_id: DestinationId,
    started_at: OffsetDateTime,
    payload: RunPayload,
    state: RunState,
    summary_message: Option<String>,
    commands: Vec<CommandRecord>,
    log_path: Option<PathBuf>,
}

/// Flat SQLite / D-Bus wire representation of a [`Run`] for deserialization.
#[derive(Deserialize)]
#[cfg_attr(test, derive(Serialize))]
pub(crate) struct RunWire {
    pub id: RunId,
    pub kind: RunKind,
    pub destination_id: DestinationId,
    pub status: RunStatus,
    #[serde(default)]
    pub pending_reason: Option<PendingReason>,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub error_kind: Option<ErrorKind>,
    #[serde(default)]
    pub interruption_reason: Option<InterruptionReason>,
    #[serde(default)]
    pub summary_message: Option<String>,
    #[serde(default)]
    pub commands: Vec<CommandRecord>,
    #[serde(default)]
    pub stats: Option<RunStats>,
    #[serde(default)]
    pub maintenance: Option<MaintenanceStats>,
    #[serde(default)]
    pub restore: Option<RestoreStats>,
    #[serde(default)]
    pub log_path: Option<PathBuf>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum RunKindRef<'a> {
    Backup {
        backup_id: &'a BackupId,
    },
    Maintenance,
    Restore {
        #[serde(skip_serializing_if = "Option::is_none")]
        backup_id: Option<&'a BackupId>,
    },
    Meta {
        #[serde(skip_serializing_if = "Option::is_none")]
        backup_id: Option<&'a BackupId>,
    },
}

/// Borrowed flat D-Bus wire view of a [`Run`] for zero-allocation serialization.
#[derive(Serialize)]
struct RunWireRef<'a> {
    id: &'a RunId,
    kind: RunKindRef<'a>,
    destination_id: &'a DestinationId,
    status: RunStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pending_reason: Option<PendingReason>,
    #[serde(with = "time::serde::rfc3339")]
    started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    finished_at: Option<OffsetDateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_kind: Option<ErrorKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    interruption_reason: Option<InterruptionReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary_message: Option<&'a str>,
    commands: &'a [CommandRecord],
    #[serde(skip_serializing_if = "Option::is_none")]
    stats: Option<&'a RunStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    maintenance: Option<&'a MaintenanceStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    restore: Option<&'a RestoreStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    log_path: Option<&'a Path>,
}

impl Serialize for Run {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let kind = match &self.payload {
            RunPayload::Backup { backup_id, .. } => RunKindRef::Backup { backup_id },
            RunPayload::Maintenance { .. } => RunKindRef::Maintenance,
            RunPayload::Restore { backup_id, .. } => RunKindRef::Restore {
                backup_id: backup_id.as_ref(),
            },
            RunPayload::Meta { backup_id } => RunKindRef::Meta {
                backup_id: backup_id.as_ref(),
            },
        };
        let wire = RunWireRef {
            id: &self.id,
            kind,
            destination_id: &self.destination_id,
            status: self.status(),
            pending_reason: self.pending_reason(),
            started_at: self.started_at,
            finished_at: self.finished_at(),
            duration_ms: self.duration_ms(),
            exit_code: self.exit_code(),
            error_kind: self.error_kind(),
            interruption_reason: self.interruption_reason(),
            summary_message: self.summary_message.as_deref(),
            commands: &self.commands,
            stats: self.stats(),
            maintenance: self.maintenance(),
            restore: self.restore(),
            log_path: self.log_path.as_deref(),
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Run {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = RunWire::deserialize(deserializer)?;
        Self::from_wire(wire, false).map_err(serde::de::Error::custom)
    }
}

impl Run {
    fn create(
        clock: &dyn Clock,
        payload: RunPayload,
        destination_id: DestinationId,
        state: RunState,
    ) -> Result<Self, ModelError> {
        Ok(Self {
            id: RunId::generate()?,
            destination_id,
            started_at: clock.now_utc(),
            payload,
            state,
            summary_message: None,
            commands: Vec::new(),
            log_path: None,
        })
    }

    /// Reconstructs a validated [`Run`] from a flat SQLite row or wire payload.
    ///
    /// When `allow_legacy_sqlite` is true (reading existing `history.db` rows):
    /// - an `Error` row without `error_kind` or `exit_code` whose `pending_reason` is
    ///   `SourceUnavailable` or `DestinationUnreachable` is normalized into `error_kind`;
    /// - an `Interrupted` row that still carries a stale `error_kind` written before interruption
    ///   discards that `error_kind` so `list_runs()` stays readable across upgrades.
    pub(crate) fn from_wire(wire: RunWire, allow_legacy_sqlite: bool) -> Result<Self, ModelError> {
        let state = state_from_wire(&wire, allow_legacy_sqlite)?;
        let payload = payload_from_wire(wire.kind, wire.stats, wire.maintenance, wire.restore)?;
        Ok(Self {
            id: wire.id,
            destination_id: wire.destination_id,
            started_at: wire.started_at,
            payload,
            state,
            summary_message: wire.summary_message,
            commands: wire.commands,
            log_path: wire.log_path,
        })
    }

    /// Creates a new running backup run belonging to `backup` and its `destination_id`.
    pub fn new_backup(clock: &dyn Clock, backup: &Backup) -> Result<Self, ModelError> {
        Self::create(
            clock,
            RunPayload::Backup {
                backup_id: backup.id.clone(),
                stats: None,
            },
            backup.destination_id.clone(),
            RunState::Running,
        )
    }

    /// Creates a pending backup run with a [`PendingReason`].
    pub fn new_pending_backup(
        clock: &dyn Clock,
        backup: &Backup,
        reason: PendingReason,
    ) -> Result<Self, ModelError> {
        Self::create(
            clock,
            RunPayload::Backup {
                backup_id: backup.id.clone(),
                stats: None,
            },
            backup.destination_id.clone(),
            RunState::Pending {
                reason,
                last_attempt: None,
            },
        )
    }

    /// Creates a running maintenance run belonging to `destination_id`.
    pub fn new_maintenance(
        clock: &dyn Clock,
        destination_id: DestinationId,
    ) -> Result<Self, ModelError> {
        Self::create(
            clock,
            RunPayload::Maintenance { stats: None },
            destination_id,
            RunState::Running,
        )
    }

    /// Creates a running restore run belonging to `destination_id` and optionally a [`BackupId`].
    pub fn new_restore(
        clock: &dyn Clock,
        destination_id: DestinationId,
        backup_id: Option<BackupId>,
    ) -> Result<Self, ModelError> {
        Self::create(
            clock,
            RunPayload::Restore {
                backup_id,
                stats: None,
            },
            destination_id,
            RunState::Running,
        )
    }

    /// Creates a pending restore run waiting in the destination queue.
    pub fn new_pending_restore(
        clock: &dyn Clock,
        destination_id: DestinationId,
        backup_id: Option<BackupId>,
        reason: PendingReason,
    ) -> Result<Self, ModelError> {
        Self::create(
            clock,
            RunPayload::Restore {
                backup_id,
                stats: None,
            },
            destination_id,
            RunState::Pending {
                reason,
                last_attempt: None,
            },
        )
    }

    /// Creates a running metadata snapshot run belonging to `destination_id`.
    pub fn new_meta(
        clock: &dyn Clock,
        destination_id: DestinationId,
        backup_id: Option<BackupId>,
    ) -> Result<Self, ModelError> {
        Self::create(
            clock,
            RunPayload::Meta { backup_id },
            destination_id,
            RunState::Running,
        )
    }

    /// Unique identifier of this run.
    pub fn id(&self) -> &RunId {
        &self.id
    }

    /// Kind of this run (derived from its cohesive [`RunPayload`]).
    pub fn kind(&self) -> RunKind {
        match &self.payload {
            RunPayload::Backup { backup_id, .. } => RunKind::Backup {
                backup_id: backup_id.clone(),
            },
            RunPayload::Maintenance { .. } => RunKind::Maintenance,
            RunPayload::Restore { backup_id, .. } => RunKind::Restore {
                backup_id: backup_id.clone(),
            },
            RunPayload::Meta { backup_id } => RunKind::Meta {
                backup_id: backup_id.clone(),
            },
        }
    }

    /// Kind-coupled execution payload of this run.
    pub fn payload(&self) -> &RunPayload {
        &self.payload
    }

    /// Structured lifecycle state of this run.
    pub fn state(&self) -> &RunState {
        &self.state
    }

    /// Destination targeted by this run.
    pub fn destination_id(&self) -> &DestinationId {
        &self.destination_id
    }

    /// Current lifecycle status tag.
    pub fn status(&self) -> RunStatus {
        self.state.status()
    }

    /// Whether this run has reached a terminal state (`Ok`, `Warning`, `Error`, `Cancelled`, or
    /// `Interrupted`).
    pub fn is_terminal(&self) -> bool {
        self.state.is_terminal()
    }

    /// Pending reason when [`Self::status`] is [`RunStatus::Pending`].
    pub fn pending_reason(&self) -> Option<PendingReason> {
        self.state.pending_reason()
    }

    /// Timestamp when this run started (or was created while pending).
    pub fn started_at(&self) -> OffsetDateTime {
        self.started_at
    }

    /// Completion timestamp, or the deferred attempt timestamp when backed off to `Pending`.
    pub fn finished_at(&self) -> Option<OffsetDateTime> {
        self.state.finished_at()
    }

    /// Elapsed duration in milliseconds, if finished or deferred.
    pub fn duration_ms(&self) -> Option<u64> {
        self.state.duration_ms()
    }

    /// Exit code of the restic process, if any.
    pub fn exit_code(&self) -> Option<i32> {
        self.state.exit_code()
    }

    /// Structured error classification when [`Self::status`] is `Error` or `Warning`.
    pub fn error_kind(&self) -> Option<ErrorKind> {
        self.state.error_kind()
    }

    /// Structured interruption cause when [`Self::status`] is `Interrupted`.
    pub fn interruption_reason(&self) -> Option<InterruptionReason> {
        self.state.interruption_reason()
    }

    /// Summary detail text recorded on this run.
    pub fn summary_message(&self) -> Option<&str> {
        self.summary_message.as_deref()
    }

    /// Commands executed during this run.
    pub fn commands(&self) -> &[CommandRecord] {
        &self.commands
    }

    /// Full 64-hex snapshot IDs removed by a successful non-dry-run `forget` command in this run.
    pub fn removed_snapshot_ids(&self) -> Vec<&str> {
        self.commands
            .iter()
            .filter(|c| c.exit_code == 0 && !c.args.iter().any(|a| a == "--dry-run"))
            .filter_map(|c| {
                let at = c.args.iter().position(|a| a == "forget")?;
                Some(c.args[at + 1..].iter())
            })
            .flatten()
            .map(String::as_str)
            .filter(|a| a.len() == 64 && a.bytes().all(|b| b.is_ascii_hexdigit()))
            .collect()
    }

    /// Backup statistics, present only for [`RunKind::Backup`].
    pub fn stats(&self) -> Option<&RunStats> {
        match &self.payload {
            RunPayload::Backup { stats, .. } => stats.as_ref(),
            _ => None,
        }
    }

    /// Maintenance statistics, present only for [`RunKind::Maintenance`].
    pub fn maintenance(&self) -> Option<&MaintenanceStats> {
        match &self.payload {
            RunPayload::Maintenance { stats } => stats.as_ref(),
            _ => None,
        }
    }

    /// Restore statistics, present only for [`RunKind::Restore`].
    pub fn restore(&self) -> Option<&RestoreStats> {
        match &self.payload {
            RunPayload::Restore { stats, .. } => stats.as_ref(),
            _ => None,
        }
    }

    /// Path to the redacted per-run log file, if written.
    pub fn log_path(&self) -> Option<&Path> {
        self.log_path.as_deref()
    }

    /// Whether this is a backup run of `backup` (a restore of one of its snapshots is not).
    pub fn is_backup_run_of(&self, backup: &BackupId) -> bool {
        matches!(&self.payload, RunPayload::Backup { backup_id, .. } if backup_id == backup)
    }

    /// Returns the associated [`BackupId`], if any.
    pub fn backup_id(&self) -> Option<&BackupId> {
        match &self.payload {
            RunPayload::Backup { backup_id, .. } => Some(backup_id),
            RunPayload::Restore { backup_id, .. } | RunPayload::Meta { backup_id } => {
                backup_id.as_ref()
            }
            RunPayload::Maintenance { .. } => None,
        }
    }

    /// Updates a `Pending` run's reason and optional summary message.
    pub fn update_pending(
        &mut self,
        reason: PendingReason,
        summary: Option<String>,
    ) -> Result<(), ModelError> {
        let RunState::Pending {
            reason: current, ..
        } = &mut self.state
        else {
            return Err(ModelError::InvalidRunState(format!(
                "cannot update pending reason in state {:?}",
                self.status()
            )));
        };
        *current = reason;
        if let Some(msg) = summary {
            self.summary_message = Some(msg);
        }
        Ok(())
    }

    /// Transitions a `Pending` run to `Running` and stamps `started_at` from `clock`.
    pub fn start(&mut self, clock: &dyn Clock) -> Result<(), ModelError> {
        if !matches!(self.state, RunState::Pending { .. }) {
            return Err(ModelError::InvalidRunState(format!(
                "cannot start run from state {:?}",
                self.status()
            )));
        }
        self.started_at = clock.now_utc();
        self.state = RunState::Running;
        Ok(())
    }

    /// Defers a `Running` run back to `Pending` after a transient attempt (e.g. backoff or
    /// unreachable destination), recording the attempt's timing and exit code.
    pub fn defer_to_pending(
        &mut self,
        clock: &dyn Clock,
        reason: PendingReason,
        exit_code: Option<i32>,
    ) -> Result<(), ModelError> {
        if !matches!(self.state, RunState::Running) {
            return Err(ModelError::InvalidRunState(format!(
                "cannot defer run to pending from state {:?}",
                self.status()
            )));
        }
        let now = clock.now_utc();
        let elapsed_ms = crate::clock::elapsed_ms(self.started_at, now);
        self.state = RunState::Pending {
            reason,
            last_attempt: Some(DeferredAttempt {
                finished_at: Some(now),
                duration_ms: Some(elapsed_ms),
                exit_code,
            }),
        };
        Ok(())
    }

    fn completion_now(&self, clock: &dyn Clock, exit_code: Option<i32>) -> RunCompletion {
        let now = clock.now_utc();
        RunCompletion {
            finished_at: Some(now),
            duration_ms: Some(crate::clock::elapsed_ms(self.started_at, now)),
            exit_code,
        }
    }

    fn require_running(&self, target: &str) -> Result<(), ModelError> {
        if matches!(self.state, RunState::Running) {
            Ok(())
        } else {
            Err(ModelError::InvalidRunState(format!(
                "cannot finish run as {target} from state {:?}",
                self.status()
            )))
        }
    }

    fn require_non_terminal(&self, target: &str) -> Result<(), ModelError> {
        if !self.state.is_terminal() {
            Ok(())
        } else {
            Err(ModelError::InvalidRunState(format!(
                "cannot finish run as {target} from terminal state {:?}",
                self.status()
            )))
        }
    }

    /// Transitions a `Running` run to `Ok`.
    pub fn finish_ok(
        &mut self,
        clock: &dyn Clock,
        exit_code: Option<i32>,
    ) -> Result<(), ModelError> {
        self.require_running("ok")?;
        self.state = RunState::Ok(self.completion_now(clock, exit_code));
        Ok(())
    }

    /// Transitions a `Running` run to `Warning` with an optional structured [`ErrorKind`].
    pub fn finish_warning(
        &mut self,
        clock: &dyn Clock,
        exit_code: Option<i32>,
        error_kind: Option<ErrorKind>,
    ) -> Result<(), ModelError> {
        self.require_running("warning")?;
        self.state = RunState::Warning {
            completion: self.completion_now(clock, exit_code),
            error_kind,
        };
        Ok(())
    }

    /// Transitions a `Running` or `Pending` run to `Error` with an optional [`ErrorKind`].
    pub fn finish_error(
        &mut self,
        clock: &dyn Clock,
        exit_code: Option<i32>,
        error_kind: Option<ErrorKind>,
    ) -> Result<(), ModelError> {
        self.require_non_terminal("error")?;
        self.state = RunState::Error {
            completion: self.completion_now(clock, exit_code),
            error_kind,
        };
        Ok(())
    }

    /// Transitions a `Running` or `Pending` run to `Cancelled`.
    pub fn finish_cancelled(
        &mut self,
        clock: &dyn Clock,
        exit_code: Option<i32>,
    ) -> Result<(), ModelError> {
        self.require_non_terminal("cancelled")?;
        self.state = RunState::Cancelled(self.completion_now(clock, exit_code));
        Ok(())
    }

    /// Transitions a `Running` or `Pending` run to `Interrupted` with an optional
    /// [`InterruptionReason`].
    pub fn finish_interrupted(
        &mut self,
        clock: &dyn Clock,
        exit_code: Option<i32>,
        reason: Option<InterruptionReason>,
    ) -> Result<(), ModelError> {
        self.require_non_terminal("interrupted")?;
        self.state = RunState::Interrupted {
            completion: self.completion_now(clock, exit_code),
            reason,
        };
        Ok(())
    }

    /// Backfills `error_kind` on a legacy `Error` or `Warning` run that had none recorded.
    /// Returns `true` when updated, `false` otherwise.
    pub fn backfill_error_kind(&mut self, kind: ErrorKind) -> bool {
        match &mut self.state {
            RunState::Warning { error_kind, .. } | RunState::Error { error_kind, .. }
                if error_kind.is_none() =>
            {
                *error_kind = Some(kind);
                true
            }
            _ => false,
        }
    }

    /// Attaches backup statistics to a [`RunKind::Backup`] run; rejected for other run kinds.
    pub fn set_backup_stats(&mut self, value: RunStats) -> Result<(), ModelError> {
        let RunPayload::Backup { stats, .. } = &mut self.payload else {
            return Err(ModelError::InvalidRunState(
                "backup stats require a Backup run".to_string(),
            ));
        };
        *stats = Some(value);
        Ok(())
    }

    /// Attaches maintenance statistics to a [`RunKind::Maintenance`] run; rejected for other kinds.
    pub fn set_maintenance_stats(&mut self, value: MaintenanceStats) -> Result<(), ModelError> {
        let RunPayload::Maintenance { stats } = &mut self.payload else {
            return Err(ModelError::InvalidRunState(
                "maintenance stats require a Maintenance run".to_string(),
            ));
        };
        *stats = Some(value);
        Ok(())
    }

    /// Attaches restore statistics to a [`RunKind::Restore`] run; rejected for other run kinds.
    pub fn set_restore_stats(&mut self, value: RestoreStats) -> Result<(), ModelError> {
        let RunPayload::Restore { stats, .. } = &mut self.payload else {
            return Err(ModelError::InvalidRunState(
                "restore stats require a Restore run".to_string(),
            ));
        };
        *stats = Some(value);
        Ok(())
    }

    /// Associates a [`BackupId`] with a [`RunKind::Restore`] run once the snapshot's backup is
    /// identified; rejected for other run kinds.
    pub fn attach_restore_backup(&mut self, id: BackupId) -> Result<(), ModelError> {
        let RunPayload::Restore { backup_id, .. } = &mut self.payload else {
            return Err(ModelError::InvalidRunState(
                "attach_restore_backup requires a Restore run".to_string(),
            ));
        };
        *backup_id = Some(id);
        Ok(())
    }

    /// Sets or clears the human-readable summary detail of this run.
    pub fn set_summary_message(&mut self, message: Option<String>) {
        self.summary_message = message;
    }

    /// Sets or clears the redacted log file path of this run.
    pub fn set_log_path(&mut self, path: Option<PathBuf>) {
        self.log_path = path;
    }

    /// Appends one executed command record to this run.
    pub fn push_command(&mut self, command: CommandRecord) {
        self.commands.push(command);
    }

    /// Replaces the executed command records of this run.
    pub fn set_commands(&mut self, commands: Vec<CommandRecord>) {
        self.commands = commands;
    }
}

fn payload_from_wire(
    kind: RunKind,
    stats: Option<RunStats>,
    maintenance: Option<MaintenanceStats>,
    restore: Option<RestoreStats>,
) -> Result<RunPayload, ModelError> {
    match kind {
        RunKind::Backup { backup_id } => {
            if maintenance.is_some() || restore.is_some() {
                return Err(ModelError::InvalidRunState(
                    "backup run cannot carry maintenance or restore stats".to_string(),
                ));
            }
            Ok(RunPayload::Backup { backup_id, stats })
        }
        RunKind::Maintenance => {
            if stats.is_some() || restore.is_some() {
                return Err(ModelError::InvalidRunState(
                    "maintenance run cannot carry backup or restore stats".to_string(),
                ));
            }
            Ok(RunPayload::Maintenance { stats: maintenance })
        }
        RunKind::Restore { backup_id } => {
            if stats.is_some() || maintenance.is_some() {
                return Err(ModelError::InvalidRunState(
                    "restore run cannot carry backup or maintenance stats".to_string(),
                ));
            }
            Ok(RunPayload::Restore {
                backup_id,
                stats: restore,
            })
        }
        RunKind::Meta { backup_id } => {
            if stats.is_some() || maintenance.is_some() || restore.is_some() {
                return Err(ModelError::InvalidRunState(
                    "meta run cannot carry execution stats".to_string(),
                ));
            }
            Ok(RunPayload::Meta { backup_id })
        }
    }
}

fn state_from_wire(wire: &RunWire, allow_legacy_sqlite: bool) -> Result<RunState, ModelError> {
    let completion = || RunCompletion {
        finished_at: wire.finished_at,
        duration_ms: wire.duration_ms,
        exit_code: wire.exit_code,
    };
    match wire.status {
        RunStatus::Pending => {
            let Some(reason) = wire.pending_reason else {
                return Err(ModelError::InvalidRunState(
                    "pending run requires pending_reason".to_string(),
                ));
            };
            if wire.error_kind.is_some() || wire.interruption_reason.is_some() {
                return Err(ModelError::InvalidRunState(
                    "pending run cannot carry error_kind or interruption_reason".to_string(),
                ));
            }
            let last_attempt = if wire.finished_at.is_some()
                || wire.duration_ms.is_some()
                || wire.exit_code.is_some()
            {
                Some(DeferredAttempt {
                    finished_at: wire.finished_at,
                    duration_ms: wire.duration_ms,
                    exit_code: wire.exit_code,
                })
            } else {
                None
            };
            Ok(RunState::Pending {
                reason,
                last_attempt,
            })
        }
        RunStatus::Running => {
            if wire.pending_reason.is_some()
                || wire.finished_at.is_some()
                || wire.duration_ms.is_some()
                || wire.exit_code.is_some()
                || wire.error_kind.is_some()
                || wire.interruption_reason.is_some()
            {
                return Err(ModelError::InvalidRunState(
                    "running run cannot carry pending or terminal fields".to_string(),
                ));
            }
            Ok(RunState::Running)
        }
        RunStatus::Ok => {
            if wire.pending_reason.is_some()
                || wire.error_kind.is_some()
                || wire.interruption_reason.is_some()
            {
                return Err(ModelError::InvalidRunState(
                    "ok run cannot carry pending_reason, error_kind, or interruption_reason"
                        .to_string(),
                ));
            }
            Ok(RunState::Ok(completion()))
        }
        RunStatus::Warning => {
            if wire.pending_reason.is_some() || wire.interruption_reason.is_some() {
                return Err(ModelError::InvalidRunState(
                    "warning run cannot carry pending_reason or interruption_reason".to_string(),
                ));
            }
            Ok(RunState::Warning {
                completion: completion(),
                error_kind: wire.error_kind,
            })
        }
        RunStatus::Error => {
            if wire.interruption_reason.is_some() {
                return Err(ModelError::InvalidRunState(
                    "error run cannot carry interruption_reason".to_string(),
                ));
            }
            let mut error_kind = wire.error_kind;
            if let Some(reason) = wire.pending_reason {
                let legacy_kind =
                    if allow_legacy_sqlite && error_kind.is_none() && wire.exit_code.is_none() {
                        match reason {
                            PendingReason::SourceUnavailable => Some(ErrorKind::SourceUnavailable),
                            PendingReason::DestinationUnreachable => {
                                Some(ErrorKind::DestinationUnreachable)
                            }
                            _ => None,
                        }
                    } else {
                        None
                    };
                let Some(mapped) = legacy_kind else {
                    return Err(ModelError::InvalidRunState(
                        "error run cannot carry pending_reason".to_string(),
                    ));
                };
                error_kind = Some(mapped);
            }
            Ok(RunState::Error {
                completion: completion(),
                error_kind,
            })
        }
        RunStatus::Cancelled => {
            if wire.pending_reason.is_some()
                || wire.error_kind.is_some()
                || wire.interruption_reason.is_some()
            {
                return Err(ModelError::InvalidRunState(
                    "cancelled run cannot carry pending_reason, error_kind, or interruption_reason"
                        .to_string(),
                ));
            }
            Ok(RunState::Cancelled(completion()))
        }
        RunStatus::Interrupted => {
            if wire.pending_reason.is_some() {
                return Err(ModelError::InvalidRunState(
                    "interrupted run cannot carry pending_reason".to_string(),
                ));
            }
            if !allow_legacy_sqlite && wire.error_kind.is_some() {
                return Err(ModelError::InvalidRunState(
                    "interrupted run cannot carry error_kind".to_string(),
                ));
            }
            Ok(RunState::Interrupted {
                completion: completion(),
                reason: wire.interruption_reason,
            })
        }
    }
}

#[cfg(test)]
mod tests;
