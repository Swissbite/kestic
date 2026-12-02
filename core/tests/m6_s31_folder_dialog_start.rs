// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S31 the folder the folder dialogs open at: the current value of the field, else the home
//! folder (`AC-M6-31-1`, `AC-M6-31-2`; the GUI smoke in `daemon/tests/m6_s31_gui_smoke.rs`
//! checks that the dialogs get it).

use kestic_core::destination::local::folder_dialog_start;
use std::fs;
use std::path::Path;

/// AC-M6-31-1 (a) and AC-M6-31-2 (a): an existing folder, e.g. the mount point of the chosen
/// drive, is where the dialog starts; blanks around the field value do not count.
#[test]
fn ac_m6_31_1_existing_folder_is_the_start() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mount = tmp.path().join("media").join("USB-Disk");
    fs::create_dir_all(&mount).expect("mkdir");
    let home = tmp.path().join("home");
    let expected = format!("file://{}", mount.display());
    assert_eq!(
        folder_dialog_start(&mount.to_string_lossy(), &home),
        expected
    );
    assert_eq!(
        folder_dialog_start(&format!("  {}  ", mount.display()), &home),
        expected,
        "blanks around the value"
    );
}

/// AC-M6-31-2 (a): without a value (empty or only blanks) or with a relative one, the dialog
/// starts in the home folder.
#[test]
fn ac_m6_31_2_no_value_starts_at_home() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).expect("mkdir");
    let expected = format!("file://{}", home.display());
    assert_eq!(folder_dialog_start("", &home), expected, "empty value");
    assert_eq!(folder_dialog_start("   ", &home), expected, "only blanks");
    assert_eq!(
        folder_dialog_start("backups/kestic", &home),
        expected,
        "relative value"
    );
}

/// AC-M6-31-2 (a): a home folder that is no absolute path would turn into a host name in the
/// URL (`file://home`); the dialog starts at the root folder instead.
#[test]
fn ac_m6_31_2_relative_home_starts_at_root() {
    assert_eq!(folder_dialog_start("", Path::new("home")), "file:///");
}

/// AC-M6-31-1 (a): a path that does not exist (yet), e.g. a repository folder still to be
/// created on the chosen drive, starts at its nearest existing parent folder, the drive.
#[test]
fn ac_m6_31_1_missing_folder_starts_at_existing_parent() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mount = tmp.path().join("USB-Disk");
    fs::create_dir_all(&mount).expect("mkdir");
    let missing = mount.join("Kestic").join("repo");
    assert_eq!(
        folder_dialog_start(&missing.to_string_lossy(), tmp.path()),
        format!("file://{}", mount.display())
    );
}

/// AC-M6-31-2 (a): a file is no folder; the dialog starts in the folder that holds it.
#[test]
fn ac_m6_31_2_file_starts_at_its_folder() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let file = tmp.path().join("notes.txt");
    fs::write(&file, "x").expect("write");
    assert_eq!(
        folder_dialog_start(&file.to_string_lossy(), &tmp.path().join("home")),
        format!("file://{}", tmp.path().display())
    );
}

/// AC-M6-31-2 (a): characters with a meaning in URLs (blank, `#`, `%`, `?`) and non-ASCII names
/// are percent-encoded, so the URL leads to the same folder.
#[test]
fn ac_m6_31_2_url_is_percent_encoded() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let folder = tmp.path().join("Fotos #1 100% ?ä");
    fs::create_dir_all(&folder).expect("mkdir");
    let url = folder_dialog_start(&folder.to_string_lossy(), tmp.path());
    assert_eq!(
        url,
        format!(
            "file://{}/Fotos%20%231%20100%25%20%3F%C3%A4",
            tmp.path().display()
        )
    );
}
