// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The fields of the retention editor: read from a [`RetentionPolicy`], written back to one,
//! compared with the saved policy and matched against the presets.

use crate::model::UntaggedRetentionConfig;
use crate::retention::{KeepCount, ResticDuration, RetentionPolicy, RetentionPreset};
use serde::{Deserialize, Serialize};

/// One count rule of the editor (`--keep-daily 7`, or all with «unlimited»). The number may be
/// out of range as the page's field holds it; writing the policy makes it at least 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CountRule {
    pub(super) on: bool,
    pub(super) all: bool,
    pub(super) num: i64,
}

/// The unit of a duration rule as restic writes it (`48h`, `30d`, `6m`, `5y`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DurationUnit {
    #[serde(rename = "h")]
    Hours,
    #[serde(rename = "d")]
    Days,
    #[serde(rename = "m")]
    Months,
    #[serde(rename = "y")]
    Years,
}

/// One duration rule of the editor (`--keep-within-daily 14d`); the number as for
/// [`CountRule`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithinRule {
    pub(super) on: bool,
    pub num: i64,
    pub unit: DurationUnit,
}

/// All rules of the retention editor; a rule that is off keeps the value it offers when the
/// user turns it on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetentionForm {
    pub keep_last: CountRule,
    pub keep_hourly: CountRule,
    pub keep_daily: CountRule,
    pub keep_weekly: CountRule,
    pub keep_monthly: CountRule,
    pub keep_yearly: CountRule,
    pub keep_within: WithinRule,
    pub keep_within_hourly: WithinRule,
    pub keep_within_daily: WithinRule,
    pub keep_within_weekly: WithinRule,
    pub keep_within_monthly: WithinRule,
    pub keep_within_yearly: WithinRule,
}

/// What the editor shows for its current fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RetentionFormState {
    /// The policy the fields stand for.
    pub(super) policy: RetentionPolicy,
    /// The preset the policy matches, or `custom`.
    pub(super) preset: RetentionPreset,
    /// The policy differs from the saved one.
    pub(super) dirty: bool,
    /// At least one rule is on.
    pub(super) has_rule: bool,
}

const fn count_off(num: i64) -> CountRule {
    CountRule {
        on: false,
        all: false,
        num,
    }
}

const fn within_off(num: i64, unit: DurationUnit) -> WithinRule {
    WithinRule {
        on: false,
        num,
        unit,
    }
}

impl Default for RetentionForm {
    /// Every rule off, each with the value it offers when turned on.
    fn default() -> Self {
        Self {
            keep_last: count_off(10),
            keep_hourly: count_off(24),
            keep_daily: count_off(7),
            keep_weekly: count_off(4),
            keep_monthly: count_off(12),
            keep_yearly: count_off(5),
            keep_within: within_off(30, DurationUnit::Days),
            keep_within_hourly: within_off(48, DurationUnit::Hours),
            keep_within_daily: within_off(14, DurationUnit::Days),
            keep_within_weekly: within_off(6, DurationUnit::Months),
            keep_within_monthly: within_off(1, DurationUnit::Years),
            keep_within_yearly: within_off(5, DurationUnit::Years),
        }
    }
}

/// A count rule as the editor shows it; a count of 0 is a rule that is off.
fn count_rule(value: Option<KeepCount>, default: CountRule) -> CountRule {
    match value {
        Some(KeepCount::Unlimited) => CountRule {
            on: true,
            all: true,
            ..default
        },
        Some(KeepCount::Count(n)) if n > 0 => CountRule {
            on: true,
            all: false,
            num: i64::from(n),
        },
        _ => default,
    }
}

