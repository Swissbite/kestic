// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Kestic GUI and CLI entrypoint.

#[macro_use]
mod shared;

mod adopt;
mod backend;
mod backup;
mod build_info;
mod command_line;
mod daemon_client;
mod daemon_events;
mod destination;
mod gui_helpers;
mod i18n;
mod models;
mod overview;
mod qt_bridge;
mod restore;
mod run;
mod settings;
#[cfg(feature = "test-harness")]
mod smoke;
mod state_cache;
mod status_texts;
mod time_texts;
mod ui_texts;

use crate::qt_bridge::ffi;
use cxx_kde_frameworks::ki18n::{self, KLocalizedString};
use cxx_qt::casting::Upcast;
use cxx_qt_lib::{QByteArray, QGuiApplication, QQmlApplicationEngine, QQuickStyle, QString, QUrl};
use cxx_qt_lib_extras::QApplication;
use kestic_core::sync::LockUnpoisoned;
use std::env;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

#[cfg(feature = "test-harness")]
struct SmokeOptions {
    scenario: String,
    screenshot: String,
    layout: String,
    lang: String,
}

#[cfg(feature = "test-harness")]
fn fake_clock_from_args_or_env(
    args: &[String],
) -> Result<Option<std::sync::Arc<dyn kestic_core::clock::Clock>>, String> {
    let raw = flag_value(args, "--fake-now")
        .or_else(|| env::var("KESTIC_TEST_NOW").ok().filter(|v| !v.is_empty()));
    raw.map(|s| {
        time_texts::parse_test_now(&s).map(|dt| {
            std::sync::Arc::new(kestic_core::clock::FakeClock::new(dt))
                as std::sync::Arc<dyn kestic_core::clock::Clock>
        })
    })
    .transpose()
}

fn has_kestic_config(explicit_path: Option<&PathBuf>) -> bool {
    if let Some(p) = explicit_path {
        return p.is_file();
    }
    let config_root = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    config_root.is_some_and(|dir| dir.join("kestic").join("config.toml").is_file())
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find_map(|pair| (pair[0] == flag).then(|| pair[1].clone()))
}

#[cfg(feature = "test-harness")]
fn parse_simulated_status(raw: &str) -> Option<kestic_daemon::service::SimulatedOverallStatus> {
    use kestic_daemon::service::SimulatedOverallStatus as S;
    match raw {
        "overdue" => Some(S::Overdue),
        "paused" => Some(S::Paused),
        "waiting" => Some(S::Waiting),
        "paused_waiting" => Some(S::PausedAndWaiting),
        "maintenance" => Some(S::MaintenanceRunning),
        "restore" => Some(S::RestoreRunning),
        _ => None,
    }
}

/// Whether the binary looks for icons and translations in the source tree it was built from. Only
/// debug and harness builds do: the package installs both into system directories, and a release
/// binary must neither carry the build machine's paths nor load files from them. The optimizer
/// drops the source-tree branches, including their paths, from release builds.
const SOURCE_TREE_FALLBACKS: bool = cfg!(any(debug_assertions, feature = "test-harness"));

/// Icon theme directory for the tray when running from the source tree; empty otherwise, so the
/// tray uses the system `hicolor` theme.
fn default_icon_theme_path() -> String {
    if !SOURCE_TREE_FALLBACKS {
        return String::new();
    }
    let repo_icons = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../packaging/icons")
        .canonicalize()
        .ok();
    if let Some(dir) = repo_icons
        && dir
            .join("hicolor/scalable/status/kestic-symbolic.svg")
            .is_file()
    {
        return dir.to_string_lossy().into_owned();
    }
    let cwd_icons = PathBuf::from("packaging/icons").canonicalize().ok();
    if let Some(dir) = cwd_icons
        && dir
            .join("hicolor/scalable/status/kestic-symbolic.svg")
            .is_file()
    {
        return dir.to_string_lossy().into_owned();
    }
    String::new()
}

