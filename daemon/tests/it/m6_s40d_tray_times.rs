// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S40d (`AC-M6-40-7`): the tray menu names the next backup the way the card does
//! («Next backup: tomorrow 12:00»), read over `com.canonical.dbusmenu`, and a new day renames it
//! to «today 12:00» without any other event (EN & DE card+tray parity is also checked by
//! `m6_s40d_gui_smoke`).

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
use kestic_test_support::wait::try_poll_within;
use std::time::Duration;
use time::macros::datetime;

/// AC-M6-40-7 (a), (b): the day names follow the daemon's clock past midnight and match the card
/// text from `core`. At 23:59 the tray names the next backup «tomorrow 12:00»; 90 seconds later,
/// past midnight and with no other event, the daemon sends the GUI a new state for the new day,
/// and the tray says «today 12:00».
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
            let before_midnight = datetime!(2026-12-01 22:59:00 UTC);
            let slot_utc = datetime!(2026-12-02 11:00:00 UTC);
            let tz = TimezoneSpec::Named("Europe/Zurich".to_string());
            let rig = M3Rig::start_on(root, &variant, &sub, &bus_name, before_midnight, |_| {});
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
            let expected_before = "Next backup: tomorrow 12:00";
            let (before, labels) = tray_lists(expected_before);
            assert!(before, "(a) tray before midnight: {labels:?}");
            assert_eq!(
                expected_before,
                next_backup_text(slot_utc, before_midnight, &tz, &DaemonTimeFormat),
                "(b) tray and card text before midnight"
            );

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
            let expected_after = "Next backup: today 12:00";
            let (after, labels) = tray_lists(expected_after);
            assert!(after, "(a) tray after midnight: {labels:?}");
            assert_eq!(
                expected_after,
                next_backup_text(slot_utc, midnight, &tz, &DaemonTimeFormat),
                "(b) tray and card text after midnight"
            );
            rig.daemon.stop();
        },
    );
}
