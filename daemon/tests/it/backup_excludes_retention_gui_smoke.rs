// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Consolidated offscreen GUI smoke suite for exclude rules, dry-run preview, retention editor
//! and timeline, exclude picker/import/cleanup, and own/other repository exclude rows.

use crate::common;
use common::daemon_rig::{GuiSmokeRig, start_gui_rig};
use common::fakes::{FakeSetup, StdFakes};
use common::fixtures::{add_folder_backup, add_local_destination, connect_rest_repo};
use common::{ResticRig, execute_backup, find_kestic_binary, latest_restic, run_isolated_test};
use kestic_core::backup::exclude_file_path;
use kestic_core::clock::FakeClock;
use kestic_core::config::{AppConfig, save_config};
use kestic_core::model::{
    Backup, Destination, DestinationKind, ExcludeRules, KeepCount, ResticDuration, ResticProvider,
    RetentionPolicy, Run, RunConditions, RunId, Schedule, Source,
};
use kestic_core::run::history::RunHistory;
use kestic_test_support::config::load_config;
use kestic_test_support::gui::{
    DARK_ICON_THEME_ENV, IsolatedEnv, SmokeContext, SmokeFixture, assert_smoke_png,
    remove_smoke_png, set_dark_theme,
};
use kestic_test_support::tools::RestServerGuard;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use time::macros::datetime;

