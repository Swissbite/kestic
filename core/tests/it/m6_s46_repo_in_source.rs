// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S46: Source contains a repository (`AC-M6-46-1` .. `AC-M6-46-4`).

use crate::common;

use common::ResticRig;
use kestic_core::backup::{
    BackupExecutionContext, build_backup_command_spec_with_home, exclude_file_path,
    execute_backup_with_inspector,
};
use kestic_core::excludes::form::ExcludeForm;
use kestic_core::excludes::{find_other_repositories_in_source, own_repository_exclude_rule};
use kestic_core::model::{Backup, Destination, DestinationKind, ExcludeRules, Source};
use kestic_core::mount::SystemMountInspector;
use kestic_core::restic::command_kinds::{CommandContext, CommandKind, show_command};
use std::fs;
use std::os::unix::fs::symlink;
use std::process::Command;
use tempfile::TempDir;
use time::macros::datetime;

/// AC-M6-46-1: Given a backup with source `$HOME` and local destination under `$HOME/Backups/repo`,
/// when backed up: (a) the generated exclude file contains this destination's repository,
/// (b) the snapshot contains no file from the repository, and (c) «Show Command» shows the rule.
#[test]
fn ac_m6_46_1_own_repository_in_source_is_excluded_in_file_snapshot_and_command() {
    let (_label, restic_bin) = common::restic_binaries_latest()
        .into_iter()
        .next()
        .expect("restic binary");
    let dir = TempDir::new().expect("tempdir");
    let home = dir.path().join("home");
    let repo_dir = home.join("Backups/repo");
    fs::create_dir_all(&home).expect("mkdir home");
    fs::write(home.join("notes.txt"), "important notes").expect("write notes");

    let rig = ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 12:00:00 UTC));
    let (dest, pw) = rig.local_repo("Local", &repo_dir);
    let backup = Backup::new("Home", Source::folder(&home), dest.id.clone()).expect("backup");

    let state_dir = dir.path().join("state");
    let spec = build_backup_command_spec_with_home(
        &backup,
        &dest,
        &state_dir,
        &rig.resolved,
        &rig.helper,
        Some(&home),
    )
    .expect("command spec");

    let excl_path = exclude_file_path(&state_dir, &backup.id);
    let excl_contents = fs::read_to_string(&excl_path).expect("exclude file written");
    assert!(
        excl_contents.lines().any(|l| l == "$HOME/Backups/repo"),
        "(a) exclude file must contain own repo rule, got: {excl_contents:?}"
    );
    assert!(
        spec.subcommand_args.iter().any(|a| a == "--exclude-file"),
        "(a) backup command must pass --exclude-file: {:?}",
        spec.subcommand_args
    );

    let runtime = rig.runtime();
    let home_str = home.to_string_lossy().into_owned();
    let exec_res = execute_backup_with_inspector(
        &backup,
        &dest,
        &runtime,
        &BackupExecutionContext {
            state_dir: &state_dir,
            home_dir: Some(&home),
            inspector: &SystemMountInspector,
            cancel: None,
            extra_env: &[("HOME", &home_str)],
        },
        |_| {},
    )
    .expect("run backup");
    let snap_id = exec_res
        .stats
        .expect("stats")
        .snapshot_id
        .expect("snapshot id");

    let ls_out = Command::new(&rig.resolved.binary)
        .args(["-r", &repo_dir.to_string_lossy(), "ls", snap_id.as_str()])
        .env("RESTIC_PASSWORD", &pw)
        .env("RESTIC_CACHE_DIR", &rig.cache_dir)
        .output()
        .expect("restic ls");
    assert!(ls_out.status.success(), "restic ls failed");
    let ls_text = String::from_utf8_lossy(&ls_out.stdout);
    assert!(
        ls_text.contains("notes.txt"),
        "(b) snapshot should contain notes.txt: {ls_text}"
    );
    assert!(
        !ls_text.contains("Backups/repo"),
        "(b) snapshot must not contain any file from the repository: {ls_text}"
    );

    let shown = show_command(
        CommandKind::Backup,
        &CommandContext {
            destination: &dest,
            backup: Some(&backup),
            resolved: &rig.resolved,
            kestic_binary: &rig.helper,
            state_dir: &state_dir,
        },
    )
    .expect("show_command");
    assert!(
        shown.contains("--exclude-file") && shown.contains(excl_path.to_string_lossy().as_ref()),
        "(c) «Show Command» must reference the exclude file containing the rule: {shown}"
    );

    // AC-M6-46-1: user `!` negation rules (e.g. `!*`) must NOT re-include the own repository.
    let mut negated_backup =
        Backup::new("HomeNegated", Source::folder(&home), dest.id.clone()).expect("backup");
    negated_backup.excludes.lines = vec!["!*".to_string()];
    let neg_res = execute_backup_with_inspector(
        &negated_backup,
        &dest,
        &runtime,
        &BackupExecutionContext {
            state_dir: &state_dir,
            home_dir: Some(&home),
            inspector: &SystemMountInspector,
            cancel: None,
            extra_env: &[("HOME", &home_str)],
        },
        |_| {},
    )
    .expect("run negated backup");
    let neg_snap = neg_res.stats.expect("stats").snapshot_id.expect("snap id");
    let neg_ls = Command::new(&rig.resolved.binary)
        .args(["-r", &repo_dir.to_string_lossy(), "ls", neg_snap.as_str()])
        .env("RESTIC_PASSWORD", &pw)
        .env("RESTIC_CACHE_DIR", &rig.cache_dir)
        .output()
        .expect("restic ls");
    assert!(neg_ls.status.success(), "negated restic ls failed");
    let neg_ls_text = String::from_utf8_lossy(&neg_ls.stdout);
    assert!(
        !neg_ls_text.contains("Backups/repo"),
        "(b) snapshot with `!*` expert rule must still exclude own repository: {neg_ls_text}"
    );
}

