// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Child processes of a test that end with the test, also when it panics.

use crate::wait::try_poll_every;
use std::fs;
use std::io::Read;
use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// Owns a spawned child and kills and reaps it when dropped, so a panicking test leaves no
/// process behind. Derefs to the [`Child`] for `id`, `wait`, `stdin` and the like.
#[derive(Debug)]
pub struct KillOnDrop(Child);

impl KillOnDrop {
    /// Takes ownership of an already spawned `child`.
    pub fn new(child: Child) -> Self {
        Self(child)
    }

    /// Spawns `cmd`; fails the test naming `what` when that does not work.
    pub fn spawn(cmd: &mut Command, what: &str) -> Self {
        Self(
            cmd.spawn()
                .unwrap_or_else(|err| panic!("spawn {what}: {err}")),
        )
    }

    /// Reads the piped stderr to its end (the child closes it when it exits), then reaps the
    /// child; returns its exit status and stderr.
    pub fn wait_with_stderr(&mut self) -> (ExitStatus, String) {
        let mut stderr = String::new();
        self.0
            .stderr
            .take()
            .expect("stderr of the child is piped")
            .read_to_string(&mut stderr)
            .expect("read stderr of the child");
        (self.0.wait().expect("wait for the child"), stderr)
    }
}

impl Deref for KillOnDrop {
    type Target = Child;

    fn deref(&self) -> &Child {
        &self.0
    }
}

impl DerefMut for KillOnDrop {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        // A child that has already ended (or was waited for) fails to be killed harmlessly;
        // `wait` reaps it either way.
        self.0.kill().ok();
        self.0.wait().ok();
    }
}

/// Whether process `pid` has a handler for `SIGTERM` (`SigCgt` in `/proc/<pid>/status`); false
/// once the process is gone.
pub fn catches_sigterm(pid: u32) -> bool {
    const SIGTERM_BIT: u64 = 1 << (15 - 1);
    fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|status| {
            let mask = status.lines().find_map(|l| l.strip_prefix("SigCgt:"))?;
            u64::from_str_radix(mask.trim(), 16).ok()
        })
        .is_some_and(|mask| mask & SIGTERM_BIT != 0)
}

/// Whether process `pid` exists in `/proc` and is not a zombie (`Z`) or dead (`X`).
pub fn is_process_alive(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|stat| {
            stat.rsplit_once(')')
                .and_then(|(_, rest)| rest.split_whitespace().next())
                .map(|state| state != "Z" && state != "X")
        })
        .unwrap_or(false)
}

/// Resolves an unqualified or partially qualified test name to the exact test name expected by
/// `<test_exe> --exact` when tests live in submodules.
pub fn resolve_exact_test_name(exe: &Path, test_name: &str) -> String {
    let suffix = format!("::{test_name}");
    if let Some(current) = std::thread::current().name()
        && (current == test_name || current.ends_with(&suffix))
    {
        return current.to_owned();
    }
    let out = Command::new(exe)
        .args(["--list", "--format", "terse"])
        .output()
        .unwrap_or_else(|err| panic!("list tests in {}: {err}", exe.display()));
    assert!(
        out.status.success(),
        "listing tests in {} failed:\n{}",
        exe.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let matches: Vec<&str> = stdout
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .filter(|name| *name == test_name || name.ends_with(&suffix))
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "expected exactly 1 test matching `{test_name}` in {}, got {matches:?}",
        exe.display()
    );
    matches[0].to_owned()
}

