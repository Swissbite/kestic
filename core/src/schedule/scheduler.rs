// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pure deterministic scheduler, DST/timezone resolution, overdue tracking, pause windows,
//! backoff state machine, and per-destination run planner.

use crate::model::{
    Backup, BackupId, Destination, DestinationId, MaintenanceEntrySchedule, MaintenanceSchedule,
    NthWeekday, PendingReason, RunConditions, Schedule, Weekday,
};
use crate::run::history::{
    BackoffKind, BackupRuntimeState, DestinationMaintenanceState, PauseState,
};
use crate::snapshot::presence::MissingLastSnapshot;
use jiff::Timestamp;
use jiff::civil::{Date, Time};
use jiff::tz::{AmbiguousOffset, TimeZone};
use kestic_i18n::codes::PendingReasonCode;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use time::OffsetDateTime;

/// Number of transient-failure retries before waiting for the next regular slot.
const BACKOFF_RETRIES: u32 = 3;

/// Backoff delays (in seconds) after consecutive transient failures.
const BACKOFF_DELAYS_SECS: [i64; BACKOFF_RETRIES as usize] = [5 * 60, 15 * 60, 60 * 60];

/// Injectable timezone specification so unit tests can evaluate IANA DST rules
/// (e.g. `Europe/Zurich`) deterministically without mutating process environment.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TimezoneSpec {
    #[default]
    System,
    Named(String),
}

impl TimezoneSpec {
    pub fn resolve(&self) -> TimeZone {
        match self {
            Self::System => TimeZone::system(),
            Self::Named(name) => TimeZone::get(name).unwrap_or(TimeZone::UTC),
        }
    }
}

/// `dt` at the UTC offset the time zone of `tz_spec` has at that moment (unchanged when the
/// offset is out of range).
pub fn to_local_offset(dt: OffsetDateTime, tz_spec: &TimezoneSpec) -> OffsetDateTime {
    let seconds = tz_spec.resolve().to_offset(to_jiff_ts(dt)).seconds();
    time::UtcOffset::from_whole_seconds(seconds)
        .ok()
        .and_then(|offset| dt.checked_to_offset(offset))
        .unwrap_or(dt)
}

fn to_jiff_ts(dt: OffsetDateTime) -> Timestamp {
    Timestamp::from_second(dt.unix_timestamp()).unwrap_or(Timestamp::UNIX_EPOCH)
}

fn to_offset_dt(ts: Timestamp) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(ts.as_second()).unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

/// Resolves a local `(date, hour, minute)` into a UTC [`OffsetDateTime`]:
/// - Unambiguous: exact instant.
/// - DST fold (autumn fallback): first occurrence only.
/// - DST gap (spring forward): next valid minute at the transition (e.g. `02:30` -> `03:00`).
///
/// Returns `None` when `hour` or `minute` is not a valid time of day; schedules from the
/// configuration are validated on load, so this guards only against unchecked input.
pub fn resolve_local_slot(
    date: Date,
    hour: u8,
    minute: u8,
    tz: &TimeZone,
) -> Option<OffsetDateTime> {
    let time = Time::new(i8::try_from(hour).ok()?, i8::try_from(minute).ok()?, 0, 0).ok()?;
    Some(resolve_local_time(date, time, tz))
}

fn resolve_local_time(date: Date, time: Time, tz: &TimeZone) -> OffsetDateTime {
    let civil = date.to_datetime(time);
    let amb = tz.to_ambiguous_timestamp(civil);
    let ts = match amb.offset() {
        AmbiguousOffset::Unambiguous { .. } => amb.compatible().unwrap_or(Timestamp::UNIX_EPOCH),
        AmbiguousOffset::Fold { .. } => amb.earlier().unwrap_or(Timestamp::UNIX_EPOCH),
        AmbiguousOffset::Gap { .. } => {
            if let Ok(before) = amb.earlier()
                && let Some(transition) = tz.following(before).next()
            {
                transition.timestamp()
            } else {
                amb.compatible().unwrap_or(Timestamp::UNIX_EPOCH)
            }
        }
    };
    to_offset_dt(ts)
}

/// Resolves `00:00` local time on `date` (handling rare midnight DST gaps).
fn resolve_local_midnight(date: Date, tz: &TimeZone) -> OffsetDateTime {
    resolve_local_time(date, Time::midnight(), tz)
}

/// Formats `dt` as `HH:MM` in the resolved `tz_spec`.
pub fn format_local_hhmm(dt: OffsetDateTime, tz_spec: &TimezoneSpec) -> String {
    let local = tz_spec.resolve().to_datetime(to_jiff_ts(dt));
    format!("{:02}:{:02}", local.hour(), local.minute())
}

fn schedule_matches_date(schedule: &Schedule, date: Date) -> Option<(u8, u8)> {
    match schedule {
        Schedule::ManualOnly => None,
        Schedule::Daily { hour, minute } => Some((*hour, *minute)),
        Schedule::SpecificWeekdays {
            weekdays,
            hour,
            minute,
        } => {
            let wd = Weekday::from_jiff(date.weekday());
            weekdays.contains(&wd).then_some((*hour, *minute))
        }
        Schedule::Weekly {
            weekday,
            hour,
            minute,
        } => {
            let target = Weekday::from_iso_number(*weekday).ok()?;
            (Weekday::from_jiff(date.weekday()) == target).then_some((*hour, *minute))
        }
        Schedule::EveryNDays {
            interval_days,
            start_date,
            hour,
            minute,
        } => {
            let start = start_date.parse::<Date>().ok()?;
            if date < start || *interval_days == 0 {
                return None;
            }
            let delta_days = date.since(start).ok()?.get_days() as i64;
            let step = i64::from(*interval_days);
            (delta_days >= 0 && delta_days % step == 0).then_some((*hour, *minute))
        }
        Schedule::EveryNHours { .. } => None,
    }
}

