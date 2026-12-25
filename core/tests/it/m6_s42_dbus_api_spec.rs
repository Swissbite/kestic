// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S42: the D-Bus spec describes the last successful run per backup.

use kestic_test_support::workspace::workspace_root;
use std::fs;

/// AC-M6-42-1 (c): `dbus-api.md` describes the field.
#[test]
fn ac_m6_42_1_c_dbus_api_documents_last_success() {
    let spec = fs::read_to_string(workspace_root().join("docs/spec/dbus-api.md"))
        .expect("read dbus-api.md");
    let line = spec
        .lines()
        .find(|l| l.contains("last_success_at_unix"))
        .expect("(c) dbus-api.md names last_success_at_unix");
    assert!(
        line.contains("Warning") && line.contains("Success"),
        "(c) the description names which runs count: {line}"
    );
}

/// AC-M6-42-1 (c), (d): `dbus-api.md` describes the field for a missing snapshot.
#[test]
fn ac_m6_42_1_c_dbus_api_documents_last_snapshot_missing() {
    let spec = fs::read_to_string(workspace_root().join("docs/spec/dbus-api.md"))
        .expect("read dbus-api.md");
    let line = spec
        .lines()
        .find(|l| l.contains("last_snapshot_missing"))
        .expect("(c) dbus-api.md names last_snapshot_missing");
    assert!(
        line.contains("ListBackupSnapshots") && line.contains("ListDestinationSnapshots"),
        "(d) the description names the lists that check it: {line}"
    );
}

/// AC-M9-155-4: `dbus-api.md` documents `errors` on `ActiveRunProgressDto` / `RunProgress`.
#[test]
fn ac_m9_155_4_dbus_api_spec_documents_active_run_errors() {
    let spec = fs::read_to_string(workspace_root().join("docs/spec/dbus-api.md"))
        .expect("read dbus-api.md");
    let line = spec
        .lines()
        .find(|l| l.starts_with("| `RunProgress` |"))
        .expect("AC-M9-155-4: dbus-api.md has RunProgress row");
    assert!(
        line.contains("`errors`"),
        "AC-M9-155-4: RunProgress row must name `errors`: {line}"
    );
}

/// AC-M9-706-6: approved spec updates document Trimmed Option A removable design.
#[test]
fn ac_m9_706_6_spec_documents_removable_design() {
    let root = workspace_root();
    let arch = fs::read_to_string(root.join("docs/spec/architecture.md")).expect("architecture");
    let domain = fs::read_to_string(root.join("docs/spec/domain-model.md")).expect("domain");
    let dbus = fs::read_to_string(root.join("docs/spec/dbus-api.md")).expect("dbus-api");
    let sched =
        fs::read_to_string(root.join("docs/spec/verhalten/zeitsteuerung.md")).expect("sched");

    assert!(arch.contains("fs_uuid") && arch.contains("mount_relative_path"));
    assert!(domain.contains("OnConnect") && domain.contains("last_connected_at_unix"));
    assert!(dbus.contains("last_connected_at_unix"));
    assert!(sched.contains("AC-M9-706-1") && sched.contains("AC-M9-706-6"));
}

/// AC-M9-707-4: spec documents safe-removal protection, `EjectDestination`, `DriveBusy`,
/// and the targeted F3 exception for removable drives.
#[test]
fn ac_m9_707_4_spec_documents_safe_removal_and_f3_exception() {
    let root = workspace_root();
    let dbus = fs::read_to_string(root.join("docs/spec/dbus-api.md")).expect("dbus-api");
    let ui_spec =
        fs::read_to_string(root.join("docs/spec/verhalten/oberflaeche.md")).expect("oberflaeche");
    let sched =
        fs::read_to_string(root.join("docs/spec/verhalten/zeitsteuerung.md")).expect("sched");
    let tray_ui = fs::read_to_string(root.join("docs/spec/ui/tray-und-benachrichtigungen.md"))
        .expect("tray-ui");
    let notifyrc = fs::read_to_string(root.join("packaging/kestic.notifyrc")).expect("notifyrc");

    assert!(
        dbus.contains("EjectDestination") && dbus.contains("net.daester.Kestic.Error.DriveBusy"),
        "dbus-api.md documents EjectDestination and DriveBusy"
    );
    assert!(
        ui_spec.contains("RemovableBackupFinished") && ui_spec.contains("AC-M9-707-2"),
        "oberflaeche.md documents F3 exception for removable drives"
    );
    assert!(
        sched.contains("AC-M9-707-1") && sched.contains("AC-M9-707-4"),
        "zeitsteuerung.md documents AC-M9-707-1..4"
    );
    assert!(
        tray_ui.contains("RemovableBackupFinished"),
        "tray-und-benachrichtigungen.md documents RemovableBackupFinished"
    );
    assert!(
        notifyrc.contains("[Event/RemovableBackupFinished]"),
        "kestic.notifyrc defines [Event/RemovableBackupFinished]"
    );
}

/// #766 Item 9: verify `SetRecoveryKitReminder` uses D-Bus signature `u`, `codes::EjectOutcome`
/// lists both wire codes, and `AC-M15-747-1` names `DestinationDetailPage` Maintenance section and
/// `"Apply Retention Now…"`.
#[test]
fn issue_766_item_9_spec_parity_checks() {
    let root = workspace_root();
    let dbus = fs::read_to_string(root.join("docs/spec/dbus-api.md")).expect("dbus-api");
    let ui_spec =
        fs::read_to_string(root.join("docs/spec/verhalten/oberflaeche.md")).expect("oberflaeche");

    let reminder_row = dbus
        .lines()
        .find(|l| l.starts_with("| `SetRecoveryKitReminder` |"))
        .expect("SetRecoveryKitReminder row");
    assert!(
        reminder_row.contains("(interval_months: u) -> ()"),
        "SetRecoveryKitReminder must document D-Bus signature `(interval_months: u) -> ()`: {reminder_row}"
    );

    let eject_code_row = dbus
        .lines()
        .find(|l| l.contains("codes::EjectOutcome"))
        .expect("codes::EjectOutcome row");
    assert!(
        eject_code_row.contains("`ejected`")
            && eject_code_row.contains("`unmounted_other_volumes_mounted`"),
        "codes::EjectOutcome row must list both wire codes: {eject_code_row}"
    );

    let ac_747 = ui_spec
        .lines()
        .find(|l| l.contains("**AC-M15-747-1**"))
        .expect("AC-M15-747-1 line");
    assert!(
        ac_747.contains("DestinationDetailPage")
            && ac_747.contains("Maintenance section")
            && ac_747.contains("Apply Retention Now…"),
        "AC-M15-747-1 must name DestinationDetailPage Maintenance section and Apply Retention Now…: {ac_747}"
    );
}