/// AC-M6-46-2 (c): the automatic exclude rule is never stored in the user's saved `ExcludeRules`
/// list (`folders` or `lines`).
#[test]
fn ac_m6_46_2_auto_exclude_not_in_saved_rules() {
    let dir = TempDir::new().expect("tempdir");
    let home = dir.path().join("home");
    let repo_dir = home.join("Backups/repo");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");

    let dest = Destination::new("Local", DestinationKind::Local { path: repo_dir }).expect("dest");
    let backup = Backup::new("Home", Source::folder(&home), dest.id.clone()).expect("backup");

    let auto_rule =
        own_repository_exclude_rule(&backup.source.path, &dest, Some(&home)).expect("auto rule");
    assert_eq!(auto_rule, "$HOME/Backups/repo");

    let form = ExcludeForm::from_rules(&backup.excludes);
    let saved_rules = form.to_rules();
    assert!(
        !saved_rules.folders.contains(&auto_rule),
        "(c) auto rule must not be in saved user folders: {:?}",
        saved_rules.folders
    );
    assert!(
        !saved_rules.lines.contains(&auto_rule),
        "(c) auto rule must not be in saved user lines: {:?}",
        saved_rules.lines
    );
}

/// AC-M6-46-3: Given the source contains the repository of another local Kestic destination,
/// (a) a warning with that destination is returned, and (b) adding its normalized rule to
/// `ExcludeRules::folders` clears the warning.
#[test]
fn ac_m6_46_3_other_local_destination_warning_and_one_click_exclude() {
    let dir = TempDir::new().expect("tempdir");
    let home = dir.path().join("home");
    let own_repo = dir.path().join("external/own-repo");
    let other_repo = home.join("OtherBackups/repo");
    fs::create_dir_all(&own_repo).expect("mkdir own");
    fs::create_dir_all(&other_repo).expect("mkdir other");

    let own_dest = Destination::new("External", DestinationKind::Local { path: own_repo }).unwrap();
    let other_dest =
        Destination::new("Other Local", DestinationKind::Local { path: other_repo }).unwrap();
    let destinations = vec![own_dest.clone(), other_dest.clone()];

    let mut rules = ExcludeRules::default();
    let matches = find_other_repositories_in_source(
        &home,
        Some(&own_dest.id),
        &destinations,
        Some(&rules),
        Some(&home),
    );
    assert_eq!(matches.len(), 1, "(a) expected one other-repo warning");
    assert_eq!(matches[0].destination_id, other_dest.id);
    assert_eq!(matches[0].destination_name, "Other Local");
    assert_eq!(matches[0].normalized_rule, "$HOME/OtherBackups/repo");

    // (b) One-click exclude adds normalized_rule to user folders and clears the warning.
    rules.folders.push(matches[0].normalized_rule.clone());
    let after = find_other_repositories_in_source(
        &home,
        Some(&own_dest.id),
        &destinations,
        Some(&rules),
        Some(&home),
    );
    assert!(
        after.is_empty(),
        "(b) warning must clear after adding rule: {after:?}"
    );
}

