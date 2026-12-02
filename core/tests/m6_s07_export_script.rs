// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S07: the configuration of a backup as a shell script that runs without Kestic.

mod common;

use common::ResticRig;
use kestic_core::export_script::{
    ExportWriteError, export_script, suggested_file_name, write_export_script,
};
use kestic_core::generic::EnvVar;
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, ExcludeRules, KeepCount,
    RetentionPolicy, Source,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tempfile::TempDir;
use time::macros::datetime;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/m6/export_script_b1.sh"
);

fn keep(n: u32) -> Option<KeepCount> {
    Some(KeepCount::from(n))
}

/// `b1`: «Documents» from `/home/user` to the folder destination «Disk», with folder, expert
/// and cache exclude rules and a retention with count and duration rules.
fn b1(destination: &Destination) -> Backup {
    let mut backup = Backup::with_id(
        BackupId::parse("backupbb").expect("id"),
        "Documents",
        Source::folder("/home/user"),
        destination.id.clone(),
    )
    .expect("backup");
    backup.excludes = ExcludeRules {
        folders: vec!["$HOME/.cache".to_string()],
        lines: vec!["*.tmp".to_string(), "!keep.tmp".to_string()],
        exclude_caches: true,
        ..ExcludeRules::default()
    };
    backup.retention = RetentionPolicy {
        keep_last: keep(3),
        keep_daily: keep(7),
        keep_monthly: keep(12),
        keep_within: Some("1y".to_string()),
        ..RetentionPolicy::empty()
    };
    backup
}

fn destination(name: &str, kind: DestinationKind) -> Destination {
    Destination::with_id(DestinationId::parse("destdisk").expect("id"), name, kind)
        .expect("destination")
}

fn disk() -> Destination {
    destination(
        "Disk",
        DestinationKind::Local {
            path: PathBuf::from("/media/disk/repo"),
        },
    )
}

/// One destination of every kind, each with the credentials restic reads from the environment.
fn destinations_of_every_kind() -> Vec<Destination> {
    vec![
        disk(),
        destination(
            "NAS",
            DestinationKind::Rest {
                url: "https://nas.example.org:8000/repo".to_string(),
                username: Some("anna".to_string()),
            },
        ),
        destination(
            "Server",
            DestinationKind::Sftp {
                host: "backup.example.org".to_string(),
                port: 2222,
                user: "anna".to_string(),
                path: "repos/notebook".to_string(),
            },
        ),
        destination(
            "Bucket",
            DestinationKind::S3 {
                endpoint: "https://s3.example.org".to_string(),
                bucket: "kestic".to_string(),
                path: Some("notebook".to_string()),
                region: Some("eu-central-1".to_string()),
            },
        ),
        destination(
            "B2",
            DestinationKind::Generic {
                url: "b2:bucket:notebook".to_string(),
                env: vec![
                    EnvVar {
                        name: "B2_ACCOUNT_ID".to_string(),
                        secret: false,
                        value: Some("0012ab".to_string()),
                    },
                    EnvVar {
                        name: "B2_ACCOUNT_KEY".to_string(),
                        secret: true,
                        value: None,
                    },
                ],
            },
        ),
    ]
}

fn script_for(destination: &Destination) -> String {
    export_script(&b1(destination), destination, Some(Path::new("/home/user"))).expect("script")
}

/// The variable names `script` reads with `read -rs`.
fn read_secretly(script: &str) -> Vec<String> {
    script
        .lines()
        .filter(|line| line.trim_start().starts_with("IFS= read -rsp "))
        .filter_map(|line| line.trim_end().strip_suffix(" || true"))
        .filter_map(|line| line.rsplit(' ').next())
        .map(str::to_string)
        .collect()
}

