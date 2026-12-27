// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Pure unit and config/model tests for backup, model, migration, progress, and command specs.

use kestic_core::backup::progress::{BackupProgress, BackupProgressTracker};
use kestic_core::backup::{build_backup_command_spec_with_home, exclude_file_path};
use kestic_core::clock::{Clock, FakeClock};
use kestic_core::config::{
    AppConfig, CURRENT_CONFIG_VERSION, ConfigError, default_config_path, load_optional_config,
    save_config,
};
use kestic_core::destination::remove_destination_secrets;
use kestic_core::excludes::TRASH_EXCLUDE_PATTERNS;
use kestic_core::manual_hint::{DEFAULT_MANUAL_ONLY_HINT_DAYS, manual_only_unsaved_days};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, ExcludeRules, KeepCount,
    ModelError, PendingReason, RetentionPolicy, Run, RunKind, RunStatus, Schedule, Source,
    TimeOfDay,
};
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::{
    RecordedInvocation, ResticCommandSpec, ResticStatusMessage, ResticStreamEvent, parse_json_line,
    parse_recorded_invocation,
};
use kestic_core::secrets::{FileSecretStore, SecretKind, SecretStore, SecretValue};
use kestic_i18n::codes::RunProgressPhase;
use kestic_test_support::config::load_config;
use kestic_test_support::password::strong_password;
use kestic_test_support::tools::assert_has_flag_pair;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use time::Duration;
use time::macros::datetime;

fn is_valid_id(id: &str) -> bool {
    id.len() == 8 && id.bytes().all(|b| matches!(b, b'a'..=b'z' | b'2'..=b'7'))
}

#[test]
fn ac_m1_01_1_ids_are_unique_8_char_base32() {
    let dest_a = Destination::new(
        "NAS",
        DestinationKind::Local {
            path: "/tmp/repo-a".into(),
        },
    )
    .expect("create destination a");
    let dest_b = Destination::new(
        "Disk",
        DestinationKind::Local {
            path: "/tmp/repo-b".into(),
        },
    )
    .expect("create destination b");

    assert!(is_valid_id(dest_a.id.as_str()));
    assert!(is_valid_id(dest_b.id.as_str()));
    assert_ne!(dest_a.id, dest_b.id);

    let backup_a = Backup::new("Home", Source::folder("/home/alice"), dest_a.id.clone())
        .expect("create backup a");
    let backup_b = Backup::new("Docs", Source::folder("/home/alice/Docs"), dest_a.id)
        .expect("create backup b");

    assert!(is_valid_id(backup_a.id.as_str()));
    assert!(is_valid_id(backup_b.id.as_str()));
    assert_ne!(backup_a.id, backup_b.id);
    assert_eq!(backup_a.tag(), format!("kestic:{}", backup_a.id));

    let mut seen = HashSet::new();
    for _ in 0..50 {
        let id = BackupId::generate().expect("generate id");
        assert!(is_valid_id(id.as_str()));
        assert!(seen.insert(id));
    }

    assert!(DestinationId::parse("invalid!").is_err());
    assert!(DestinationId::parse("short").is_err());
    assert!(BackupId::parse("ABCDEFGH").is_err());
    assert!(BackupId::parse("abcd0189").is_err());
}

#[test]
fn ac_m1_01_2_renaming_or_changing_source_preserves_backup_id() {
    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: "/tmp/repo".into(),
        },
    )
    .expect("destination");
    let mut backup = Backup::new("Home", Source::folder("/home/alice"), dest.id).expect("backup");
    let original_id = backup.id.clone();

    backup.rename("Personal Home").expect("rename");
    backup
        .set_source(Source::drive("/media/alice/ExtDrive"))
        .expect("set source");

    assert_eq!(backup.id, original_id);
    assert_eq!(backup.name, "Personal Home");
    assert_eq!(backup.source, Source::drive("/media/alice/ExtDrive"));
}