fn nth_weekday_of_month(year: i16, month: i8, nth: NthWeekday, target: Weekday) -> Option<Date> {
    let first = Date::new(year, month, 1).ok()?;
    let days_in_month = first.days_in_month();
    let mut matches = Vec::new();
    for day in 1..=days_in_month {
        if let Ok(d) = Date::new(year, month, day)
            && Weekday::from_jiff(d.weekday()) == target
        {
            matches.push(d);
        }
    }
    match nth {
        NthWeekday::First => matches.first().copied(),
        NthWeekday::Second => matches.get(1).copied(),
        NthWeekday::Third => matches.get(2).copied(),
        NthWeekday::Fourth => matches.get(3).copied(),
        NthWeekday::Last => matches.last().copied(),
    }
}

fn maintenance_matches_date(schedule: &MaintenanceEntrySchedule, date: Date) -> Option<(u8, u8)> {
    match schedule {
        MaintenanceEntrySchedule::ManualOnly => None,
        MaintenanceEntrySchedule::Daily { hour, minute } => Some((*hour, *minute)),
        MaintenanceEntrySchedule::Weekly {
            weekday,
            hour,
            minute,
        } => (Weekday::from_jiff(date.weekday()) == *weekday).then_some((*hour, *minute)),
        MaintenanceEntrySchedule::Monthly {
            nth,
            weekday,
            hour,
            minute,
        } => {
            let expected = nth_weekday_of_month(date.year(), date.month(), *nth, *weekday)?;
            (date == expected).then_some((*hour, *minute))
        }
    }
}

/// Local dates from `after_exclusive` to `up_to_inclusive` (padded by a day on both sides for
/// zone offsets) on which `matches` yields a time, resolved to the slots in
/// `(after_exclusive, up_to_inclusive]`, sorted and deduplicated.
fn slots_between(
    after_exclusive: OffsetDateTime,
    up_to_inclusive: OffsetDateTime,
    tz_spec: &TimezoneSpec,
    matches: impl Fn(Date) -> Option<(u8, u8)>,
) -> Vec<OffsetDateTime> {
    if up_to_inclusive <= after_exclusive {
        return Vec::new();
    }

    let tz = tz_spec.resolve();
    let start_date = tz.to_datetime(to_jiff_ts(after_exclusive)).date();
    let end_date_base = tz.to_datetime(to_jiff_ts(up_to_inclusive)).date();
    let mut cur_date = start_date.yesterday().unwrap_or(start_date);
    let end_date = end_date_base.tomorrow().unwrap_or(end_date_base);

    let mut slots = Vec::new();
    while cur_date <= end_date {
        if let Some((hour, minute)) = matches(cur_date)
            && let Some(slot) = resolve_local_slot(cur_date, hour, minute, &tz)
            && slot > after_exclusive
            && slot <= up_to_inclusive
        {
            slots.push(slot);
        }
        let Some(next) = cur_date.tomorrow().ok() else {
            break;
        };
        cur_date = next;
    }
    slots.sort_unstable();
    slots.dedup();
    slots
}

fn first_hourly_slot_after(interval_hours: u32, after_exclusive: OffsetDateTime) -> Option<i64> {
    if !crate::retention::EVERY_N_HOURS_RANGE.contains(&interval_hours) {
        return None;
    }
    let step = i64::from(interval_hours) * 3600;
    let after_sec = after_exclusive.unix_timestamp();
    Some(after_sec - after_sec.rem_euclid(step) + step)
}

fn hourly_slots_between(
    interval_hours: u32,
    after_exclusive: OffsetDateTime,
    up_to_inclusive: OffsetDateTime,
) -> Vec<OffsetDateTime> {
    if up_to_inclusive <= after_exclusive {
        return Vec::new();
    }
    let Some(mut cur_sec) = first_hourly_slot_after(interval_hours, after_exclusive) else {
        return Vec::new();
    };
    let step = i64::from(interval_hours) * 3600;
    let up_to_sec = up_to_inclusive.unix_timestamp();
    let mut slots = Vec::new();
    while cur_sec <= up_to_sec {
        if let Ok(dt) = OffsetDateTime::from_unix_timestamp(cur_sec) {
            slots.push(dt);
        }
        let Some(next) = cur_sec.checked_add(step) else {
            break;
        };
        cur_sec = next;
    }
    slots
}

fn next_hourly_slots(
    interval_hours: u32,
    after_exclusive: OffsetDateTime,
    count: usize,
) -> Vec<OffsetDateTime> {
    if count == 0 {
        return Vec::new();
    }
    let Some(mut cur_sec) = first_hourly_slot_after(interval_hours, after_exclusive) else {
        return Vec::new();
    };
    let step = i64::from(interval_hours) * 3600;
    let mut slots = Vec::with_capacity(count);
    for _ in 0..count {
        if let Ok(dt) = OffsetDateTime::from_unix_timestamp(cur_sec) {
            slots.push(dt);
        }
        let Some(next) = cur_sec.checked_add(step) else {
            break;
        };
        cur_sec = next;
    }
    slots
}

/// Returns all scheduled backup timestamps strictly after `after_exclusive` and `<= up_to_inclusive`,
/// sorted chronologically.
pub fn backup_slots_between(
    schedule: &Schedule,
    after_exclusive: OffsetDateTime,
    up_to_inclusive: OffsetDateTime,
    tz_spec: &TimezoneSpec,
) -> Vec<OffsetDateTime> {
    if matches!(schedule, Schedule::ManualOnly) {
        return Vec::new();
    }
    if let Schedule::EveryNHours { interval_hours } = schedule {
        return hourly_slots_between(*interval_hours, after_exclusive, up_to_inclusive);
    }
    slots_between(after_exclusive, up_to_inclusive, tz_spec, |date| {
        schedule_matches_date(schedule, date)
    })
}

