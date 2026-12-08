// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Offscreen GUI smoke test that keeps the one exception of the smoke harness honest: Qt still
//! prints the line of its animation clock race that `SmokeOutcome::assert_passed` ignores.

use crate::common;

use kestic_test_support::gui::{QT_ANIMATION_DRIVER_RACE, SmokeFixture};

/// C2: the scene `m6-qt-animation-race` ends a QtCore animation and starts a QML `Timer` in
/// the same pass of the event loop: (a) the run passes the smoke check, and (b) Qt prints
/// [`QT_ANIMATION_DRIVER_RACE`] as a whole line of its stderr. When a Qt release no longer
/// prints it, (b) fails: remove the exception in `smoke_warnings` together with this test and
/// the scene.
#[test]
fn qt_still_prints_the_animation_driver_race_line() {
    let fx = SmokeFixture::new("qt-anim-race", common::latest_restic());
    let _daemon = fx.daemon("en");

    // (a) `run_returning_stderr` asserts the smoke check before it returns.
    let stderr = fx.ctx().run_returning_stderr(
        "m6-qt-animation-race",
        "wide",
        "en",
        "target/smoke-artifacts/m6-qt-animation-race-wide-en.png",
        &[],
        &[],
    );
    assert!(
        stderr.lines().any(|line| line == QT_ANIMATION_DRIVER_RACE),
        "(b) Qt no longer prints `{QT_ANIMATION_DRIVER_RACE}`; remove the exception in \
         `smoke_warnings`, this test and the scene. stderr:\n{stderr}"
    );
}
