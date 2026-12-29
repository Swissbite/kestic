// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Retention policies, parsed restic durations, and `restic forget` reasons.

use crate::model::ModelError;
use crate::schedule::Schedule;
use crate::schedule::form::ScheduleDraft;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use std::fmt;
use std::str::FromStr;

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

impl RetentionPreset {
    /// Policy for this preset, or `None` for [`Self::Custom`].
    pub fn policy(self) -> Option<RetentionPolicy> {
        match self {
            Self::Standard => Some(RetentionPolicy::standard()),
            Self::Economical => Some(RetentionPolicy::economical()),
            Self::Long => Some(RetentionPolicy::long()),
            Self::Custom => None,
        }
    }
}

/// How far back a retention policy keeps snapshots, derived from its rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetentionReach {
    /// The oldest snapshot the rules keep is about this many days old.
    Days(u32),
    /// A rule keeps snapshots without a time limit.
    Unlimited,
}

/// Validated non-zero duration of a `--keep-within*` rule as restic reads it (`1y6m`, `30d`, `48h`).
///
/// Parsed once on construction or deserialization and consumed directly by validation, reach
/// calculation, the retention editor, and simulation without re-parsing strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ResticDuration {
    years: i64,
    months: i64,
    days: i64,
    hours: i64,
}

impl ResticDuration {
    /// Parses a restic `--keep-within*` duration (`y`, `m`, `d`, `h` chunks, e.g. `48h`, `30d`, `1y6m`).
    ///
    /// Matches restic's own parser semantics (later chunks of the same unit overwrite earlier ones)
    /// and rejects empty, malformed, overflowing, or zero durations.
    pub fn parse(raw: &str) -> Result<Self, ModelError> {
        let mut rest = raw.trim();
        if rest.is_empty() {
            return Err(ModelError::InvalidBackup(
                "retention duration must not be empty".to_string(),
            ));
        }
        let mut years = 0i64;
        let mut months = 0i64;
        let mut days = 0i64;
        let mut hours = 0i64;
        while !rest.is_empty() {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 || digits >= rest.len() {
                return Err(ModelError::InvalidBackup(format!(
                    "invalid retention duration '{raw}': expected <number><y|m|d|h>"
                )));
            }
            let num: i64 = rest[..digits].parse().map_err(|_| {
                ModelError::InvalidBackup(format!("invalid number in duration '{raw}'"))
            })?;
            let unit = rest.as_bytes()[digits];
            match unit {
                b'y' => years = num,
                b'm' => months = num,
                b'd' => days = num,
                b'h' => hours = num,
                other => {
                    return Err(ModelError::InvalidBackup(format!(
                        "invalid duration unit '{}' in '{raw}': allowed units are y, m, d, h",
                        other as char
                    )));
                }
            }
            rest = &rest[digits + 1..];
        }
        Self::from_parts(years, months, days, hours).ok_or_else(|| {
            ModelError::InvalidBackup(format!("retention duration '{raw}' must be greater than 0"))
        })
    }

    /// Constructs a [`ResticDuration`] from non-negative parts; returns `None` if negative or zero.
    pub fn from_parts(years: i64, months: i64, days: i64, hours: i64) -> Option<Self> {
        if years < 0 || months < 0 || days < 0 || hours < 0 {
            return None;
        }
        if years == 0 && months == 0 && days == 0 && hours == 0 {
            return None;
        }
        Some(Self {
            years,
            months,
            days,
            hours,
        })
    }

    pub const fn years(self) -> i64 {
        self.years
    }

    pub const fn months(self) -> i64 {
        self.months
    }

    pub const fn days(self) -> i64 {
        self.days
    }

    pub const fn hours(self) -> i64 {
        self.hours
    }

    /// Days this duration stands for (`y` = 365, `m` = 30, `d` = 1, `h` rounded up).
    pub fn as_days(self) -> u32 {
        let total = self
            .years
            .cast_unsigned()
            .saturating_mul(365)
            .saturating_add(self.months.cast_unsigned().saturating_mul(30))
            .saturating_add(self.days.cast_unsigned())
            .saturating_add(self.hours.cast_unsigned().div_ceil(24));
        u32::try_from(total).unwrap_or(u32::MAX)
    }
}

