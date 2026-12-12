// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{BoundedPipeReader, spawn_line_reader};
use crate::process::bounded_command::OUTPUT_LIMIT;
use std::io::Write;
use std::thread;
use std::time::{Duration, Instant};

fn deadline_in(duration: Duration) -> Instant {
    Instant::now()
        .checked_add(duration)
        .expect("test deadline overflow")
}

/// AC-M7-470-2 (a): BoundedPipeReader caps stored bytes at `limit` while sinking overflow so a
/// writer sending more than the pipe buffer + `limit` finishes without blocking or EPIPE.
#[test]
fn ac_m7_470_2_bounded_pipe_caps_and_sinks_overflow() {
    let (reader_end, mut writer_end) = std::io::pipe().expect("pipe");
    let total = usize::try_from(OUTPUT_LIMIT).expect("limit") + 16_384;
    let writer = thread::spawn(move || {
        let chunk = vec![b'x'; 8192];
        let mut remaining = total;
        while remaining > 0 {
            let n = remaining.min(chunk.len());
            writer_end.write_all(&chunk[..n]).expect("write chunk");
            remaining -= n;
        }
    });

    let pipe_reader = BoundedPipeReader::spawn(reader_end, Some(OUTPUT_LIMIT));
    let (bytes, timed_out) = pipe_reader.drain_bytes(deadline_in(Duration::from_secs(5)));
    writer.join().expect("writer must finish without EPIPE");

    assert!(!timed_out, "pipe closed cleanly before deadline");
    assert_eq!(
        u64::try_from(bytes.len()).ok(),
        Some(OUTPUT_LIMIT),
        "stored output must be capped at OUTPUT_LIMIT"
    );
}

/// AC-M7-470-2 (a): When a child holds the write end open past `deadline`, `drain_bytes` returns the
/// partial bytes already written and reports `timed_out == true`.
#[test]
fn ac_m7_470_2_bounded_pipe_deadline_returns_partial_bytes_and_timed_out() {
    let (reader_end, mut writer_end) = std::io::pipe().expect("pipe");
    writer_end.write_all(b"hello").expect("write partial");
    writer_end.flush().expect("flush");

    let pipe_reader = BoundedPipeReader::spawn(reader_end, Some(1024));
    let (bytes, timed_out) = pipe_reader.drain_bytes(deadline_in(Duration::from_millis(80)));
    drop(writer_end);

    assert!(timed_out, "open writer past deadline must report timeout");
    assert_eq!(bytes, b"hello", "partial bytes must be preserved");
}

/// AC-M7-470-2 (a): `spawn_line_reader` preserves non-UTF-8 lines within the limit and sinks
/// overflow without blocking the writer.
#[test]
fn ac_m7_470_2_line_reader_handles_non_utf8_and_limit() {
    let (reader_end, mut writer_end) = std::io::pipe().expect("pipe");
    let writer = thread::spawn(move || {
        writer_end
            .write_all(b"first \xff line\nsecond\n")
            .expect("write initial");
        let overflow = vec![b'z'; 16_384];
        writer_end.write_all(&overflow).expect("write overflow");
        writer_end.write_all(b"\ntrailing\n").expect("write tail");
    });

    let rx = spawn_line_reader(reader_end, 25);
    let lines: Vec<Vec<u8>> = rx.into_iter().collect();
    writer.join().expect("writer must drain cleanly");

    assert_eq!(lines.len(), 3, "bounded lines before cap must arrive");
    assert_eq!(lines[0], b"first \xff line");
    assert_eq!(lines[1], b"second");
    assert_eq!(lines[2].len(), 5, "third line truncated at 25-byte limit");
}

/// AC-M7-470-2 (a): `spawn_lines_with` invokes the line callback for each line and `drain_utf8_lossy`
/// returns the collected output without synthesizing a missing trailing newline.
#[test]
fn ac_m7_470_2_lines_with_invokes_callback_and_collects() {
    use std::sync::{Arc, Mutex};

    let (reader_end, mut writer_end) = std::io::pipe().expect("pipe");
    writer_end
        .write_all(b"alpha\nbeta \xff\n")
        .expect("write lines");
    drop(writer_end);

    let seen: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_cb = Arc::clone(&seen);
    let pipe_reader = BoundedPipeReader::spawn_lines_with(reader_end, 1024, move |line| {
        seen_cb.lock().expect("lock").push(line.to_vec());
    });
    let text = pipe_reader.drain_utf8_lossy(deadline_in(Duration::from_secs(2)));

    let captured = seen.lock().expect("lock");
    assert_eq!(captured.len(), 2);
    assert_eq!(captured[0], b"alpha");
    assert_eq!(captured[1], b"beta \xff");
    assert!(text.contains("alpha\n"));
    assert!(text.contains("beta \u{FFFD}\n"));

    let (no_nl_read, mut no_nl_write) = std::io::pipe().expect("pipe");
    no_nl_write.write_all(b"abc").expect("write");
    drop(no_nl_write);
    let no_nl = BoundedPipeReader::spawn_lines_with(no_nl_read, 1024, |_| {});
    assert_eq!(no_nl.wait_bytes(), b"abc");
}

