// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shared harness for the offscreen GUI smoke tests: an isolated XDG tree, a private session bus,
//! a real `kestic daemon` and the `kestic --smoke-m1 <scenario>` runner that captures a PNG.

use std::env;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

pub use crate::bus::PrivateDbusGuard;
use crate::keyring::{HeadlessKeyring, KeyringDirs};
use crate::process::KillOnDrop;
use crate::wait::wait_until_within;
pub use crate::workspace::{find_kestic_binary, workspace_root};

/// Isolated `HOME` and `XDG_*` tree plus a `PATH` directory that may hold a `restic` symlink.
pub struct IsolatedEnv {
    _tmp: Option<tempfile::TempDir>,
    pub root: PathBuf,
    pub home: PathBuf,
    pub cfg: PathBuf,
    pub data: PathBuf,
    pub cache: PathBuf,
    pub state: PathBuf,
    pub run: PathBuf,
    bin_dir: PathBuf,
}

impl IsolatedEnv {
    pub fn create(tag: &str, restic_bin: Option<&Path>) -> Self {
        let tmp = crate::tools::short_tempdir(&format!("kestic-gui-{tag}"));
        let root = tmp.path().to_path_buf();
        Self::build(Some(tmp), root, restic_bin)
    }

    /// Wraps an already isolated tree at `root` (as `run_isolated_test` hands it over) without
    /// owning its lifetime.
    pub fn adopt(root: &Path) -> Self {
        Self::build(None, root.to_path_buf(), None)
    }

    fn build(tmp: Option<tempfile::TempDir>, root: PathBuf, restic_bin: Option<&Path>) -> Self {
        let home = root.join("home");
        let cfg = root.join("cfg");
        let data = root.join("data");
        let cache = root.join("cache");
        let state = root.join("state");
        let run = root.join("run");
        let bin_dir = root.join("bin");
        for d in [&home, &cfg, &data, &cache, &state, &run, &bin_dir] {
            fs::create_dir_all(d).expect("create isolated dir");
        }
        fs::create_dir_all(cfg.join("kestic")).expect("create config dir");
        fs::create_dir_all(state.join("kestic")).expect("create state dir");
        fs::set_permissions(&run, fs::Permissions::from_mode(0o700)).expect("chmod 0700 run dir");

        if let Some(restic) = restic_bin {
            symlink(restic, bin_dir.join("restic")).expect("symlink restic");
        }

        crate::tools::install_german_catalog(&data);

        Self {
            _tmp: tmp,
            root,
            home,
            cfg,
            data,
            cache,
            state,
            run,
            bin_dir,
        }
    }

    pub fn config_path(&self) -> PathBuf {
        self.cfg.join("kestic").join("config.toml")
    }

    pub fn state_kestic_dir(&self) -> PathBuf {
        self.state.join("kestic")
    }

    fn path_env(&self) -> String {
        let base = env::var("PATH").unwrap_or_default();
        format!("{}:{base}", self.bin_dir.display())
    }

    /// Starts an unlocked headless keyring on the bus at `dbus_addr`, keeping its state inside
    /// this tree.
    pub fn start_keyring(&self, dbus_addr: &str) -> HeadlessKeyring {
        HeadlessKeyring::start(
            dbus_addr,
            &KeyringDirs {
                home: &self.home,
                data_home: &self.data,
                runtime_dir: &self.run,
            },
        )
    }

    /// Applies the isolation environment shared by the daemon and the GUI process.
    fn apply_env(&self, cmd: &mut Command, dbus_addr: &str, lang: &str) {
        cmd.env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.cfg)
            .env("XDG_DATA_HOME", &self.data)
            .env("XDG_CACHE_HOME", &self.cache)
            .env("XDG_STATE_HOME", &self.state)
            .env("XDG_RUNTIME_DIR", &self.run)
            .env("XDG_CONFIG_DIRS", "/etc/xdg")
            .env("DBUS_SESSION_BUS_ADDRESS", dbus_addr)
            .env("PATH", self.path_env())
            .env_remove("LC_ALL")
            .env_remove("LC_MESSAGES")
            .env_remove("LC_CTYPE")
            .env_remove("LC_NUMERIC")
            .env_remove("LC_TIME")
            .env_remove("LC_COLLATE")
            .env_remove("LC_MONETARY")
            .env_remove("LC_PAPER")
            .env_remove("LC_NAME")
            .env_remove("LC_ADDRESS")
            .env_remove("LC_TELEPHONE")
            .env_remove("LC_MEASUREMENT")
            .env_remove("LC_IDENTIFICATION")
            .env_remove("KESTIC_SMOKE_ICON_THEME")
            .env("LANG", "en_US.UTF-8")
            .env("LANGUAGE", lang)
            .env("TZ", "UTC")
            .env("QT_QPA_PLATFORM", "offscreen");
    }
}

