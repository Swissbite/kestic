// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The fields of the schedule editor: read from a [`Schedule`] and its overdue threshold,
//! written back to them and compared with the saved ones.

use crate::removable::UNPLUGGED_REMINDER_DAYS_RANGE;
use crate::schedule::types::deserialize_weekday_or_iso;
use crate::schedule::{
    DEFAULT_ON_CONNECT_MIN_INTERVAL_HOURS, EVERY_N_DAYS_RANGE, EVERY_N_HOURS_RANGE,
    ON_CONNECT_MIN_INTERVAL_HOURS_RANGE, RunConditions, Schedule, TimeOfDay, Weekday,
};
use serde::{Deserialize, Serialize};

/// The interval the editor offers for «every n days» before the user picks one.
const DEFAULT_EVERY_N_DAYS: u32 = 3;

/// The interval the editor offers for «every n hours» before the user picks one.
const DEFAULT_EVERY_N_HOURS: u32 = 1;

fn default_every_n_hours() -> u32 {
    DEFAULT_EVERY_N_HOURS
}

fn default_on_connect_min_interval_hours() -> u32 {
    DEFAULT_ON_CONNECT_MIN_INTERVAL_HOURS
}

/// How often the editor runs a backup. A weekly schedule is shown as one weekday.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleFormKind {
    Daily,
    SpecificWeekdays,
    EveryNDays,
    EveryNHours,
    OnConnect,
    ManualOnly,
}

/// Unvalidated schedule payload exchanged with the GUI schedule editor before validation.
///
/// Mirrors the wire format of [`Schedule`] so in-progress user input (e.g. a partially typed
/// `start_date`) can round-trip through JSON and report field-specific validation errors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScheduleDraft {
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
        #[serde(deserialize_with = "deserialize_weekday_or_iso")]
        weekday: Weekday,
        hour: u8,
        minute: u8,
    },
    EveryNDays {
        interval_days: u32,
        start_date: String,
        hour: u8,
        minute: u8,
    },
    EveryNHours {
        interval_hours: u32,
    },
    OnConnect {
        #[serde(default = "default_on_connect_min_interval_hours")]
        min_interval_hours: u32,
    },
}

/// Field-level validation error produced when converting a [`ScheduleDraft`] into a [`Schedule`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleDraftError {
    EmptyWeekdays,
    IntervalDaysOutOfRange,
    InvalidStartDate,
    IntervalHoursOutOfRange,
    MinIntervalHoursOutOfRange,
    InvalidTime,
}

impl ScheduleDraft {
    /// Whether this schedule draft runs less often than once per hour.
    ///
    /// An unvalidated `EveryNHours { interval_hours: 0 }` is treated as invalid rather than
    /// slower than hourly so the editor does not stack a hint onto the range error.
    pub fn is_less_than_hourly(&self) -> bool {
        !matches!(
            self,
            Self::EveryNHours {
                interval_hours: 0 | 1
            }
        )
    }

    /// Converts a validated [`Schedule`] into its equivalent editor draft.
    pub fn from_schedule(schedule: &Schedule) -> Self {
        match schedule {
            Schedule::ManualOnly => Self::ManualOnly,
            Schedule::Daily { time } => Self::Daily {
                hour: time.hour(),
                minute: time.minute(),
            },
            Schedule::SpecificWeekdays { weekdays, time } => Self::SpecificWeekdays {
                weekdays: weekdays.clone(),
                hour: time.hour(),
                minute: time.minute(),
            },
            Schedule::Weekly { weekday, time } => Self::Weekly {
                weekday: *weekday,
                hour: time.hour(),
                minute: time.minute(),
            },
            Schedule::EveryNDays {
                interval_days,
                start_date,
                time,
            } => Self::EveryNDays {
                interval_days: *interval_days,
                start_date: start_date.to_string(),
                hour: time.hour(),
                minute: time.minute(),
            },
            Schedule::EveryNHours { interval_hours } => Self::EveryNHours {
                interval_hours: *interval_hours,
            },
            Schedule::OnConnect { min_interval_hours } => Self::OnConnect {
                min_interval_hours: *min_interval_hours,
            },
        }
    }

