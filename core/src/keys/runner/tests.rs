// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{StepAccess, run_step};
use crate::destination::credentials::BackendCredentials;
use crate::model::{Destination, DestinationKind};
use crate::restic::ResticCommandSpec;
use kestic_test_support::process::is_process_alive;
use kestic_test_support::tools::write_executable;
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

/// AC-M6-06-10 (fast write-refusal abort): when a key step prints a write-refusal retry error
/// and exits immediately while a child in its process group still holds stderr open, `run_step`
/// still kills the group and finishes without waiting out `OUTPUT_DRAIN`.
#[test]
fn run_step_kills_group_on_fast_write_refusal_exit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let holder_pid_file = dir.path().join("holder.pid");
    let script = dir.path().join("fake-restic");
    write_executable(
        &script,
        &format!(
            "#!/bin/sh\n\
             sh -c 'echo $$ > \"{}\"; exec sleep 30' &\n\
             while [ ! -s \"{}\" ]; do sleep 0.01; done\n\
             echo 'Stat(<config/>) returned error, retrying after 1.0s: unexpected HTTP response (403): 403 Forbidden' >&2\n\
             exit 1\n",
            holder_pid_file.display(),
            holder_pid_file.display(),
        ),
    );
    let dest = Destination::new(
        "Ro",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    let mut spec = ResticCommandSpec::for_destination(
        &script,
        Path::new("/usr/bin/kestic"),
        &dest,
        vec!["key".to_string(), "add".to_string()],
    );
    spec.low_priority = false;
    let pw_file = dir.path().join("pw");
    fs::write(&pw_file, kestic_test_support::password::strong_password()).expect("write pw");

    let started = Instant::now();
    let out = run_step(
        &spec,
        StepAccess::File(&pw_file),
        &BackendCredentials::none(),
        Duration::from_secs(10),
        Duration::from_secs(1),
    )
    .expect("run_step");
    let elapsed = started.elapsed();

    assert_eq!(out.exit_code, Some(1), "child exit code preserved");
    assert!(
        elapsed < Duration::from_secs(3),
        "run_step did not stall on OUTPUT_DRAIN (took {elapsed:?})"
    );
    let holder_pid: u32 = fs::read_to_string(&holder_pid_file)
        .expect("holder pid")
        .trim()
        .parse()
        .expect("parse pid");
    wait_until_within(Duration::from_secs(5), "holder killed with group", || {
        !is_process_alive(holder_pid)
    });
}