/// Default deterministic clock timestamp used by external-daemon smoke tests.
pub const DEFAULT_FAKE_NOW: &str = "2026-11-16T12:00:00Z";

/// A running `kestic daemon`, killed on drop.
pub struct DaemonProcessGuard {
    _child: KillOnDrop,
}

impl DaemonProcessGuard {
    pub fn spawn(kestic_bin: &Path, iso: &IsolatedEnv, dbus_addr: &str, lang: &str) -> Self {
        let ready_file = iso.root.join("daemon.ready");
        let _ = fs::remove_file(&ready_file);
        let fake_now = env::var("KESTIC_TEST_NOW")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_FAKE_NOW.to_string());
        let mut cmd = Command::new(kestic_bin);
        cmd.args([
            "daemon",
            "--no-job-view",
            "--no-portal-inhibit",
            "--suppress-ui-spawn",
            "--no-meta-snapshots",
            "--fake-now",
            &fake_now,
            "--config-path",
        ])
        .arg(iso.config_path())
        .arg("--state-dir")
        .arg(iso.state_kestic_dir())
        .arg("--ready-file")
        .arg(&ready_file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
        iso.apply_env(&mut cmd, dbus_addr, lang);
        cmd.env("KESTIC_TEST_NOW", &fake_now);

        let mut child = KillOnDrop::spawn(&mut cmd, "kestic daemon");
        wait_until_within(Duration::from_secs(8), "kestic daemon ready file", || {
            if let Some(status) = child.try_wait().expect("try_wait daemon") {
                let mut err_buf = String::new();
                if let Some(mut se) = child.stderr.take() {
                    use std::io::Read;
                    let _ = se.read_to_string(&mut err_buf);
                }
                panic!("kestic daemon exited early ({status}): {err_buf}");
            }
            ready_file.is_file()
        });
        Self { _child: child }
    }
}

/// Runs `kestic --smoke-m1 <scenario>` against an isolated tree and checks the outcome.
pub struct SmokeContext<'a> {
    pub kestic_bin: &'a Path,
    pub iso: &'a IsolatedEnv,
    pub dbus_addr: &'a str,
}

struct SmokeRun<'a> {
    scenario: &'a str,
    layout: &'a str,
    lang: &'a str,
    screenshot: &'a Path,
    extra_args: &'a [&'a str],
    extra_env: &'a [(&'a str, &'a str)],
    write_sidecars: bool,
}

