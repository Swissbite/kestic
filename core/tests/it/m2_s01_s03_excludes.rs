// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: BSD-2-Clause

use crate::common;

use common::execute_backup;
use kestic_test_support::config::load_config;
use kestic_test_support::runtime_dir::private_runtime_dir;

use kestic_test_support::tools::assert_has_flag_pair;

use kestic_core::backup::{
    BackupExecutionContext, SnapshotListAccess, build_backup_command_spec_with_home,
    exclude_file_path, execute_backup_dry_run_with, execute_backup_with_inspector,
    list_snapshots_for_backup, write_exclude_file_with_home,
};
use kestic_core::config::{AppConfig, CURRENT_CONFIG_VERSION, save_config};
use kestic_core::excludes::{
    ExcludeFolderImportPlan, ExcludeMatchSource, ImportSkipReason, apply_exclude_folder_import,
    has_importable_exclude_folders, plan_exclude_folder_import,
};
use kestic_core::model::{
    Backup, Destination, DestinationKind, ExcludeLineKind, ExcludeLintKind, ExcludeLintWarning,
    ExcludeRules, RunStatus, Source, TRASH_EXCLUDE_PATTERNS, classify_exclude_line,
    evaluate_exclude_path, lint_exclude_rules, normalize_folder_rule, validate_exclude_larger_than,
};
use kestic_core::mount::SystemMountInspector;
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::ResticRuntime;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;
use time::macros::datetime;

struct ResticTestEnv {
    _dir: TempDir,
    rig: common::ResticRig,
    repo_dir: PathBuf,
    state_dir: PathBuf,
    dest: Destination,
    repo_pw: String,
}

impl ResticTestEnv {
    fn new(restic_bin: &Path) -> Self {
        let dir = TempDir::new().expect("tempdir");
        let repo_dir = dir.path().join("repo");
        let state_dir = dir.path().join("state");
        fs::create_dir_all(&state_dir).expect("mkdir state");

        let rig =
            common::ResticRig::new(dir.path(), restic_bin, datetime!(2026-12-01 12:00:00 UTC));
        let (dest, repo_pw) = rig.local_repo("Local", &repo_dir);
        Self {
            _dir: dir,
            rig,
            repo_dir,
            state_dir,
            dest,
            repo_pw,
        }
    }

    fn root(&self) -> &Path {
        self._dir.path()
    }

    fn runtime(&self) -> ResticRuntime<'_> {
        self.rig.runtime()
    }

    fn snapshot_relative_paths(
        &self,
        backup: &Backup,
        src_root: &Path,
        label: &str,
    ) -> Vec<String> {
        let cache_str = self.rig.cache_dir.to_string_lossy();
        let snaps = list_snapshots_for_backup(
            &backup.id,
            &SnapshotListAccess {
                destination: &self.dest,
                resolved: &self.rig.resolved,
                kestic_binary: &self.rig.helper,
                secret_store: &self.rig.store,
                clock: &self.rig.clock,
                extra_env: &[("RESTIC_CACHE_DIR", cache_str.as_ref())],
                runtime_dir: Some(private_runtime_dir()),
                ssh_config: None,
            },
        )
        .expect("list snapshots");
        assert_eq!(snaps.len(), 1, "{label}: expected exactly 1 snapshot");
        let snap_id = snaps[0].short_id.as_deref().unwrap_or(snaps[0].id.as_str());

        let ls_out = Command::new(&self.rig.resolved.binary)
            .args([
                "-r",
                &self.repo_dir.to_string_lossy(),
                "ls",
                "--no-lock",
                snap_id,
            ])
            .env("RESTIC_PASSWORD", &self.repo_pw)
            .env("RESTIC_CACHE_DIR", &self.rig.cache_dir)
            .output()
            .expect("restic ls");
        assert!(
            ls_out.status.success(),
            "{label}: restic ls failed: {}",
            String::from_utf8_lossy(&ls_out.stderr)
        );

        let prefix = src_root.to_string_lossy();
        let prefix = prefix.trim_end_matches('/');
        String::from_utf8_lossy(&ls_out.stdout)
            .lines()
            .filter_map(|line| {
                let rel = line.strip_prefix(prefix)?;
                let rel = rel.strip_prefix('/').unwrap_or(rel);
                if rel.is_empty() {
                    None
                } else {
                    Some(rel.to_string())
                }
            })
            .collect()
    }
}

fn write_file(base: &Path, rel: &str, bytes: &[u8]) {
    let target = base.join(rel);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).expect("mkdir parent");
    }
    fs::write(target, bytes).expect("write file");
}

#[test]
fn ac_m2_01_1_exclude_file_path_and_cli_flag() {
    let (_label, restic_bin) = common::restic_binaries_latest()
        .into_iter()
        .next()
        .expect("restic binary");
    let env = ResticTestEnv::new(&restic_bin);
    let src = env.root().join("src");
    write_file(&src, "keep.txt", b"keep");
    write_file(&src, "skip.tmp", b"skip");

    let mut backup =
        Backup::new("Excl Path", Source::folder(&src), env.dest.id.clone()).expect("create backup");
    backup.excludes = ExcludeRules::from_text("*.tmp");

    let expected_path = exclude_file_path(&env.state_dir, &backup.id);
    assert_eq!(
        expected_path,
        env.state_dir
            .join("excludes")
            .join(format!("{}.txt", backup.id))
    );

    let spec = build_backup_command_spec_with_home(
        &backup,
        &env.dest,
        &env.state_dir,
        &env.rig.resolved,
        &env.rig.helper,
        Some(Path::new("/home/tester")),
    )
    .expect("build spec");

    assert!(
        expected_path.is_file(),
        "exclude file must exist at {}",
        expected_path.display()
    );
    let expected_str = expected_path.to_string_lossy().into_owned();
    assert_has_flag_pair(&spec.subcommand_args, "--exclude-file", &expected_str);
    assert_has_flag_pair(&spec.restic_argv(), "--exclude-file", &expected_str);

    let res = execute_backup(
        &backup,
        &env.dest,
        &env.state_dir,
        &env.runtime(),
        None,
        &[],
        |_| {},
    )
    .expect("execute backup");
    assert_eq!(res.exit_code, 0);
    assert_eq!(res.presentation.status, RunStatus::Ok);
    assert!(expected_path.is_file());
    assert_has_flag_pair(&res.command_record.args, "--exclude-file", &expected_str);
}

#[test]
fn ac_m2_01_2_unanchored_git_pattern_excludes_nested_git_dirs() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let env = ResticTestEnv::new(&restic_bin);
        let src = env.root().join("src");
        write_file(&src, "a/.git/x", b"git-obj-a");
        write_file(&src, "proj/b/.git/y", b"git-obj-b");
        write_file(&src, "a/f.txt", b"tracked");

        let mut backup =
            Backup::new("Git Excl", Source::folder(&src), env.dest.id.clone()).expect("backup");
        backup.excludes = ExcludeRules::from_text(".git");

        let res = execute_backup(
            &backup,
            &env.dest,
            &env.state_dir,
            &env.runtime(),
            None,
            &[],
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: execute_backup failed: {e}"));
        assert_eq!(res.exit_code, 0, "{label}");

        let paths = env.snapshot_relative_paths(&backup, &src, label);
        assert!(
            paths.iter().any(|p| p == "a/f.txt"),
            "{label}: a/f.txt missing from snapshot: {paths:?}"
        );
        assert!(
            !paths.iter().any(|p| p.contains(".git")),
            "{label}: .git path leaked into snapshot: {paths:?}"
        );
    }
}

#[test]
fn ac_m2_01_3_double_star_build_excludes_nested_build_dirs_keeps_build_txt() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let env = ResticTestEnv::new(&restic_bin);
        let src = env.root().join("src");
        write_file(&src, "build/out.o", b"obj1");
        write_file(&src, "sub/build/deep/artifact.bin", b"obj2");
        write_file(&src, "build.txt", b"keep-root");
        write_file(&src, "sub/build.txt", b"keep-sub");

        let mut backup =
            Backup::new("Build Excl", Source::folder(&src), env.dest.id.clone()).expect("backup");
        backup.excludes = ExcludeRules::from_text("**/build/**");

        let res = execute_backup(
            &backup,
            &env.dest,
            &env.state_dir,
            &env.runtime(),
            None,
            &[],
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: execute_backup failed: {e}"));
        assert_eq!(res.exit_code, 0, "{label}");

        let paths = env.snapshot_relative_paths(&backup, &src, label);
        assert!(
            paths.iter().any(|p| p == "build.txt"),
            "{label}: build.txt missing: {paths:?}"
        );
        assert!(
            paths.iter().any(|p| p == "sub/build.txt"),
            "{label}: sub/build.txt missing: {paths:?}"
        );
        assert!(
            !paths.iter().any(|p| p == "build/out.o"),
            "{label}: build/out.o should be excluded: {paths:?}"
        );
        assert!(
            !paths.iter().any(|p| p == "sub/build/deep/artifact.bin"),
            "{label}: sub/build/deep/artifact.bin should be excluded: {paths:?}"
        );
    }
}

#[test]
fn ac_m2_01_4_env_var_expansion_in_exclude_file() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let env = ResticTestEnv::new(&restic_bin);
        let src = env.root().join("workspace");
        write_file(&src, "src/excl/secret.dat", b"excluded");
        write_file(&src, "src/keep.txt", b"kept");

        let mut backup =
            Backup::new("Env Excl", Source::folder(&src), env.dest.id.clone()).expect("backup");
        backup.excludes = ExcludeRules::from_text("$TESTROOT/src/excl");

        let testroot = src.to_string_lossy().into_owned();
        let res = execute_backup(
            &backup,
            &env.dest,
            &env.state_dir,
            &env.runtime(),
            None,
            &[("TESTROOT", testroot.as_str())],
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: execute_backup failed: {e}"));
        assert_eq!(res.exit_code, 0, "{label}");

        // Exclude file itself keeps `$TESTROOT` literal for restic to expand at runtime.
        let excl_content =
            fs::read_to_string(exclude_file_path(&env.state_dir, &backup.id)).expect("read excl");
        assert_eq!(excl_content, "$TESTROOT/src/excl\n");

        let paths = env.snapshot_relative_paths(&backup, &src, label);
        assert!(
            paths.iter().any(|p| p == "src/keep.txt"),
            "{label}: src/keep.txt missing: {paths:?}"
        );
        assert!(
            !paths.iter().any(|p| p.starts_with("src/excl")),
            "{label}: src/excl should be excluded: {paths:?}"
        );
    }
}

#[test]
fn ac_m2_01_5_wildcard_with_negation_keeps_dir_inner() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let env = ResticTestEnv::new(&restic_bin);
        let src = env.root().join("src");
        write_file(&src, "dir/inner/kept.txt", b"inner-keep");
        write_file(&src, "dir/other.txt", b"other-skip");
        write_file(&src, "top.txt", b"top-keep");

        let mut backup =
            Backup::new("Negation", Source::folder(&src), env.dest.id.clone()).expect("backup");
        backup.excludes = ExcludeRules::from_text("dir/*\n!dir/inner");

        let res = execute_backup(
            &backup,
            &env.dest,
            &env.state_dir,
            &env.runtime(),
            None,
            &[],
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: execute_backup failed: {e}"));
        assert_eq!(res.exit_code, 0, "{label}");

        let paths = env.snapshot_relative_paths(&backup, &src, label);
        assert!(
            paths.iter().any(|p| p == "dir/inner/kept.txt"),
            "{label}: dir/inner/kept.txt missing: {paths:?}"
        );
        assert!(
            paths.iter().any(|p| p == "top.txt"),
            "{label}: top.txt missing: {paths:?}"
        );
        assert!(
            !paths.iter().any(|p| p == "dir/other.txt"),
            "{label}: dir/other.txt should be excluded: {paths:?}"
        );
    }
}

