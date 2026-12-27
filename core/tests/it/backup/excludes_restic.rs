// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: BSD-2-Clause

//! Real-restic integration tests for exclude patterns, options, and differential linting.

use crate::common;

use common::execute_backup;
use kestic_core::backup::{
    BackupExecutionContext, SnapshotListAccess, build_backup_command_spec_with_home,
    exclude_file_path, execute_backup_dry_run_with, execute_backup_with_inspector,
    list_snapshots_for_backup, write_exclude_file_with_home,
};
use kestic_core::excludes::{ExcludeLintKind, lint_exclude_rules, literal_exclude_pattern};
use kestic_core::model::{
    Backup, Destination, ExcludeRules, RunStatus, Source, evaluate_exclude_path,
};
use kestic_core::mount::SystemMountInspector;
use kestic_core::restic::ResticRuntime;
use kestic_test_support::runtime_dir::private_runtime_dir;
use kestic_test_support::tools::assert_has_flag_pair;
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
                lines: vec![literal_exclude_pattern(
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

fn dry_run_includes_file(
    restic_bin: &Path,
    env: &ResticTestEnv,
    fake_home: &Path,
    rules_text: &str,
    target_file: &Path,
    case_name: &str,
    label: &str,
) -> bool {
    let excl_file = env.root().join(format!("{case_name}.excl"));
    fs::write(&excl_file, format!("{rules_text}\n")).expect("write exclude file");
    let out = Command::new(restic_bin)
        .args(["backup", "--dry-run", "-vv", "--exclude-file"])
        .arg(&excl_file)
        .arg(fake_home)
        .env("HOME", fake_home)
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
    stdout.lines().any(|l| {
        l.starts_with("new")
            && l.split(',').next().is_some_and(|head| {
                let head = head.trim_end();
                head.strip_suffix(target_str.as_ref())
                    .is_some_and(|prefix| prefix.ends_with(char::is_whitespace))
            })
    })
}

/// Issue #772 (1.9a): Differential integration tests against real `restic backup --dry-run` for
/// `dir` + `dir/*` + `!dir/inner` (still ineffective unless `dir` itself is negated in between,
/// and unrelated `!*.keep` does not negate `$HOME/dir` while `!*` does negate `dir`).
#[test]
fn issue_772_lint_ineffective_negation_differential_restic() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let env = ResticTestEnv::new(&restic_bin);
        let fake_home = env.root().join("home_alice");
        let dir_inner = fake_home.join("dir").join("inner");
        write_file(&dir_inner, "keep.txt", b"keep");
        let inner_file = dir_inner.join("keep.txt");

        let rules_a1 = "dir\ndir/*\n!dir/inner";
        assert!(
            !dry_run_includes_file(
                &restic_bin,
                &env,
                &fake_home,
                rules_a1,
                &inner_file,
                "a1",
                label
            ),
            "{label} (a1): restic must exclude dir/inner/keep.txt when `dir` is not negated"
        );
        let warn_a1 = lint_exclude_rules(&ExcludeRules::from_text(rules_a1));
        assert_eq!(warn_a1.len(), 1, "{label} (a1): {warn_a1:?}");
        assert_eq!(warn_a1[0].kind, ExcludeLintKind::IneffectiveNegation);
        assert_eq!(warn_a1[0].line_number, 3);

        let rules_a2 = "dir\n!dir\ndir/*\n!dir/inner";
        assert!(dry_run_includes_file(
            &restic_bin,
            &env,
            &fake_home,
            rules_a2,
            &inner_file,
            "a2",
            label
        ));
        assert!(lint_exclude_rules(&ExcludeRules::from_text(rules_a2)).is_empty());

        let rules_a3 = "dir\n!*\ndir/*\n!dir/inner";
        assert!(dry_run_includes_file(
            &restic_bin,
            &env,
            &fake_home,
            rules_a3,
            &inner_file,
            "a3",
            label
        ));
        assert!(lint_exclude_rules(&ExcludeRules::from_text(rules_a3)).is_empty());

        let rules_a4 = "$HOME/dir\n!*.keep\n$HOME/dir/*\n!$HOME/dir/inner";
        assert!(!dry_run_includes_file(
            &restic_bin,
            &env,
            &fake_home,
            rules_a4,
            &inner_file,
            "a4",
            label
        ));
        let warn_a4 = lint_exclude_rules(&ExcludeRules::from_text(rules_a4));
        assert_eq!(warn_a4.len(), 1, "{label} (a4): {warn_a4:?}");
        assert_eq!(warn_a4[0].kind, ExcludeLintKind::IneffectiveNegation);

        let rules_a5_brace = "$HOME/dir\n!${HOME}/dir\n$HOME/dir/*\n!$HOME/dir/inner";
        assert!(dry_run_includes_file(
            &restic_bin,
            &env,
            &fake_home,
            rules_a5_brace,
            &inner_file,
            "a5_brace",
            label
        ));
        assert!(lint_exclude_rules(&ExcludeRules::from_text(rules_a5_brace)).is_empty());

        let rules_a5_abs = format!(
            "$HOME/dir\n!{}/dir\n$HOME/dir/*\n!$HOME/dir/inner",
            fake_home.display()
        );
        assert!(dry_run_includes_file(
            &restic_bin,
            &env,
            &fake_home,
            &rules_a5_abs,
            &inner_file,
            "a5_abs",
            label
        ));
        assert!(lint_exclude_rules(&ExcludeRules::from_text(&rules_a5_abs)).is_empty());

        let rules_a6 = "dir\n!dir\nd*\n!dir/inner";
        assert!(!dry_run_includes_file(
            &restic_bin,
            &env,
            &fake_home,
            rules_a6,
            &inner_file,
            "a6",
            label
        ));
        let warn_a6 = lint_exclude_rules(&ExcludeRules::from_text(rules_a6));
        assert_eq!(warn_a6.len(), 1, "{label} (a6): {warn_a6:?}");
        assert_eq!(warn_a6[0].kind, ExcludeLintKind::IneffectiveNegation);
        assert_eq!(warn_a6[0].line_number, 4);
    }
}