/// AC-M6-07-1: the script of `b1` (a) holds the exclude rules inline in a heredoc, (b) the
/// repository address, and (c) `backup` and `forget` with `kestic:b1`, `--group-by tags` and
/// every set `--keep-*` rule. The whole script is compared with the snapshot in the fixture.
#[test]
fn ac_m6_07_1_script_inlines_rules_repo_and_retention() {
    let script = script_for(&disk());
    let expected = fs::read_to_string(FIXTURE).expect("fixture");
    assert_eq!(script, expected, "the script differs from the snapshot");

    let heredoc = script
        .split_once("<<'KESTIC_EXCLUDES'\n")
        .and_then(|(_, rest)| rest.split_once("\nKESTIC_EXCLUDES\n"))
        .map(|(body, _)| body);
    assert_eq!(
        heredoc,
        Some("$HOME/.cache\n*.tmp\n!keep.tmp"),
        "(a) the rules are inline in a quoted heredoc"
    );
    assert!(
        script.contains("export RESTIC_REPOSITORY=/media/disk/repo\n"),
        "(b) repository address"
    );
    let backup_line = script
        .lines()
        .find(|l| l.starts_with("restic backup "))
        .expect("(c) backup call");
    assert!(
        backup_line.contains("--tag kestic:backupbb --group-by tags"),
        "(c) backup with tag and grouping: {backup_line}"
    );
    let forget_line = script
        .lines()
        .find(|l| l.starts_with("restic forget "))
        .expect("(c) forget call");
    assert_eq!(
        forget_line,
        "restic forget --tag kestic:backupbb --group-by tags --keep-last 3 --keep-daily 7 \
         --keep-monthly 12 --keep-within 1y",
        "(c) forget with tag, grouping and the whole retention"
    );
}

/// AC-M6-07-2: (a) no secret and no `kestic secret get` in the script, also for a repository
/// whose password is in the password store; (b) the password and every backend credential are
/// read with `read -rs`.
#[test]
fn ac_m6_07_2_script_has_no_secrets_and_reads_them() {
    let (_label, restic_bin) = common::restic_test_binaries()
        .into_iter()
        .next()
        .expect("restic binary");
    let dir = TempDir::new().expect("tempdir");
    let rig = ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-02 12:00:00 UTC));
    let (stored, password) = rig.local_repo("Disk", &dir.path().join("repo"));
    let stored_script = script_for(&stored);
    assert!(
        !stored_script.contains(&password),
        "(a) the stored password is in the script"
    );

    let expected_secrets: [&[&str]; 5] = [
        &["RESTIC_PASSWORD"],
        &["RESTIC_PASSWORD", "RESTIC_REST_PASSWORD"],
        &["RESTIC_PASSWORD"],
        &[
            "RESTIC_PASSWORD",
            "AWS_ACCESS_KEY_ID",
            "AWS_SECRET_ACCESS_KEY",
        ],
        &["RESTIC_PASSWORD", "B2_ACCOUNT_KEY"],
    ];
    for (dest, expected) in destinations_of_every_kind().iter().zip(expected_secrets) {
        let script = script_for(dest);
        assert!(
            !script.contains("kestic secret get") && !script.contains("RESTIC_PASSWORD_COMMAND"),
            "(a) {}: the script asks Kestic for a secret:\n{script}",
            dest.name
        );
        assert_eq!(
            read_secretly(&script),
            expected,
            "(b) {}: secrets read with read -rs:\n{script}",
            dest.name
        );
    }
}

/// Links the programs the script needs into `bin`, so `PATH=bin` holds no `kestic`.
fn path_without_kestic(bin: &Path, restic: &Path) {
    fs::create_dir_all(bin).expect("bin");
    for program in ["bash", "env", "mktemp", "cat", "rm"] {
        let found = which::which(program).unwrap_or_else(|e| panic!("{program}: {e}"));
        std::os::unix::fs::symlink(found, bin.join(program)).expect("link");
    }
    std::os::unix::fs::symlink(restic, bin.join("restic")).expect("link restic");
}