#[test]
fn ac_m2_01_6_negative_regex_not_treated_as_regex_or_converted_to_glob() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let env = ResticTestEnv::new(&restic_bin);
        let src = env.root().join("src");
        write_file(&src, "notes.txt", b"keep-1");
        write_file(&src, "sub/readme.txt", b"keep-2");

        let mut backup =
            Backup::new("No Regex", Source::folder(&src), env.dest.id.clone()).expect("backup");
        backup.excludes = ExcludeRules::from_text(r".*\.txt$");

        let res = execute_backup(
            &backup,
            &env.dest,
            &env.state_dir,
            &env.runtime(),
            None,
            &[],
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: execute_backup failed: {e}"));
        assert_eq!(res.exit_code, 0, "{label}");

        // Kestic must not silently rewrite regex into glob `*.txt`.
        let excl_content =
            fs::read_to_string(exclude_file_path(&env.state_dir, &backup.id)).expect("read excl");
        assert_eq!(excl_content, ".*\\.txt$\n");

        let paths = env.snapshot_relative_paths(&backup, &src, label);
        assert!(
            paths.iter().any(|p| p == "notes.txt"),
            "{label}: notes.txt missing: {paths:?}"
        );
        assert!(
            paths.iter().any(|p| p == "sub/readme.txt"),
            "{label}: sub/readme.txt missing: {paths:?}"
        );
    }
}

#[test]
fn ac_m2_01_7_and_01_9_simple_folder_rule_home_relative_vs_outside_home() {
    let home_alt = Path::new("/home/alt");

    // AC-M2-01-7: folder inside $HOME -> `$HOME/Downloads`
    let mut rules_inside = ExcludeRules {
        folders: vec!["/home/alt/Downloads".to_string()],
        ..ExcludeRules::default()
    };
    assert_eq!(
        rules_inside.to_exclude_file_contents_with_home(Some(home_alt)),
        "$HOME/Downloads\n"
    );
    rules_inside.normalize_folders(Some(home_alt));
    assert_eq!(rules_inside.folders, vec!["$HOME/Downloads"]);
    assert_eq!(
        normalize_folder_rule("/home/alt/Downloads/", Some(home_alt)),
        "$HOME/Downloads"
    );

    // AC-M2-01-9: folder outside $HOME -> absolute anchored path `/media/daten/tmp`
    let mut rules_outside = ExcludeRules {
        folders: vec!["/media/daten/tmp".to_string()],
        ..ExcludeRules::default()
    };
    assert_eq!(
        rules_outside.to_exclude_file_contents_with_home(Some(home_alt)),
        "/media/daten/tmp\n"
    );
    rules_outside.normalize_folders(Some(home_alt));
    assert_eq!(rules_outside.folders, vec!["/media/daten/tmp"]);

    // Also verify persisted exclude file via write_exclude_file_with_home.
    let dir = TempDir::new().expect("tempdir");
    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    let mut backup = Backup::new("Folders", Source::folder("/home/alt"), dest.id).expect("backup");
    backup.excludes = ExcludeRules {
        folders: vec![
            "/home/alt/Downloads".to_string(),
            "/media/daten/tmp".to_string(),
        ],
        ..ExcludeRules::default()
    };
    let excl_path =
        write_exclude_file_with_home(dir.path(), &backup, Some(home_alt)).expect("write excl");
    assert_eq!(
        fs::read_to_string(excl_path).expect("read excl"),
        "$HOME/Downloads\n/media/daten/tmp\n"
    );
}

#[test]
fn ac_m2_01_10_portable_home_exclude_generated_under_alt_used_under_neu() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let env = ResticTestEnv::new(&restic_bin);
        let home_alt = env.root().join("home_alt");
        let home_neu = env.root().join("home_neu");
        fs::create_dir_all(&home_alt).expect("mkdir home_alt");
        write_file(&home_neu, "Downloads/big.iso", b"iso-bytes");
        write_file(&home_neu, "Documents/report.txt", b"important");

        // Create and normalize under HOME=/home/alt -> emits `$HOME/Downloads`.
        let mut excludes = ExcludeRules {
            folders: vec![home_alt.join("Downloads").to_string_lossy().into_owned()],
            ..ExcludeRules::default()
        };
        excludes.normalize_folders(Some(&home_alt));
        assert_eq!(excludes.folders, vec!["$HOME/Downloads"]);

        let mut backup = Backup::new(
            "Portable Home",
            Source::folder(&home_neu),
            env.dest.id.clone(),
        )
        .expect("backup");
        backup.excludes = excludes;

        // First generate exclude file under HOME=/home/alt and check exact contents.
        let excl_path =
            write_exclude_file_with_home(&env.state_dir, &backup, Some(&home_alt)).expect("excl");
        assert_eq!(
            fs::read_to_string(&excl_path).expect("read excl"),
            "$HOME/Downloads\n"
        );

        // Now execute backup under HOME=/home/neu with source `/.../home_neu`.
        let neu_str = home_neu.to_string_lossy().into_owned();
        let res = execute_backup_with_inspector(
            &backup,
            &env.dest,
            &env.runtime(),
            &BackupExecutionContext {
                state_dir: &env.state_dir,
                home_dir: Some(&home_neu),
                inspector: &SystemMountInspector,
                cancel: None,
                extra_env: &[("HOME", neu_str.as_str())],
            },
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: execute_backup failed: {e}"));
        assert_eq!(res.exit_code, 0, "{label}");

        // Exclude file still stores `$HOME/Downloads` (not hardcoded to alt or neu).
        assert_eq!(
            fs::read_to_string(&excl_path).expect("read excl after"),
            "$HOME/Downloads\n"
        );

        let paths = env.snapshot_relative_paths(&backup, &home_neu, label);
        assert!(
            paths.iter().any(|p| p == "Documents/report.txt"),
            "{label}: Documents/report.txt missing: {paths:?}"
        );
        assert!(
            !paths.iter().any(|p| p.starts_with("Downloads")),
            "{label}: Downloads should be excluded under HOME=/home/neu: {paths:?}"
        );
    }
}

#[test]
fn ac_m2_01_8_expert_rule_with_comma_or_space_preserved_verbatim() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let env = ResticTestEnv::new(&restic_bin);
        let src = env.root().join("src");
        write_file(&src, "folder with spaces/skip me, please.txt", b"skip-1");
        write_file(&src, "folder with spaces/keep me.txt", b"keep-1");
        write_file(&src, "comma,dir/ignored.dat", b"skip-2");
        write_file(&src, "normal.txt", b"keep-2");

        let mut backup = Backup::new("Special Chars", Source::folder(&src), env.dest.id.clone())
            .expect("backup");
        backup.excludes =
            ExcludeRules::from_text("folder with spaces/skip me, please.txt\ncomma,dir");

        let res = execute_backup(
            &backup,
            &env.dest,
            &env.state_dir,
            &env.runtime(),
            None,
            &[],
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: execute_backup failed: {e}"));
        assert_eq!(res.exit_code, 0, "{label}");

        let excl_content =
            fs::read_to_string(exclude_file_path(&env.state_dir, &backup.id)).expect("read excl");
        let excl_lines: Vec<&str> = excl_content.lines().collect();
        assert_eq!(
            excl_lines,
            vec!["folder with spaces/skip me, please.txt", "comma,dir"],
            "{label}: lines must be preserved verbatim"
        );

        let paths = env.snapshot_relative_paths(&backup, &src, label);
        assert!(
            paths.iter().any(|p| p == "folder with spaces/keep me.txt"),
            "{label}: keep me.txt missing: {paths:?}"
        );
        assert!(
            paths.iter().any(|p| p == "normal.txt"),
            "{label}: normal.txt missing: {paths:?}"
        );
        assert!(
            !paths.iter().any(|p| p.contains("skip me, please.txt")),
            "{label}: skip me, please.txt should be excluded: {paths:?}"
        );
        assert!(
            !paths.iter().any(|p| p.starts_with("comma,dir")),
            "{label}: comma,dir should be excluded: {paths:?}"
        );
    }
}

#[test]
fn ac_m2_03_1_lint_warns_on_negation_under_whole_dir() {
    let rules = ExcludeRules::from_text("dir\n!dir/inner");
    let warnings = lint_exclude_rules(&rules);
    assert_eq!(
        warnings,
        vec![ExcludeLintWarning {
            kind: ExcludeLintKind::IneffectiveNegation,
            line_number: 2,
            rule: "!dir/inner".to_string(),
            parent_rule: "dir".to_string(),
            parent_line_number: Some(1),
            suggested_fix: "dir/*".to_string(),
        }]
    );

    // Also works when whole directory comes from simple folder rules.
    let folder_rules = ExcludeRules {
        folders: vec!["/data/cache".to_string()],
        lines: vec!["!/data/cache/keep".to_string()],
        ..ExcludeRules::default()
    };
    let folder_warnings = lint_exclude_rules(&folder_rules);
    assert_eq!(folder_warnings.len(), 1);
    assert_eq!(folder_warnings[0].line_number, 1);
    assert_eq!(folder_warnings[0].rule, "!/data/cache/keep");
    assert_eq!(folder_warnings[0].parent_rule, "/data/cache");
    assert_eq!(folder_warnings[0].suggested_fix, "/data/cache/*");
}

#[test]
fn ac_m2_03_2_negative_wildcard_dir_star_with_negation_has_zero_warnings() {
    let rules = ExcludeRules::from_text("dir/*\n!dir/inner");
    assert!(lint_exclude_rules(&rules).is_empty());

    let double_star = ExcludeRules::from_text("dir/**\n!dir/inner");
    assert!(lint_exclude_rules(&double_star).is_empty());
}

#[test]
fn ac_m2_03_3_lint_warning_does_not_block_validation_or_saving() {
    let dir = TempDir::new().expect("tempdir");
    let config_file = dir.path().join("config.toml");

    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    let mut backup =
        Backup::new("Warn Save", Source::folder("/tmp/src"), dest.id.clone()).expect("backup");
    backup.excludes = ExcludeRules::from_text("dir\n!dir/inner");

    // Precondition: lint warning is present.
    let warnings = lint_exclude_rules(&backup.excludes);
    assert_eq!(warnings.len(), 1);

    // Must still validate and persist cleanly.
    backup.validate().expect("backup validate succeeds");
    let cfg = AppConfig {
        config_version: CURRENT_CONFIG_VERSION,
        destinations: vec![dest],
        backups: vec![backup],
        ..AppConfig::default()
    };
    cfg.validate().expect("config validate succeeds");
    save_config(&config_file, &cfg).expect("save_config succeeds with lint warning");
    let loaded = load_config(&config_file).expect("load_config");
    assert_eq!(loaded, cfg);
}