impl SmokeContext<'_> {
    pub fn run(
        &self,
        scenario: &str,
        layout: &str,
        lang: &str,
        screenshot_rel: &str,
        extra_args: &[&str],
    ) {
        self.run_with_env(scenario, layout, lang, screenshot_rel, extra_args, &[]);
    }

    pub fn run_with_env(
        &self,
        scenario: &str,
        layout: &str,
        lang: &str,
        screenshot_rel: &str,
        extra_args: &[&str],
        extra_env: &[(&str, &str)],
    ) {
        self.run_returning_stderr(
            scenario,
            layout,
            lang,
            screenshot_rel,
            extra_args,
            extra_env,
        );
    }

    /// Like [`Self::run_with_env`], and returns the whole stderr of the run, with the lines the
    /// check ignores.
    pub fn run_returning_stderr(
        &self,
        scenario: &str,
        layout: &str,
        lang: &str,
        screenshot_rel: &str,
        extra_args: &[&str],
        extra_env: &[(&str, &str)],
    ) -> String {
        let screenshot = fresh_screenshot_path(screenshot_rel);
        self.run_at_path(&SmokeRun {
            scenario,
            layout,
            lang,
            screenshot: &screenshot,
            extra_args,
            extra_env,
            write_sidecars: true,
        })
    }

    /// Runs a behavioral-only smoke scenario whose screenshot is verified and discarded inside
    /// `self.iso.root/ephemeral-shots/` instead of polluting `target/smoke-artifacts/`.
    pub fn run_ephemeral(&self, scenario: &str, layout: &str, lang: &str, extra_args: &[&str]) {
        self.run_ephemeral_with_env(scenario, layout, lang, extra_args, &[]);
    }

    /// Like [`Self::run_ephemeral`], with extra environment variables.
    pub fn run_ephemeral_with_env(
        &self,
        scenario: &str,
        layout: &str,
        lang: &str,
        extra_args: &[&str],
        extra_env: &[(&str, &str)],
    ) {
        let screenshot = self.ephemeral_screenshot_path(scenario, layout, lang);
        self.run_at_path(&SmokeRun {
            scenario,
            layout,
            lang,
            screenshot: &screenshot,
            extra_args,
            extra_env,
            write_sidecars: false,
        });
    }

    /// Like [`Self::run_starting_daemon`], writing screenshots to `self.iso.root/ephemeral-shots/`
    /// instead of `target/smoke-artifacts/`.
    pub fn run_ephemeral_starting_daemon(
        &self,
        scenario: &str,
        layout: &str,
        lang: &str,
        extra_args: &[&str],
        extra_env: &[(&str, &str)],
    ) {
        let screenshot = self.ephemeral_screenshot_path(scenario, layout, lang);
        self.run_starting_daemon_at_path(&SmokeRun {
            scenario,
            layout,
            lang,
            screenshot: &screenshot,
            extra_args,
            extra_env,
            write_sidecars: false,
        });
    }

    fn ephemeral_screenshot_path(&self, scenario: &str, layout: &str, lang: &str) -> PathBuf {
        let dir = self.iso.root.join("ephemeral-shots");
        fs::create_dir_all(&dir).expect("create ephemeral screenshot dir");
        let path = dir.join(format!("{scenario}-{layout}-{lang}.png"));
        if path.exists() {
            fs::remove_file(&path).expect("remove stale ephemeral screenshot");
        }
        path
    }

    fn run_at_path(&self, req: &SmokeRun<'_>) -> String {
        let output = self
            .smoke_command(
                req.scenario,
                req.layout,
                req.lang,
                req.screenshot,
                req.extra_args,
                req.extra_env,
            )
            .output()
            .expect("run kestic --smoke-m1");
        let outcome = SmokeOutcome {
            success: output.status.success(),
            status: output.status.to_string(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        };
        let png = outcome.assert_passed(
            &format!("{} ({}/{})", req.scenario, req.layout, req.lang),
            req.screenshot,
        );
        if req.write_sidecars {
            self.write_sidecars(
                req.screenshot,
                req.scenario,
                req.layout,
                req.lang,
                req.extra_env,
                &png,
            );
        }
        outcome.stderr
    }

    /// Like [`Self::run_with_env`] for a scene in which the GUI starts the daemon itself. That
    /// daemon outlives the GUI and inherits its output, so the output goes to files (waiting for
    /// the end of a pipe would wait for the daemon) and the daemon's own lines are not counted.
    pub fn run_starting_daemon(
        &self,
        scenario: &str,
        layout: &str,
        lang: &str,
        screenshot_rel: &str,
        extra_args: &[&str],
        extra_env: &[(&str, &str)],
    ) {
        let screenshot = fresh_screenshot_path(screenshot_rel);
        self.run_starting_daemon_at_path(&SmokeRun {
            scenario,
            layout,
            lang,
            screenshot: &screenshot,
            extra_args,
            extra_env,
            write_sidecars: true,
        });
    }

    fn run_starting_daemon_at_path(&self, req: &SmokeRun<'_>) {
        let out_path = self
            .iso
            .root
            .join(format!("smoke-{}-{}.stdout", req.scenario, req.lang));
        let err_path = self
            .iso
            .root
            .join(format!("smoke-{}-{}.stderr", req.scenario, req.lang));
        let status = self
            .smoke_command(
                req.scenario,
                req.layout,
                req.lang,
                req.screenshot,
                req.extra_args,
                req.extra_env,
            )
            .stdout(fs::File::create(&out_path).expect("create stdout file"))
            .stderr(fs::File::create(&err_path).expect("create stderr file"))
            .status()
            .expect("run kestic --smoke-m1");
        let gui_lines = |path: &Path| -> String {
            fs::read_to_string(path)
                .unwrap_or_default()
                .lines()
                .filter(|l| !l.starts_with("kestic-daemon"))
                .map(|l| format!("{l}\n"))
                .collect()
        };
        let outcome = SmokeOutcome {
            success: status.success(),
            status: status.to_string(),
            stdout: gui_lines(&out_path),
            stderr: gui_lines(&err_path),
        };
        let png = outcome.assert_passed(
            &format!("{} ({}/{})", req.scenario, req.layout, req.lang),
            req.screenshot,
        );
        if req.write_sidecars {
            self.write_sidecars(
                req.screenshot,
                req.scenario,
                req.layout,
                req.lang,
                req.extra_env,
                &png,
            );
        }
    }

    fn write_sidecars(
        &self,
        screenshot: &Path,
        scenario: &str,
        layout: &str,
        lang: &str,
        extra_env: &[(&str, &str)],
        primary_png: &[u8],
    ) {
        let env_dark = extra_env
            .iter()
            .any(|(k, v)| *k == DARK_ICON_THEME_ENV.0 && v.contains("dark"));
        let theme = if env_dark || self.iso.cfg.join("kdeglobals").is_file() {
            "dark"
        } else {
            "light"
        };
        let test_name = std::thread::current()
            .name()
            .filter(|n| !n.is_empty() && *n != "main")
            .unwrap_or("unknown")
            .to_string();
        write_sidecar_metadata(
            &SidecarInput {
                screenshot,
                screen: scenario,
                theme,
                locale: lang,
                layout,
                test_name: &test_name,
            },
            primary_png,
        );
        let manifest_path = self.iso.root.join("smoke-manifest.txt");
        if let Ok(manifest) = fs::read_to_string(&manifest_path) {
            let mut seen = std::collections::BTreeSet::new();
            seen.insert(screenshot.to_path_buf());
            for line in manifest.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let path = PathBuf::from(line);
                if !seen.insert(path.clone()) {
                    continue;
                }
                if let Ok(sib_png) = fs::read(&path) {
                    let sib_screen = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .filter(|n| n.contains("about"))
                        .map_or(scenario, |_| "about");
                    write_sidecar_metadata(
                        &SidecarInput {
                            screenshot: &path,
                            screen: sib_screen,
                            theme,
                            locale: lang,
                            layout,
                            test_name: &test_name,
                        },
                        &sib_png,
                    );
                }
            }
        }
    }

    fn smoke_command(
        &self,
        scenario: &str,
        layout: &str,
        lang: &str,
        screenshot: &Path,
        extra_args: &[&str],
        extra_env: &[(&str, &str)],
    ) -> Command {
        let manifest = self.iso.root.join("smoke-manifest.txt");
        let _ = fs::remove_file(&manifest);
        let mut cmd = Command::new(self.kestic_bin);
        cmd.args([
            "--smoke-m1",
            scenario,
            "--smoke-layout",
            layout,
            "--smoke-lang",
            lang,
            "--screenshot",
        ])
        .arg(screenshot)
        .args(extra_args);
        self.iso.apply_env(&mut cmd, self.dbus_addr, lang);
        cmd.env("KESTIC_SMOKE_MANIFEST", &manifest);
        if env::var_os("KESTIC_TEST_NOW").is_none()
            && !extra_env.iter().any(|(k, _)| *k == "KESTIC_TEST_NOW")
        {
            cmd.env("KESTIC_TEST_NOW", DEFAULT_FAKE_NOW);
        }
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd
    }
}

