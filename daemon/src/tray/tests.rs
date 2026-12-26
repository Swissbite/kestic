// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::dbus_api::RunProgressPhase;

fn header_labels(state: KesticTrayState) -> Vec<String> {
    let tray = KesticTray {
        state,
        action_tx: None,
        quit_tx: None,
        about_to_show: None,
    };
    tray.build_status_header_items()
        .into_iter()
        .filter_map(|item| match item {
            MenuItem::Standard(s) => Some(s.label),
            _ => None,
        })
        .collect()
}

fn running(name: &str, percent: f64) -> ActiveRunProgressDto {
    ActiveRunProgressDto {
        kind: kestic_i18n::codes::RunKindCode::Backup,
        run_id: "r1".to_string(),
        backup_id: Some("b1".to_string()),
        backup_name: name.to_string(),
        phase: RunProgressPhase::ScanFinished,
        percent_done: percent,
        bytes_done: 0,
        total_bytes: 0,
        files_done: 0,
        speed_bps: 0,
        seconds_remaining: 0,
        errors: 0,
    }
}

/// With one running backup the menu lists «quelle: backing up · 46%» once, not in both
/// headline and run line.
#[test]
fn acceptance_single_running_backup_is_listed_once() {
    let run = running("quelle", 46.0);
    let headline = active_run_line(&run);
    let labels = header_labels(KesticTrayState {
        status_line: headline.clone(),
        running_run: Some(run),
        ..KesticTrayState::default()
    });

    assert_eq!(labels.iter().filter(|l| **l == headline).count(), 1);
}

/// The run line stays when the headline says something else (e.g. a failed backup).
#[test]
fn acceptance_run_line_stays_below_a_different_headline() {
    let run = running("quelle", 40.0);
    let run_line = active_run_line(&run);
    let labels = header_labels(KesticTrayState {
        status_line: "1 backup failed".to_string(),
        running_run: Some(run),
        ..KesticTrayState::default()
    });

    assert_eq!(labels, vec!["1 backup failed".to_string(), run_line]);
}

#[test]
fn ac_m8_552_5_tray_active_mount_items() {
    let (tx, _rx) = mpsc::channel();
    let tray = KesticTray {
        state: KesticTrayState {
            active_mounts: vec![TrayMountItem {
                destination_id: "22222222".to_string(),
                destination_name: "NAS".to_string(),
                open_path: "/run/user/1000/kestic/mounts/22222222/ids/a1b2c3d4".to_string(),
            }],
            ..KesticTrayState::default()
        },
        action_tx: Some(tx),
        quit_tx: None,
        about_to_show: None,
    };
    let items = tray.build_menu();
    let labels: Vec<String> = items
        .into_iter()
        .filter_map(|item| match item {
            MenuItem::Standard(std_item) => Some(std_item.label),
            _ => None,
        })
        .collect();
    assert!(
        labels
            .iter()
            .any(|l| l.contains("NAS") && l.contains("Open"))
    );
    assert!(
        labels
            .iter()
            .any(|l| l.contains("NAS") && l.contains("Unmount"))
    );
}
