// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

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

/// Issue #384 (M6-S64): hourly retention rules (`keep_hourly > 0`, `Unlimited`, or
/// `keep_within_hourly`) paired with a less-than-hourly schedule trigger the condition;
/// `EveryNHours(1)` and policies without hourly rules do not.
#[test]
fn m6_s64_hourly_rule_meets_slower_schedule_condition() {
    use crate::schedule::form::ScheduleDraft;
    use crate::schedule::{Schedule, TimeOfDay, Weekday};
    use jiff::civil::date;

    let mut with_count = RetentionPolicy::empty();
    with_count.keep_hourly = Some(KeepCount::Count(6));
    let mut with_unlimited = RetentionPolicy::empty();
    with_unlimited.keep_hourly = Some(KeepCount::Unlimited);
    let mut with_within = RetentionPolicy::empty();
    with_within.keep_within_hourly = Some(ResticDuration::parse("48h").unwrap());
    let mut with_zero = RetentionPolicy::empty();
    with_zero.keep_hourly = Some(KeepCount::Count(0));
    let standard = RetentionPolicy::standard();

    // (a) RetentionPolicy::has_hourly_rule()
    assert!(with_count.has_hourly_rule(), "(a) keep_hourly > 0");
    assert!(
        with_unlimited.has_hourly_rule(),
        "(a) keep_hourly unlimited"
    );
    assert!(with_within.has_hourly_rule(), "(a) keep_within_hourly");
    assert!(!with_zero.has_hourly_rule(), "(a) keep_hourly == 0 is off");
    assert!(
        !standard.has_hourly_rule(),
        "(a) standard has no hourly rule"
    );

    // (b) Schedule::is_less_than_hourly() & ScheduleDraft::is_less_than_hourly()
    let hourly = Schedule::EveryNHours { interval_hours: 1 };
    let every_2h = Schedule::EveryNHours { interval_hours: 2 };
    let daily = Schedule::Daily {
        time: TimeOfDay::NOON,
    };
    let weekdays = Schedule::SpecificWeekdays {
        weekdays: vec![Weekday::Monday, Weekday::Thursday],
        time: TimeOfDay::NOON,
    };
    let weekly = Schedule::Weekly {
        weekday: Weekday::Sunday,
        time: TimeOfDay::NOON,
    };
    let every_3d = Schedule::EveryNDays {
        interval_days: 3,
        start_date: date(2026, 12, 1),
        time: TimeOfDay::NOON,
    };
    let manual = Schedule::ManualOnly;

    assert!(
        !hourly.is_less_than_hourly(),
        "(b) EveryNHours(1) is hourly"
    );
    assert!(
        every_2h.is_less_than_hourly(),
        "(b) EveryNHours(>1) is slower"
    );
    assert!(daily.is_less_than_hourly(), "(b) Daily is slower");
    assert!(
        weekdays.is_less_than_hourly(),
        "(b) SpecificWeekdays is slower"
    );
    assert!(weekly.is_less_than_hourly(), "(b) Weekly is slower");
    assert!(every_3d.is_less_than_hourly(), "(b) EveryNDays is slower");
    assert!(manual.is_less_than_hourly(), "(b) ManualOnly is slower");

    assert!(
        !ScheduleDraft::EveryNHours { interval_hours: 0 }.is_less_than_hourly(),
        "(b) EveryNHours(0) draft is invalid, not slower"
    );
    assert!(
        !ScheduleDraft::EveryNHours { interval_hours: 1 }.is_less_than_hourly(),
        "(b) EveryNHours(1) draft is hourly"
    );
    assert!(
        ScheduleDraft::EveryNHours { interval_hours: 2 }.is_less_than_hourly(),
        "(b) EveryNHours(2) draft is slower"
    );
    assert!(
        ScheduleDraft::Daily {
            hour: 12,
            minute: 0
        }
        .is_less_than_hourly(),
        "(b) Daily draft is slower"
    );
    assert!(
        ScheduleDraft::SpecificWeekdays {
            weekdays: vec![Weekday::Monday],
            hour: 12,
            minute: 0,
        }
        .is_less_than_hourly(),
        "(b) SpecificWeekdays draft is slower"
    );
    assert!(
        ScheduleDraft::Weekly {
            weekday: Weekday::Sunday,
            hour: 12,
            minute: 0,
        }
        .is_less_than_hourly(),
        "(b) Weekly draft is slower"
    );
    assert!(
        ScheduleDraft::EveryNDays {
            interval_days: 3,
            start_date: "2026-12-01".to_string(),
            hour: 12,
            minute: 0,
        }
        .is_less_than_hourly(),
        "(b) EveryNDays draft is slower"
    );

    // (c) Combined condition
    assert!(!hourly_rule_meets_slower_schedule(&with_count, &hourly));
    assert!(hourly_rule_meets_slower_schedule(&with_count, &every_2h));
    assert!(hourly_rule_meets_slower_schedule(&with_count, &daily));
    assert!(hourly_rule_meets_slower_schedule(&with_within, &manual));
    assert!(!hourly_rule_meets_slower_schedule(&standard, &daily));
    assert!(!hourly_rule_meets_slower_schedule_draft(
        &with_count,
        &ScheduleDraft::EveryNHours { interval_hours: 1 }
    ));
    assert!(hourly_rule_meets_slower_schedule_draft(
        &with_count,
        &ScheduleDraft::ManualOnly
    ));
}

