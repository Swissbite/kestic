// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::model::DestinationKind;
use crate::mount::{FakeMountInspector, FakeMountState};
use time::Duration;

fn dt(unix: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(unix).expect("valid timestamp")
}

/// AC-M9-706-1 (b): legacy removable mount heuristic accepts only paths beneath a mounted label
/// directory and rejects bare `/media`, `/run/media`, and `/run/media/<user>`.
#[test]
fn ac_m9_706_1_legacy_removable_mount_path_heuristic() {
    assert!(!is_legacy_removable_mount_path(Path::new("/media")));
    assert!(!is_legacy_removable_mount_path(Path::new("/media/")));
    assert!(!is_legacy_removable_mount_path(Path::new("/run/media")));
    assert!(!is_legacy_removable_mount_path(Path::new(
        "/run/media/alice"
    )));
    assert!(!is_legacy_removable_mount_path(Path::new(
        "/run/media/alice/"
    )));
    assert!(!is_legacy_removable_mount_path(Path::new(
        "/run/media/alice/."
    )));
    assert!(!is_legacy_removable_mount_path(Path::new("/media/USB/..")));
    assert!(!is_legacy_removable_mount_path(Path::new(
        "/home/alice/backups"
    )));

    assert!(is_legacy_removable_mount_path(Path::new("/media/USB")));
    assert!(is_legacy_removable_mount_path(Path::new("/media/USB/repo")));
    assert!(is_legacy_removable_mount_path(Path::new(
        "/run/media/alice/USB"
    )));
    assert!(is_legacy_removable_mount_path(Path::new(
        "/run/media/alice/USB/repo"
    )));
}

/// AC-M9-706-1 (a): `strip_mount_relative_path` computes component-wise relative subpaths.
#[test]
fn ac_m9_706_1_strip_mount_relative_path() {
    assert_eq!(
        strip_mount_relative_path(
            Path::new("/run/media/alice/Drive"),
            Path::new("/run/media/alice/Drive")
        ),
        Some(PathBuf::new())
    );
    assert_eq!(
        strip_mount_relative_path(
            Path::new("/run/media/alice/Drive/kestic/repo"),
            Path::new("/run/media/alice/Drive")
        ),
        Some(PathBuf::from("kestic/repo"))
    );
    assert_eq!(
        strip_mount_relative_path(
            Path::new("/run/media/alice/Drive2/repo"),
            Path::new("/run/media/alice/Drive")
        ),
        None
    );
}

/// AC-M9-706-1 (a): `validate_removable_metadata` enforces invariants on kind, UUID, label, and
/// relative subpath.
#[test]
fn ac_m9_706_1_validate_removable_metadata() {
    let local = DestinationKind::Local {
        path: PathBuf::from("/media/USB/repo"),
    };
    let rest = DestinationKind::Rest {
        url: "https://example.com".to_string(),
        username: None,
    };

    assert!(validate_removable_metadata(&local, false, None, None, None).is_ok());
    assert!(
        validate_removable_metadata(
            &local,
            true,
            Some("uuid-1234"),
            Some("BackupUSB"),
            Some(Path::new("repo")),
        )
        .is_ok()
    );
    assert!(validate_removable_metadata(&rest, true, None, None, None).is_err());
    assert!(validate_removable_metadata(&rest, false, Some("uuid"), None, None).is_err());
    assert!(validate_removable_metadata(&local, true, Some("  "), None, None).is_err());
    assert!(validate_removable_metadata(&local, true, Some("u"), Some(" "), None).is_err());
    assert!(
        validate_removable_metadata(&local, true, Some("u"), None, Some(Path::new("/abs")))
            .is_err()
    );
    assert!(
        validate_removable_metadata(&local, true, Some("u"), None, Some(Path::new("../escape")))
            .is_err()
    );
}

