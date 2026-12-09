// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of `summary_texts` (kept in their own file, NFR-12 file size).

use super::*;
use crate::backup::retention_texts;
use crate::time_texts::{format_datetime_display, format_day_group, format_time_short};
use kestic_core::model::TimeOfDay;
use time::macros::datetime;

#[test]
fn utc_and_offset_same_instant_format_identically_in_local_time() {
    let ts_utc = datetime!(2026-11-16 23:30:00 UTC);
    let ts_plus1 = datetime!(2026-11-17 00:30:00 +01:00);
    let ts_minus5 = datetime!(2026-11-16 18:30:00 -05:00);
    assert_eq!(ts_utc.unix_timestamp(), ts_plus1.unix_timestamp());
    assert_eq!(ts_utc.unix_timestamp(), ts_minus5.unix_timestamp());

    let disp_utc = format_datetime_display(ts_utc);
    let disp_plus1 = format_datetime_display(ts_plus1);
    let disp_minus5 = format_datetime_display(ts_minus5);
    assert_eq!(disp_utc, disp_plus1);
    assert_eq!(disp_utc, disp_minus5);
    let time_of_day = &disp_plus1[disp_plus1.len() - 5..];
    assert_eq!(format_time_short(ts_utc), time_of_day);
    assert_eq!(format_time_short(ts_plus1), time_of_day);
    assert_eq!(format_time_short(ts_minus5), time_of_day);
    assert_eq!(
        format_day_group(ts_utc, datetime!(2026-11-17 12:00:00 UTC)),
        format_day_group(ts_plus1, datetime!(2026-11-17 12:00:00 UTC))
    );
}

/// Count texts use the singular for one: (a) one excluded folder, (b) one expert rule, and (c)
/// two of each stay plural.
#[test]
fn finding2_exclude_summary_uses_singular_for_one() {
    let rules = |folders: &[&str], lines: &[&str]| ExcludeRules {
        folders: folders.iter().map(ToString::to_string).collect(),
        lines: lines.iter().map(ToString::to_string).collect(),
        ..ExcludeRules::default()
    };
    assert_eq!(
        format_exclude_summary(&rules(&["$HOME/a"], &[])),
        "1 folder",
        "(a)"
    );
    assert_eq!(
        format_exclude_summary(&rules(&[], &["**/*.tmp"])),
        "1 expert rule",
        "(b)"
    );
    assert_eq!(
        format_exclude_summary(&rules(&["$HOME/a", "$HOME/b"], &["**/*.tmp", "**/*.bak"])),
        "2 folders · 2 expert rules",
        "(c)"
    );
}

/// Relative times use the singular for one: (a) minute, (b) hour, (c) day; (d) more
/// than one stays plural.
#[test]
fn finding2_relative_time_uses_singular_for_one() {
    let now = datetime!(2026-11-21 16:00:00 UTC);
    let ago = |secs: i64| format_relative_time(now - time::Duration::seconds(secs), now);
    assert_eq!(ago(60), "1 minute ago", "(a)");
    assert_eq!(ago(3600), "1 hour ago", "(b)");
    assert_eq!(ago(86_400), "1 day ago", "(c)");
    assert_eq!(ago(2 * 86_400), "2 days ago", "(d)");
}

/// «Every n days» uses the singular for an interval of one day.
#[test]
fn finding2_every_n_days_uses_singular_for_one() {
    let schedule = |interval_days| Schedule::EveryNDays {
        interval_days,
        start_date: "2026-11-21".parse().expect("valid date"),
        time: TimeOfDay::NOON,
    };
    assert_eq!(
        format_schedule_summary(&schedule(1)),
        "Every 1 day from 2026-11-21 at 12:00"
    );
    assert_eq!(
        format_schedule_summary(&schedule(3)),
        "Every 3 days from 2026-11-21 at 12:00"
    );
}

#[test]
fn ac_m7_211_3_every_n_hours_summary_text() {
    assert_eq!(
        format_schedule_summary(&Schedule::EveryNHours { interval_hours: 1 }),
        "Every hour"
    );
    assert_eq!(
        format_schedule_summary(&Schedule::EveryNHours { interval_hours: 4 }),
        "Every 4 hours"
    );
}

