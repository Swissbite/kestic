// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S01a unit tests: onboarding defaults (`AC-M6-01-2`) and target-type sorting (`AC-M6-01-3`).

use kestic_core::destination::types::{
    DestinationTypeCard, RequiredProgram, cards_ready_first, destination_types,
};
use kestic_core::excludes::{onboarding_default_excludes, user_downloads_dir};
use kestic_core::model::{KeepCount, RetentionPolicy, Schedule};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use tempfile::TempDir;

#[test]
fn ac_m6_01_2_onboarding_defaults() {
    let tmp = TempDir::new().expect("tempdir");
    let home = tmp.path().join("home");
    let xdg_cfg = tmp.path().join("config");
    fs::create_dir_all(&home).expect("home");
    fs::create_dir_all(&xdg_cfg).expect("xdg_cfg");

    // Fallback when user-dirs.dirs is absent -> $HOME/Downloads
    assert_eq!(
        user_downloads_dir(Some(&home), Some(&xdg_cfg)),
        Some(home.join("Downloads")),
        "(d) fallback download dir"
    );

    // Custom XDG_DOWNLOAD_DIR in user-dirs.dirs
    fs::write(
        xdg_cfg.join("user-dirs.dirs"),
        "XDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_DOWNLOAD_DIR=\"$HOME/MyDownloads\"\n",
    )
    .expect("write user-dirs.dirs");
    assert_eq!(
        user_downloads_dir(Some(&home), Some(&xdg_cfg)),
        Some(home.join("MyDownloads")),
        "(d) parsed XDG_DOWNLOAD_DIR"
    );

    // Default user-dirs.dirs with $HOME/Downloads
    fs::write(
        xdg_cfg.join("user-dirs.dirs"),
        "XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\n",
    )
    .expect("write default user-dirs.dirs");

    let rules = onboarding_default_excludes(Some(&home), Some(&xdg_cfg));
    // (d) $HOME/.cache, $HOME/.local/share/Trash, Download folder, --exclude-caches
    assert!(
        rules.folders.contains(&"$HOME/.cache".to_string()),
        "(d) $HOME/.cache in folders: {:?}",
        rules.folders
    );
    assert!(
        rules.folders.contains(&"$HOME/Downloads".to_string()),
        "(d) $HOME/Downloads in folders: {:?}",
        rules.folders
    );
    assert!(rules.exclude_trash, "(d) exclude_trash set");
    assert!(rules.exclude_caches, "(d) --exclude-caches set");
    // (e) --one-file-system set
    assert!(rules.one_file_system, "(e) one_file_system set");

    // (b) Schedule daily 12:00
    assert_eq!(
        Schedule::default_scheduled(),
        Schedule::Daily {
            hour: 12,
            minute: 0
        },
        "(b) daily 12:00 schedule"
    );
    // (c) Retention 7 daily / 4 weekly / 12 monthly
    let ret = RetentionPolicy::standard();
    assert_eq!(ret.keep_daily, Some(KeepCount::Count(7)), "(c) 7 daily");
    assert_eq!(ret.keep_weekly, Some(KeepCount::Count(4)), "(c) 4 weekly");
    assert_eq!(
        ret.keep_monthly,
        Some(KeepCount::Count(12)),
        "(c) 12 monthly"
    );
}

#[test]
fn ac_m6_01_3_target_types_sorted_and_package() {
    let bin_dir = TempDir::new().expect("bin_dir");
    let ssh_path = bin_dir.path().join("ssh");
    fs::write(&ssh_path, "#!/bin/sh\nexit 0\n").expect("write fake ssh");
    let mut perms = fs::metadata(&ssh_path).expect("meta").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&ssh_path, perms).expect("chmod");

    let types = destination_types(Some(bin_dir.path().as_os_str()));
    let cards = cards_ready_first(&types);

    let rclone_pos = cards
        .iter()
        .position(|c| c.card == DestinationTypeCard::Rclone)
        .expect("rclone card");
    let ready_positions: Vec<usize> = cards
        .iter()
        .enumerate()
        .filter(|(_, c)| c.ready)
        .map(|(i, _)| i)
        .collect();
    assert!(!ready_positions.is_empty(), "(a) at least one ready card");
    assert!(
        ready_positions.iter().all(|&pos| pos < rclone_pos),
        "(a) all ready types must appear before rclone: {cards:?}"
    );

    let rclone = &cards[rclone_pos];
    assert!(!rclone.ready, "(b) rclone is not ready");
    assert_eq!(
        rclone.missing_program,
        Some(RequiredProgram::Rclone),
        "(b) rclone missing program"
    );
    assert_eq!(
        rclone.package.as_deref(),
        Some("rclone"),
        "(b) rclone shows needs installation with package name rclone"
    );
}

#[test]
fn ac_m6_01_13_backup_password_terminology_and_glossary() {
    let root = kestic_test_support::gui::workspace_root();
    let glossary = fs::read_to_string(root.join("docs/spec/glossary.md")).expect("read glossary");
    let po = fs::read_to_string(root.join("po/de/kestic.po")).expect("read po/de/kestic.po");

    // (a) Glossary defines Backup-Passwort / Backup password, keeps Gespeichertes Passwort,
    // and notes that Alltags-Passwort refers to Backup-Passwort.
    assert!(
        glossary.contains("Backup-Passwort") && glossary.contains("Backup password"),
        "(a) glossary must define Backup-Passwort / Backup password"
    );
    assert!(
        glossary.contains("Gespeichertes Passwort"),
        "(a) glossary must keep Gespeichertes Passwort"
    );
    assert!(
        glossary.contains("Alltags-Passwort"),
        "(a) glossary must explain that Alltags-Passwort is Backup-Passwort"
    );

    // (b) Forbidden legacy terms must not appear in any msgstr in po/de/kestic.po
    let msgstr_text: String = po
        .lines()
        .filter(|l| l.starts_with("msgstr ") || l.starts_with('"'))
        .collect::<Vec<_>>()
        .join("\n");
    for forbidden in [
        "Verschlüsselungspasswort",
        "Repository-Passwort",
        "Passwort des bestehenden Repositorys",
    ] {
        assert!(
            !msgstr_text.contains(forbidden),
            "(b) forbidden term {forbidden:?} found in po/de/kestic.po"
        );
    }
    assert!(
        msgstr_text.contains("Backup-Passwort"),
        "(a) Backup-Passwort must appear in po/de/kestic.po"
    );

    // (c) Password warning sentence in po/de/kestic.po (joining wrapped PO lines)
    let unwrapped_po = po.replace("\"\n\"", "");
    assert!(
        unwrapped_po.contains(
            "Without this password the backups cannot be opened again – not even by Kestic."
        ),
        "(c) English password warning msgid missing in po/de/kestic.po"
    );
    assert!(
        unwrapped_po.contains("Ohne dieses Passwort lassen sich die Backups nicht mehr öffnen – auch nicht von Kestic."),
        "(c) German password warning msgstr missing in po/de/kestic.po"
    );
}
