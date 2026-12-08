// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S40d (`AC-M6-40-7`): the tray menu names the next backup the way the card does
//! («Next backup: tomorrow 12:00»), read over `com.canonical.dbusmenu`, English and German; a
//! new day renames it.

use crate::common;

use common::m3::{M3Rig, StdFakes, latest_variant};
use common::{
    CapturedKesticSignal, KesticSignalCollector, fetch_dbusmenu_items, run_isolated_test,
    wait_for_sni_service,
};
use kestic_core::schedule::scheduler::TimezoneSpec;
use kestic_core::time_text::next_backup_text;
use kestic_daemon::dbus_api::{KESTIC_INTERFACE_V1, KESTIC_OBJECT_PATH, OverallStatusDto};
use kestic_daemon::i18n::DaemonTimeFormat;
use kestic_test_support::wait::{try_poll_within, wait_until_within};
use std::path::Path;
use std::time::Duration;
use time::macros::datetime;

/// 14:00 in Zurich, the time zone of the test daemon; its backups run daily at 12:00.
const NOW: time::OffsetDateTime = datetime!(2026-12-01 13:00:00 UTC);

/// The labels of the tray menu once it lists a line starting with `prefix`, with that line.
fn next_backup_line(root: &Path, lang: &str, prefix: &str) -> (String, Vec<String>) {
    common::po_translator::set_daemon_language(lang);
    let fakes = StdFakes::start();
    let variant = latest_variant();
    let sub = variant.sub(&format!("TrayTimes{lang}"));
    let rig = M3Rig::start_on(
        root,
        &variant,
        &sub,
        &variant.bus_name(&format!("TrayTimes{lang}")),
        NOW,
        |opts| opts.enable_scheduler = false,
    );
    let dest = rig.add_destination("NAS", |_| {});
    rig.add_backup_to(&dest, "Home", |_| {});
    let sni_service = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));
    let mut labels = Vec::new();
    wait_until_within(
        Duration::from_secs(10),
        "the tray menu lists the next backup",
        || {
            labels = fetch_dbusmenu_items(&fakes.sni_conn, &sni_service)
                .into_iter()
                .map(|e| e.label)
                .collect();
            labels.iter().any(|l| l.starts_with(prefix))
        },
    );
    rig.daemon.stop();
    let line = labels
        .iter()
        .find(|l| l.starts_with(prefix))
        .cloned()
        .unwrap_or_default();
    (line, labels)
}

/// AC-M6-40-7 (a) and (b), tray side in English: the menu line names the next backup relative
/// to the daemon's clock, «Next backup: tomorrow 12:00», (b) the same text the core gives the
/// card for that moment.
#[test]
fn ac_m6_40_7_tray_next_backup_line_en() {
    run_isolated_test(
        "ac_m6_40_7_tray_next_backup_line_en",
        "KESTIC_M6_40_7_TRAY_EN_INNER",
        |root| {
            let (line, labels) = next_backup_line(root, "en", "Next backup:");
            assert_eq!(
                line, "Next backup: tomorrow 12:00",
                "(a) tray line: {labels:?}"
            );
            let card = next_backup_text(
                datetime!(2026-12-02 11:00:00 UTC),
                NOW,
                &TimezoneSpec::Named("Europe/Zurich".to_string()),
                &DaemonTimeFormat,
            );
            assert_eq!(line, card, "(b) tray and card text");
        },
    );
}

/// AC-M6-40-7 (a), tray side in German: «Nächstes Backup: morgen 12:00».
#[test]
fn ac_m6_40_7_tray_next_backup_line_de() {
    run_isolated_test(
        "ac_m6_40_7_tray_next_backup_line_de",
        "KESTIC_M6_40_7_TRAY_DE_INNER",
        |root| {
            let (line, labels) = next_backup_line(root, "de", "Nächstes Backup:");
            assert_eq!(
                line, "Nächstes Backup: morgen 12:00",
                "(a) tray line: {labels:?}"
            );
        },
    );
}

/// AC-M6-40-7 (a): the day names follow the daemon's clock past midnight. At 23:59 the tray
/// names the next backup «tomorrow 12:00»; 90 seconds later, past midnight and with no other
/// event, the daemon sends the GUI a new state for the new day, and the tray says «today 12:00».
#[test]
fn ac_m6_40_7_new_day_renames_the_next_backup() {
    run_isolated_test(
        "ac_m6_40_7_new_day_renames_the_next_backup",
        "KESTIC_M6_40_7_MIDNIGHT_INNER",
        |root| {
            common::po_translator::set_daemon_language("en");
            let fakes = StdFakes::start();
            let variant = latest_variant();
            let sub = variant.sub("TrayTimesMidnight");
            let bus_name = variant.bus_name("TrayTimesMidnight");
            let rig = M3Rig::start_on(
                root,
                &variant,
                &sub,
                &bus_name,
                datetime!(2026-12-01 22:59:00 UTC),
                |_| {},
            );
            let dest = rig.add_destination("NAS", |_| {});
            rig.add_backup_to(&dest, "Home", |_| {});
            let sni_service = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));
            let tray_lists = |expected: &str| {
                let mut labels = Vec::new();
                let found = try_poll_within(Duration::from_secs(10), || {
                    labels = fetch_dbusmenu_items(&fakes.sni_conn, &sni_service)
                        .into_iter()
                        .map(|e| e.label)
                        .collect::<Vec<_>>();
                    labels.iter().any(|l| l == expected).then_some(())
                })
                .is_some();
                (found, labels)
            };
            let (before, labels) = tray_lists("Next backup: tomorrow 12:00");
            assert!(before, "(a) tray before midnight: {labels:?}");

            let signals =
                KesticSignalCollector::start(&bus_name, KESTIC_OBJECT_PATH, KESTIC_INTERFACE_V1);
            // 00:00:30 in Zurich.
            let midnight = datetime!(2026-12-01 23:00:30 UTC);
            rig.clock.set(midnight);
            let new_day_state = |sigs: &[CapturedKesticSignal]| {
                sigs.iter().any(|s| match s {
                    CapturedKesticSignal::StatusChanged(json) => {
                        serde_json::from_str::<OverallStatusDto>(json)
                            .is_ok_and(|st| st.now_unix >= midnight.unix_timestamp())
                    }
                    _ => false,
                })
            };
            let captured = signals.wait_until(Duration::from_secs(10), new_day_state);
            assert!(
                new_day_state(&captured),
                "(a) the GUI gets the state of the new day: {captured:?}"
            );
            let (after, labels) = tray_lists("Next backup: today 12:00");
            assert!(after, "(a) tray after midnight: {labels:?}");
            rig.daemon.stop();
        },
    );
}