/// The absolute screenshot path below the workspace, with its folder made and an old file gone.
fn fresh_screenshot_path(screenshot_rel: &str) -> PathBuf {
    let screenshot = workspace_root().join(screenshot_rel);
    if let Some(parent) = screenshot.parent() {
        fs::create_dir_all(parent).expect("create screenshot dir");
    }
    if screenshot.exists() {
        fs::remove_file(&screenshot).expect("remove stale screenshot");
    }
    screenshot
}

/// The one line Qt prints when its animation clock stops a driver that is already stopped.
///
/// Qt Quick drives QtCore animations (Kirigami's C++ ones among them) and QML animations and
/// `Timer`s through two timers under one `QUnifiedTimer`. Qt prints this line when, in one pass
/// of the event loop, (1) the last QtCore animation ends and Qt queues the stop of the driver,
/// (2) a QML `Timer` starts while no QML animation runs and Qt stops the driver at once, and
/// (3) the queued stop finds the driver stopped. Nothing goes wrong, the line only depends on
/// timing. The scene `m6-qt-animation-race` makes Qt print it; once a Qt release no longer does, its
/// test fails and this exception goes with it.
pub const QT_ANIMATION_DRIVER_RACE: &str =
    "QUnifiedTimer::stopAnimationDriver: driver is not running";