fn run_smoke(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    shot: &str,
    env: &[(&str, &str)],
) {
    let iso = IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    SmokeContext {
        kestic_bin: &find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(scenario, layout, lang, shot, &[], env);
}

fn run_smoke_ephemeral(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    env: &[(&str, &str)],
) {
    let iso = IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    SmokeContext {
        kestic_bin: &find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_ephemeral_with_env(scenario, layout, lang, &[], env);
}

fn smoke_shot(
    root: &Path,
    scene: &str,
    layout: &str,
    lang: &str,
    shot: &str,
    env: &[(&str, &str)],
) {
    run_smoke(
        root,
        scene,
        layout,
        lang,
        &format!("target/smoke-artifacts/{shot}-{layout}-{lang}.png"),
        env,
    );
}

fn local_destination(fx: &SmokeFixture, name: &str, repo_dir: &Path) -> (Destination, String) {
    let (dest, password) =
        ResticRig::new(&fx.iso.root, &fx.restic, datetime!(2026-11-16 12:00:00 UTC))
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
    let fx = SmokeFixture::new("input-self-check", latest_restic());
    let _daemon = fx.daemon("en");
    fx.ctx()
        .run_ephemeral("input-self-check", "wide", "en", &[]);
}

/// Exclude rules editor in simple and expert mode with lint (AC-M6-34-2 (c), AC-M6-34-4 (b)).
#[test]
fn m2_gui_smoke_excludes_simple_expert_and_lint_wide_narrow_en_de() {
    let fx = SmokeFixture::new("excludes", latest_restic());
    let (restic, iso) = (&fx.restic, &fx.iso);
    let repo_dir = iso.root.join("repo-excludes");
    let src_dir = iso.root.join("source-excludes");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    fs::write(src_dir.join("keep.txt"), b"keep").expect("write keep");
    let (dest, _repo_pw) = local_destination(&fx, "Local Vault", &repo_dir);
    let mut backup =
        Backup::new("Documents", Source::folder(&src_dir), dest.id.clone()).expect("bk");
    backup.excludes = ExcludeRules {
        folders: vec!["docs/a".to_string(), "docs/b".to_string()],
        lines: vec![
            "*.tmp".to_string(),
            "dir".to_string(),
            "!dir/inner".to_string(),
        ],
        ..ExcludeRules::default()
    };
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
    let assert_persisted = |label: &str| {
        let saved = load_config(&iso.config_path()).expect("reload saved config");
        assert!(saved.expert_mode, "[{label}] expected expert_mode == true");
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
            "[{label}] invalid save must NOT persist 'draft-preserved': {lines:?}"
        );
        let excl_contents =
            fs::read_to_string(exclude_file_path(&iso.state_kestic_dir(), &backup.id))
                .expect("read regenerated exclude file");
        assert!(
            excl_contents.contains("dir/*"),
            "[{label}] exclude file missing 'dir/*': {excl_contents}"
        );
        assert!(
            !excl_contents.contains("draft-preserved"),
            "[{label}] exclude file must NOT contain 'draft-preserved': {excl_contents}"
        );
    };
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
    assert_persisted("wide/en");
    save_config(&iso.config_path(), &initial_cfg).expect("reset config for narrow/de");
    {
        let _daemon = fx.daemon("de");
        ctx.run_ephemeral("m2-excludes-simple-expert-lint", "narrow", "de", &[]);
    }
    assert_persisted("narrow/de");
}

#[test]
fn m2_gui_smoke_dry_run_preview_real_restic() {
    let fx = SmokeFixture::new("dry-run", latest_restic());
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

/// Retention editor with preview before saving (AC-M6-34-2 (c), AC-M6-34-4 (b), AC-M9-217-2 (b)).
#[test]
fn m2_gui_smoke_retention_editor_preview_confirm_en_de_narrow() {
    let fx = SmokeFixture::new("retention", latest_restic());
    let (restic, iso) = (&fx.restic, &fx.iso);
    let cache_dir = common::restic_cache_dir(&iso.root);
    let repo_dir = iso.root.join("repo-retention");
    let src_dir = iso.root.join("src-retention");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    let (dest, repo_pw) = local_destination(&fx, "Retention Vault", &repo_dir);
    let mut backup =
        Backup::new("Projects", Source::folder(&src_dir), dest.id.clone()).expect("bk");
    backup.retention = RetentionPolicy::standard();
    let rig = ResticRig::new(&iso.root, restic, datetime!(2026-11-14 12:00:00 UTC));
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
        if persistent {
            assert_smoke_png(&command_shot, (1180, 740));
        }
    }
    let sib_raw = fs::read_to_string(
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
    let fx = SmokeFixture::new("exit3", latest_restic());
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
    RunHistory::open(&iso.state_kestic_dir())
        .expect("open history")
        .upsert_run(&run, &[])
        .expect("upsert warning run");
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
    let fx = SmokeFixture::new("full-config", latest_restic());
    let (restic, iso) = (&fx.restic, &fx.iso);
    let repo_dir = iso.root.join("repo-full");
    let src_dir = iso.root.join("src-home");
    let bilder_dir = src_dir.join("Bilder");
    fs::create_dir_all(&bilder_dir).expect("mkdir Bilder");
    fs::write(bilder_dir.join("photo.jpg"), b"img").expect("write photo.jpg");
    let (dest, repo_pw) = local_destination(&fx, "NAS Backup", &repo_dir);
    let nonce = RunId::generate().map_or_else(|_| "0".into(), |r| r.as_str().to_string());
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
    let mut nested_backup = Backup::new("Pictures", Source::folder(&bilder_dir), dest.id.clone())
        .expect("nested backup");
    nested_backup.excludes = ExcludeRules {
        lines: vec!["*.tmp".to_string()],
        ..ExcludeRules::default()
    };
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

/// AC-M2-02-1, AC-M8-549-1, AC-M8-549-2, AC-M8-549-3, AC-M8-549-4: `ExcludeFolderPickerDialog` GUI smoke test.
#[test]
fn issue_549_excludes_picker_multi_select_and_keyboard_gui_smoke() {
    let fx = SmokeFixture::new("m2-exclude-picker", latest_restic());
    let (iso, restic) = (&fx.iso, &fx.restic);
    let src_dir = iso.root.join("src_picker");
    let repo_dir = iso.root.join("repo_picker");
    for rel in [
        "alpha/R&D <b>x</b>",
        "alpha/sub_a",
        "beta/sub_b",
        ".hidden_dir",
        "already_excluded/child",
    ] {
        fs::create_dir_all(src_dir.join(rel)).expect("mkdir picker dir");
    }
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
    save_config(
        &iso.config_path(),
        &AppConfig {
            restic_provider: ResticProvider::Custom {
                path: restic.clone(),
            },
            destinations: vec![dest],
            backups: vec![backup],
            ..AppConfig::default()
        },
    )
    .expect("save picker fixture");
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

/// AC-M8-550-3: Importing plain folder paths from Expert Rules updates draft only.
#[test]
fn issue_550_excludes_import_folders_gui_smoke() {
    let fx = SmokeFixture::new("m2-exclude-import", latest_restic());
    let (iso, restic) = (&fx.iso, &fx.restic);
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
    save_config(
        &iso.config_path(),
        &AppConfig {
            restic_provider: ResticProvider::Custom {
                path: restic.clone(),
            },
            destinations: vec![dest],
            backups: vec![backup],
            ..AppConfig::default()
        },
    )
    .expect("save import fixture");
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
        assert_eq!(
            fs::read_to_string(iso.config_path()).expect("read config.toml after"),
            config_before,
            "AC-M8-550-3(b): config.toml must remain unchanged until [Save] ({layout}/{lang})"
        );
    }
}

/// AC-M8-551-3: Cleaning up missing excluded folders and expert rules updates draft only.
#[test]
fn issue_551_excludes_cleanup_missing_folders_gui_smoke() {
    let fx = SmokeFixture::new("m2-exclude-cleanup", latest_restic());
    let (iso, restic) = (&fx.iso, &fx.restic);
    let src_dir = iso.root.join("src_cleanup");
    let unmounted_dir = iso.root.join("unmounted_cleanup_src");
    let repo_dir = iso.root.join("repo_cleanup");
    fs::create_dir_all(src_dir.join("alpha")).expect("create alpha");
    let (dest, _pw) = local_destination(&fx, "Vault", &repo_dir);
    let mut b_ok =
        Backup::new("Cleanup Test", Source::folder(&src_dir), dest.id.clone()).expect("backup0");
    b_ok.excludes
        .folders
        .push(src_dir.join("alpha").to_string_lossy().into_owned());
    b_ok.excludes.folders.push(
        src_dir
            .join("missing_folder")
            .to_string_lossy()
            .into_owned(),
    );
    b_ok.excludes.lines = vec![
        src_dir
            .join("missing_expert")
            .to_string_lossy()
            .into_owned(),
        "*.tmp".to_string(),
        "node_modules".to_string(),
    ];
    let mut b_unmounted = Backup::new(
        "Unmounted Test",
        Source::folder(&unmounted_dir),
        dest.id.clone(),
    )
    .expect("backup1");
    b_unmounted.excludes.folders.push(
        unmounted_dir
            .join("missing_folder")
            .to_string_lossy()
            .into_owned(),
    );
    b_unmounted.excludes.lines.push(
        unmounted_dir
            .join("missing_expert")
            .to_string_lossy()
            .into_owned(),
    );
    save_config(
        &iso.config_path(),
        &AppConfig {
            restic_provider: ResticProvider::Custom {
                path: restic.clone(),
            },
            destinations: vec![dest],
            backups: vec![b_ok, b_unmounted],
            ..AppConfig::default()
        },
    )
    .expect("save cleanup fixture");
    let config_before = fs::read_to_string(iso.config_path()).expect("read initial config.toml");
    for (layout, lang) in [
        ("wide", "en"),
        ("wide", "de"),
        ("narrow", "en"),
        ("narrow", "de"),
    ] {
        let _daemon = fx.daemon(lang);
        let path = format!("target/smoke-artifacts/m2-exclude-cleanup-{layout}-{lang}.png");
        fx.ctx().run("m2-exclude-cleanup", layout, lang, &path, &[]);
        assert_eq!(
            fs::read_to_string(iso.config_path()).expect("read config.toml after"),
            config_before,
            "AC-M8-551-3(b): config.toml must remain unchanged until [Save] ({layout}/{lang})"
        );
    }
}

/// Consolidated M6-S28 retention and edit-page layout suite on one shared REST daemon:
/// AC-M6-28-1 (a)–(c), AC-M6-28-2 (a)–(b), AC-M6-28-3 (a), AC-M6-28-5 (a).
#[test]
fn ac_m6_28_1_2_3_5_retention_and_edit_pages_layout() {
    run_isolated_test(
        "ac_m6_28_1_2_3_5_retention_and_edit_pages_layout",
        "KESTIC_M6_28_1_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup {
                active_network: Some("HomeWifi"),
                known_networks: &["HomeWifi", "OfficeWifi"],
                ..FakeSetup::default()
            });
            let rig = start_gui_rig(root);
            let server = RestServerGuard::start_no_auth(&root.join("rest-data"));
            let dest = Destination::new(
                "Network Vault",
                DestinationKind::Rest {
                    url: server.url.clone(),
                    username: None,
                },
            )
            .expect("rest destination");
            connect_rest_repo(&rig.daemon.client, &rig.variant.bin, &server, &dest);
            let backup = add_folder_backup(
                &rig.daemon.client,
                &root.join("Documents"),
                &dest.id,
                "Documents",
                |_| {},
            );
            let env = [("KESTIC_SMOKE_BACKUP_ID", backup.id.as_str())];
            for lang in ["en", "de"] {
                smoke_shot(
                    root,
                    "m6-retention-wide-suite",
                    "wide",
                    lang,
                    "m6-retention-table",
                    &env,
                );
            }
            for lang in ["en", "de"] {
                run_smoke_ephemeral(root, "m6-retention-narrow-suite", "narrow", lang, &env);
            }
            for lang in ["en", "de"] {
                smoke_shot(
                    root,
                    "m6-edit-pages-height",
                    "wide",
                    lang,
                    "m6-edit-pages-height",
                    &env,
                );
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M6-28-4: window size and position remembered across starts.
#[test]
fn ac_m6_28_4_window_size_remembered() {
    run_isolated_test(
        "ac_m6_28_4_window_size_remembered",
        "KESTIC_M6_28_4_INNER",
        |root| {
            let rig = start_gui_rig(root);
            let file = root.join("state").join("kestic").join("window.toml");
            run_smoke_ephemeral(
                root,
                "m6-window-size",
                "wide",
                "en",
                &[("KESTIC_SMOKE_WINDOW_STEP", "first")],
            );
            let saved = fs::read_to_string(&file).expect("(a) window.toml in the state folder");
            assert!(
                saved.contains("width = 1000") && saved.contains("height = 800"),
                "(a) the saved size: {saved}"
            );
            run_smoke_ephemeral(
                root,
                "m6-window-size",
                "wide",
                "en",
                &[("KESTIC_SMOKE_WINDOW_STEP", "second")],
            );
            for bad in ["width = 200\nheight = 150\n", "width = \"wide\"\n"] {
                fs::write(&file, bad).expect("write unusable window.toml");
                run_smoke_ephemeral(
                    root,
                    "m6-window-size",
                    "wide",
                    "en",
                    &[("KESTIC_SMOKE_WINDOW_STEP", "unusable")],
                );
            }
            rig.daemon.stop();
        },
    );
}

/// #659: `BackupExcludesEditPage` stays strictly inside narrow viewport without horizontal overflow.
#[test]
fn backup_excludes_narrow_no_horizontal_overflow() {
    run_isolated_test(
        "backup_excludes_narrow_no_horizontal_overflow",
        "KESTIC_659_EXCLUDES_NARROW_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let rig = start_gui_rig(root);
            rig.daemon
                .client
                .set_expert_mode(true)
                .expect("enable expert mode");
            let (dest, _pw) = add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &root.join("repo"),
                "Local Vault",
                |_| {},
            );
            let backup = add_folder_backup(
                &rig.daemon.client,
                &root.join("Documents"),
                &dest.id,
                "Documents",
                |b| {
                    b.excludes.folders = vec![
                        "node_modules".to_owned(),
                        "/home/user/Documents/projects/very-long-excluded-folder-name-for-narrow-elide-check/build".to_owned(),
                    ];
                    b.excludes.exclude_larger_than = Some("100M".to_owned());
                    b.excludes.exclude_if_present = vec![".nobackup".to_owned()];
                    let long_token = "unbroken_exclude_directory_token_0123456789_abcdefghijklmnopqrstuvwxyz_long";
                    b.excludes.lines = vec![
                        "*.tmp".to_owned(),
                        long_token.to_owned(),
                        format!("!{long_token}/keep"),
                    ];
                },
            );
            let env = [("KESTIC_SMOKE_BACKUP_ID", backup.id.as_str())];
            for lang in ["de", "en"] {
                smoke_shot(
                    root,
                    "m6-edit-pages-excludes-narrow",
                    "narrow",
                    lang,
                    "m6-excludes-narrow",
                    &env,
                );
            }
            rig.daemon.stop();
        },
    );
}

fn timeline_smoke(root: &Path, scene: &str, layout: &str, lang: &str, shot: &str, backup: &Backup) {
    let dark = shot.contains("-dark");
    smoke_shot(
        root,
        scene,
        layout,
        lang,
        shot,
        &[
            ("KESTIC_SMOKE_BACKUP_ID", backup.id.as_str()),
            if dark {
                DARK_ICON_THEME_ENV
            } else {
                ("KESTIC_SMOKE_ICON_THEME", "")
            },
        ],
    );
}

fn set_dark(root: &Path, dark: bool) {
    set_dark_theme(&IsolatedEnv::adopt(root).cfg, dark);
}

/// AC-M6-29-1 (b), AC-M6-29-4, AC-M6-29-5: retention timeline example (light/dark, EN/DE).
#[test]
fn ac_m6_29_4_timeline_example() {
    run_isolated_test(
        "ac_m6_29_4_timeline_example",
        "KESTIC_M6_29_4_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let rig = start_gui_rig(root);
            let (dest, _) = add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &root.join("repo"),
                "Disk",
                |_| {},
            );
            let backup = add_folder_backup(
                &rig.daemon.client,
                &root.join("Documents"),
                &dest.id,
                "Documents",
                |_| {},
            );
            // AC-M9-217-2 (b): renders wide EN + DE light & dark retention timeline screenshots (`1180x740`).
            for (dark, lang) in [(false, "en"), (false, "de"), (true, "en"), (true, "de")] {
                set_dark(root, dark);
                let shot = if dark {
                    "m6-timeline-example-dark"
                } else {
                    "m6-timeline-example"
                };
                timeline_smoke(root, "m6-timeline-example", "wide", lang, shot, &backup);
            }
            set_dark(root, false);
            timeline_smoke(
                root,
                "m6-timeline-example",
                "narrow",
                "de",
                "m6-timeline-example",
                &backup,
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-29-4 (b): retention timeline with eight rules across units and band styles.
#[test]
fn ac_m6_29_4_b_timeline_units() {
    run_isolated_test(
        "ac_m6_29_4_b_timeline_units",
        "KESTIC_M6_29_4_B_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let rig = start_gui_rig(root);
            let (dest, _) = add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &root.join("repo"),
                "Disk",
                |_| {},
            );
            let backup = add_folder_backup(
                &rig.daemon.client,
                &root.join("Documents"),
                &dest.id,
                "Documents",
                |_| {},
            );
            for (dark, layout, lang) in [
                (false, "wide", "en"),
                (false, "wide", "de"),
                (true, "wide", "en"),
                (true, "wide", "de"),
                (false, "narrow", "de"),
                (true, "narrow", "en"),
            ] {
                set_dark(root, dark);
                let shot = if dark {
                    "m6-timeline-units-dark"
                } else {
                    "m6-timeline-units"
                };
                timeline_smoke(root, "m6-timeline-units", layout, lang, shot, &backup);
            }
            set_dark(root, false);
            rig.daemon.stop();
        },
    );
}

/// AC-M6-29-3: retention timeline preview from `forget --dry-run --json` saves nothing.
#[test]
fn ac_m6_29_3_timeline_preview() {
    run_isolated_test(
        "ac_m6_29_3_timeline_preview",
        "KESTIC_M6_29_3_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let rig = start_gui_rig(root);
            let repo = root.join("repo");
            let (dest, password) =
                add_local_destination(&rig.daemon.client, &rig.variant.bin, &repo, "Disk", |_| {});
            let src = root.join("Documents");
            let backup = add_folder_backup(&rig.daemon.client, &src, &dest.id, "Documents", |_| {});
            for time in [
                "2026-12-01 09:00:00",
                "2026-11-30 12:00:00",
                "2026-11-29 12:00:00",
                "2026-11-27 12:00:00",
                "2026-11-22 12:00:00",
                "2026-11-15 12:00:00",
                "2026-10-31 12:00:00",
                "2026-09-30 12:00:00",
                "2026-06-30 12:00:00",
                "2025-12-31 12:00:00",
            ] {
                let out = Command::new(&rig.variant.bin)
                    .arg("-r")
                    .arg(&repo)
                    .args(["backup", "--quiet", "--no-cache", "--time", time, "--tag"])
                    .arg(backup.tag())
                    .arg(&src)
                    .env("RESTIC_PASSWORD", &password)
                    .env("TZ", "UTC")
                    .output()
                    .expect("spawn restic backup");
                assert!(
                    out.status.success(),
                    "restic backup --time {time}: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
            }
            for (dark, lang) in [(false, "en"), (false, "de"), (true, "en")] {
                set_dark(root, dark);
                let shot = if dark {
                    "m6-timeline-preview-dark"
                } else {
                    "m6-timeline-preview"
                };
                timeline_smoke(root, "m6-timeline-preview", "wide", lang, shot, &backup);
            }
            set_dark(root, false);
            rig.daemon.stop();
        },
    );
}

/// AC-M6-29-6: 2-hourly backup with `keep_within_hourly: 24h` shows 12 hourly ticks.
#[test]
fn ac_m6_29_6_hourly_timeline() {
    run_isolated_test(
        "ac_m6_29_6_hourly_timeline",
        "KESTIC_M6_29_6_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let rig = start_gui_rig(root);
            let (dest, _) = add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &root.join("repo"),
                "Disk",
                |_| {},
            );
            let backup = add_folder_backup(
                &rig.daemon.client,
                &root.join("Documents"),
                &dest.id,
                "Documents",
                |b| {
                    b.schedule = Schedule::EveryNHours { interval_hours: 2 };
                    b.retention = RetentionPolicy {
                        keep_within_hourly: Some(ResticDuration::parse("24h").expect("24h")),
                        ..RetentionPolicy::empty()
                    };
                },
            );
            for lang in ["en", "de"] {
                timeline_smoke(
                    root,
                    "m6-timeline-hourly",
                    "wide",
                    lang,
                    "m6-timeline-hourly",
                    &backup,
                );
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M6-46-2 (a, b, c) and AC-M6-46-3 (a, b): automatic own-repository exclude row and
/// other-destination repository warning with one-click exclude.
#[test]
fn ac_m6_46_2_and_46_3_gui_smoke() {
    run_isolated_test(
        "ac_m6_46_2_and_46_3_gui_smoke",
        "KESTIC_M6_46_GUI_INNER",
        |root| {
            let smoke_rig = GuiSmokeRig::start(root);
            let rig = &smoke_rig.rig;
            let src = root.join("src");
            let own_repo = src.join("OwnRepo");
            let other_repo = src.join("OtherRepo");
            fs::create_dir_all(&own_repo).expect("mkdir own");
            fs::create_dir_all(&other_repo).expect("mkdir other");
            let own_dest = add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &own_repo,
                "OwnLocal",
                |_| {},
            )
            .0;
            add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &other_repo,
                "OtherLocal",
                |_| {},
            );
            let backup = rig.add_backup_to(&own_dest, "Home", |b| {
                b.source = Source::folder(&src);
                b.run_conditions = RunConditions {
                    require_ac_power: false,
                    require_network: false,
                    ..RunConditions::default()
                };
            });
            smoke_shot(
                root,
                "m6-forms-repo-in-source",
                "wide",
                "en",
                "m6-forms-repo-in-source",
                &[],
            );
            let state = rig.daemon.client.get_state().expect("get_state");
            let entry = state
                .backups
                .iter()
                .find(|b| b.backup.id == backup.id)
                .expect("backup in state");
            let mut reset = entry.backup.clone();
            reset.excludes.folders.clear();
            rig.daemon
                .client
                .update_backup(&reset, &entry.revision)
                .expect("reset backup excludes");
            smoke_shot(
                root,
                "m6-forms-repo-in-source",
                "wide",
                "de",
                "m6-forms-repo-in-source",
                &[],
            );
            smoke_rig.stop();
        },
    );
}

/// AC-M19-873-1, AC-M19-873-2, AC-M19-873-3, AC-M19-873-5: failed/unstarted retention preview
/// asks with Cancel (default focus), Try Again, Save Anyway, and Help; cancelling from
/// Save-changes keeps the page open.
#[test]
fn m19_873_retention_preview_failed_dialog() {
    let restic = latest_restic();
    let fx = SmokeFixture::new("m19-873-preview-failed", restic.clone());
    let iso = &fx.iso;
    let src_dir = iso.root.join("src");
    fs::create_dir_all(&src_dir).expect("create src");
    fs::write(src_dir.join("note.txt"), "one\n").expect("write note");
    let repo_dir = iso.root.join("repo");
    let cache_dir = common::restic_cache_dir(&iso.root);
    let (dest, repo_pw) = local_destination(&fx, "Local", &repo_dir);
    let mut backup = Backup::new("Home", Source::folder(&src_dir), dest.id.clone()).expect("bk");
    backup.retention = RetentionPolicy {
        keep_last: Some(KeepCount::Count(5)),
        ..RetentionPolicy::empty()
    };
    let rig = ResticRig::new(&iso.root, &restic, datetime!(2026-11-16 11:00:00 UTC));
    let runtime = rig.runtime();
    let res1 = execute_backup(
        &backup,
        &dest,
        &iso.state_kestic_dir(),
        &runtime,
        None,
        &[],
        |_| {},
    )
    .expect("snap 1");
    assert_eq!(res1.exit_code, 0);
    fs::write(src_dir.join("note.txt"), "two\n").expect("update note");
    rig.clock.set(datetime!(2026-11-16 12:00:00 UTC));
    let res2 = execute_backup(
        &backup,
        &dest,
        &iso.state_kestic_dir(),
        &runtime,
        None,
        &[],
        |_| {},
    )
    .expect("snap 2");
    assert_eq!(res2.exit_code, 0);
    let initial_cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: restic.clone(),
        },
        destinations: vec![dest],
        backups: vec![backup],
        ..AppConfig::default()
    };
    let repo_env = repo_dir.to_string_lossy().into_owned();
    let missing_offline_docs_env = iso
        .root
        .join("no-offline-docs")
        .to_string_lossy()
        .into_owned();
    let url_log_path = iso.root.join("help-url.log");
    let url_log_env = url_log_path.to_string_lossy().into_owned();
    let ctx = fx.ctx();
    for (layout, lang) in [("wide", "en"), ("wide", "de"), ("narrow", "de")] {
        save_config(&iso.config_path(), &initial_cfg).expect("reset config");
        let _daemon = fx.daemon(lang);
        let shot_path =
            format!("target/smoke-artifacts/m19-873-preview-failed-{layout}-{lang}.png");
        remove_smoke_png(&shot_path);
        ctx.run_with_env(
            "m2-retention-preview-failed",
            layout,
            lang,
            &shot_path,
            &[],
            &[
                ("KESTIC_SMOKE_REPO_DIR", &repo_env),
                ("KESTIC_SMOKE_OFFLINE_DOCS_DIR", &missing_offline_docs_env),
                ("KESTIC_SMOKE_URL_LOG", &url_log_env),
                ("KESTIC_SMOKE_URL_FAIL", "1"),
            ],
        );
        assert_smoke_png(
            &shot_path,
            if layout == "wide" {
                (1180, 740)
            } else {
                (468, 432)
            },
        );
        let saved = load_config(&iso.config_path()).expect("reload config");
        assert_eq!(
            saved.backups[0].retention.keep_last,
            Some(KeepCount::Count(1)),
            "[{layout}/{lang}] Save Anyway must persist keep_last=1"
        );
        assert_eq!(
            count_repo_snapshots(&restic, &repo_dir, &repo_pw, &cache_dir),
            2,
            "[{layout}/{lang}] saving retention must not delete snapshots"
        );
    }
}