#[test]
fn evaluate_exclude_path_covers_folders_trash_negations_and_ignore_case() {
    let home = Path::new("/home/alice");
    let source = Path::new("/home/alice");

    // Working negation vs shadowed negation.
    let working = ExcludeRules::from_text("dir/*\n!dir/inner");
    let res_inner = evaluate_exclude_path(&working, source, Some(home), "dir/inner");
    assert!(res_inner.included);
    assert_eq!(res_inner.matched_rule.as_deref(), Some("!dir/inner"));
    assert_eq!(res_inner.matched_line, Some(2));
    assert_eq!(res_inner.matched_source, ExcludeMatchSource::Expert);

    let res_other = evaluate_exclude_path(&working, source, Some(home), "dir/other.txt");
    assert!(!res_other.included);
    assert_eq!(res_other.matched_rule.as_deref(), Some("dir/*"));
    assert_eq!(res_other.matched_line, Some(1));

    let shadowed = ExcludeRules::from_text("dir\n!dir/inner");
    let res_shadowed = evaluate_exclude_path(&shadowed, source, Some(home), "dir/inner/file.txt");
    assert!(!res_shadowed.included);
    assert_eq!(res_shadowed.matched_rule.as_deref(), Some("dir"));
    assert_eq!(res_shadowed.matched_line, Some(1));

    // Simple folder + trash + ignore_case.
    let mut complex = ExcludeRules {
        folders: vec!["/home/alice/Downloads".to_string()],
        lines: vec!["*.TMP".to_string()],
        exclude_trash: true,
        ignore_case: true,
        ..ExcludeRules::default()
    };

    let folder_hit = evaluate_exclude_path(
        &complex,
        source,
        Some(home),
        "/home/alice/Downloads/archive.zip",
    );
    assert!(!folder_hit.included);
    assert_eq!(folder_hit.matched_source, ExcludeMatchSource::Folder);

    let trash_hit = evaluate_exclude_path(
        &complex,
        source,
        Some(home),
        "/home/alice/.local/share/Trash/files/old.doc",
    );
    assert!(!trash_hit.included);
    assert_eq!(trash_hit.matched_source, ExcludeMatchSource::Trash);

    let vol_trash_hit =
        evaluate_exclude_path(&complex, source, Some(home), "sub/.Trash-1000/deleted.txt");
    assert!(!vol_trash_hit.included);
    assert_eq!(vol_trash_hit.matched_source, ExcludeMatchSource::Trash);

    let case_hit = evaluate_exclude_path(&complex, source, Some(home), "notes/draft.tmp");
    assert!(!case_hit.included);
    assert_eq!(case_hit.matched_rule.as_deref(), Some("*.TMP"));

    complex.ignore_case = false;
    let case_miss = evaluate_exclude_path(&complex, source, Some(home), "notes/draft.tmp");
    assert!(case_miss.included);
    assert_eq!(case_miss.matched_source, ExcludeMatchSource::None);

    let empty = evaluate_exclude_path(&complex, source, Some(home), "   ");
    assert!(empty.included);
    assert_eq!(empty.matched_source, ExcludeMatchSource::Empty);
}

#[test]
fn exclude_options_validation_and_command_flags() {
    // Size validation.
    assert_eq!(validate_exclude_larger_than("500M").unwrap(), "500M");
    assert_eq!(validate_exclude_larger_than(" 2G ").unwrap(), "2G");
    assert_eq!(validate_exclude_larger_than("1024").unwrap(), "1024");
    assert!(validate_exclude_larger_than("").is_err());
    assert!(validate_exclude_larger_than("0").is_err());
    assert!(validate_exclude_larger_than("0G").is_err());
    assert!(validate_exclude_larger_than("500X").is_err());
    assert!(validate_exclude_larger_than("-10M").is_err());

    let bad_size = ExcludeRules {
        exclude_larger_than: Some("0M".to_string()),
        ..ExcludeRules::default()
    };
    assert!(bad_size.validate().is_err());

    let bad_marker = ExcludeRules {
        exclude_if_present: vec!["   ".to_string()],
        ..ExcludeRules::default()
    };
    assert!(bad_marker.validate().is_err());

    let bad_folder = ExcludeRules {
        folders: vec!["/tmp/a\nb".to_string()],
        ..ExcludeRules::default()
    };
    assert!(bad_folder.validate().is_err());

    let bad_bang_folder = ExcludeRules {
        folders: vec!["!important".to_string()],
        ..ExcludeRules::default()
    };
    assert!(bad_bang_folder.validate().is_err());

    let bad_hash_folder = ExcludeRules {
        folders: vec!["#comment".to_string()],
        ..ExcludeRules::default()
    };
    assert!(bad_hash_folder.validate().is_err());

    let bad_nul_folder = ExcludeRules {
        folders: vec!["/tmp/a\0b".to_string()],
        ..ExcludeRules::default()
    };
    assert!(bad_nul_folder.validate().is_err());

    let bad_newline_line = ExcludeRules {
        lines: vec!["*.tmp\n*.bak".to_string()],
        ..ExcludeRules::default()
    };
    assert!(bad_newline_line.validate().is_err());

    // Command flags: `--iexclude-file`, `--exclude-caches`, `--exclude-larger-than`, `--exclude-if-present`.
    let dir = TempDir::new().expect("tempdir");
    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("dest");
    let mut backup = Backup::new("Flags", Source::folder("/tmp/src"), dest.id.clone()).expect("bk");
    backup.excludes = ExcludeRules {
        folders: Vec::new(),
        lines: vec!["*.tmp".to_string()],
        exclude_caches: true,
        exclude_trash: true,
        exclude_larger_than: Some("10M".to_string()),
        ignore_case: true,
        exclude_if_present: vec![".nobackup".to_string(), ".kestic-ignore".to_string()],
        ..ExcludeRules::default()
    };

    let spec = build_backup_command_spec_with_home(
        &backup,
        &dest,
        dir.path(),
        &ResolvedRestic {
            binary: PathBuf::from("/usr/bin/restic"),
            version: semver::Version::new(0, 18, 0),
        },
        Path::new("/usr/bin/kestic"),
        Some(Path::new("/home/alice")),
    )
    .expect("build spec");

    let excl_path = exclude_file_path(dir.path(), &backup.id)
        .to_string_lossy()
        .into_owned();
    assert_has_flag_pair(&spec.subcommand_args, "--iexclude-file", &excl_path);
    assert!(!spec.subcommand_args.iter().any(|a| a == "--exclude-file"));
    assert!(spec.subcommand_args.iter().any(|a| a == "--exclude-caches"));
    assert_has_flag_pair(&spec.subcommand_args, "--exclude-larger-than", "10M");
    assert_has_flag_pair(&spec.subcommand_args, "--exclude-if-present", ".nobackup");
    assert_has_flag_pair(
        &spec.subcommand_args,
        "--exclude-if-present",
        ".kestic-ignore",
    );
    assert_has_flag_pair(&spec.subcommand_args, "--", "/tmp/src");

    let excl_content = fs::read_to_string(exclude_file_path(dir.path(), &backup.id)).unwrap();
    for pat in TRASH_EXCLUDE_PATTERNS {
        assert!(excl_content.contains(pat), "missing trash pattern {pat}");
    }
}

#[test]
fn exclude_options_integration_size_trash_ignore_case_and_if_present() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let env = ResticTestEnv::new(&restic_bin);
        let fake_home = env.root().join("home_user");

        write_file(&fake_home, "keep.txt", b"small-keep");
        write_file(&fake_home, "large.bin", &vec![b'A'; 4096]);
        write_file(&fake_home, "skip.TMP", b"upper-tmp");
        write_file(&fake_home, "skip2.Tmp", b"mixed-tmp");
        write_file(&fake_home, ".local/share/Trash/files/old.txt", b"trash-1");
        write_file(&fake_home, "vol/.Trash-1000/trashed.txt", b"trash-2");
        write_file(&fake_home, "marked/.nobackup", b"");
        write_file(&fake_home, "marked/secret.txt", b"marker-skip");
        write_file(&fake_home, "unmarked/visible.txt", b"marker-keep");

        let mut backup = Backup::new(
            "Options Integration",
            Source::folder(&fake_home),
            env.dest.id.clone(),
        )
        .expect("backup");
        backup.excludes = ExcludeRules {
            folders: Vec::new(),
            lines: vec!["*.tmp".to_string()],
            exclude_caches: false,
            exclude_trash: true,
            exclude_larger_than: Some("1k".to_string()),
            ignore_case: true,
            exclude_if_present: vec![".nobackup".to_string()],
            ..ExcludeRules::default()
        };

        let home_str = fake_home.to_string_lossy().into_owned();
        let res = execute_backup_with_inspector(
            &backup,
            &env.dest,
            &env.runtime(),
            &BackupExecutionContext {
                state_dir: &env.state_dir,
                home_dir: Some(&fake_home),
                inspector: &SystemMountInspector,
                cancel: None,
                extra_env: &[("HOME", home_str.as_str())],
            },
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: execute_backup failed: {e}"));
        assert_eq!(res.exit_code, 0, "{label}");

        let paths = env.snapshot_relative_paths(&backup, &fake_home, label);
        assert!(
            paths.iter().any(|p| p == "keep.txt"),
            "{label}: keep.txt missing: {paths:?}"
        );
        assert!(
            paths.iter().any(|p| p == "unmarked/visible.txt"),
            "{label}: unmarked/visible.txt missing: {paths:?}"
        );
        assert!(
            !paths.iter().any(|p| p == "large.bin"),
            "{label}: large.bin should be excluded by --exclude-larger-than 1k: {paths:?}"
        );
        assert!(
            !paths.iter().any(|p| p == "skip.TMP"),
            "{label}: case-insensitive *.tmp should exclude skip.TMP: {paths:?}"
        );
        assert!(
            !paths.iter().any(|p| p == "skip2.Tmp"),
            "{label}: case-insensitive *.tmp should exclude skip2.Tmp: {paths:?}"
        );
        assert!(
            !paths.iter().any(|p| p.contains(".local/share/Trash")),
            "{label}: the user trash should be excluded: {paths:?}"
        );
        assert!(
            !paths.iter().any(|p| p.contains(".Trash-1000")),
            "{label}: the per-drive trash should be excluded: {paths:?}"
        );
        assert!(
            !paths.iter().any(|p| p == "marked/secret.txt"),
            "{label}: marked/secret.txt should be excluded by .nobackup: {paths:?}"
        );
    }
}