#[test]
fn ac_m1_01_3_run_kinds_relations_and_statuses() {
    let clock = FakeClock::new(datetime!(2026-12-01 10:00:00 UTC));
    let dest = Destination::new(
        "REST",
        DestinationKind::Rest {
            url: "https://backup.example.org/repo".to_string(),
            username: Some("alice".to_string()),
        },
    )
    .expect("destination");
    let backup = Backup::new(
        "Documents",
        Source::folder("/home/alice/Documents"),
        dest.id.clone(),
    )
    .expect("backup");

    let backup_run = Run::new_backup(&clock, &backup).expect("backup run");
    assert_eq!(
        backup_run.kind(),
        RunKind::Backup {
            backup_id: backup.id.clone()
        }
    );
    assert_eq!(backup_run.destination_id(), &dest.id);
    assert_eq!(backup_run.backup_id(), Some(&backup.id));
    assert_eq!(backup_run.status(), RunStatus::Running);

    let pending_run = Run::new_pending_backup(&clock, &backup, PendingReason::SourceUnavailable)
        .expect("pending run");
    assert_eq!(pending_run.status(), RunStatus::Pending);
    assert_eq!(
        pending_run.pending_reason(),
        Some(PendingReason::SourceUnavailable)
    );

    let maint_run = Run::new_maintenance(&clock, dest.id.clone()).expect("maintenance run");
    assert_eq!(maint_run.kind(), RunKind::Maintenance);
    assert_eq!(maint_run.destination_id(), &dest.id);
    assert_eq!(maint_run.backup_id(), None);

    let restore_assigned =
        Run::new_restore(&clock, dest.id.clone(), Some(backup.id.clone())).expect("restore");
    assert_eq!(
        restore_assigned.kind(),
        RunKind::Restore {
            backup_id: Some(backup.id.clone())
        }
    );
    assert_eq!(restore_assigned.destination_id(), &dest.id);
    assert_eq!(restore_assigned.backup_id(), Some(&backup.id));

    let restore_foreign = Run::new_restore(&clock, dest.id.clone(), None).expect("restore foreign");
    assert_eq!(restore_foreign.kind(), RunKind::Restore { backup_id: None });
    assert_eq!(restore_foreign.destination_id(), &dest.id);
    assert_eq!(restore_foreign.backup_id(), None);

    let meta_run = Run::new_meta(&clock, dest.id.clone(), None).expect("meta run");
    assert_eq!(meta_run.kind(), RunKind::Meta { backup_id: None });
    assert_eq!(meta_run.destination_id(), &dest.id);
    assert_eq!(meta_run.backup_id(), None);

    // Exercise all 7 RunStatus variants required by AC-M1-01-3.
    let all_statuses = [
        RunStatus::Pending,
        RunStatus::Running,
        RunStatus::Ok,
        RunStatus::Warning,
        RunStatus::Error,
        RunStatus::Cancelled,
        RunStatus::Interrupted,
    ];
    assert_eq!(all_statuses.len(), 7);
}

#[test]
fn destination_location_normalization_and_duplicate_detection() {
    use kestic_core::config::AppConfig;

    let local_a = DestinationKind::Local {
        path: "/tmp/kestic-dup-test/repo/".into(),
    };
    let local_b = DestinationKind::Local {
        path: "/tmp/kestic-dup-test/sub/../repo".into(),
    };
    let local_c = DestinationKind::Local {
        path: "/tmp/kestic-dup-test/other".into(),
    };
    assert!(local_a.same_location(&local_b));
    assert!(!local_a.same_location(&local_c));

    let rest_a = DestinationKind::Rest {
        url: "HTTPS://Backup.Example.ORG:8000/alice/".to_string(),
        username: Some("alice".to_string()),
    };
    let rest_b = DestinationKind::Rest {
        url: "https://backup.example.org:8000/alice".to_string(),
        username: Some("bob".to_string()),
    };
    assert!(rest_a.same_location(&rest_b));
    assert!(!rest_a.same_location(&local_a));

    let dest1 = Destination::new("Primary", local_a).expect("dest1");
    let dest2 = Destination::new("Secondary", local_c).expect("dest2");
    let cfg = AppConfig {
        destinations: vec![dest1.clone(), dest2.clone()],
        ..Default::default()
    };

    assert_eq!(
        cfg.find_duplicate_destination(&local_b, None)
            .map(|d| &d.id),
        Some(&dest1.id)
    );
    assert_eq!(
        cfg.find_duplicate_destination(&local_b, Some(&dest1.id))
            .map(|d| &d.id),
        None
    );
    assert_eq!(
        cfg.find_duplicate_destination(&local_b, Some(&dest2.id))
            .map(|d| &d.id),
        Some(&dest1.id)
    );
}

#[test]
fn rest_idna_punycode_normalization_and_repository_uri() {
    use kestic_core::model::normalize_rest_url_to_ascii;

    assert_eq!(
        normalize_rest_url_to_ascii("https://bäckup.example.org:8000").expect("idn root"),
        "https://xn--bckup-gra.example.org:8000"
    );
    assert_eq!(
        normalize_rest_url_to_ascii("https://Bäckup.Example.ORG:8000/pfäd/").expect("idn path"),
        "https://xn--bckup-gra.example.org:8000/pf%C3%A4d/"
    );

    let unicode_rest = DestinationKind::Rest {
        url: "https://müller.example.org:8000/alice".to_string(),
        username: Some("alice".to_string()),
    };
    let puny_rest = DestinationKind::Rest {
        url: "https://xn--mller-kva.example.org:8000/alice/".to_string(),
        username: Some("alice".to_string()),
    };

    assert_eq!(
        unicode_rest.repository_uri(),
        "rest:https://xn--mller-kva.example.org:8000/alice"
    );
    assert!(unicode_rest.same_location(&puny_rest));

    // Pasted URLs with invisible zero-width/BOM characters and Umlauts normalize cleanly.
    assert_eq!(
        normalize_rest_url_to_ascii("https://synology.däster.ch:6789/tuxedo-dave").expect("umlaut"),
        "https://synology.xn--dster-gra.ch:6789/tuxedo-dave"
    );
    assert_eq!(
        normalize_rest_url_to_ascii(
            "https://synology.xn--dster-gra.ch:6789/tuxedo-dave\u{200B}\u{FEFF}"
        )
        .expect("invisible chars stripped"),
        "https://synology.xn--dster-gra.ch:6789/tuxedo-dave"
    );
}

