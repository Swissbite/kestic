// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Comprehensive offscreen GUI smoke suite for Milestone M2 (`M2-S01`–`M2-S11`).
//!
//! Each scenario runs completely isolated with its own temporary XDG directories,
//! private `dbus-daemon` with a headless keyring, real `kestic daemon`, and
//! `kestic --smoke-m1 m2-...`, capturing PNG screenshots into
//! `target/smoke-artifacts/m2-*.png` and verifying persisted config, exclude
//! files, and real restic repository state.

use crate::common;

use common::execute_backup;
use kestic_test_support::config::load_config;

use kestic_test_support::gui::{
    DARK_ICON_THEME_ENV, SmokeFixture, assert_smoke_png, remove_smoke_png, set_dark_theme,
};

use kestic_core::backup::exclude_file_path;
use kestic_core::clock::FakeClock;
use kestic_core::config::{AppConfig, save_config};
use kestic_core::model::{
    Backup, Destination, ExcludeRules, KeepCount, ResticProvider, RetentionPolicy, Run, Source,
};
use kestic_core::run::history::RunHistory;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use time::macros::datetime;

/// Copies a prepared local repository (own generated password) to `repo_dir`, connects it and
/// stores its password in the fixture's keyring. Returns the destination and the password.
fn local_destination(fx: &SmokeFixture, name: &str, repo_dir: &Path) -> (Destination, String) {
    let (dest, password) =
        common::ResticRig::new(&fx.iso.root, &fx.restic, datetime!(2026-11-16 12:00:00 UTC))
            .local_repo(name, repo_dir);
    fx.keyring.store_secret(dest.id.as_str(), "repo", &password);
    (dest, password)
}

fn count_repo_snapshots(restic: &Path, repo_dir: &Path, password: &str, cache_dir: &Path) -> usize {
    let out = Command::new(restic)
        .args(["-r", &repo_dir.to_string_lossy(), "snapshots", "--json"])
        .env("RESTIC_PASSWORD", password)
        .env("RESTIC_CACHE_DIR", cache_dir)
        .output()
        .expect("run restic snapshots --json");
    assert!(
        out.status.success(),
        "restic snapshots failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let snaps: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("parse snapshots JSON");
    snaps.as_array().expect("snapshots JSON array").len()
}

#[test]
fn m2_gui_smoke_input_self_check() {
    let fx = SmokeFixture::new("input-self-check", common::latest_restic());
    let _daemon = fx.daemon("en");
    fx.ctx()
        .run_ephemeral("input-self-check", "wide", "en", &[]);
}

/// The exclude rules editor in simple and expert mode with the lint.
/// Also AC-M6-34-2 (c) and AC-M6-34-4 (b): the editor, whose fields go through `core`, behaves
/// as before, and the smoke fails on any QML warning.
#[test]
fn m2_gui_smoke_excludes_simple_expert_and_lint_wide_narrow_en_de() {
    let fx = SmokeFixture::new("excludes", common::latest_restic());
    let (restic, iso) = (&fx.restic, &fx.iso);
    let repo_dir = iso.root.join("repo-excludes");
    let src_dir = iso.root.join("source-excludes");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    fs::write(src_dir.join("keep.txt"), b"keep").expect("write keep");

    let (dest, _repo_pw) = local_destination(&fx, "Local Vault", &repo_dir);
    let mut backup =
        Backup::new("Documents", Source::folder(&src_dir), dest.id.clone()).expect("bk");
    let initial_excludes = ExcludeRules {
        folders: vec!["docs/a".to_string(), "docs/b".to_string()],
        lines: vec![
            "*.tmp".to_string(),
            "dir".to_string(),
            "!dir/inner".to_string(),
        ],
        ..ExcludeRules::default()
    };
    backup.excludes = initial_excludes;

    let initial_cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: restic.clone(),
        },
        expert_mode: false,
        destinations: vec![dest],
        backups: vec![backup.clone()],
        ..AppConfig::default()
    };
    save_config(&iso.config_path(), &initial_cfg).expect("save initial excludes config");

    let ctx = fx.ctx();

    let assert_persisted_excludes = |label: &str| {
        let saved = load_config(&iso.config_path()).expect("reload saved config");
        assert!(
            saved.expert_mode,
            "[{label}] expected expert_mode == true after confirming Expert Mode"
        );
        let lines = &saved.backups[0].excludes.lines;
        assert!(
            lines.iter().any(|l| l == "dir/*"),
            "[{label}] expected quick-fix 'dir/*' in saved excludes: {lines:?}"
        );
        assert!(
            !lines.iter().any(|l| l == "dir"),
            "[{label}] expected 'dir' to be replaced by 'dir/*': {lines:?}"
        );
        assert!(
            !lines.iter().any(|l| l == "draft-preserved"),
            "[{label}] failed invalid save must NOT persist 'draft-preserved': {lines:?}"
        );

        let excl_path = exclude_file_path(&iso.state_kestic_dir(), &backup.id);
        let excl_contents = fs::read_to_string(&excl_path).expect("read regenerated exclude file");
        assert!(
            excl_contents.contains("dir/*"),
            "[{label}] regenerated exclude file missing 'dir/*': {excl_contents}"
        );
        assert!(
            !excl_contents.contains("draft-preserved"),
            "[{label}] exclude file must NOT contain 'draft-preserved': {excl_contents}"
        );
    };

    // 1. Wide / EN
    {
        let _daemon = fx.daemon("en");
        ctx.run(
            "m2-excludes-simple-expert-lint",
            "wide",
            "en",
            "target/smoke-artifacts/m2-excludes-wide-en.png",
            &[],
        );
    }
    assert_persisted_excludes("wide/en");

    // 2. Reset config.toml to expert_mode=false + initial excludes and run Narrow / DE
    save_config(&iso.config_path(), &initial_cfg).expect("reset config for narrow/de");
    {
        let _daemon = fx.daemon("de");
        ctx.run_ephemeral("m2-excludes-simple-expert-lint", "narrow", "de", &[]);
    }
    assert_persisted_excludes("narrow/de");
}

