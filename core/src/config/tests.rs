// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::os::unix::fs::symlink;

fn v3_app_managed() -> AppConfig {
    AppConfig {
        config_version: 3,
        restic_provider: ResticProvider::AppManaged,
        ..AppConfig::default()
    }
}

/// AC-M5-07-10 (Q5 on the halt issue): the own binary through a linked data folder stays
/// app-managed also when it is not installed; a relative legacy path stays app-managed; a
/// binary elsewhere becomes a custom path.
#[test]
fn ac_m5_07_10_legacy_app_managed_path_through_links_and_relative() {
    let dir = tempfile::tempdir().expect("dir");
    let real = dir.path().join("real");
    fs::create_dir_all(real.join("kestic")).expect("data dir");
    let link = dir.path().join("link");
    symlink(&real, &link).expect("symlink");
    let own = real.join("kestic").join("restic");
    let migrated = |legacy: &str| {
        let mut config = v3_app_managed();
        migrate(&mut config, Some(PathBuf::from(legacy)), Some(&own));
        config.restic_provider
    };

    let through_link = link.join("kestic").join("restic");
    assert!(!through_link.exists(), "no binary installed");
    assert_eq!(
        migrated(&through_link.to_string_lossy()),
        ResticProvider::AppManaged,
        "linked data folder, no binary"
    );
    assert_eq!(
        migrated("kestic/restic"),
        ResticProvider::AppManaged,
        "relative legacy path"
    );
    assert_eq!(
        migrated("/opt/kestic/restic"),
        ResticProvider::Custom {
            path: PathBuf::from("/opt/kestic/restic")
        },
        "elsewhere"
    );
    let mut config = v3_app_managed();
    migrate(&mut config, Some(PathBuf::from("/opt/kestic/restic")), None);
    assert_eq!(
        config.restic_provider,
        ResticProvider::AppManaged,
        "own place unknown without a home folder"
    );
}

/// AC-M9-478-4 (a): default is 0 (Off), missing field in v4 TOML defaults to 0, only 0/6/12
/// pass validation, and config_version remains 4.
#[test]
fn ac_m9_478_4_recovery_kit_reminder_months_config_validation() {
    let cfg = AppConfig::default();
    assert_eq!(cfg.config_version, 4);
    assert_eq!(cfg.recovery_kit_reminder_months, 0);
    assert!(cfg.validate().is_ok());

    let parsed: AppConfig = toml::from_str("config_version = 4\n").expect("parse v4 config");
    assert_eq!(parsed.recovery_kit_reminder_months, 0);
    assert!(parsed.validate().is_ok());

    for ok_val in [0u32, 6, 12] {
        let c = AppConfig {
            recovery_kit_reminder_months: ok_val,
            ..AppConfig::default()
        };
        assert!(is_valid_recovery_kit_reminder_months(ok_val));
        assert!(c.validate().is_ok(), "interval {ok_val} must be accepted");
    }
    for bad_val in [1u32, 3, 9, 24, u32::MAX] {
        let c = AppConfig {
            recovery_kit_reminder_months: bad_val,
            ..AppConfig::default()
        };
        assert!(!is_valid_recovery_kit_reminder_months(bad_val));
        assert!(c.validate().is_err(), "interval {bad_val} must be rejected");
    }
}