/// Runs `body` inside its own test process (`<test_exe> <exact> --exact` with `inner_env=1`)
/// so tests that inspect or mutate process-global statics keep process isolation under `cargo test`.
pub fn run_in_isolated_process(test_name: &str, inner_env: &str, body: impl FnOnce()) {
    if std::env::var_os(inner_env).as_deref() == Some("1".as_ref()) {
        body();
        return;
    }
    let exe = std::env::current_exe().expect("current test executable");
    let exact = resolve_exact_test_name(&exe, test_name);
    let out = Command::new(&exe)
        .args([exact.as_str(), "--exact"])
        .env(inner_env, "1")
        .output()
        .unwrap_or_else(|err| panic!("spawn isolated process for `{test_name}`: {err}"));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "isolated process test `{test_name}` failed:\n{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Applies `set` and `remove` to the current process's environment when running inside a
/// single-test nextest process (`NEXTEST=1` and `NEXTEST_RUN_ID` set). Panics if called more
/// than once in the same process.
pub fn apply_isolated_env<K, V>(set: &[(K, V)], remove: &[&str])
where
    K: AsRef<std::ffi::OsStr>,
    V: AsRef<std::ffi::OsStr>,
{
    use std::sync::atomic::{AtomicBool, Ordering};
    static APPLIED: AtomicBool = AtomicBool::new(false);

    assert_eq!(
        std::env::var_os("NEXTEST").as_deref(),
        Some("1".as_ref()),
        "apply_isolated_env requires NEXTEST=1"
    );
    assert!(
        std::env::var_os("NEXTEST_RUN_ID").is_some_and(|v| !v.is_empty()),
        "apply_isolated_env requires NEXTEST_RUN_ID"
    );
    assert!(
        !APPLIED.swap(true, Ordering::SeqCst),
        "apply_isolated_env may only be called once per test process"
    );
    // SAFETY: Each nextest test runs in its own OS process; this is called once before any
    // background threads are spawned by the test body.
    unsafe {
        for key in remove {
            std::env::remove_var(key);
        }
        for (key, val) in set {
            std::env::set_var(key, val);
        }
    }
}

/// Output of a child run by [`output_within`].
pub struct LimitedOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
}

/// Runs `cmd` and collects its output; after `limit` the child and every process it started
/// (daemons, restic, test servers) are killed. The child stays in the test's process group, so
/// an interrupt or a timeout of nextest still reaches it.
pub fn output_within(mut cmd: Command, limit: Duration) -> LimitedOutput {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("run isolated test child");
    let read_all = |mut pipe: Box<dyn Read + Send>| {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut buf = Vec::new();
            // A read error only shortens the output shown in the failure message.
            pipe.read_to_end(&mut buf).ok();
            tx.send(buf).ok();
        });
        rx
    };
    let stdout_rx = read_all(Box::new(child.stdout.take().expect("child stdout")));
    let stderr_rx = read_all(Box::new(child.stderr.take().expect("child stderr")));

    let ended = try_poll_every(limit, Duration::from_millis(50), || {
        child.try_wait().expect("poll isolated test child")
    });
    let timed_out = ended.is_none();
    let status = ended.unwrap_or_else(|| {
        kill_descendants(child.id());
        // The child may have ended right now; `wait` reports its status either way.
        child.kill().ok();
        child.wait().expect("wait for killed isolated test child")
    });
    // A process the killed child started may still hold a pipe open; it is not waited for.
    let collect =
        |rx: mpsc::Receiver<Vec<u8>>| rx.recv_timeout(Duration::from_secs(5)).unwrap_or_default();
    LimitedOutput {
        status,
        stdout: collect(stdout_rx),
        stderr: collect(stderr_rx),
        timed_out,
    }
}