/// AC-M6-45-2 (b): `core` computes the reach of each preset from its rules.
#[test]
fn ac_m6_45_2_b_reach_of_the_presets_follows_from_the_rules() {
    assert_eq!(
        RetentionPolicy::standard().reach(),
        Some(RetentionReach::Days(360)),
        "(b) standard: 12 monthly"
    );
    assert_eq!(
        RetentionPolicy::economical().reach(),
        Some(RetentionReach::Days(28)),
        "(b) economical: 4 weekly"
    );
    assert_eq!(
        RetentionPolicy::long().reach(),
        Some(RetentionReach::Unlimited),
        "(b) long: all yearly"
    );
}

/// AC-M6-45-2 (b): custom rules, by count and by period, reach as far as the oldest span.
#[test]
fn ac_m6_45_2_b_reach_of_custom_rules() {
    let mut policy = RetentionPolicy::empty();
    policy.keep_last = Some(KeepCount::Count(3));
    assert_eq!(policy.reach(), None, "(b) «last 3» has no time span");
    policy.keep_hourly = Some(KeepCount::Count(48));
    assert_eq!(
        policy.reach(),
        Some(RetentionReach::Days(2)),
        "(b) 48 hourly"
    );
    policy.keep_within = Some(ResticDuration::parse("1y6m").expect("1y6m"));
    assert_eq!(
        policy.reach(),
        Some(RetentionReach::Days(545)),
        "(b) all within 1y6m"
    );
    policy.keep_yearly = Some(KeepCount::Count(3));
    assert_eq!(
        policy.reach(),
        Some(RetentionReach::Days(1095)),
        "(b) 3 yearly"
    );
}

/// AC-M6-45-2 (b): a period-specific span counts as its own length, in whole days.
#[test]
fn ac_m6_45_2_b_reach_of_period_specific_spans() {
    let mut policy = RetentionPolicy::empty();
    policy.keep_within_weekly = Some(ResticDuration::parse("2m").expect("2m"));
    assert_eq!(
        policy.reach(),
        Some(RetentionReach::Days(60)),
        "(b) weekly within 2m"
    );
    policy.keep_within_hourly = Some(ResticDuration::parse("36h").expect("36h"));
    assert_eq!(
        policy.reach(),
        Some(RetentionReach::Days(60)),
        "(b) the oldest span wins"
    );
}

fn dummy_resolved() -> crate::provider::ResolvedRestic {
    crate::provider::ResolvedRestic {
        binary: std::path::PathBuf::from("/usr/bin/restic"),
        version: semver::Version::new(0, 18, 1),
    }
}

