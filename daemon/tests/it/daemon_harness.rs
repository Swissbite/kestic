// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Contract tests for the daemon integration test harness (`daemon/tests/it/common/`):
//! module size limits, SPDX headers, `TestDaemon::Drop` guard, and fast scheduler ticks.

use crate::common;
use common::daemon_rig::{
    DaemonRig, TEST_SCHEDULER_TICK_INTERVAL, TestDaemonOpts, TickClock, sandbox_run_config,
    spawn_test_daemon,
};
use common::fakes::StdFakes;
use common::isolation::{latest_variant, run_isolated_test};
use common::restic_spy::ResticWrapper;
use common::state_wait::{backup_summary, wait_for_state};
use kestic_core::model::{RunKind, RunStatus};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_daemon::service::DaemonRunConfig;
use kestic_test_support::wait::wait_until_within;
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use time::macros::datetime;
use zbus::{Connection, block_on};

fn bus_name_owned(conn: &Connection, bus_name: &str) -> bool {
    block_on(async {
        conn.call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &(bus_name,),
        )
        .await
        .ok()
        .and_then(|r| r.body().deserialize::<bool>().ok())
        .unwrap_or(false)
    })
}

fn strip_line_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_string = false;
    let mut escaped = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
        } else if b == b'"' {
            in_string = true;
        } else if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            return &line[..i];
        }
        i += 1;
    }
    line
}

fn is_forbidden_daemon_drop(line: &str) -> bool {
    let code = strip_line_comment(line).trim();
    code.contains("drop(daemon")
        || code.contains("drop(rig")
        || code.contains("drop(smoke_rig")
        || code.contains("drop(locked_daemon")
        || code.contains("drop(d_blk")
        || code.contains("drop(d_withdraw")
        || code.contains("drop(d_record")
}

fn check_no_forbidden_drops(it_dir: &Path) -> Vec<String> {
    let mut hits = Vec::new();
    for path in files_with_ext(it_dir, "rs") {
        let rel = path.strip_prefix(it_dir).unwrap_or(&path);
        if rel == Path::new("daemon_harness.rs") {
            continue;
        }
        let text = fs::read_to_string(&path).expect("read test file");
        for (idx, line) in text.lines().enumerate() {
            if is_forbidden_daemon_drop(line) {
                hits.push(format!("{}:{}: {}", rel.display(), idx + 1, line.trim()));
            }
        }
    }
    hits
}

/// #788-1 / #788-2: every file under `daemon/tests/it/common/` (including `fakes/`) is <= 750
/// lines with SPDX headers, `smoke_rig.rs` is deleted, and no integration test uses `drop(daemon)`
/// / `drop(rig)` on a `TestDaemon` handle.
#[test]
fn daemon_common_files_respect_750_line_budget() {
    let it_dir = workspace_root().join("daemon").join("tests").join("it");
    let common_dir = it_dir.join("common");
    assert!(
        !common_dir.join("smoke_rig.rs").exists(),
        "daemon/tests/it/common/smoke_rig.rs must be removed"
    );

    let files = files_with_ext(&common_dir, "rs");
    assert!(!files.is_empty(), "common/ contains Rust modules");
    for file in files {
        let text = fs::read_to_string(&file).expect("read common file");
        let lines = text.lines().count();
        assert!(
            lines <= 750,
            "{} has {lines} lines (limit 750)",
            file.display()
        );
        assert!(
            text.starts_with(concat!("// SPDX-", "FileCopyrightText:")),
            "{} missing SPDX-FileCopyrightText header",
            file.display()
        );
        assert!(
            text.contains(concat!("// SPDX-", "License-Identifier: GPL-3.0-or-later")),
            "{} missing SPDX-License-Identifier header",
            file.display()
        );
    }

    let drops = check_no_forbidden_drops(&it_dir);
    assert!(
        drops.is_empty(),
        "replace drop() on TestDaemon/DaemonRig with .stop():\n{}",
        drops.join("\n")
    );
}