#[test]
fn m2_gui_smoke_dry_run_preview_real_restic() {
    let fx = SmokeFixture::new("dry-run", common::latest_restic());
    let (restic, iso) = (&fx.restic, &fx.iso);
    let repo_dir = iso.root.join("repo-dry-run");
    let src_dir = iso.root.join("src-dry-run");
    fs::create_dir_all(src_dir.join("sub")).expect("mkdir src/sub");
    fs::write(src_dir.join("notes.txt"), b"Hello dry-run preview!").expect("write notes.txt");
    fs::write(src_dir.join("sub/report.md"), b"# Report\nDry run").expect("write report.md");

    let (dest, repo_pw) = local_destination(&fx, "DryRun Vault", &repo_dir);
    let backup = Backup::new("Docs", Source::folder(&src_dir), dest.id.clone()).expect("bk");

    let cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: restic.clone(),
        },
        expert_mode: true,
        destinations: vec![dest],
        backups: vec![backup],
        ..AppConfig::default()
    };
    save_config(&iso.config_path(), &cfg).expect("save dry-run config");

    let _daemon = fx.daemon("en");

    fx.ctx().run(
        "m2-dry-run-preview",
        "wide",
        "en",
        "target/smoke-artifacts/m2-dry-run-preview-en.png",
        &[],
    );
    fx.ctx().run(
        "m2-dry-run-preview",
        "wide",
        "de",
        "target/smoke-artifacts/m2-dry-run-preview-de.png",
        &[],
    );

    assert_eq!(
        count_repo_snapshots(
            restic,
            &repo_dir,
            &repo_pw,
            &common::restic_cache_dir(&iso.root)
        ),
        0,
        "dry-run preview must NOT create any real restic snapshot"
    );

    fx.ctx().run_ephemeral("m2-keyboard-nav", "wide", "en", &[]);
}