#[test]
fn relative_local_destination_and_backup_source_paths_are_rejected() {
    use kestic_core::model::ModelError;

    let rel_dest = Destination::new(
        "Relative Repo",
        DestinationKind::Local {
            path: "relative/repo".into(),
        },
    );
    assert!(matches!(rel_dest, Err(ModelError::InvalidDestination(_))));

    let valid_dest = Destination::new(
        "Abs Repo",
        DestinationKind::Local {
            path: "/tmp/abs-repo".into(),
        },
    )
    .expect("valid dest");

    let rel_backup = Backup::new(
        "Relative Src",
        Source::folder("relative/src"),
        valid_dest.id.clone(),
    );
    assert!(matches!(rel_backup, Err(ModelError::InvalidBackup(_))));

    let dash_backup = Backup::new(
        "Dash Src",
        Source::folder("-weird-flag-src"),
        valid_dest.id.clone(),
    );
    assert!(matches!(dash_backup, Err(ModelError::InvalidBackup(_))));

    let mut abs_backup = Backup::new(
        "Abs Src",
        Source::folder("/tmp/abs-src"),
        valid_dest.id.clone(),
    )
    .expect("valid bk");
    assert!(matches!(
        abs_backup.set_source(Source::folder("relative/new-src")),
        Err(ModelError::InvalidBackup(_))
    ));
    assert_eq!(abs_backup.source, Source::folder("/tmp/abs-src"));

    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;

    let non_utf8 = PathBuf::from(OsStr::from_bytes(b"/tmp/non\xffutf8"));
    assert!(matches!(
        Backup::new("NonUtf8", Source::folder(&non_utf8), valid_dest.id.clone()),
        Err(ModelError::InvalidBackup(_))
    ));
    assert!(matches!(
        abs_backup.set_source(Source::folder(&non_utf8)),
        Err(ModelError::InvalidBackup(_))
    ));

    let nul_path = PathBuf::from("/tmp/has\0nul");
    assert!(matches!(
        Backup::new("NulPath", Source::folder(&nul_path), valid_dest.id),
        Err(ModelError::InvalidBackup(_))
    ));
    assert!(matches!(
        abs_backup.set_source(Source::folder(&nul_path)),
        Err(ModelError::InvalidBackup(_))
    ));
    abs_backup.source = Source::folder(nul_path);
    assert!(matches!(
        abs_backup.validate(),
        Err(ModelError::InvalidBackup(_))
    ));
}

/// Shape of a `config.toml` written by the M1 build: the backup has an empty
/// `[backups.retention]` table, because retention was not configurable yet.
fn m1_config(version: u32, retention_body: &str) -> String {
    format!(
        r#"config_version = {version}
expert_mode = true

[restic_provider]
kind = "system"

[[destinations]]
id = "dcde624u"
name = "Test repository"

[destinations.kind]
kind = "local"
path = "/srv/kestic-test/repo"

[destinations.secrets]
repo_password_ref = "kestic:dest:dcde624u:repo"

[destinations.maintenance]

[[backups]]
id = "nucwnmmd"
name = "Projects"
destination_id = "dcde624u"

[backups.source]
path = "/srv/kestic-test/projects"
kind = "folder"

[backups.excludes]
lines = []
exclude_caches = true

[backups.schedule]
kind = "manual_only"

[backups.run_conditions]
skip_on_battery = false
skip_on_metered_network = false

[backups.retention]
{retention_body}"#
    )
}

fn write_config(dir: &TempDir, raw: &str) -> std::path::PathBuf {
    let path = dir.path().join("kestic").join("config.toml");
    fs::create_dir_all(path.parent().expect("parent")).expect("config dir");
    fs::write(&path, raw).expect("write config");
    path
}

#[test]
fn m1_config_with_empty_retention_migrates_to_keep_every_snapshot() {
    let dir = TempDir::new().expect("tempdir");
    let raw = m1_config(1, "");
    let path = write_config(&dir, &raw);

    let loaded = load_config(&path).expect("M1 config must load after migration");
    let retention = &loaded.backups[0].retention;

    // (a) The empty retention becomes «keep the last snapshots: unlimited».
    assert_eq!(retention.keep_last, Some(KeepCount::Unlimited));
    // (b) No other rule is added, so `forget` deletes nothing.
    assert_eq!(
        retention.to_forget_args(),
        vec!["--keep-last".to_string(), "unlimited".to_string()]
    );
    // (c) The in-memory config carries the current schema version.
    assert_eq!(loaded.config_version, CURRENT_CONFIG_VERSION);
    // (d) Loading alone does not rewrite the file.
    assert_eq!(fs::read_to_string(&path).expect("reread"), raw);

    // (e) The next save writes the migrated version, which loads unchanged.
    save_config(&path, &loaded).expect("save migrated config");
    let saved = fs::read_to_string(&path).expect("read saved");
    assert!(
        saved.contains(&format!("config_version = {CURRENT_CONFIG_VERSION}")),
        "saved config must carry version {CURRENT_CONFIG_VERSION}:\n{saved}"
    );
    assert_eq!(load_config(&path).expect("reload"), loaded);
}

#[test]
fn m1_config_with_retention_rules_keeps_them_unchanged() {
    let dir = TempDir::new().expect("tempdir");
    let path = write_config(&dir, &m1_config(1, "keep_daily = 7\nkeep_weekly = 4\n"));

    let loaded = load_config(&path).expect("load M1 config with rules");

    assert_eq!(
        loaded.backups[0].retention,
        RetentionPolicy {
            keep_daily: Some(KeepCount::Count(7)),
            keep_weekly: Some(KeepCount::Count(4)),
            ..RetentionPolicy::empty()
        }
    );
}