/// Returns the next `count` scheduled slots strictly after `after_exclusive` (for the schedule preview).
pub fn next_backup_slots(
    schedule: &Schedule,
    after_exclusive: OffsetDateTime,
    count: usize,
    tz_spec: &TimezoneSpec,
) -> Vec<OffsetDateTime> {
    if count == 0 || matches!(schedule, Schedule::ManualOnly) {
        return Vec::new();
    }
    if let Schedule::EveryNHours { interval_hours } = schedule {
        return next_hourly_slots(*interval_hours, after_exclusive, count);
    }

    let tz = tz_spec.resolve();
    let start_date = tz.to_datetime(to_jiff_ts(after_exclusive)).date();
    let mut cur_date = start_date.yesterday().unwrap_or(start_date);
    let mut slots = Vec::with_capacity(count);
    // Search up to 400 days ahead (covers EveryNDays up to 365 days).
    for _ in 0..800 {
        if let Some((hour, minute)) = schedule_matches_date(schedule, cur_date)
            && let Some(slot) = resolve_local_slot(cur_date, hour, minute, &tz)
            && slot > after_exclusive
        {
            slots.push(slot);
            if slots.len() >= count {
                break;
            }
        }
        let Some(next) = cur_date.tomorrow().ok() else {
            break;
        };
        cur_date = next;
    }
    slots
}

/// Returns all maintenance timestamps strictly after `after_exclusive` and `<= up_to_inclusive`.
pub fn maintenance_slots_between(
    schedule: &MaintenanceEntrySchedule,
    after_exclusive: OffsetDateTime,
    up_to_inclusive: OffsetDateTime,
    tz_spec: &TimezoneSpec,
) -> Vec<OffsetDateTime> {
    if matches!(schedule, MaintenanceEntrySchedule::ManualOnly) {
        return Vec::new();
    }
    slots_between(after_exclusive, up_to_inclusive, tz_spec, |date| {
        maintenance_matches_date(schedule, date)
    })
}

/// Returns the next scheduled maintenance slot strictly after `after_exclusive`.
pub fn next_maintenance_slot(
    schedule: &MaintenanceEntrySchedule,
    after_exclusive: OffsetDateTime,
    tz_spec: &TimezoneSpec,
) -> Option<OffsetDateTime> {
    if matches!(schedule, MaintenanceEntrySchedule::ManualOnly) {
        return None;
    }
    let tz = tz_spec.resolve();
    let start_date = tz.to_datetime(to_jiff_ts(after_exclusive)).date();
    let mut cur_date = start_date.yesterday().unwrap_or(start_date);
    for _ in 0..400 {
        if let Some((hour, minute)) = maintenance_matches_date(schedule, cur_date)
            && let Some(slot) = resolve_local_slot(cur_date, hour, minute, &tz)
            && slot > after_exclusive
        {
            return Some(slot);
        }
        cur_date = cur_date.tomorrow().ok()?;
    }
    None
}

/// Maximum supported finite pause duration in hours (10 years).
pub const MAX_PAUSE_HOURS: u32 = 24 * 365 * 10;

/// Preset durations for pausing schedules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PauseDuration {
    Hours { hours: u32 },
    UntilTomorrow,
    Indefinite,
}

/// Validates a [`PauseDuration`] before persisting or passing it to [`compute_pause_until`].
pub fn validate_pause_duration(duration: PauseDuration) -> Result<(), crate::model::ModelError> {
    if let PauseDuration::Hours { hours } = duration
        && (hours == 0 || hours > MAX_PAUSE_HOURS)
    {
        return Err(crate::model::ModelError::InvalidBackup(format!(
            "pause hours must be between 1 and {MAX_PAUSE_HOURS}, got {hours}"
        )));
    }
    Ok(())
}

/// Computes `paused_until` for a pause started at `now`.
///
/// For `PauseDuration::UntilTomorrow`, skips remaining slots today and ends at the earliest
/// scheduled slot on the next calendar day (e.g. tomorrow `08:00` if daily `08:00`), or `00:00`
/// local time tomorrow if no slot exists tomorrow.
pub fn compute_pause_until(
    now: OffsetDateTime,
    duration: PauseDuration,
    schedules: &[&Schedule],
    tz_spec: &TimezoneSpec,
) -> Option<OffsetDateTime> {
    match duration {
        PauseDuration::Hours { hours } => {
            let clamped = hours.min(MAX_PAUSE_HOURS);
            let secs = i64::from(clamped).checked_mul(3600).unwrap_or(i64::MAX);
            Some(
                now.checked_add(time::Duration::seconds(secs))
                    .unwrap_or(now),
            )
        }
        PauseDuration::Indefinite => None,
        PauseDuration::UntilTomorrow => {
            let tz = tz_spec.resolve();
            let local_today = tz.to_datetime(to_jiff_ts(now)).date();
            let tomorrow = local_today.tomorrow().unwrap_or(local_today);
            let mut earliest: Option<OffsetDateTime> = None;
            for sched in schedules {
                if let Some((hour, minute)) = schedule_matches_date(sched, tomorrow)
                    && let Some(slot) = resolve_local_slot(tomorrow, hour, minute, &tz)
                {
                    earliest = Some(match earliest {
                        Some(cur) if cur <= slot => cur,
                        _ => slot,
                    });
                }
            }
            Some(earliest.unwrap_or_else(|| resolve_local_midnight(tomorrow, &tz)))
        }
    }
}

/// Returns whether `pause` is currently active at `now`.
pub fn is_pause_active(pause: Option<&PauseState>, now: OffsetDateTime) -> bool {
    let Some(p) = pause else {
        return false;
    };
    match p.paused_until {
        None => true,
        Some(until) => now < until,
    }
}

/// Computes the next retry timestamp from the end of a failed transient attempt.
///
/// `attempt` is 1-based after failure: 1 -> +5m, 2 -> +15m, 3 -> +60m, >=4 -> `None` (wait next regular slot).
pub fn compute_backoff_until(
    attempt: u32,
    attempt_finished_at: OffsetDateTime,
) -> Option<OffsetDateTime> {
    let idx = attempt.checked_sub(1)? as usize;
    let delay_secs = *BACKOFF_DELAYS_SECS.get(idx)?;
    Some(attempt_finished_at + time::Duration::seconds(delay_secs))
}

