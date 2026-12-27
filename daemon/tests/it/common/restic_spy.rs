// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Restic spy wrappers (`ResticWrapper`, `logging_restic`), lock holders, and process signal
//! helpers for `daemon/tests/it/`.

use super::state_wait::{assert_dbus_error_name, dbus_error_kind};
use kestic_core::restic::quote_shell;
pub use kestic_test_support::process::KillOnDrop;
use kestic_test_support::tools::{find_lock_file, write_executable};
use kestic_test_support::wait::{try_poll_within, wait_until_within};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// One line of the restic wrapper call log.
#[derive(Debug, Clone)]
pub struct WrapperEntry {
    /// `S` = process start, `E` = process end (with exit code in `detail`), `T` = SIGTERM received,
    /// `L` = stopped while holding its lock (with the number of lock files in `detail`).
    pub kind: char,
    pub at_ms: u128,
    pub sub: String,
    pub detail: String,
}

/// Shell wrapper around the real restic binary that records start, end, and SIGTERM per call,
/// can hold `backup` runs until released (progress `25 %` is emitted while held) and can make a
/// subcommand fail with a given exit code and stderr.
pub struct ResticWrapper {
    pub path: PathBuf,
    pub log: PathBuf,
    /// Prefix of the per-subcommand hold markers (`<hold>.<subcommand>`).
    pub hold: PathBuf,
    /// Prefix of the per-subcommand failure markers (`<fail>.<subcommand>`).
    fail: PathBuf,
}