/// AC-M19-873-4: failed preview saves without dialog when Kestic knows the backup has 0 snapshots,
/// and asks when Kestic does not know.
#[test]
fn m19_873_retention_preview_failed_snapshot_knowledge() {
    let restic = latest_restic();
    let fx = SmokeFixture::new("m19-873-snapshot-knowledge", restic.clone());
    let iso = &fx.iso;
    let src_a = iso.root.join("src-a");
    let src_b = iso.root.join("src-b");
    fs::create_dir_all(&src_a).expect("create src_a");
    fs::create_dir_all(&src_b).expect("create src_b");
    let repo_dir = iso.root.join("repo");
    let (dest, _repo_pw) = local_destination(&fx, "Local", &repo_dir);
    let b_known_empty =
        Backup::new("KnownEmpty", Source::folder(&src_a), dest.id.clone()).expect("b_known_empty");
    let b_unknown =
        Backup::new("Unknown", Source::folder(&src_b), dest.id.clone()).expect("b_unknown");
    let cfg = AppConfig {
        restic_provider: ResticProvider::Custom { path: restic },
        destinations: vec![dest],
        backups: vec![b_known_empty, b_unknown],
        ..AppConfig::default()
    };
    save_config(&iso.config_path(), &cfg).expect("save config");
    let repo_env = repo_dir.to_string_lossy().into_owned();
    let _daemon = fx.daemon("en");
    fx.ctx().run_ephemeral_with_env(
        "m2-retention-snapshot-knowledge",
        "wide",
        "en",
        &[],
        &[("KESTIC_SMOKE_REPO_DIR", &repo_env)],
    );
    let saved = load_config(&iso.config_path()).expect("reload config");
    assert_eq!(
        saved.backups[0].retention.keep_last,
        Some(KeepCount::Count(3)),
        "(a) known 0-snapshot backup saved without dialog"
    );
    assert_ne!(
        saved.backups[1].retention.keep_last,
        Some(KeepCount::Count(3)),
        "(b) unknown backup did not save without confirmation"
    );
}
