// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Core domain model and glossary types.

mod backup;
mod destination;
mod destination_kind;
mod ids;

pub use crate::backup::input::*;
pub use crate::backup::source::{Source, SourceIdentity, SourceKind};
pub use crate::destination::input::*;
pub use crate::excludes::{
    ExcludeLineKind, ExcludeRules, TRASH_EXCLUDE_PATTERNS, evaluate_exclude_path,
};
pub use crate::keys::list::{KeyId, KeyOwner};
pub use crate::retention::{
    ForgetReason, KeepCount, ResticDuration, RetentionPeriod, RetentionPolicy, RetentionPreset,
    RetentionReach, hourly_rule_meets_slower_schedule, hourly_rule_meets_slower_schedule_draft,
    validate_restic_duration,
};
pub use crate::run::model::*;
pub(crate) use crate::schedule::DEFAULT_OVERDUE_THRESHOLD;
pub use crate::schedule::{
    DEFAULT_ON_CONNECT_MIN_INTERVAL_HOURS, EVERY_N_DAYS_RANGE, EVERY_N_HOURS_RANGE, NthWeekday,
    ON_CONNECT_MIN_INTERVAL_HOURS_RANGE, RunConditions, Schedule, TimeOfDay, Weekday,
};
pub use crate::secrets::SecretKind;
pub use crate::snapshot::SnapshotId;
pub use backup::{
    Backup, NestedRelationship, NestedSourceConflict, check_nested_sources_for_candidate,
    find_nested_source_warnings,
};
pub use destination::{
    ActiveRecoveryKit, Destination, DestinationSecretRefs, MaintenanceEntrySchedule,
    MaintenanceSchedule, NotificationSettings, PendingKeyRemoval, RecoveryKitState,
    UntaggedRetentionConfig,
};
pub(crate) use destination::{recorded_kit_key, validate_destination_input_fields};
pub(crate) use destination_kind::normalize_local_path_lexically;
pub use destination_kind::{
    DestinationKind, ResticProvider, normalize_rest_url_to_ascii, refuse_rest_login,
};
pub use ids::{BackupId, DestinationId, ModelError, OfferToken, RunId};