/// The stderr of a smoke run without the lines that are exactly [`QT_ANIMATION_DRIVER_RACE`].
fn smoke_warnings(stderr: &str) -> String {
    stderr
        .split_inclusive('\n')
        .filter(|line| line.strip_suffix('\n').unwrap_or(line) != QT_ANIMATION_DRIVER_RACE)
        .collect()
}

/// What one smoke run of the GUI left behind.
struct SmokeOutcome {
    success: bool,
    status: String,
    stdout: String,
    stderr: String,
}

impl SmokeOutcome {
    /// The run ended successfully, without QML/Qt warnings, and wrote a real PNG.
    fn assert_passed(&self, what: &str, screenshot: &Path) -> Vec<u8> {
        assert!(
            self.success,
            "smoke `{what}` failed (status={}):\nstdout:\n{}\nstderr:\n{}",
            self.status, self.stdout, self.stderr
        );
        let warnings = smoke_warnings(&self.stderr);
        assert!(
            warnings.trim().is_empty(),
            "smoke `{what}` emitted QML/Qt warnings:\n{warnings}"
        );

        let png = fs::read(screenshot).expect("read captured PNG screenshot");
        assert!(
            png.starts_with(b"\x89PNG\r\n\x1a\n"),
            "screenshot {} must be a PNG",
            screenshot.display()
        );
        assert!(
            png.len() > 2048,
            "screenshot {} must be non-trivial (got {} bytes)",
            screenshot.display(),
            png.len()
        );
        png
    }
}

/// Everything a smoke scenario needs before it seeds its own fixture: the `kestic` and latest
/// `restic` binaries, an isolated tree with `restic` on its `PATH`, and a private session bus
/// with an unlocked headless keyring.
pub struct SmokeFixture {
    pub kestic: PathBuf,
    pub restic: PathBuf,
    pub keyring: HeadlessKeyring,
    pub dbus: PrivateDbusGuard,
    pub iso: IsolatedEnv,
}

impl SmokeFixture {
    pub fn new(tag: &str, restic: PathBuf) -> Self {
        let iso = IsolatedEnv::create(tag, Some(&restic));
        let dbus = PrivateDbusGuard::start();
        let keyring = iso.start_keyring(&dbus.address);
        Self {
            kestic: find_kestic_binary(),
            restic,
            iso,
            keyring,
            dbus,
        }
    }

    /// Starts a daemon with the given UI language.
    pub fn daemon(&self, lang: &str) -> DaemonProcessGuard {
        DaemonProcessGuard::spawn(&self.kestic, &self.iso, &self.dbus.address, lang)
    }

    pub fn ctx(&self) -> SmokeContext<'_> {
        SmokeContext {
            kestic_bin: &self.kestic,
            iso: &self.iso,
            dbus_addr: &self.dbus.address,
        }
    }
}