/// AC-M9-706-3 (c): `unplugged_days`, `effective_unplugged_reminder_days`,
/// `unplugged_reminder_due`, and `should_send_unplugged_reminder` follow the 14d/7d policy.
#[test]
fn ac_m9_706_3_unplugged_reminder_helpers() {
    let now = dt(1_700_000_000);
    let fourteen_days_ago = now - Duration::days(14);
    let thirteen_days_ago = now - Duration::days(13);

    assert_eq!(effective_unplugged_reminder_days(None), 14);
    assert_eq!(effective_unplugged_reminder_days(Some(0)), 1);
    assert_eq!(effective_unplugged_reminder_days(Some(21)), 21);

    assert_eq!(
        unplugged_days(false, false, Some(fourteen_days_ago), now),
        None
    );
    assert_eq!(
        unplugged_days(true, true, Some(fourteen_days_ago), now),
        None
    );
    assert_eq!(unplugged_days(true, false, None, now), None);
    assert_eq!(
        unplugged_days(true, false, Some(fourteen_days_ago), now),
        Some(14)
    );
    assert_eq!(
        unplugged_days(true, false, Some(now + Duration::days(2)), now),
        None
    );

    let scheduled = Schedule::Daily {
        time: crate::schedule::TimeOfDay::NOON,
    };
    assert_eq!(
        unplugged_reminder_due(
            &scheduled,
            false,
            true,
            false,
            Some(thirteen_days_ago),
            14,
            now
        ),
        None
    );
    assert_eq!(
        unplugged_reminder_due(
            &scheduled,
            false,
            true,
            false,
            Some(fourteen_days_ago),
            14,
            now
        ),
        Some(14)
    );
    assert_eq!(
        unplugged_reminder_due(
            &scheduled,
            true,
            true,
            false,
            Some(fourteen_days_ago),
            14,
            now
        ),
        None
    );
    assert_eq!(
        unplugged_reminder_due(
            &Schedule::ManualOnly,
            false,
            true,
            false,
            Some(fourteen_days_ago),
            14,
            now
        ),
        None
    );
    assert_eq!(
        unplugged_reminder_due(
            &scheduled,
            false,
            true,
            true,
            Some(fourteen_days_ago),
            14,
            now
        ),
        None
    );

    assert!(should_send_unplugged_reminder(None, now));
    assert!(!should_send_unplugged_reminder(
        Some(now - Duration::days(6)),
        now
    ));
    assert!(should_send_unplugged_reminder(
        Some(now - Duration::days(7)),
        now
    ));
}