#[test]
fn dry_run_preview_uses_isolated_temp_exclude_file_and_cleans_up() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let env = ResticTestEnv::new(&restic_bin);
        let src = env.root().join("src");
        write_file(&src, "keep.txt", b"keep");
        write_file(&src, "draft_only.log", b"draft");

        let mut saved_backup =
            Backup::new("Saved", Source::folder(&src), env.dest.id.clone()).expect("backup");
        saved_backup.excludes = ExcludeRules {
            lines: vec!["*.tmp".to_string()],
            exclude_caches: false,
            exclude_trash: false,
            ..ExcludeRules::default()
        };
        let saved_excl_path =
            write_exclude_file_with_home(&env.state_dir, &saved_backup, Some(env.root()))
                .expect("write saved excl");
        let saved_before = fs::read_to_string(&saved_excl_path).expect("read saved excl");
        assert_eq!(saved_before, "*.tmp\n");

        let mut preview_backup = saved_backup;
        preview_backup.excludes.lines = vec!["*.log".to_string()];

        let dry_res = execute_backup_dry_run_with(
            &preview_backup,
            &env.dest,
            &env.runtime(),
            &BackupExecutionContext {
                state_dir: &env.state_dir,
                home_dir: Some(env.root()),
                inspector: &SystemMountInspector,
                cancel: None,
                extra_env: &[],
            },
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: dry run failed: {e}"));

        assert_eq!(dry_res.total_files, 1, "{label}");
        assert!(
            dry_res.files.iter().any(|f| f.ends_with("/keep.txt")),
            "{label}: expected keep.txt in {:?}",
            dry_res.files
        );
        assert!(
            !dry_res.files.iter().any(|f| f.ends_with("/draft_only.log")),
            "{label}: draft_only.log should be excluded in preview: {:?}",
            dry_res.files
        );

        let saved_after = fs::read_to_string(&saved_excl_path).expect("read saved excl after");
        assert_eq!(
            saved_after, saved_before,
            "{label}: dry-run preview must not overwrite saved exclude file"
        );

        let leftovers: Vec<_> = fs::read_dir(env.state_dir.join("excludes"))
            .expect("read excludes dir")
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| name.contains(".preview-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "{label}: preview temp exclude files must be deleted: {leftovers:?}"
        );
    }
}

#[test]
fn differential_evaluate_exclude_path_matches_restic_dry_run() {
    for (label, restic_bin) in
        common::restic_binaries_all(common::VersionDependent::AcceptanceCriterion("AC-M2-03-3"))
    {
        for ignore_case in [false, true] {
            let env = ResticTestEnv::new(&restic_bin);
            let fake_home = env.root().join("home_diff");
            let home_str = fake_home.to_string_lossy().into_owned();

            let rel_files = [
                "docs/readme.txt",
                "docs/draft.tmp",
                "docs/UPPER.TMP",
                "build/app.o",
                "a/b/c/deep/file.log",
                "a/b/c/deep/keep.txt",
                "cache/sub/item.bin",
                "partial/temp1.dat",
                "partial/important.dat",
                "partial/sub/deep.dat",
                "partial/important_leaf/file.txt",
                "reex/inner/keep.txt",
                "reex/other.txt",
                "anch/inner/keep.txt",
                "anch/other.txt",
                "file_then_neg/inner/file.txt",
                "file_then_neg/inner/sub/deep.txt",
                "file_then_star/inner/sub/deep.txt",
                "brace_home/hit.txt",
                "$HOME_BACKUP/lit.txt",
                "env_sub/file.txt",
                "lit_dollar/$HOME/hit.txt",
                "lit_dollar_brace/${HOME}/hit.txt",
                "shadowed/nested/keep_me.txt",
                "folder with spaces/skip me, please.txt",
                "folder with spaces/keep me.txt",
                ".local/share/Trash/files/old.doc",
                "vol/.Trash-1000/trashed.txt",
                "exact_anchor/hit.txt",
                "sub/exact_anchor/miss.txt",
                "glob_q/a1.dat",
                "glob_q/a12.dat",
                "glob_cls/x2.log",
                "glob_cls/x9.log",
                "multi/seg/match/z.bak",
                "other/match/z.bak",
                "tilde_or_dollar/secret.key",
                "trailing_slash/inside.txt",
                "case_dir/MixedCase.Log",
                "root_span.span",
            ];
            for rel in &rel_files {
                write_file(&fake_home, rel, b"diff-payload");
            }

            let anchored_exact = format!("{}/exact_anchor/*.txt", fake_home.display());
            let anchored_neg_dir = format!("!{}/anch/inner", fake_home.display());
            let mut backup = Backup::new(
                "Differential",
                Source::folder(&fake_home),
                env.dest.id.clone(),
            )
            .expect("backup");
            backup.excludes = ExcludeRules {
                folders: vec![fake_home.join("cache").to_string_lossy().into_owned()],
                lines: vec![
                    "*.tmp".to_string(),
                    "*.o".to_string(),
                    "**/deep/*.log".to_string(),
                    "partial/*".to_string(),
                    "!partial/important.dat".to_string(),
                    "!partial/important_leaf/file.txt".to_string(),
                    "reex".to_string(),
                    "!reex".to_string(),
                    "reex/*".to_string(),
                    "!reex/inner".to_string(),
                    "anch/*".to_string(),
                    anchored_neg_dir,
                    "*.txt".to_string(),
                    "!docs/readme.txt".to_string(),
                    "!a/b/c/deep/keep.txt".to_string(),
                    "!folder with spaces/keep me.txt".to_string(),
                    "!sub/exact_anchor/miss.txt".to_string(),
                    "!reex/inner".to_string(),
                    "!anch/inner".to_string(),
                    "!file_then_neg/inner".to_string(),
                    "!file_then_star/inner/*".to_string(),
                    "!$HOME_BACKUP/lit.txt".to_string(),
                    "!env_sub/file.txt".to_string(),
                    "!lit_dollar/$HOME/hit.txt".to_string(),
                    "!lit_dollar_brace/${HOME}/hit.txt".to_string(),
                    "${HOME}/brace_home/*".to_string(),
                    "$HOME_BACKUP".to_string(),
                    "env_sub${HOME_BACKUP}/file.txt".to_string(),
                    "$PATH/**".to_string(),
                    "${PATH}/**".to_string(),
                    "$$HOME/hit.txt".to_string(),
                    "$${HOME}/hit.txt".to_string(),
                    "!$HOME/.local/share/Trash/files/old.doc".to_string(),
                    "!vol/.Trash-1000/trashed.txt".to_string(),
                    "shadowed".to_string(),
                    "!shadowed/nested/keep_me.txt".to_string(),
                    "folder with spaces/skip me, please.txt".to_string(),
                    anchored_exact,
                    "a?.dat".to_string(),
                    "x[1-3].log".to_string(),
                    "seg/match/*.bak".to_string(),
                    "$HOME/tilde_or_dollar/*.key".to_string(),
                    "trailing_slash/".to_string(),
                    "*mixedcase*".to_string(),
                    "home_diff/*.span".to_string(),
                ],
                exclude_caches: false,
                exclude_trash: true,
                exclude_larger_than: None,
                ignore_case,
                exclude_if_present: Vec::new(),
                ..ExcludeRules::default()
            };

            let dry = execute_backup_dry_run_with(
                &backup,
                &env.dest,
                &env.runtime(),
                &BackupExecutionContext {
                    state_dir: &env.state_dir,
                    home_dir: Some(&fake_home),
                    inspector: &SystemMountInspector,
                    cancel: None,
                    extra_env: &[("HOME", home_str.as_str())],
                },
                |_| {},
            )
            .unwrap_or_else(|e| panic!("{label} (ignore_case={ignore_case}): dry-run failed: {e}"));

            let included_by_restic: std::collections::HashSet<PathBuf> =
                dry.files.iter().map(PathBuf::from).collect();

            for rel in &rel_files {
                let abs_path = fake_home.join(rel);
                let restic_included = included_by_restic.contains(&abs_path);
                let eval = evaluate_exclude_path(
                    &backup.excludes,
                    &fake_home,
                    Some(&fake_home),
                    &abs_path.to_string_lossy(),
                );
                assert_eq!(
                    eval.included, restic_included,
                    "{label} (ignore_case={ignore_case}): mismatch for '{rel}': evaluate={eval:?}, restic_included={restic_included}, restic_files={:?}",
                    dry.files
                );
            }
        }
    }
}

/// Issue #379: a folder rule becomes an exclude-file line that matches exactly that folder,
/// whatever characters its name contains: (a) `\ [ ] * ?` are masked with `\`, (b) `$` becomes
/// `[$]`, (c) spaces and umlauts stay as they are, (d) the `$HOME` prefix Kestic writes stays a
/// variable, (e) expert lines stay patterns, unchanged, and (f) a line break in a name cannot
/// end the line.
#[test]
fn issue_379_folder_rule_lines_take_the_name_literally() {
    let home = Path::new("/home/u");
    let line = |folder: &str| {
        let rules = ExcludeRules {
            folders: vec![folder.to_string()],
            ..ExcludeRules::default()
        };
        rules.to_exclude_file_contents_with_home(Some(home))
    };
    let masked = [
        ("/home/u/Fotos [2020]", "$HOME/Fotos \\[2020\\]\n"),
        ("/home/u/a*b?", "$HOME/a\\*b\\?\n"),
        ("/home/u/back\\slash", "$HOME/back\\\\slash\n"),
        ("/data/x]y", "/data/x\\]y\n"),
    ];
    for (folder, expected) in masked {
        assert_eq!(line(folder), expected, "(a) {folder}");
    }
    let dollar = [
        ("/home/u/Kosten $X", "$HOME/Kosten [$]X\n"),
        ("/data/$HOME/z", "/data/[$]HOME/z\n"),
        ("/data/end$", "/data/end[$]\n"),
    ];
    for (folder, expected) in dollar {
        assert_eq!(line(folder), expected, "(b) {folder}");
    }
    assert_eq!(
        line("/home/u/Grüne Ordner"),
        "$HOME/Grüne Ordner\n",
        "(c) spaces and umlauts"
    );
    assert_eq!(line("/home/u"), "$HOME\n", "(d) the home folder itself");
    assert_eq!(
        line("/home/u/Kosten $X"),
        "$HOME/Kosten [$]X\n",
        "(d) only the prefix stays a variable"
    );
    let expert = ExcludeRules::from_text("$HOME/.cache\n**/*.[ot]mp\n!keep\\?");
    assert_eq!(
        expert.to_exclude_file_contents_with_home(Some(home)),
        "$HOME/.cache\n**/*.[ot]mp\n!keep\\?\n",
        "(e) expert lines unchanged"
    );
    assert_eq!(
        kestic_core::model::literal_exclude_pattern("/data/a\nb\rc.txt"),
        "/data/a?b?c.txt",
        "(f) line breaks"
    );
}

/// Issue #379: the negation lint reads a folder rule the way restic does: (a) a negation written
/// with the masked name is found under the folder, and (b) the suggested fix is masked as well.
#[test]
fn issue_379_lint_reads_folder_rules_literally() {
    let rules = ExcludeRules {
        folders: vec!["/data/Fotos [2020]".to_string()],
        lines: vec!["!/data/Fotos \\[2020\\]/keep".to_string()],
        ..ExcludeRules::default()
    };
    let warnings = lint_exclude_rules(&rules);
    assert_eq!(warnings.len(), 1, "(a) the negation is found");
    assert_eq!(
        warnings[0].suggested_fix, "/data/Fotos \\[2020\\]/*",
        "(b) masked fix"
    );
}

