// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #366 offscreen GUI smoke test: in the REST form (add and edit), an `http://` address
//! shows the hint «Unencrypted connection» below the address without blocking, `https://` does
//! not, and switching from `http://` to `https://` removes it.

use crate::common;

use common::m3::{FakeSetup, M3Rig, StdFakes, connect_rest_repo, latest_variant};
use common::run_isolated_test;
use kestic_core::model::{Destination, DestinationKind};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::tools::RestServerGuard;
use time::macros::datetime;

/// Issue #366: in «Add Destination» and on the edit page of a REST destination, in English and
/// German, (a) `http://…` shows the hint below the address (not blocking), (b) `https://…` does
/// not, and (c) changing from `http://` to `https://` removes it. Screenshots of both forms.
#[test]
fn ac_366_gui_rest_http_hint() {
    run_isolated_test(
        "ac_366_gui_rest_http_hint",
        "KESTIC_366_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |_| {},
            );
            let server = RestServerGuard::start_no_auth(&root.join("rest-data"));
            let dest = Destination::new(
                "NAS",
                DestinationKind::Rest {
                    url: server.url.clone(),
                    username: None,
                },
            )
            .expect("REST destination");
            connect_rest_repo(&rig.daemon.client, &rig.variant.bin, &server, &dest);
            let config_before = std::fs::read(&rig.daemon.config_path).expect("config");
            let http_url = format!("{}/", server.url);
            let https_url = http_url.replacen("http://", "https://", 1);

            let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let smoke = kestic_test_support::gui::SmokeContext {
                kestic_bin: &common::find_kestic_binary(),
                iso: &iso,
                dbus_addr: &dbus_addr,
            };
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                smoke.run_with_env(
                    "m6-forms-rest-http-hint",
                    layout,
                    lang,
                    &format!(
                        "target/smoke-artifacts/m6-forms-rest-http-hint-wizard-{layout}-{lang}.png"
                    ),
                    &[],
                    &[
                        ("KESTIC_SMOKE_HTTP_URL", &http_url),
                        ("KESTIC_SMOKE_HTTPS_URL", &https_url),
                        ("KESTIC_SMOKE_DEST_ID", dest.id.as_str()),
                    ],
                );
            }
            assert_eq!(
                std::fs::read(&rig.daemon.config_path).expect("config"),
                config_before,
                "nothing saved"
            );
            rig.daemon.stop();
        },
    );
}