/// AC-M6-46-4: (a) Paths with symlinks and `..` are resolved with the same boundaries as restore
/// target checking; (b) network destinations are not checked.
#[test]
fn ac_m6_46_4_symlinks_dotdot_boundaries_and_network_destinations() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();
    let real_src = root.join("real_src");
    let real_sub = real_src.join("sub");
    let real_repo = real_sub.join("repo");
    let outside = root.join("outside_repo");
    fs::create_dir_all(&real_repo).expect("mkdir real_repo");
    fs::create_dir_all(&outside).expect("mkdir outside");

    // Symlink inside real_src pointing outside: resolved repo is outside real_src -> NOT inside.
    let link_outside = real_src.join("link_out");
    symlink(&outside, &link_outside).expect("symlink out");
    // Symlink to real_src itself.
    let link_src = root.join("link_src");
    symlink(&real_src, &link_src).expect("symlink src");
    // Symlink inside real_src pointing to sub.
    let link_sub = real_src.join("link_sub");
    symlink(&real_sub, &link_sub).expect("symlink sub");

    let dest_real = Destination::new("Real", DestinationKind::Local { path: real_repo }).unwrap();
    let dest_dotdot = Destination::new(
        "DotDot",
        DestinationKind::Local {
            path: real_sub.join("../sub/repo"),
        },
    )
    .unwrap();
    let dest_via_link = Destination::new(
        "ViaLink",
        DestinationKind::Local {
            path: link_sub.join("repo"),
        },
    )
    .unwrap();
    let dest_out_link = Destination::new(
        "OutLink",
        DestinationKind::Local {
            path: link_outside.clone(),
        },
    )
    .unwrap();
    let dest_net = Destination::new(
        "REST",
        DestinationKind::Rest {
            url: "https://backup.example.org/repo".to_string(),
            username: None,
        },
    )
    .unwrap();

    // (a) Table of symlink and `..` boundary checks.
    assert!(
        own_repository_exclude_rule(&real_src, &dest_dotdot, None).is_some(),
        "(a) `..` path inside source must match"
    );
    assert!(
        own_repository_exclude_rule(&real_src, &dest_via_link, None).is_some(),
        "(a) symlink inside source pointing inside source must match"
    );
    assert!(
        own_repository_exclude_rule(&link_src, &dest_real, None).is_some(),
        "(a) symlinked source containing real repo must match"
    );
    assert!(
        own_repository_exclude_rule(&real_src, &dest_out_link, None).is_none(),
        "(a) symlink inside source pointing outside must NOT match"
    );

    // (a) Non-existent segments before `..` must still resolve symlinks and `..` boundaries.
    let dest_link_src_missing_dotdot = Destination::new(
        "LinkSrcMissingDotDot",
        DestinationKind::Local {
            path: link_src.join("missing/../sub/repo"),
        },
    )
    .unwrap();
    let dest_out_link_missing_dotdot = Destination::new(
        "OutLinkMissingDotDot",
        DestinationKind::Local {
            path: link_outside.join("missing/../repo"),
        },
    )
    .unwrap();
    let dest_missing_escape_outside = Destination::new(
        "MissingEscapeOutside",
        DestinationKind::Local {
            path: real_src.join("missing/../../outside_repo"),
        },
    )
    .unwrap();
    assert!(
        own_repository_exclude_rule(&real_src, &dest_link_src_missing_dotdot, None).is_some(),
        "(a) symlinked source with missing/../sub/repo must match"
    );
    assert!(
        own_repository_exclude_rule(&real_src, &dest_out_link_missing_dotdot, None).is_none(),
        "(a) outside symlink with missing/../repo must NOT match"
    );
    assert!(
        own_repository_exclude_rule(&real_src, &dest_missing_escape_outside, None).is_none(),
        "(a) missing/../../outside_repo escaping source must NOT match"
    );

    let dest_missing_dotdot_out_link = Destination::new(
        "MissingDotDotOutLink",
        DestinationKind::Local {
            path: real_src.join("missing/../link_out/repo"),
        },
    )
    .unwrap();
    assert!(
        own_repository_exclude_rule(&real_src, &dest_missing_dotdot_out_link, None).is_none(),
        "(a) missing/../link_out/repo resolving through outside symlink must NOT match"
    );

    // (b) Network destinations are not checked.
    assert!(
        own_repository_exclude_rule(&real_src, &dest_net, None).is_none(),
        "(b) network destination must not match own_repository_exclude_rule"
    );
    let others =
        find_other_repositories_in_source(&real_src, None, &[dest_net, dest_out_link], None, None);
    assert!(
        others.is_empty(),
        "(b) network and outside-symlink destinations must not appear in other-repo matches: {others:?}"
    );
}