fn dummy_dest_and_backup() -> (crate::model::Destination, crate::model::Backup) {
    let dest = crate::model::Destination::new(
        "Dummy",
        crate::model::DestinationKind::Local {
            path: std::path::PathBuf::from("/tmp/dummy-repo"),
        },
    )
    .expect("dest");
    let backup = crate::model::Backup::new(
        "Dummy Backup",
        crate::model::Source::folder("/tmp/dummy-src"),
        dest.id.clone(),
    )
    .expect("backup");
    (dest, backup)
}

#[test]
fn ac_m2_05_1_all_keep_count_flags_numeric_and_unlimited() {
    use crate::backup::build_forget_plan_command_spec;
    use std::path::Path;

    let (dest, mut backup) = dummy_dest_and_backup();
    let resolved = dummy_resolved();
    let kestic_bin = Path::new("/usr/bin/kestic");

    let numeric_policy = RetentionPolicy {
        keep_last: Some(KeepCount::Count(1)),
        keep_hourly: Some(KeepCount::Count(2)),
        keep_daily: Some(KeepCount::Count(7)),
        keep_weekly: Some(KeepCount::Count(4)),
        keep_monthly: Some(KeepCount::Count(12)),
        keep_yearly: Some(KeepCount::Count(3)),
        ..RetentionPolicy::empty()
    };
    numeric_policy.validate().expect("numeric policy valid");
    assert_eq!(
        numeric_policy.to_forget_args(),
        vec![
            "--keep-last",
            "1",
            "--keep-hourly",
            "2",
            "--keep-daily",
            "7",
            "--keep-weekly",
            "4",
            "--keep-monthly",
            "12",
            "--keep-yearly",
            "3",
        ]
    );

    backup.retention = numeric_policy;
    let spec_num = build_forget_plan_command_spec(&backup, &dest, &resolved, kestic_bin)
        .expect("build forget spec");
    for pair in [
        ("--keep-last", "1"),
        ("--keep-hourly", "2"),
        ("--keep-daily", "7"),
        ("--keep-weekly", "4"),
        ("--keep-monthly", "12"),
        ("--keep-yearly", "3"),
    ] {
        let pos = spec_num
            .subcommand_args
            .iter()
            .position(|a| a == pair.0)
            .unwrap_or_else(|| panic!("missing {}", pair.0));
        assert_eq!(spec_num.subcommand_args[pos + 1], pair.1);
    }

    let unlimited_policy = RetentionPolicy {
        keep_last: Some(KeepCount::Unlimited),
        keep_hourly: Some(KeepCount::Unlimited),
        keep_daily: Some(KeepCount::Unlimited),
        keep_weekly: Some(KeepCount::Unlimited),
        keep_monthly: Some(KeepCount::Unlimited),
        keep_yearly: Some(KeepCount::Unlimited),
        ..RetentionPolicy::empty()
    };
    unlimited_policy.validate().expect("unlimited policy valid");
    assert_eq!(
        unlimited_policy.to_forget_args(),
        vec![
            "--keep-last",
            "unlimited",
            "--keep-hourly",
            "unlimited",
            "--keep-daily",
            "unlimited",
            "--keep-weekly",
            "unlimited",
            "--keep-monthly",
            "unlimited",
            "--keep-yearly",
            "unlimited",
        ]
    );

    backup.retention = unlimited_policy;
    let spec_unlim = build_forget_plan_command_spec(&backup, &dest, &resolved, kestic_bin)
        .expect("build forget spec unlimited");
    for flag in [
        "--keep-last",
        "--keep-hourly",
        "--keep-daily",
        "--keep-weekly",
        "--keep-monthly",
        "--keep-yearly",
    ] {
        let pos = spec_unlim
            .subcommand_args
            .iter()
            .position(|a| a == flag)
            .unwrap_or_else(|| panic!("missing {flag}"));
        assert_eq!(spec_unlim.subcommand_args[pos + 1], "unlimited");
    }

    let zero_policy = RetentionPolicy {
        keep_daily: Some(KeepCount::Count(0)),
        ..RetentionPolicy::empty()
    };
    assert!(matches!(
        zero_policy.validate(),
        Err(ModelError::InvalidBackup(_))
    ));
}

