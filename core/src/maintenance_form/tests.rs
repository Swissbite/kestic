// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::maintenance::PrunePreviewSummary;

fn schedule(json: &str) -> MaintenanceSchedule {
    serde_json::from_str(json).expect("maintenance json")
}

/// AC-M6-34-2 (a) and (c): loading a saved schedule gives the fields the QML showed
/// (`normalizeEntry`): a field the entry does not have offers the first Sunday at 12:00.
#[test]
fn ac_m6_34_2_maintenance_form_loads_like_former_qml() {
    let form = MaintenanceForm::from_schedule(&MaintenanceSchedule::default());
    assert_eq!(
        form.prune,
        MaintenanceEntryForm {
            kind: MaintenanceFormKind::Weekly,
            nth: NthWeekday::First,
            weekday: Weekday::Sunday,
            hour: 12,
            minute: 0
        },
        "(c) default clean up"
    );
    assert_eq!(
        form.check,
        MaintenanceEntryForm {
            kind: MaintenanceFormKind::Monthly,
            nth: NthWeekday::First,
            weekday: Weekday::Sunday,
            hour: 12,
            minute: 0
        },
        "(c) default verify"
    );

    let form = MaintenanceForm::from_schedule(&schedule(
        r#"{"prune":{"kind":"daily","hour":3,"minute":15},
            "check":{"kind":"manual_only"}}"#,
    ));
    assert_eq!(form.prune.kind, MaintenanceFormKind::Daily, "(c) daily");
    assert_eq!(
        (form.prune.hour, form.prune.minute),
        (3, 15),
        "(c) its time"
    );
    assert_eq!(form.prune.weekday, Weekday::Sunday, "(c) offers Sunday");
    assert_eq!(
        form.check.kind,
        MaintenanceFormKind::ManualOnly,
        "(c) manual"
    );
    assert_eq!(
        (form.check.hour, form.check.minute),
        (12, 0),
        "(c) offers 12:00"
    );
}

/// AC-M6-34-2 (a) and (c): the fields give the schedule the QML built (`buildEntryObj`), and
/// clean up and verify count as changed on their own.
#[test]
fn ac_m6_34_2_maintenance_form_state_detects_changes() {
    let saved = MaintenanceSchedule::default();
    let mut form = MaintenanceForm::from_schedule(&saved);
    let state = form.state(&saved);
    assert!(!state.dirty, "(c) unchanged");
    assert!(!state.prune_dirty, "(c) clean up unchanged");
    assert_eq!(state.maintenance, saved, "(a) same schedule");

    form.check.nth = NthWeekday::Last;
    let state = form.state(&saved);
    assert!(state.dirty, "(c) verify changed");
    assert!(!state.prune_dirty, "(c) clean up still unchanged");

    let mut form = MaintenanceForm::from_schedule(&saved);
    form.prune.kind = MaintenanceFormKind::Daily;
    form.prune.nth = NthWeekday::Third;
    let state = form.state(&saved);
    assert!(state.prune_dirty, "(c) clean up changed");
    assert_eq!(
        serde_json::to_value(&state.maintenance.prune).expect("json"),
        serde_json::json!({"kind": "daily", "hour": 12, "minute": 0}),
        "(c) daily drops weekday and nth"
    );

    form.prune.kind = MaintenanceFormKind::Weekly;
    form.prune.nth = NthWeekday::Third;
    assert!(
        !form.state(&saved).prune_dirty,
        "(c) a hidden nth of a weekly entry does not count"
    );

    let with_intervals = schedule(
        r#"{"prune":{"kind":"manual_only"},"check":{"kind":"manual_only"},
            "prune_interval_days":7,"check_interval_days":30}"#,
    );
    let state = MaintenanceForm::from_schedule(&with_intervals).state(&with_intervals);
    assert!(!state.dirty, "(c) legacy interval fields are ignored");
    let serialized = serde_json::to_value(&state.maintenance).expect("json");
    assert!(
        serialized.get("prune_interval_days").is_none()
            && serialized.get("check_interval_days").is_none(),
        "(c) the editor saves clean up and verify only: {serialized}"
    );
}

/// AC-M6-34-2 (a): the preview names only the size of restic's English summary line.
#[test]
fn ac_m6_34_2_prune_preview_freed_size() {
    let size = |line: &str| {
        PrunePreviewSummary {
            freed_summary: Some(line.to_string()),
            ..PrunePreviewSummary::default()
        }
        .freed_size()
    };
    assert_eq!(
        size("to delete: 12 packs (3.4 MiB)").as_deref(),
        Some("3.4 MiB"),
        "(a) packs and size"
    );
    assert_eq!(size("will remove 0 B").as_deref(), Some("0 B"), "(a) bytes");
    assert_eq!(
        size("unused size: 7GiB").as_deref(),
        Some("7GiB"),
        "(a) no blank"
    );
    assert_eq!(
        size("v1.2.3 TiB").as_deref(),
        Some("2.3 TiB"),
        "(a) the first number that has a unit"
    );
    assert_eq!(size("to delete: 3 packs").as_deref(), None, "(a) no size");
    assert_eq!(size("12  MiB").as_deref(), None, "(a) two blanks");
    assert_eq!(
        PrunePreviewSummary::default().freed_size(),
        None,
        "(a) no line"
    );
}

