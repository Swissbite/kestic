// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Scheduling, run conditions, notifications, retention policies, and recovery metadata.

pub mod form;
pub mod sim;
pub mod timeline;

use crate::model::{ModelError, Weekday};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::ops::RangeInclusive;

/// The intervals «every n days» allows, in days.
pub const EVERY_N_DAYS_RANGE: RangeInclusive<u32> = 2..=365;

/// Schedule definition (glossary: `Schedule`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Schedule {
    #[default]
    ManualOnly,
    Daily {
        hour: u8,
        minute: u8,
    },
    SpecificWeekdays {
        weekdays: Vec<Weekday>,
        hour: u8,
        minute: u8,
    },
    Weekly {
        weekday: u8,
        hour: u8,
        minute: u8,
    },
    EveryNDays {
        interval_days: u32,
        /// Start date in `YYYY-MM-DD` format.
        start_date: String,
        hour: u8,
        minute: u8,
    },
}

impl Schedule {
    /// Default schedule for newly configured scheduled backups (daily 12:00).
    pub fn default_scheduled() -> Self {
        Self::Daily {
            hour: 12,
            minute: 0,
        }
    }

    pub fn validate(&self) -> Result<(), ModelError> {
        match self {
            Self::ManualOnly => Ok(()),
            Self::Daily { hour, minute } => validate_hh_mm(*hour, *minute),
            Self::SpecificWeekdays {
                weekdays,
                hour,
                minute,
            } => {
                if weekdays.is_empty() {
                    return Err(ModelError::InvalidBackup(
                        "weekday schedule requires at least one weekday".to_string(),
                    ));
                }
                validate_hh_mm(*hour, *minute)
            }
            Self::Weekly {
                weekday,
                hour,
                minute,
            } => {
                Weekday::from_iso_number(*weekday)?;
                validate_hh_mm(*hour, *minute)
            }
            Self::EveryNDays {
                interval_days,
                start_date,
                hour,
                minute,
            } => {
                if !EVERY_N_DAYS_RANGE.contains(interval_days) {
                    return Err(ModelError::InvalidBackup(format!(
                        "interval_days must be between {} and {}, got {interval_days}",
                        EVERY_N_DAYS_RANGE.start(),
                        EVERY_N_DAYS_RANGE.end()
                    )));
                }
                start_date.parse::<jiff::civil::Date>().map_err(|err| {
                    ModelError::InvalidBackup(format!(
                        "invalid schedule start_date '{start_date}': {err}"
                    ))
                })?;
                validate_hh_mm(*hour, *minute)
            }
        }
    }
}

fn validate_hh_mm(hour: u8, minute: u8) -> Result<(), ModelError> {
    if hour >= 24 || minute >= 60 {
        return Err(ModelError::InvalidBackup(format!(
            "invalid schedule time {hour:02}:{minute:02}"
        )));
    }
    Ok(())
}

fn default_true() -> bool {
    true
}

/// Conditions controlling when scheduled runs may start (glossary: `RunConditions`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunConditions {
    #[serde(alias = "skip_on_battery", default = "default_true")]
    pub require_ac_power: bool,
    #[serde(default = "default_true")]
    pub require_network: bool,
    #[serde(default)]
    pub skip_on_metered_network: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_networks: Vec<String>,
}

impl Default for RunConditions {
    fn default() -> Self {
        Self {
            require_ac_power: true,
            require_network: true,
            skip_on_metered_network: false,
            allowed_networks: Vec::new(),
        }
    }
}

/// Per-event notification toggles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationSettings {
    pub on_error: bool,
    pub on_warning: bool,
    pub on_overdue: bool,
    pub on_maintenance_failed: bool,
    pub on_restic_update: bool,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            on_error: true,
            on_warning: true,
            on_overdue: true,
            on_maintenance_failed: true,
            on_restic_update: true,
        }
    }
}

/// Default number of missed scheduled slots before a backup is marked overdue.
pub(crate) const DEFAULT_OVERDUE_THRESHOLD: u32 = 2;