/// `backoff_attempt` value meaning "all retries used, wait for the next regular slot strictly
/// after `last_failure_at`"; see [`evaluate_backup_schedule`].
const BACKOFF_ATTEMPT_WAIT_FOR_NEXT_SLOT: u32 = BACKOFF_RETRIES + 1;

/// Records a transient failure finished at `now` on a backup's backoff state (5/15/60 min).
pub fn record_backup_backoff_failure(
    rs: &mut BackupRuntimeState,
    now: OffsetDateTime,
    kind: Option<BackoffKind>,
) {
    rs.backoff_attempt = rs.backoff_attempt.saturating_add(1);
    rs.last_failure_at = Some(now);
    rs.backoff_until = compute_backoff_until(rs.backoff_attempt, now);
    rs.backoff_kind = kind;
}

/// Anchor for backup catch-up: the later of the last success and the initial registration
/// baseline, `now` when neither exists.
fn catchup_anchor(
    last_success_at: Option<OffsetDateTime>,
    baseline_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> OffsetDateTime {
    match (last_success_at, baseline_at) {
        (Some(a), Some(b)) => a.max(b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => now,
    }
}

/// The slot a backup is due for at `now` (the latest slot since its catch-up anchor), if any.
///
/// While the snapshot of the last success is missing from the destination (`missing`), the
/// backup counts from the newest snapshot that is still there and is due even without a slot
/// since then; a backup «manual only» still never starts on its own.
pub fn catchup_due_slot(
    schedule: &Schedule,
    last_success_at: Option<OffsetDateTime>,
    missing: Option<MissingLastSnapshot>,
    baseline_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
    tz_spec: &TimezoneSpec,
) -> Option<OffsetDateTime> {
    let counted_from = missing.map_or(last_success_at, |m| m.newest_existing_at);
    let anchor = catchup_anchor(counted_from, baseline_at, now);
    let slot = backup_slots_between(schedule, anchor, now, tz_spec)
        .last()
        .copied();
    match missing {
        // A snapshot dated in the future (clock skew) must not make the slot lie ahead of now.
        Some(_) if !matches!(schedule, Schedule::ManualOnly) => slot.or(Some(anchor.min(now))),
        _ => slot,
    }
}

/// Anchors from which due prune and check slots count: the later of the last run of each kind
/// and the time its schedule was last set, else the registration baseline, else `now`.
pub fn maintenance_anchors(
    state: &DestinationMaintenanceState,
    now: OffsetDateTime,
) -> (OffsetDateTime, OffsetDateTime) {
    let anchor = |last_run: Option<OffsetDateTime>, set_at: Option<OffsetDateTime>| {
        last_run.max(set_at).or(state.baseline_at).unwrap_or(now)
    };
    (
        anchor(state.last_prune_at, state.prune_schedule_set_at),
        anchor(state.last_check_at, state.check_schedule_set_at),
    )
}

/// A new or changed backup schedule counts from `now`: slots before the change are not caught
/// up and the overdue count starts again.
pub fn anchor_backup_schedule_at(rs: &mut BackupRuntimeState, now: OffsetDateTime) {
    rs.baseline_at = Some(now);
    rs.overdue_anchor_at = Some(now);
    rs.last_overdue_notified_at = None;
}

/// Each maintenance schedule (`prune`, `check`) that differs between `old` and `new` counts
/// from `now`; an unchanged one keeps its anchor.
pub fn anchor_changed_maintenance_schedules(
    state: &mut DestinationMaintenanceState,
    old: &MaintenanceSchedule,
    new: &MaintenanceSchedule,
    now: OffsetDateTime,
) {
    if old.prune != new.prune {
        state.prune_schedule_set_at = Some(now);
    }
    if old.check != new.check {
        state.check_schedule_set_at = Some(now);
    }
}

/// Forgets a backup's failures: no retry pending, the next regular slot starts normally.
pub fn clear_backup_backoff(rs: &mut BackupRuntimeState) {
    rs.backoff_attempt = 0;
    rs.backoff_until = None;
    rs.backoff_kind = None;
    rs.last_failure_at = None;
}

/// Marks the currently due slot of a backup as handled at `now` (e.g. the user cancelled the
/// run): no retry until the next regular slot strictly after `now`.
pub fn mark_backup_slot_handled(rs: &mut BackupRuntimeState, now: OffsetDateTime) {
    rs.backoff_attempt = BACKOFF_ATTEMPT_WAIT_FOR_NEXT_SLOT;
    rs.backoff_until = None;
    rs.backoff_kind = None;
    rs.last_failure_at = Some(now);
}

/// Records a failed maintenance attempt finished at `now` (backoff 5/15/60 min).
pub fn record_maintenance_backoff_failure(
    ds: &mut DestinationMaintenanceState,
    now: OffsetDateTime,
) {
    ds.maintenance_backoff_attempt = ds.maintenance_backoff_attempt.saturating_add(1);
    ds.last_maintenance_failure_at = Some(now);
    ds.maintenance_backoff_until = compute_backoff_until(ds.maintenance_backoff_attempt, now);
}

/// Forgets a destination's maintenance failures: no retry pending.
pub fn clear_maintenance_backoff(ds: &mut DestinationMaintenanceState) {
    ds.maintenance_backoff_attempt = 0;
    ds.maintenance_backoff_until = None;
    ds.last_maintenance_failure_at = None;
}

/// Marks the currently due maintenance work of a destination as handled at `now` (e.g. the user
/// cancelled the run): no retry until the next regular prune/check slot strictly after `now`.
pub fn mark_maintenance_slot_handled(ds: &mut DestinationMaintenanceState, now: OffsetDateTime) {
    ds.maintenance_backoff_attempt = BACKOFF_ATTEMPT_WAIT_FOR_NEXT_SLOT;
    ds.maintenance_backoff_until = None;
    ds.last_maintenance_failure_at = Some(now);
}

/// Live system condition snapshot from UPower / NetworkManager.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SystemEnvironment {
    pub on_battery: bool,
    pub battery_percent: Option<u8>,
    pub network_connected: bool,
    pub network_metered: bool,
    pub active_networks: Vec<String>,
}

impl SystemEnvironment {
    /// Default connected AC environment (used when UPower/NM are absent in headless tests).
    pub fn desktop_connected() -> Self {
        Self {
            on_battery: false,
            battery_percent: None,
            network_connected: true,
            network_metered: false,
            active_networks: Vec::new(),
        }
    }
}

/// Granular reason a backup cannot start right now, ordered strictly by the precedence in `docs/spec/ui/zustaende.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UnmetPrecondition {
    SourceUnavailable,
    DestinationUnreachable,
    OnBattery,
    NoNetwork,
    MeteredNetwork,
    AllowedNetworkMismatch { allowed: Vec<String> },
    Queued,
    Backoff,
}