/// The retention editor with the preview before saving.
/// Also AC-M6-34-2 (c) and AC-M6-34-4 (b): the editor, whose fields go through `core`, behaves
/// as before, and the smoke fails on any QML warning.
#[test]
fn m2_gui_smoke_retention_editor_preview_confirm_en_de_narrow() {
    let fx = SmokeFixture::new("retention", common::latest_restic());
    let (restic, iso) = (&fx.restic, &fx.iso);
    let cache_dir = common::restic_cache_dir(&iso.root);
    let repo_dir = iso.root.join("repo-retention");
    let src_dir = iso.root.join("src-retention");
    fs::create_dir_all(&src_dir).expect("mkdir src");

    let (dest, repo_pw) = local_destination(&fx, "Retention Vault", &repo_dir);
    let mut backup =
        Backup::new("Projects", Source::folder(&src_dir), dest.id.clone()).expect("bk");
    backup.retention = RetentionPolicy::standard();

    let rig = common::ResticRig::new(&iso.root, restic, datetime!(2026-11-14 12:00:00 UTC));
    let runtime = rig.runtime();

    for (idx, ts) in [
        datetime!(2026-11-14 12:00:00 UTC),
        datetime!(2026-11-15 12:00:00 UTC),
        datetime!(2026-11-16 12:00:00 UTC),
    ]
    .into_iter()
    .enumerate()
    {
        fs::write(
            src_dir.join(format!("file-{idx}.txt")),
            format!("snapshot payload {idx}\n"),
        )
        .expect("write snapshot file");
        rig.clock.set(ts);
        let res = execute_backup(
            &backup,
            &dest,
            &iso.state_kestic_dir(),
            &runtime,
            None,
            &[],
            |_| {},
        )
        .expect("seed snapshot");
        assert_eq!(res.exit_code, 0);
    }
    assert_eq!(
        count_repo_snapshots(restic, &repo_dir, &repo_pw, &cache_dir),
        3,
        "expected 3 initial snapshots in repo"
    );

    let initial_cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: restic.clone(),
        },
        destinations: vec![dest],
        backups: vec![backup],
        ..AppConfig::default()
    };
    save_config(&iso.config_path(), &initial_cfg).expect("save retention config");

    let ctx = fx.ctx();

    let assert_retention_saved_and_intact = |label: &str| {
        let saved = load_config(&iso.config_path()).expect("reload retention config");
        assert_eq!(
            saved.backups[0].retention.keep_last,
            Some(KeepCount::Count(5)),
            "[{label}] expected keep_last = Some(Count(5)) persisted in config.toml"
        );
        assert_eq!(
            count_repo_snapshots(restic, &repo_dir, &repo_pw, &cache_dir),
            3,
            "[{label}] retention preview/save must NOT delete snapshots from the repo"
        );
    };

    // AC-M9-217-2 (b): renders wide EN + DE light & dark `m2-retention-*-command.png` (`1180x740`).
    for (layout, lang, dark, persistent) in [
        ("wide", "en", false, true),
        ("wide", "de", false, true),
        ("narrow", "de", false, false),
        ("wide", "en", true, true),
        ("wide", "de", true, true),
    ] {
        let label = format!("{}{layout}/{lang}", if dark { "dark " } else { "" });
        save_config(&iso.config_path(), &initial_cfg).expect("reset config");
        set_dark_theme(&iso.cfg, dark);
        let prefix = if dark {
            "m2-retention-dark"
        } else {
            "m2-retention"
        };
        let command_shot = format!("target/smoke-artifacts/{prefix}-{layout}-{lang}-command.png");
        if persistent {
            remove_smoke_png(&command_shot);
            let _daemon = fx.daemon(lang);
            let base_shot = format!("target/smoke-artifacts/{prefix}-{layout}-{lang}.png");
            if dark {
                ctx.run_with_env(
                    "m2-retention-editor-preview-confirm",
                    layout,
                    lang,
                    &base_shot,
                    &[],
                    &[DARK_ICON_THEME_ENV],
                );
            } else {
                ctx.run(
                    "m2-retention-editor-preview-confirm",
                    layout,
                    lang,
                    &base_shot,
                    &[],
                );
            }
        } else {
            let _daemon = fx.daemon(lang);
            ctx.run_ephemeral("m2-retention-editor-preview-confirm", layout, lang, &[]);
        }
        set_dark_theme(&iso.cfg, false);
        assert_retention_saved_and_intact(&label);
        if persistent {
            assert_smoke_png(&command_shot, (1180, 740));
        }
    }

    let sib_raw = std::fs::read_to_string(
        kestic_test_support::gui::workspace_root()
            .join("target/smoke-artifacts/m2-retention-dark-wide-en-command.json"),
    )
    .expect("AC-M7-509-2 (a): sibling sidecar m2-retention-dark-wide-en-command.json exists");
    let sib: serde_json::Value =
        serde_json::from_str(&sib_raw).expect("AC-M7-509-2 (a): valid sibling json");
    assert_eq!(sib["theme"], "dark", "AC-M7-509-2 (a) sibling theme");
    assert_eq!(sib["layout"], "wide", "AC-M7-509-2 (a) sibling layout");
    assert_eq!(sib["locale"], "en", "AC-M7-509-2 (a) sibling locale");
    assert!(
        sib["test_name"]
            .as_str()
            .unwrap_or("")
            .contains("m2_gui_smoke_retention"),
        "AC-M7-509-2 (a) sibling test_name"
    );
}