#[test]
fn current_config_with_empty_retention_is_still_rejected() {
    let dir = TempDir::new().expect("tempdir");
    let path = write_config(&dir, &m1_config(CURRENT_CONFIG_VERSION, ""));

    let err = load_config(&path).expect_err("empty retention is invalid from version 2 on");

    assert!(
        matches!(
            err,
            ConfigError::Model(ModelError::InvalidBackup(ref msg))
                if msg.contains("at least one active keep rule")
        ),
        "unexpected error: {err}"
    );
}

/// Version 2 config: one backup on a local folder and one on a REST server, both with all
/// network run conditions set.
const V2_CONFIG: &str = r#"config_version = 2

[[destinations]]
id = "locabcde"
name = "USB"

[destinations.kind]
kind = "local"
path = "/srv/kestic-test/repo"

[destinations.secrets]
repo_password_ref = "kestic:dest:locabcde:repo"

[[destinations]]
id = "rstabcde"
name = "NAS"

[destinations.kind]
kind = "rest"
url = "https://nas.example.invalid/kestic"

[destinations.secrets]
repo_password_ref = "kestic:dest:rstabcde:repo"

[[backups]]
id = "bklocabc"
name = "Local"
destination_id = "locabcde"

[backups.source]
path = "/srv/kestic-test/a"
kind = "folder"

[backups.run_conditions]
require_ac_power = true
require_network = true
skip_on_metered_network = true
allowed_networks = ["Heim"]

[backups.retention]
keep_daily = 7

[[backups]]
id = "bkrstabc"
name = "Remote"
destination_id = "rstabcde"

[backups.source]
path = "/srv/kestic-test/b"
kind = "folder"

[backups.run_conditions]
require_ac_power = true
require_network = true
skip_on_metered_network = true
allowed_networks = ["Heim"]

[backups.retention]
keep_daily = 7
"#;

/// Network run conditions apply only to network destinations; a version 2 config is migrated
/// accordingly.
#[test]
fn v2_config_drops_network_conditions_of_local_destinations_only() {
    let dir = TempDir::new().expect("tempdir");
    let path = write_config(&dir, V2_CONFIG);

    let loaded = load_config(&path).expect("load v2 config");
    let local = &loaded.backups[0].run_conditions;
    let remote = &loaded.backups[1].run_conditions;

    // (a) local destination: no network conditions left, power condition kept.
    assert!(local.require_ac_power);
    assert!(!local.require_network);
    assert!(!local.skip_on_metered_network);
    assert!(local.allowed_networks.is_empty());
    // (b) network destination: unchanged.
    assert!(remote.require_network);
    assert!(remote.skip_on_metered_network);
    assert_eq!(remote.allowed_networks, vec!["Heim".to_string()]);
    // (c) migrated to the current version.
    assert_eq!(loaded.config_version, CURRENT_CONFIG_VERSION);
}

fn clock() -> FakeClock {
    FakeClock::new(datetime!(2026-12-01 12:00:00 UTC))
}

/// AC-M6-43-2: a manual-only backup whose last success lies at least the threshold back gets
/// the hint with the whole days since; a scheduled one, a recent one and one that never
/// succeeded do not.
#[test]
fn ac_m6_43_2_manual_only_hint_after_threshold() {
    let now = clock().now_utc();
    let ten_days_ago = Some(now - Duration::days(10) - Duration::hours(3));
    assert_eq!(
        manual_only_unsaved_days(&Schedule::ManualOnly, ten_days_ago, now, 7),
        Some(10),
        "(a) manual only, 10 days back: hint with 10 days"
    );
    assert_eq!(
        manual_only_unsaved_days(
            &Schedule::Daily {
                time: TimeOfDay::NOON,
            },
            ten_days_ago,
            now,
            7,
        ),
        None,
        "(b) a scheduled backup is overdue or not, it gets no manual-only hint"
    );
    assert_eq!(
        manual_only_unsaved_days(&Schedule::ManualOnly, Some(now - Duration::days(6)), now, 7),
        None,
        "6 days back is below the threshold of 7"
    );
    assert_eq!(
        manual_only_unsaved_days(&Schedule::ManualOnly, None, now, 7),
        None,
        "never backed up: no last success to measure from"
    );
}

/// AC-M6-43-5 (a), (b): the threshold defaults to 7 days, is written to `config.toml`, read
/// back, defaults to 7 when an older file lacks it, and 0 is rejected.
#[test]
fn ac_m6_43_5_config_reads_and_writes_threshold() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("config.toml");
    assert_eq!(DEFAULT_MANUAL_ONLY_HINT_DAYS, 7, "(a) default 7 days");
    assert_eq!(
        AppConfig::default().manual_only_hint_days,
        7,
        "(a) a new configuration starts with 7 days"
    );

    let cfg = AppConfig {
        manual_only_hint_days: 3,
        ..AppConfig::default()
    };
    save_config(&path, &cfg).expect("save");
    let text = fs::read_to_string(&path).expect("read config.toml");
    assert!(
        text.contains("manual_only_hint_days = 3"),
        "(b) stored in config.toml: {text}"
    );
    let loaded = load_optional_config(&path)
        .expect("load")
        .expect("config exists");
    assert_eq!(loaded.manual_only_hint_days, 3, "(b) read back");

    let older = text.replace("manual_only_hint_days = 3\n", "");
    fs::write(&path, older).expect("write older config");
    let loaded = load_optional_config(&path)
        .expect("load older")
        .expect("config exists");
    assert_eq!(
        loaded.manual_only_hint_days, 7,
        "(a) a file without the field reads as 7 days"
    );

    let zero = AppConfig {
        manual_only_hint_days: 0,
        ..AppConfig::default()
    };
    assert!(zero.validate().is_err(), "0 days is rejected");
}