fn parse_gui_launch_config(args: &[String]) -> state_cache::GuiLaunchConfig {
    let mut cfg = state_cache::GuiLaunchConfig::default();
    if let Some(bus_name) = flag_value(args, "--bus-name") {
        cfg.bus_name = bus_name;
    }
    if args.iter().any(|a| a == "--confirm-quit") {
        cfg.show_quit_dialog_on_start = true;
    }
    if args.iter().any(|a| a == "--show-about") {
        cfg.show_about_on_start = true;
    }
    if args.iter().any(|a| a == "--show-restore") {
        cfg.show_restore_on_start = true;
    }
    if let Some(run_id) = flag_value(args, "--show-run") {
        let fix = args.iter().any(|a| a == "--fix");
        cfg.show_detail_on_start = Some(state_cache::DetailRequest::Run { run_id, fix });
    } else if let Some(backup_id) = flag_value(args, "--show-backup") {
        cfg.show_detail_on_start = Some(state_cache::DetailRequest::Backup(backup_id));
    }
    if args.iter().any(|a| a == "--no-autostart") {
        cfg.no_autostart_daemon = true;
    }
    cfg
}

#[cfg(feature = "test-harness")]
fn parse_smoke_args() -> Option<SmokeOptions> {
    let mut args = env::args().skip(1);
    let mut smoke = false;
    let mut scenario = String::new();
    let mut screenshot = String::new();
    let mut layout = String::new();
    let mut lang = String::from("en");
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--smoke-m1" => {
                smoke = true;
                scenario = args.next().unwrap_or_default();
            }
            "--screenshot" => {
                screenshot = args.next().unwrap_or_default();
            }
            "--smoke-layout" => {
                layout = args.next().unwrap_or_default();
            }
            "--smoke-lang" => {
                if let Some(val) = args.next() {
                    lang = val;
                }
            }
            _ => {}
        }
    }
    smoke.then_some(SmokeOptions {
        scenario,
        screenshot,
        layout,
        lang,
    })
}

/// Puts the source tree's icons and the catalog compiled by `build.rs` on `XDG_DATA_DIRS`, so a
/// binary started from the build directory finds them. Release builds use the installed files only.
fn configure_dev_locale_search_path() {
    if !SOURCE_TREE_FALLBACKS {
        return;
    }
    let current = env::var_os("XDG_DATA_DIRS")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut paths: Vec<PathBuf> = env::split_paths(&current).collect();
    let mut modified = false;

    if let Ok(repo_packaging) = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../packaging")
        .canonicalize()
        && repo_packaging.join("icons/hicolor").is_dir()
        && !paths.iter().any(|p| p == &repo_packaging)
    {
        paths.insert(0, repo_packaging);
        modified = true;
    }

    let dev_locale_dir = PathBuf::from(env!("KESTIC_DEV_LOCALE_DIR"));
    if dev_locale_dir.is_dir()
        && let Some(data_root) = dev_locale_dir.parent()
        && !paths.iter().any(|p| p == data_root)
    {
        paths.push(data_root.to_path_buf());
        modified = true;
    }

    if modified && let Ok(joined) = env::join_paths(paths) {
        // SAFETY: Called in single-threaded `main` before constructing QApplication or spawning threads.
        unsafe {
            env::set_var("XDG_DATA_DIRS", joined);
        }
    }
}

/// Ensures daemon background threads stop invoking C++ Qt/KI18n callbacks before
/// `QCoreApplication` is dropped.
///
/// Lock order: `Drop` replaces the global translator (`TRANSLATOR.write()`) first and only then
/// acquires `qt_alive`, while [`GuardedTranslator`] only acquires `qt_alive` inside
/// `TRANSLATOR.read()`. That prevents deadlock against concurrent `i18n()`/`tr()` callers while
/// guaranteeing any in-flight Qt call completes before `Drop` returns.
#[must_use]
struct DaemonTranslatorGuard {
    qt_alive: std::sync::Arc<std::sync::Mutex<bool>>,
}

impl Drop for DaemonTranslatorGuard {
    fn drop(&mut self) {
        kestic_daemon::i18n::set_daemon_translator(std::sync::Arc::new(
            kestic_daemon::i18n::PassthroughTranslator,
        ));
        *self.qt_alive.lock_unpoisoned() = false;
    }
}

/// Serializes calls into `inner` behind `qt_alive`, falling back to [`PassthroughTranslator`]
/// once [`DaemonTranslatorGuard`] has dropped.
struct GuardedTranslator<T> {
    qt_alive: std::sync::Arc<std::sync::Mutex<bool>>,
    inner: T,
}

