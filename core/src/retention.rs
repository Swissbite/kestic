// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Retention policies, parsed restic durations, editor forms, simulation, and timeline.

pub mod form;
mod policy;
pub mod sim;
pub mod timeline;

pub use policy::{
    ForgetReason, KeepCount, ResticDuration, RetentionPeriod, RetentionPolicy, RetentionPreset,
    RetentionReach, hourly_rule_meets_slower_schedule, hourly_rule_meets_slower_schedule_draft,
    validate_restic_duration,
};
