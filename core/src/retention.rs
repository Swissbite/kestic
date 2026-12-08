// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Scheduling, run conditions, notifications, retention policies, and recovery metadata.

pub mod form;
mod policy;
pub mod sim;
pub mod timeline;

pub(crate) use policy::DEFAULT_OVERDUE_THRESHOLD;
pub use policy::{
    EVERY_N_DAYS_RANGE, EVERY_N_HOURS_RANGE, ForgetReason, KeepCount, NotificationSettings,
    RetentionPeriod, RetentionPolicy, RetentionPreset, RetentionReach, RunConditions, Schedule,
    validate_restic_duration,
};