/// AC-632-1 (a): `freed_bytes` parses restic's binary size strings into bytes.
#[test]
fn ac_632_freed_bytes_parses_restic_sizes() {
    let bytes = |line: &str| {
        PrunePreviewSummary {
            freed_summary: Some(line.to_string()),
            ..PrunePreviewSummary::default()
        }
        .freed_bytes()
    };
    assert_eq!(bytes("will remove 0 B"), Some(0), "(a) zero bytes");
    assert_eq!(
        bytes("total prune: 4 blobs / 512 KiB"),
        Some(512 * 1024),
        "(a) KiB"
    );
    assert_eq!(
        bytes("to delete: 12 packs (1.3 MiB)"),
        Some(1_363_148),
        "(a) fractional MiB"
    );
    assert_eq!(
        bytes("unused size: 7GiB"),
        Some(7 * 1024 * 1024 * 1024),
        "(a) spaceless GiB"
    );
    assert_eq!(
        bytes("will remove 2 TiB"),
        Some(2 * 1024 * 1024 * 1024 * 1024),
        "(a) TiB"
    );
    assert_eq!(
        bytes("to delete: 12 Blocks (3.4 MiB)"),
        Some(3_565_158),
        "(a) ignore non-unit word starting with B"
    );
    assert_eq!(
        bytes("will remove -5 MiB"),
        None,
        "(a) reject negative size"
    );
    assert_eq!(
        bytes("will remove +5 MiB"),
        None,
        "(a) reject explicit plus size"
    );
    assert_eq!(
        bytes("will remove -5.5 MiB"),
        None,
        "(a) reject negative fractional size"
    );
    assert_eq!(
        bytes("to delete: 12 packs (.5 MiB)"),
        None,
        "(a) reject leading-dot size"
    );
    assert_eq!(
        bytes("unused size: 1,000 GiB"),
        None,
        "(a) reject comma-grouped size"
    );
    assert_eq!(
        bytes("to delete: 12 packs (1,234.5 MiB)"),
        None,
        "(a) reject comma-grouped fractional size"
    );
    assert_eq!(
        bytes("will remove 1e5 MiB"),
        None,
        "(a) reject scientific-notation size"
    );
    assert_eq!(
        bytes("will remove 1E5 MiB"),
        None,
        "(a) reject uppercase scientific-notation size"
    );
    assert_eq!(
        bytes("will remove 1e+5 MiB"),
        None,
        "(a) reject signed scientific-notation size"
    );
    assert_eq!(
        bytes("will remove 1e-5 MiB"),
        None,
        "(a) reject negative-exponent scientific-notation size"
    );
    assert_eq!(
        bytes("will remove 1.5e+5 MiB"),
        None,
        "(a) reject fractional scientific-notation size"
    );
    assert_eq!(
        bytes("will remove 1.e5 MiB"),
        None,
        "(a) reject dot-exponent size"
    );
    assert_eq!(bytes("rate 5 B/s"), None, "(a) reject rate unit B/s");
    assert_eq!(
        bytes("will remove 5 BiB"),
        None,
        "(a) reject unknown unit BiB"
    );
    assert_eq!(
        bytes("will remove 5 B_foo"),
        None,
        "(a) reject trailing underscore"
    );
    assert_eq!(
        bytes("will remove 5 B-tree"),
        None,
        "(a) reject trailing hyphen"
    );
    assert_eq!(
        bytes("unused size: 1'234.5 MiB"),
        None,
        "(a) reject apostrophe-grouped size"
    );
    assert_eq!(
        bytes("unused size: 1_000 GiB"),
        None,
        "(a) reject underscore-grouped size"
    );
    assert_eq!(
        bytes("will remove 0x10 B"),
        None,
        "(a) reject hex-prefixed size"
    );
    assert_eq!(bytes("will remove 1/2 MiB"), None, "(a) reject ratio size");
    assert_eq!(
        bytes("to delete: 12 packs (1.2345678901 MiB)"),
        Some(1_294_538),
        "(a) truncate >9 fractional digits instead of failing"
    );
    assert_eq!(bytes("to delete: 3 packs"), None, "(a) no size");
    assert_eq!(
        PrunePreviewSummary::default().freed_bytes(),
        None,
        "(a) no line"
    );
}