/// A duration rule as the editor shows it: one number and one unit (`30d`). A duration the
/// editor cannot show that way (`1y6m`) is a rule that is off.
fn within_rule(value: Option<ResticDuration>, default: WithinRule) -> WithinRule {
    let Some(duration) = value else {
        return default;
    };
    let single = match (
        duration.years(),
        duration.months(),
        duration.days(),
        duration.hours(),
    ) {
        (n, 0, 0, 0) => Some((n, DurationUnit::Years)),
        (0, n, 0, 0) => Some((n, DurationUnit::Months)),
        (0, 0, n, 0) => Some((n, DurationUnit::Days)),
        (0, 0, 0, n) => Some((n, DurationUnit::Hours)),
        _ => None,
    };
    match single {
        Some((num, unit)) => WithinRule {
            on: true,
            num: num.max(1),
            unit,
        },
        None => default,
    }
}

/// A number of the page as a count: at least 1, at most `u32::MAX`.
fn at_least_one(num: i64) -> u32 {
    u32::try_from(num.max(1)).unwrap_or(u32::MAX)
}

fn count_value(rule: CountRule) -> Option<KeepCount> {
    match rule {
        CountRule { on: false, .. } => None,
        CountRule { all: true, .. } => Some(KeepCount::Unlimited),
        CountRule { num, .. } => Some(KeepCount::Count(at_least_one(num))),
    }
}

fn within_value(rule: WithinRule) -> Option<ResticDuration> {
    if !rule.on {
        return None;
    }
    let n = i64::from(at_least_one(rule.num));
    match rule.unit {
        DurationUnit::Years => ResticDuration::from_parts(n, 0, 0, 0),
        DurationUnit::Months => ResticDuration::from_parts(0, n, 0, 0),
        DurationUnit::Days => ResticDuration::from_parts(0, 0, n, 0),
        DurationUnit::Hours => ResticDuration::from_parts(0, 0, 0, n),
    }
}

impl RetentionForm {
    /// The fields for `policy`.
    pub fn from_policy(policy: &RetentionPolicy) -> Self {
        let d = Self::default();
        Self {
            keep_last: count_rule(policy.keep_last, d.keep_last),
            keep_hourly: count_rule(policy.keep_hourly, d.keep_hourly),
            keep_daily: count_rule(policy.keep_daily, d.keep_daily),
            keep_weekly: count_rule(policy.keep_weekly, d.keep_weekly),
            keep_monthly: count_rule(policy.keep_monthly, d.keep_monthly),
            keep_yearly: count_rule(policy.keep_yearly, d.keep_yearly),
            keep_within: within_rule(policy.keep_within, d.keep_within),
            keep_within_hourly: within_rule(policy.keep_within_hourly, d.keep_within_hourly),
            keep_within_daily: within_rule(policy.keep_within_daily, d.keep_within_daily),
            keep_within_weekly: within_rule(policy.keep_within_weekly, d.keep_within_weekly),
            keep_within_monthly: within_rule(policy.keep_within_monthly, d.keep_within_monthly),
            keep_within_yearly: within_rule(policy.keep_within_yearly, d.keep_within_yearly),
        }
    }

    /// The policy the fields stand for; a count or duration below 1 counts as 1.
    fn to_policy(self) -> RetentionPolicy {
        RetentionPolicy {
            keep_last: count_value(self.keep_last),
            keep_hourly: count_value(self.keep_hourly),
            keep_daily: count_value(self.keep_daily),
            keep_weekly: count_value(self.keep_weekly),
            keep_monthly: count_value(self.keep_monthly),
            keep_yearly: count_value(self.keep_yearly),
            keep_within: within_value(self.keep_within),
            keep_within_hourly: within_value(self.keep_within_hourly),
            keep_within_daily: within_value(self.keep_within_daily),
            keep_within_weekly: within_value(self.keep_within_weekly),
            keep_within_monthly: within_value(self.keep_within_monthly),
            keep_within_yearly: within_value(self.keep_within_yearly),
        }
    }

