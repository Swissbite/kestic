// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

/// The startup line names (a) version, (b) build commit and (c) PID, so the journal shows
/// which build runs after a package update restarted the daemon with the same PID.
#[test]
fn startup_line_names_version_and_build_commit() {
    let line = startup_line(&daemon_log_label("0.1.0", "a561018-dirty"), 4242);
    assert!(
        line.starts_with("kestic-daemon 0.1.0 "),
        "(a) version: {line}"
    );
    assert!(line.contains(" (a561018-dirty): "), "(b) commit: {line}");
    assert!(line.ends_with(": started (pid 4242)"), "(c) pid: {line}");
}