/// AC-M9-706-2 (a), (b), (c) & AC-M9-706-4 (a): `Schedule::OnConnect` validation, TOML/JSON
/// round-trip, default `min_interval_hours = 24`, non-removable destination rejection, cooldown
/// helpers, and zero calendar slots.
#[test]
fn ac_m9_706_2_on_connect_schedule_validation_and_cooldown() {
    use crate::config::{AppConfig, parse_config_str};
    use crate::model::{Backup, Source};
    use crate::schedule::DEFAULT_ON_CONNECT_MIN_INTERVAL_HOURS;
    use crate::schedule::scheduler::{TimezoneSpec, backup_slots_between, next_backup_slots};

    assert!(
        Schedule::OnConnect {
            min_interval_hours: 0
        }
        .validate()
        .is_err()
    );
    assert!(
        Schedule::OnConnect {
            min_interval_hours: 721
        }
        .validate()
        .is_err()
    );
    assert!(
        Schedule::OnConnect {
            min_interval_hours: 1
        }
        .validate()
        .is_ok()
    );
    assert!(
        Schedule::OnConnect {
            min_interval_hours: 24
        }
        .validate()
        .is_ok()
    );
    assert!(
        Schedule::OnConnect {
            min_interval_hours: 720
        }
        .validate()
        .is_ok()
    );

    let from_json: Schedule = serde_json::from_str(r#"{"kind":"on_connect"}"#).expect("default");
    assert_eq!(
        from_json,
        Schedule::OnConnect {
            min_interval_hours: DEFAULT_ON_CONNECT_MIN_INTERVAL_HOURS
        }
    );

    let now = dt(1_700_000_000);
    let daily = Schedule::Daily {
        time: crate::schedule::TimeOfDay::NOON,
    };
    assert!(!on_connect_cooldown_elapsed(&daily, None, now));
    assert_eq!(on_connect_cooldown_remaining_secs(&daily, None, now), None);

    let on_connect = Schedule::OnConnect {
        min_interval_hours: 24,
    };
    assert!(on_connect_cooldown_elapsed(&on_connect, None, now));
    assert_eq!(
        on_connect_cooldown_remaining_secs(&on_connect, None, now),
        None
    );
    assert!(!on_connect_cooldown_elapsed(
        &on_connect,
        Some(now - Duration::hours(23)),
        now
    ));
    assert_eq!(
        on_connect_cooldown_remaining_secs(&on_connect, Some(now - Duration::hours(23)), now),
        Some(3600)
    );
    assert!(on_connect_cooldown_elapsed(
        &on_connect,
        Some(now - Duration::hours(24)),
        now
    ));
    assert_eq!(
        on_connect_cooldown_remaining_secs(&on_connect, Some(now - Duration::hours(24)), now),
        None
    );

    // (c) Zero calendar slots.
    let tz = TimezoneSpec::Named("UTC".to_string());
    assert!(backup_slots_between(&on_connect, now, now + Duration::days(30), &tz).is_empty());
    assert!(next_backup_slots(&on_connect, now, 5, &tz).is_empty());

    // (b) Rejected on non-removable destinations, allowed on removable/legacy destinations.
    let mut cfg = AppConfig::default();
    let fixed_dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: PathBuf::from("/var/backups/repo"),
        },
    )
    .expect("dest");
    let mut usb_dest = Destination::new(
        "USB",
        DestinationKind::Local {
            path: PathBuf::from("/mnt/custom/repo"),
        },
    )
    .expect("usb");
    usb_dest.is_removable = true;
    usb_dest.fs_uuid = Some("uuid-usb-1".to_string());
    usb_dest.drive_label = Some("USB-1".to_string());
    usb_dest.mount_relative_path = Some(PathBuf::from("repo"));

    let mut b_fixed = Backup::new(
        "Fixed",
        Source::folder("/home/alice/docs"),
        fixed_dest.id.clone(),
    )
    .expect("backup");
    b_fixed.schedule = on_connect.clone();
    b_fixed.unplugged_reminder_days = Some(14);
    cfg.destinations.push(fixed_dest.clone());
    cfg.backups.push(b_fixed.clone());
    assert!(
        cfg.validate().is_err(),
        "(b) OnConnect rejected on fixed local destination"
    );

    cfg.destinations = vec![usb_dest.clone()];
    cfg.backups[0].destination_id = usb_dest.id.clone();
    assert!(
        cfg.validate().is_ok(),
        "(b) OnConnect allowed on removable destination"
    );

    // TOML round-trip preserves removable metadata, OnConnect, and unplugged_reminder_days.
    let rendered = toml::to_string_pretty(&cfg).expect("toml");
    let reparsed = parse_config_str(&rendered).expect("reparse");
    assert!(reparsed.destinations[0].is_removable);
    assert_eq!(
        reparsed.destinations[0].fs_uuid.as_deref(),
        Some("uuid-usb-1")
    );
    assert_eq!(
        reparsed.destinations[0].drive_label.as_deref(),
        Some("USB-1")
    );
    assert_eq!(
        reparsed.destinations[0].mount_relative_path.as_deref(),
        Some(Path::new("repo"))
    );
    assert_eq!(reparsed.backups[0].schedule, on_connect);
    assert_eq!(reparsed.backups[0].unplugged_reminder_days, Some(14));

    // Invalid unplugged_reminder_days bounds rejected.
    let mut bad_reminder = b_fixed;
    bad_reminder.destination_id = usb_dest.id;
    bad_reminder.unplugged_reminder_days = Some(0);
    assert!(bad_reminder.validate().is_err());
    bad_reminder.unplugged_reminder_days = Some(366);
    assert!(bad_reminder.validate().is_err());
    bad_reminder.unplugged_reminder_days = Some(1);
    assert!(bad_reminder.validate().is_ok());
    bad_reminder.unplugged_reminder_days = Some(365);
    assert!(bad_reminder.validate().is_ok());

    // Reassigning an OnConnect backup onto a non-removable destination is rejected.
    cfg.destinations.push(fixed_dest.clone());
    let b_id = cfg.backups[0].id.clone();
    assert!(cfg.reassign_backup(&b_id, &fixed_dest.id).is_err());
}

