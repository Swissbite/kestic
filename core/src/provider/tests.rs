// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};

fn write_version_script(path: &Path, version: &str) -> PathBuf {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(
        path,
        format!("#!/bin/sh\necho '{{\"message_type\":\"version\",\"version\":\"{version}\"}}'\n"),
    )
    .expect("write script");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    path.to_path_buf()
}

#[test]
fn from_search_path_ignores_system_path_when_override_is_empty() {
    let dir = tempfile::tempdir().expect("tempdir");
    let empty = dir.path().join("empty");
    std::fs::create_dir_all(&empty).expect("mkdir empty");
    let none = ResticLocations::from_search_path(Some(empty.as_os_str()));
    assert_eq!(none.system, None);
    let empty_str = ResticLocations::from_search_path(Some(std::ffi::OsStr::new("")));
    assert_eq!(empty_str.system, None);

    let populated = dir.path().join("bin");
    std::fs::create_dir_all(&populated).expect("mkdir bin");
    let restic = populated.join("restic");
    std::fs::write(&restic, "#!/bin/sh\nexit 0\n").expect("write restic");
    let mut perms = std::fs::metadata(&restic).expect("metadata").permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&restic, perms).expect("chmod");
    let found = ResticLocations::from_search_path(Some(populated.as_os_str()));
    assert_eq!(found.system, Some(restic));
}

#[test]
fn ac_m5_07_5_app_managed_active_source_and_switch_offer() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = write_version_script(&dir.path().join("data/restic"), "0.19.1");
    let own_system = write_version_script(&dir.path().join("bin/restic"), "0.18.1");
    let old_system = write_version_script(&dir.path().join("old/restic"), "0.16.4");
    let linked_system = dir.path().join("link/restic");
    std::fs::create_dir_all(linked_system.parent().expect("parent")).expect("mkdir");
    symlink(&app, &linked_system).expect("symlink");

    let at = |system: Option<&Path>| ResticLocations {
        system: system.map(Path::to_path_buf),
        app_managed: Some(app.clone()),
    };

    assert!(is_app_managed_active_source(
        &ResticProvider::AppManaged,
        &app,
        &at(Some(&own_system))
    ));
    assert!(is_app_managed_active_source(
        &ResticProvider::Automatic,
        &app,
        &at(None)
    ));
    assert!(is_app_managed_active_source(
        &ResticProvider::Automatic,
        &app,
        &at(Some(&old_system))
    ));
    assert!(is_app_managed_active_source(
        &ResticProvider::Automatic,
        &app,
        &at(Some(&linked_system))
    ));
    assert!(!is_app_managed_active_source(
        &ResticProvider::Automatic,
        &app,
        &at(Some(&own_system))
    ));
    assert!(is_app_managed_active_source(
        &ResticProvider::Custom {
            path: linked_system.clone()
        },
        &app,
        &at(None)
    ));
    assert!(!is_app_managed_active_source(
        &ResticProvider::System,
        &app,
        &at(Some(&own_system))
    ));
    assert!(is_app_managed_active_source(
        &ResticProvider::System,
        &app,
        &at(Some(&linked_system))
    ));

    let loc_both = at(Some(&own_system));
    let survey_both = ResticSurvey::probe(&loc_both);
    assert!(survey_both.offer_switch_to_system(&ResticProvider::AppManaged, &loc_both));
    assert!(!survey_both.offer_switch_to_system(&ResticProvider::Automatic, &loc_both));
    assert!(!survey_both.offer_switch_to_system(&ResticProvider::System, &loc_both));

    let loc_linked = at(Some(&linked_system));
    let survey_linked = ResticSurvey::probe(&loc_linked);
    assert!(!survey_linked.offer_switch_to_system(&ResticProvider::AppManaged, &loc_linked));

    let loc_old = at(Some(&old_system));
    let survey_old = ResticSurvey::probe(&loc_old);
    assert!(!survey_old.offer_switch_to_system(&ResticProvider::AppManaged, &loc_old));

    let loc_no_sys = at(None);
    let survey_no_sys = ResticSurvey::probe(&loc_no_sys);
    assert!(!survey_no_sys.offer_switch_to_system(&ResticProvider::AppManaged, &loc_no_sys));
}