    /// Validates this draft and converts it into a [`Schedule`].
    pub fn validate_into_schedule(&self) -> Result<Schedule, ScheduleDraftError> {
        match self {
            Self::ManualOnly => Ok(Schedule::ManualOnly),
            Self::Daily { hour, minute } => {
                let time =
                    TimeOfDay::new(*hour, *minute).map_err(|_| ScheduleDraftError::InvalidTime)?;
                Ok(Schedule::Daily { time })
            }
            Self::SpecificWeekdays {
                weekdays,
                hour,
                minute,
            } => {
                if weekdays.is_empty() {
                    return Err(ScheduleDraftError::EmptyWeekdays);
                }
                let time =
                    TimeOfDay::new(*hour, *minute).map_err(|_| ScheduleDraftError::InvalidTime)?;
                Ok(Schedule::SpecificWeekdays {
                    weekdays: weekdays.clone(),
                    time,
                })
            }
            Self::Weekly {
                weekday,
                hour,
                minute,
            } => {
                let time =
                    TimeOfDay::new(*hour, *minute).map_err(|_| ScheduleDraftError::InvalidTime)?;
                Ok(Schedule::Weekly {
                    weekday: *weekday,
                    time,
                })
            }
            Self::EveryNDays {
                interval_days,
                start_date,
                hour,
                minute,
            } => {
                if !EVERY_N_DAYS_RANGE.contains(interval_days) {
                    return Err(ScheduleDraftError::IntervalDaysOutOfRange);
                }
                let parsed_date = start_date
                    .trim()
                    .parse::<jiff::civil::Date>()
                    .map_err(|_| ScheduleDraftError::InvalidStartDate)?;
                let time =
                    TimeOfDay::new(*hour, *minute).map_err(|_| ScheduleDraftError::InvalidTime)?;
                Ok(Schedule::EveryNDays {
                    interval_days: *interval_days,
                    start_date: parsed_date,
                    time,
                })
            }
            Self::EveryNHours { interval_hours } => {
                if !EVERY_N_HOURS_RANGE.contains(interval_hours) {
                    return Err(ScheduleDraftError::IntervalHoursOutOfRange);
                }
                Ok(Schedule::EveryNHours {
                    interval_hours: *interval_hours,
                })
            }
            Self::OnConnect { min_interval_hours } => {
                if !ON_CONNECT_MIN_INTERVAL_HOURS_RANGE.contains(min_interval_hours) {
                    return Err(ScheduleDraftError::MinIntervalHoursOutOfRange);
                }
                Ok(Schedule::OnConnect {
                    min_interval_hours: *min_interval_hours,
                })
            }
        }
    }
}

/// The fields of the schedule editor. Fields the chosen kind does not use keep their value, so
/// switching back shows them again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleForm {
    pub kind: ScheduleFormKind,
    pub weekdays: Vec<Weekday>,
    pub(super) interval_days: u32,
    #[serde(default = "default_every_n_hours")]
    pub(super) interval_hours: u32,
    #[serde(default = "default_on_connect_min_interval_hours")]
    pub(super) min_interval_hours: u32,
    /// `YYYY-MM-DD`, as typed or picked; checked by [`ScheduleDraft::validate_into_schedule`].
    pub(super) start_date: String,
    pub(super) hour: u8,
    pub(super) minute: u8,
    /// The backup uses the global overdue threshold.
    pub(super) use_global_overdue: bool,
    /// The backup's own threshold, used when `use_global_overdue` is off.
    pub(super) custom_overdue_threshold: u32,
}

/// A calendar day for the date picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(super) struct PickerDate {
    pub(super) year: i16,
    pub(super) month: i8,
    pub(super) day: i8,
}

/// What the editor shows for its current fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScheduleFormState {
    /// The schedule draft the fields stand for (not yet validated).
    pub schedule: ScheduleDraft,
    /// The backup's overdue threshold; 0 = the global one.
    pub overdue_threshold: u32,
    /// The schedule or the threshold differs from the saved one.
    pub(super) dirty: bool,
    /// The day the date picker opens on: the start date, or `today` when it is not a date.
    pub(super) picker_date: PickerDate,
    /// The longest interval «every n days» allows; the page's field goes up to it.
    pub(super) interval_days_max: u32,
    /// The longest interval «every n hours» allows; the page's field goes up to it.
    pub(super) interval_hours_max: u32,
    /// The longest minimum interval «on connect» allows; the page's field goes up to it.
    pub(super) min_interval_hours_max: u32,
    /// The longest unplugged-drive reminder interval allowed; the page's field goes up to it.
    pub(super) unplugged_reminder_days_max: u32,
}

impl Default for ScheduleForm {
    /// The fields the editor starts with: daily at 12:00 with the global overdue threshold.
    fn default() -> Self {
        Self {
            kind: ScheduleFormKind::Daily,
            weekdays: vec![Weekday::Monday],
            interval_days: DEFAULT_EVERY_N_DAYS,
            interval_hours: DEFAULT_EVERY_N_HOURS,
            min_interval_hours: DEFAULT_ON_CONNECT_MIN_INTERVAL_HOURS,
            start_date: String::new(),
            hour: 12,
            minute: 0,
            use_global_overdue: true,
            custom_overdue_threshold: 2,
        }
    }
}