/// AC-M9-706-4 (a), (b): `resolve_removable_destination_mount` handles untracked destinations,
/// matching mounts, shifted mountpoints, unplugged drives, and UUID mismatches.
#[test]
fn ac_m9_706_4_resolve_removable_destination_mount_cases() {
    let mut dest = Destination::new(
        "USB",
        DestinationKind::Local {
            path: PathBuf::from("/run/media/alice/Drive/kestic"),
        },
    )
    .expect("dest");
    let inspector = FakeMountInspector::new(FakeMountState::default());

    assert_eq!(
        resolve_removable_destination_mount(&dest, Some(&[]), &inspector),
        RemovableMountResolution::NotTrackedByUuid
    );

    dest.is_removable = true;
    dest.fs_uuid = Some("uuid-orig".to_string());
    dest.mount_relative_path = Some(PathBuf::from("kestic"));

    // Unplugged.
    assert_eq!(
        resolve_removable_destination_mount(&dest, Some(&[]), &inspector),
        RemovableMountResolution::Unplugged
    );

    // Exact match.
    let same_drive = MountedRemovableDrive {
        fs_uuid: "uuid-orig".to_string(),
        mount_point: PathBuf::from("/run/media/alice/Drive"),
        label: "Drive".to_string(),
    };
    assert_eq!(
        resolve_removable_destination_mount(&dest, Some(&[same_drive]), &inspector),
        RemovableMountResolution::Matched {
            effective_path: PathBuf::from("/run/media/alice/Drive/kestic"),
            mount_point: PathBuf::from("/run/media/alice/Drive"),
            label: "Drive".to_string(),
            shifted: false,
        }
    );

    // Shifted mountpoint (/Drive -> /Drive1).
    let shifted_drive = MountedRemovableDrive {
        fs_uuid: "uuid-orig".to_string(),
        mount_point: PathBuf::from("/run/media/alice/Drive1"),
        label: "Drive".to_string(),
    };
    assert_eq!(
        resolve_removable_destination_mount(&dest, Some(&[shifted_drive]), &inspector),
        RemovableMountResolution::Matched {
            effective_path: PathBuf::from("/run/media/alice/Drive1/kestic"),
            mount_point: PathBuf::from("/run/media/alice/Drive1"),
            label: "Drive".to_string(),
            shifted: true,
        }
    );

    // Replaced/reformatted drive at same mountpoint (UUID mismatch).
    let wrong_drive = MountedRemovableDrive {
        fs_uuid: "uuid-other".to_string(),
        mount_point: PathBuf::from("/run/media/alice/Drive"),
        label: "Other".to_string(),
    };
    assert_eq!(
        resolve_removable_destination_mount(&dest, Some(&[wrong_drive]), &inspector),
        RemovableMountResolution::UuidMismatch {
            found_uuid: "uuid-other".to_string(),
            found_label: "Other".to_string(),
            mount_point: PathBuf::from("/run/media/alice/Drive"),
        }
    );

    // UDisks2 unavailable + root-only mountinfo: fails closed as Unplugged (never NotTrackedByUuid).
    let root_only = FakeMountInspector::new(FakeMountState {
        mountinfo: "20 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n".to_string(),
        device_uuids: Default::default(),
        empty_dirs: Default::default(),
    });
    assert_eq!(
        resolve_removable_destination_mount(&dest, None, &root_only),
        RemovableMountResolution::Unplugged
    );
}

/// AC-M9-706-3 (b): `RunHistory` persists and reloads both `last_connected_at` and
/// `last_unplugged_reminded_at` across database reopen.
#[test]
fn ac_m9_706_3_run_history_persists_last_connected_and_reminded() {
    use crate::model::DestinationId;
    use crate::run::history::{DestinationMaintenanceState, RunHistory};

    let tmp = tempfile::tempdir().expect("tempdir");
    let dest_id = DestinationId::parse("destaaaa").expect("id");
    let connected = dt(1_700_000_100);
    let reminded = dt(1_700_500_200);

    {
        let history = RunHistory::open(tmp.path()).expect("open");
        let state = DestinationMaintenanceState {
            last_connected_at: Some(connected),
            last_unplugged_reminded_at: Some(reminded),
            ..DestinationMaintenanceState::default()
        };
        history
            .upsert_destination_maintenance_state(&dest_id, &state)
            .expect("upsert");
    }

    let reopened = RunHistory::open(tmp.path()).expect("reopen");
    let loaded = reopened
        .get_destination_maintenance_state(&dest_id)
        .expect("get");
    assert_eq!(loaded.last_connected_at, Some(connected));
    assert_eq!(loaded.last_unplugged_reminded_at, Some(reminded));
}