#[test]
fn ac_m2_05_2_keep_within_durations_passed_verbatim_and_invalid_rejected() {
    use crate::backup::build_forget_plan_command_spec;
    use std::path::Path;

    let (dest, mut backup) = dummy_dest_and_backup();
    let resolved = dummy_resolved();
    let kestic_bin = Path::new("/usr/bin/kestic");

    for dur in ["30d", "6m", "2y"] {
        assert_eq!(validate_restic_duration(dur).expect("valid dur"), dur);

        let parsed_dur = ResticDuration::parse(dur).expect("valid dur");
        let policy = RetentionPolicy {
            keep_within: Some(parsed_dur),
            keep_within_hourly: Some(parsed_dur),
            keep_within_daily: Some(parsed_dur),
            keep_within_weekly: Some(parsed_dur),
            keep_within_monthly: Some(parsed_dur),
            keep_within_yearly: Some(parsed_dur),
            ..RetentionPolicy::empty()
        };
        policy.validate().expect("duration policy valid");
        assert_eq!(
            policy.to_forget_args(),
            vec![
                "--keep-within",
                dur,
                "--keep-within-hourly",
                dur,
                "--keep-within-daily",
                dur,
                "--keep-within-weekly",
                dur,
                "--keep-within-monthly",
                dur,
                "--keep-within-yearly",
                dur,
            ]
        );

        backup.retention = policy;
        let spec = build_forget_plan_command_spec(&backup, &dest, &resolved, kestic_bin)
            .expect("build forget spec");
        for flag in [
            "--keep-within",
            "--keep-within-hourly",
            "--keep-within-daily",
            "--keep-within-weekly",
            "--keep-within-monthly",
            "--keep-within-yearly",
        ] {
            let pos = spec
                .subcommand_args
                .iter()
                .position(|a| a == flag)
                .unwrap_or_else(|| panic!("missing {flag}"));
            assert_eq!(spec.subcommand_args[pos + 1], dur);
        }
    }

    assert!(matches!(
        validate_restic_duration("30x"),
        Err(ModelError::InvalidBackup(_))
    ));
    for invalid in ["30x", "0d", "d", "30", "-5d"] {
        assert!(
            validate_restic_duration(invalid).is_err(),
            "expected '{invalid}' to be rejected"
        );
    }

    for field in [
        "keep_within",
        "keep_within_hourly",
        "keep_within_daily",
        "keep_within_weekly",
        "keep_within_monthly",
        "keep_within_yearly",
    ] {
        let json = format!(r#"{{"{field}":"30x"}}"#);
        assert!(
            serde_json::from_str::<RetentionPolicy>(&json).is_err(),
            "30x must be rejected on deserialize for {field}"
        );
    }
}

#[test]
fn ac_m2_05_3_standard_preset_flags() {
    use crate::backup::build_forget_plan_command_spec;
    use std::path::Path;

    let policy = RetentionPolicy::standard();
    assert_eq!(policy.preset(), RetentionPreset::Standard);
    assert_eq!(
        policy.to_forget_args(),
        vec![
            "--keep-daily",
            "7",
            "--keep-weekly",
            "4",
            "--keep-monthly",
            "12",
        ]
    );

    let (dest, mut backup) = dummy_dest_and_backup();
    backup.retention = policy;
    let resolved = dummy_resolved();
    let spec = build_forget_plan_command_spec(&backup, &dest, &resolved, Path::new("kestic"))
        .expect("build forget spec");
    assert_eq!(
        spec.subcommand_args,
        vec![
            "forget",
            "--tag",
            &backup.tag(),
            "--group-by",
            "tags",
            "--keep-daily",
            "7",
            "--keep-weekly",
            "4",
            "--keep-monthly",
            "12",
            "--dry-run",
            "--no-lock",
        ]
    );
}

#[test]
fn ac_m2_05_4_empty_retention_policy_rejected_and_config_untouched() {
    use crate::config::{AppConfig, load_optional_config, save_config};
    use std::fs;
    use tempfile::TempDir;

    let dir = TempDir::new().expect("tempdir");
    let config_path = dir.path().join("config.toml");

    let empty = RetentionPolicy::empty();
    assert!(matches!(
        empty.validate(),
        Err(ModelError::InvalidBackup(_))
    ));

    let (dest, backup) = dummy_dest_and_backup();
    let mut cfg = AppConfig {
        destinations: vec![dest],
        backups: vec![backup],
        ..AppConfig::default()
    };
    save_config(&config_path, &cfg).expect("save valid initial config");
    let before_raw = fs::read_to_string(&config_path).expect("read saved config");

    cfg.backups[0].retention = RetentionPolicy::empty();
    assert!(cfg.backups[0].validate().is_err());
    assert!(cfg.validate().is_err());
    assert!(save_config(&config_path, &cfg).is_err());

    let after_raw = fs::read_to_string(&config_path).expect("read config after rejected save");
    assert_eq!(
        after_raw, before_raw,
        "rejected empty retention must leave config.toml untouched"
    );
    let reloaded = load_optional_config(&config_path)
        .expect("reload valid config")
        .expect("config exists");
    assert_eq!(reloaded.backups[0].retention, RetentionPolicy::standard());
}

#[test]
fn ac_m2_05_5_never_passes_unsafe_allow_remove_all() {
    use crate::backup::{build_forget_ids_command_spec, build_forget_plan_command_spec};
    use std::path::Path;

    let (dest, mut backup) = dummy_dest_and_backup();
    let resolved = dummy_resolved();
    let kestic_bin = Path::new("/usr/bin/kestic");

    let policies = [
        RetentionPolicy::standard(),
        RetentionPolicy::economical(),
        RetentionPolicy::long(),
        RetentionPolicy {
            keep_last: Some(KeepCount::Count(1)),
            ..RetentionPolicy::empty()
        },
        RetentionPolicy {
            keep_within: Some(ResticDuration::parse("30d").expect("30d")),
            keep_yearly: Some(KeepCount::Unlimited),
            ..RetentionPolicy::empty()
        },
        RetentionPolicy {
            keep_last: Some(KeepCount::Count(5)),
            keep_hourly: Some(KeepCount::Count(12)),
            keep_daily: Some(KeepCount::Count(7)),
            keep_weekly: Some(KeepCount::Count(4)),
            keep_monthly: Some(KeepCount::Count(12)),
            keep_yearly: Some(KeepCount::Unlimited),
            keep_within: Some(ResticDuration::parse("1y").expect("1y")),
            keep_within_hourly: Some(ResticDuration::parse("24h").expect("24h")),
            keep_within_daily: Some(ResticDuration::parse("7d").expect("7d")),
            keep_within_weekly: Some(ResticDuration::parse("1m").expect("1m")),
            keep_within_monthly: Some(ResticDuration::parse("6m").expect("6m")),
            keep_within_yearly: Some(ResticDuration::parse("2y").expect("2y")),
        },
    ];

    for policy in policies {
        policy.validate().expect("valid policy");
        let args = policy.to_forget_args();
        assert!(
            !args.iter().any(|a| a == "--unsafe-allow-remove-all"),
            "to_forget_args emitted forbidden flag: {args:?}"
        );
        backup.retention = policy;
        let specs = [
            build_forget_plan_command_spec(&backup, &dest, &resolved, kestic_bin)
                .expect("build plan spec"),
            build_forget_ids_command_spec(&dest, &["0".repeat(64)], &resolved, kestic_bin)
                .expect("build ids spec"),
        ];
        for spec in specs {
            let argv = spec.restic_argv();
            assert!(
                !argv.iter().any(|a| a == "--unsafe-allow-remove-all"),
                "restic_argv emitted forbidden flag: {argv:?}"
            );
            assert!(
                !spec
                    .to_transparent_shell_command()
                    .contains("--unsafe-allow-remove-all")
            );
        }
    }
}