impl From<&UnmetPrecondition> for PendingReasonCode {
    fn from(item: &UnmetPrecondition) -> Self {
        match item {
            UnmetPrecondition::SourceUnavailable => Self::SourceUnavailable,
            UnmetPrecondition::DestinationUnreachable => Self::DestinationUnreachable,
            UnmetPrecondition::OnBattery => Self::OnBattery,
            UnmetPrecondition::NoNetwork => Self::NoNetwork,
            UnmetPrecondition::MeteredNetwork => Self::Metered,
            UnmetPrecondition::AllowedNetworkMismatch { .. } => Self::WrongNetwork,
            UnmetPrecondition::Queued => Self::Queue,
            UnmetPrecondition::Backoff => Self::Backoff,
        }
    }
}

impl UnmetPrecondition {
    /// Maps into the coarse [`PendingReason`] persisted on [`crate::model::Run`].
    pub fn to_pending_reason(&self) -> PendingReason {
        match self {
            Self::SourceUnavailable => PendingReason::SourceUnavailable,
            Self::DestinationUnreachable => PendingReason::DestinationUnreachable,
            Self::OnBattery
            | Self::NoNetwork
            | Self::MeteredNetwork
            | Self::AllowedNetworkMismatch { .. } => PendingReason::ConditionNotMet,
            Self::Queued => PendingReason::Queued,
            Self::Backoff => PendingReason::Backoff,
        }
    }

    fn sort_rank(&self) -> u8 {
        match self {
            Self::SourceUnavailable => 0,
            Self::DestinationUnreachable => 1,
            Self::OnBattery => 2,
            Self::NoNetwork => 3,
            Self::MeteredNetwork => 4,
            Self::AllowedNetworkMismatch { .. } => 5,
            Self::Queued => 6,
            Self::Backoff => 7,
        }
    }
}

/// Evaluates [`RunConditions`] against [`SystemEnvironment`] in priority order.
pub fn evaluate_run_conditions(
    conditions: &RunConditions,
    env: &SystemEnvironment,
) -> Vec<UnmetPrecondition> {
    let mut unmet = Vec::new();
    if conditions.require_ac_power && env.on_battery {
        unmet.push(UnmetPrecondition::OnBattery);
    }
    if conditions.require_network && !env.network_connected {
        unmet.push(UnmetPrecondition::NoNetwork);
    }
    if conditions.skip_on_metered_network && env.network_metered {
        unmet.push(UnmetPrecondition::MeteredNetwork);
    }
    if !conditions.allowed_networks.is_empty() {
        let matches_any = conditions.allowed_networks.iter().any(|allowed| {
            env.active_networks
                .iter()
                .any(|active| active.eq_ignore_ascii_case(allowed))
        });
        if !matches_any {
            unmet.push(UnmetPrecondition::AllowedNetworkMismatch {
                allowed: conditions.allowed_networks.clone(),
            });
        }
    }
    unmet
}

/// Combines source/destination availability, run conditions, queue, and backoff into the
/// ordered `(primary, all_reasons)` precedence list (see `docs/spec/ui/zustaende.md`).
pub fn collect_pending_preconditions(
    source_available: bool,
    destination_reachable: bool,
    conditions: &RunConditions,
    env: &SystemEnvironment,
    destination_busy: bool,
    in_backoff: bool,
) -> Vec<UnmetPrecondition> {
    let mut items = Vec::new();
    if !source_available {
        items.push(UnmetPrecondition::SourceUnavailable);
    }
    if !destination_reachable {
        items.push(UnmetPrecondition::DestinationUnreachable);
    }
    items.extend(evaluate_run_conditions(conditions, env));
    if destination_busy {
        items.push(UnmetPrecondition::Queued);
    }
    if in_backoff {
        items.push(UnmetPrecondition::Backoff);
    }
    items.sort_by_key(UnmetPrecondition::sort_rank);
    items
}

/// Evaluates whether destination maintenance (AC power and an unmetered connection) may run.
fn maintenance_conditions_met(env: &SystemEnvironment) -> bool {
    !env.on_battery && !env.network_metered
}

/// Inputs for evaluating a single backup's schedule state at `now`.
#[derive(Debug, Clone)]
pub struct BackupScheduleEvalInput<'a> {
    pub backup: &'a Backup,
    pub runtime_state: &'a BackupRuntimeState,
    pub last_success_at: Option<OffsetDateTime>,
    /// Optional time after which overdue counting restarted (e.g. end of last pause).
    pub overdue_anchor_at: Option<OffsetDateTime>,
    pub global_pause: Option<&'a PauseState>,
    pub global_overdue_threshold: u32,
    pub source_available: bool,
    pub destination_reachable: bool,
    pub destination_busy: bool,
    pub has_permanent_error: bool,
    /// The snapshot of the last success is missing from the destination: the backup is due.
    pub missing_last_snapshot: Option<MissingLastSnapshot>,
}

