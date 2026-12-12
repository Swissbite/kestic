// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S40d offscreen GUI smoke test against an in-process daemon on an isolated session bus: the
//! card names the next backup with the same text as the tray menu of that daemon, and the
//! tooltips give the exact date. English and German.

use crate::common;

use common::m3::{M3Rig, StdFakes, backup_summary, latest_variant, wait_for_state};
use common::{fetch_dbusmenu_items, run_isolated_test, wait_for_sni_service};
use kestic_core::model::{Backup, RunConditions, RunStatus};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::path::Path;
use std::time::Duration;
use time::macros::datetime;

fn no_conditions(b: &mut Backup) {
    b.run_conditions = RunConditions {
        require_ac_power: false,
        require_network: false,
        ..RunConditions::default()
    };
}

/// The texts of the card: next backup, its tooltip, status line, its tooltip.
struct Card {
    next: String,
    next_tooltip: String,
    status: String,
    status_tooltip: String,
}

/// Starts a daemon at 14:00 in Zurich with the backup «Home» (daily at 12:00) after one
/// successful run, shows the overview in `lang` and returns the card's texts and the tray's
/// line starting with `tray_prefix`.
fn card_and_tray(root: &Path, lang: &str, tray_prefix: &str) -> (Card, String) {
    common::po_translator::set_daemon_language(lang);
    let fakes = StdFakes::start();
    let rig = M3Rig::start_on(
        root,
        &latest_variant(),
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-12-01 13:00:00 UTC),
        |o| o.enable_scheduler = false,
    );
    let dest = rig.add_destination("NAS", |_| {});
    let home = rig.add_backup_to(&dest, "Home", no_conditions);
    rig.daemon
        .client
        .start_backup(home.id.as_str())
        .expect("start backup");
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(30),
        "run end",
        |s| {
            let b = backup_summary(s, &home.id);
            b.active_run.is_none()
                && b.last_run
                    .as_ref()
                    .is_some_and(|run| run.status() == RunStatus::Ok)
        },
    );

    let sni_service = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));
    let mut tray = String::new();
    wait_until_within(
        Duration::from_secs(10),
        "the tray menu lists the next backup",
        || {
            tray = fetch_dbusmenu_items(&fakes.sni_conn, &sni_service)
                .into_iter()
                .map(|e| e.label)
                .find(|l| l.starts_with(tray_prefix))
                .unwrap_or_default();
            !tray.is_empty()
        },
    );

    let dump = root.join(format!("times-card-{lang}.txt"));
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(
        "m6-forms-times-card",
        "wide",
        lang,
        &format!("target/smoke-artifacts/m6-forms-times-card-wide-{lang}.png"),
        &[],
        &[
            ("KESTIC_SMOKE_TEXT_DUMP", dump.to_str().expect("utf-8 path")),
            ("TZ", "Europe/Zurich"),
        ],
    );
    rig.daemon.stop();
    let text = fs::read_to_string(&dump).expect("read the text dump");
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    assert_eq!(lines.len(), 4, "the card's texts: {lines:?}");
    let card = Card {
        next: lines[0].clone(),
        next_tooltip: lines[1].clone(),
        status: lines[2].clone(),
        status_tooltip: lines[3].clone(),
    };
    (card, tray)
}

/// AC-M6-40-7 (a), (b), English: (a) the card names the next backup «Next backup: tomorrow
/// 12:00», its tooltip and the status line's tooltip give the exact date in the locale's long
/// format; (b) the tray menu shows the same text.
#[test]
fn ac_m6_40_7_card_and_tray_en() {
    run_isolated_test(
        "ac_m6_40_7_card_and_tray_en",
        "KESTIC_M6_40_7_GUI_EN_INNER",
        |root| {
            let (card, tray) = card_and_tray(root, "en", "Next backup:");
            assert_eq!(card.next, "Next backup: tomorrow 12:00", "(a) card");
            assert_eq!(
                card.next_tooltip, "Wednesday, December 2, 2026 12:00",
                "(a) tooltip of the next backup"
            );
            assert!(
                card.status_tooltip
                    .starts_with("Tuesday, December 1, 2026 "),
                "(a) tooltip of the status line «{}»: {:?}",
                card.status,
                card.status_tooltip
            );
            assert_eq!(card.next, tray, "(b) card and tray");
        },
    );
}

/// AC-M6-40-7 (a), (b), German: (a) «Nächstes Backup: morgen 12:00» on the card, the tooltip in
/// the German long date format; (b) the same text in the tray.
#[test]
fn ac_m6_40_7_card_and_tray_de() {
    run_isolated_test(
        "ac_m6_40_7_card_and_tray_de",
        "KESTIC_M6_40_7_GUI_DE_INNER",
        |root| {
            let (card, tray) = card_and_tray(root, "de", "Nächstes Backup:");
            assert_eq!(card.next, "Nächstes Backup: morgen 12:00", "(a) card");
            assert_eq!(
                card.next_tooltip, "Mittwoch, 2. Dezember 2026 12:00",
                "(a) tooltip of the next backup"
            );
            assert_eq!(card.next, tray, "(b) card and tray");
        },
    );
}