impl<T: kestic_daemon::i18n::DaemonTranslator> kestic_daemon::i18n::DaemonTranslator
    for GuardedTranslator<T>
{
    fn translate(&self, msgid: &str) -> String {
        let alive = self.qt_alive.lock_unpoisoned();
        if *alive {
            self.inner.translate(msgid)
        } else {
            kestic_daemon::i18n::PassthroughTranslator.translate(msgid)
        }
    }

    fn translate_subs(&self, msgid: &str, args: &[&str]) -> String {
        let alive = self.qt_alive.lock_unpoisoned();
        if *alive {
            self.inner.translate_subs(msgid, args)
        } else {
            kestic_daemon::i18n::PassthroughTranslator.translate_subs(msgid, args)
        }
    }

    fn translate_plural(&self, singular: &str, plural: &str, n: u64, args: &[&str]) -> String {
        let alive = self.qt_alive.lock_unpoisoned();
        if *alive {
            self.inner.translate_plural(singular, plural, n, args)
        } else {
            kestic_daemon::i18n::PassthroughTranslator.translate_plural(singular, plural, n, args)
        }
    }

    fn format_count(&self, n: i64) -> String {
        let alive = self.qt_alive.lock_unpoisoned();
        if *alive {
            self.inner.format_count(n)
        } else {
            kestic_daemon::i18n::PassthroughTranslator.format_count(n)
        }
    }

    fn format_date(
        &self,
        date: kestic_core::time_text::Date,
        length: kestic_core::time_text::DateLength,
    ) -> String {
        let alive = self.qt_alive.lock_unpoisoned();
        if *alive {
            self.inner.format_date(date, length)
        } else {
            kestic_daemon::i18n::PassthroughTranslator.format_date(date, length)
        }
    }
}

fn install_guarded_daemon_translator<T: kestic_daemon::i18n::DaemonTranslator + 'static>(
    inner: T,
) -> (
    std::sync::Arc<dyn kestic_daemon::i18n::DaemonTranslator>,
    DaemonTranslatorGuard,
) {
    let qt_alive = std::sync::Arc::new(std::sync::Mutex::new(true));
    let translator: std::sync::Arc<dyn kestic_daemon::i18n::DaemonTranslator> =
        std::sync::Arc::new(GuardedTranslator {
            qt_alive: std::sync::Arc::clone(&qt_alive),
            inner,
        });
    kestic_daemon::i18n::set_daemon_translator(std::sync::Arc::clone(&translator));
    (translator, DaemonTranslatorGuard { qt_alive })
}

fn install_daemon_ki18n() -> DaemonTranslatorGuard {
    use kestic_core::time_text::TimeFormat;

    let inner = kestic_daemon::i18n::CallbackSubsTranslator {
        translate_fn: |msgid: &str| ki18n::i18n(msgid).to_string(),
        translate_subs_fn: |msgid: &str, args: &[&str]| ffi::i18n_subs(msgid, args),
        translate_plural_fn: |singular: &str, plural: &str, n: u64, args: &[&str]| {
            let n = i64::try_from(n).unwrap_or(i64::MAX);
            ffi::i18np_subs(singular, plural, n, args)
        },
        format_count_fn: ffi::format_count,
        format_date_fn: |date, length| crate::time_texts::GuiTimeFormat.date(date, length),
    };
    install_guarded_daemon_translator(inner).1
}