/// Issue #379: the path test treats a folder rule literally, as restic does with the written
/// line: (a) the folder `Fotos [2020]` is excluded, (b) `Fotos 2`, which the unmasked brackets
/// would match, is backed up, (c) a folder with `$` in its name is excluded, and (d) an expert
/// line with `\` matches its character literally.
#[test]
fn issue_379_path_test_takes_folder_names_literally() {
    let root = Path::new("/src");
    let rules = ExcludeRules {
        folders: vec![
            "/src/Fotos [2020]".to_string(),
            "/src/Kosten $X".to_string(),
        ],
        lines: vec!["/src/a\\*b".to_string()],
        ..ExcludeRules::default()
    };
    let included = |p: &str| evaluate_exclude_path(&rules, root, None, p).included;
    assert!(!included("/src/Fotos [2020]/a.jpg"), "(a) Fotos [2020]");
    assert!(included("/src/Fotos 2/a.jpg"), "(b) Fotos 2");
    assert!(!included("/src/Kosten $X/b.pdf"), "(c) Kosten $X");
    assert!(!included("/src/a*b"), "(d) a*b excluded");
    assert!(included("/src/aXb"), "(d) aXb backed up");
}

/// Issue #379: folder rules with `[ ] * ? \ $`,
/// spaces and umlauts in the name exclude exactly those folders, (a) as absolute paths and
/// (b) below `$HOME`; (c) folders that the unmasked brackets or wildcards would match are backed
/// up, and (d) a file excluded through «exclude this item» with such a name is not in the
/// snapshot.
#[test]
fn issue_379_backup_excludes_folders_with_pattern_characters() {
    let names = [
        "Fotos [2020]",
        "Kosten $X",
        "a*b?",
        "back\\slash",
        "x]y",
        "Grüne Ordner",
    ];
    for (label, restic_bin) in common::restic_binaries_latest() {
        for below_home in [false, true] {
            let case = if below_home { "(b)" } else { "(a)" };
            let env = ResticTestEnv::new(&restic_bin);
            let src = env.root().join("src");
            for name in names {
                write_file(&src, &format!("{name}/inside.txt"), b"skip");
            }
            write_file(&src, "Fotos 2/keep.txt", b"keep");
            write_file(&src, "aXbY/keep.txt", b"keep");
            write_file(&src, "Beleg [1] $X.txt", b"skip");
            write_file(&src, "plain.txt", b"keep");

            let home = below_home.then_some(src.as_path());
            let mut excludes = ExcludeRules {
                folders: names
                    .iter()
                    .map(|n| src.join(n).to_string_lossy().into_owned())
                    .collect(),
                lines: vec![kestic_core::model::literal_exclude_pattern(
                    &src.join("Beleg [1] $X.txt").to_string_lossy(),
                )],
                ..ExcludeRules::default()
            };
            excludes.normalize_folders(home);
            assert_eq!(
                excludes.folders.iter().all(|f| f.starts_with("$HOME/")),
                below_home,
                "{label} {case}: folder rules below $HOME"
            );
            let mut backup =
                Backup::new("Names", Source::folder(&src), env.dest.id.clone()).expect("backup");
            backup.excludes = excludes;

            let src_str = src.to_string_lossy().into_owned();
            let extra_env: &[(&str, &str)] = if below_home {
                &[("HOME", src_str.as_str())]
            } else {
                &[]
            };
            let res = execute_backup_with_inspector(
                &backup,
                &env.dest,
                &env.runtime(),
                &BackupExecutionContext {
                    state_dir: &env.state_dir,
                    home_dir: home,
                    inspector: &SystemMountInspector,
                    cancel: None,
                    extra_env,
                },
                |_| {},
            )
            .unwrap_or_else(|e| panic!("{label} {case}: execute_backup failed: {e}"));
            assert_eq!(res.exit_code, 0, "{label} {case}");

            let paths = env.snapshot_relative_paths(&backup, &src, label);
            for name in names {
                assert!(
                    !paths.iter().any(|p| p.starts_with(name)),
                    "{label} {case}: {name} is excluded: {paths:?}"
                );
            }
            assert!(
                paths.iter().any(|p| p == "Fotos 2/keep.txt"),
                "{label} {case} (c): Fotos 2 is backed up: {paths:?}"
            );
            assert!(
                paths.iter().any(|p| p == "aXbY/keep.txt"),
                "{label} {case} (c): aXbY is backed up: {paths:?}"
            );
            assert!(
                paths.iter().any(|p| p == "plain.txt"),
                "{label} {case}: plain.txt is backed up: {paths:?}"
            );
            assert!(
                !paths.iter().any(|p| p == "Beleg [1] $X.txt"),
                "{label} {case} (d): the excluded file is not in the snapshot: {paths:?}"
            );
        }
    }
}

/// AC-M8-709-4: `classify_exclude_line` distinguishes blank/comment, negated, plain path, and glob lines.
#[test]
fn ac_m8_709_4_classify_exclude_line_distinguishes_plain_glob_negated_and_comments() {
    assert_eq!(classify_exclude_line(""), ExcludeLineKind::BlankOrComment);
    assert_eq!(
        classify_exclude_line("   # comment"),
        ExcludeLineKind::BlankOrComment
    );
    assert_eq!(
        classify_exclude_line("!dir/inner"),
        ExcludeLineKind::Negated("dir/inner".to_string())
    );
    assert_eq!(
        classify_exclude_line("$HOME/.cache"),
        ExcludeLineKind::PlainPath("$HOME/.cache".to_string())
    );
    assert_eq!(
        classify_exclude_line(r"a\*b"),
        ExcludeLineKind::PlainPath(r"a\*b".to_string())
    );
    assert_eq!(
        classify_exclude_line("*.tmp"),
        ExcludeLineKind::GlobPattern("*.tmp".to_string())
    );
    assert_eq!(
        classify_exclude_line("dir/?oo"),
        ExcludeLineKind::GlobPattern("dir/?oo".to_string())
    );
    assert_eq!(
        classify_exclude_line("file[12].txt"),
        ExcludeLineKind::GlobPattern("file[12].txt".to_string())
    );
}

/// AC-M8-709-1: Missing `$` prefix on `HOME/...` or `!HOME/...` warns with `$HOME/...` fix,
/// while bare `HOME`, `USER/...`, unset `XDG_*`, `${HOME}/...`, `/HOME/...`, and `BUILD/out` do not warn.
#[test]
fn ac_m8_709_1_lint_warns_on_missing_dollar_env_prefix() {
    let rules = ExcludeRules::from_text(
        "HOME/.cache\n!HOME/.var/app\nUSER/docs\nXDG_CACHE_HOME/mesa\n${HOME}/.config\n$HOME/.local\n/HOME/foo\nBUILD/out",
    );
    let warnings = lint_exclude_rules(&rules);
    assert_eq!(
        warnings,
        vec![
            ExcludeLintWarning {
                kind: ExcludeLintKind::MissingEnvPrefix,
                line_number: 1,
                rule: "HOME/.cache".to_string(),
                parent_rule: "HOME".to_string(),
                parent_line_number: None,
                suggested_fix: "$HOME/.cache".to_string(),
            },
            ExcludeLintWarning {
                kind: ExcludeLintKind::MissingEnvPrefix,
                line_number: 2,
                rule: "!HOME/.var/app".to_string(),
                parent_rule: "HOME".to_string(),
                parent_line_number: None,
                suggested_fix: "!$HOME/.var/app".to_string(),
            },
        ]
    );
    assert!(lint_exclude_rules(&ExcludeRules::from_text("HOME")).is_empty());
}

/// AC-M8-709-2: Duplicate and redundant rules across folders, Trash preset, and expert lines warn,
/// while re-exclusions or re-negations after an intervening override do not warn.
#[test]
fn ac_m8_709_2_lint_warns_on_duplicate_and_redundant_rules() {
    let dup_lines = ExcludeRules::from_text("*.tmp\n.git\n*.tmp");
    assert_eq!(
        lint_exclude_rules(&dup_lines),
        vec![ExcludeLintWarning {
            kind: ExcludeLintKind::DuplicateRule,
            line_number: 3,
            rule: "*.tmp".to_string(),
            parent_rule: "*.tmp".to_string(),
            parent_line_number: None,
            suggested_fix: String::new(),
        }]
    );

    let folder_dup = ExcludeRules {
        folders: vec!["$HOME/.cache".to_string()],
        lines: vec![
            "$HOME/.cache".to_string(),
            "$HOME/.cache/thumbnails".to_string(),
        ],
        ..ExcludeRules::default()
    };
    assert_eq!(
        lint_exclude_rules(&folder_dup),
        vec![
            ExcludeLintWarning {
                kind: ExcludeLintKind::DuplicateRule,
                line_number: 1,
                rule: "$HOME/.cache".to_string(),
                parent_rule: "$HOME/.cache".to_string(),
                parent_line_number: None,
                suggested_fix: String::new(),
            },
            ExcludeLintWarning {
                kind: ExcludeLintKind::DuplicateRule,
                line_number: 2,
                rule: "$HOME/.cache/thumbnails".to_string(),
                parent_rule: "$HOME/.cache".to_string(),
                parent_line_number: None,
                suggested_fix: String::new(),
            },
        ]
    );

    let child_under_line = ExcludeRules::from_text("dir\ndir/sub");
    assert_eq!(
        lint_exclude_rules(&child_under_line),
        vec![ExcludeLintWarning {
            kind: ExcludeLintKind::DuplicateRule,
            line_number: 2,
            rule: "dir/sub".to_string(),
            parent_rule: "dir".to_string(),
            parent_line_number: None,
            suggested_fix: String::new(),
        }]
    );

    let trash_dup = ExcludeRules {
        exclude_trash: true,
        lines: vec!["$HOME/.local/share/Trash".to_string()],
        ..ExcludeRules::default()
    };
    assert_eq!(
        lint_exclude_rules(&trash_dup),
        vec![ExcludeLintWarning {
            kind: ExcludeLintKind::DuplicateRule,
            line_number: 1,
            rule: "$HOME/.local/share/Trash".to_string(),
            parent_rule: "$HOME/.local/share/Trash".to_string(),
            parent_line_number: None,
            suggested_fix: String::new(),
        }]
    );

    // Intervening negations or re-exclusions make the later rule live, not redundant.
    for live in [
        "dir/*\n!dir/sub\ndir/sub/cache",
        "dir/*\n!dir/sub\ndir/*",
        "*.log\n!important.log\n*.log",
        "dir/a\n!dir/a\ndir/a",
        "a/*\n!a/keep\na/keep\n!a/keep",
        "!a\na\n!a",
    ] {
        assert!(
            lint_exclude_rules(&ExcludeRules::from_text(live)).is_empty(),
            "expected no duplicate warning for live override sequence: {live:?}"
        );
    }

    let trash_re_excluded = ExcludeRules {
        exclude_trash: true,
        lines: vec![
            "!$HOME/.local/share/Trash".to_string(),
            "$HOME/.local/share/Trash".to_string(),
        ],
        ..ExcludeRules::default()
    };
    assert!(lint_exclude_rules(&trash_re_excluded).is_empty());

    // Redundant child under Trash preset warns.
    let trash_child = ExcludeRules {
        exclude_trash: true,
        lines: vec!["$HOME/.local/share/Trash/files".to_string()],
        ..ExcludeRules::default()
    };
    assert_eq!(
        lint_exclude_rules(&trash_child),
        vec![ExcludeLintWarning {
            kind: ExcludeLintKind::DuplicateRule,
            line_number: 1,
            rule: "$HOME/.local/share/Trash/files".to_string(),
            parent_rule: "$HOME/.local/share/Trash".to_string(),
            parent_line_number: None,
            suggested_fix: String::new(),
        }]
    );

    // Unrelated intervening negations or exclusions must not suppress real duplicates.
    let unrelated_neg = ExcludeRules::from_text("/alpha\n!/beta\n/alpha");
    assert_eq!(
        lint_exclude_rules(&unrelated_neg),
        vec![ExcludeLintWarning {
            kind: ExcludeLintKind::DuplicateRule,
            line_number: 3,
            rule: "/alpha".to_string(),
            parent_rule: "/alpha".to_string(),
            parent_line_number: None,
            suggested_fix: String::new(),
        }]
    );

    let unrelated_excl = ExcludeRules::from_text("!/alpha\n/beta\n!/alpha");
    assert_eq!(
        lint_exclude_rules(&unrelated_excl),
        vec![ExcludeLintWarning {
            kind: ExcludeLintKind::DuplicateRule,
            line_number: 3,
            rule: "!/alpha".to_string(),
            parent_rule: "!/alpha".to_string(),
            parent_line_number: None,
            suggested_fix: String::new(),
        }]
    );

    // Unrelated glob overrides on disjoint anchored paths must still warn on line 3.
    for disjoint in [
        "/alpha\n!/beta/*\n/alpha",
        "!/alpha\n/beta/*\n!/alpha",
        "/alpha/foo.log\n!/beta/*.log\n/alpha/foo.log",
        "/alpha/**\n!/beta/**\n/alpha/**",
    ] {
        let warnings = lint_exclude_rules(&ExcludeRules::from_text(disjoint));
        assert_eq!(
            warnings.len(),
            1,
            "expected DuplicateRule for disjoint glob sequence: {disjoint:?}"
        );
        assert_eq!(warnings[0].kind, ExcludeLintKind::DuplicateRule);
        assert_eq!(warnings[0].line_number, 3);
    }

    // Overlapping globs, basename/suffix matches, and ignore_case overrides must not warn.
    for live_overlap in [
        "*.log\n!important.*\n*.log",
        "file?.txt\n!file[0-9].txt\nfile?.txt",
        "dir/file.txt\n!file.txt\ndir/file.txt",
        "!file.txt\ndir/file.txt\n!file.txt",
        "/home/alice/dir/sub/file.txt\n!sub/file.txt\n/home/alice/dir/sub/file.txt",
    ] {
        assert!(
            lint_exclude_rules(&ExcludeRules::from_text(live_overlap)).is_empty(),
            "expected no duplicate warning for overlapping live sequence: {live_overlap:?}"
        );
    }
    for case_insensitive in ["*.TMP\n!keep.tmp\n*.TMP", "/alpha\n!/ALPHA\n/alpha"] {
        let rules = ExcludeRules {
            ignore_case: true,
            ..ExcludeRules::from_text(case_insensitive)
        };
        assert!(
            lint_exclude_rules(&rules).is_empty(),
            "expected no duplicate warning with ignore_case: {case_insensitive:?}"
        );
    }

    // Repeated `*` tokens must not blow up exponentially.
    let many_stars = ExcludeRules::from_text(
        "********************x\n!********************y\n********************x",
    );
    let star_warnings = lint_exclude_rules(&many_stars);
    assert_eq!(star_warnings.len(), 1);
    assert_eq!(star_warnings[0].kind, ExcludeLintKind::DuplicateRule);
    assert_eq!(star_warnings[0].line_number, 3);
}

