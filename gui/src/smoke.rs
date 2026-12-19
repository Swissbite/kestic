// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! CXX bridge to the offscreen QML smoke scenes (only built with the `test-harness` feature).

#[cxx::bridge]
pub(crate) mod ffi {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qqmlapplicationengine.h");
        type QQmlApplicationEngine = cxx_qt_lib::QQmlApplicationEngine;

        include!("src/smoke/smoke_helper.h");
        #[namespace = "kestic::smoke"]
        fn install_m1_smoke_check(
            engine: Pin<&mut QQmlApplicationEngine>,
            scenario: &str,
            screenshot_path: &str,
            layout_mode: &str,
            expected_lang: &str,
        );

        #[namespace = "kestic::smoke"]
        fn shutdown_smoke_engine(engine: Pin<&mut QQmlApplicationEngine>);
    }
}

/// Replaces the cached destination of `backup_id` with a removable `/media/...` drive and injects
/// a `DestinationUnreachable` snapshot response so the offscreen smoke test exercises AC-M7-701-2.
#[unsafe(no_mangle)]
pub extern "C" fn kestic_smoke_simulate_offline_drive(
    backup_id: *const std::ffi::c_char,
    drive_name: *const std::ffi::c_char,
) {
    use crate::backend::restore::restore_cache;
    use crate::state_cache::shared_state;
    use kestic_core::model::DestinationKind;
    use kestic_core::sync::LockUnpoisoned;
    use kestic_daemon::dbus_api::BackupSnapshotsDto;
    use kestic_i18n::codes::ErrorKind;
    use std::ffi::CStr;
    use std::path::PathBuf;

    // SAFETY: called from smoke_m7_701.cpp with valid null-terminated UTF-8 C strings.
    let backup_id = unsafe { CStr::from_ptr(backup_id) }
        .to_str()
        .expect("utf8 backup_id");
    // SAFETY: called from smoke_m7_701.cpp with valid null-terminated UTF-8 C strings.
    let drive_name = unsafe { CStr::from_ptr(drive_name) }
        .to_str()
        .expect("utf8 drive_name");

    {
        let mut guard = shared_state().lock_unpoisoned();
        let did = guard.state.as_ref().and_then(|s| {
            s.backups
                .iter()
                .find(|b| b.backup.id.as_str() == backup_id)
                .map(|b| b.backup.destination_id.clone())
        });
        if let (Some(did), Some(state)) = (did.as_ref(), guard.state.as_mut()) {
            let removable = DestinationKind::Local {
                path: PathBuf::from(format!("/media/user/{drive_name}/repo")),
            };
            for d in &mut state.destinations {
                if &d.destination.id == did {
                    d.destination.kind = removable.clone();
                    d.destination.name = drive_name.to_string();
                }
            }
            for d in &mut state.config.destinations {
                if &d.id == did {
                    d.kind = removable.clone();
                    d.name = drive_name.to_string();
                }
            }
        }
        guard.state_fetched = true;
    }
    {
        let mut cache = restore_cache().lock_unpoisoned();
        cache.backup_snapshots = Some((
            backup_id.to_string(),
            Ok(BackupSnapshotsDto {
                backup_id: backup_id.to_string(),
                current_destination_name: drive_name.to_string(),
                current_snapshots: Vec::new(),
                current_error: Some("destination unreachable".to_string()),
                current_error_kind: Some(ErrorKind::DestinationUnreachable),
                previous_destinations: Vec::new(),
            }),
        ));
        cache.snapshots_done = true;
    }
    crate::daemon_events::wake_gui();
}

/// Returns whether the background D-Bus signal listener has subscribed to `NameOwnerChanged`.
#[unsafe(no_mangle)]
pub extern "C" fn kestic_smoke_daemon_listening() -> bool {
    use crate::state_cache::shared_state;
    use kestic_core::sync::LockUnpoisoned;

    shared_state().lock_unpoisoned().listening
}