/// The paths in the latest snapshot tagged `tag`.
fn snapshot_paths(restic: &Path, repo: &Path, password: &str, cache: &Path, tag: &str) -> String {
    let out = Command::new(restic)
        .args(["-r", &repo.to_string_lossy(), "ls", "--tag", tag, "latest"])
        .env("RESTIC_PASSWORD", password)
        .env("RESTIC_CACHE_DIR", cache)
        .output()
        .expect("restic ls");
    assert!(
        out.status.success(),
        "restic ls: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// AC-M6-07-3: with a `PATH` without `kestic` and the password on standard input, the script
/// (a) makes a snapshot tagged `kestic:b1` in a temp repository, and (b) the exclude rules apply.
#[test]
fn ac_m6_07_3_script_backs_up_without_kestic() {
    for (label, restic_bin) in common::restic_test_binaries() {
        let dir = TempDir::new().expect("tempdir");
        let rig = ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-02 12:00:00 UTC));
        let repo = dir.path().join("repo");
        let (dest, password) = rig.local_repo("Disk", &repo);
        let source = dir.path().join("source");
        fs::create_dir_all(&source).expect("source");
        fs::write(source.join("letter.txt"), "kept").expect("kept file");
        fs::write(source.join("draft.tmp"), "excluded").expect("excluded file");
        let mut backup = b1(&dest);
        backup.source = Source::folder(&source);
        let script = export_script(&backup, &dest, Some(dir.path())).expect("script");
        let script_path = dir.path().join("backup.sh");
        write_export_script(&script_path, &script, false).expect("write");
        let bin = dir.path().join("bin");
        path_without_kestic(&bin, &restic_bin);
        assert!(
            !bin.join("kestic").exists(),
            "{label}: PATH holds no kestic"
        );

        let mut child = Command::new(&script_path)
            .env_clear()
            .env("PATH", &bin)
            .env("HOME", dir.path())
            .env("XDG_CACHE_HOME", dir.path().join("cache"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run script");
        {
            use std::io::Write;
            let mut stdin = child.stdin.take().expect("stdin");
            writeln!(stdin, "{password}").expect("password");
        }
        let out = child.wait_with_output().expect("script ends");
        assert!(
            out.status.success(),
            "{label}: script failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let paths = snapshot_paths(
            &restic_bin,
            &repo,
            &password,
            &dir.path().join("cache"),
            &backup.tag(),
        );
        assert!(
            paths.contains("letter.txt"),
            "(a) {label}: no snapshot with {} holding the source: {paths}",
            backup.tag()
        );
        assert!(
            !paths.contains("draft.tmp"),
            "(b) {label}: the excluded file is in the snapshot: {paths}"
        );
    }
}

/// AC-M6-07-4: (a) `bash -n` accepts the script of every destination kind.
#[test]
fn ac_m6_07_4_script_passes_bash_n() {
    let dir = TempDir::new().expect("tempdir");
    for dest in destinations_of_every_kind() {
        let path = dir.path().join(format!("{}.sh", dest.name));
        fs::write(&path, script_for(&dest)).expect("write");
        let status = Command::new("bash")
            .arg("-n")
            .arg(&path)
            .status()
            .expect("bash -n");
        assert_eq!(status.code(), Some(0), "(a) {}: bash -n", dest.name);
    }
}

/// AC-M6-07-5 (b), the part in `core`: the save dialog proposes a file name from the backup name.
#[test]
fn ac_m6_07_5_file_name_from_backup_name() {
    assert_eq!(
        suggested_file_name("Persönlicher Ordner"),
        "Persönlicher-Ordner.sh",
        "(b) name with a space"
    );
    assert_eq!(
        suggested_file_name("Fotos/2026"),
        "Fotos-2026.sh",
        "(b) a slash would be a folder"
    );
    assert_eq!(
        suggested_file_name("  "),
        "kestic-backup.sh",
        "(b) a blank name"
    );
}

/// AC-M6-07-6: the written file (a) has mode 0700 and (b) starts with `#!/usr/bin/env bash`;
/// (c) an existing file is replaced only when overwriting is allowed, else it stays unchanged.
#[test]
fn ac_m6_07_6_written_file_mode_shebang_and_overwrite() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("Documents.sh");
    let script = script_for(&disk());
    write_export_script(&path, &script, false).expect("write");
    let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o7777;
    assert_eq!(mode, 0o700, "(a) mode {mode:o}");
    assert!(
        fs::read_to_string(&path)
            .expect("read")
            .starts_with("#!/usr/bin/env bash\n"),
        "(b) shebang"
    );

    let existing = dir.path().join("existing.sh");
    fs::write(&existing, "old").expect("existing");
    fs::set_permissions(&existing, fs::Permissions::from_mode(0o644)).expect("chmod");
    let refused = write_export_script(&existing, &script, false);
    assert!(
        matches!(refused, Err(ExportWriteError::Exists(_))),
        "(c) writing over an existing file without consent: {refused:?}"
    );
    assert_eq!(
        fs::read_to_string(&existing).expect("read"),
        "old",
        "(c) the refused write changed the file"
    );
    write_export_script(&existing, &script, true).expect("overwrite");
    assert_eq!(
        fs::read_to_string(&existing).expect("read"),
        script,
        "(c) overwrite after consent"
    );
    let mode = fs::metadata(&existing)
        .expect("metadata")
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(mode, 0o700, "(a) mode after overwriting {mode:o}");
}
