// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests for `daemon::dbus_api`: typed D-Bus error round-trips and secret-free parsing.

use super::*;
use kestic_i18n::codes::{BlockedReason, ServiceErrorCode};
use std::collections::HashSet;
use zbus::DBusError;

/// A malformed `backend_secrets_json` (an old GUI sent the REST password as a bare string)
/// is refused without quoting the value in the error.
#[test]
fn invalid_backend_secrets_error_does_not_quote_the_input() {
    for (input, value) in [
        ("\"hunter2-secret\"", "hunter2-secret"),
        ("{\"rest_password\": 4711}", "4711"),
    ] {
        let err = BackendSecrets::parse(input).expect_err("malformed input is refused");
        assert!(
            err.starts_with("invalid backend secrets JSON"),
            "the error says what failed"
        );
        assert!(!err.contains(value), "the error repeats the input");
    }
}

/// What a client receives for `err`: a `MethodError` with the error name and the message.
fn over_the_wire(err: &KesticDbusError) -> zbus::Error {
    let call = zbus::message::Message::method_call("/net/daester/Kestic", "Probe")
        .build(&())
        .expect("method call message");
    let reply = zbus::message::Message::error(&call.header(), err.name())
        .build(&(err.description().unwrap_or_default(),))
        .expect("error message");
    zbus::Error::MethodError(
        err.name().to_owned().into(),
        err.description().map(str::to_string),
        reply,
    )
}

fn every_named_variant() -> Vec<KesticDbusError> {
    let d = || "raw detail".to_string();
    vec![
        KesticDbusError::InvalidInput(d()),
        KesticDbusError::NotFound(d()),
        KesticDbusError::InUse(d()),
        KesticDbusError::ManualRunBlocked(d()),
        KesticDbusError::DestinationUnreachable(d()),
        KesticDbusError::WrongPassword(d()),
        KesticDbusError::AuthFailed(d()),
        KesticDbusError::SecretStoreLocked(d()),
        KesticDbusError::ResticUnavailable(d()),
        KesticDbusError::AlreadyRunning(d()),
        KesticDbusError::LockInUse(d()),
        KesticDbusError::DuplicateLocation(d()),
        KesticDbusError::HostKeyUnknown(d()),
        KesticDbusError::HostKeyChanged(d()),
        KesticDbusError::PreviewRequired(d()),
        KesticDbusError::RestoreRunning(d()),
        KesticDbusError::KeyFlowFailed(d()),
        KesticDbusError::Conflict(d()),
        KesticDbusError::NotWritable(d()),
        KesticDbusError::InvalidPassword(d()),
        KesticDbusError::ReadOnlyDestination(d()),
        KesticDbusError::FuseUnavailable(d()),
        KesticDbusError::MountBusy(d()),
        KesticDbusError::DriveBusy(d()),
        KesticDbusError::Internal(d()),
    ]
}

#[test]
fn every_dbus_error_round_trips_as_its_code() {
    let mut codes = HashSet::new();
    for err in every_named_variant() {
        let code = err.code();
        assert_eq!(
            err.name().as_str(),
            format!("net.daester.Kestic.Error.{code:?}"),
            "error name is the code"
        );
        let back = KesticDbusError::from(over_the_wire(&err));
        assert_eq!(back.code(), code, "{code:?} survives the D-Bus round trip");
        assert_eq!(
            back.description(),
            Some("raw detail"),
            "{code:?} keeps its raw detail"
        );
        codes.insert(code);
    }
    let transport = KesticDbusError::from(zbus::Error::Failure("no bus".to_string()));
    assert_eq!(transport.code(), ServiceErrorCode::DaemonUnreachable);
    codes.insert(transport.code());
    let all: HashSet<ServiceErrorCode> = ServiceErrorCode::ALL.into_iter().collect();
    assert_eq!(codes, all, "the variants cover every ServiceErrorCode");
}

#[test]
fn manual_run_blocked_carries_the_reason_code() {
    let err =
        KesticDbusError::ManualRunBlocked(BlockedReason::ConditionNotMet.as_str().to_string());
    let back = KesticDbusError::from(over_the_wire(&err));
    assert_eq!(back.blocked_reason(), Some(BlockedReason::ConditionNotMet));
    assert_eq!(
        KesticDbusError::Internal("x".to_string()).blocked_reason(),
        None
    );
}

/// Minimal section/comment-aware check that `.config/nextest.toml` configures `isolate-dbus`.
fn nextest_config_isolates_dbus(config: &str) -> bool {
    let mut section = "";
    let mut has_session = false;
    let mut has_system = false;
    let mut has_script_filter = false;
    let mut has_script_wrapper = false;
    for raw_line in config.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line;
            continue;
        }
        match section {
            "[scripts.wrapper.isolate-dbus]" => {
                if line.contains("\"DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent\"") {
                    has_session = true;
                }
                if line.contains("\"DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent\"") {
                    has_system = true;
                }
            }
            "[[profile.default.scripts]]" => {
                if line == "filter = \"kind(lib) | kind(bin)\"" {
                    has_script_filter = true;
                }
                if line == "run-wrapper = \"isolate-dbus\"" {
                    has_script_wrapper = true;
                }
            }
            _ => {}
        }
    }
    has_session && has_system && has_script_filter && has_script_wrapper
}

/// #847 (WP1a): `.config/nextest.toml` isolates all workspace unit tests (`kind(lib) | kind(bin)`)
/// from host session and system D-Bus buses without wrapping integration tests (`kind(test)`).
#[test]
fn unit_tests_run_with_isolated_dbus_addresses_under_nextest() {
    let config_path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.config/nextest.toml");
    let config = std::fs::read_to_string(&config_path).expect("read .config/nextest.toml");
    assert!(
        nextest_config_isolates_dbus(&config),
        ".config/nextest.toml must define [scripts.wrapper.isolate-dbus] with both /nonexistent D-Bus vars and bind it to kind(lib) | kind(bin) in [[profile.default.scripts]]"
    );
    let commented_out = config.replace(
        "run-wrapper = \"isolate-dbus\"",
        "# run-wrapper = \"isolate-dbus\"",
    );
    assert!(
        !nextest_config_isolates_dbus(&commented_out),
        "TOML check must reject a commented-out run-wrapper line"
    );
    if std::env::var_os("NEXTEST").is_some() {
        assert_eq!(
            std::env::var("DBUS_SESSION_BUS_ADDRESS").as_deref(),
            Ok("unix:path=/nonexistent"),
            "unit tests under nextest must receive isolated DBUS_SESSION_BUS_ADDRESS"
        );
        assert_eq!(
            std::env::var("DBUS_SYSTEM_BUS_ADDRESS").as_deref(),
            Ok("unix:path=/nonexistent"),
            "unit tests under nextest must receive isolated DBUS_SYSTEM_BUS_ADDRESS"
        );
    }
}