/// Result of evaluating a backup's schedule at `now`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupScheduleEvaluation {
    pub backup_id: BackupId,
    pub is_paused: bool,
    pub paused_since: Option<OffsetDateTime>,
    pub paused_until: Option<OffsetDateTime>,
    /// Latest scheduled slot `<= now` since last success/baseline (if any -> backup is due/catch-up).
    pub due_slot: Option<OffsetDateTime>,
    pub next_scheduled_at: Option<OffsetDateTime>,
    pub missed_slots_for_overdue: usize,
    pub is_overdue: bool,
    pub in_backoff: bool,
    pub backoff_exhausted_until_next_slot: bool,
    pub unmet_preconditions: Vec<UnmetPrecondition>,
    pub should_start_now: bool,
}

/// Evaluates due state, overdue status, pause status, backoff, and unmet preconditions for a backup.
pub fn evaluate_backup_schedule(
    input: &BackupScheduleEvalInput<'_>,
    env: &SystemEnvironment,
    now: OffsetDateTime,
    tz_spec: &TimezoneSpec,
) -> BackupScheduleEvaluation {
    let backup = input.backup;
    let rs = input.runtime_state;

    let backup_paused = is_pause_active(rs.pause.as_ref(), now);
    let global_paused = is_pause_active(input.global_pause, now);
    let is_paused = backup_paused || global_paused;

    let (paused_since, paused_until) = match (backup_paused, global_paused) {
        (true, _) => (
            rs.pause.as_ref().map(|p| p.paused_since),
            rs.pause.as_ref().and_then(|p| p.paused_until),
        ),
        (false, true) => (
            input.global_pause.map(|p| p.paused_since),
            input.global_pause.and_then(|p| p.paused_until),
        ),
        (false, false) => (None, None),
    };

    let next_scheduled_at = next_backup_slots(&backup.schedule, now, 1, tz_spec)
        .into_iter()
        .next();

    let catchup_anchor = catchup_anchor(input.last_success_at, rs.baseline_at, now);

    let due_slot = catchup_due_slot(
        &backup.schedule,
        input.last_success_at,
        input.missing_last_snapshot,
        rs.baseline_at,
        now,
        tz_spec,
    );

    // Overdue anchor resets after an expired or resumed pause and after success.
    let mut overdue_anchor = catchup_anchor;
    if let Some(oa) = rs.overdue_anchor_at {
        overdue_anchor = overdue_anchor.max(oa);
    }
    if let Some(oa) = input.overdue_anchor_at {
        overdue_anchor = overdue_anchor.max(oa);
    }
    if let Some(ref p) = rs.pause
        && let Some(until) = p.paused_until
        && now >= until
    {
        overdue_anchor = overdue_anchor.max(until);
    }
    if let Some(gp) = input.global_pause
        && let Some(until) = gp.paused_until
        && now >= until
    {
        overdue_anchor = overdue_anchor.max(until);
    }

    let missed_slots_for_overdue = if is_paused || matches!(backup.schedule, Schedule::ManualOnly) {
        0
    } else {
        backup_slots_between(&backup.schedule, overdue_anchor, now, tz_spec).len()
    };

    let threshold = backup.effective_overdue_threshold(input.global_overdue_threshold) as usize;
    let is_overdue = !is_paused
        && !matches!(backup.schedule, Schedule::ManualOnly)
        && missed_slots_for_overdue >= threshold;

    // Backoff check: after 3 exhausted retries (`backoff_attempt >= 4`), wait until a newer
    // regular slot strictly after `last_failure_at`.
    let mut in_backoff = false;
    let mut backoff_exhausted = false;
    let newer_slot_arrived = match (due_slot, rs.last_failure_at) {
        (Some(slot), Some(failed_at)) => slot > failed_at,
        _ => false,
    };
    if !newer_slot_arrived {
        if let Some(backoff_until) = rs.backoff_until {
            if now < backoff_until {
                in_backoff = true;
            }
        } else if rs.backoff_attempt >= BACKOFF_ATTEMPT_WAIT_FOR_NEXT_SLOT && due_slot.is_some() {
            backoff_exhausted = true;
        }
    }

    let unmet = if due_slot.is_some() && !is_paused && !input.has_permanent_error {
        collect_pending_preconditions(
            input.source_available,
            input.destination_reachable,
            &backup.run_conditions,
            env,
            input.destination_busy,
            in_backoff,
        )
    } else {
        Vec::new()
    };

    let should_start_now = due_slot.is_some()
        && !is_paused
        && !input.has_permanent_error
        && !backoff_exhausted
        && unmet.is_empty();

    BackupScheduleEvaluation {
        backup_id: backup.id.clone(),
        is_paused,
        paused_since,
        paused_until,
        due_slot,
        next_scheduled_at,
        missed_slots_for_overdue,
        is_overdue,
        in_backoff,
        backoff_exhausted_until_next_slot: backoff_exhausted,
        unmet_preconditions: unmet,
        should_start_now,
    }
}

/// Maintenance need for a single destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DestinationMaintenanceNeed {
    pub destination_id: DestinationId,
    pub has_pending_forget: bool,
    pub prune_due: bool,
    pub check_due: bool,
    pub next_prune_at: Option<OffsetDateTime>,
    pub next_check_at: Option<OffsetDateTime>,
    pub in_backoff: bool,
    pub due_now: bool,
}

/// Inputs for evaluating maintenance on a single destination.
#[derive(Debug, Clone)]
pub struct DestinationMaintenanceEvalInput<'a> {
    pub destination: &'a Destination,
    pub state: &'a DestinationMaintenanceState,
    pub has_pending_forget: bool,
    pub global_pause: Option<&'a PauseState>,
    pub destination_busy: bool,
    pub destination_reachable: bool,
}