#[test]
fn m2_gui_smoke_exit3_unreadable_and_add_exclude() {
    let fx = SmokeFixture::new("exit3", common::latest_restic());
    let (restic, iso) = (&fx.restic, &fx.iso);
    let repo_dir = iso.root.join("repo-exit3");
    let src_dir = iso.root.join("src-exit3");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    fs::write(src_dir.join("normal.txt"), b"ok").expect("write normal.txt");
    let secret_file = src_dir.join("unreadable_secret.key");
    fs::write(&secret_file, b"secret").expect("write unreadable_secret.key");
    let secret_file_str = secret_file.to_string_lossy().into_owned();

    let (dest, _repo_pw) = local_destination(&fx, "Exit3 Vault", &repo_dir);
    let backup = Backup::new("Documents", Source::folder(&src_dir), dest.id.clone()).expect("bk");

    // Preseed RunHistory with an Exit-3 Warning run whose log contains the restic JSON error
    // for `secret_file_str`, causing DaemonService to expose `unreadable_files` and
    // `error_action = Some("add_to_excludes")`.
    let clock = FakeClock::new(datetime!(2026-11-16 14:00:00 UTC));
    let mut run = Run::new_backup(&clock, &backup).expect("run");
    let log_dir = iso.state_kestic_dir().join("logs");
    fs::create_dir_all(&log_dir).expect("mkdir logs");
    let log_path = log_dir.join(format!("{}.log", run.id()));
    let err_line = serde_json::json!({
        "message_type": "error",
        "message": "open unreadable_secret.key: permission denied",
        "during": "archival",
        "item": secret_file_str,
    })
    .to_string();
    fs::write(&log_path, format!("{err_line}\n")).expect("write exit 3 log");
    run.set_log_path(Some(log_path));
    run.finish_warning(&clock, Some(3), None)
        .expect("finish warning");

    let mut history = RunHistory::open(&iso.state_kestic_dir()).expect("open history");
    history.upsert_run(&run, &[]).expect("upsert warning run");

    let cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: restic.clone(),
        },
        destinations: vec![dest],
        backups: vec![backup.clone()],
        ..AppConfig::default()
    };
    save_config(&iso.config_path(), &cfg).expect("save exit3 config");

    let _daemon = fx.daemon("en");

    fx.ctx()
        .run_ephemeral("m2-exit3-unreadable-and-add-exclude", "wide", "en", &[]);

    let saved = load_config(&iso.config_path()).expect("reload exit3 config");
    assert!(
        saved.backups[0].excludes.lines.contains(&secret_file_str),
        "expected unreadable file '{secret_file_str}' in saved excludes.lines: {:?}",
        saved.backups[0].excludes.lines
    );

    let excl_path = exclude_file_path(&iso.state_kestic_dir(), &backup.id);
    let excl_contents = fs::read_to_string(&excl_path).expect("read exclude file");
    assert!(
        excl_contents.contains(&secret_file_str),
        "expected unreadable file '{secret_file_str}' in {}: {excl_contents}",
        excl_path.display()
    );
}

