// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Schedule value objects and domain types (`TimeOfDay`, `Weekday`, `NthWeekday`, `Schedule`,
//! `RunConditions`).

use crate::model::{DestinationKind, ModelError};
use jiff::civil::Date;
use serde::{Deserialize, Deserializer, Serialize, de};
use std::fmt;
use std::ops::RangeInclusive;

/// The intervals «every n days» allows, in days.
pub const EVERY_N_DAYS_RANGE: RangeInclusive<u32> = 2..=365;

/// The intervals «every n hours» allows, in hours.
pub const EVERY_N_HOURS_RANGE: RangeInclusive<u32> = 1..=23;

/// Allowed minimum interval between automatic plug-in (`OnConnect`) backups, in hours.
pub const ON_CONNECT_MIN_INTERVAL_HOURS_RANGE: RangeInclusive<u32> = 1..=720;

/// Default minimum interval between automatic plug-in (`OnConnect`) backups, in hours.
pub const DEFAULT_ON_CONNECT_MIN_INTERVAL_HOURS: u32 = 24;

fn default_on_connect_min_interval_hours() -> u32 {
    DEFAULT_ON_CONNECT_MIN_INTERVAL_HOURS
}

/// Default number of missed scheduled slots before a backup is marked overdue.
pub(crate) const DEFAULT_OVERDUE_THRESHOLD: u32 = 2;

/// Validated wall-clock time of day (`00:00`..=`23:59`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct TimeOfDay {
    hour: u8,
    minute: u8,
}

impl TimeOfDay {
    /// Noon (`12:00`).
    pub const NOON: Self = Self {
        hour: 12,
        minute: 0,
    };

    /// Validates and constructs a [`TimeOfDay`] (`hour < 24 && minute < 60`).
    pub fn new(hour: u8, minute: u8) -> Result<Self, ModelError> {
        if hour >= 24 || minute >= 60 {
            return Err(ModelError::InvalidBackup(format!(
                "invalid schedule time {hour:02}:{minute:02}"
            )));
        }
        Ok(Self { hour, minute })
    }

    pub const fn hour(self) -> u8 {
        self.hour
    }

    pub const fn minute(self) -> u8 {
        self.minute
    }
}

impl fmt::Display for TimeOfDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}:{:02}", self.hour, self.minute)
    }
}

impl<'de> Deserialize<'de> for TimeOfDay {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct RawTimeOfDay {
            hour: u8,
            minute: u8,
        }
        let raw = RawTimeOfDay::deserialize(deserializer)?;
        Self::new(raw.hour, raw.minute).map_err(de::Error::custom)
    }
}

/// ISO weekday for calendar schedules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weekday {
    Monday = 1,
    Tuesday = 2,
    Wednesday = 3,
    Thursday = 4,
    Friday = 5,
    Saturday = 6,
    Sunday = 7,
}

impl Weekday {
    pub fn from_iso_number(day: u8) -> Result<Self, ModelError> {
        match day {
            1 => Ok(Self::Monday),
            2 => Ok(Self::Tuesday),
            3 => Ok(Self::Wednesday),
            4 => Ok(Self::Thursday),
            5 => Ok(Self::Friday),
            6 => Ok(Self::Saturday),
            7 => Ok(Self::Sunday),
            other => Err(ModelError::InvalidBackup(format!(
                "weekday must be 1..=7, got {other}"
            ))),
        }
    }

    pub fn iso_number(self) -> u8 {
        self as u8
    }

    pub(crate) fn from_jiff(w: jiff::civil::Weekday) -> Self {
        match w {
            jiff::civil::Weekday::Monday => Self::Monday,
            jiff::civil::Weekday::Tuesday => Self::Tuesday,
            jiff::civil::Weekday::Wednesday => Self::Wednesday,
            jiff::civil::Weekday::Thursday => Self::Thursday,
            jiff::civil::Weekday::Friday => Self::Friday,
            jiff::civil::Weekday::Saturday => Self::Saturday,
            jiff::civil::Weekday::Sunday => Self::Sunday,
        }
    }
}

/// Ordinal weekday within a month for monthly maintenance schedules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NthWeekday {
    First,
    Second,
    Third,
    Fourth,
    Last,
}