/// Issue #772 (1.9b): Differential integration tests against real `restic backup --dry-run` for
/// `$HOME/work`, `${HOME}/work`, and `/.../$USER_SUB/work` overridden by an expanded absolute
/// negation must not emit a false-positive `DuplicateRule`.
#[test]
fn issue_772_lint_env_overlap_differential_restic() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let env = ResticTestEnv::new(&restic_bin);
        let fake_home = env.root().join("home_alice");
        let work_dir = fake_home.join("work");
        let sub_sub_work = fake_home.join("sub").join("sub");
        write_file(&work_dir, "secret.txt", b"secret");
        write_file(&sub_sub_work, "work", b"rel");

        let work_file = work_dir.join("secret.txt");
        let rel_work_file = sub_sub_work.join("work");
        let abs_work = work_dir.to_string_lossy();

        let rules_b1_full = format!("$HOME/work\n!{abs_work}\n$HOME/work");
        let rules_b1_drop = format!("$HOME/work\n!{abs_work}");
        assert!(!dry_run_includes_file(
            &restic_bin,
            &env,
            &fake_home,
            &rules_b1_full,
            &work_file,
            "b1_full",
            label
        ));
        assert!(dry_run_includes_file(
            &restic_bin,
            &env,
            &fake_home,
            &rules_b1_drop,
            &work_file,
            "b1_drop",
            label
        ));
        assert!(lint_exclude_rules(&ExcludeRules::from_text(&rules_b1_full)).is_empty());

        let rules_b2_full = format!("${{HOME}}/work\n!{abs_work}\n${{HOME}}/work");
        let rules_b2_drop = format!("${{HOME}}/work\n!{abs_work}");
        assert!(!dry_run_includes_file(
            &restic_bin,
            &env,
            &fake_home,
            &rules_b2_full,
            &work_file,
            "b2_full",
            label
        ));
        assert!(dry_run_includes_file(
            &restic_bin,
            &env,
            &fake_home,
            &rules_b2_drop,
            &work_file,
            "b2_drop",
            label
        ));
        assert!(lint_exclude_rules(&ExcludeRules::from_text(&rules_b2_full)).is_empty());

        let root_str = env.root().to_string_lossy();
        let rules_b3_full =
            format!("{root_str}/$USER_SUB/work\n!{abs_work}\n{root_str}/$USER_SUB/work");
        let rules_b3_drop = format!("{root_str}/$USER_SUB/work\n!{abs_work}");
        assert!(!dry_run_includes_file(
            &restic_bin,
            &env,
            &fake_home,
            &rules_b3_full,
            &work_file,
            "b3_full",
            label
        ));
        assert!(dry_run_includes_file(
            &restic_bin,
            &env,
            &fake_home,
            &rules_b3_drop,
            &work_file,
            "b3_drop",
            label
        ));
        assert!(lint_exclude_rules(&ExcludeRules::from_text(&rules_b3_full)).is_empty());

        let rules_b4_full = "$SUB/work\n!$SUB/sub/work\n$SUB/work";
        let rules_b4_drop = "$SUB/work\n!$SUB/sub/work";
        assert!(!dry_run_includes_file(
            &restic_bin,
            &env,
            &fake_home,
            rules_b4_full,
            &rel_work_file,
            "b4_full",
            label
        ));
        assert!(dry_run_includes_file(
            &restic_bin,
            &env,
            &fake_home,
            rules_b4_drop,
            &rel_work_file,
            "b4_drop",
            label
        ));
        assert!(lint_exclude_rules(&ExcludeRules::from_text(rules_b4_full)).is_empty());
    }
}