#[test]
fn ac_m5_07_5_evaluate_restic_source_rules() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = write_version_script(&dir.path().join("data/restic"), "0.19.1");
    let own_system = write_version_script(&dir.path().join("bin/restic"), "0.18.1");
    let linked_system = dir.path().join("link/restic");
    std::fs::create_dir_all(linked_system.parent().expect("parent")).expect("mkdir");
    symlink(&app, &linked_system).expect("symlink");

    // Automatic using own system restic while app-managed exists -> offer remove.
    let eval = evaluate_restic_source(ResticSourceEvalInput {
        source: ResticSourceCode::Automatic,
        valid: true,
        error_kind: None,
        binary_path: Some(&own_system),
        app_managed_path: Some(&app),
        installing: false,
    });
    assert_eq!(eval.shown_binary, Some(own_system.as_path()));
    assert_eq!(eval.runs_app_managed, Some(false));
    assert!(!eval.uses_app_managed);
    assert!(eval.offer_remove);
    assert!(eval.app_managed_installed);

    // Installing suppresses offer_remove.
    let installing = evaluate_restic_source(ResticSourceEvalInput {
        source: ResticSourceCode::Automatic,
        valid: true,
        error_kind: None,
        binary_path: Some(&own_system),
        app_managed_path: Some(&app),
        installing: true,
    });
    assert!(!installing.offer_remove);

    // Symlinked system restic counts as app-managed.
    let linked = evaluate_restic_source(ResticSourceEvalInput {
        source: ResticSourceCode::Automatic,
        valid: true,
        error_kind: None,
        binary_path: Some(&linked_system),
        app_managed_path: Some(&app),
        installing: false,
    });
    assert_eq!(linked.runs_app_managed, Some(true));
    assert!(linked.uses_app_managed);
    assert!(!linked.offer_remove);

    // Automatic fallback to app-managed.
    let fallback = evaluate_restic_source(ResticSourceEvalInput {
        source: ResticSourceCode::Automatic,
        valid: true,
        error_kind: None,
        binary_path: Some(&app),
        app_managed_path: Some(&app),
        installing: false,
    });
    assert!(fallback.uses_app_managed);
    assert!(!fallback.offer_remove);

    // NotFound and InvalidCustomPath hide shown_binary.
    for code in [
        ResticStatusCode::NotFound,
        ResticStatusCode::InvalidCustomPath,
    ] {
        let hidden = evaluate_restic_source(ResticSourceEvalInput {
            source: ResticSourceCode::Custom,
            valid: false,
            error_kind: Some(code),
            binary_path: Some(&own_system),
            app_managed_path: Some(&app),
            installing: false,
        });
        assert_eq!(hidden.shown_binary, None);
        assert_eq!(hidden.runs_app_managed, None);
        assert!(!hidden.uses_app_managed);
        assert!(!hidden.offer_remove);
    }

    // TooOld and UnreadableVersion keep shown_binary visible, but uses_app_managed is false.
    for code in [
        ResticStatusCode::TooOld,
        ResticStatusCode::UnreadableVersion,
    ] {
        let shown = evaluate_restic_source(ResticSourceEvalInput {
            source: ResticSourceCode::Automatic,
            valid: false,
            error_kind: Some(code),
            binary_path: Some(&app),
            app_managed_path: Some(&app),
            installing: false,
        });
        assert_eq!(shown.shown_binary, Some(app.as_path()));
        assert_eq!(shown.runs_app_managed, Some(true));
        assert!(!shown.uses_app_managed);
        assert!(!shown.offer_remove);
    }
}