/// Count specifier for retention rules (`--keep-daily 7` or `--keep-yearly unlimited`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepCount {
    Count(u32),
    Unlimited,
}

impl From<u32> for KeepCount {
    fn from(n: u32) -> Self {
        Self::Count(n)
    }
}

impl fmt::Display for KeepCount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Count(n) => write!(f, "{n}"),
            Self::Unlimited => f.write_str("unlimited"),
        }
    }
}

impl Serialize for KeepCount {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Count(n) => serializer.serialize_u32(*n),
            Self::Unlimited => serializer.serialize_str("unlimited"),
        }
    }
}

impl<'de> Deserialize<'de> for KeepCount {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct KeepCountVisitor;
        impl serde::de::Visitor<'_> for KeepCountVisitor {
            type Value = KeepCount;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a non-negative integer or \"unlimited\"")
            }

            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                let n = u32::try_from(v).map_err(|_| E::custom("keep count exceeds u32"))?;
                Ok(KeepCount::Count(n))
            }

            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
                if v < 0 {
                    return Err(E::custom("keep count cannot be negative"));
                }
                let n = u32::try_from(v).map_err(|_| E::custom("keep count exceeds u32"))?;
                Ok(KeepCount::Count(n))
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                if v.eq_ignore_ascii_case("unlimited") {
                    Ok(KeepCount::Unlimited)
                } else {
                    Err(E::custom(format!("expected \"unlimited\", got '{v}'")))
                }
            }
        }
        deserializer.deserialize_any(KeepCountVisitor)
    }
}

/// Built-in retention presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetentionPreset {
    Standard,
    Economical,
    Long,
    Custom,
}

/// How far back a retention policy keeps snapshots, derived from its rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetentionReach {
    /// The oldest snapshot the rules keep is about this many days old.
    Days(u32),
    /// A rule keeps snapshots without a time limit.
    Unlimited,
}

/// Days a `--keep-within` duration stands for (`y` = 365, `m` = 30, `d` = 1, `h` rounded up).
fn within_days(raw: &str) -> u32 {
    let mut total = 0u64;
    let mut number = 0u64;
    let mut hours = 0u64;
    for c in raw.trim().chars() {
        if let Some(digit) = c.to_digit(10) {
            number = number.saturating_mul(10).saturating_add(u64::from(digit));
            continue;
        }
        match c {
            'y' => total = total.saturating_add(number.saturating_mul(365)),
            'm' => total = total.saturating_add(number.saturating_mul(30)),
            'd' => total = total.saturating_add(number),
            'h' => hours = hours.saturating_add(number),
            _ => {}
        }
        number = 0;
    }
    u32::try_from(total.saturating_add(hours.div_ceil(24))).unwrap_or(u32::MAX)
}

/// Validates a restic `--keep-within*` duration (`y`, `m`, `d`, `h` chunks, e.g. `48h`, `30d`, `1y6m`).
pub fn validate_restic_duration(raw: &str) -> Result<String, ModelError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ModelError::InvalidBackup(
            "retention duration must not be empty".to_string(),
        ));
    }
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    let mut total_value: u64 = 0;
    while i < bytes.len() {
        let num_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == num_start || i >= bytes.len() {
            return Err(ModelError::InvalidBackup(format!(
                "invalid retention duration '{raw}': expected <number><y|m|d|h>"
            )));
        }
        let num_str = &trimmed[num_start..i];
        let val: u64 = num_str.parse().map_err(|_| {
            ModelError::InvalidBackup(format!("invalid number in duration '{raw}'"))
        })?;
        total_value = total_value.saturating_add(val);
        let unit = bytes[i];
        if !matches!(unit, b'y' | b'm' | b'd' | b'h') {
            return Err(ModelError::InvalidBackup(format!(
                "invalid duration unit '{}' in '{raw}': allowed units are y, m, d, h",
                unit as char
            )));
        }
        i += 1;
    }
    if total_value == 0 {
        return Err(ModelError::InvalidBackup(format!(
            "retention duration '{raw}' must be greater than 0"
        )));
    }
    Ok(trimmed.to_string())
}