/// `schedule` with a weekly schedule as one weekday, the weekdays in order and the start date
/// trimmed (`today` when empty), so two schedules that run alike compare equal.
fn normalized(schedule: &ScheduleDraft, today: &str) -> ScheduleDraft {
    match schedule {
        ScheduleDraft::Weekly {
            weekday,
            hour,
            minute,
        } => ScheduleDraft::SpecificWeekdays {
            weekdays: vec![*weekday],
            hour: *hour,
            minute: *minute,
        },
        ScheduleDraft::SpecificWeekdays {
            weekdays,
            hour,
            minute,
        } => {
            let mut weekdays = weekdays.clone();
            weekdays.sort();
            ScheduleDraft::SpecificWeekdays {
                weekdays,
                hour: *hour,
                minute: *minute,
            }
        }
        ScheduleDraft::EveryNDays {
            interval_days,
            start_date,
            hour,
            minute,
        } => {
            let start = if start_date.is_empty() {
                today
            } else {
                start_date
            };
            ScheduleDraft::EveryNDays {
                interval_days: *interval_days,
                start_date: start.trim().to_string(),
                hour: *hour,
                minute: *minute,
            }
        }
        other => other.clone(),
    }
}

fn picker_date(raw: &str) -> Option<PickerDate> {
    let date = raw.trim().parse::<jiff::civil::Date>().ok()?;
    Some(PickerDate {
        year: date.year(),
        month: date.month(),
        day: date.day(),
    })
}

impl ScheduleForm {
    /// The fields after loading `schedule` and its `overdue_threshold` (0 = global) over
    /// `self`: only the fields of the schedule's kind change. An empty start date becomes
    /// `today`; without an own threshold the field offers `default_overdue` (at least 1).
    pub fn load(
        mut self,
        schedule: &Schedule,
        overdue_threshold: u32,
        today: &str,
        default_overdue: u32,
    ) -> Self {
        match schedule {
            Schedule::ManualOnly => {
                self.kind = ScheduleFormKind::ManualOnly;
                self.hour = 12;
                self.minute = 0;
            }
            Schedule::Daily { time } => {
                self.kind = ScheduleFormKind::Daily;
                (self.hour, self.minute) = (time.hour(), time.minute());
            }
            Schedule::Weekly { weekday, time } => {
                self.kind = ScheduleFormKind::SpecificWeekdays;
                self.weekdays = vec![*weekday];
                (self.hour, self.minute) = (time.hour(), time.minute());
            }
            Schedule::SpecificWeekdays { weekdays, time } => {
                self.kind = ScheduleFormKind::SpecificWeekdays;
                self.weekdays = if weekdays.is_empty() {
                    vec![Weekday::Monday]
                } else {
                    weekdays.clone()
                };
                (self.hour, self.minute) = (time.hour(), time.minute());
            }
            Schedule::EveryNDays {
                interval_days,
                start_date,
                time,
            } => {
                self.kind = ScheduleFormKind::EveryNDays;
                self.interval_days = *interval_days;
                self.start_date = start_date.to_string();
                (self.hour, self.minute) = (time.hour(), time.minute());
            }
            Schedule::EveryNHours { interval_hours } => {
                self.kind = ScheduleFormKind::EveryNHours;
                self.interval_hours = *interval_hours;
            }
            Schedule::OnConnect { min_interval_hours } => {
                self.kind = ScheduleFormKind::OnConnect;
                self.min_interval_hours = *min_interval_hours;
            }
        }
        if self.start_date.is_empty() {
            self.start_date = today.to_string();
        }
        self.use_global_overdue = overdue_threshold == 0;
        self.custom_overdue_threshold = if overdue_threshold > 0 {
            overdue_threshold
        } else {
            default_overdue.max(1)
        };
        self
    }

    /// The schedule draft the fields stand for, with the start date trimmed.
    fn to_draft(&self) -> ScheduleDraft {
        let (hour, minute) = (self.hour, self.minute);
        match self.kind {
            ScheduleFormKind::ManualOnly => ScheduleDraft::ManualOnly,
            ScheduleFormKind::Daily => ScheduleDraft::Daily { hour, minute },
            ScheduleFormKind::SpecificWeekdays => ScheduleDraft::SpecificWeekdays {
                weekdays: self.weekdays.clone(),
                hour,
                minute,
            },
            ScheduleFormKind::EveryNDays => ScheduleDraft::EveryNDays {
                interval_days: self.interval_days,
                start_date: self.start_date.trim().to_string(),
                hour,
                minute,
            },
            ScheduleFormKind::EveryNHours => ScheduleDraft::EveryNHours {
                interval_hours: self.interval_hours,
            },
            ScheduleFormKind::OnConnect => ScheduleDraft::OnConnect {
                min_interval_hours: self.min_interval_hours,
            },
        }
    }

