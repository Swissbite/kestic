// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Process, XDG, D-Bus, keyring, and restic version isolation helpers for `daemon/tests/it/`.

pub use kestic_test_support::bus::PrivateDbusGuard;
pub use kestic_test_support::restic_rig::{
    ResticRig, TempResticEnv, execute_backup, restic_cache_dir,
};
pub use kestic_test_support::restic_versions::{self, VersionDependent};
pub use kestic_test_support::workspace::find_kestic_binary;

use kestic_daemon::secrets::SecretServiceStore;
use kestic_test_support::bus::test_bus_name;
use kestic_test_support::gui;
use kestic_test_support::restic_rig::write_secret_get_helper;
use kestic_test_support::tools::{dev_tools_bin_dir, rest_server_binary};
use kestic_test_support::wait::try_poll_every;
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// Wrapped latest restic binary with `HOME`/`XDG_*` isolated under `CARGO_TARGET_TMPDIR`.
pub fn latest_restic() -> PathBuf {
    kestic_test_support::restic_rig::latest_restic(Path::new(env!("CARGO_TARGET_TMPDIR")))
}

/// `(label, path)` of the current restic only; see [`restic_versions`] for when a test runs
/// against both versions instead ([`restic_binaries_all`]).
pub fn restic_binaries_latest() -> Vec<(&'static str, PathBuf)> {
    restic_versions::latest()
}

/// `(label, path)` of restic 0.18.0 and of the current restic for a test whose behaviour differs
/// between them (`reason`).
pub fn restic_binaries_all(reason: VersionDependent) -> Vec<(&'static str, PathBuf)> {
    restic_versions::all(reason)
}

/// One restic binary under test (`AC-M1-Q-2`).
#[derive(Debug, Clone)]
pub struct ResticVariant {
    pub index: usize,
    pub label: &'static str,
    pub bin: PathBuf,
}

impl ResticVariant {
    /// Unique session-bus name per variant so sequential daemons never collide.
    pub fn bus_name(&self, base: &str) -> String {
        test_bus_name(base, &format!("V{}", self.index))
    }

    /// Unique sub-directory below the isolated test root per variant.
    pub fn sub(&self, base: &str) -> String {
        format!("{base}-v{}", self.index)
    }
}

/// The current restic only (both versions with `KESTIC_TEST_ALL_RESTIC_VERSIONS=1`), for tests
/// whose behaviour does not depend on the restic version.
pub fn restic_variants_latest() -> Vec<ResticVariant> {
    variants(restic_binaries_latest())
}

/// restic 0.18.0 and the current restic, for tests whose behaviour differs between them
/// (`reason`).
pub fn restic_variants_all(reason: VersionDependent) -> Vec<ResticVariant> {
    variants(restic_binaries_all(reason))
}