#[test]
fn m2_gui_smoke_drive_unmounted_nested_and_full_config_en_de_narrow() {
    let fx = SmokeFixture::new("full-config", common::latest_restic());
    let (restic, iso) = (&fx.restic, &fx.iso);
    let repo_dir = iso.root.join("repo-full");
    let src_dir = iso.root.join("src-home");
    let bilder_dir = src_dir.join("Bilder");
    fs::create_dir_all(&bilder_dir).expect("mkdir Bilder");
    fs::write(bilder_dir.join("photo.jpg"), b"img").expect("write photo.jpg");

    let (dest, repo_pw) = local_destination(&fx, "NAS Backup", &repo_dir);

    // Backup 0: Drive pointing to an unmounted path not present in /proc/self/mountinfo
    let nonce = kestic_core::model::RunId::generate()
        .map_or_else(|_| "0".into(), |r| r.as_str().to_string());
    let missing_drive_path = PathBuf::from(format!(
        "/tmp/kestic-missing-drive-mount-{}-{nonce}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&missing_drive_path);
    let drive_backup = Backup::new(
        "External Drive",
        Source::drive(&missing_drive_path),
        dest.id.clone(),
    )
    .expect("drive backup");

    // Backup 1: Nested source `src_dir.join("Bilder")` on same destination with `*.tmp` rule
    let mut nested_backup = Backup::new("Pictures", Source::folder(&bilder_dir), dest.id.clone())
        .expect("nested backup");
    nested_backup.excludes = ExcludeRules {
        lines: vec!["*.tmp".to_string()],
        ..ExcludeRules::default()
    };

    // Backup 2: Parent source `src_dir` on the SAME destination (triggers nested warning on Backup 1)
    let parent_backup =
        Backup::new("Home Data", Source::folder(&src_dir), dest.id.clone()).expect("parent backup");

    let cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: restic.clone(),
        },
        destinations: vec![dest],
        backups: vec![drive_backup, nested_backup, parent_backup],
        ..AppConfig::default()
    };
    save_config(&iso.config_path(), &cfg).expect("save full-config fixture");

    let ctx = fx.ctx();
    let smoke_env = [("KESTIC_SMOKE_REPO_PASSWORD", repo_pw.as_str())];

    // 1. Narrow / DE (covers narrow layout + German with matching daemon)
    {
        let _daemon = fx.daemon("de");
        ctx.run_with_env(
            "m2-drive-unmounted-nested-and-full-config",
            "narrow",
            "de",
            "target/smoke-artifacts/m2-full-config-narrow-de.png",
            &[],
            &smoke_env,
        );
    }
    // 2. + 3. Mixed languages in wide layout (covers wide/en, wide/de, and cross-language DTOs):
    // the DTOs carry only codes, so the GUI shows its own language whatever language the daemon
    // runs in. The smoke checks the unavailable reason («drive not mounted» / «Laufwerk nicht
    // eingehängt») in the GUI language.
    for (daemon_lang, gui_lang) in [("de", "en"), ("en", "de")] {
        let _daemon = fx.daemon(daemon_lang);
        ctx.run_ephemeral_with_env(
            "m2-drive-unmounted-nested-and-full-config",
            "wide",
            gui_lang,
            &[],
            &smoke_env,
        );
    }
}

