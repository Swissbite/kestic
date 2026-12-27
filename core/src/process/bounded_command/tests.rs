// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

/// A helper that leaves a process holding its output pipes still ends at the time limit.
#[test]
fn output_within_ends_while_a_background_process_holds_the_pipes() {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "sleep 4 & echo done"]);
    let started = Instant::now();
    let result = output_within(cmd, Duration::from_millis(300));
    assert!(
        matches!(&result, Err(err) if err.kind() == std::io::ErrorKind::TimedOut),
        "{result:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
}

/// The background process that holds the pipes ends with the program's process group.
#[test]
fn the_background_process_ends_with_the_group() {
    let dir = tempfile::tempdir().expect("dir");
    let marker = dir.path().join("still-running");
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(format!(
        "(sleep 1; touch '{}') & echo started",
        marker.display()
    ));
    let result = output_within(cmd, Duration::from_millis(300));
    assert!(
        matches!(&result, Err(err) if err.kind() == std::io::ErrorKind::TimedOut),
        "{result:?}"
    );
    // quiet window: the background process would touch the marker after 1 s
    std::thread::sleep(Duration::from_millis(1500));
    assert!(
        !marker.exists(),
        "the background process outlived its group"
    );
}

/// Stdin reaches the program; output beyond the limit is cut.
#[test]
fn stdin_is_passed_and_output_is_capped() {
    let out = output_with_stdin(
        Command::new("cat"),
        Duration::from_secs(5),
        Some(b"host key\n"),
    )
    .expect("cat");
    assert_eq!(out.stdout, b"host key\n");
    let mut cmd = Command::new("head");
    cmd.args(["-c", "2000000", "/dev/zero"]);
    let out = output_within(cmd, Duration::from_secs(5)).expect("head");
    assert_eq!(u64::try_from(out.stdout.len()).ok(), Some(OUTPUT_LIMIT));
}

/// A program that ends without reading its stdin gives its own result, not a write error.
#[test]
fn a_program_that_ignores_stdin_gives_its_own_result() {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "echo refused >&2; exit 3"]);
    let input = vec![b'x'; 1 << 20];
    let out = output_with_stdin(cmd, Duration::from_secs(5), Some(&input)).expect("sh");
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(out.stderr, b"refused\n");
}
