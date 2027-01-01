// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use jiff::civil::Date;

const TODAY: &str = "2026-11-28";

fn date(raw: &str) -> Date {
    raw.parse().expect("valid date")
}

fn time_of_day(hour: u8, minute: u8) -> TimeOfDay {
    TimeOfDay::new(hour, minute).expect("valid time")
}

fn every(interval_days: u32, start_date: &str) -> Schedule {
    Schedule::EveryNDays {
        interval_days,
        start_date: date(start_date),
        time: time_of_day(8, 30),
    }
}

/// AC-M6-34-2 (a) and (c): loading a saved schedule sets the fields of its kind as the QML did
/// (`loadFromSaved`): a weekly schedule becomes one weekday, no weekday becomes Monday, a manual
/// schedule resets the time to 12:00, an empty start date becomes today, and the other fields
/// keep their value.
#[test]
fn ac_m6_34_2_schedule_form_loads_like_former_qml() {
    let weekly = ScheduleForm::default().load(
        &Schedule::Weekly {
            weekday: Weekday::Wednesday,
            time: time_of_day(7, 5),
        },
        0,
        TODAY,
        2,
    );
    assert_eq!(
        weekly.kind,
        ScheduleFormKind::SpecificWeekdays,
        "(c) weekly"
    );
    assert_eq!(weekly.weekdays, vec![Weekday::Wednesday], "(c) its weekday");
    assert_eq!((weekly.hour, weekly.minute), (7, 5), "(c) its time");
    let legacy_weekly: Schedule =
        serde_json::from_str(r#"{"kind":"weekly","weekday":3,"hour":7,"minute":5}"#)
            .expect("legacy ISO weekday 3");
    assert_eq!(
        legacy_weekly,
        Schedule::Weekly {
            weekday: Weekday::Wednesday,
            time: time_of_day(7, 5),
        },
        "(c) legacy ISO weekday deserializes"
    );
    assert!(
        serde_json::from_str::<Schedule>(r#"{"kind":"weekly","weekday":0,"hour":7,"minute":5}"#)
            .is_err(),
        "(c) invalid weekday 0 rejected on deserialize"
    );

    let no_days = ScheduleForm::default().load(
        &Schedule::SpecificWeekdays {
            weekdays: vec![],
            time: time_of_day(9, 0),
        },
        0,
        TODAY,
        2,
    );
    assert_eq!(no_days.weekdays, vec![Weekday::Monday], "(c) no weekday");

    let empty_start = ScheduleForm::default().load(&Schedule::ManualOnly, 0, TODAY, 2);
    assert_eq!(
        empty_start.start_date, TODAY,
        "(c) empty start date → today"
    );

    let every_n = ScheduleForm::default().load(&every(10, TODAY), 0, TODAY, 2);
    assert_eq!(
        every_n.kind,
        ScheduleFormKind::EveryNDays,
        "(c) every n days"
    );
    assert_eq!(every_n.interval_days, 10, "(c) interval");
    assert_eq!(every_n.start_date, TODAY, "(c) start date");

    let mut edited = ScheduleForm::default().load(&every(10, "2026-01-02"), 0, TODAY, 2);
    edited.hour = 22;
    let manual = edited.load(&Schedule::ManualOnly, 0, TODAY, 2);
    assert_eq!(manual.kind, ScheduleFormKind::ManualOnly, "(c) manual");
    assert_eq!(
        (manual.hour, manual.minute),
        (12, 0),
        "(c) manual resets the time"
    );
    assert_eq!(manual.interval_days, 10, "(c) hidden interval kept");
    assert_eq!(
        manual.start_date, "2026-01-02",
        "(c) hidden start date kept"
    );

    let own = ScheduleForm::default().load(&Schedule::ManualOnly, 5, TODAY, 2);
    assert!(!own.use_global_overdue, "(c) own threshold");
    assert_eq!(own.custom_overdue_threshold, 5, "(c) its value");
    let global = ScheduleForm::default().load(&Schedule::ManualOnly, 0, TODAY, 0);
    assert!(global.use_global_overdue, "(c) global threshold");
    assert_eq!(global.custom_overdue_threshold, 1, "(c) offers at least 1");
}

/// AC-M6-34-2 (a) and (c): the fields give the schedule the QML built (`currentScheduleObj`).
#[test]
fn ac_m6_34_2_schedule_form_writes_like_former_qml() {
    let mut form = ScheduleForm::default();
    assert_eq!(
        form.to_draft(),
        ScheduleDraft::Daily {
            hour: 12,
            minute: 0
        },
        "(c) daily draft"
    );
    assert_eq!(
        form.to_draft().validate_into_schedule(),
        Ok(Schedule::Daily {
            time: TimeOfDay::NOON,
        }),
        "(c) daily validated"
    );
    form.kind = ScheduleFormKind::EveryNDays;
    form.start_date = " 2026-03-04 ".to_string();
    assert_eq!(
        serde_json::to_value(form.to_draft()).expect("json"),
        serde_json::json!({
            "kind": "every_n_days",
            "interval_days": DEFAULT_EVERY_N_DAYS,
            "start_date": "2026-03-04",
            "hour": 12,
            "minute": 0
        }),
        "(c) every n days, start date trimmed"
    );
    form.kind = ScheduleFormKind::SpecificWeekdays;
    form.weekdays = vec![Weekday::Friday, Weekday::Monday];
    assert_eq!(
        serde_json::to_value(form.to_draft()).expect("json"),
        serde_json::json!({
            "kind": "specific_weekdays",
            "weekdays": ["friday", "monday"],
            "hour": 12,
            "minute": 0
        }),
        "(c) weekdays in the order picked"
    );
    form.kind = ScheduleFormKind::ManualOnly;
    assert_eq!(form.to_draft(), ScheduleDraft::ManualOnly, "(c) manual");
    form.use_global_overdue = false;
    form.custom_overdue_threshold = 4;
    assert_eq!(form.overdue_threshold(), 4, "(c) own threshold");
    form.use_global_overdue = true;
    assert_eq!(form.overdue_threshold(), 0, "(c) global threshold");
}

/// AC-M6-34-2 (a) and (c): the editor counts as changed where the QML's normalised schedules
/// differed: a weekly schedule equals its one weekday, the order of weekdays does not count,
/// nor does a missing start date that is today; a changed threshold counts.
#[test]
fn ac_m6_34_2_schedule_form_state_detects_changes() {
    let weekly = Schedule::Weekly {
        weekday: Weekday::Friday,
        time: time_of_day(6, 0),
    };
    let form = ScheduleForm::default().load(&weekly, 0, TODAY, 2);
    assert!(
        !form.state(&weekly, 0, TODAY).dirty,
        "(c) weekly = one weekday"
    );
    assert!(form.state(&weekly, 3, TODAY).dirty, "(c) threshold changed");

    let days = Schedule::SpecificWeekdays {
        weekdays: vec![Weekday::Sunday, Weekday::Monday],
        time: time_of_day(6, 0),
    };
    let mut form = ScheduleForm::default().load(&days, 0, TODAY, 2);
    form.weekdays = vec![Weekday::Monday, Weekday::Sunday];
    assert!(!form.state(&days, 0, TODAY).dirty, "(c) order of weekdays");
    form.weekdays.push(Weekday::Tuesday);
    assert!(form.state(&days, 0, TODAY).dirty, "(c) a weekday more");

    let saved = every(4, TODAY);
    let mut form = ScheduleForm::default().load(&saved, 0, TODAY, 2);
    form.start_date.clear();
    assert!(
        !form.state(&saved, 0, TODAY).dirty,
        "(c) empty draft start date = today"
    );
    form.start_date = "2026-01-01".to_string();
    assert!(
        form.state(&saved, 0, TODAY).dirty,
        "(c) different start date is dirty"
    );
    form.start_date = TODAY.to_string();
    form.interval_days = 5;
    let state = form.state(&saved, 0, TODAY);
    assert!(state.dirty, "(c) interval changed");
    assert_eq!(
        state.schedule,
        ScheduleDraft::EveryNDays {
            interval_days: 5,
            start_date: TODAY.to_string(),
            hour: 8,
            minute: 30
        },
        "(a) the schedule of the fields"
    );
}

/// AC-M6-34-2 (a): the date picker opens on the start date, or on today when it is no date.
#[test]
fn ac_m6_34_2_schedule_form_picker_date() {
    let mut form = ScheduleForm {
        start_date: "2027-02-03".to_string(),
        ..ScheduleForm::default()
    };
    assert_eq!(
        form.state(&Schedule::ManualOnly, 0, TODAY).picker_date,
        PickerDate {
            year: 2027,
            month: 2,
            day: 3
        },
        "(a) start date"
    );
    form.start_date = "soon".to_string();
    assert_eq!(
        form.state(&Schedule::ManualOnly, 0, TODAY).picker_date,
        PickerDate {
            year: 2026,
            month: 11,
            day: 28
        },
        "(a) today"
    );
}

/// AC-M6-34-3 (a): the editor starts «every n days» with core's default 3, which lies in the
/// range `Schedule::validate` allows, and the page's field goes up to that range's end.
#[test]
fn ac_m6_34_3_every_n_days_values_match() {
    let form = ScheduleForm::default();
    assert_eq!(form.interval_days, 3, "(a) core's default interval");
    assert!(
        EVERY_N_DAYS_RANGE.contains(&DEFAULT_EVERY_N_DAYS),
        "(a) the default is allowed"
    );
    let every = |interval_days| Schedule::EveryNDays {
        interval_days,
        start_date: date(TODAY),
        time: TimeOfDay::NOON,
    };
    for n in [0, 1, 366, u32::MAX] {
        assert!(every(n).validate().is_err(), "(a) {n} days are refused");
    }
    for n in [2, DEFAULT_EVERY_N_DAYS, 365] {
        assert!(every(n).validate().is_ok(), "(a) {n} days are allowed");
    }
    assert_eq!(
        (*EVERY_N_DAYS_RANGE.start(), *EVERY_N_DAYS_RANGE.end()),
        (2, 365),
        "(a) the range"
    );
    assert_eq!(
        form.state(&Schedule::ManualOnly, 0, TODAY)
            .interval_days_max,
        365,
        "(a) the page's field ends where the range ends"
    );
}

#[test]
fn ac_m7_211_3_every_n_hours_form_roundtrip_and_default() {
    use crate::schedule::EVERY_N_HOURS_RANGE;

    let form = ScheduleForm::default();
    assert_eq!(form.interval_hours, 1, "default interval_hours is 1");
    assert!(EVERY_N_HOURS_RANGE.contains(&form.interval_hours));
    assert_eq!(
        form.state(&Schedule::ManualOnly, 0, TODAY)
            .interval_hours_max,
        23
    );

    let loaded =
        ScheduleForm::default().load(&Schedule::EveryNHours { interval_hours: 6 }, 0, TODAY, 2);
    assert_eq!(loaded.kind, ScheduleFormKind::EveryNHours);
    assert_eq!(loaded.interval_hours, 6);
    assert!(
        !loaded
            .state(&Schedule::EveryNHours { interval_hours: 6 }, 0, TODAY)
            .dirty
    );
    assert_eq!(
        loaded
            .state(
                &Schedule::Daily {
                    time: TimeOfDay::NOON,
                },
                0,
                TODAY
            )
            .schedule,
        ScheduleDraft::EveryNHours { interval_hours: 6 }
    );
}

#[test]
fn issue_692_schedule_form_toggle_weekday_and_frequency_index() {
    use super::{schedule_frequency_index, toggle_weekday_in_json};

    let added = toggle_weekday_in_json(r#"["monday"]"#, "wednesday");
    assert_eq!(added, r#"["monday","wednesday"]"#);
    let removed = toggle_weekday_in_json(&added, "monday");
    assert_eq!(removed, r#"["wednesday"]"#);

    assert_eq!(schedule_frequency_index("daily"), 0);
    assert_eq!(schedule_frequency_index("specific_weekdays"), 1);
    assert_eq!(schedule_frequency_index("every_n_days"), 2);
    assert_eq!(schedule_frequency_index("every_n_hours"), 3);
    assert_eq!(schedule_frequency_index("manual_only"), 4);
    assert_eq!(schedule_frequency_index("unknown"), 0);
}

#[test]
fn ac_m19_876_2_run_conditions_form_defaults_and_dirty() {
    use super::RunConditionsForm;
    use crate::schedule::RunConditions;

    // Defaults come from core (RunConditions::default).
    let parsed_empty: RunConditions = serde_json::from_str("{}").expect("empty json");
    let form = RunConditionsForm::from_conditions(&parsed_empty);
    assert!(form.require_ac_power, "default require_ac_power is true");
    assert!(form.require_network, "default require_network is true");
    assert!(
        !form.skip_on_metered_network,
        "default skip_on_metered_network is false"
    );
    assert!(
        form.allowed_networks.is_empty(),
        "default allowed_networks is empty"
    );

    // Unchanged form is not dirty on network or local destination.
    let net_state = form.state(&parsed_empty, true);
    assert!(!net_state.dirty, "unchanged network form is not dirty");
    assert!(net_state.conditions.require_network);

    let local_state = form.state(&parsed_empty, false);
    assert!(
        !local_state.dirty,
        "local destination normalizes saved network fields so it is not dirty"
    );
    assert!(!local_state.conditions.require_network);
    assert!(!local_state.conditions.skip_on_metered_network);
    assert!(local_state.conditions.allowed_networks.is_empty());

    // Changing AC power makes it dirty on both.
    let mut changed = form;
    changed.require_ac_power = false;
    assert!(changed.state(&parsed_empty, true).dirty);
    assert!(changed.state(&parsed_empty, false).dirty);

    // Changing network fields on a local destination is ignored / not dirty.
    let mut net_only = RunConditionsForm::from_conditions(&parsed_empty);
    net_only.skip_on_metered_network = true;
    net_only.allowed_networks.push("HomeWiFi".to_string());
    assert!(net_only.state(&parsed_empty, true).dirty);
    assert!(!net_only.state(&parsed_empty, false).dirty);
}