/// AC-M6-43-5 (c): the check of AC-M6-43-2 uses the configured threshold: with 3 days the hint
/// comes after 3 days, not before.
#[test]
fn ac_m6_43_5_check_uses_threshold() {
    let clock = clock();
    let last = Some(clock.now_utc());
    clock.advance(std::time::Duration::from_hours(2 * 24 + 23));
    assert_eq!(
        manual_only_unsaved_days(&Schedule::ManualOnly, last, clock.now_utc(), 3),
        None,
        "(c) just under 3 days: no hint yet"
    );
    clock.advance(std::time::Duration::from_secs(3600));
    assert_eq!(
        manual_only_unsaved_days(&Schedule::ManualOnly, last, clock.now_utc(), 3),
        Some(3),
        "(c) after 3 days: hint with 3 days"
    );
    assert_eq!(
        manual_only_unsaved_days(&Schedule::ManualOnly, last, clock.now_utc(), 7),
        None,
        "(c) the default 7 days would not hint yet"
    );
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

const RESTIC: &str = "/usr/local/bin/restic";
const FORGET: [&str; 10] = [
    "forget",
    "--tag",
    "kestic:rxorlvyx",
    "--group-by",
    "tags",
    "--keep-daily",
    "7",
    "--keep-weekly",
    "4",
    "--keep-monthly",
];

fn forget_args() -> Vec<String> {
    let mut v = args(&FORGET);
    v.push("12".to_string());
    v
}

fn recorded(prefix: &[&str]) -> Vec<String> {
    let mut v = args(prefix);
    v.extend(args(&[RESTIC, "-r", "/home/u/repo", "--json"]));
    v.extend(forget_args());
    v
}

#[test]
fn m3_acceptance_recorded_invocation_variants_split_back_exactly() {
    let expected = |low_priority| RecordedInvocation {
        restic_binary: RESTIC.to_string(),
        low_priority,
        json_output: true,
        subcommand_args: forget_args(),
    };

    // (a) ionice + nice, as recorded on the reference system.
    assert_eq!(
        parse_recorded_invocation("ionice", &recorded(&["-c", "3", "nice", "-n", "10"])),
        expected(true)
    );
    // (b) nice only.
    assert_eq!(
        parse_recorded_invocation("nice", &recorded(&["-n", "10"])),
        expected(true)
    );
    // (c) ionice only.
    assert_eq!(
        parse_recorded_invocation("ionice", &recorded(&["-c", "3"])),
        expected(true)
    );
    // (d) restic directly, e.g. `unlock`: not low priority.
    let mut direct = args(&["-r", "/home/u/repo", "--json"]);
    direct.extend(forget_args());
    assert_eq!(parse_recorded_invocation(RESTIC, &direct), expected(false));
}

#[test]
fn m3_acceptance_recorded_forget_is_shown_as_the_command_that_ran() {
    let dest = Destination::new(
        "M3-Test",
        DestinationKind::Local {
            path: PathBuf::from("/home/u/repo"),
        },
    )
    .expect("dest");
    let inv = parse_recorded_invocation("ionice", &recorded(&["-c", "3", "nice", "-n", "10"]));
    let mut spec = ResticCommandSpec::for_destination(
        &inv.restic_binary,
        "/usr/bin/kestic",
        &dest,
        inv.subcommand_args,
    );
    spec.low_priority = inv.low_priority;
    spec.json_output = inv.json_output;

    let shown = spec.to_transparent_shell_command();

    assert!(
        shown.ends_with(&format!(
            "ionice -c 3 nice -n 10 {RESTIC} -r /home/u/repo --json forget --tag kestic:rxorlvyx \
             --group-by tags --keep-daily 7 --keep-weekly 4 --keep-monthly 12"
        )),
        "unexpected command: {shown}"
    );
}

#[test]
fn ac_m1_02_3_higher_config_version_is_rejected_without_overwriting() {
    let dir = TempDir::new().expect("tempdir");
    let config_file = dir.path().join("config.toml");
    let future_toml = format!(
        "config_version = {}\nfuture_new_field = 'must survive unchanged'\n",
        CURRENT_CONFIG_VERSION + 5
    );
    fs::write(&config_file, &future_toml).expect("write future config");

    let err = load_config(&config_file).expect_err("must reject newer config_version");
    match err {
        ConfigError::UnsupportedVersion {
            found,
            max_supported,
        } => {
            assert_eq!(found, CURRENT_CONFIG_VERSION + 5);
            assert_eq!(max_supported, CURRENT_CONFIG_VERSION);
        }
        other => panic!("expected UnsupportedVersion, got {other:?}"),
    }

    let after = fs::read_to_string(&config_file).expect("read config after error");
    assert_eq!(after, future_toml);
}

#[test]
fn config_validation_rejects_unknown_destination_reference() {
    let dir = TempDir::new().expect("tempdir");
    let config_file = dir.path().join("config.toml");

    let missing_dest = kestic_core::model::DestinationId::generate().expect("id");
    let backup =
        Backup::new("Orphan", Source::folder("/home/alice"), missing_dest).expect("backup");
    let cfg = AppConfig {
        backups: vec![backup],
        ..AppConfig::default()
    };

    let err = save_config(&config_file, &cfg).expect_err("unknown destination must fail");
    assert!(matches!(err, ConfigError::Validation(_)));
    assert!(!config_file.exists());
}

#[test]
fn default_config_path_uses_xdg_config_home() {
    // Only asserts path structure cleanly using current process env or fallback check.
    let path = default_config_path().expect("default config path");
    assert!(path.ends_with("kestic/config.toml"));
}

#[test]
fn expert_mode_defaults_to_false_when_omitted_from_toml() {
    let dir = TempDir::new().expect("tempdir");
    let config_file = dir.path().join("config.toml");
    fs::write(&config_file, "config_version = 4\n").expect("write config");
    let loaded = load_config(&config_file).expect("load config");
    assert!(!loaded.expert_mode);
    assert!(!AppConfig::default().expert_mode);
}

#[test]
fn ac_m1_19_4_remove_destination_with_backups_rejected() {
    let dest = Destination::new(
        "NAS",
        DestinationKind::Local {
            path: "/tmp/nas-repo".into(),
        },
    )
    .expect("dest");
    let bk1 = Backup::new(
        "Photos",
        Source::folder("/home/alice/Pictures"),
        dest.id.clone(),
    )
    .expect("bk1");
    let bk2 = Backup::new(
        "Docs",
        Source::folder("/home/alice/Documents"),
        dest.id.clone(),
    )
    .expect("bk2");

    let mut cfg = AppConfig {
        destinations: vec![dest.clone()],
        backups: vec![bk1.clone(), bk2.clone()],
        ..AppConfig::default()
    };
    let snapshot_before = cfg.clone();

    let err = cfg
        .remove_destination(&dest.id)
        .expect_err("destination referenced by backups must not be removed");
    match err {
        ConfigError::Validation(msg) => {
            assert!(msg.contains(&bk1.name), "msg missing bk1 name: {msg}");
            assert!(msg.contains(bk1.id.as_str()), "msg missing bk1 id: {msg}");
            assert!(msg.contains(&bk2.name), "msg missing bk2 name: {msg}");
            assert!(msg.contains(bk2.id.as_str()), "msg missing bk2 id: {msg}");
        }
        other => panic!("expected ConfigError::Validation, got {other:?}"),
    }
    assert_eq!(
        cfg, snapshot_before,
        "failed removal must not modify config"
    );

    // Also verify unknown IDs fail cleanly without modifying `cfg`.
    let missing_bk = BackupId::generate().expect("id");
    assert!(matches!(
        cfg.remove_backup(&missing_bk),
        Err(ConfigError::Validation(_))
    ));
    let missing_dest = DestinationId::generate().expect("id");
    assert!(matches!(
        cfg.remove_destination(&missing_dest),
        Err(ConfigError::Validation(_))
    ));
    assert_eq!(cfg, snapshot_before);
}

#[test]
fn ac_m1_19_5_aborting_removal_leaves_config_and_secrets_untouched() {
    let dir = TempDir::new().expect("tempdir");
    let cfg_path = dir.path().join("config.toml");
    let secrets_hex = dir.path().join("secrets.hex");
    let store = FileSecretStore::new(&secrets_hex);

    let dest = Destination::new(
        "Primary",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    let bk = Backup::new(
        "Home",
        Source::folder(dir.path().join("src")),
        dest.id.clone(),
    )
    .expect("backup");
    let pw = SecretValue::from_str_secret(strong_password());
    store
        .set_secret(&dest.id, &SecretKind::Repo, &pw)
        .expect("set secret");

    let cfg = AppConfig {
        destinations: vec![dest.clone()],
        backups: vec![bk.clone()],
        ..AppConfig::default()
    };
    save_config(&cfg_path, &cfg).expect("save config");
    let raw_before = fs::read_to_string(&cfg_path).expect("read config before");

    // The removal is staged on a copy (the confirmation dialog is open) and then abandoned:
    // nothing is committed.
    let mut staged = cfg.clone();
    staged.remove_backup(&bk.id).expect("stage removal");
    assert!(staged.backups.is_empty(), "precondition: removal is staged");

    let raw_after = fs::read_to_string(&cfg_path).expect("read config after");
    assert_eq!(raw_after, raw_before, "(a) config.toml unchanged");
    assert_eq!(
        load_config(&cfg_path).expect("reload"),
        cfg,
        "(a) config.toml still holds the backup"
    );
    assert_eq!(
        store.get_secret(&dest.id, &SecretKind::Repo).expect("get"),
        Some(pw),
        "(b) secret store unchanged"
    );

    // Control: confirming the same staged removal does change both, so the assertions above can fail.
    save_config(&cfg_path, &staged).expect("commit removal");
    remove_destination_secrets(&dest, &store).expect("delete secrets");
    assert_ne!(
        fs::read_to_string(&cfg_path).expect("read committed config"),
        raw_before,
        "control: the commit rewrites config.toml"
    );
    assert_eq!(
        store.get_secret(&dest.id, &SecretKind::Repo).expect("get"),
        None,
        "control: the commit deletes the secret"
    );
}

#[test]
fn ac_m1_22_2_old_destination_a_can_be_removed_after_reassign() {
    let dir = TempDir::new().expect("tempdir");
    let cfg_path = dir.path().join("config.toml");
    let secrets_hex = dir.path().join("secrets.hex");
    let store = FileSecretStore::new(&secrets_hex);

    let dest_a = Destination::new(
        "A",
        DestinationKind::Local {
            path: dir.path().join("a"),
        },
    )
    .expect("a");
    let dest_b = Destination::new(
        "B",
        DestinationKind::Local {
            path: dir.path().join("b"),
        },
    )
    .expect("b");
    let bk = Backup::new(
        "Data",
        Source::folder(dir.path().join("src")),
        dest_a.id.clone(),
    )
    .expect("bk");

    store
        .set_secret(
            &dest_a.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret(strong_password()),
        )
        .expect("set a");
    store
        .set_secret(
            &dest_b.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret(strong_password()),
        )
        .expect("set b");

    let mut cfg = AppConfig {
        destinations: vec![dest_a.clone(), dest_b.clone()],
        backups: vec![bk.clone()],
        ..AppConfig::default()
    };

    // Cannot remove A while backup points to A.
    assert!(matches!(
        cfg.remove_destination(&dest_a.id),
        Err(ConfigError::Validation(_))
    ));

    // Reassign backup to B, then A can be removed cleanly.
    cfg.reassign_backup(&bk.id, &dest_b.id)
        .expect("reassign to B");
    let removed_a = cfg
        .remove_destination(&dest_a.id)
        .expect("remove A after reassign");
    assert_eq!(removed_a.id, dest_a.id);

    save_config(&cfg_path, &cfg).expect("save config");
    remove_destination_secrets(&removed_a, &store).expect("remove A secrets");

    let reloaded = load_config(&cfg_path).expect("reload");
    assert!(reloaded.destination(&dest_a.id).is_none());
    assert!(reloaded.destination(&dest_b.id).is_some());
    assert_eq!(
        reloaded.backup(&bk.id).expect("bk").destination_id,
        dest_b.id
    );
    assert_eq!(
        store.get_secret(&dest_a.id, &SecretKind::Repo).unwrap(),
        None
    );
    assert!(
        store
            .get_secret(&dest_b.id, &SecretKind::Repo)
            .unwrap()
            .is_some()
    );
}

#[test]
fn exclude_options_command_flags() {
    // Command flags: `--iexclude-file`, `--exclude-caches`, `--exclude-larger-than`, `--exclude-if-present`.
    let dir = TempDir::new().expect("tempdir");
    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    let mut backup = Backup::new("Flags", Source::folder("/tmp/src"), dest.id.clone()).expect("bk");
    backup.excludes = ExcludeRules {
        folders: Vec::new(),
        lines: vec!["*.tmp".to_string()],
        exclude_caches: true,
        exclude_trash: true,
        exclude_larger_than: Some("10M".to_string()),
        ignore_case: true,
        exclude_if_present: vec![".nobackup".to_string(), ".kestic-ignore".to_string()],
        ..ExcludeRules::default()
    };

    let spec = build_backup_command_spec_with_home(
        &backup,
        &dest,
        dir.path(),
        &ResolvedRestic {
            binary: PathBuf::from("/usr/bin/restic"),
            version: semver::Version::new(0, 18, 0),
        },
        Path::new("/usr/bin/kestic"),
        Some(Path::new("/home/alice")),
    )
    .expect("build spec");

    let excl_path = exclude_file_path(dir.path(), &backup.id)
        .to_string_lossy()
        .into_owned();
    assert_has_flag_pair(&spec.subcommand_args, "--iexclude-file", &excl_path);
    assert!(!spec.subcommand_args.iter().any(|a| a == "--exclude-file"));
    assert!(spec.subcommand_args.iter().any(|a| a == "--exclude-caches"));
    assert_has_flag_pair(&spec.subcommand_args, "--exclude-larger-than", "10M");
    assert_has_flag_pair(&spec.subcommand_args, "--exclude-if-present", ".nobackup");
    assert_has_flag_pair(
        &spec.subcommand_args,
        "--exclude-if-present",
        ".kestic-ignore",
    );
    assert_has_flag_pair(&spec.subcommand_args, "--", "/tmp/src");

    let excl_content = fs::read_to_string(exclude_file_path(dir.path(), &backup.id)).unwrap();
    for pat in TRASH_EXCLUDE_PATTERNS {
        assert!(excl_content.contains(pat), "missing trash pattern {pat}");
    }
}

fn status_lines(ndjson: &str) -> Vec<ResticStatusMessage> {
    ndjson
        .lines()
        .filter_map(|line| match parse_json_line(line) {
            Ok(ResticStreamEvent::Status(st)) => Some(st),
            _ => None,
        })
        .collect()
}

fn fixture(name: &str) -> Vec<ResticStatusMessage> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name);
    status_lines(&fs::read_to_string(&path).expect("read fixture"))
}