/// Snapshot retention configuration (glossary: `RetentionPolicy`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default = "RetentionPolicy::empty")]
pub struct RetentionPolicy {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_last: Option<KeepCount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_hourly: Option<KeepCount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_daily: Option<KeepCount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_weekly: Option<KeepCount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_monthly: Option<KeepCount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_yearly: Option<KeepCount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_within: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_within_hourly: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_within_daily: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_within_weekly: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_within_monthly: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_within_yearly: Option<String>,
}

impl Default for RetentionPolicy {
    fn default() -> Self {
        Self::standard()
    }
}

impl RetentionPolicy {
    /// Empty retention policy (invalid until at least one rule is set).
    pub fn empty() -> Self {
        Self {
            keep_last: None,
            keep_hourly: None,
            keep_daily: None,
            keep_weekly: None,
            keep_monthly: None,
            keep_yearly: None,
            keep_within: None,
            keep_within_hourly: None,
            keep_within_daily: None,
            keep_within_weekly: None,
            keep_within_monthly: None,
            keep_within_yearly: None,
        }
    }

    /// Standard preset: 7 daily, 4 weekly, 12 monthly.
    pub fn standard() -> Self {
        Self {
            keep_daily: Some(KeepCount::Count(7)),
            keep_weekly: Some(KeepCount::Count(4)),
            keep_monthly: Some(KeepCount::Count(12)),
            ..Self::empty()
        }
    }

    /// Economical preset ("Sparsam"): 7 daily, 4 weekly.
    pub fn economical() -> Self {
        Self {
            keep_daily: Some(KeepCount::Count(7)),
            keep_weekly: Some(KeepCount::Count(4)),
            ..Self::empty()
        }
    }

    /// Long preset ("Lang"): 7 daily, 4 weekly, 12 monthly, unlimited yearly.
    pub fn long() -> Self {
        Self {
            keep_daily: Some(KeepCount::Count(7)),
            keep_weekly: Some(KeepCount::Count(4)),
            keep_monthly: Some(KeepCount::Count(12)),
            keep_yearly: Some(KeepCount::Unlimited),
            ..Self::empty()
        }
    }

    /// Identifies which preset this policy matches, or [`RetentionPreset::Custom`].
    pub fn preset(&self) -> RetentionPreset {
        if *self == Self::standard() {
            RetentionPreset::Standard
        } else if *self == Self::economical() {
            RetentionPreset::Economical
        } else if *self == Self::long() {
            RetentionPreset::Long
        } else {
            RetentionPreset::Custom
        }
    }

    /// How far back the rules reach: the oldest of the spans they keep. `n` hourly snapshots
    /// stand for `n` hours (rounded up to days), `n` daily for `n` days, `n` weekly for `7n`,
    /// `n` monthly for `30n` and `n` yearly for `365n` days. `None` when no rule has a time
    /// span («last n» and an empty policy keep by count only).
    pub fn reach(&self) -> Option<RetentionReach> {
        let by_count = [
            (self.keep_hourly, 1u32, 24u32),
            (self.keep_daily, 1, 1),
            (self.keep_weekly, 7, 1),
            (self.keep_monthly, 30, 1),
            (self.keep_yearly, 365, 1),
        ];
        let by_duration = [
            &self.keep_within,
            &self.keep_within_hourly,
            &self.keep_within_daily,
            &self.keep_within_weekly,
            &self.keep_within_monthly,
            &self.keep_within_yearly,
        ];
        let mut days: Option<u32> = None;
        for (count, multiplier, divisor) in by_count {
            match count {
                Some(KeepCount::Unlimited) => return Some(RetentionReach::Unlimited),
                Some(KeepCount::Count(n)) => {
                    days = days.max(Some(n.saturating_mul(multiplier).div_ceil(divisor)));
                }
                None => {}
            }
        }
        for raw in by_duration.into_iter().flatten() {
            days = days.max(Some(within_days(raw)));
        }
        days.map(RetentionReach::Days)
    }