/// #835: `check_no_forbidden_drops` walks nested subdirectories, excludes only top-level
/// `daemon_harness.rs`, reports relative paths, detects `drop(smoke_rig`, and ignores comments.
#[test]
fn check_no_forbidden_drops_scans_nested_subdirectories() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    fs::create_dir_all(root.join("keys")).expect("mkdir keys");
    fs::create_dir_all(root.join("sub")).expect("mkdir sub");
    fs::write(root.join("daemon_harness.rs"), "fn t() { drop(daemon); }\n")
        .expect("write top-level daemon_harness.rs");
    fs::write(root.join("keys/sample.rs"), "fn t() { drop(daemon); }\n")
        .expect("write keys/sample.rs");
    fs::write(
        root.join("sub/daemon_harness.rs"),
        "fn t() { drop(smoke_rig); }\n",
    )
    .expect("write sub/daemon_harness.rs");
    fs::write(
        root.join("keys/url.rs"),
        "fn u() { let _ = (\"http://127.0.0.1\", drop(daemon)); }\n",
    )
    .expect("write keys/url.rs");
    fs::write(
        root.join("keys/clean.rs"),
        "// drop(daemon);\nfn ok() { rig.daemon.stop(); // replaces drop(daemon)\n}\n",
    )
    .expect("write keys/clean.rs");

    let hits = check_no_forbidden_drops(root);
    assert_eq!(hits.len(), 3, "expected 3 hits, got: {hits:?}");
    assert!(
        hits.iter()
            .any(|h| h.contains("keys/sample.rs") && h.contains("drop(daemon);")),
        "missing keys/sample.rs hit in {hits:?}"
    );
    assert!(
        hits.iter()
            .any(|h| h.contains("sub/daemon_harness.rs") && h.contains("drop(smoke_rig);")),
        "missing sub/daemon_harness.rs hit in {hits:?}"
    );
    assert!(
        hits.iter()
            .any(|h| h.contains("keys/url.rs") && h.contains("drop(daemon)")),
        "missing keys/url.rs hit in {hits:?}"
    );
    assert!(
        !hits.iter().any(|h| h.contains("keys/clean.rs")),
        "comments must not trigger hits: {hits:?}"
    );
}