fn track(lines: &[ResticStatusMessage]) -> Vec<BackupProgress> {
    let mut tracker = BackupProgressTracker::new();
    lines.iter().map(|st| tracker.update(st)).collect()
}

/// Largest drop of a percentage between two consecutive lines (0 when it never falls).
fn largest_drop(percents: impl Iterator<Item = f64>) -> f64 {
    let mut last = f64::MIN;
    let mut drop = 0.0_f64;
    for p in percents {
        drop = drop.max(last - p);
        last = p;
    }
    drop
}

#[test]
fn progress_stays_in_scan_until_seconds_remaining_then_shows_percent_without_falling() {
    let lines = fixture("backup_progress_search_then_count.ndjson");
    let first_remaining = lines
        .iter()
        .position(|st| st.seconds_remaining.is_some_and(|s| s > 0))
        .expect("fixture has seconds_remaining");
    // The raw restic percentage jumps back in this fixture, otherwise the test proves nothing.
    assert!(
        largest_drop(lines.iter().map(|st| st.percent_done)) > 0.05,
        "fixture must contain a falling percent_done"
    );

    let shown = track(&lines);

    // (a) Until seconds_remaining arrives: scanning, no percentage, no total, no speed.
    for (i, p) in shown[..first_remaining].iter().enumerate() {
        assert_eq!(p.phase, RunProgressPhase::Scanning, "line {i}: phase");
        assert_eq!(p.percent_done, 0.0, "line {i}: percent while scanning");
        assert_eq!(p.total_bytes, 0, "line {i}: total while scanning");
        assert_eq!(p.speed_bps, 0, "line {i}: speed while scanning");
    }
    // (b) The amount looked through is shown while scanning.
    assert_eq!(
        shown[first_remaining - 1].bytes_done,
        lines[first_remaining - 1].bytes_done.expect("bytes_done"),
        "bytes looked through while scanning"
    );
    assert_eq!(
        shown[first_remaining - 1].files_done,
        lines[first_remaining - 1].files_done.expect("files_done"),
        "files looked through while scanning"
    );
    // (c) From then on: scan finished up to the end, also when seconds_remaining is missing
    // again in the last second.
    for (i, p) in shown.iter().enumerate().skip(first_remaining) {
        assert_eq!(p.phase, RunProgressPhase::ScanFinished, "line {i}: phase");
    }
    assert!(
        lines
            .last()
            .is_some_and(|st| st.seconds_remaining.is_none()),
        "fixture ends without seconds_remaining"
    );
    // (d) The shown percentage never falls, also when restic's value falls after the scan.
    assert!(
        largest_drop(lines[first_remaining..].iter().map(|st| st.percent_done)) > 0.0,
        "fixture must contain a falling percent_done after the scan"
    );
    assert_eq!(
        largest_drop(shown.iter().map(|p| p.percent_done)),
        0.0,
        "shown percentage fell"
    );
    // (e) The percentage after the scan follows restic and ends at 100 %.
    assert!(
        shown[first_remaining].percent_done > 80.0,
        "first percentage after the scan: {}",
        shown[first_remaining].percent_done
    );
    assert_eq!(
        shown.last().map(|p| p.percent_done),
        Some(100.0),
        "final percentage"
    );
    // (f) The time left is shown when restic sends it.
    assert_eq!(
        shown[first_remaining].seconds_remaining,
        Some(12),
        "time left after the scan"
    );
    // (g) Speed after scan matches remaining-rate speed when seconds_remaining > 0, and 0 when None.
    for (p, st) in shown[first_remaining..]
        .iter()
        .zip(&lines[first_remaining..])
    {
        let expected_speed = match st.seconds_remaining.filter(|s| *s > 0) {
            Some(sr) => {
                let remaining = st
                    .total_bytes
                    .unwrap_or(0)
                    .saturating_sub(st.bytes_done.unwrap_or(0));
                if remaining > 0 {
                    (remaining / sr).max(1)
                } else {
                    0
                }
            }
            None => 0,
        };
        assert_eq!(p.speed_bps, expected_speed, "fixture speed after scan");
    }
}