/// Deserializes a [`Weekday`] from either its snake_case name (`"monday"`..`"sunday"`) or a
/// legacy ISO weekday integer (`1..=7`) written by older configs/metadata snapshots.
pub(super) fn deserialize_weekday_or_iso<'de, D>(deserializer: D) -> Result<Weekday, D::Error>
where
    D: Deserializer<'de>,
{
    struct WeekdayVisitor;

    impl de::Visitor<'_> for WeekdayVisitor {
        type Value = Weekday;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a weekday name (monday..sunday) or ISO weekday number (1..=7)")
        }

        fn visit_u64<E: de::Error>(self, value: u64) -> Result<Self::Value, E> {
            let day = u8::try_from(value)
                .map_err(|_| E::custom(format!("weekday must be 1..=7, got {value}")))?;
            Weekday::from_iso_number(day).map_err(E::custom)
        }

        fn visit_i64<E: de::Error>(self, value: i64) -> Result<Self::Value, E> {
            let day = u8::try_from(value)
                .map_err(|_| E::custom(format!("weekday must be 1..=7, got {value}")))?;
            Weekday::from_iso_number(day).map_err(E::custom)
        }

        fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
            match value {
                "monday" => Ok(Weekday::Monday),
                "tuesday" => Ok(Weekday::Tuesday),
                "wednesday" => Ok(Weekday::Wednesday),
                "thursday" => Ok(Weekday::Thursday),
                "friday" => Ok(Weekday::Friday),
                "saturday" => Ok(Weekday::Saturday),
                "sunday" => Ok(Weekday::Sunday),
                other => Err(E::custom(format!("unknown weekday '{other}'"))),
            }
        }
    }

    deserializer.deserialize_any(WeekdayVisitor)
}

mod civil_date_serde {
    use jiff::civil::Date;
    use serde::{Deserialize, Deserializer, Serializer, de};

    pub(super) fn serialize<S: Serializer>(date: &Date, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(date)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Date, D::Error> {
        let raw = String::deserialize(deserializer)?;
        raw.trim()
            .parse::<Date>()
            .map_err(|err| de::Error::custom(format!("invalid schedule start_date '{raw}': {err}")))
    }
}

/// Schedule definition (glossary: `Schedule`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Schedule {
    #[default]
    ManualOnly,
    Daily {
        #[serde(flatten)]
        time: TimeOfDay,
    },
    SpecificWeekdays {
        weekdays: Vec<Weekday>,
        #[serde(flatten)]
        time: TimeOfDay,
    },
    Weekly {
        #[serde(deserialize_with = "deserialize_weekday_or_iso")]
        weekday: Weekday,
        #[serde(flatten)]
        time: TimeOfDay,
    },
    EveryNDays {
        interval_days: u32,
        /// Start date (`YYYY-MM-DD`).
        #[serde(with = "civil_date_serde")]
        start_date: Date,
        #[serde(flatten)]
        time: TimeOfDay,
    },
    EveryNHours {
        interval_hours: u32,
    },
    OnConnect {
        #[serde(default = "default_on_connect_min_interval_hours")]
        min_interval_hours: u32,
    },
}

impl Schedule {
    /// Default schedule for newly configured scheduled backups (daily 12:00).
    pub fn default_scheduled() -> Self {
        Self::Daily {
            time: TimeOfDay::NOON,
        }
    }

    /// Whether this schedule runs less often than once per hour.
    pub fn is_less_than_hourly(&self) -> bool {
        !matches!(self, Self::EveryNHours { interval_hours: 1 })
    }

    pub fn validate(&self) -> Result<(), ModelError> {
        match self {
            Self::ManualOnly | Self::Daily { .. } | Self::Weekly { .. } => Ok(()),
            Self::SpecificWeekdays { weekdays, .. } => {
                if weekdays.is_empty() {
                    return Err(ModelError::InvalidBackup(
                        "weekday schedule requires at least one weekday".to_string(),
                    ));
                }
                Ok(())
            }
            Self::EveryNDays { interval_days, .. } => {
                if !EVERY_N_DAYS_RANGE.contains(interval_days) {
                    return Err(ModelError::InvalidBackup(format!(
                        "interval_days must be between {} and {}, got {interval_days}",
                        EVERY_N_DAYS_RANGE.start(),
                        EVERY_N_DAYS_RANGE.end()
                    )));
                }
                Ok(())
            }
            Self::EveryNHours { interval_hours } => {
                if !EVERY_N_HOURS_RANGE.contains(interval_hours) {
                    return Err(ModelError::InvalidBackup(format!(
                        "interval_hours must be between {} and {}, got {interval_hours}",
                        EVERY_N_HOURS_RANGE.start(),
                        EVERY_N_HOURS_RANGE.end()
                    )));
                }
                Ok(())
            }
            Self::OnConnect { min_interval_hours } => {
                if !ON_CONNECT_MIN_INTERVAL_HOURS_RANGE.contains(min_interval_hours) {
                    return Err(ModelError::InvalidBackup(format!(
                        "min_interval_hours must be between {} and {}, got {min_interval_hours}",
                        ON_CONNECT_MIN_INTERVAL_HOURS_RANGE.start(),
                        ON_CONNECT_MIN_INTERVAL_HOURS_RANGE.end()
                    )));
                }
                Ok(())
            }
        }
    }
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

impl RunConditions {
    /// Run conditions as they apply to a destination of `kind`: a local directory or drive needs
    /// no network, so its network conditions are dropped.
    pub fn for_destination(mut self, kind: &DestinationKind) -> Self {
        if !kind.is_network() {
            self.require_network = false;
            self.skip_on_metered_network = false;
            self.allowed_networks.clear();
        }
        self
    }
}