/// AC-M2-02-1, AC-M8-549-1, AC-M8-549-2, AC-M8-549-3, AC-M8-549-4: end-to-end GUI smoke test for
/// `ExcludeFolderPickerDialog` verifying 1-level listing (files/symlinks skipped), unreadable dir
/// banner (`chmod 000`), hidden toggle (`Ctrl+H`), already-excluded and parent-excluded disabled
/// rows with hint texts, root boundary, literal `&`/markup breadcrumb, keyboard navigation
/// (`Space`, `Return`, `Backspace`), cross-folder multi-selection, focus return, and wide/narrow
/// EN/DE screenshots.
#[test]
fn issue_549_excludes_picker_multi_select_and_keyboard_gui_smoke() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let fx = SmokeFixture::new("m2-exclude-picker", common::latest_restic());
    let iso = &fx.iso;
    let restic = &fx.restic;

    let src_dir = iso.root.join("src_picker");
    let repo_dir = iso.root.join("repo_picker");
    fs::create_dir_all(src_dir.join("alpha/R&D <b>x</b>")).expect("create alpha/R&D");
    fs::create_dir_all(src_dir.join("alpha/sub_a")).expect("create alpha/sub_a");
    fs::create_dir_all(src_dir.join("beta/sub_b")).expect("create beta/sub_b");
    fs::create_dir_all(src_dir.join(".hidden_dir")).expect("create .hidden_dir");
    fs::create_dir_all(src_dir.join("already_excluded/child"))
        .expect("create already_excluded/child");
    let locked_dir = src_dir.join("locked");
    fs::create_dir_all(&locked_dir).expect("create locked");
    fs::write(src_dir.join("readme.txt"), b"ignore file").expect("write readme.txt");
    symlink(src_dir.join("alpha"), src_dir.join("link_dir")).expect("create symlink");

    let (dest, _pw) = local_destination(&fx, "Vault", &repo_dir);
    let mut backup =
        Backup::new("Picker Test", Source::folder(&src_dir), dest.id.clone()).expect("backup");
    backup.excludes.folders.push(
        src_dir
            .join("already_excluded")
            .to_string_lossy()
            .into_owned(),
    );
    let cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: restic.clone(),
        },
        destinations: vec![dest],
        backups: vec![backup],
        ..AppConfig::default()
    };
    save_config(&iso.config_path(), &cfg).expect("save picker fixture");

    fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o000)).expect("chmod 000");
    for (layout, lang, persistent) in [("wide", "en", true), ("narrow", "de", false)] {
        let _daemon = fx.daemon(lang);
        if persistent {
            fx.ctx().run(
                "m2-exclude-picker",
                layout,
                lang,
                "target/smoke-artifacts/m2-exclude-picker-wide-en.png",
                &[],
            );
        } else {
            fx.ctx()
                .run_ephemeral("m2-exclude-picker", layout, lang, &[]);
        }
    }
    fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o755)).expect("restore perms");
}

/// AC-M8-550-3: Importing plain folder paths from Expert Rules shows preview dialog, updates
/// editor draft only, restores focus, and passes DE/EN wide/narrow layout invariants.
#[test]
fn issue_550_excludes_import_folders_gui_smoke() {
    let fx = SmokeFixture::new("m2-exclude-import", common::latest_restic());
    let iso = &fx.iso;
    let restic = &fx.restic;

    let src_dir = iso.root.join("src_import");
    let repo_dir = iso.root.join("repo_import");
    fs::create_dir_all(src_dir.join("alpha")).expect("create alpha");
    fs::create_dir_all(src_dir.join("beta")).expect("create beta");
    fs::write(src_dir.join("notes.txt"), b"file").expect("write notes.txt");

    let (dest, _pw) = local_destination(&fx, "Vault", &repo_dir);
    let mut backup =
        Backup::new("Import Test", Source::folder(&src_dir), dest.id.clone()).expect("backup");
    backup
        .excludes
        .folders
        .push(src_dir.join("alpha").to_string_lossy().into_owned());
    backup.excludes.lines = vec![
        "# keep comment".to_string(),
        src_dir.join("alpha").to_string_lossy().into_owned(),
        src_dir.join("beta").to_string_lossy().into_owned(),
        src_dir.join("MissingFolder").to_string_lossy().into_owned(),
        src_dir.join("notes.txt").to_string_lossy().into_owned(),
        "*.tmp".to_string(),
        "node_modules".to_string(),
    ];

    let cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: restic.clone(),
        },
        destinations: vec![dest],
        backups: vec![backup],
        ..AppConfig::default()
    };
    save_config(&iso.config_path(), &cfg).expect("save import fixture");
    let config_before = fs::read_to_string(iso.config_path()).expect("read initial config.toml");

    for (layout, lang, shot) in [
        (
            "wide",
            "en",
            Some("target/smoke-artifacts/m2-exclude-import-wide-en.png"),
        ),
        (
            "narrow",
            "de",
            Some("target/smoke-artifacts/m2-exclude-import-narrow-de.png"),
        ),
        ("wide", "de", None),
        ("narrow", "en", None),
    ] {
        let _daemon = fx.daemon(lang);
        if let Some(path) = shot {
            fx.ctx().run("m2-exclude-import", layout, lang, path, &[]);
        } else {
            fx.ctx()
                .run_ephemeral("m2-exclude-import", layout, lang, &[]);
        }
        let config_after = fs::read_to_string(iso.config_path()).expect("read config.toml after");
        assert_eq!(
            config_after, config_before,
            "AC-M8-550-3(b): config.toml must remain unchanged until [Save] ({layout}/{lang})"
        );
    }
}