/// AC-M8-550-1: `plan_exclude_folder_import` classifies anchored plain paths, globs, negations,
/// relative paths, regular files, non-existent paths, existing folders, and paths after `!`.
#[test]
fn ac_m8_550_1_plan_exclude_folder_import_classifies_rules() {
    let dir = TempDir::new().expect("tempdir");
    let home = dir.path().join("home");
    let existing_dir = home.join("Downloads");
    let existing_file = home.join("notes.txt");
    let special_dir = home.join("a[1]*b");
    let other_dir = dir.path().join("var_cache");
    fs::create_dir_all(&existing_dir).expect("mkdir Downloads");
    fs::create_dir_all(&special_dir).expect("mkdir special_dir");
    fs::create_dir_all(&other_dir).expect("mkdir other_dir");
    fs::write(&existing_file, b"hi").expect("write notes.txt");

    let existing_folders = vec!["$HOME/Downloads".to_string()];
    let lines_text = [
        "# comment stays ignored",
        "",
        "$HOME/Downloads",
        &format!("{}/MissingDir", home.display()),
        &format!(r"{}/a\[1\]\*b", home.display()),
        &other_dir.to_string_lossy(),
        &existing_file.to_string_lossy(),
        "*.tmp",
        "node_modules",
        "$HOME/../etc",
        "$OTHER/cache",
        "~/Videos",
        "/tmp/[$]dollar",
        "!$HOME/Downloads/keep",
        "$HOME/AfterNegation",
    ]
    .join("\n");

    assert!(has_importable_exclude_folders(&lines_text));
    assert!(!has_importable_exclude_folders(
        "*.tmp\nnode_modules\n!/foo\n$HOME/After"
    ));

    let plan: ExcludeFolderImportPlan =
        plan_exclude_folder_import(&existing_folders, &lines_text, Some(&home));

    // (a) & (c): only anchored plain paths before `!` (not regular files, not `..`, not other `$VAR`)
    let importable_lines: Vec<usize> = plan.importable.iter().map(|i| i.line_number).collect();
    assert_eq!(importable_lines, vec![3, 4, 5, 6]);

    assert_eq!(plan.importable[0].normalized_path, "$HOME/Downloads");
    assert!(plan.importable[0].exists_on_disk);
    assert!(plan.importable[0].already_in_folders);

    assert_eq!(plan.importable[1].normalized_path, "$HOME/MissingDir");
    assert!(!plan.importable[1].exists_on_disk);
    assert!(!plan.importable[1].already_in_folders);

    assert_eq!(plan.importable[2].normalized_path, "$HOME/a[1]*b");
    assert!(plan.importable[2].exists_on_disk);
    assert!(!plan.importable[2].already_in_folders);

    assert_eq!(
        plan.importable[3].normalized_path,
        other_dir.to_string_lossy().as_ref()
    );
    assert!(plan.importable[3].exists_on_disk);
    assert!(!plan.importable[3].already_in_folders);

    // (b): kept rules with their exact reasons
    let kept_reasons: Vec<(usize, ImportSkipReason)> = plan
        .kept
        .iter()
        .map(|k| (k.line_number, k.reason))
        .collect();
    assert_eq!(
        kept_reasons,
        vec![
            (7, ImportSkipReason::NotADirectory),
            (8, ImportSkipReason::GlobPattern),
            (9, ImportSkipReason::RelativePath),
            (10, ImportSkipReason::ParentTraversal),
            (11, ImportSkipReason::UnsupportedVar),
            (12, ImportSkipReason::UnsupportedVar),
            (13, ImportSkipReason::GlobPattern),
            (14, ImportSkipReason::Negation),
            (15, ImportSkipReason::AfterNegation),
        ]
    );
}

/// AC-M8-550-2: `apply_exclude_folder_import` unescapes, normalizes, deduplicates into `folders`,
/// removes only selected lines, and preserves generated `--exclude-file` semantics.
#[test]
fn ac_m8_550_2_apply_exclude_folder_import_unescapes_and_preserves_semantics() {
    let dir = TempDir::new().expect("tempdir");
    let home = dir.path().join("home");
    let special = home.join("a[1]*b");
    let escaped_misc = home.join(r"q?s\t#u");
    let bang_dir = dir.path().join("!bang");
    fs::create_dir_all(&special).expect("mkdir special");
    fs::create_dir_all(&escaped_misc).expect("mkdir escaped_misc");
    fs::create_dir_all(&bang_dir).expect("mkdir bang_dir");

    let existing_folders = vec!["$HOME/.cache".to_string()];
    let lines_text = [
        "# header comment",
        "",
        "$HOME/.cache",
        &format!(r"{}/a\[1\]\*b", home.display()),
        &format!(r"{}/q\?s\\t\#u", home.display()),
        &format!(r"{}/\!bang", dir.path().display()),
        "$HOME/Unselected",
        "*.tmp",
        "!$HOME/.cache/keep",
        "$HOME/AfterNeg",
    ]
    .join("\n");

    let before_rules = ExcludeRules {
        folders: existing_folders.clone(),
        lines: lines_text.lines().map(str::to_string).collect(),
        ..ExcludeRules::default()
    };
    let before_file = before_rules.to_exclude_file_contents_with_home(Some(&home));

    // Select lines 3, 4, 5, 6 (leave line 7 unselected, and ignore invalid/non-importable line 10).
    let (new_folders, new_lines_text) = apply_exclude_folder_import(
        &existing_folders,
        &lines_text,
        &[3, 4, 5, 6, 10],
        Some(&home),
    );

    // (a): normalized, unescaped, and deduplicated
    assert_eq!(
        new_folders,
        vec![
            "$HOME/.cache".to_string(),
            "$HOME/a[1]*b".to_string(),
            r"$HOME/q?s\t#u".to_string(),
            bang_dir.to_string_lossy().into_owned(),
        ]
    );

    // (b): comments, blank lines, unselected lines, and complex/after-negation lines preserved
    assert_eq!(
        new_lines_text,
        [
            "# header comment",
            "",
            "$HOME/Unselected",
            "*.tmp",
            "!$HOME/.cache/keep",
            "$HOME/AfterNeg",
        ]
        .join("\n")
    );

    // (c): generated exclude file preserves exact escaped patterns and ordering before `!`
    let after_rules = ExcludeRules {
        folders: new_folders,
        lines: new_lines_text.lines().map(str::to_string).collect(),
        ..ExcludeRules::default()
    };
    let after_file = after_rules.to_exclude_file_contents_with_home(Some(&home));
    assert!(after_file.contains(r"$HOME/a\[1\]\*b"));
    assert!(after_file.contains(r"$HOME/q\?s\\t#u"));
    assert!(after_file.contains(&format!("{}/!bang", dir.path().display())));
    assert!(after_file.contains("$HOME/AfterNeg"));
    // Every active pattern from `before_file` (excluding the header comment and duplicate `$HOME/.cache`)
    // is present in `after_file`, and `!$HOME/.cache/keep` remains before `$HOME/AfterNeg`.
    assert!(before_file.contains(r"a\[1\]\*b"));
    let neg_pos = after_file.find("!$HOME/.cache/keep").expect("negation");
    let after_pos = after_file.find("$HOME/AfterNeg").expect("after neg");
    assert!(neg_pos < after_pos);

    // Invalid restic escapes and control characters must stay in Expert Rules untouched.
    let invalid_lines =
        "/tmp/foo\\\n/tmp/trailing\\ \n/tmp/foo\\/bar\n/tmp/bad\rpath\n/tmp/bad\0path";
    let invalid_plan = plan_exclude_folder_import(&[], invalid_lines, Some(&home));
    assert!(invalid_plan.importable.is_empty());
    assert_eq!(
        invalid_plan
            .kept
            .iter()
            .map(|k| (k.line_number, k.reason))
            .collect::<Vec<_>>(),
        vec![
            (1, ImportSkipReason::InvalidSyntax),
            (2, ImportSkipReason::InvalidSyntax),
            (3, ImportSkipReason::InvalidSyntax),
            (4, ImportSkipReason::InvalidSyntax),
            (5, ImportSkipReason::InvalidSyntax),
        ]
    );
    let (inv_folders, inv_lines) =
        apply_exclude_folder_import(&[], invalid_lines, &[1, 2, 3, 4, 5], Some(&home));
    assert!(inv_folders.is_empty());
    assert_eq!(inv_lines, invalid_lines);

    // When `home_dir` is `None`, `$HOME/...` must not probe `$PWD/$HOME/...`.
    let no_home_plan = plan_exclude_folder_import(&[], "$HOME/Downloads", None);
    assert_eq!(no_home_plan.importable.len(), 1);
    assert!(!no_home_plan.importable[0].exists_on_disk);
}