    /// The backup's overdue threshold; 0 = the global one.
    fn overdue_threshold(&self) -> u32 {
        if self.use_global_overdue {
            0
        } else {
            self.custom_overdue_threshold
        }
    }

    /// The schedule draft, the threshold and whether they differ from the saved ones.
    pub fn state(&self, saved: &Schedule, saved_overdue: u32, today: &str) -> ScheduleFormState {
        let schedule = self.to_draft();
        let saved_draft = ScheduleDraft::from_schedule(saved);
        let overdue_threshold = self.overdue_threshold();
        let fallback = picker_date(today).unwrap_or(PickerDate {
            year: 1970,
            month: 1,
            day: 1,
        });
        ScheduleFormState {
            dirty: normalized(&schedule, today) != normalized(&saved_draft, today)
                || overdue_threshold != saved_overdue,
            picker_date: picker_date(&self.start_date).unwrap_or(fallback),
            interval_days_max: *EVERY_N_DAYS_RANGE.end(),
            interval_hours_max: *EVERY_N_HOURS_RANGE.end(),
            min_interval_hours_max: *ON_CONNECT_MIN_INTERVAL_HOURS_RANGE.end(),
            unplugged_reminder_days_max: *UNPLUGGED_REMINDER_DAYS_RANGE.end(),
            schedule,
            overdue_threshold,
        }
    }
}

/// Toggles `key` in a JSON array of weekday keys.
pub fn toggle_weekday_in_json(weekdays_json: &str, key: &str) -> String {
    let Ok(mut weekdays) = serde_json::from_str::<Vec<String>>(weekdays_json) else {
        return weekdays_json.to_string();
    };
    if let Some(pos) = weekdays.iter().position(|w| w == key) {
        weekdays.remove(pos);
    } else if !key.is_empty() {
        weekdays.push(key.to_string());
    }
    serde_json::to_string(&weekdays).unwrap_or_else(|_| weekdays_json.to_string())
}

/// Index of `kind` in the schedule frequency combo box (`daily` = 0).
pub fn schedule_frequency_index(kind: &str) -> i32 {
    match kind {
        "specific_weekdays" => 1,
        "every_n_days" => 2,
        "every_n_hours" => 3,
        "manual_only" => 4,
        "on_connect" => 5,
        _ => 0,
    }
}

/// Editor fields for backup run conditions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunConditionsForm {
    pub require_ac_power: bool,
    pub require_network: bool,
    pub skip_on_metered_network: bool,
    pub allowed_networks: Vec<String>,
}

impl Default for RunConditionsForm {
    fn default() -> Self {
        let defaults = RunConditions::default();
        Self {
            require_ac_power: defaults.require_ac_power,
            require_network: defaults.require_network,
            skip_on_metered_network: defaults.skip_on_metered_network,
            allowed_networks: defaults.allowed_networks,
        }
    }
}

/// Derived run conditions and dirty state for the run conditions editor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunConditionsFormState {
    pub conditions: RunConditions,
    pub dirty: bool,
}

fn normalize_conditions_for_destination(
    mut cond: RunConditions,
    network_destination: bool,
) -> RunConditions {
    if !network_destination {
        cond.require_network = false;
        cond.skip_on_metered_network = false;
        cond.allowed_networks.clear();
    }
    cond
}

impl RunConditionsForm {
    /// Builds form fields from saved `RunConditions`.
    pub fn from_conditions(saved: &RunConditions) -> Self {
        Self {
            require_ac_power: saved.require_ac_power,
            require_network: saved.require_network,
            skip_on_metered_network: saved.skip_on_metered_network,
            allowed_networks: saved.allowed_networks.clone(),
        }
    }

    /// Computes normalized conditions (clearing network rules for local destinations) and
    /// whether they differ from `saved`.
    pub fn state(
        &self,
        saved: &RunConditions,
        network_destination: bool,
    ) -> RunConditionsFormState {
        let conditions = normalize_conditions_for_destination(
            RunConditions {
                require_ac_power: self.require_ac_power,
                require_network: self.require_network,
                skip_on_metered_network: self.skip_on_metered_network,
                allowed_networks: self.allowed_networks.clone(),
            },
            network_destination,
        );
        let normalized_saved =
            normalize_conditions_for_destination(saved.clone(), network_destination);
        RunConditionsFormState {
            dirty: conditions != normalized_saved,
            conditions,
        }
    }
}

#[cfg(test)]
mod tests;