/// AC-M8-551-3: Detecting and cleaning up non-existent excluded folders and literal expert rules,
/// with unmounted-source guardrail, draft-only update, focus return, and DE/EN wide/narrow layout invariants.
#[test]
fn issue_551_excludes_cleanup_missing_folders_gui_smoke() {
    let fx = SmokeFixture::new("m2-exclude-cleanup", common::latest_restic());
    let iso = &fx.iso;
    let restic = &fx.restic;

    let src_dir = iso.root.join("src_cleanup");
    let unmounted_dir = iso.root.join("unmounted_cleanup_src");
    let repo_dir = iso.root.join("repo_cleanup");
    fs::create_dir_all(src_dir.join("alpha")).expect("create alpha");

    let (dest, _pw) = local_destination(&fx, "Vault", &repo_dir);

    let mut backup_reachable =
        Backup::new("Cleanup Test", Source::folder(&src_dir), dest.id.clone()).expect("backup0");
    backup_reachable
        .excludes
        .folders
        .push(src_dir.join("alpha").to_string_lossy().into_owned());
    backup_reachable.excludes.folders.push(
        src_dir
            .join("missing_folder")
            .to_string_lossy()
            .into_owned(),
    );
    backup_reachable.excludes.lines = vec![
        src_dir
            .join("missing_expert")
            .to_string_lossy()
            .into_owned(),
        "*.tmp".to_string(),
        "node_modules".to_string(),
    ];

    let mut backup_unmounted = Backup::new(
        "Unmounted Test",
        Source::folder(&unmounted_dir),
        dest.id.clone(),
    )
    .expect("backup1");
    backup_unmounted.excludes.folders.push(
        unmounted_dir
            .join("missing_folder")
            .to_string_lossy()
            .into_owned(),
    );
    backup_unmounted.excludes.lines = vec![
        unmounted_dir
            .join("missing_expert")
            .to_string_lossy()
            .into_owned(),
    ];

    let cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: restic.clone(),
        },
        destinations: vec![dest],
        backups: vec![backup_reachable, backup_unmounted],
        ..AppConfig::default()
    };
    save_config(&iso.config_path(), &cfg).expect("save cleanup fixture");
    let config_before = fs::read_to_string(iso.config_path()).expect("read initial config.toml");

    for (layout, lang, path) in [
        (
            "wide",
            "en",
            "target/smoke-artifacts/m2-exclude-cleanup-wide-en.png",
        ),
        (
            "wide",
            "de",
            "target/smoke-artifacts/m2-exclude-cleanup-wide-de.png",
        ),
        (
            "narrow",
            "en",
            "target/smoke-artifacts/m2-exclude-cleanup-narrow-en.png",
        ),
        (
            "narrow",
            "de",
            "target/smoke-artifacts/m2-exclude-cleanup-narrow-de.png",
        ),
    ] {
        let _daemon = fx.daemon(lang);
        fx.ctx().run("m2-exclude-cleanup", layout, lang, path, &[]);
        let config_after = fs::read_to_string(iso.config_path()).expect("read config.toml after");
        assert_eq!(
            config_after, config_before,
            "AC-M8-551-3(b): config.toml must remain unchanged until [Save] ({layout}/{lang})"
        );
    }
}