fn variants(binaries: Vec<(&'static str, PathBuf)>) -> Vec<ResticVariant> {
    binaries
        .into_iter()
        .enumerate()
        .map(|(index, (label, bin))| ResticVariant { index, label, bin })
        .collect()
}

/// The current restic as a single variant.
pub fn latest_variant() -> ResticVariant {
    variants(restic_versions::latest())
        .pop()
        .expect("latest restic variant must exist")
}

/// Re-execs the current test (`test_name --exact`) inside an isolated subprocess with its own
/// private `dbus-daemon`, isolated XDG directories and resolved restic tools. Under `NEXTEST=1`
/// (each test already runs in its own OS process), isolation is applied in-process without
/// spawning a redundant child. `HeadlessKeyring` is opt-in via [`run_isolated_test_with_keyring`].
///
/// This guarantees zero process-global environment races across parallel Cargo test threads (`AC-M1-Q-1`).
pub fn run_isolated_test(test_name: &str, inner_env: &str, body: impl FnOnce(&Path)) {
    run_isolated(test_name, inner_env, false, false, &[], body);
}

/// Like [`run_isolated_test`], and also starts a headless Secret Service (`gnome-keyring-daemon`)
/// on the private session bus for tests that exercise Secret Service or `kestic secret get`.
pub fn run_isolated_test_with_keyring(test_name: &str, inner_env: &str, body: impl FnOnce(&Path)) {
    run_isolated(test_name, inner_env, false, true, &[], body);
}

/// File below the test root that holds the secrets of [`run_isolated_test_planted`], one per
/// line.
const PLANTED_FILE: &str = "planted-secrets";

/// [`run_isolated_test`] for a leak scan: the test process generates `count` passwords with
/// `strong_password()` and hands them to the body through a file below the test root (never
/// through the environment, which restic would inherit). The child runs with `--nocapture`, so
/// its output holds everything the daemon logged; it must contain none of the passwords and must
/// hold at least one daemon log line.
pub fn run_isolated_test_planted(
    test_name: &str,
    inner_env: &str,
    count: usize,
    body: impl FnOnce(&Path, &[String]),
) {
    let planted: Vec<String> = (0..count)
        .map(|_| kestic_test_support::password::strong_password())
        .collect();
    run_isolated(test_name, inner_env, false, false, &planted, |root| {
        let text = std::fs::read_to_string(root.join(PLANTED_FILE)).expect("planted secrets");
        let secrets: Vec<String> = text.lines().map(str::to_owned).collect();
        body(root, &secrets);
    });
}

/// Name of the folder below the test root that [`run_isolated_test_with_system_programs`]
/// puts first in `PATH`.
pub const SYSTEM_PROGRAMS_DIR: &str = "system-programs";

/// [`run_isolated_test`] with `<root>/system-programs` first in the child's `PATH`, so programs
/// written there (a system restic of another version) are the ones the daemon finds.
pub fn run_isolated_test_with_system_programs(
    test_name: &str,
    inner_env: &str,
    body: impl FnOnce(&Path),
) {
    run_isolated(test_name, inner_env, true, false, &[], body);
}

const KEYRING_ENV: &str = "KESTIC_TEST_KEYRING";
const SECRET_FILE_ENV: &str = "KESTIC_TEST_SECRET_FILE";
/// Private session bus address of the isolated test, as handed to the re-exec'd child.
const ISOLATED_BUS_ENV: &str = "KESTIC_TEST_ISOLATED_BUS";

fn build_isolated_env_vars(
    dirs: &gui::IsolatedEnv,
    dbus_addr: &str,
    system_programs_first: bool,
    with_keyring: bool,
) -> Vec<(String, std::ffi::OsString)> {
    let tools_dir = dev_tools_bin_dir();
    let rest_server = rest_server_binary();
    let mut vars: Vec<(String, std::ffi::OsString)> = vec![
        ("DBUS_SESSION_BUS_ADDRESS".into(), dbus_addr.into()),
        ("HOME".into(), dirs.home.as_os_str().to_owned()),
        ("XDG_CONFIG_HOME".into(), dirs.cfg.as_os_str().to_owned()),
        ("XDG_DATA_HOME".into(), dirs.data.as_os_str().to_owned()),
        ("XDG_CACHE_HOME".into(), dirs.cache.as_os_str().to_owned()),
        ("RESTIC_CACHE_DIR".into(), dirs.cache.as_os_str().to_owned()),
        ("XDG_STATE_HOME".into(), dirs.state.as_os_str().to_owned()),
        ("XDG_RUNTIME_DIR".into(), dirs.run.as_os_str().to_owned()),
        (ISOLATED_BUS_ENV.into(), dbus_addr.into()),
        ("KESTIC_TEST_ROOT".into(), dirs.root.as_os_str().to_owned()),
        ("KESTIC_TOOLS_DIR".into(), tools_dir.into_os_string()),
        ("KESTIC_REST_SERVER".into(), rest_server.into_os_string()),
        (
            KEYRING_ENV.into(),
            if with_keyring { "1" } else { "0" }.into(),
        ),
        (
            SECRET_FILE_ENV.into(),
            dirs.root.join("secrets.hex").into_os_string(),
        ),
        ("LC_ALL".into(), "C.UTF-8".into()),
        ("LANG".into(), "C.UTF-8".into()),
        ("LANGUAGE".into(), "en".into()),
    ];
    for (k, v) in restic_versions::child_process_env() {
        vars.push((k.to_owned(), v.into_os_string()));
    }
    if system_programs_first {
        let programs = dirs.root.join(SYSTEM_PROGRAMS_DIR);
        std::fs::create_dir_all(&programs).expect("mkdir system programs");
        let mut path = vec![programs];
        path.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
        vars.push(("PATH".into(), env::join_paths(path).expect("PATH")));
    }
    vars
}

fn run_isolated(
    test_name: &str,
    inner_env: &str,
    system_programs_first: bool,
    with_keyring: bool,
    planted: &[String],
    body: impl FnOnce(&Path),
) {
    static IN_PROCESS_USED: AtomicBool = AtomicBool::new(false);
    if env::var_os(inner_env).as_deref() == Some("1".as_ref())
        && !IN_PROCESS_USED.load(Ordering::SeqCst)
    {
        let root = PathBuf::from(env::var_os("KESTIC_TEST_ROOT").expect("KESTIC_TEST_ROOT set"));
        body(&root);
        return;
    }

    let dirs = gui::IsolatedEnv::create(inner_env, None);
    let dbus = PrivateDbusGuard::start();
    let env_vars =
        build_isolated_env_vars(&dirs, &dbus.address, system_programs_first, with_keyring);

    if env::var_os("NEXTEST").as_deref() == Some("1".as_ref())
        && env::var_os("NEXTEST_RUN_ID").is_some_and(|v| !v.is_empty())
        && planted.is_empty()
    {
        assert!(
            !IN_PROCESS_USED.swap(true, Ordering::SeqCst),
            "run_isolated_test may only be called once per test under NEXTEST=1"
        );
        let mut in_proc_vars = env_vars;
        in_proc_vars.push((inner_env.to_owned(), "1".into()));
        kestic_test_support::process::apply_isolated_env(
            &in_proc_vars,
            &["GNOME_KEYRING_CONTROL", "SSH_AUTH_SOCK"],
        );
        let _keyring = with_keyring.then(|| dirs.start_keyring(&dbus.address));
        body(&dirs.root);
        return;
    }
    let _keyring = with_keyring.then(|| dirs.start_keyring(&dbus.address));

    let current_exe = env::current_exe().expect("current test executable");
    let exact_name = kestic_test_support::process::resolve_exact_test_name(&current_exe, test_name);
    let mut cmd = Command::new(&current_exe);
    cmd.arg(&exact_name)
        .arg("--exact")
        .env_remove("GNOME_KEYRING_CONTROL")
        .env_remove("SSH_AUTH_SOCK")
        .env(inner_env, "1")
        .envs(env_vars);
    if !planted.is_empty() {
        std::fs::write(dirs.root.join(PLANTED_FILE), planted.join("\n")).expect("plant secrets");
        cmd.arg("--nocapture");
    }

    let out = output_within(cmd, ISOLATED_TEST_LIMIT);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    // Scanned before the output is shown in a failure message below.
    for secret in planted {
        kestic_test_support::password::assert_no_secret(&stdout, secret, "the test output");
        kestic_test_support::password::assert_no_secret(&stderr, secret, "the daemon log");
    }
    assert!(
        !out.timed_out,
        "isolated test `{test_name}` did not end within {ISOLATED_TEST_LIMIT:?} and was killed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        out.status.success(),
        "isolated test `{test_name}` failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("1 passed"),
        "isolated test `{test_name}` did not match/execute exactly 1 test:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    if !planted.is_empty() {
        assert!(
            stderr.contains("kestic-daemon: "),
            "isolated test `{test_name}`: the daemon log reached the scan"
        );
    }
}

/// Longest time the child of [`run_isolated_test`] may run. It lies below the limit of nextest
/// (`.config/nextest.toml`), so a hang fails with the child's output instead of a bare timeout.
pub const ISOLATED_TEST_LIMIT: Duration = Duration::from_mins(9);

/// Output of a child run by [`output_within`].
pub struct LimitedOutput {
    pub status: std::process::ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
}

/// Runs `cmd` and collects its output; after `limit` the child and every process it started
/// (daemons, restic, test servers) are killed. The child stays in the test's process group, so
/// an interrupt or a timeout of nextest still reaches it.
pub fn output_within(mut cmd: Command, limit: Duration) -> LimitedOutput {
    use std::io::Read;
    use std::process::Stdio;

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
    let parents: Vec<(u32, u32)> = std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
            let stat = std::fs::read_to_string(entry.path().join("stat")).ok()?;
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

/// Secret store used by an isolated daemon test: Secret Service when started with
/// [`run_isolated_test_with_keyring`], otherwise a per-test [`FileSecretStore`].
pub enum TestSecretStore {
    Service(SecretServiceStore),
    File(kestic_core::secrets::FileSecretStore),
}

impl kestic_core::secrets::SecretStore for TestSecretStore {
    fn set_secret(
        &self,
        target_id: &kestic_core::model::DestinationId,
        kind: &kestic_core::secrets::SecretKind,
        value: &kestic_core::secrets::SecretValue,
    ) -> Result<(), kestic_core::secrets::SecretError> {
        match self {
            Self::Service(s) => s.set_secret(target_id, kind, value),
            Self::File(s) => s.set_secret(target_id, kind, value),
        }
    }

    fn get_secret(
        &self,
        target_id: &kestic_core::model::DestinationId,
        kind: &kestic_core::secrets::SecretKind,
    ) -> Result<Option<kestic_core::secrets::SecretValue>, kestic_core::secrets::SecretError> {
        match self {
            Self::Service(s) => s.get_secret(target_id, kind),
            Self::File(s) => s.get_secret(target_id, kind),
        }
    }

    fn delete_secret(
        &self,
        target_id: &kestic_core::model::DestinationId,
        kind: &kestic_core::secrets::SecretKind,
    ) -> Result<(), kestic_core::secrets::SecretError> {
        match self {
            Self::Service(s) => s.delete_secret(target_id, kind),
            Self::File(s) => s.delete_secret(target_id, kind),
        }
    }

    fn check_availability(&self) -> Result<(), kestic_core::secrets::SecretError> {
        match self {
            Self::Service(s) => s.check_availability(),
            Self::File(s) => s.check_availability(),
        }
    }

    fn unlock_interactive(&self) -> Result<(), kestic_core::secrets::SecretError> {
        match self {
            Self::Service(s) => s.unlock_interactive(),
            Self::File(s) => s.unlock_interactive(),
        }
    }
}

/// Whether the current isolated test opted into a headless Secret Service keyring.
pub fn keyring_enabled() -> bool {
    env::var_os(KEYRING_ENV).as_deref() == Some("1".as_ref())
}

fn secret_file_path() -> PathBuf {
    PathBuf::from(env::var_os(SECRET_FILE_ENV).expect("KESTIC_TEST_SECRET_FILE set"))
}

/// The `kestic` binary for `RESTIC_PASSWORD_COMMAND` in an isolated test: the real `kestic`
/// binary when [`keyring_enabled`], otherwise a lightweight `kestic-helper` script reading the
/// test's [`FileSecretStore`].
pub fn isolated_kestic_helper(root: &Path) -> PathBuf {
    if keyring_enabled() {
        find_kestic_binary()
    } else {
        write_secret_get_helper(root, &secret_file_path())
    }
}

/// The secret store of the isolated test: the headless keyring when started with
/// [`run_isolated_test_with_keyring`], or the per-test [`FileSecretStore`] otherwise. Panics
/// outside an isolated test, so no test reaches the user's real wallet.
pub fn isolated_secret_store() -> TestSecretStore {
    let isolated_bus = env::var(ISOLATED_BUS_ENV)
        .expect("isolated_secret_store() is only available inside run_isolated_test");
    assert_eq!(
        env::var("DBUS_SESSION_BUS_ADDRESS").ok().as_deref(),
        Some(isolated_bus.as_str()),
        "the session bus must be the private bus of the isolated test"
    );
    if keyring_enabled() {
        TestSecretStore::Service(SecretServiceStore::default())
    } else {
        TestSecretStore::File(kestic_core::secrets::FileSecretStore::new(
            secret_file_path(),
        ))
    }
}