/// AC-M7-470-2 (a): `spawn_lines_with` strictly caps buffered bytes at `limit` (even without a
/// trailing `\n`) and sinks overflow so a large writer finishes without blocking or EPIPE.
#[test]
fn ac_m7_470_2_lines_with_caps_at_limit_without_newline_and_sinks_overflow() {
    let (reader_end, mut writer_end) = std::io::pipe().expect("pipe");
    let total = usize::try_from(OUTPUT_LIMIT).expect("limit") + 16_384;
    let writer = thread::spawn(move || {
        let chunk = vec![b'y'; 8192];
        let mut remaining = total;
        while remaining > 0 {
            let n = remaining.min(chunk.len());
            writer_end.write_all(&chunk[..n]).expect("write chunk");
            remaining -= n;
        }
    });

    let pipe_reader = BoundedPipeReader::spawn_lines_with(reader_end, 1024, |_| {});
    let (bytes, timed_out) = pipe_reader.drain_bytes(deadline_in(Duration::from_secs(5)));
    writer.join().expect("writer must drain cleanly");

    assert!(!timed_out, "pipe closed cleanly before deadline");
    assert_eq!(
        bytes.len(),
        1024,
        "buffer must not exceed limit even when line lacks trailing newline"
    );

    let (flag_read, mut flag_write) = std::io::pipe().expect("pipe");
    let flag_writer = thread::spawn(move || {
        flag_write.write_all(&[b'm'; 64]).expect("write 64B");
    });
    let flag_reader = BoundedPipeReader::spawn_lines_with(flag_read, 16, |_| {});
    flag_writer.join().expect("writer finished");
    kestic_test_support::wait::wait_until_within(
        Duration::from_secs(2),
        "spawn_lines_with sets hit_limit",
        || flag_reader.hit_limit(),
    );
    assert!(
        flag_reader.hit_limit(),
        "spawn_lines_with must set hit_limit"
    );
    let (flag_bytes, flag_timed_out) = flag_reader.drain_bytes(deadline_in(Duration::from_secs(5)));
    assert!(!flag_timed_out);
    assert_eq!(flag_bytes.len(), 16);
}

/// AC-M7-470-2 (a): `spawn_lines_with` exposes partial bytes written without `\n` when
/// `drain_bytes` hits its deadline, and handles `limit == 0` accurately for overflow vs EOF.
#[test]
fn ac_m7_470_2_lines_with_partial_bytes_before_deadline_and_zero_limit() {
    let (part_read, mut part_write) = std::io::pipe().expect("pipe");
    part_write.write_all(b"partial").expect("write partial");
    part_write.flush().expect("flush");

    let part_reader = BoundedPipeReader::spawn_lines_with(part_read, 1024, |_| {});
    let (part_bytes, part_timed_out) =
        part_reader.drain_bytes(deadline_in(Duration::from_millis(80)));
    drop(part_write);
    assert!(part_timed_out, "open writer past deadline must time out");
    assert_eq!(
        part_bytes, b"partial",
        "partial bytes without newline must survive drain deadline"
    );

    let (empty_read, empty_write) = std::io::pipe().expect("pipe");
    drop(empty_write);
    let empty_zero = BoundedPipeReader::spawn_lines_with(empty_read, 0, |_| {});
    assert!(!empty_zero.hit_limit());
    let (empty_bytes, empty_to) = empty_zero.drain_bytes(deadline_in(Duration::from_secs(2)));
    assert!(!empty_to);
    assert!(empty_bytes.is_empty());

    let (non_empty_read, mut non_empty_write) = std::io::pipe().expect("pipe");
    non_empty_write.write_all(b"overflow").expect("write");
    drop(non_empty_write);
    let non_empty_zero = BoundedPipeReader::spawn_lines_with(non_empty_read, 0, |_| {});
    kestic_test_support::wait::wait_until_within(
        Duration::from_secs(2),
        "zero-limit overflow sets hit_limit",
        || non_empty_zero.hit_limit(),
    );
    assert!(non_empty_zero.hit_limit());
    let (overflow_bytes, overflow_to) =
        non_empty_zero.drain_bytes(deadline_in(Duration::from_secs(2)));
    assert!(!overflow_to);
    assert!(overflow_bytes.is_empty());
}