/// Runs `body` in a child process of the current test binary (`test_name --exact`) whose `HOME`
/// and `XDG_*` directories lie in a fresh [`IsolatedEnv`], so the test never reads the real home
/// folder; `inner_env` marks the child, which gets the root of the tree.
pub fn run_with_temp_home(test_name: &str, inner_env: &str, body: impl FnOnce(&Path)) {
    if std::env::var_os(inner_env).as_deref() == Some("1".as_ref()) {
        let root = std::env::var_os("KESTIC_TEST_ROOT").expect("KESTIC_TEST_ROOT set");
        body(Path::new(&root));
        return;
    }
    let dirs = IsolatedEnv::create(inner_env, None);
    let exe = std::env::current_exe().expect("current test executable");
    let exact = crate::process::resolve_exact_test_name(&exe, test_name);
    let out = Command::new(&exe)
        .args([exact.as_str(), "--exact"])
        .env(inner_env, "1")
        .env("KESTIC_TEST_ROOT", &dirs.root)
        .env("HOME", &dirs.home)
        .env("XDG_CONFIG_HOME", &dirs.cfg)
        .env("XDG_DATA_HOME", &dirs.data)
        .env("XDG_CACHE_HOME", &dirs.cache)
        .env("XDG_STATE_HOME", &dirs.state)
        .env("XDG_RUNTIME_DIR", &dirs.run)
        .output()
        .expect("run the test in a temp home");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "test `{test_name}` in a temp home failed:\n{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Environment entry that selects the Breeze Dark icon theme in smoke runs.
pub const DARK_ICON_THEME_ENV: (&str, &str) = ("KESTIC_SMOKE_ICON_THEME", "breeze-dark");

/// The colours of Breeze Dark as `kdeglobals` gives them to the Kirigami theme.
const BREEZE_DARK: &str = "\
[Colors:Button]
BackgroundAlternate=30,87,116
BackgroundNormal=41,44,48
DecorationFocus=61,174,233
DecorationHover=61,174,233
ForegroundActive=61,174,233
ForegroundInactive=161,169,177
ForegroundLink=29,153,243
ForegroundNegative=218,68,83
ForegroundNeutral=246,116,0
ForegroundNormal=252,252,252
ForegroundPositive=39,174,96
ForegroundVisited=155,89,182

[Colors:Selection]
BackgroundAlternate=30,87,116
BackgroundNormal=61,174,233
DecorationFocus=61,174,233
DecorationHover=61,174,233
ForegroundActive=252,252,252
ForegroundInactive=161,169,177
ForegroundLink=253,188,75
ForegroundNegative=176,55,69
ForegroundNeutral=198,92,0
ForegroundNormal=252,252,252
ForegroundPositive=23,104,57
ForegroundVisited=155,89,182

[Colors:Tooltip]
BackgroundAlternate=32,35,38
BackgroundNormal=41,44,48
DecorationFocus=61,174,233
DecorationHover=61,174,233
ForegroundActive=61,174,233
ForegroundInactive=161,169,177
ForegroundLink=29,153,243
ForegroundNegative=218,68,83
ForegroundNeutral=246,116,0
ForegroundNormal=252,252,252
ForegroundPositive=39,174,96
ForegroundVisited=155,89,182

[Colors:View]
BackgroundAlternate=29,31,34
BackgroundNormal=20,22,24
DecorationFocus=61,174,233
DecorationHover=61,174,233
ForegroundActive=61,174,233
ForegroundInactive=161,169,177
ForegroundLink=29,153,243
ForegroundNegative=218,68,83
ForegroundNeutral=246,116,0
ForegroundNormal=252,252,252
ForegroundPositive=39,174,96
ForegroundVisited=155,89,182

[Colors:Window]
BackgroundAlternate=41,44,48
BackgroundNormal=32,35,38
DecorationFocus=61,174,233
DecorationHover=61,174,233
ForegroundActive=61,174,233
ForegroundInactive=161,169,177
ForegroundLink=29,153,243
ForegroundNegative=218,68,83
ForegroundNeutral=246,116,0
ForegroundNormal=252,252,252
ForegroundPositive=39,174,96
ForegroundVisited=155,89,182

[Colors:Header]
BackgroundAlternate=32,35,38
BackgroundNormal=41,44,48
DecorationFocus=61,174,233
DecorationHover=61,174,233
ForegroundActive=61,174,233
ForegroundInactive=161,169,177
ForegroundLink=29,153,243
ForegroundNegative=218,68,83
ForegroundNeutral=246,116,0
ForegroundNormal=252,252,252
ForegroundPositive=39,174,96
ForegroundVisited=155,89,182

[General]
ColorScheme=BreezeDark

[Icons]
Theme=breeze-dark
";

/// Writes Breeze Dark `kdeglobals` into `cfg_dir` when `dark`, or removes it for Breeze light.
pub fn set_dark_theme(cfg_dir: &Path, dark: bool) {
    let file = cfg_dir.join("kdeglobals");
    if dark {
        fs::write(&file, BREEZE_DARK).expect("write kdeglobals");
    } else if file.exists() {
        fs::remove_file(&file).expect("remove kdeglobals");
    }
}

/// Removes a stale smoke screenshot under the workspace if it exists.
pub fn remove_smoke_png(rel_path: &str) {
    let path = workspace_root().join(rel_path);
    if path.exists() {
        fs::remove_file(&path).expect("remove stale screenshot");
    }
}

/// Asserts that `rel_path` under the workspace exists, is a non-trivial PNG, and has `expected_size`.
pub fn assert_smoke_png(rel_path: &str, expected_size: (u32, u32)) {
    let path = workspace_root().join(rel_path);
    let png = fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    assert!(
        png.starts_with(b"\x89PNG\r\n\x1a\n") && png.len() > 2048,
        "screenshot {} must be a non-empty PNG (got {} bytes)",
        path.display(),
        png.len()
    );
    assert!(
        png.len() >= 24 && &png[12..16] == b"IHDR",
        "screenshot {} missing IHDR chunk",
        path.display()
    );
    let width = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
    let height = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
    assert_eq!(
        (width, height),
        expected_size,
        "screenshot {} has unexpected dimensions",
        path.display()
    );
}

/// Metadata written alongside each captured smoke PNG (`<screenshot>.json`).
pub(crate) struct SidecarInput<'a> {
    pub screenshot: &'a Path,
    pub screen: &'a str,
    pub theme: &'a str,
    pub locale: &'a str,
    pub layout: &'a str,
    pub test_name: &'a str,
}

