// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of `i18n` (kept in their own file, NFR-12 file size).

use super::*;
use kestic_daemon::dbus_api::*;

/// #203, GUI side (German «25 %»: smoke scene `m3-overview-progress-percent`):
/// (a) `format_percent` puts the number from `QLocale` into the catalog's pattern, English «25%»
/// without a catalog, and (b) a message with a percentage is translated through it.
#[test]
fn m5_203_gui_percent_goes_through_format_percent() {
    let count = ffi::format_count(25);
    // (a)
    assert_eq!(format_percent(25), format!("{count}%"), "(a)");
    // (b)
    let message =
        kestic_i18n::messages::active_run_message(&kestic_i18n::messages::ActiveRunInfo {
            name: "Docs",
            kind: kestic_i18n::codes::RunKindCode::Backup,
            phase: RunProgressPhase::ScanFinished,
            percent_done: 25.0,
            errors: 0,
        });
    assert_eq!(tr(&message), format!("Docs: backing up · {count}%"), "(b)");
}

/// #203, GUI side: the number of a percentage comes from `QLocale`; in an Arabic locale it has
/// Arabic-Indic digits. `QLocale` reads the locale once from the environment, so the check runs
/// in a child process of this test binary with `LC_ALL` set.
#[test]
fn m5_203_gui_percent_number_comes_from_qlocale() {
    const CHILD: &str = "KESTIC_TEST_PERCENT_CHILD";
    if std::env::var_os(CHILD).is_some() {
        assert_eq!(
            format_percent(25),
            "\u{662}\u{665}%",
            "(a) Arabic-Indic digits"
        );
        return;
    }
    let exe = std::env::current_exe().expect("test binary");
    let output = std::process::Command::new(exe)
        .args([
            "--exact",
            "i18n::tests::m5_203_gui_percent_number_comes_from_qlocale",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, "1")
        .env("LC_ALL", "ar_EG.UTF-8")
        .env("LANGUAGE", "en")
        .output()
        .expect("child test");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "(a) child failed: {stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains("1 passed"),
        "(a) child ran the check: {stdout}"
    );
}

/// AC-M7-386-3, AC-M7-386-7: `dbus_error_text` translates each `KeyFlowCode` inside
/// `KeyFlowFailed` to a specific actionable message rather than the generic fallback.
#[test]
fn ac_m7_386_dbus_error_text_translates_key_flow_codes() {
    use kestic_i18n::codes::KeyFlowCode;
    let generic = tr(&ServiceErrorCode::KeyFlowFailed.message());
    for code in [
        KeyFlowCode::PasswordViaEnv,
        KeyFlowCode::PasswordInUse,
        KeyFlowCode::StoredPasswordWrong,
        KeyFlowCode::SecretNotSecured,
        KeyFlowCode::OldDailyKeyPending,
        KeyFlowCode::OldDailyKeyKept,
        KeyFlowCode::RuntimeDirUnusable,
        KeyFlowCode::RemovalRefused,
    ] {
        let text = dbus_error_text(&KesticDbusError::KeyFlowFailed(code.as_str().to_owned()));
        assert!(!text.is_empty(), "{code:?} must have non-empty text");
        assert_ne!(
            text, generic,
            "{code:?} must translate to its specific message, not generic KeyFlowFailed"
        );
    }
    let env_text = dbus_error_text(&KesticDbusError::KeyFlowFailed(
        KeyFlowCode::PasswordViaEnv.as_str().to_owned(),
    ));
    assert!(
        env_text.to_lowercase().contains("environment")
            && env_text.to_lowercase().contains("shell"),
        "password_via_env must mention environment variable and shell: {env_text}"
    );
}

/// AC-M9-216-1 (c): `de` (and `de_AT` fallback) render standard German (`Größe`, `25\u{a0}%`,
/// `„…“`), while generated `de_CH` and `de_LI` render Swiss German (`Grösse`, `25%`, `«…»`).
#[test]
fn ac_m9_216_1_locale_variants_de_de_ch_de_li_and_de_at_fallback() {
    const CHILD: &str = "KESTIC_TEST_LOCALE_VARIANT_CHILD";
    if let Ok(lang) = std::env::var(CHILD) {
        let _qt_core_app = cxx_qt_lib::QCoreApplication::new();
        cxx_kde_frameworks::ki18n::KLocalizedString::set_application_domain(
            &cxx_qt_lib::QByteArray::from("kestic"),
        );
        let size = i18n("Size").to_string();
        let percent = format_percent(25);
        let quoted = i18n("Cannot safely restore to %1. Choose ‘Into a new folder’ instead.")
            .subs(&["/tmp"]);
        match lang.as_str() {
            "de" | "de_AT" | "fr:de_AT" => {
                assert_eq!(size, "Größe", "{lang}: Size");
                assert_eq!(percent, "25\u{a0}%", "{lang}: percent");
                assert!(
                    quoted.contains("„In neuen Ordner“"),
                    "{lang}: expected German quotes in {quoted:?}"
                );
            }
            "de_CH" | "de_LI" | "fr:de_LI" => {
                assert_eq!(size, "Grösse", "{lang}: Size");
                assert_eq!(percent, "25%", "{lang}: percent");
                assert!(
                    quoted.contains("«In neuen Ordner»"),
                    "{lang}: expected Swiss guillemets in {quoted:?}"
                );
            }
            "en" | "fr" | "C" | "en:de" => {
                assert_eq!(size, "Size", "{lang}: Size");
                assert_eq!(percent, "25%", "{lang}: percent");
                assert!(
                    quoted.contains("‘Into a new folder’"),
                    "{lang}: expected English quotes in {quoted:?}"
                );
            }
            other => panic!("unexpected child lang: {other}"),
        }
        return;
    }

    let dev_locale_dir = std::path::PathBuf::from(env!("KESTIC_DEV_LOCALE_DIR"));
    let data_root = dev_locale_dir
        .parent()
        .expect("KESTIC_DEV_LOCALE_DIR has parent data root");
    let exe = std::env::current_exe().expect("test binary");
    for lang in [
        "de", "de_CH", "de_LI", "de_AT", "en", "fr", "C", "fr:de_AT", "fr:de_LI", "en:de",
    ] {
        let output = std::process::Command::new(&exe)
            .args([
                "--exact",
                "i18n::tests::ac_m9_216_1_locale_variants_de_de_ch_de_li_and_de_at_fallback",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD, lang)
            .env("XDG_DATA_DIRS", data_root)
            .env("LANG", "en_US.UTF-8")
            .env("LANGUAGE", lang)
            .env_remove("LC_ALL")
            .env_remove("LC_MESSAGES")
            .output()
            .expect("child test");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "locale {lang} child failed:\n{stdout}\n{stderr}"
        );
        assert!(
            stdout.contains("1 passed"),
            "locale {lang} child did not run check: {stdout}"
        );
    }
}
