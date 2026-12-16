// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Integration test for M1-S16 (`AC-M1-16-1`, `AC-M1-16-2`): full EN/DE localization in GUI & daemon.

use kestic_core::config::{AppConfig, save_config};
use kestic_core::model::ResticProvider;
use kestic_test_support::gui::{
    DaemonProcessGuard, IsolatedEnv, PrivateDbusGuard, SmokeContext, find_kestic_binary,
};
use kestic_test_support::tools::built_catalog;
use std::fs;
use std::path::PathBuf;

fn run_lang_smoke(lang: &str, screenshot_rel: &str) {
    if lang != "en" {
        let built_mo = built_catalog(lang);
        assert!(
            built_mo.is_file(),
            "compiled {lang} catalog missing at {}",
            built_mo.display()
        );
        assert!(
            fs::metadata(&built_mo).expect("stat kestic.mo").len() > 0,
            "compiled {lang} catalog at {} is empty",
            built_mo.display()
        );
    }

    let iso = IsolatedEnv::create(&format!("s16-{lang}"), None);
    let cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: PathBuf::from("/nonexistent/kestic-missing-restic"),
        },
        ..AppConfig::default()
    };
    save_config(&iso.config_path(), &cfg).expect("save config");

    let kestic = find_kestic_binary();
    let dbus = PrivateDbusGuard::start();
    let _keyring = iso.start_keyring(&dbus.address);
    let _daemon = DaemonProcessGuard::spawn(&kestic, &iso, &dbus.address, lang);
    SmokeContext {
        kestic_bin: &kestic,
        iso: &iso,
        dbus_addr: &dbus.address,
    }
    .run(
        "blocking-restic_unavailable",
        "wide",
        lang,
        screenshot_rel,
        &[],
    );
}

/// AC-M1-16-1, AC-M1-16-2 & AC-M9-216-1 (d): Verifies GUI and daemon KI18n translation in EN,
/// DE, and DE_CH (and verifies compiled `de_LI` catalog presence).
#[test]
fn ac_m1_16_1_and_16_2_ki18n_en_and_de_in_gui_and_daemon() {
    let de_li_mo = built_catalog("de_LI");
    assert!(
        de_li_mo.is_file() && fs::metadata(&de_li_mo).expect("stat de_LI kestic.mo").len() > 0,
        "compiled de_LI catalog missing or empty at {}",
        de_li_mo.display()
    );
    run_lang_smoke("en", "target/smoke-artifacts/m1-s16-en.png");
    run_lang_smoke("de", "target/smoke-artifacts/m1-s16-de.png");
    run_lang_smoke("de_CH", "target/smoke-artifacts/m1-s16-de_CH.png");
}