    /// Validates all retention counts/durations and ensures at least one active rule.
    pub fn validate(&self) -> Result<(), ModelError> {
        let counts = [
            ("keep_last", self.keep_last),
            ("keep_hourly", self.keep_hourly),
            ("keep_daily", self.keep_daily),
            ("keep_weekly", self.keep_weekly),
            ("keep_monthly", self.keep_monthly),
            ("keep_yearly", self.keep_yearly),
        ];
        let mut active_rules = 0usize;
        for (name, opt) in counts {
            if let Some(kc) = opt {
                match kc {
                    KeepCount::Count(0) => {
                        return Err(ModelError::InvalidBackup(format!(
                            "{name} must be at least 1 (or unset)"
                        )));
                    }
                    KeepCount::Count(_) | KeepCount::Unlimited => active_rules += 1,
                }
            }
        }

        let durations = [
            ("keep_within", &self.keep_within),
            ("keep_within_hourly", &self.keep_within_hourly),
            ("keep_within_daily", &self.keep_within_daily),
            ("keep_within_weekly", &self.keep_within_weekly),
            ("keep_within_monthly", &self.keep_within_monthly),
            ("keep_within_yearly", &self.keep_within_yearly),
        ];
        for (_name, opt) in durations {
            if let Some(raw) = opt
                && !raw.trim().is_empty()
            {
                validate_restic_duration(raw)?;
                active_rules += 1;
            }
        }

        if active_rules == 0 {
            return Err(ModelError::InvalidBackup(
                "retention policy must specify at least one active keep rule".to_string(),
            ));
        }
        Ok(())
    }

    /// Converts active retention rules into restic `forget` CLI flags.
    /// Never emits `--unsafe-allow-remove-all`.
    pub fn to_forget_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        let count_flags = [
            ("--keep-last", self.keep_last),
            ("--keep-hourly", self.keep_hourly),
            ("--keep-daily", self.keep_daily),
            ("--keep-weekly", self.keep_weekly),
            ("--keep-monthly", self.keep_monthly),
            ("--keep-yearly", self.keep_yearly),
        ];
        for (flag, opt) in count_flags {
            if let Some(val) = opt {
                args.push(flag.to_string());
                args.push(val.to_string());
            }
        }

        let duration_flags = [
            ("--keep-within", &self.keep_within),
            ("--keep-within-hourly", &self.keep_within_hourly),
            ("--keep-within-daily", &self.keep_within_daily),
            ("--keep-within-weekly", &self.keep_within_weekly),
            ("--keep-within-monthly", &self.keep_within_monthly),
            ("--keep-within-yearly", &self.keep_within_yearly),
        ];
        for (flag, opt) in duration_flags {
            if let Some(raw) = opt {
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    args.push(flag.to_string());
                    args.push(trimmed.to_string());
                }
            }
        }
        args
    }
}

/// The span of time one rule of a retention policy keeps one snapshot of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetentionPeriod {
    Hourly,
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

/// Why `restic forget` keeps a snapshot: one entry of `matches` in its `reasons`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForgetReason {
    /// `last snapshot`: among the newest snapshots (`--keep-last`).
    Last,
    /// `within 30d`: younger than the duration (`--keep-within`).
    Within(String),
    /// `daily snapshot` (`--keep-daily`) or `daily within 30d` (`--keep-within-daily`).
    /// `oldest` marks the oldest snapshot, which restic keeps while a rule has fewer
    /// snapshots than it may keep (`oldest yearly snapshot`).
    Period {
        period: RetentionPeriod,
        within: Option<String>,
        oldest: bool,
    },
}