fn run_daemon_subcommand(args: &[String]) -> ExitCode {
    // First, so a `SIGTERM` during the start ends the daemon cleanly instead of killing it.
    let stop_signal = kestic_daemon::service::install_stop_signal()
        .inspect_err(|err| eprintln!("daemon: cannot handle SIGTERM: {err}"))
        .ok();
    let autostart = args.iter().any(|a| a == "--autostart");
    let config_path = flag_value(args, "--config-path").map(PathBuf::from);
    if autostart && !has_kestic_config(config_path.as_ref()) {
        return ExitCode::SUCCESS;
    }
    // Tests start the daemon late on purpose, to see the GUI while the daemon is starting.
    #[cfg(feature = "test-harness")]
    if let Some(ms) = env::var("KESTIC_TEST_DAEMON_START_DELAY_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        std::thread::sleep(Duration::from_millis(ms));
    }

    configure_dev_locale_search_path();
    let _qt_core_app = cxx_qt_lib::QCoreApplication::new();
    KLocalizedString::set_application_domain(&QByteArray::from("kestic"));
    // Bound after `_qt_core_app` so it drops first on every return/unwind path.
    let _translator_guard = install_daemon_ki18n();

    let duration = if args.iter().any(|a| a == "--once") {
        Some(Duration::from_millis(50))
    } else {
        flag_value(args, "--duration-ms")
            .and_then(|s| s.parse::<u64>().ok())
            .map(Duration::from_millis)
    };

    let icon_theme_path =
        flag_value(args, "--icon-theme-path").unwrap_or_else(default_icon_theme_path);
    let bus_name = flag_value(args, "--bus-name")
        .unwrap_or_else(|| kestic_daemon::dbus_api::KESTIC_BUS_NAME.to_string());
    #[cfg(feature = "test-harness")]
    let simulated_status = flag_value(args, "--simulate-status")
        .as_deref()
        .and_then(parse_simulated_status);
    #[cfg(not(feature = "test-harness"))]
    let simulated_status = None;
    // Tests point every ssh call at their own configuration instead of the user's `~/.ssh`.
    #[cfg(feature = "test-harness")]
    let ssh_config = env::var_os("KESTIC_TEST_SSH_CONFIG")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    #[cfg(not(feature = "test-harness"))]
    let ssh_config = None;

    #[cfg(feature = "test-harness")]
    let clock = match fake_clock_from_args_or_env(args) {
        Ok(Some(c)) => c,
        Ok(None) => std::sync::Arc::new(kestic_core::clock::SystemClock),
        Err(err) => {
            eprintln!("daemon: invalid --fake-now: {err}");
            return ExitCode::from(2);
        }
    };
    #[cfg(not(feature = "test-harness"))]
    let clock: std::sync::Arc<dyn kestic_core::clock::Clock> =
        std::sync::Arc::new(kestic_core::clock::SystemClock);

    let config = kestic_daemon::service::DaemonRunConfig {
        bus_name,
        assume_sni_available: !args.iter().any(|a| a == "--require-sni"),
        tray_state: kestic_daemon::tray::KesticTrayState {
            icon_theme_path,
            ..Default::default()
        },
        ready_file: flag_value(args, "--ready-file").map(PathBuf::from),
        duration,
        config_path,
        state_dir: flag_value(args, "--state-dir").map(PathBuf::from),
        suppress_ui_spawn: args.iter().any(|a| a == "--suppress-ui-spawn"),
        enable_job_view: !args.iter().any(|a| a == "--no-job-view"),
        enable_portal_inhibit: !args.iter().any(|a| a == "--no-portal-inhibit"),
        enable_system_monitors: !args.iter().any(|a| a == "--no-monitors"),
        enable_scheduler: !args.iter().any(|a| a == "--no-scheduler"),
        enable_binary_watch: !args.iter().any(|a| a == "--no-binary-watch"),
        enable_meta_snapshots: !args.iter().any(|a| a == "--no-meta-snapshots"),
        simulated_status,
        stop_signal,
        ssh_config,
        clock,
        ..Default::default()
    };

    match kestic_daemon::service::run_daemon(&config) {
        Ok(kestic_daemon::service::DaemonOutcome::AlreadyRunning) => {
            println!("Kestic daemon is already running; exiting.");
            ExitCode::SUCCESS
        }
        Ok(kestic_daemon::service::DaemonOutcome::RanAndStopped) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("daemon error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run_secret_subcommand(args: &[String]) -> ExitCode {
    use kestic_core::cli::SecretGet;
    match kestic_core::cli::parse_secret_get(args) {
        SecretGet::Secret {
            destination_id,
            name,
        } => print_secret(destination_id, name),
        SecretGet::Help => {
            let text = translated(command_line::secret_get_help);
            match writeln!(std::io::stdout(), "{text}") {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => ExitCode::FAILURE,
            }
        }
        SecretGet::UnknownName(name) => secret_usage_error(Some(name)),
        SecretGet::Usage => secret_usage_error(None),
    }
}

/// Prints the secret `name` of `dest_id` without a line break: exit 0, or exit 1 with nothing
/// on stdout when none is saved or the password store cannot be read.
fn print_secret(dest_id: &str, name: &str) -> ExitCode {
    use kestic_core::model::DestinationId;
    use kestic_core::secrets::{SecretKind, SecretStore};
    use std::io::Write;

    let (Ok(id), Ok(kind)) = (DestinationId::parse(dest_id), SecretKind::parse(name)) else {
        return ExitCode::FAILURE;
    };
    match kestic_daemon::secrets::SecretServiceStore::default().get_secret(&id, &kind) {
        Ok(Some(secret)) => {
            if let Ok(text) = secret.as_str()
                && std::io::stdout().write_all(text.as_bytes()).is_ok()
                && std::io::stdout().flush().is_ok()
            {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Ok(None) | Err(_) => ExitCode::FAILURE,
    }
}

/// Says on `stderr` what is wrong with a call of `kestic secret get` and how it is called, and
/// ends with exit code 2.
fn secret_usage_error(unknown_name: Option<&str>) -> ExitCode {
    let text = translated(|| command_line::secret_get_usage_text(unknown_name));
    // A closed stderr changes nothing: the exit code still tells the caller.
    writeln!(std::io::stderr(), "{text}").ok();
    ExitCode::from(2)
}

/// `text()` in the user's language, for a call that ends before any window or service starts.
fn translated(text: impl FnOnce() -> String) -> String {
    configure_dev_locale_search_path();
    let _qt_core_app = cxx_qt_lib::QCoreApplication::new();
    KLocalizedString::set_application_domain(&QByteArray::from("kestic"));
    text()
}

/// Says on `stderr`, in the user's language, which argument is unknown and how `kestic` is called,
/// and ends with exit code 2, before any window or service starts.
fn reject_unknown_argument(unknown: &kestic_core::cli::UnknownArgument) -> ExitCode {
    let text = translated(|| command_line::unknown_argument_text(unknown));
    // A closed stderr changes nothing: the exit code still tells the caller.
    writeln!(std::io::stderr(), "{text}").ok();
    ExitCode::from(2)
}

fn main() -> ExitCode {
    // An argument that is not UTF-8 is read lossily, so it ends as an unknown argument instead of
    // a panic.
    let raw_args: Vec<String> = env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    match kestic_core::cli::parse_invocation(
        &raw_args,
        &command_line::WINDOW,
        &command_line::DAEMON,
    ) {
        Ok(kestic_core::cli::Invocation::Window(_)) => {}
        Ok(kestic_core::cli::Invocation::Daemon(args)) => return run_daemon_subcommand(args),
        Ok(kestic_core::cli::Invocation::Secret(args)) => return run_secret_subcommand(args),
        Ok(kestic_core::cli::Invocation::Version) => {
            return match writeln!(
                std::io::stdout(),
                "kestic {}",
                kestic_daemon::daemon_version()
            ) {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => ExitCode::FAILURE,
            };
        }
        Ok(kestic_core::cli::Invocation::Help) => {
            let text = translated(command_line::help_text);
            return match writeln!(std::io::stdout(), "{text}") {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => ExitCode::FAILURE,
            };
        }
        Err(unknown) => return reject_unknown_argument(&unknown),
    }

    cxx_qt::init_crate!(cxx_qt);
    cxx_qt::init_qml_module!("net.daester.kestic");
    #[cfg(feature = "test-harness")]
    if let Some(raw) = flag_value(&raw_args, "--fake-now") {
        if let Err(err) = time_texts::parse_test_now(&raw) {
            eprintln!("kestic: invalid --fake-now: {err}");
            return ExitCode::from(2);
        }
        // SAFETY: Called in single-threaded `main` before constructing QApplication or spawning threads.
        unsafe {
            env::set_var("KESTIC_TEST_NOW", &raw);
        }
    }
    #[cfg(feature = "test-harness")]
    let smoke_opts = parse_smoke_args();
    let launch_cfg = parse_gui_launch_config(&raw_args);
    // Smoke scenes start at the default size, whatever an earlier scene of the same test left;
    // only the scene about the window size reads and writes it.
    #[cfg(feature = "test-harness")]
    let launch_cfg = state_cache::GuiLaunchConfig {
        remember_window_geometry: smoke_opts
            .as_ref()
            .is_none_or(|opts| opts.scenario == "m6-window-size"),
        ..launch_cfg
    };
    state_cache::set_launch_config(launch_cfg);
    configure_dev_locale_search_path();

    let mut app = QApplication::new();
    QGuiApplication::set_desktop_file_name(&QString::from("net.daester.Kestic"));
    KLocalizedString::set_application_domain(&QByteArray::from("kestic"));
    if env::var_os("QT_QUICK_CONTROLS_STYLE").is_none() {
        QQuickStyle::set_style(&QString::from("org.kde.desktop"));
    }

    let mut engine = QQmlApplicationEngine::new();
    if let Some(mut engine_pin) = engine.as_mut() {
        ki18n::setup_localized_context(engine_pin.as_mut().upcast_pin());
        ffi::install_keyboard_handlers(engine_pin.as_mut());
        #[cfg(feature = "test-harness")]
        if let Some(opts) = smoke_opts.as_ref() {
            smoke::ffi::install_m1_smoke_check(
                engine_pin.as_mut(),
                &opts.scenario,
                &opts.screenshot,
                &opts.layout,
                &opts.lang,
            );
        }
        engine_pin.load(&QUrl::from(
            "qrc:/qt/qml/net/daester/kestic/src/window/Main.qml",
        ));
    }

    let code = if let Some(app_pin) = app.as_mut() {
        app_pin.exec()
    } else {
        1
    };
    // The daemon still learns what the window did last (it closed).
    backend::finish_pending_calls(Duration::from_secs(3));
    #[cfg(feature = "test-harness")]
    if smoke_opts.is_some()
        && let Some(engine_pin) = engine.as_mut()
    {
        smoke::ffi::shutdown_smoke_engine(engine_pin);
    }

    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kestic_core::time_text::{Date, DateLength};
    use kestic_daemon::i18n::CallbackSubsTranslator;
    use kestic_i18n::messages::all_backed_up_message;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};
    use std::thread;

    /// AC-M1-12-3: dropping `DaemonTranslatorGuard` resets the global translator to passthrough,
    /// waits for any in-flight callback to finish without deadlocking, and makes all 5 methods on
    /// even a previously cloned `Arc<dyn DaemonTranslator>` fall back without calling `inner`.
    #[test]
    fn ac_m1_12_3_daemon_translator_guard_blocks_in_flight_and_resets_to_passthrough() {
        let entered = Arc::new(AtomicBool::new(false));
        let calls = Arc::new(AtomicUsize::new(0));
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = std::sync::Mutex::new(release_rx);
        let (drop_done_tx, drop_done_rx) = mpsc::channel();

        let entered_cb = Arc::clone(&entered);
        let calls_cb = Arc::clone(&calls);
        let calls_subs = Arc::clone(&calls);
        let calls_plural = Arc::clone(&calls);
        let calls_count = Arc::clone(&calls);
        let calls_date = Arc::clone(&calls);

        let inner = CallbackSubsTranslator {
            translate_fn: move |msgid: &str| {
                calls_cb.fetch_add(1, Ordering::SeqCst);
                if !entered_cb.swap(true, Ordering::SeqCst) {
                    let _ = entered_tx.send(());
                    let _ = release_rx.lock_unpoisoned().recv();
                }
                format!("QT:{msgid}")
            },
            translate_subs_fn: move |msgid: &str, args: &[&str]| {
                calls_subs.fetch_add(1, Ordering::SeqCst);
                format!("QT:{msgid}:{args:?}")
            },
            translate_plural_fn: move |s: &str, _p: &str, n: u64, _args: &[&str]| {
                calls_plural.fetch_add(1, Ordering::SeqCst);
                format!("QT:{n}:{s}")
            },
            format_count_fn: move |n: i64| {
                calls_count.fetch_add(1, Ordering::SeqCst);
                format!("QT:{n}")
            },
            format_date_fn: move |d: Date, _l: DateLength| {
                calls_date.fetch_add(1, Ordering::SeqCst);
                format!("QT:{d}")
            },
        };

        let (cloned, guard) = install_guarded_daemon_translator(inner);

        let worker = thread::spawn(|| kestic_daemon::i18n::tr(&all_backed_up_message()));
        entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("callback entered");

        let dropper = thread::spawn(move || {
            drop(guard);
            let _ = drop_done_tx.send(());
        });
        assert!(
            drop_done_rx
                .recv_timeout(Duration::from_millis(120))
                .is_err(),
            "DaemonTranslatorGuard::drop must wait for in-flight callback"
        );
        release_tx.send(()).expect("release in-flight callback");
        assert!(worker.join().expect("worker").starts_with("QT:"));
        drop_done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("drop finished");
        dropper.join().expect("dropper");

        let calls_after_drop = calls.load(Ordering::SeqCst);
        let msg = all_backed_up_message();
        assert_eq!(kestic_daemon::i18n::tr(&msg), msg.msgid);
        assert_eq!(cloned.translate("hello"), "hello");
        assert_eq!(cloned.translate_subs("Backup %1", &["Docs"]), "Backup Docs");
        assert_eq!(
            cloned.translate_plural("%1 file", "%1 files", 1, &[]),
            "1 file"
        );
        assert_eq!(
            cloned.translate_plural("%1 file", "%1 files", 2, &[]),
            "2 files"
        );
        assert_eq!(cloned.format_count(42), "42");
        let date = Date::constant(2026, 12, 22);
        assert_eq!(cloned.format_date(date, DateLength::Short), "2026-12-22");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            calls_after_drop,
            "inner callback must never be invoked after DaemonTranslatorGuard drops"
        );
    }
}
