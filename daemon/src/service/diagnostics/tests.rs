// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_core::clock::{Clock, FakeClock};
use kestic_core::destination::generic::EnvVar;
use kestic_core::model::{Backup, CommandRecord, DestinationKind, Source};
use kestic_core::secrets::{InMemorySecretStore, SecretKind};
use std::path::PathBuf;
use time::macros::datetime;

/// AC-M7-425-2, AC-M7-425-3: `collect_all_secrets` aggregates env keys across all runs (even
/// older runs or configured destinations) and picks up non-keyword generic secret keys.
#[test]
fn ac_m7_425_2_collect_all_secrets_aggregates_all_runs_and_custom_keys() {
    let clock = FakeClock::new(datetime!(2026-12-09 16:00:00 UTC));
    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: PathBuf::from("/tmp/repo"),
        },
    )
    .expect("dest");
    let older_dest = Destination::new(
        "OldGeneric",
        DestinationKind::Generic {
            url: "rclone::sftp:/b".to_string(),
            env: vec![EnvVar {
                name: "CUSTOM_FIELD".to_string(),
                secret: true,
                value: None,
            }],
        },
    )
    .expect("old dest");
    let backup = Backup::new("Home", Source::folder("/home/a"), older_dest.id.clone()).expect("b");

    let mut old_run = Run::new_backup(&clock, &backup).expect("old run");
    old_run.push_command(CommandRecord {
        executable: "restic".to_string(),
        args: vec![],
        env_keys: vec![
            "RESTIC_PASSWORD_COMMAND".to_string(),
            "CUSTOM_FIELD".to_string(),
            "RESTIC_CUSTOM_TOKEN".to_string(),
        ],
        started_at: clock.now_utc(),
        duration_ms: 10,
        exit_code: 0,
    });
    old_run.finish_ok(&clock, Some(0)).expect("finish ok");

    let newer_empty_run = Run::new_backup(&clock, &backup).expect("new empty run");

    let store = InMemorySecretStore::new();
    store
        .set_secret(
            &older_dest.id,
            &SecretKind::generic_env("CUSTOM_FIELD").expect("valid var"),
            &SecretValue::from_str_secret("CustomNonKeywordSecret42"),
        )
        .expect("set generic secret");
    store
        .set_secret(
            &older_dest.id,
            &SecretKind::generic_env("RESTIC_CUSTOM_TOKEN").expect("valid var"),
            &SecretValue::from_str_secret("ResticCustomTokenSecret77"),
        )
        .expect("set custom restic secret");
    store
        .set_secret(
            &dest.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret("ConfiguredRepoSecret99"),
        )
        .expect("set repo secret");

    let probe = SecretStoreStatusDto {
        available: true,
        locked: false,
        detail: None,
    };
    let (secrets, summary) =
        collect_all_secrets(&[dest], &[newer_empty_run, old_run], &store, &probe);
    assert_eq!(summary, "unlocked");
    let raw_values: Vec<&str> = secrets.iter().filter_map(|s| s.as_str().ok()).collect();
    assert!(
        raw_values.contains(&"CustomNonKeywordSecret42"),
        "older run custom env secret must be collected even when newer run has no commands"
    );
    assert!(
        raw_values.contains(&"ResticCustomTokenSecret77"),
        "older run custom RESTIC_* generic env secret must be collected"
    );
    assert!(
        raw_values.contains(&"ConfiguredRepoSecret99"),
        "configured destination repo secret must be collected"
    );
}