impl fmt::Display for ResticDuration {
    /// Canonical restic duration form: non-zero parts in `y`, `m`, `d`, `h` order (`1y6m`, `30d`).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (value, unit) in [
            (self.years, 'y'),
            (self.months, 'm'),
            (self.days, 'd'),
            (self.hours, 'h'),
        ] {
            if value != 0 {
                write!(f, "{value}{unit}")?;
            }
        }
        Ok(())
    }
}

impl FromStr for ResticDuration {
    type Err = ModelError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for ResticDuration {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ResticDuration {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(de::Error::custom)
    }
}

fn deserialize_opt_duration<'de, D>(deserializer: D) -> Result<Option<ResticDuration>, D::Error>
where
    D: Deserializer<'de>,
{
    let Some(raw) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None);
    };
    if raw.trim().is_empty() {
        return Ok(None);
    }
    ResticDuration::parse(&raw)
        .map(Some)
        .map_err(de::Error::custom)
}

/// Validates a restic `--keep-within*` duration (`y`, `m`, `d`, `h` chunks, e.g. `48h`, `30d`, `1y6m`).
pub fn validate_restic_duration(raw: &str) -> Result<String, ModelError> {
    ResticDuration::parse(raw).map(|d| d.to_string())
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
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_opt_duration"
    )]
    pub keep_within: Option<ResticDuration>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_opt_duration"
    )]
    pub keep_within_hourly: Option<ResticDuration>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_opt_duration"
    )]
    pub keep_within_daily: Option<ResticDuration>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_opt_duration"
    )]
    pub keep_within_weekly: Option<ResticDuration>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_opt_duration"
    )]
    pub keep_within_monthly: Option<ResticDuration>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_opt_duration"
    )]
    pub keep_within_yearly: Option<ResticDuration>,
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

    /// Keeps the last 5 snapshots (`--keep-last 5`), used for unassigned snapshot retention.
    pub fn last_5() -> Self {
        Self {
            keep_last: Some(KeepCount::Count(5)),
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
        for duration in by_duration.into_iter().flatten() {
            days = days.max(Some(duration.as_days()));
        }
        days.map(RetentionReach::Days)
    }

    /// Validates all retention counts and ensures at least one active rule.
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
            self.keep_within,
            self.keep_within_hourly,
            self.keep_within_daily,
            self.keep_within_weekly,
            self.keep_within_monthly,
            self.keep_within_yearly,
        ];
        active_rules += durations.into_iter().flatten().count();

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
            ("--keep-within", self.keep_within),
            ("--keep-within-hourly", self.keep_within_hourly),
            ("--keep-within-daily", self.keep_within_daily),
            ("--keep-within-weekly", self.keep_within_weekly),
            ("--keep-within-monthly", self.keep_within_monthly),
            ("--keep-within-yearly", self.keep_within_yearly),
        ];
        for (flag, opt) in duration_flags {
            if let Some(duration) = opt {
                args.push(flag.to_string());
                args.push(duration.to_string());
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

impl RetentionPolicy {
    /// Whether an hourly retention rule (`keep_hourly` or `keep_within_hourly`) is active.
    pub fn has_hourly_rule(&self) -> bool {
        let count_active = matches!(
            self.keep_hourly,
            Some(KeepCount::Unlimited | KeepCount::Count(1..))
        );
        count_active || self.keep_within_hourly.is_some()
    }
}

/// Whether `policy` has an hourly rule while `schedule` runs less often than once per hour.
pub fn hourly_rule_meets_slower_schedule(policy: &RetentionPolicy, schedule: &Schedule) -> bool {
    policy.has_hourly_rule() && schedule.is_less_than_hourly()
}

/// Whether `policy` has an hourly rule while `schedule` draft runs less often than once per hour.
pub fn hourly_rule_meets_slower_schedule_draft(
    policy: &RetentionPolicy,
    schedule: &ScheduleDraft,
) -> bool {
    policy.has_hourly_rule() && schedule.is_less_than_hourly()
}

#[cfg(test)]
mod tests;