/// Kills every process below `root` (its children, their children, …) with `SIGKILL`.
fn kill_descendants(root: u32) {
    let parents: Vec<(u32, u32)> = fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
            let stat = fs::read_to_string(entry.path().join("stat")).ok()?;
            // `pid (comm) state ppid …`; `comm` may contain spaces and parentheses.
            let ppid = stat
                .rsplit_once(')')?
                .1
                .split_whitespace()
                .nth(1)?
                .parse()
                .ok()?;
            Some((pid, ppid))
        })
        .collect();
    let mut found = vec![root];
    let mut idx = 0;
    while idx < found.len() {
        let parent = found[idx];
        found.extend(
            parents
                .iter()
                .filter(|(_, pp)| *pp == parent)
                .map(|(pid, _)| *pid),
        );
        idx += 1;
    }
    let pids: Vec<String> = found[1..].iter().map(u32::to_string).collect();
    if !pids.is_empty() {
        // A process that ended in the meantime makes `kill` fail for that pid only.
        Command::new("kill").arg("-KILL").args(&pids).status().ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn resolve_exact_test_name_accepts_qualified_name_via_thread() {
        let exe = Path::new("/nonexistent/test-bin");
        assert_eq!(
            resolve_exact_test_name(
                exe,
                "process::tests::resolve_exact_test_name_accepts_qualified_name_via_thread"
            ),
            "process::tests::resolve_exact_test_name_accepts_qualified_name_via_thread"
        );
        assert_eq!(
            resolve_exact_test_name(
                exe,
                "tests::resolve_exact_test_name_accepts_qualified_name_via_thread"
            ),
            "process::tests::resolve_exact_test_name_accepts_qualified_name_via_thread"
        );
    }

    #[test]
    fn resolve_exact_test_name_uses_current_thread_when_matching() {
        let exe = Path::new("/nonexistent/test-bin");
        let resolved = resolve_exact_test_name(
            exe,
            "resolve_exact_test_name_uses_current_thread_when_matching",
        );
        assert_eq!(
            resolved,
            "process::tests::resolve_exact_test_name_uses_current_thread_when_matching"
        );
    }

    #[test]
    fn resolve_exact_test_name_lists_binary_when_thread_name_differs() {
        let exe = env::current_exe().expect("current test executable");
        let exe_for_partial = exe.clone();
        let handle = std::thread::Builder::new()
            .name("worker".to_owned())
            .spawn(move || {
                resolve_exact_test_name(
                    &exe,
                    "resolve_exact_test_name_lists_binary_when_thread_name_differs",
                )
            })
            .expect("spawn helper thread");
        let resolved = handle.join().expect("helper thread panicked");
        assert_eq!(
            resolved,
            "process::tests::resolve_exact_test_name_lists_binary_when_thread_name_differs"
        );

        let handle_partial = std::thread::Builder::new()
            .name("worker".to_owned())
            .spawn(move || {
                resolve_exact_test_name(
                    &exe_for_partial,
                    "tests::resolve_exact_test_name_lists_binary_when_thread_name_differs",
                )
            })
            .expect("spawn helper thread");
        assert_eq!(
            handle_partial.join().expect("helper thread panicked"),
            "process::tests::resolve_exact_test_name_lists_binary_when_thread_name_differs"
        );
    }

    #[test]
    fn apply_isolated_env_sets_and_removes_once_under_nextest() {
        const INNER: &str = "KESTIC_TEST_APPLY_ISOLATED_ENV_INNER";
        if env::var_os(INNER).as_deref() == Some("1".as_ref()) {
            apply_isolated_env(&[("KESTIC_UNIT_SET", "ok")], &["KESTIC_UNIT_REMOVE"]);
            assert_eq!(env::var("KESTIC_UNIT_SET").as_deref(), Ok("ok"));
            assert!(env::var_os("KESTIC_UNIT_REMOVE").is_none());
            return;
        }
        let exe = env::current_exe().expect("current test executable");
        let exact = resolve_exact_test_name(
            &exe,
            "process::tests::apply_isolated_env_sets_and_removes_once_under_nextest",
        );
        let out = Command::new(&exe)
            .args([exact.as_str(), "--exact"])
            .env(INNER, "1")
            .env("NEXTEST", "1")
            .env("NEXTEST_RUN_ID", "unit-test")
            .env("KESTIC_UNIT_REMOVE", "stale")
            .output()
            .expect("spawn isolated env unit test");
        assert!(
            out.status.success(),
            "apply_isolated_env unit test failed:\n{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