/// AC-M8-551-1: `scan_missing_exclude_folders` detects non-existent `folders` and anchored
/// literal `lines`, while respecting the unmounted-source guardrail (including `Source::Drive`),
/// ignoring non-`NotFound` errors (`PermissionDenied`), and leaving globs, negations, comments,
/// `$VAR`, `..`, and unanchored relative patterns untouched.
#[test]
fn ac_m8_551_1_scan_missing_exclude_folders_and_guardrails() {
    use kestic_core::excludes::scan_missing_exclude_folders;
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let source = home.join("Documents");
    let existing_folder = home.join("Existing");
    let nested_rel = source.join("proj/sub/missing_rel");
    let locked_parent = source.join("locked");
    let locked_child = locked_parent.join("secret_sub");
    std::fs::create_dir_all(&existing_folder).expect("create existing");
    std::fs::create_dir_all(&nested_rel).expect("create nested_rel");
    std::fs::create_dir_all(&locked_child).expect("create locked_child");

    let missing_home = home.join("DeletedFolder");
    let missing_abs = tmp.path().join("deleted_abs");

    let folders = vec![
        "$HOME/Existing".to_string(),
        "$HOME/DeletedFolder".to_string(),
        missing_abs.to_string_lossy().into_owned(),
        locked_child.to_string_lossy().into_owned(),
    ];
    let lines_text = [
        "# comment",
        "",
        "$HOME/Existing",
        "$HOME/DeletedFolder",
        &format!("{}\\*star", tmp.path().join("escaped").display()),
        "sub/missing_rel",
        "./alpha",
        "*.tmp",
        "dir/foo?.txt",
        "dir/[a-z]/sub",
        "node_modules",
        "old_basename/",
        "!$HOME/DeletedFolder/keep",
        "$XDG_CACHE_HOME/missing",
        "$HOME/../outside",
        "~/missing_tilde",
        &locked_child.to_string_lossy(),
    ]
    .join("\n");

    // (a) Unreachable/missing source_path -> source_reachable = false and no entries marked missing.
    let unmounted_source = tmp.path().join("unmounted_drive");
    let unmounted_plan =
        scan_missing_exclude_folders(&unmounted_source, &folders, &lines_text, Some(&home), false);
    assert!(!unmounted_plan.source_reachable);
    assert!(unmounted_plan.missing_folders.is_empty());
    assert!(unmounted_plan.missing_expert_lines.is_empty());

    // (b) Reachable source_path -> detects missing folders and anchored literal expert lines,
    // while PermissionDenied (chmod 000) is NOT treated as missing.
    std::fs::set_permissions(&locked_parent, std::fs::Permissions::from_mode(0o000))
        .expect("chmod 000");
    let plan = scan_missing_exclude_folders(&source, &folders, &lines_text, Some(&home), false);
    std::fs::set_permissions(&locked_parent, std::fs::Permissions::from_mode(0o700))
        .expect("restore 700");

    assert!(plan.source_reachable);
    assert_eq!(plan.missing_folders.len(), 2);
    assert_eq!(plan.missing_folders[0].index, 1);
    assert_eq!(plan.missing_folders[0].rule, "$HOME/DeletedFolder");
    assert_eq!(
        plan.missing_folders[0].resolved_path,
        missing_home.to_string_lossy()
    );
    assert_eq!(plan.missing_folders[1].index, 2);
    assert_eq!(
        plan.missing_folders[1].resolved_path,
        missing_abs.to_string_lossy()
    );

    // (c) Globs (*, ?, [), negations, comments, $VAR, .., and unanchored relative patterns untouched.
    assert_eq!(
        plan.missing_expert_lines
            .iter()
            .map(|m| (m.line_number, m.raw_line.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (4, "$HOME/DeletedFolder"),
            (
                5,
                &format!("{}\\*star", tmp.path().join("escaped").display()) as &str
            ),
        ]
    );
    assert_eq!(
        plan.missing_expert_lines[1].resolved_path,
        tmp.path().join("escaped*star").to_string_lossy()
    );

    // (b2) ignore_case = true (--iexclude-file) matches differently-cased existing folders,
    // including backtracking across empty case-collision siblings, U+0130 ('İ'), and literal '\' in folders.
    let icase_cache_upper = home.join("Cache");
    let icase_cache_lower_sub = home.join("cache/sub");
    let icase_idir = home.join("idir");
    let backslash_dir = home.join(r"dir\name");
    std::fs::create_dir_all(&icase_cache_upper).expect("create Cache");
    std::fs::create_dir_all(&icase_cache_lower_sub).expect("create cache/sub");
    std::fs::create_dir_all(&icase_idir).expect("create idir");
    std::fs::create_dir_all(&backslash_dir).expect("create dir\\name");

    let icase_folders = vec![
        "$HOME/existing".to_string(),
        "$HOME/missing".to_string(),
        r"$HOME/dir\name".to_string(),
    ];
    let icase_lines = "$HOME/existing\n$HOME/Cache/sub\n$HOME/\u{0130}dir\n$HOME/missing";
    let icase_plan =
        scan_missing_exclude_folders(&source, &icase_folders, icase_lines, Some(&home), true);
    assert_eq!(icase_plan.missing_folders.len(), 1);
    assert_eq!(icase_plan.missing_folders[0].rule, "$HOME/missing");
    assert_eq!(icase_plan.missing_expert_lines.len(), 1);
    assert_eq!(icase_plan.missing_expert_lines[0].raw_line, "$HOME/missing");
}

/// AC-M8-551-1(a): `Source::Drive` with empty mountpoint, unmounted mountpoint, or mismatched
/// drive identity reports `source_reachable == false` and marks zero entries missing.
#[test]
fn ac_m8_551_1_drive_mount_and_mismatch_guardrails() {
    use kestic_core::excludes::scan_missing_exclude_folders_for_backup;
    use kestic_core::model::{Backup, DestinationId, Source, SourceIdentity};
    use kestic_core::mount::{FakeMountInspector, FakeMountState};

    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let folders = vec!["$HOME/DeletedFolder".to_string()];
    let lines_text = "$HOME/DeletedFolder";

    // Empty mountpoint dir on disk -> source_reachable = false.
    let empty_drive_mp = tmp.path().join("empty_drive_mp");
    std::fs::create_dir_all(&empty_drive_mp).expect("create empty_drive_mp");
    let drive_backup = Backup::new(
        "Drive",
        Source::drive(&empty_drive_mp),
        DestinationId::generate().expect("dest"),
    )
    .expect("drive backup");
    let drive_plan = scan_missing_exclude_folders_for_backup(
        &drive_backup,
        &folders,
        lines_text,
        Some(&home),
        &FakeMountInspector::new(FakeMountState {
            mountinfo: String::new(),
            empty_dirs: [(empty_drive_mp, true)].into_iter().collect(),
            ..FakeMountState::default()
        }),
        false,
    );
    assert!(!drive_plan.source_reachable);
    assert!(drive_plan.missing_folders.is_empty());
    assert!(drive_plan.missing_expert_lines.is_empty());

    // Unmounted (non-empty mountinfo resolving to `/`, even with non-empty dir) -> false.
    let non_empty_mp = tmp.path().join("media/usb");
    std::fs::create_dir_all(non_empty_mp.join("placeholder")).expect("create placeholder");
    let unmounted_drive = Backup::new(
        "DriveUnmounted",
        Source::drive(&non_empty_mp),
        DestinationId::generate().expect("dest"),
    )
    .expect("drive unmounted");
    let unmounted_drive_plan = scan_missing_exclude_folders_for_backup(
        &unmounted_drive,
        &folders,
        lines_text,
        Some(&home),
        &FakeMountInspector::new(FakeMountState {
            mountinfo: "10 1 8:1 / / rw,relatime - ext4 /dev/sda1 rw\n".to_string(),
            ..FakeMountState::default()
        }),
        false,
    );
    assert!(!unmounted_drive_plan.source_reachable);
    assert!(unmounted_drive_plan.missing_folders.is_empty());

    // DriveMismatch (different FS UUID) -> false.
    let mountinfo_mismatch = format!(
        "10 1 8:1 / / rw,relatime - ext4 /dev/sda1 rw\n20 10 8:17 / {} rw,relatime - ext4 /dev/sdb1 rw\n",
        non_empty_mp.display()
    );
    let mut mismatch_drive = Backup::new(
        "DriveMismatch",
        Source::drive(&non_empty_mp),
        DestinationId::generate().expect("dest"),
    )
    .expect("drive mismatch");
    mismatch_drive.source.identity = Some(SourceIdentity::FsUuid {
        fs_uuid: "expected-uuid".to_string(),
    });
    let mismatch_plan = scan_missing_exclude_folders_for_backup(
        &mismatch_drive,
        &folders,
        lines_text,
        Some(&home),
        &FakeMountInspector::new(FakeMountState {
            mountinfo: mountinfo_mismatch,
            device_uuids: [(
                "/dev/sdb1".to_string(),
                ("other-uuid".to_string(), Some("OTHER".to_string())),
            )]
            .into_iter()
            .collect(),
            ..FakeMountState::default()
        }),
        false,
    );
    assert!(!mismatch_plan.source_reachable);
    assert!(mismatch_plan.missing_folders.is_empty());
}

/// AC-M8-551-2: `apply_missing_exclude_cleanup` removes only selected `folders` indices and
/// `lines` line numbers, preserving unselected entries, comments, blank lines, and rule order.
#[test]
fn ac_m8_551_2_apply_missing_exclude_cleanup_removes_only_selected() {
    use kestic_core::excludes::apply_missing_exclude_cleanup;

    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let source = home.join("Documents");
    std::fs::create_dir_all(home.join("Existing")).expect("create existing");
    std::fs::create_dir_all(&source).expect("create source");

    let folders = vec![
        "$HOME/Existing".to_string(),
        "$HOME/MissingA".to_string(),
        "$HOME/MissingB".to_string(),
    ];
    let lines_text = [
        "# header",
        "",
        "$HOME/MissingLine1",
        "*.tmp",
        "$HOME/MissingLine2",
        "!$HOME/keep",
    ]
    .join("\n");

    // (a) Remove only folder index 1 and line 3; keep folder 2 and line 5 (unselected),
    // and ignore forged non-missing index 0 or line 4.
    let (new_folders, new_lines) = apply_missing_exclude_cleanup(
        &source,
        &folders,
        &lines_text,
        &[0, 1],
        &[3, 4],
        Some(&home),
        false,
    );
    assert_eq!(
        new_folders,
        vec!["$HOME/Existing".to_string(), "$HOME/MissingB".to_string()]
    );
    // (b) Comments, blank lines, complex rules, and unselected missing line remain in order.
    assert_eq!(
        new_lines,
        "# header\n\n*.tmp\n$HOME/MissingLine2\n!$HOME/keep"
    );
}

/// Issue #772 (1.9): Differential integration tests against real `restic backup --dry-run` for:
/// (a) `dir` + `dir/*` + `!dir/inner` (still ineffective unless `dir` itself is negated in between,
///     and unrelated `!*.keep` does not negate `$HOME/dir` while `!*` does negate `dir`), and
/// (b) `$HOME/work`, `${HOME}/work`, and `/.../$USER_SUB/work` overridden by an expanded absolute
///     negation must not emit a false-positive `DuplicateRule`.
#[test]
fn issue_772_lint_ineffective_negation_and_env_overlap_differential_restic() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let env = ResticTestEnv::new(&restic_bin);
        let fake_home = env.root().join("home_alice");
        let work_dir = fake_home.join("work");
        let dir_inner = fake_home.join("dir").join("inner");
        let sub_sub_work = fake_home.join("sub").join("sub");
        write_file(&work_dir, "secret.txt", b"secret");
        write_file(&dir_inner, "keep.txt", b"keep");
        write_file(&sub_sub_work, "work", b"rel");

        let dry_run_includes = |rules_text: &str, target_file: &Path, case_name: &str| -> bool {
            let excl_file = env.root().join(format!("{case_name}.excl"));
            fs::write(&excl_file, format!("{rules_text}\n")).expect("write exclude file");
            let out = Command::new(&restic_bin)
                .args(["backup", "--dry-run", "-vv", "--exclude-file"])
                .arg(&excl_file)
                .arg(&fake_home)
                .env("HOME", &fake_home)
                .env("USER_SUB", "home_alice")
                .env("SUB", "sub")
                .env("RESTIC_REPOSITORY", &env.repo_dir)
                .env("RESTIC_PASSWORD", &env.repo_pw)
                .env("RESTIC_CACHE_DIR", &env.rig.cache_dir)
                .output()
                .expect("run restic backup --dry-run");
            assert!(
                out.status.success(),
                "{label}/{case_name}: restic dry-run failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let stdout = String::from_utf8_lossy(&out.stdout);
            let target_str = target_file.to_string_lossy();
            stdout
                .lines()
                .any(|l| l.starts_with("new") && l.contains(target_str.as_ref()))
        };

        let inner_file = dir_inner.join("keep.txt");
        let work_file = work_dir.join("secret.txt");
        let rel_work_file = sub_sub_work.join("work");

        // (a1) `dir` + `dir/*` + `!dir/inner`: restic excludes `dir/inner/keep.txt` -> linter warns.
        let rules_a1 = "dir\ndir/*\n!dir/inner";
        assert!(
            !dry_run_includes(rules_a1, &inner_file, "a1"),
            "{label} (a1): restic must exclude dir/inner/keep.txt when `dir` is not negated"
        );
        let warn_a1 = lint_exclude_rules(&ExcludeRules::from_text(rules_a1));
        assert_eq!(
            warn_a1.len(),
            1,
            "{label} (a1): linter must report IneffectiveNegation even when dir/* is present: {warn_a1:?}"
        );
        assert_eq!(warn_a1[0].kind, ExcludeLintKind::IneffectiveNegation);
        assert_eq!(warn_a1[0].line_number, 3);

        // (a2) `dir` + `!dir` + `dir/*` + `!dir/inner`: restic includes -> zero warnings.
        let rules_a2 = "dir\n!dir\ndir/*\n!dir/inner";
        assert!(
            dry_run_includes(rules_a2, &inner_file, "a2"),
            "{label} (a2): restic must include dir/inner/keep.txt when `dir` was negated in between"
        );
        assert!(
            lint_exclude_rules(&ExcludeRules::from_text(rules_a2)).is_empty(),
            "{label} (a2): linter must emit zero warnings when `dir` was negated in between"
        );

        // (a3) `dir` + `!*` + `dir/*` + `!dir/inner`: restic includes -> zero warnings.
        let rules_a3 = "dir\n!*\ndir/*\n!dir/inner";
        assert!(
            dry_run_includes(rules_a3, &inner_file, "a3"),
            "{label} (a3): restic must include dir/inner/keep.txt when `!*` negated `dir`"
        );
        assert!(
            lint_exclude_rules(&ExcludeRules::from_text(rules_a3)).is_empty(),
            "{label} (a3): linter must emit zero warnings when `!*` negated `dir`"
        );

        // (a4) `$HOME/dir` + `!*.keep` + `$HOME/dir/*` + `!$HOME/dir/inner`: unrelated `!*.keep`
        // does not negate `$HOME/dir` -> restic excludes -> linter still reports IneffectiveNegation.
        let rules_a4 = "$HOME/dir\n!*.keep\n$HOME/dir/*\n!$HOME/dir/inner";
        assert!(
            !dry_run_includes(rules_a4, &inner_file, "a4"),
            "{label} (a4): restic must exclude dir/inner/keep.txt when only `!*.keep` intervened"
        );
        let warn_a4 = lint_exclude_rules(&ExcludeRules::from_text(rules_a4));
        assert_eq!(
            warn_a4.len(),
            1,
            "{label} (a4): unrelated `!*.keep` must not suppress IneffectiveNegation: {warn_a4:?}"
        );
        assert_eq!(warn_a4[0].kind, ExcludeLintKind::IneffectiveNegation);

        // (a5) `$HOME/dir` negated by `!${HOME}/dir` or `!<home>/dir` -> restic includes -> zero warnings.
        let rules_a5_brace = "$HOME/dir\n!${HOME}/dir\n$HOME/dir/*\n!$HOME/dir/inner";
        assert!(
            dry_run_includes(rules_a5_brace, &inner_file, "a5_brace"),
            "{label} (a5): restic must include dir/inner/keep.txt when `!${{HOME}}/dir` negated `$HOME/dir`"
        );
        assert!(
            lint_exclude_rules(&ExcludeRules::from_text(rules_a5_brace)).is_empty(),
            "{label} (a5): `!${{HOME}}/dir` negating `$HOME/dir` must not warn IneffectiveNegation"
        );
        let rules_a5_abs = format!(
            "$HOME/dir\n!{}/dir\n$HOME/dir/*\n!$HOME/dir/inner",
            fake_home.display()
        );
        assert!(
            dry_run_includes(&rules_a5_abs, &inner_file, "a5_abs"),
            "{label} (a5): restic must include dir/inner/keep.txt when `!<home>/dir` negated `$HOME/dir`"
        );
        assert!(
            lint_exclude_rules(&ExcludeRules::from_text(&rules_a5_abs)).is_empty(),
            "{label} (a5): `!<home>/dir` negating `$HOME/dir` must not warn IneffectiveNegation"
        );

        // (a6) `dir` + `!dir` + `d*` + `!dir/inner`: later wildcard re-excludes `dir` -> restic excludes -> warns.
        let rules_a6 = "dir\n!dir\nd*\n!dir/inner";
        assert!(
            !dry_run_includes(rules_a6, &inner_file, "a6"),
            "{label} (a6): restic must exclude dir/inner/keep.txt when `d*` re-excludes `dir`"
        );
        let warn_a6 = lint_exclude_rules(&ExcludeRules::from_text(rules_a6));
        assert_eq!(
            warn_a6.len(),
            1,
            "{label} (a6): re-exclusion by `d*` must still report IneffectiveNegation: {warn_a6:?}"
        );
        assert_eq!(warn_a6[0].kind, ExcludeLintKind::IneffectiveNegation);
        assert_eq!(warn_a6[0].line_number, 4);

        // (b1) `$HOME/work` + `!<home>/work` + `$HOME/work`: line 3 is load-bearing in restic
        // (removing it includes `work/secret.txt`), so linter must emit zero DuplicateRule warnings.
        let abs_work = work_dir.to_string_lossy();
        let rules_b1_full = format!("$HOME/work\n!{abs_work}\n$HOME/work");
        let rules_b1_without_line3 = format!("$HOME/work\n!{abs_work}");
        assert!(
            !dry_run_includes(&rules_b1_full, &work_file, "b1_full"),
            "{label} (b1): all 3 lines must exclude work/secret.txt in restic"
        );
        assert!(
            dry_run_includes(&rules_b1_without_line3, &work_file, "b1_drop"),
            "{label} (b1): dropping line 3 must include work/secret.txt in restic (proving line 3 is live)"
        );
        assert!(
            lint_exclude_rules(&ExcludeRules::from_text(&rules_b1_full)).is_empty(),
            "{label} (b1): `$HOME/work` overridden by `!<abs>/work` must not warn DuplicateRule"
        );

        // (b2) `${HOME}/work` + `!<home>/work` + `${HOME}/work`: same differential invariant.
        let rules_b2_full = format!("${{HOME}}/work\n!{abs_work}\n${{HOME}}/work");
        let rules_b2_drop = format!("${{HOME}}/work\n!{abs_work}");
        assert!(!dry_run_includes(&rules_b2_full, &work_file, "b2_full"));
        assert!(dry_run_includes(&rules_b2_drop, &work_file, "b2_drop"));
        assert!(
            lint_exclude_rules(&ExcludeRules::from_text(&rules_b2_full)).is_empty(),
            "{label} (b2): `${{HOME}}/work` overridden by `!<abs>/work` must not warn DuplicateRule"
        );

        // (b3) Mid-path env var `<root>/$USER_SUB/work` + `!<abs>/work` + `<root>/$USER_SUB/work`.
        let root_str = env.root().to_string_lossy();
        let rules_b3_full =
            format!("{root_str}/$USER_SUB/work\n!{abs_work}\n{root_str}/$USER_SUB/work");
        let rules_b3_drop = format!("{root_str}/$USER_SUB/work\n!{abs_work}");
        assert!(!dry_run_includes(&rules_b3_full, &work_file, "b3_full"));
        assert!(dry_run_includes(&rules_b3_drop, &work_file, "b3_drop"));
        assert!(
            lint_exclude_rules(&ExcludeRules::from_text(&rules_b3_full)).is_empty(),
            "{label} (b3): mid-path `$USER_SUB` overridden by `!<abs>/work` must not warn DuplicateRule"
        );

        // (b4) Relative env var `$SUB/work` + `!$SUB/sub/work` + `$SUB/work` (`SUB=sub`):
        // restic excludes `sub/sub/work` with all 3 lines and includes it without line 3.
        let rules_b4_full = "$SUB/work\n!$SUB/sub/work\n$SUB/work";
        let rules_b4_drop = "$SUB/work\n!$SUB/sub/work";
        assert!(!dry_run_includes(rules_b4_full, &rel_work_file, "b4_full"));
        assert!(dry_run_includes(rules_b4_drop, &rel_work_file, "b4_drop"));
        assert!(
            lint_exclude_rules(&ExcludeRules::from_text(rules_b4_full)).is_empty(),
            "{label} (b4): relative `$SUB/work` overridden by `!$SUB/sub/work` must not warn DuplicateRule"
        );
    }
}