    /// Whether at least one rule is on.
    fn has_rule(&self) -> bool {
        [
            self.keep_last,
            self.keep_hourly,
            self.keep_daily,
            self.keep_weekly,
            self.keep_monthly,
            self.keep_yearly,
        ]
        .iter()
        .any(|r| r.on)
            || [
                self.keep_within,
                self.keep_within_hourly,
                self.keep_within_daily,
                self.keep_within_weekly,
                self.keep_within_monthly,
                self.keep_within_yearly,
            ]
            .iter()
            .any(|r| r.on)
    }

    /// The policy, its preset and whether it differs from `saved`.
    pub fn state(&self, saved: &RetentionPolicy) -> RetentionFormState {
        let policy = self.to_policy();
        RetentionFormState {
            preset: policy.preset(),
            dirty: policy != *saved,
            has_rule: self.has_rule(),
            policy,
        }
    }
}

/// Preset choices offered for unassigned-snapshot retention.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UntaggedRetentionPreset {
    Standard,
    Economical,
    #[serde(rename = "last_5")]
    Last5,
}

impl UntaggedRetentionPreset {
    /// Policy values for this preset.
    pub fn policy(self) -> RetentionPolicy {
        match self {
            Self::Standard => RetentionPreset::Standard
                .policy()
                .unwrap_or_else(RetentionPolicy::standard),
            Self::Economical => RetentionPreset::Economical
                .policy()
                .unwrap_or_else(RetentionPolicy::economical),
            Self::Last5 => RetentionPolicy::last_5(),
        }
    }

    /// Recognises which preset `policy` corresponds to, falling back to [`Self::Standard`].
    pub fn from_policy(policy: &RetentionPolicy) -> Self {
        if *policy == RetentionPolicy::last_5()
            || (policy.keep_last == Some(KeepCount::Count(5)) && policy.keep_daily.is_none())
        {
            Self::Last5
        } else if policy.preset() == RetentionPreset::Economical
            || (policy.keep_daily == Some(KeepCount::Count(7))
                && policy.keep_weekly == Some(KeepCount::Count(4))
                && policy.keep_monthly.is_none())
        {
            Self::Economical
        } else {
            Self::Standard
        }
    }
}

/// Editor fields for unassigned-snapshot retention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UntaggedRetentionForm {
    pub enabled: bool,
    pub tag_filter: String,
    pub preset: UntaggedRetentionPreset,
    pub preset_changed: bool,
}

impl Default for UntaggedRetentionForm {
    fn default() -> Self {
        Self {
            enabled: false,
            tag_filter: String::new(),
            preset: UntaggedRetentionPreset::Standard,
            preset_changed: false,
        }
    }
}

/// Derived config and dirty state for the unassigned-snapshot retention section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UntaggedRetentionFormState {
    pub config: UntaggedRetentionConfig,
    pub dirty: bool,
}

impl UntaggedRetentionForm {
    /// Builds form fields from the saved `UntaggedRetentionConfig`.
    pub fn from_config(saved: &UntaggedRetentionConfig) -> Self {
        Self {
            enabled: saved.enabled,
            tag_filter: saved.tag_filter.clone().unwrap_or_default(),
            preset: UntaggedRetentionPreset::from_policy(&saved.policy),
            preset_changed: false,
        }
    }

    /// Computes the resulting config and whether it differs from `saved`.
    pub fn state(&self, saved: &UntaggedRetentionConfig) -> UntaggedRetentionFormState {
        let policy = if self.preset_changed {
            self.preset.policy()
        } else {
            saved.policy.clone()
        };
        let trimmed = self.tag_filter.trim();
        let config = UntaggedRetentionConfig {
            enabled: self.enabled,
            tag_filter: (!trimmed.is_empty()).then(|| trimmed.to_string()),
            policy,
        };
        let saved_normalized = UntaggedRetentionConfig {
            enabled: saved.enabled,
            tag_filter: saved
                .tag_filter
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            policy: saved.policy.clone(),
        };
        UntaggedRetentionFormState {
            dirty: config != saved_normalized,
            config,
        }
    }
}

#[cfg(test)]
mod tests;