/// Evaluates whether maintenance (`pending_forget` -> `prune` -> `check`) is due on `destination`.
pub fn evaluate_destination_maintenance(
    input: &DestinationMaintenanceEvalInput<'_>,
    env: &SystemEnvironment,
    now: OffsetDateTime,
    tz_spec: &TimezoneSpec,
) -> DestinationMaintenanceNeed {
    let destination = input.destination;
    let state = input.state;
    let paused = is_pause_active(input.global_pause, now);
    let (prune_anchor, check_anchor) = maintenance_anchors(state, now);

    let prune_slots =
        maintenance_slots_between(&destination.maintenance.prune, prune_anchor, now, tz_spec);
    let check_slots =
        maintenance_slots_between(&destination.maintenance.check, check_anchor, now, tz_spec);
    let prune_due = !prune_slots.is_empty();
    let check_due = !check_slots.is_empty();

    let next_prune_at = next_maintenance_slot(&destination.maintenance.prune, now, tz_spec);
    let next_check_at = next_maintenance_slot(&destination.maintenance.check, now, tz_spec);

    // An open `forget` alone does not start maintenance: it is caught up by the backup's next
    // run or by the next scheduled (or manual) maintenance run, which works it off first
    // (catch-up at the next backup or maintenance run).
    let any_work = prune_due || check_due;

    let latest_due_slot = prune_slots
        .last()
        .copied()
        .into_iter()
        .chain(check_slots.last().copied())
        .max();
    let newer_slot_arrived = match (latest_due_slot, state.last_maintenance_failure_at) {
        (Some(slot), Some(failed_at)) => slot > failed_at,
        _ => false,
    };

    let mut in_backoff = false;
    let mut backoff_exhausted = false;
    if any_work && !newer_slot_arrived {
        if let Some(backoff_until) = state.maintenance_backoff_until {
            if now < backoff_until {
                in_backoff = true;
            }
        } else if state.maintenance_backoff_attempt >= BACKOFF_ATTEMPT_WAIT_FOR_NEXT_SLOT {
            backoff_exhausted = true;
        }
    }

    let due_now = any_work
        && !paused
        && !input.destination_busy
        && input.destination_reachable
        && !in_backoff
        && !backoff_exhausted
        && maintenance_conditions_met(env);

    DestinationMaintenanceNeed {
        destination_id: destination.id.clone(),
        has_pending_forget: input.has_pending_forget,
        prune_due,
        check_due,
        next_prune_at,
        next_check_at,
        in_backoff,
        due_now,
    }
}

/// Planned action per destination for a scheduler tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DestinationTickAction {
    StartBackup {
        backup_id: BackupId,
        destination_id: DestinationId,
    },
    StartMaintenance {
        destination_id: DestinationId,
        run_prune: bool,
        run_check: bool,
    },
}

