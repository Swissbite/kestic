// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

pub mod fakes;
pub mod key_flow;
pub mod m3;
pub mod m4;
pub mod m4_restore;
pub mod po_translator;
pub mod release;
pub mod revision;
pub mod rigs;
pub mod sftp;
pub mod smoke_rig;

pub use kestic_test_support::restic_rig::TempResticEnv;
pub use smoke_rig::{ResticRig, execute_backup, latest_restic, restic_cache_dir};

pub use kestic_test_support::bus::PrivateDbusGuard;
pub use kestic_test_support::restic_versions::{self, VersionDependent};
pub use kestic_test_support::workspace::find_kestic_binary;
use kestic_test_support::{gui, tools};
use tools::{dev_tools_bin_dir, rest_server_binary};

use kestic_daemon::secrets::SecretServiceStore;
use kestic_daemon::service::DaemonRunConfig;
use kestic_test_support::wait::{poll_within, try_poll_every, try_poll_within, wait_until_within};
use std::collections::HashMap;
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, Ordering},
    mpsc,
};
use std::thread;
use std::time::Duration;
use zbus::{Connection, OwnedVariant, Structure, Variant, block_on, interface};

/// Connects a D-Bus client to the daemon under test on the current (private) session bus.
pub fn connect_default_client() -> zbus::Result<kestic_daemon::dbus_api::KesticClient> {
    kestic_daemon::dbus_api::KesticClient::connect(
        kestic_daemon::dbus_api::KESTIC_BUS_NAME,
        kestic_daemon::dbus_api::KESTIC_OBJECT_PATH,
    )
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

/// Private session bus address of the isolated test, as handed to the re-exec'd child.
const ISOLATED_BUS_ENV: &str = "KESTIC_TEST_ISOLATED_BUS";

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
        smoke_rig::write_secret_get_helper(root, &secret_file_path())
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

/// Asks the in-process daemon behind `client` to quit, asserts a clean shutdown and waits until
/// it released the default bus name.
pub fn stop_daemon(
    client: &kestic_daemon::dbus_api::KesticClient,
    handle: thread::JoinHandle<Result<kestic_daemon::service::DaemonOutcome, String>>,
) {
    client.confirm_quit().expect("confirm quit");
    assert_eq!(
        handle.join().expect("join daemon"),
        Ok(kestic_daemon::service::DaemonOutcome::RanAndStopped)
    );
    wait_for_bus_name_released(
        client.connection(),
        kestic_daemon::dbus_api::KESTIC_BUS_NAME,
        Duration::from_secs(3),
    );
}

/// Daemon configuration inside the isolated test tree `root`: config and state below `root`, the
/// isolated test keyring, the real `kestic` binary, a ready file `<root>/daemon.ready`, and no
/// JobView, portal inhibit or UI spawn.
pub fn sandbox_run_config(root: &Path) -> DaemonRunConfig {
    DaemonRunConfig {
        ready_file: Some(root.join("daemon.ready")),
        config_path: Some(root.join("cfg").join("kestic").join("config.toml")),
        state_dir: Some(root.join("state").join("kestic")),
        kestic_binary: Some(isolated_kestic_helper(root)),
        secret_store: Some(Arc::new(isolated_secret_store())),
        suppress_ui_spawn: true,
        enable_job_view: false,
        enable_portal_inhibit: false,
        ..Default::default()
    }
}

/// Captured call to `org.freedesktop.Notifications.Notify`.
#[derive(Debug, Clone)]
pub struct CapturedNotification {
    pub app_name: String,
    pub summary: String,
    pub body: String,
    pub desktop_entry: Option<String>,
    pub event_id: Option<String>,
    pub urgency: Option<u8>,
    /// The `resident` hint, if sent.
    pub resident: Option<bool>,
    /// `expire_timeout` in milliseconds: -1 server default, 0 never.
    pub expire_timeout: i32,
    /// Action keys and labels, alternating as on the wire.
    pub actions: Vec<String>,
    /// The id the fake returned for this notification.
    pub id: u32,
    /// Unique bus name of the connection that sent it.
    pub sender: String,
}

/// Thread-safe store of captured `Notify` calls.
#[derive(Default)]
pub struct NotificationCapture {
    pub calls: Mutex<Vec<CapturedNotification>>,
    counter: AtomicU32,
}

impl NotificationCapture {
    pub fn snapshot(&self) -> Vec<CapturedNotification> {
        self.calls.lock().expect("lock notifications").clone()
    }

    pub fn clear(&self) {
        self.calls.lock().expect("lock notifications").clear();
    }
}

struct FakeNotificationsServer {
    capture: Arc<NotificationCapture>,
}

#[interface(name = "org.freedesktop.Notifications")]
impl FakeNotificationsServer {
    // The zbus interface macro passes the message header by value.
    #[allow(clippy::too_many_arguments, clippy::needless_pass_by_value)]
    fn notify(
        &self,
        app_name: &str,
        _replaces_id: u32,
        _app_icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<String>,
        hints: &HashMap<String, OwnedVariant>,
        expire_timeout: i32,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> u32 {
        let sender = header
            .sender()
            .map_or_else(String::new, ToString::to_string);
        let id = self.capture.counter.fetch_add(1, Ordering::SeqCst) + 1;
        let desktop_entry = hints
            .get("desktop-entry")
            .and_then(|v| <&str>::try_from(v).ok())
            .map(ToOwned::to_owned);
        let event_id = hints
            .get("x-kde-eventId")
            .and_then(|v| <&str>::try_from(v).ok())
            .map(ToOwned::to_owned);
        let urgency = hints.get("urgency").and_then(|v| u8::try_from(v).ok());
        let resident = hints.get("resident").and_then(|v| bool::try_from(v).ok());

        self.capture
            .calls
            .lock()
            .expect("lock notifications")
            .push(CapturedNotification {
                app_name: app_name.to_string(),
                summary: summary.to_string(),
                body: body.to_string(),
                desktop_entry,
                event_id,
                urgency,
                resident,
                expire_timeout,
                actions,
                id,
                sender,
            });
        id
    }

    fn get_capabilities(&self) -> Vec<String> {
        vec!["body".to_string(), "actions".to_string()]
    }

    fn get_server_information(&self) -> (String, String, String, String) {
        (
            "FakePlasmaNotifications".to_string(),
            "KesticTest".to_string(),
            "1.0".to_string(),
            "1.2".to_string(),
        )
    }
}

/// Sends `ActionInvoked(id, key)` for `notification` from `conn` to the connection that sent it,
/// as Plasma does when the button `key` is clicked.
pub fn invoke_notification_action(
    conn: &Connection,
    notification: &CapturedNotification,
    key: &str,
) {
    block_on(conn.emit_signal(
        Some(notification.sender.as_str()),
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "ActionInvoked",
        &(notification.id, key),
    ))
    .expect("emit ActionInvoked");
}

/// Starts `org.freedesktop.Notifications` fake on the current session bus.
pub fn start_fake_notifications() -> (Connection, Arc<NotificationCapture>) {
    let capture = Arc::new(NotificationCapture::default());
    let iface = FakeNotificationsServer {
        capture: Arc::clone(&capture),
    };
    let conn = block_on(async move {
        zbus::connection::Builder::session()
            .name("org.freedesktop.Notifications")
            .serve_at("/org/freedesktop/Notifications", iface)
            .build()
            .await
            .expect("build fake org.freedesktop.Notifications")
    });
    (conn, capture)
}

#[derive(Default)]
struct FakeSniWatcher {
    registered_items: Mutex<Vec<String>>,
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl FakeSniWatcher {
    #[zbus(name = "RegisterStatusNotifierItem")]
    fn register_status_notifier_item(&self, service: &str) {
        self.registered_items
            .lock()
            .expect("lock sni items")
            .push(service.to_string());
    }

    #[zbus(name = "RegisterStatusNotifierHost")]
    fn register_status_notifier_host(&self, _service: &str) {}

    #[zbus(property, name = "RegisteredStatusNotifierItems")]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.registered_items
            .lock()
            .expect("lock sni items")
            .clone()
    }

    #[zbus(property, name = "IsStatusNotifierHostRegistered")]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property, name = "ProtocolVersion")]
    fn protocol_version(&self) -> i32 {
        0
    }
}

/// Starts `org.kde.StatusNotifierWatcher` fake on the current session bus.
pub fn start_fake_sni_watcher() -> Connection {
    let watcher = FakeSniWatcher::default();
    block_on(async move {
        zbus::connection::Builder::session()
            .name("org.kde.StatusNotifierWatcher")
            .serve_at("/StatusNotifierWatcher", watcher)
            .build()
            .await
            .expect("build fake StatusNotifierWatcher")
    })
}

/// Waits until at least one `StatusNotifierItem` is registered on `FakeSniWatcher` and returns its bus name.
pub fn wait_for_sni_service(watcher_conn: &Connection, timeout: Duration) -> String {
    wait_for_sni_service_at(watcher_conn, 0, timeout)
}

/// Waits until `registered_status_notifier_items().len() > index` and returns that item's bus name.
pub fn wait_for_sni_service_at(
    watcher_conn: &Connection,
    index: usize,
    timeout: Duration,
) -> String {
    poll_within(
        timeout,
        &format!("StatusNotifierItem registration at index {index}"),
        || {
            let items = block_on(async {
                let iface = watcher_conn
                    .object_server()
                    .interface::<_, FakeSniWatcher>("/StatusNotifierWatcher")
                    .await
                    .expect("get FakeSniWatcher interface");
                iface.get().await.registered_status_notifier_items()
            });
            items.into_iter().nth(index)
        },
    )
}

/// Reads a string property from `org.kde.StatusNotifierItem` on `sni_service`.
pub fn read_sni_string_prop(conn: &Connection, sni_service: &str, prop: &str) -> String {
    block_on(async {
        let reply = conn
            .call_method(
                Some(sni_service),
                "/StatusNotifierItem",
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.kde.StatusNotifierItem", prop),
            )
            .await
            .expect("call Properties.Get on StatusNotifierItem");
        let val: OwnedVariant = reply.body().deserialize().expect("deserialize SNI variant");
        <&str>::try_from(&val)
            .expect("SNI property must be string")
            .to_string()
    })
}

type SniToolTipTuple = (String, Vec<(i32, i32, Vec<u8>)>, String, String);
type DbusMenuLayoutNode = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

/// Reads the `ToolTip` `(title, description)` from `org.kde.StatusNotifierItem`.
pub fn read_sni_tooltip(conn: &Connection, sni_service: &str) -> (String, String) {
    block_on(async {
        let reply = conn
            .call_method(
                Some(sni_service),
                "/StatusNotifierItem",
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.kde.StatusNotifierItem", "ToolTip"),
            )
            .await
            .expect("call Properties.Get(ToolTip) on StatusNotifierItem");
        let val: OwnedVariant = reply
            .body()
            .deserialize()
            .expect("deserialize ToolTip variant");
        let (_icon_name, _pixmap, title, description): SniToolTipTuple =
            (&*val).try_into().expect("decode SNI ToolTip tuple");
        (title, description)
    })
}

/// Flattened `com.canonical.dbusmenu` item from `GetLayout`.
#[derive(Debug, Clone)]
pub struct TrayMenuEntry {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    /// dbusmenu `type`: `separator`, or empty for a standard item.
    pub kind: String,
}

/// Calls `com.canonical.dbusmenu.AboutToShow(0)` followed by `GetLayout(0, -1, [])` on `/MenuBar`.
pub fn fetch_dbusmenu_items(conn: &Connection, sni_service: &str) -> Vec<TrayMenuEntry> {
    block_on(async {
        let menu_path = "/MenuBar";
        let _about: bool = conn
            .call_method(
                Some(sni_service),
                menu_path,
                Some("com.canonical.dbusmenu"),
                "AboutToShow",
                &(0i32,),
            )
            .await
            .expect("call com.canonical.dbusmenu.AboutToShow")
            .body()
            .deserialize()
            .expect("deserialize AboutToShow");

        let reply = conn
            .call_method(
                Some(sni_service),
                menu_path,
                Some("com.canonical.dbusmenu"),
                "GetLayout",
                &(0i32, -1i32, Vec::<&str>::new()),
            )
            .await
            .expect("call com.canonical.dbusmenu.GetLayout");

        let (_revision, root): (u32, DbusMenuLayoutNode) =
            reply.body().deserialize().expect("deserialize GetLayout");
        let mut out = Vec::new();
        collect_menu_tuple(root.0, &root.1, &root.2, &mut out);
        out
    })
}

/// Triggers `com.canonical.dbusmenu.Event(item_id, "clicked", 0, 0)` on `/MenuBar`.
pub fn click_dbusmenu_item(conn: &Connection, sni_service: &str, item_id: i32) {
    block_on(async {
        conn.call_method(
            Some(sni_service),
            "/MenuBar",
            Some("com.canonical.dbusmenu"),
            "Event",
            &(item_id, "clicked", Variant::from(0i32), 0u32),
        )
        .await
        .expect("call com.canonical.dbusmenu.Event");
    });
}

fn unwrap_variant_str(v: &Variant<'_>) -> Option<String> {
    match v {
        Variant::Variant(inner) => unwrap_variant_str(inner),
        _ => <&str>::try_from(v).ok().map(ToOwned::to_owned),
    }
}

fn unwrap_variant_bool(v: &Variant<'_>) -> Option<bool> {
    match v {
        Variant::Variant(inner) => unwrap_variant_bool(inner),
        _ => bool::try_from(v).ok(),
    }
}

fn collect_menu_tuple(
    id: i32,
    props: &HashMap<String, OwnedVariant>,
    children: &[OwnedVariant],
    out: &mut Vec<TrayMenuEntry>,
) {
    let label = props
        .get("label")
        .and_then(|v| unwrap_variant_str(v))
        .unwrap_or_default();
    let enabled = props
        .get("enabled")
        .and_then(|v| unwrap_variant_bool(v))
        .unwrap_or(true);
    let kind = props
        .get("type")
        .and_then(|v| unwrap_variant_str(v))
        .unwrap_or_default();

    if id != 0 {
        out.push(TrayMenuEntry {
            id,
            label,
            enabled,
            kind,
        });
    }

    for child in children {
        collect_menu_variant(child, out);
    }
}

fn collect_menu_variant(node: &Variant<'_>, out: &mut Vec<TrayMenuEntry>) {
    let inner = match node {
        Variant::Variant(v) => &**v,
        other => other,
    };
    let Ok(s) = <&Structure>::try_from(inner) else {
        return;
    };
    let fields = s.fields();
    if fields.len() < 3 {
        return;
    }

    let id = i32::try_from(&fields[0]).unwrap_or(0);
    let mut label = String::new();
    let mut enabled = true;
    let mut kind = String::new();

    if let Variant::Dict(dict) = &fields[1] {
        for (k, v) in dict.iter() {
            if let Ok(key) = <&str>::try_from(k) {
                match key {
                    "label" => {
                        if let Some(s_val) = unwrap_variant_str(v) {
                            label = s_val;
                        }
                    }
                    "enabled" => {
                        if let Some(b_val) = unwrap_variant_bool(v) {
                            enabled = b_val;
                        }
                    }
                    "type" => {
                        if let Some(s_val) = unwrap_variant_str(v) {
                            kind = s_val;
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    if id != 0 {
        out.push(TrayMenuEntry {
            id,
            label,
            enabled,
            kind,
        });
    }

    if let Variant::Array(children) = &fields[2] {
        for child in children.iter() {
            collect_menu_variant(child, out);
        }
    }
}

/// Polls until `ready_file` appears on disk.
/// Upper bound for a test daemon to write its ready file. Generous because
/// startup (SQLite with fsync) can queue behind other tests' disk writeback
/// under full `just verify` load; waits return as soon as the file exists.
pub const DAEMON_READY_TIMEOUT: Duration = Duration::from_secs(20);

pub fn wait_for_file(path: &Path, timeout: Duration) {
    wait_until_within(timeout, &format!("file {}", path.display()), || {
        path.exists()
    });
}

/// Polls `org.freedesktop.DBus.NameHasOwner` until `bus_name` is no longer owned.
pub fn wait_for_bus_name_released(conn: &Connection, bus_name: &str, timeout: Duration) {
    wait_until_within(
        timeout,
        &format!("D-Bus name `{bus_name}` to be released"),
        || {
            let owned = block_on(async {
                conn.call_method(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    Some("org.freedesktop.DBus"),
                    "NameHasOwner",
                    &(bus_name,),
                )
                .await
                .ok()?
                .body()
                .deserialize::<bool>()
                .ok()
            })
            .unwrap_or(false);
            !owned
        },
    );
}

/// Captured D-Bus signal from `net.daester.Kestic1`.
#[derive(Debug, Clone)]
pub enum CapturedKesticSignal {
    StatusChanged(String),
    RunUpdated(String),
    RunProgress(kestic_daemon::dbus_api::ActiveRunProgressDto),
    ManualRunBlocked {
        backup_id: String,
        reason: String,
    },
    ShowWindowRequested,
    ToggleWindowRequested,
    ShowAboutRequested,
    ShowRestoreRequested,
    ShowRunRequested {
        run_id: String,
        fix: bool,
    },
    ShowBackupRequested(String),
    QuitConfirmationRequested {
        has_running_run: bool,
        running_backup_name: String,
    },
}

/// Subscribes synchronously to all signals on `net.daester.Kestic1` before actions trigger,
/// collecting them in arrival order on a background thread.
pub struct KesticSignalCollector {
    signals: Arc<Mutex<Vec<CapturedKesticSignal>>>,
    stop: Arc<AtomicBool>,
    stop_waker: Arc<Mutex<Option<std::task::Waker>>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl KesticSignalCollector {
    pub fn start(bus_name: &str, object_path: &str, interface_name: &str) -> Self {
        use zbus::export::ordered_stream::OrderedStreamExt;

        let bus_owned = bus_name.to_string();
        let path_owned = object_path.to_string();
        let iface_owned = interface_name.to_string();

        let (tx_ready, rx_ready) = mpsc::channel::<()>();
        let signals = Arc::new(Mutex::new(Vec::new()));
        let signals_bg = Arc::clone(&signals);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let stop_waker: Arc<Mutex<Option<std::task::Waker>>> = Arc::new(Mutex::new(None));
        let stop_waker_bg = Arc::clone(&stop_waker);

        let handle = thread::spawn(move || {
            block_on(async move {
                let conn = Connection::session().await.expect("signal session conn");
                let proxy = zbus::Proxy::new(
                    &conn,
                    bus_owned.as_str(),
                    path_owned.as_str(),
                    iface_owned.as_str(),
                )
                .await
                .expect("signal proxy");
                let mut stream = proxy
                    .receive_all_signals()
                    .await
                    .expect("subscribe receive_all_signals");
                let _ = tx_ready.send(());

                while !stop_bg.load(Ordering::SeqCst) {
                    let next_msg = {
                        let mut fut = std::pin::pin!(stream.next());
                        std::future::poll_fn(|cx| {
                            if stop_bg.load(Ordering::SeqCst) {
                                return std::task::Poll::Ready(None);
                            }
                            *stop_waker_bg.lock().expect("lock stop waker") =
                                Some(cx.waker().clone());
                            if stop_bg.load(Ordering::SeqCst) {
                                return std::task::Poll::Ready(None);
                            }
                            fut.as_mut().poll(cx)
                        })
                        .await
                    };

                    let Some(msg) = next_msg else {
                        break;
                    };
                    let header = msg.header();
                    let member = header.member().map_or("", |m| m.as_str());
                    let parsed = match member {
                        "StatusChanged" => msg
                            .body()
                            .deserialize::<String>()
                            .ok()
                            .map(CapturedKesticSignal::StatusChanged),
                        "RunUpdated" => msg
                            .body()
                            .deserialize::<String>()
                            .ok()
                            .map(CapturedKesticSignal::RunUpdated),
                        "RunProgress" => msg
                            .body()
                            .deserialize::<String>()
                            .ok()
                            .and_then(|json| serde_json::from_str(&json).ok())
                            .map(CapturedKesticSignal::RunProgress),
                        "ManualRunBlocked" => {
                            msg.body().deserialize::<(String, String)>().ok().map(
                                |(backup_id, reason)| CapturedKesticSignal::ManualRunBlocked {
                                    backup_id,
                                    reason,
                                },
                            )
                        }
                        "ShowWindowRequested" => Some(CapturedKesticSignal::ShowWindowRequested),
                        "ToggleWindowRequested" => {
                            Some(CapturedKesticSignal::ToggleWindowRequested)
                        }
                        "ShowAboutRequested" => Some(CapturedKesticSignal::ShowAboutRequested),
                        "ShowRestoreRequested" => Some(CapturedKesticSignal::ShowRestoreRequested),
                        "ShowRunRequested" => {
                            msg.body()
                                .deserialize::<(String, bool)>()
                                .ok()
                                .map(|(run_id, fix)| CapturedKesticSignal::ShowRunRequested {
                                    run_id,
                                    fix,
                                })
                        }
                        "ShowBackupRequested" => msg
                            .body()
                            .deserialize::<String>()
                            .ok()
                            .map(CapturedKesticSignal::ShowBackupRequested),
                        "QuitConfirmationRequested" => {
                            msg.body().deserialize::<(bool, String)>().ok().map(
                                |(has_running_run, running_backup_name)| {
                                    CapturedKesticSignal::QuitConfirmationRequested {
                                        has_running_run,
                                        running_backup_name,
                                    }
                                },
                            )
                        }
                        _ => None,
                    };
                    if let Some(sig) = parsed {
                        signals_bg.lock().expect("lock signals").push(sig);
                    }
                }
            });
        });

        rx_ready
            .recv_timeout(Duration::from_secs(5))
            .expect("signal collector ready");

        Self {
            signals,
            stop,
            stop_waker,
            handle: Some(handle),
        }
    }

    pub fn snapshot(&self) -> Vec<CapturedKesticSignal> {
        self.signals.lock().expect("lock signals").clone()
    }

    pub fn clear(&self) {
        self.signals.lock().expect("lock signals").clear();
    }

    pub fn wait_until<F>(&self, timeout: Duration, mut pred: F) -> Vec<CapturedKesticSignal>
    where
        F: FnMut(&[CapturedKesticSignal]) -> bool,
    {
        try_poll_within(timeout, || {
            let snap = self.snapshot();
            pred(&snap).then_some(snap)
        })
        .unwrap_or_else(|| {
            panic!(
                "timed out waiting for expected D-Bus signal; captured so far: {:?}",
                self.snapshot()
            )
        })
    }
}

impl Drop for KesticSignalCollector {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(w) = self.stop_waker.lock().expect("lock stop waker").take() {
            w.wake();
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