impl ResticWrapper {
    pub fn create(dir: &Path, real_restic: &Path) -> Self {
        fs::create_dir_all(dir).expect("mkdir wrapper dir");
        let path = dir.join("restic-wrapper.sh");
        let log = dir.join("restic-wrapper.log");
        let hold = dir.join("restic-wrapper.hold");
        let script = format!(
            r#"#!/bin/sh
REAL='{real}'
LOG='{log}'
HOLD='{hold}'
FAIL='{fail}'
now() {{ date +%s%3N; }}
sub=""
for a in "$@"; do
  case "$a" in
    backup|forget|prune|check|unlock|init|snapshots|stats|list|key|version|cat|ls|find|restore|mount|diff|copy|rewrite|tag|cache)
      sub="$a"; break;;
  esac
done
echo "S $(now) $sub $*" >> "$LOG"
if [ -n "$sub" ] && [ -f "$FAIL.$sub" ]; then
  code=$(cat "$FAIL.$sub")
  cat "$FAIL.$sub.stderr" >&2
  echo "E $(now) $sub $code" >> "$LOG"
  exit "$code"
fi
# A lingering call (see `hold_lingering`) logs its pid (`P`), may start a child that ignores
# SIGTERM and keeps stdout open (`C` with its pid), creates its lock marker and waits; on SIGTERM
# it logs `T`, then ends after the linger time (removing the marker) or never.
if [ -n "$sub" ] && [ -f "$HOLD.$sub.linger" ]; then
  linger=$(cat "$HOLD.$sub.linger")
  echo "P $(now) $sub $$" >> "$LOG"
  if [ -f "$HOLD.$sub.child" ]; then
    sh -c 'trap "" TERM; while :; do sleep 0.1; done' &
    echo "C $(now) $sub $!" >> "$LOG"
  fi
  touch "$HOLD.$sub.lockmark"
  if [ "$linger" = forever ]; then
    trap 'echo "T $(now) $sub SIGTERM" >> "$LOG"' TERM INT
  else
    trap 'echo "T $(now) $sub SIGTERM" >> "$LOG"; sleep "$linger"; rm -f "$HOLD.$sub.lockmark"; echo "E $(now) $sub 143" >> "$LOG"; exit 143' TERM INT
  fi
  while :; do sleep 0.1; done
fi
# A held call prints the repeated output, else the one-off output, else (backup) one progress line;
# a SIGTERM while it prints or waits is logged like one during the real call. A call held with
# its lock starts the real restic instead (below).
if [ -n "$sub" ] && [ -f "$HOLD.$sub" ] && [ ! -f "$HOLD.$sub.locked" ]; then
  trap 'if [ -f "$HOLD.$sub.sigterm_exit" ]; then [ -f "$HOLD.$sub.sigterm_stderr" ] && cat "$HOLD.$sub.sigterm_stderr" >&2; code=$(cat "$HOLD.$sub.sigterm_exit"); echo "T $(now) $sub SIGTERM" >> "$LOG"; echo "E $(now) $sub $code" >> "$LOG"; exit "$code"; fi; echo "T $(now) $sub SIGTERM" >> "$LOG"; echo "E $(now) $sub 143" >> "$LOG"; exit 143' TERM INT
  touch "$HOLD.$sub.armed"
  if [ -f "$HOLD.$sub.stderr" ]; then
    cat "$HOLD.$sub.stderr" >&2
  fi
  if [ -f "$HOLD.$sub.repeat" ]; then
    while [ -f "$HOLD.$sub" ] && cat "$HOLD.$sub.repeat" 2>/dev/null; do sleep 0.05; done
  elif [ -f "$HOLD.$sub.status" ]; then
    cat "$HOLD.$sub.status"
  elif [ "$sub" = "backup" ]; then
    printf '{{"message_type":"status","percent_done":0.25,"files_done":3,"bytes_done":1048576,"total_bytes":4194304,"seconds_elapsed":1,"seconds_remaining":30}}\n'
  fi
  while [ -f "$HOLD.$sub" ]; do
    if [ -f "$HOLD.$sub.next_status" ]; then
      cat "$HOLD.$sub.next_status"
      rm -f "$HOLD.$sub.next_status"
    fi
    sleep 0.05
  done
  trap - TERM INT
fi
# Held with its lock: once the real restic created a lock file in the folder named by the marker,
# it is stopped (logged as `L` with the number of lock files) until the hold ends, 60 s at most.
# restic writes a lock under a temporary name first; only the final, hex-named file counts.
locks=""
lock_files() {{ ls "$locks" 2>/dev/null | grep -E '^[0-9a-f]{{64}}$'; }}
if [ -n "$sub" ] && [ -f "$HOLD.$sub.locked" ]; then
  locks=$(cat "$HOLD.$sub.locked")
  before=$(lock_files)
fi
# A background job of a non-interactive shell reads /dev/null; the copy of stdin on fd 3 keeps the
# caller's stdin for `backup --stdin`.
exec 3<&0
"$REAL" "$@" 0<&3 3<&- &
pid=$!
stop=""
trap 'echo "T $(now) $sub SIGTERM" >> "$LOG"; stop=1; kill -TERM $pid 2>/dev/null; kill -CONT $pid 2>/dev/null' TERM INT
if [ -n "$locks" ]; then
  i=0
  while [ -z "$stop" ] && [ $i -lt 2000 ] && [ "$(lock_files)" = "$before" ]; do sleep 0.005; i=$((i+1)); done
  [ -z "$stop" ] && kill -STOP $pid 2>/dev/null
  echo "L $(now) $sub $(lock_files | wc -l)" >> "$LOG"
  i=0
  while [ -z "$stop" ] && [ -f "$HOLD.$sub" ] && [ $i -lt 600 ]; do sleep 0.1; i=$((i+1)); done
  kill -CONT $pid 2>/dev/null
fi
wait $pid
code=$?
if kill -0 $pid 2>/dev/null; then wait $pid; code=$?; fi
echo "E $(now) $sub $code" >> "$LOG"
exit $code
"#,
            real = real_restic.display(),
            log = log.display(),
            hold = hold.display(),
            fail = dir.join("restic-wrapper.fail").display(),
        );
        write_executable(&path, &script);
        fs::write(&log, "").expect("create wrapper log");
        let fail = dir.join("restic-wrapper.fail");
        Self {
            path,
            log,
            hold,
            fail,
        }
    }

    fn fail_marker(&self, sub: &str) -> PathBuf {
        PathBuf::from(format!("{}.{sub}", self.fail.display()))
    }

    /// Makes every subsequent call of restic subcommand `sub` print `stderr` and exit with
    /// `code` without touching the repository, until [`Self::clear_fail`].
    pub fn fail(&self, sub: &str, code: i32, stderr: &str) {
        fs::write(
            PathBuf::from(format!("{}.stderr", self.fail_marker(sub).display())),
            format!("{stderr}\n"),
        )
        .expect("write failure stderr");
        fs::write(self.fail_marker(sub), code.to_string()).expect("write failure marker");
    }

    /// Lets calls of restic subcommand `sub` run normally again.
    pub fn clear_fail(&self, sub: &str) {
        fs::remove_file(self.fail_marker(sub)).expect("remove failure marker");
    }

    /// Makes a held call of `sub` print `stderr` and exit with `code` when it receives `SIGTERM`,
    /// until [`Self::release`].
    pub fn fail_on_sigterm(&self, sub: &str, code: i32, stderr: &str) {
        fs::write(
            PathBuf::from(format!("{}.{sub}.sigterm_stderr", self.hold.display())),
            format!("{stderr}\n"),
        )
        .expect("write sigterm stderr");
        fs::write(
            PathBuf::from(format!("{}.{sub}.sigterm_exit", self.hold.display())),
            code.to_string(),
        )
        .expect("write sigterm exit");
    }

    fn hold_marker(&self, sub: &str) -> PathBuf {
        PathBuf::from(format!("{}.{sub}", self.hold.display()))
    }

    pub fn hold_armed_marker(&self, sub: &str) -> PathBuf {
        PathBuf::from(format!("{}.{sub}.armed", self.hold.display()))
    }

    /// Makes every subsequent call of restic subcommand `sub` block until [`Self::release`]
    /// (a held `backup` additionally reports 25 % progress after the search for files).
    pub fn hold(&self, sub: &str) {
        let _ = fs::remove_file(self.hold_armed_marker(sub));
        fs::write(self.hold_marker(sub), b"1").expect("create hold marker");
    }

    /// Like [`Self::hold`], but a held call first prints `ndjson` (restic `--json` lines)
    /// instead of the default progress line.
    pub fn hold_with_output(&self, sub: &str, ndjson: &str) {
        fs::write(
            PathBuf::from(format!("{}.{sub}.status", self.hold.display())),
            ndjson,
        )
        .expect("write held output");
        self.hold(sub);
    }

    /// Like [`Self::hold_with_output`], and also writes `stderr_ndjson` once to stderr before
    /// holding stdout open, simulating restic reporting errors live while running.
    pub fn hold_with_output_and_stderr(&self, sub: &str, stdout_ndjson: &str, stderr_ndjson: &str) {
        fs::write(
            PathBuf::from(format!("{}.{sub}.stderr", self.hold.display())),
            stderr_ndjson,
        )
        .expect("write held stderr");
        self.hold_with_output(sub, stdout_ndjson);
    }

    /// Like [`Self::hold`], but a held call prints `ndjson` over and over until
    /// [`Self::release`], about 20 times a second like a real restic.
    pub fn hold_with_repeated_output(&self, sub: &str, ndjson: &str) {
        fs::write(
            PathBuf::from(format!("{}.{sub}.repeat", self.hold.display())),
            ndjson,
        )
        .expect("write repeated output");
        self.hold(sub);
    }

    /// Like [`Self::hold`], but the real restic starts and is stopped (`SIGSTOP`) right after
    /// it created its lock file in `locks_dir` (the `locks` folder of the repository), so the
    /// held call keeps its lock until [`Self::release`].
    pub fn hold_with_lock(&self, sub: &str, locks_dir: &Path) {
        fs::write(
            PathBuf::from(format!("{}.{sub}.locked", self.hold.display())),
            locks_dir.as_os_str().as_encoded_bytes(),
        )
        .expect("write lock hold marker");
        self.hold(sub);
    }

    /// Makes every subsequent call of restic subcommand `sub` wait without running restic.
    pub fn hold_lingering(&self, sub: &str, linger: Option<Duration>, with_child: bool) {
        let linger = linger.map_or_else(|| "forever".to_string(), |d| d.as_secs_f32().to_string());
        let marker = |kind: &str| PathBuf::from(format!("{}.{sub}.{kind}", self.hold.display()));
        if with_child {
            fs::write(marker("child"), b"1").expect("write child marker");
        }
        fs::write(marker("linger"), linger).expect("write linger marker");
    }

    /// The lock marker a lingering call of `sub` holds until it ends by itself.
    pub fn lock_marker(&self, sub: &str) -> PathBuf {
        PathBuf::from(format!("{}.{sub}.lockmark", self.hold.display()))
    }

    /// The pids a lingering call of `sub` logged: its own (`P`) and its child's (`C`).
    pub fn lingering_pids(&self, sub: &str) -> Vec<u32> {
        self.entries()
            .iter()
            .filter(|e| (e.kind == 'P' || e.kind == 'C') && e.sub == sub)
            .filter_map(|e| e.detail.trim().parse().ok())
            .collect()
    }

    /// Emits `ndjson` once on stdout of an already-held `sub` call.
    pub fn send_held_status(&self, sub: &str, ndjson: &str) {
        let path = PathBuf::from(format!("{}.{sub}.next_status", self.hold.display()));
        let tmp = PathBuf::from(format!("{}.{sub}.next_status.tmp", self.hold.display()));
        fs::write(&tmp, ndjson).expect("write next_status tmp");
        fs::rename(&tmp, &path).expect("publish next_status");
    }

    /// Lets held (and future) calls of restic subcommand `sub` run on and clears hold markers.
    pub fn release(&self, sub: &str) {
        let _ = fs::remove_file(self.hold_marker(sub));
        for kind in [
            "status",
            "repeat",
            "stderr",
            "next_status",
            "locked",
            "linger",
            "child",
            "armed",
            "sigterm_exit",
            "sigterm_stderr",
        ] {
            let _ = fs::remove_file(PathBuf::from(format!(
                "{}.{sub}.{kind}",
                self.hold.display()
            )));
        }
    }

    pub fn entries(&self) -> Vec<WrapperEntry> {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                let mut it = line.splitn(4, ' ');
                let kind = it.next()?.chars().next()?;
                let at_ms: u128 = it.next()?.parse().ok()?;
                let sub = it.next()?.to_string();
                let detail = it.next().unwrap_or("").to_string();
                Some(WrapperEntry {
                    kind,
                    at_ms,
                    sub,
                    detail,
                })
            })
            .collect()
    }

    /// Entries of kind `kind` for restic subcommand `sub` in log order.
    pub fn of(&self, kind: char, sub: &str) -> Vec<WrapperEntry> {
        self.entries()
            .into_iter()
            .filter(|e| e.kind == kind && e.sub == sub)
            .collect()
    }

    /// Number of started restic processes that touch the repository (everything except the
    /// repository-independent `restic version` probe).
    pub fn started_repo_count(&self) -> usize {
        self.entries()
            .iter()
            .filter(|e| e.kind == 'S' && e.sub != "version")
            .count()
    }

    /// Waits until at least `min` calls of `kind`/`sub` were logged.
    pub fn wait_for(&self, kind: char, sub: &str, min: usize, timeout: Duration) {
        assert!(
            try_poll_within(timeout, || (self.of(kind, sub).len() >= min).then_some(())).is_some(),
            "timed out waiting for {min} wrapper `{kind} {sub}` entries; log: {:?}",
            self.entries()
        );
    }
}