/// Selects at most one startable action per idle destination:
/// - Backups with earliest due slot run before maintenance.
/// - Remaining due backups on a busy destination report `Queued`.
pub fn plan_destination_actions(
    evaluations: &[BackupScheduleEvaluation],
    maintenance_needs: &[DestinationMaintenanceNeed],
    busy_destinations: &HashSet<DestinationId>,
    backup_dest_map: &HashMap<BackupId, DestinationId>,
) -> Vec<DestinationTickAction> {
    let mut actions = Vec::new();
    let mut claimed_destinations = busy_destinations.clone();

    // Sort candidate backups deterministically: earliest due_slot first, then backup_id.
    let mut candidates: Vec<&BackupScheduleEvaluation> =
        evaluations.iter().filter(|e| e.should_start_now).collect();
    candidates.sort_by(|a, b| {
        a.due_slot
            .cmp(&b.due_slot)
            .then_with(|| a.backup_id.cmp(&b.backup_id))
    });

    for eval in candidates {
        let Some(dest_id) = backup_dest_map.get(&eval.backup_id) else {
            continue;
        };
        if claimed_destinations.contains(dest_id) {
            continue;
        }
        claimed_destinations.insert(dest_id.clone());
        actions.push(DestinationTickAction::StartBackup {
            backup_id: eval.backup_id.clone(),
            destination_id: dest_id.clone(),
        });
    }

    for maint in maintenance_needs {
        if !maint.due_now || claimed_destinations.contains(&maint.destination_id) {
            continue;
        }
        claimed_destinations.insert(maint.destination_id.clone());
        actions.push(DestinationTickAction::StartMaintenance {
            destination_id: maint.destination_id.clone(),
            run_prune: maint.prune_due,
            run_check: maint.check_due,
        });
    }

    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_time_of_day_resolves_to_no_slot() {
        let date = Date::new(2026, 12, 1).expect("valid date");
        let tz = TimeZone::UTC;
        assert!(resolve_local_slot(date, 23, 59, &tz).is_some());
        assert_eq!(resolve_local_slot(date, 24, 0, &tz), None);
        assert_eq!(resolve_local_slot(date, 12, 60, &tz), None);
        assert_eq!(resolve_local_slot(date, 200, 0, &tz), None);
    }

    #[test]
    fn ac_m7_211_1_every_n_hours_validation_slots_and_dst() {
        use crate::retention::EVERY_N_HOURS_RANGE;

        // (a) validate() rejects 0 and >= 24, accepts 1..=23.
        assert!(
            Schedule::EveryNHours { interval_hours: 0 }
                .validate()
                .is_err(),
            "(a) 0 refused"
        );
        assert!(
            Schedule::EveryNHours { interval_hours: 24 }
                .validate()
                .is_err(),
            "(a) 24 refused"
        );
        assert!(
            Schedule::EveryNHours { interval_hours: 1 }
                .validate()
                .is_ok(),
            "(a) 1 allowed"
        );
        assert!(
            Schedule::EveryNHours { interval_hours: 23 }
                .validate()
                .is_ok(),
            "(a) 23 allowed"
        );
        assert_eq!(
            (*EVERY_N_HOURS_RANGE.start(), *EVERY_N_HOURS_RANGE.end()),
            (1, 23),
            "(a) range"
        );

        // (b) backup_slots_between & next_backup_slots emit slots every interval_hours hours.
        let tz = TimezoneSpec::Named("Europe/Zurich".to_string());
        let sched_4h = Schedule::EveryNHours { interval_hours: 4 };
        let start = OffsetDateTime::from_unix_timestamp(1_796_083_200).expect("valid"); // 2026-12-01 00:00:00Z
        let end = start + time::Duration::hours(12);
        let slots = backup_slots_between(&sched_4h, start, end, &tz);
        assert_eq!(
            slots,
            vec![
                start + time::Duration::hours(4),
                start + time::Duration::hours(8),
                start + time::Duration::hours(12),
            ],
            "(b) 4h slots"
        );
        let next = next_backup_slots(&sched_4h, start, 3, &tz);
        assert_eq!(next, slots, "(b) next_backup_slots matches");

        // (c) DST spring-forward (Europe/Zurich 2027-03-28 02:00 -> 03:00) and fall-back (2026-10-25 03:00 -> 02:00).
        let sched_1h = Schedule::EveryNHours { interval_hours: 1 };
        // Spring forward: 2027-03-28 00:30+01:00 (2027-03-27 23:30Z) to 04:30+02:00 (2027-03-28 02:30Z) -> 3 real hours -> 3 slots: 00Z, 01Z, 02Z
        let spring_from = time::macros::datetime!(2027-03-27 23:30:00 UTC);
        let spring_to = time::macros::datetime!(2027-03-28 02:30:00 UTC);
        let spring_slots = backup_slots_between(&sched_1h, spring_from, spring_to, &tz);
        assert_eq!(
            spring_slots.len(),
            3,
            "(c) spring-forward has 3 hourly slots without skip"
        );
        for pair in spring_slots.windows(2) {
            assert_eq!(
                pair[1] - pair[0],
                time::Duration::hours(1),
                "(c) spring-forward spacing"
            );
        }

        // Fall back: 2026-10-24 23:30Z (01:30+02) to 2026-10-25 02:30Z (03:30+01) -> 3 real hours -> 3 slots: 00Z, 01Z, 02Z
        let fall_from = time::macros::datetime!(2026-10-24 23:30:00 UTC);
        let fall_to = time::macros::datetime!(2026-10-25 02:30:00 UTC);
        let fall_slots = backup_slots_between(&sched_1h, fall_from, fall_to, &tz);
        assert_eq!(
            fall_slots.len(),
            3,
            "(c) fall-back has 3 hourly slots without duplicate or skip"
        );
        for pair in fall_slots.windows(2) {
            assert_eq!(
                pair[1] - pair[0],
                time::Duration::hours(1),
                "(c) fall-back spacing"
            );
        }
    }

    #[test]
    fn ac_m7_211_2_every_n_hours_catchup_overdue_and_anchor() {
        let tz = TimezoneSpec::Named("Europe/Zurich".to_string());
        let sched_1h = Schedule::EveryNHours { interval_hours: 1 };
        let last_ok = time::macros::datetime!(2026-12-01 10:00:00 UTC);
        let now_5h = time::macros::datetime!(2026-12-01 15:05:00 UTC);

        // (a) Missed 5 slots -> at most ONE catch-up slot (the latest: 15:00Z).
        let due = catchup_due_slot(&sched_1h, Some(last_ok), None, None, now_5h, &tz);
        assert_eq!(
            due,
            Some(time::macros::datetime!(2026-12-01 15:00:00 UTC)),
            "(a) single latest catch-up slot"
        );

        // (b) Overdue threshold scales with interval_hours (4h * 2 = 8h).
        let mut backup = Backup::new(
            "hourly",
            crate::model::Source::folder("/tmp/src"),
            DestinationId::generate().expect("id"),
        )
        .expect("backup");
        backup.schedule = Schedule::EveryNHours { interval_hours: 4 };
        backup.overdue_threshold = Some(2);
        let rs = BackupRuntimeState::default();
        let env = SystemEnvironment::desktop_connected();
        let t0 = time::macros::datetime!(2026-12-01 00:00:00 UTC);
        // After 1 missed slot (04:00Z, checked at 04:05Z): not overdue yet.
        let eval_1 = evaluate_backup_schedule(
            &BackupScheduleEvalInput {
                backup: &backup,
                runtime_state: &rs,
                last_success_at: Some(t0),
                overdue_anchor_at: None,
                global_pause: None,
                global_overdue_threshold: 2,
                source_available: true,
                destination_reachable: true,
                destination_busy: false,
                has_permanent_error: false,
                missing_last_snapshot: None,
            },
            &env,
            t0 + time::Duration::hours(4) + time::Duration::minutes(5),
            &tz,
        );
        assert_eq!(eval_1.missed_slots_for_overdue, 1, "(b) 1 missed 4h slot");
        assert!(!eval_1.is_overdue, "(b) not overdue after 1 missed slot");

        // After 2 missed slots (08:00Z, checked at 08:05Z): overdue.
        let eval_2 = evaluate_backup_schedule(
            &BackupScheduleEvalInput {
                backup: &backup,
                runtime_state: &rs,
                last_success_at: Some(t0),
                overdue_anchor_at: None,
                global_pause: None,
                global_overdue_threshold: 2,
                source_available: true,
                destination_reachable: true,
                destination_busy: false,
                has_permanent_error: false,
                missing_last_snapshot: None,
            },
            &env,
            t0 + time::Duration::hours(8) + time::Duration::minutes(5),
            &tz,
        );
        assert_eq!(eval_2.missed_slots_for_overdue, 2, "(b) 2 missed 4h slots");
        assert!(eval_2.is_overdue, "(b) overdue after 2 missed 4h slots");

        // (c) Changing schedule anchors at now so past slots are not caught up.
        let mut rs_anchored = BackupRuntimeState::default();
        let changed_at = time::macros::datetime!(2026-12-01 15:30:00 UTC);
        anchor_backup_schedule_at(&mut rs_anchored, changed_at);
        let due_after_change = catchup_due_slot(
            &sched_1h,
            Some(last_ok),
            None,
            rs_anchored.baseline_at,
            changed_at,
            &tz,
        );
        assert_eq!(
            due_after_change, None,
            "(c) no immediate catch-up after schedule change"
        );
    }
}
