// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #787 offscreen GUI smoke test: `WrappedToolTip` dark-theme drop shadow (no white glow),
//! `V-07` Kirigami.Units spacing tokens, single open tooltip per window, binding-safe closing,
//! and closing on window deactivation across dark/light themes, wide/narrow layouts, and EN/DE.

use crate::common;

use common::m3::{backup_summary, no_run_conditions, wait_for_state};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::model::{Backup, RunStatus};
use kestic_test_support::gui::{
    DARK_ICON_THEME_ENV, IsolatedEnv, SmokeContext, assert_smoke_png, remove_smoke_png,
    set_dark_theme,
};
use std::time::Duration;
use time::macros::datetime;

fn no_conditions(b: &mut Backup) {
    b.run_conditions = no_run_conditions();
}

/// Issue #787 (#787-1 & #787-2): verifies dark & light `WrappedToolTip` drop-shadow RGBA + rendered
/// dark-mode halo luminance, `V-07` spacing tokens, single-tooltip exclusivity across cards/siblings,
/// `visible:` binding survival after closing, and closing when the host window becomes inactive.
#[test]
fn ac_m15_787_wrapped_tooltip_dark_shadow_and_exclusivity() {
    run_isolated_test(
        "ac_m15_787_wrapped_tooltip_dark_shadow_and_exclusivity",
        "KESTIC_M15_787_GUI_INNER",
        |root| {
            let smoke_rig = common::rigs::GuiSmokeRig::start_with(
                root,
                datetime!(2026-12-01 13:00:00 UTC),
                |o| {
                    o.enable_scheduler = false;
                },
            );
            let rig = &smoke_rig.rig;
            let dest = rig.add_destination("NAS", |_| {});
            let home = rig.add_backup_to(&dest, "Home", no_conditions);
            let docs = rig.add_backup_to(&dest, "Dokumente", no_conditions);

            for backup in [&home, &docs] {
                rig.daemon
                    .client
                    .start_backup(backup.id.as_str())
                    .expect("start backup");
                wait_for_state(
                    &rig.daemon.client,
                    Duration::from_secs(30),
                    "backup run completes",
                    |s| {
                        let b = backup_summary(s, &backup.id);
                        b.active_run.is_none()
                            && b.last_run
                                .as_ref()
                                .is_some_and(|run| run.status() == RunStatus::Ok)
                    },
                );
            }

            let iso = IsolatedEnv::adopt(root);
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let ctx = SmokeContext {
                kestic_bin: &find_kestic_binary(),
                iso: &iso,
                dbus_addr: &dbus_addr,
            };

            let cases = [
                ("wide", "en", true, "m15-787-tooltip-dark-wide-en.png"),
                ("wide", "de", true, "m15-787-tooltip-dark-wide-de.png"),
                ("wide", "en", false, "m15-787-tooltip-light-wide-en.png"),
                ("narrow", "de", true, "m15-787-tooltip-dark-narrow-de.png"),
            ];

            for (layout, lang, dark, shot_name) in cases {
                common::po_translator::set_daemon_language(lang);
                set_dark_theme(&iso.cfg, dark);
                let rel_shot = format!("target/smoke-artifacts/{shot_name}");
                remove_smoke_png(&rel_shot);

                let mut extra_env: Vec<(&str, &str)> = vec![
                    ("TZ", "Europe/Zurich"),
                    ("KESTIC_SMOKE_EXPECT_DARK", if dark { "1" } else { "0" }),
                ];
                if dark {
                    extra_env.push(DARK_ICON_THEME_ENV);
                }

                ctx.run_with_env("m15-787-tooltip", layout, lang, &rel_shot, &[], &extra_env);

                if layout == "wide" {
                    assert_smoke_png(&rel_shot, (1180, 740));
                }
            }

            set_dark_theme(&iso.cfg, false);
            smoke_rig.stop();
        },
    );
}