/// `restic -r <repo>` command with the repository password.
pub fn restic_cmd(bin: &Path, repo: &Path, password: &str) -> Command {
    let mut cmd = Command::new(bin);
    cmd.arg("-r").arg(repo).env("RESTIC_PASSWORD", password);
    cmd
}

/// `restic -r <repo>` command with password and cache dir from the isolated test environment.
pub fn restic_repo_cmd(bin: &Path, repo: &Path, password: &str, cache_dir: &Path) -> Command {
    let mut cmd = restic_cmd(bin, repo, password);
    cmd.env("RESTIC_CACHE_DIR", cache_dir);
    cmd
}

/// Spawns a foreign restic process (stdin piped) and waits until it created a lock in `repo_dir`.
pub fn hold_repo_lock(mut cmd: Command, repo_dir: &Path) -> KillOnDrop {
    let child = KillOnDrop::spawn(
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
        "lock holder",
    );
    let locks = repo_dir.join("locks");
    wait_until_within(
        Duration::from_secs(10),
        "the lock of the lock holder",
        || find_lock_file(&locks).is_some(),
    );
    child
}

/// Sends `signal` (e.g. `STOP`, `CONT`, `TERM`) to `pid`.
pub fn send_signal(pid: u32, signal: &str) {
    let status = Command::new("kill")
        .args([&format!("-{signal}"), &pid.to_string()])
        .status()
        .expect("kill");
    assert!(status.success(), "kill -{signal} {pid}");
}