impl ForgetReason {
    /// Reads a reason as restic writes it; `None` for one Kestic does not know (e.g. from
    /// `--keep-tag`).
    pub fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        if raw == "last snapshot" {
            return Some(Self::Last);
        }
        if let Some(duration) = raw.strip_prefix("within ") {
            return validate_restic_duration(duration).ok().map(Self::Within);
        }
        let (oldest, rest) = match raw.strip_prefix("oldest ") {
            Some(rest) => (true, rest),
            None => (false, raw),
        };
        let (word, tail) = rest.split_once(' ')?;
        let period = match word {
            "hourly" => RetentionPeriod::Hourly,
            "daily" => RetentionPeriod::Daily,
            "weekly" => RetentionPeriod::Weekly,
            "monthly" => RetentionPeriod::Monthly,
            "yearly" => RetentionPeriod::Yearly,
            _ => return None,
        };
        let within = if tail == "snapshot" {
            None
        } else {
            Some(validate_restic_duration(tail.strip_prefix("within ")?).ok()?)
        };
        Some(Self::Period {
            period,
            within,
            oldest,
        })
    }
}

impl fmt::Display for ForgetReason {
    /// The reason as restic writes it (`daily snapshot`, `oldest yearly snapshot`,
    /// `weekly within 6m`, `within 30d`, `last snapshot`).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Last => f.write_str("last snapshot"),
            Self::Within(duration) => write!(f, "within {duration}"),
            Self::Period {
                period,
                within,
                oldest,
            } => {
                if *oldest {
                    f.write_str("oldest ")?;
                }
                f.write_str(match period {
                    RetentionPeriod::Hourly => "hourly",
                    RetentionPeriod::Daily => "daily",
                    RetentionPeriod::Weekly => "weekly",
                    RetentionPeriod::Monthly => "monthly",
                    RetentionPeriod::Yearly => "yearly",
                })?;
                match within {
                    Some(duration) => write!(f, " within {duration}"),
                    None => f.write_str(" snapshot"),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn period(period: RetentionPeriod, within: Option<&str>, oldest: bool) -> ForgetReason {
        ForgetReason::Period {
            period,
            within: within.map(str::to_string),
            oldest,
        }
    }

    /// AC-M2-06-2: the reasons restic 0.18.0, 0.19.1 and 0.20.0 give for a kept snapshot
    /// (checked against temp repositories with every `--keep-*` rule) are read as such.
    #[test]
    fn ac_m2_06_2_forget_reasons_of_restic_are_read() {
        assert_eq!(
            ForgetReason::parse("last snapshot"),
            Some(ForgetReason::Last)
        );
        assert_eq!(
            ForgetReason::parse("within 3d"),
            Some(ForgetReason::Within("3d".to_string()))
        );
        assert_eq!(
            ForgetReason::parse("hourly snapshot"),
            Some(period(RetentionPeriod::Hourly, None, false))
        );
        assert_eq!(
            ForgetReason::parse("daily snapshot"),
            Some(period(RetentionPeriod::Daily, None, false))
        );
        assert_eq!(
            ForgetReason::parse("weekly snapshot"),
            Some(period(RetentionPeriod::Weekly, None, false))
        );
        assert_eq!(
            ForgetReason::parse("monthly snapshot"),
            Some(period(RetentionPeriod::Monthly, None, false))
        );
        assert_eq!(
            ForgetReason::parse("yearly snapshot"),
            Some(period(RetentionPeriod::Yearly, None, false))
        );
        assert_eq!(
            ForgetReason::parse("oldest yearly snapshot"),
            Some(period(RetentionPeriod::Yearly, None, true))
        );
        assert_eq!(
            ForgetReason::parse("daily within 30d"),
            Some(period(RetentionPeriod::Daily, Some("30d"), false))
        );
        assert_eq!(
            ForgetReason::parse("oldest yearly within 2y5m"),
            Some(period(RetentionPeriod::Yearly, Some("2y5m"), true))
        );
    }

    /// AC-M2-06-2: a reason Kestic does not know is not guessed.
    #[test]
    fn ac_m2_06_2_unknown_forget_reasons_are_not_read() {
        assert_eq!(ForgetReason::parse("has tags"), None);
        assert_eq!(ForgetReason::parse("daily"), None);
        assert_eq!(ForgetReason::parse("daily within"), None);
        assert_eq!(ForgetReason::parse("daily within 30x"), None);
        assert_eq!(ForgetReason::parse("within soon"), None);
        assert_eq!(ForgetReason::parse("oldest last snapshot"), None);
    }
}