pub(crate) fn write_sidecar_metadata(input: &SidecarInput<'_>, png_bytes: &[u8]) {
    let (width, height) = if png_bytes.len() >= 24 && &png_bytes[12..16] == b"IHDR" {
        (
            u32::from_be_bytes([png_bytes[16], png_bytes[17], png_bytes[18], png_bytes[19]]),
            u32::from_be_bytes([png_bytes[20], png_bytes[21], png_bytes[22], png_bytes[23]]),
        )
    } else {
        (0, 0)
    };
    let dynamic_regions: Vec<serde_json::Value> = if input.screen.contains("about") {
        vec![serde_json::json!({
            "name": "commit_sha",
            "description": "AboutWindow commit SHA varies per commit"
        })]
    } else {
        Vec::new()
    };
    let sidecar = serde_json::json!({
        "screenshot": input.screenshot.file_name().and_then(|n| n.to_str()).unwrap_or(""),
        "screen": input.screen,
        "theme": input.theme,
        "locale": input.locale,
        "layout": input.layout,
        "viewport": {
            "width": width,
            "height": height,
        },
        "test_name": input.test_name,
        "dynamic_regions": dynamic_regions,
    });
    let sidecar_path = input.screenshot.with_extension("json");
    let body = serde_json::to_string_pretty(&sidecar).expect("serialize sidecar json");
    fs::write(&sidecar_path, format!("{body}\n")).expect("write sidecar json");
}

#[cfg(test)]
mod tests {
    use super::{QT_ANIMATION_DRIVER_RACE, SidecarInput, smoke_warnings, write_sidecar_metadata};
    use std::fs;

    /// C1, C4: the smoke harness ignores Qt's animation clock line only as the exact whole line:
    /// (a) the line alone passes, also as the last line without a line break, (b) with text
    /// before or after it, it still fails, (c) any other line still fails, also next to the exact
    /// line.
    #[test]
    fn smoke_warnings_ignore_only_the_exact_animation_driver_line() {
        let alone = format!("{QT_ANIMATION_DRIVER_RACE}\n");
        assert_eq!(smoke_warnings(&alone), "", "(a) the exact line passes");
        assert_eq!(
            smoke_warnings(QT_ANIMATION_DRIVER_RACE),
            "",
            "(a) the exact line without a line break passes"
        );

        let prefixed = format!("M6 {QT_ANIMATION_DRIVER_RACE}\n");
        assert_eq!(
            smoke_warnings(&prefixed),
            prefixed,
            "(b) text before the line"
        );
        let suffixed = format!("{QT_ANIMATION_DRIVER_RACE} (again)\n");
        assert_eq!(
            smoke_warnings(&suffixed),
            suffixed,
            "(b) text after the line"
        );
        let indented = format!("  {QT_ANIMATION_DRIVER_RACE}\n");
        assert_eq!(
            smoke_warnings(&indented),
            indented,
            "(b) spaces before the line"
        );
        let carriage_return = format!("{QT_ANIMATION_DRIVER_RACE}\r\n");
        assert_eq!(
            smoke_warnings(&carriage_return),
            carriage_return,
            "(b) a carriage return after the line"
        );

        let other = "QUnifiedTimer::startAnimationDriver: driver is already running...\n";
        assert_eq!(smoke_warnings(other), other, "(c) another Qt line");
        let mixed = format!("{QT_ANIMATION_DRIVER_RACE}\nqrc:/Main.qml:1: warning\n");
        assert_eq!(
            smoke_warnings(&mixed),
            "qrc:/Main.qml:1: warning\n",
            "(c) another line next to the exact one"
        );
    }