/// #788-2: `TestDaemon::Drop` cleanly stops, joins, and releases the bus name across normal drop,
/// unwinding drop (no double-panic), already-exited daemon, and active lingering run.
#[test]
fn test_daemon_drop_handles_normal_unwinding_exited_and_active_runs() {
    run_isolated_test(
        "test_daemon_drop_handles_normal_unwinding_exited_and_active_runs",
        "KESTIC_788_DROP_GUARD_INNER",
        |root| {
            let fakes = StdFakes::start();
            let variant = latest_variant();

            // (a) Normal drop without `.stop()` panics naming the bus and releases the bus name.
            let bus_a = "net.daester.Kestic.DropNormal";
            let res_a = catch_unwind(AssertUnwindSafe(|| {
                let _daemon = spawn_test_daemon(
                    root,
                    TestDaemonOpts::on_request("drop-normal", bus_a, &variant.bin),
                );
            }));
            let msg_a = res_a
                .expect_err("normal drop without stop() must panic")
                .downcast::<String>()
                .expect("panic message");
            assert!(
                msg_a.contains(bus_a),
                "(a) panic names bus `{bus_a}`: {msg_a}"
            );
            assert!(
                !bus_name_owned(&fakes.sni_conn, bus_a),
                "(a) bus name released on normal drop"
            );

            // (b) Unwinding drop preserves the original panic without double-panic abort.
            let bus_b = "net.daester.Kestic.DropUnwind";
            let res_b = catch_unwind(AssertUnwindSafe(|| {
                let _daemon = spawn_test_daemon(
                    root,
                    TestDaemonOpts::on_request("drop-unwind", bus_b, &variant.bin),
                );
                panic!("simulated");
            }));
            let msg_b = res_b
                .expect_err("simulated panic propagates")
                .downcast::<&str>()
                .expect("static panic message");
            assert_eq!(*msg_b, "simulated", "(b) original panic preserved");
            assert!(
                !bus_name_owned(&fakes.sni_conn, bus_b),
                "(b) bus name released on unwind drop"
            );

            // (c) Unstopped daemon with an active lingering backup shuts down within bounds.
            let bus_c = "net.daester.Kestic.DropLingering";
            let wrapper = ResticWrapper::create(&root.join("drop-linger/wrapper"), &variant.bin);
            wrapper.hold_lingering("backup", Some(Duration::from_millis(200)), false);
            let started = Instant::now();
            let res_c = catch_unwind(AssertUnwindSafe(|| {
                let rig = DaemonRig::start_on(
                    root,
                    &variant,
                    "drop-linger",
                    bus_c,
                    datetime!(2026-12-01 10:00:00 UTC),
                    |o| {
                        o.enable_scheduler = false;
                        o.enable_monitors = false;
                    },
                );
                let fx = rig.add_backup("Linger", |_| {});
                rig.daemon
                    .client
                    .start_backup(&fx.backup_id_str)
                    .expect("start lingering backup");
                wrapper.wait_for('P', "backup", 1, Duration::from_secs(10));
            }));
            assert!(
                res_c.is_err(),
                "(c) unstopped lingering daemon panics on drop"
            );
            assert!(
                started.elapsed() < Duration::from_secs(15),
                "(c) bounded cleanup time: {:?}",
                started.elapsed()
            );
            assert!(
                !bus_name_owned(&fakes.sni_conn, bus_c),
                "(c) bus name released"
            );
            for pid in wrapper.lingering_pids("backup") {
                wait_until_within(Duration::from_secs(5), "lingering pid exits", || {
                    !Path::new(&format!("/proc/{pid}")).exists()
                });
            }
        },
    );
}

/// #788-2: dropping an already-exited daemon (stopped via `stop_signal`) does not hang or
/// double-panic, and still flags the missing `.wait_stopped()`/`.stop()` call.
#[test]
fn test_daemon_drop_handles_already_exited_daemon() {
    run_isolated_test(
        "test_daemon_drop_handles_already_exited_daemon",
        "KESTIC_788_DROP_EXITED_INNER",
        |root| {
            let fakes = StdFakes::start();
            let variant = latest_variant();
            let bus = "net.daester.Kestic.DropExited";
            let stop_flag = Arc::new(AtomicBool::new(false));
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts {
                    stop_signal: Some(Arc::clone(&stop_flag)),
                    ..TestDaemonOpts::on_request("drop-exited", bus, &variant.bin)
                },
            );
            stop_flag.store(true, Ordering::SeqCst);
            wait_until_within(Duration::from_secs(5), "daemon exits on signal", || {
                !bus_name_owned(&fakes.sni_conn, bus)
            });
            let res = catch_unwind(AssertUnwindSafe(|| drop(daemon)));
            assert!(
                res.is_err(),
                "unjoined daemon still flags missing wait_stopped"
            );
            assert!(
                !bus_name_owned(&fakes.sni_conn, bus),
                "bus name remains released"
            );
        },
    );
}