/// The `KeyFlowCode` carried by a `net.daester.Kestic.Error.KeyFlowFailed` D-Bus reply.
pub fn key_flow_code(err: &zbus::Error) -> String {
    assert_dbus_error_name(err, "net.daester.Kestic.Error.KeyFlowFailed");
    match err {
        zbus::Error::MethodError(_, Some(message), _) => message.clone(),
        other => panic!("no message: {}", dbus_error_kind(other)),
    }
}

/// A restic wrapper that logs the arguments of every call and fails on marker files:
/// `fail-add` (`key add`, before storing), `fail-proof` (every `snapshots` with a password
/// file), `fail-remove` (`key remove`). A shell script `on-remove` runs in the wrapper right
/// before a `key remove`.
pub fn logging_restic(work: &Path, bin: &Path) -> PathBuf {
    let wrapper = work.join("logging-restic");
    let marker = |name: &str| quote_shell(&work.join(name).to_string_lossy());
    write_executable(
        &wrapper,
        &format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$*\" >> {log}\n\
             case \" $* \" in\n\
             \x20 *\" snapshots \"*\" --password-file \"*|*\" --password-file \"*\" snapshots \"*) [ -f {proof} ] && exit 1 ;;\n\
             \x20 *\" key remove \"*) [ -f {hook} ] && . {hook}; [ -f {remove} ] && exit 1 ;;\n\
             \x20 *\" key add \"*) [ -f {add} ] && {{ echo 'injected failure' >&2; exit 1; }} ;;\n\
             esac\n\
             exec {bin} \"$@\"\n",
            log = marker("calls.log"),
            proof = marker("fail-proof"),
            remove = marker("fail-remove"),
            hook = marker("on-remove"),
            add = marker("fail-add"),
            bin = quote_shell(&bin.to_string_lossy()),
        ),
    );
    wrapper
}
