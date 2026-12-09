// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #376 offscreen GUI smoke test: while `BackupSummaryDto.meta_pending` is true, the
//! backup row and backup detail show «Metadaten ausstehend», and once written it hides; History
//! and RunDetail show `RunKind::Meta` with a backup reference with its own texts (wide/narrow,
//! en/de).

use crate::common;

use common::m3::{
    M3Rig, StdFakes, backup_summary, connect_rest_repo, latest_variant, wait_for_state,
};
use common::run_isolated_test;
use kestic_core::model::{Destination, DestinationKind, RunKind, RunStatus, Schedule, TimeOfDay};
use kestic_core::schedule::scheduler::PauseDuration;
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::tools::RestServerGuard;
use std::path::Path;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-01 09:00:00 UTC);
const WRITE_TIMEOUT: Duration = Duration::from_secs(60);

fn smoke(root: &Path, scene: &str, (layout, lang): (&str, &str), env: &[(&str, &str)]) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(
        scene,
        layout,
        lang,
        &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
        &[],
        env,
    );
}

/// Issue #376 (AC #376-1, #376-2, #376-3): backup row and detail show «Metadata pending» while
/// `meta_pending` is true and hide it once written; History and RunDetail show `RunKind::Meta`
/// with a backup reference using its own texts (wide/narrow, en/de).
#[test]
fn ac_m6_04_gui_meta_pending_and_history() {
    run_isolated_test(
        "ac_m6_04_gui_meta_pending_and_history",
        "KESTIC_M6_04_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "M604GUI",
                KESTIC_BUS_NAME,
                START,
                |o| {
                    o.enable_meta_snapshots = true;
                },
            );
            let mut rest = RestServerGuard::start_no_auth(&rig.root.join(&rig.sub).join("rest"));
            let dest = Destination::new(
                "Rest",
                DestinationKind::Rest {
                    url: rest.url.clone(),
                    username: None,
                },
            )
            .expect("rest destination");
            connect_rest_repo(&rig.daemon.client, &rig.variant.bin, &rest, &dest);
            let backup = rig.add_backup_to(&dest, "Documents", |_| {});

            let client = &rig.daemon.client;
            wait_for_state(client, WRITE_TIMEOUT, "initial metadata run", |s| {
                !backup_summary(s, &backup.id).meta_pending
                    && s.recent_runs.iter().any(|r| {
                        matches!(r.kind(), RunKind::Meta { backup_id: Some(b) } if b == backup.id)
                            && r.status() == RunStatus::Ok
                    })
            });

            let meta_run_id = client
                .get_state()
                .expect("GetState")
                .recent_runs
                .into_iter()
                .find(|r| {
                    matches!(r.kind(), RunKind::Meta { backup_id: Some(b) } if b == backup.id)
                        && r.status() == RunStatus::Ok
                })
                .expect("meta run")
                .id()
                .clone();

            client
                .pause_backup(backup.id.as_str(), &PauseDuration::Hours { hours: 1 })
                .expect("PauseBackup");
            rest.stop();
            let mut current = client
                .get_state()
                .expect("GetState")
                .backups
                .into_iter()
                .find(|b| b.backup.id == backup.id)
                .expect("backup summary");
            current.backup.schedule = Schedule::Daily {
                time: TimeOfDay::new(23, 15).expect("valid time"),
            };
            client
                .update_backup(&current.backup, &current.revision)
                .expect("UpdateBackup");

            assert!(
                backup_summary(&client.get_state().expect("GetState"), &backup.id).meta_pending,
                "meta_pending must be true while destination is stopped"
            );

            let env = [("KESTIC_SMOKE_META_RUN_ID", meta_run_id.as_str())];
            for variant in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                smoke(root, "m6-forms-meta-pending", variant, &env);
            }

            rest = rest.restart();
            client
                .resume_backup(backup.id.as_str())
                .expect("ResumeBackup");
            client.check_availability(true).expect("CheckAvailability");
            wait_for_state(
                client,
                WRITE_TIMEOUT,
                "metadata written after restart",
                |s| !backup_summary(s, &backup.id).meta_pending,
            );

            smoke(root, "m6-forms-meta-cleared", ("wide", "en"), &[]);

            drop(rest);
            rig.daemon.stop();
        },
    );
}