/// AC-M6-45-2 (a): every preset names how far back it reaches, next to its rules.
#[test]
fn ac_m6_45_2_a_presets_name_their_reach() {
    assert_eq!(
        preset_label(RetentionPreset::Standard).as_deref(),
        Some("Standard – reaches back about 1 year (7 daily, 4 weekly, 12 monthly)"),
        "(a) standard"
    );
    assert_eq!(
        preset_label(RetentionPreset::Economical).as_deref(),
        Some("Economical – reaches back about 4 weeks (7 daily, 4 weekly)"),
        "(a) economical"
    );
    assert_eq!(
        preset_label(RetentionPreset::Long).as_deref(),
        Some("Long – reaches back without limit (7 daily, 4 weekly, 12 monthly, all yearly)"),
        "(a) long"
    );
    assert_eq!(preset_label(RetentionPreset::Custom), None, "(a) custom");
}

/// AC-M6-45-2 (a): the combo box and the summary line of a backup show the same label.
#[test]
fn ac_m6_45_2_a_summary_of_a_preset_policy_is_its_label() {
    assert_eq!(
        format_retention_summary(&RetentionPolicy::standard()),
        preset_label(RetentionPreset::Standard).expect("standard"),
        "(a) summary"
    );
    assert_eq!(
        preset_from_code("preset_long"),
        Some(RetentionPreset::Long),
        "(a) QML code"
    );
}

/// AC-M6-45-2 (b): the reach is computed from the rules, so changed rules change the text.
#[test]
fn ac_m6_45_2_b_reach_text_follows_the_rules() {
    use kestic_core::retention::RetentionReach::{Days, Unlimited};
    assert_eq!(
        retention_texts::reach_text(Days(7)),
        "reaches back about 7 days",
        "(b) days"
    );
    assert_eq!(
        retention_texts::reach_text(Days(1)),
        "reaches back about 1 day",
        "(b) singular"
    );
    assert_eq!(
        retention_texts::reach_text(Days(90)),
        "reaches back about 3 months",
        "(b) months"
    );
    assert_eq!(
        retention_texts::reach_text(Days(730)),
        "reaches back about 2 years",
        "(b) years"
    );
    assert_eq!(
        retention_texts::reach_text(Unlimited),
        "reaches back without limit",
        "(b) unlimited"
    );
}

/// AC-M6-45-3 (a): table destination type × condition. The summary names a condition only when
/// it applies to the type: AC power to every type, the network conditions to network types.
#[test]
fn ac_m6_45_3_a_conditions_summary_names_only_conditions_of_the_destination_type() {
    use kestic_core::model::DestinationKind as K;
    let all = RunConditions {
        require_ac_power: true,
        require_network: true,
        skip_on_metered_network: true,
        allowed_networks: vec!["Home".to_string()],
    };
    let network = "AC power only · Network required · Not on metered connection · Networks: Home";
    let kinds: Vec<(&str, K, &str)> = vec![
        (
            "local folder or drive",
            K::Local {
                path: "/srv/vault".into(),
            },
            "AC power only",
        ),
        (
            "REST server",
            K::Rest {
                url: "https://h/r".to_string(),
                username: None,
            },
            network,
        ),
        (
            "SFTP",
            K::Sftp {
                host: "h".to_string(),
                port: 22,
                user: "u".to_string(),
                path: "/p".to_string(),
            },
            network,
        ),
        (
            "S3",
            K::S3 {
                endpoint: "https://s3.example.com".to_string(),
                bucket: "b".to_string(),
                path: None,
                region: None,
            },
            network,
        ),
        (
            "generic backend",
            K::Generic {
                url: "b2:bucket:path".to_string(),
                env: Vec::new(),
            },
            network,
        ),
    ];
    for (name, kind, expected) in &kinds {
        assert_eq!(
            format_conditions_summary(&all, Some(kind)),
            *expected,
            "(a) {name}"
        );
    }
    let only_network = RunConditions {
        require_ac_power: false,
        ..all
    };
    let local = &kinds[0].1;
    assert_eq!(
        format_conditions_summary(&only_network, Some(local)),
        "No restrictions",
        "(a) a local folder has no condition left"
    );
}

/// AC-M6-45-5 (a): the question when switching on expert mode and the settings window name
/// expert mode with the same definition (the glossary and K2 are checked in
/// `core/tests/m6_s45_expert_mode_definition.rs`).
#[test]
fn ac_m6_45_5_a_every_description_of_expert_mode_uses_one_definition() {
    let definition = crate::ui_texts::GuiText::ExpertModeDefinition.text();
    assert_eq!(
        definition,
        "restic syntax, restic terms, IDs and tags, expert options"
    );
    let shows = crate::ui_texts::GuiText::ExpertModeShows.with_args(&[&definition]);
    assert!(shows.contains(&definition), "settings window: {shows}");
    let ask = crate::ui_texts::GuiText::ExpertModeAsk.with_args(&[&definition]);
    assert!(ask.contains(&definition), "question: {ask}");
}