/// #788-3: `sandbox_run_config` and `TestDaemonOpts::new` default to 100 ms ticks, and `TickClock`
/// accurately counts both 100 ms and sub-50 ms (10 ms) ticks via `scheduler_tick_counter`.
#[test]
fn test_daemon_fast_scheduler_tick_interval() {
    run_isolated_test(
        "test_daemon_fast_scheduler_tick_interval",
        "KESTIC_788_FAST_TICK_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();

            // (a) test defaults are 100 ms
            assert_eq!(
                sandbox_run_config(root).scheduler_tick_interval,
                TEST_SCHEDULER_TICK_INTERVAL
            );
            let opts = TestDaemonOpts::new(
                "tick-check",
                KESTIC_BUS_NAME,
                &variant.bin,
                Arc::new(common::daemon_rig::TickClock::new(
                    datetime!(2026-12-01 10:00:00 UTC),
                )),
            );
            assert_eq!(opts.scheduler_tick_interval, Duration::from_millis(100));

            // (b) default 100 ms ticks complete 5 ticks well under 3 s
            let rig = DaemonRig::start(
                root,
                &variant,
                "Tick100",
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_monitors = false,
            );
            let start = Instant::now();
            rig.clock.wait_ticks(5);
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "(b) 5 ticks at 100 ms took {:?}",
                start.elapsed()
            );
            rig.daemon.stop();

            // (c) custom 10 ms ticks (below legacy 50 ms TICK_GAP) complete without hanging
            let rig_fast = DaemonRig::start(
                root,
                &variant,
                "Tick10",
                datetime!(2026-12-01 10:00:00 UTC),
                |o| {
                    o.enable_monitors = false;
                    o.scheduler_tick_interval = Duration::from_millis(10);
                },
            );
            let fast_start = Instant::now();
            rig_fast.clock.wait_ticks(5);
            assert!(
                fast_start.elapsed() < Duration::from_secs(3),
                "(c) 5 ticks at 10 ms took {:?}",
                fast_start.elapsed()
            );
            rig_fast.daemon.stop();
        },
    );
}

/// #788-4: `TestDaemonOpts::new` keeps `enable_meta_snapshots = false` for transition parity,
/// while `TestDaemonOpts::with_meta_snapshots` matches `DaemonRunConfig::default()` (`true`) and
/// `DaemonRig::start_with_meta` writes a metadata snapshot for a newly added backup.
#[test]
fn test_daemon_meta_snapshots_parity_constructors() {
    run_isolated_test(
        "test_daemon_meta_snapshots_parity_constructors",
        "KESTIC_788_META_PARITY_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let clock = Arc::new(TickClock::new(datetime!(2026-12-01 10:00:00 UTC)));

            // (a) TestDaemonOpts::new keeps enable_meta_snapshots off during transition
            assert!(
                !TestDaemonOpts::new("meta-off", KESTIC_BUS_NAME, &variant.bin, clock.clone())
                    .enable_meta_snapshots,
                "(a) TestDaemonOpts::new defaults enable_meta_snapshots to false"
            );

            // (b) TestDaemonOpts::with_meta_snapshots matches DaemonRunConfig::default() (true)
            let prod_default = DaemonRunConfig::default().enable_meta_snapshots;
            assert!(
                prod_default,
                "(b) production DaemonRunConfig::default() enables metadata snapshots"
            );
            assert_eq!(
                TestDaemonOpts::with_meta_snapshots(
                    "meta-on",
                    KESTIC_BUS_NAME,
                    &variant.bin,
                    clock
                )
                .enable_meta_snapshots,
                prod_default,
                "(b) TestDaemonOpts::with_meta_snapshots matches production default"
            );

            // (c) DaemonRig::start_with_meta writes a metadata snapshot and clears meta_pending
            let rig = DaemonRig::start_with_meta(
                root,
                &variant,
                "MetaParity",
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_monitors = false,
            );
            let fx = rig.add_backup("MetaParity", |_| {});
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(20),
                "metadata snapshot written and finished ok",
                |s| {
                    !backup_summary(s, &fx.backup.id).meta_pending
                        && s.recent_runs.iter().any(|r| {
                            matches!(r.kind(), RunKind::Meta { backup_id: Some(b) } if b == fx.backup.id)
                                && r.status() == RunStatus::Ok
                        })
                },
            );
            let runs = rig.daemon.client.get_state().expect("GetState").recent_runs;
            assert!(
                runs.iter().any(|r| {
                    matches!(r.kind(), RunKind::Meta { backup_id: Some(b) } if b == fx.backup.id)
                        && r.status() == RunStatus::Ok
                }),
                "(c) RunKind::Meta run finished Ok for the new backup"
            );
            rig.daemon.stop();
        },
    );
}
