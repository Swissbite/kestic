// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_core::keys::files::KeyFilesError;

/// A connection test whose restic did not answer within the limit reports «the server does
/// not respond», the code the GUI shows with its action.
#[test]
fn restic_that_does_not_answer_is_reported_as_not_responding() {
    let offers = Mutex::new(HostKeyOffers::default());
    let result = destination_error_result(
        DestinationError::NotResponding("restic did not finish within 15 s".to_string()),
        &kestic_core::clock::SystemClock,
        &offers,
    );
    assert!(!result.ok, "the test failed");
    assert_eq!(result.error_kind, Some(ConnectionTestCode::NotResponding));
}

/// AC-M6-02-9: a connection test without a usable `$XDG_RUNTIME_DIR` fails with a defined
/// code and names the cause, instead of passing the password through `/tmp`.
#[test]
fn ac_m6_02_9_connection_test_without_runtime_dir_is_a_defined_error() {
    let offers = Mutex::new(HostKeyOffers::default());
    let result = destination_error_result(
        DestinationError::PasswordFile(KeyFilesError::RuntimeDirMissing),
        &kestic_core::clock::SystemClock,
        &offers,
    );
    assert!(!result.ok, "(a) the test failed");
    assert_eq!(
        result.error_kind,
        Some(ConnectionTestCode::CommandFailed),
        "(b) defined code"
    );
    assert!(
        result.detail.contains("XDG_RUNTIME_DIR"),
        "(c) the detail names the cause: {}",
        result.detail
    );
}

/// AC-M6-20-2 (a): a name from `ssh -G` that cannot stand in `known_hosts`, an unquotable
/// `HOME`/`XDG_DATA_HOME` path and an `ssh -G` timeout each get their own code instead of
/// `command_failed` or `not_responding`; a server that does not answer the key scan stays
/// `not_responding`.
#[test]
fn ac_m6_20_2_ssh_problems_have_own_codes() {
    let clock = kestic_core::clock::SystemClock;
    let offers = Mutex::new(HostKeyOffers::default());
    let result = |err: HostKeyError| {
        destination_error_result(DestinationError::HostKeyCheck(err), &clock, &offers)
    };

    let name = result(HostKeyError::UnusableName("nas*.lan".to_string()));
    assert_eq!(
        name.error_kind,
        Some(ConnectionTestCode::UnusableSshName),
        "(a) unusable name"
    );
    assert_eq!(name.detail, "nas*.lan", "(a) the name is the detail");

    let path = result(HostKeyError::Paths(KnownHostsPathError::Unquotable(
        "/home/o'brien/.ssh/known_hosts".to_string(),
    )));
    assert_eq!(
        path.error_kind,
        Some(ConnectionTestCode::UnquotablePath),
        "(a) unquotable path"
    );
    assert_eq!(
        path.detail, "/home/o'brien/.ssh/known_hosts",
        "(a) the path is the detail"
    );

    let control = result(HostKeyError::Paths(KnownHostsPathError::Unquotable(
        "/tmp/a\nb/.ssh/known_hosts".to_string(),
    )));
    assert_eq!(
        control.error_kind,
        Some(ConnectionTestCode::UnquotablePath),
        "(a) unquotable path with control char"
    );
    assert!(
        !control.detail.chars().any(char::is_control),
        "control characters in unquotable path must be escaped: {:?}",
        control.detail
    );
    assert_eq!(
        control.detail, "/tmp/a\\nb/.ssh/known_hosts",
        "control char escaped while path stays readable"
    );

    let timeout = result(HostKeyError::ConfigNoAnswer { secs: 10 });
    assert_eq!(
        timeout.error_kind,
        Some(ConnectionTestCode::SshConfigTimeout),
        "(a) ssh -G timeout"
    );

    let scan = result(HostKeyError::NoAnswer {
        program: "ssh-keyscan".to_string(),
        secs: 10,
    });
    assert_eq!(
        scan.error_kind,
        Some(ConnectionTestCode::NotResponding),
        "a key scan without answer stays not_responding"
    );
}

/// AC-M6-20-3 (a), (b): ssh's line that the server refused the SFTP subsystem gives
/// `sftp_unavailable`, not `destination_unreachable`; other unreachable servers keep theirs.
#[test]
fn ac_m6_20_3_refused_subsystem_has_its_own_code() {
    let clock = kestic_core::clock::SystemClock;
    let offers = Mutex::new(HostKeyOffers::default());
    let refused = destination_error_result(
        DestinationError::Unreachable(
            "subprocess ssh: subsystem request failed on channel 0".to_string(),
        ),
        &clock,
        &offers,
    );
    assert_eq!(
        refused.error_kind,
        Some(ConnectionTestCode::SftpUnavailable),
        "(a)"
    );
    assert_eq!(
        refused.detail, "subprocess ssh: subsystem request failed on channel 0",
        "(a) detail is ssh's line without an unreachable prefix"
    );
    let unreachable = destination_error_result(
        DestinationError::Unreachable("dial tcp: connection refused".to_string()),
        &clock,
        &offers,
    );
    assert_eq!(
        unreachable.error_kind,
        Some(ConnectionTestCode::DestinationUnreachable),
        "(b) only the refused subsystem changes the code"
    );
}