/// AC-M6-46-4 (a): relative inputs (`.`, `missing/..`) and `missing/../symlink/../repo` resolve
/// symlinks and `..` boundaries accurately.
#[test]
fn ac_m6_46_4_relative_and_nested_dotdot_boundaries() {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();
    let real_src = root.join("real_src");
    let real_sub = real_src.join("sub");
    let outside = root.join("outside_repo");
    let outside_deep_nested = outside.join("deep/nested");
    let outside_deep_repo = outside.join("deep/repo");
    fs::create_dir_all(&real_sub).expect("mkdir real_sub");
    fs::create_dir_all(real_src.join("repo")).expect("mkdir real_src/repo");
    fs::create_dir_all(&outside_deep_nested).expect("mkdir deep nested");
    fs::create_dir_all(&outside_deep_repo).expect("mkdir deep repo");

    let link_deep_out = real_src.join("link_deep_out");
    symlink(&outside_deep_nested, &link_deep_out).expect("symlink deep out");
    let link_into_src = outside.join("link_into_src");
    symlink(&real_sub, &link_into_src).expect("symlink into src");

    let dest_into_src = Destination::new(
        "IntoSrc",
        DestinationKind::Local {
            path: outside.join("missing/../link_into_src/../repo"),
        },
    )
    .unwrap();
    let dest_deep_out = Destination::new(
        "DeepOut",
        DestinationKind::Local {
            path: real_src.join("missing/../link_deep_out/../repo"),
        },
    )
    .unwrap();
    assert!(
        own_repository_exclude_rule(&real_src, &dest_into_src, None).is_some(),
        "(a) missing/../link_into_src/../repo must resolve link_into_src and match inside real_src"
    );
    assert!(
        own_repository_exclude_rule(&real_src, &dest_deep_out, None).is_none(),
        "(a) missing/../link_deep_out/../repo must resolve link_deep_out outside real_src"
    );

    let dest_outside =
        Destination::new("Outside", DestinationKind::Local { path: outside }).unwrap();
    assert!(
        own_repository_exclude_rule(std::path::Path::new("."), &dest_outside, None).is_none(),
        "(a) relative `.` must not match an unrelated outside repository"
    );
    assert!(
        own_repository_exclude_rule(std::path::Path::new("missing/.."), &dest_outside, None)
            .is_none(),
        "(a) relative `missing/..` must not match an unrelated outside repository"
    );

    // Positive relative-path matches must produce anchored rules (`$HOME/...` or `/...`).
    let cwd = std::env::current_dir()
        .expect("cwd")
        .canonicalize()
        .expect("canon cwd");
    let cwd_repo = cwd.join("__nonexistent_repo__");
    let dest_cwd_repo =
        Destination::new("CwdRepo", DestinationKind::Local { path: cwd_repo }).unwrap();
    assert_eq!(
        own_repository_exclude_rule(std::path::Path::new("."), &dest_cwd_repo, Some(&cwd))
            .as_deref(),
        Some("$HOME/__nonexistent_repo__"),
        "(a) relative `.` must produce anchored $HOME/... rule"
    );
    assert_eq!(
        own_repository_exclude_rule(
            std::path::Path::new("missing/.."),
            &dest_cwd_repo,
            Some(&cwd)
        )
        .as_deref(),
        Some("$HOME/__nonexistent_repo__"),
        "(a) relative `missing/..` must produce anchored $HOME/... rule"
    );
    let mut rules_with_home_rule = ExcludeRules::default();
    rules_with_home_rule
        .folders
        .push("$HOME/__nonexistent_repo__".to_string());
    assert!(
        find_other_repositories_in_source(
            std::path::Path::new("."),
            None,
            std::slice::from_ref(&dest_cwd_repo),
            Some(&rules_with_home_rule),
            Some(&cwd),
        )
        .is_empty(),
        "(a) relative `.` must match existing $HOME/... exclude rule"
    );

    let cwd_parent = cwd.parent().expect("cwd parent");
    let sibling_src = cwd_parent.join("__nonexistent_src__");
    let sibling_repo = sibling_src.join("repo");
    let dest_sibling_repo = Destination::new(
        "SiblingRepo",
        DestinationKind::Local {
            path: sibling_repo.clone(),
        },
    )
    .unwrap();
    assert_eq!(
        own_repository_exclude_rule(std::path::Path::new(".."), &dest_cwd_repo, None).as_deref(),
        Some(cwd.join("__nonexistent_repo__").to_string_lossy().as_ref()),
        "(a) relative `..` must produce anchored /... rule"
    );
    assert_eq!(
        own_repository_exclude_rule(
            std::path::Path::new("../__nonexistent_src__"),
            &dest_sibling_repo,
            None,
        )
        .as_deref(),
        Some(sibling_repo.to_string_lossy().as_ref()),
        "(a) relative `../__nonexistent_src__` must produce anchored /... rule"
    );
}