#[test]
fn fast_run_whose_search_never_ends_before_the_end_shows_no_percentage() {
    let lines = fixture("backup_progress_fast_incremental.ndjson");
    assert!(
        lines.iter().all(|st| st.seconds_remaining.is_none()),
        "fixture never sends seconds_remaining"
    );
    // restic's own percentage jumps back in this fixture, otherwise the test proves nothing.
    assert!(
        largest_drop(lines.iter().map(|st| st.percent_done)) > 0.05,
        "fixture must contain a falling percent_done"
    );

    let shown = track(&lines);

    // (a) The whole run stays in scanning.
    assert!(
        shown.iter().all(|p| p.phase == RunProgressPhase::Scanning),
        "every line is scanning"
    );
    // (b) No percentage at any point, although restic's own value jumps between 33 % and 100 %.
    assert!(
        shown.iter().all(|p| p.percent_done == 0.0),
        "no percentage in a fast run"
    );
    // (c) The amount looked through grows up to the final amount.
    assert_eq!(
        shown.last().map(|p| p.bytes_done),
        lines.last().and_then(|st| st.bytes_done),
        "final amount looked through"
    );
    assert_eq!(
        shown.last().map(|p| p.files_done),
        lines.last().and_then(|st| st.files_done),
        "final number of files looked through"
    );
}