    /// AC-M7-509-2: SmokeContext writes a compact JSON metadata sidecar next to each PNG with
    /// (a) screen, theme, locale, layout, viewport, test_name, dynamic_regions, and (b)
    /// dynamic-region annotation for AboutWindow commit SHA.
    #[test]
    fn ac_m7_509_2_sidecar_written_with_expected_fields() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut png = Vec::from(*b"\x89PNG\r\n\x1a\n");
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&1024u32.to_be_bytes());
        png.extend_from_slice(&700u32.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0]);
        png.extend_from_slice(&[0; 4]);

        let shot = dir.path().join("m1-welcome-wide-en.png");
        fs::write(&shot, &png).expect("write png");
        write_sidecar_metadata(
            &SidecarInput {
                screenshot: &shot,
                screen: "welcome",
                theme: "light",
                locale: "en",
                layout: "wide",
                test_name: "m1_gui_smoke_welcome",
            },
            &png,
        );

        let sidecar_path = dir.path().join("m1-welcome-wide-en.json");
        let raw = fs::read_to_string(&sidecar_path).expect("(a) read sidecar json");
        let val: serde_json::Value = serde_json::from_str(&raw).expect("(a) valid json");
        assert_eq!(val["screen"], "welcome", "(a) screen");
        assert_eq!(val["theme"], "light", "(a) theme");
        assert_eq!(val["locale"], "en", "(a) locale");
        assert_eq!(val["layout"], "wide", "(a) layout");
        assert_eq!(val["viewport"]["width"], 1024, "(a) viewport width");
        assert_eq!(val["viewport"]["height"], 700, "(a) viewport height");
        assert_eq!(val["test_name"], "m1_gui_smoke_welcome", "(a) test_name");
        assert_eq!(
            val["dynamic_regions"],
            serde_json::json!([]),
            "(a) non-about dynamic_regions empty"
        );

        let about_shot = dir.path().join("m3-show-about-on-start-wide-en.png");
        fs::write(&about_shot, &png).expect("write about png");
        write_sidecar_metadata(
            &SidecarInput {
                screenshot: &about_shot,
                screen: "m3-show-about-on-start",
                theme: "dark",
                locale: "de",
                layout: "wide",
                test_name: "ac_m1_13_9_about",
            },
            &png,
        );
        let about_raw = fs::read_to_string(dir.path().join("m3-show-about-on-start-wide-en.json"))
            .expect("(b) read about sidecar");
        let about_val: serde_json::Value =
            serde_json::from_str(&about_raw).expect("(b) valid about json");
        let regions = about_val["dynamic_regions"]
            .as_array()
            .expect("(b) dynamic_regions array");
        assert!(
            regions.iter().any(|r| r["name"] == "commit_sha"),
            "(b) AboutWindow scenario annotates commit_sha: {about_val}"
        );
    }

    #[test]
    fn ephemeral_screenshot_stays_inside_isolated_root() {
        let iso = super::IsolatedEnv::create("ephemeral-unit", None);
        let ctx = super::SmokeContext {
            kestic_bin: std::path::Path::new("/bin/true"),
            iso: &iso,
            dbus_addr: "unix:path=/tmp/unused",
        };
        let path = ctx.ephemeral_screenshot_path("m6-keys-nav", "wide", "en");
        assert!(
            path.starts_with(&iso.root),
            "ephemeral shot must stay inside isolated tempdir: {}",
            path.display()
        );
        assert!(
            !path.to_string_lossy().contains("smoke-artifacts"),
            "ephemeral shot must not land in target/smoke-artifacts: {}",
            path.display()
        );
    }
}
