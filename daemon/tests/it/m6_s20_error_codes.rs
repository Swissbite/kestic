// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S20 over D-Bus against an in-process daemon on an isolated session bus: a refused delete
//! of the app-managed restic gets its own error code.

use crate::common;

use common::m3::{M3Rig, assert_dbus_error_name, latest_variant};
use common::run_isolated_test;
use kestic_core::restic::install::{app_managed_binary, kestic_data_dir};
use kestic_i18n::codes::ServiceErrorCode;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use zbus::DBusError;

/// A daemon without scheduler and system monitors on the latest test restic as custom source.
fn rig(root: &Path, base: &str) -> M3Rig {
    common::rigs::start_on_request_rig(root, &latest_variant(), base, |_| {})
}

/// AC-M6-20-1 (a): the app-managed restic lies in a folder the daemon may not write to
/// (`0555`, and non-searchable `0444`) and is not the restic in use; `RemoveAppManagedRestic`
/// answers with the error name `NotWritable` and the folder as detail instead of `Internal`, and
/// the binary stays.
#[test]
fn ac_m6_20_1_refused_delete_has_its_own_error() {
    run_isolated_test(
        "ac_m6_20_1_refused_delete_has_its_own_error",
        "KESTIC_M6_20_1_INNER",
        |root| {
            let dir = kestic_data_dir(
                std::env::var_os("HOME").as_deref(),
                std::env::var_os("XDG_DATA_HOME").as_deref(),
            )
            .expect("data dir");
            fs::create_dir_all(&dir).expect("data dir");
            let app = app_managed_binary(&dir);
            kestic_test_support::release_mock::write_restic_stand_in(&app, "0.19.1");
            let rig = rig(root, "M6S20A");
            for mode in [0o555u32, 0o444u32] {
                fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).expect("chmod dir");

                let refused = rig.daemon.client.remove_app_managed_restic();
                fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("chmod 0755");
                let err = refused.expect_err("the folder is not writable");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.NotWritable");
                let err = kestic_daemon::dbus_api::KesticDbusError::from(err);
                assert_eq!(
                    err.code(),
                    ServiceErrorCode::NotWritable,
                    "(a) mode {mode:#o}: its own code"
                );
                assert_ne!(
                    err.code(),
                    ServiceErrorCode::Internal,
                    "(a) mode {mode:#o}: not Internal"
                );
                assert_eq!(
                    err.description(),
                    Some(dir.to_string_lossy().as_ref()),
                    "(a) mode {mode:#o}: the folder is the detail"
                );
                assert!(app.exists(), "mode {mode:#o}: the binary is still there");
            }
            rig.daemon.stop();
        },
    );
}
