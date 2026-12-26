// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::format_dry_run_transparent_command;
use crate::model::{Destination, DestinationKind};
use crate::restic::ResticCommandSpec;
use std::path::PathBuf;
use std::process::Command;

/// Issue #548 / AC-M6-40-9 (b): `BackupDryRunResult::transparent_command` shell-quotes the
/// restic binary and every argument (including paths with spaces and quotes) and redacts
/// credentials, so Show Command never splits inside a path and `sh`/`bash`/`shlex` round-trip
/// back to the exact original argv.
#[test]
fn issue_548_dry_run_transparent_command_quotes_paths_with_spaces_and_redacts_url_passwords() {
    let dest = Destination::new(
        "Generic Repo",
        DestinationKind::Generic {
            url: "rclone::webdav,url=https://alice:TopSecret99@nas.example.test/my repo"
                .to_string(),
            env: vec![],
        },
    )
    .expect("generic destination");

    let binary = PathBuf::from("/opt/my restic/bin/restic");
    let subcommand_args = vec![
        "backup".to_string(),
        "--exclude-file".to_string(),
        "/home/alice bob/.local/state/kestic/excludes/0123.txt".to_string(),
        "--dry-run".to_string(),
        "-vv".to_string(),
        "--".to_string(),
        "/home/alice bob/My Very Long Document's Folder".to_string(),
    ];
    let mut spec = ResticCommandSpec::for_destination(&binary, "kestic", &dest, subcommand_args);
    spec.low_priority = false;
    spec.json_output = true;

    let cmd = format_dry_run_transparent_command(&spec);
    assert!(
        !cmd.contains("TopSecret99"),
        "dry-run transparent command must redact URL passwords: {cmd}"
    );
    assert!(
        !cmd.contains('\n'),
        "dry-run transparent command must stay on one line: {cmd}"
    );

    let expected_pw = format!("RESTIC_PASSWORD_COMMAND=kestic secret get {}", dest.id);
    let mut expected = vec![expected_pw, binary.to_string_lossy().into_owned()];
    expected.extend(super::for_display(spec).restic_argv());

    assert_eq!(
        shlex::split(&cmd).expect("shlex::split"),
        expected,
        "shlex::split must reconstruct exact dry-run argv: {cmd}"
    );
    for shell in ["sh", "bash"] {
        let script = format!("set -- {cmd}; printf '%s\\0' \"$@\"");
        let out = Command::new(shell)
            .args(["-c", &script])
            .output()
            .expect("spawn shell");
        assert!(
            out.status.success(),
            "{shell} failed on dry-run transparent command `{cmd}`: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let bytes = out.stdout.strip_suffix(b"\0").unwrap_or(&out.stdout);
        let parsed: Vec<String> = bytes
            .split(|&b| b == 0)
            .map(|s| String::from_utf8(s.to_vec()).expect("utf8"))
            .collect();
        assert_eq!(
            parsed, expected,
            "{shell} must reconstruct exact dry-run argv: {cmd}"
        );
    }
}

/// AC-M6-47c-1 (a)(b)(c): derives mount state from dry-run files/dirs, `--one-file-system`,
/// and marker files (`CACHEDIR.TAG` / `--exclude-if-present`).
#[test]
fn ac_m6_47c_1_derives_mount_states_from_dry_run_and_markers() {
    use super::derive_mount_states;
    use crate::model::ExcludeRules;
    use crate::mount::{SourceMount, SourceMountState};

    let mounts = vec![
        SourceMount {
            mount_point: "/src/backed".to_string(),
            will_be_backed_up: true,
            state: SourceMountState::BackedUp,
        },
        SourceMount {
            mount_point: "/src/empty_ok".to_string(),
            will_be_backed_up: true,
            state: SourceMountState::BackedUp,
        },
        SourceMount {
            mount_point: "/src/other_fs".to_string(),
            will_be_backed_up: false,
            state: SourceMountState::OnlyThisFileSystem,
        },
        SourceMount {
            mount_point: "/src/excluded".to_string(),
            will_be_backed_up: true,
            state: SourceMountState::BackedUp,
        },
        SourceMount {
            mount_point: "/src/cachedir".to_string(),
            will_be_backed_up: true,
            state: SourceMountState::BackedUp,
        },
        SourceMount {
            mount_point: "/src/nobackup".to_string(),
            will_be_backed_up: true,
            state: SourceMountState::BackedUp,
        },
    ];
    let files = vec![
        "/src/backed/file.txt".to_string(),
        "/src/excluded_sibling/file.txt".to_string(),
        "/src/cachedir/CACHEDIR.TAG".to_string(),
        "/src/nobackup/.nobackup".to_string(),
    ];
    let included_dirs = vec![
        "/src/empty_ok".to_string(),
        "/src/cachedir".to_string(),
        "/src/nobackup".to_string(),
    ];
    let excludes = ExcludeRules {
        exclude_caches: true,
        exclude_if_present: vec![".nobackup".to_string()],
        ..Default::default()
    };

    let derived = derive_mount_states(&mounts, &files, &included_dirs, &excludes);
    assert_eq!(derived.len(), 6);

    assert_eq!(
        derived[0].state,
        SourceMountState::BackedUp,
        "(a) file below mount"
    );
    assert!(derived[0].will_be_backed_up, "(a) will_be_backed_up true");

    assert_eq!(
        derived[1].state,
        SourceMountState::BackedUp,
        "(a) empty mount dir listed"
    );
    assert!(
        derived[1].will_be_backed_up,
        "(a) will_be_backed_up true for empty dir"
    );

    assert_eq!(
        derived[2].state,
        SourceMountState::OnlyThisFileSystem,
        "(b) other filesystem takes precedence over excluded"
    );
    assert!(!derived[2].will_be_backed_up, "(b) will_be_backed_up false");

    assert_eq!(
        derived[3].state,
        SourceMountState::Excluded,
        "(c) no entries and option off -> excluded (sibling prefix must not match)"
    );
    assert!(!derived[3].will_be_backed_up, "(c) will_be_backed_up false");

    assert_eq!(
        derived[4].state,
        SourceMountState::Excluded,
        "(c) CACHEDIR.TAG excludes mount even though marker itself is listed"
    );
    assert!(
        !derived[4].will_be_backed_up,
        "(c) will_be_backed_up false for CACHEDIR.TAG"
    );

    assert_eq!(
        derived[5].state,
        SourceMountState::Excluded,
        "(c) --exclude-if-present marker excludes mount even though marker itself is listed"
    );
    assert!(
        !derived[5].will_be_backed_up,
        "(c) will_be_backed_up false for .nobackup"
    );
}

/// AC-M6-47c-1 (a)(c): disk-based marker edge cases (`:header`, untrimmed whitespace,
/// dangling symlink, symlinked `CACHEDIR.TAG`).
#[test]
fn ac_m6_47c_1_disk_marker_and_symlink_edge_cases() {
    use super::derive_mount_states;
    use crate::model::ExcludeRules;
    use crate::mount::{SourceMount, SourceMountState};
    use std::os::unix::fs::symlink;

    let tmp = tempfile::TempDir::new().expect("tempdir");
    let m_header_ok = tmp.path().join("header_ok");
    let m_header_miss = tmp.path().join("header_miss");
    let m_dangling = tmp.path().join("dangling");
    let m_sym_cache = tmp.path().join("sym_cache");
    let valid_tag_target = tmp.path().join("real_cachedir_tag");
    std::fs::create_dir_all(&m_header_ok).expect("header_ok");
    std::fs::create_dir_all(&m_header_miss).expect("header_miss");
    std::fs::create_dir_all(&m_dangling).expect("dangling");
    std::fs::create_dir_all(&m_sym_cache).expect("sym_cache");
    std::fs::write(
        &valid_tag_target,
        "Signature: 8a477f597d28d172789f06886806bc55\n",
    )
    .expect("write valid_tag_target");
    std::fs::write(m_header_ok.join(".skip"), "SKIP_ME\n").expect("write header_ok");
    std::fs::write(m_header_miss.join(".skip"), "OTHER\n").expect("write header_miss");
    symlink("/nonexistent-target", m_dangling.join(".dangling")).expect("dangling symlink");
    symlink(&valid_tag_target, m_sym_cache.join("CACHEDIR.TAG")).expect("symlinked CACHEDIR.TAG");

    let disk_mounts = vec![
        SourceMount {
            mount_point: m_header_ok.to_string_lossy().into_owned(),
            will_be_backed_up: true,
            state: SourceMountState::BackedUp,
        },
        SourceMount {
            mount_point: m_header_miss.to_string_lossy().into_owned(),
            will_be_backed_up: true,
            state: SourceMountState::BackedUp,
        },
        SourceMount {
            mount_point: m_dangling.to_string_lossy().into_owned(),
            will_be_backed_up: true,
            state: SourceMountState::BackedUp,
        },
        SourceMount {
            mount_point: m_sym_cache.to_string_lossy().into_owned(),
            will_be_backed_up: true,
            state: SourceMountState::BackedUp,
        },
    ];
    let disk_files = vec![
        m_header_ok.join(".skip").to_string_lossy().into_owned(),
        m_header_miss.join(".skip").to_string_lossy().into_owned(),
        m_header_miss
            .join("keep.txt")
            .to_string_lossy()
            .into_owned(),
    ];
    let disk_dirs = vec![
        m_dangling.to_string_lossy().into_owned(),
        m_sym_cache.to_string_lossy().into_owned(),
    ];
    let disk_excludes = ExcludeRules {
        exclude_caches: true,
        exclude_if_present: vec![" .skip:SKIP_ME ".to_string(), ".dangling".to_string()],
        ..Default::default()
    };
    let disk_derived = derive_mount_states(&disk_mounts, &disk_files, &disk_dirs, &disk_excludes);
    assert_eq!(
        disk_derived[0].state,
        SourceMountState::Excluded,
        "(c) untrimmed marker with matching :header excludes mount"
    );
    assert_eq!(
        disk_derived[1].state,
        SourceMountState::BackedUp,
        "(a) marker with non-matching :header does not exclude mount"
    );
    assert_eq!(
        disk_derived[2].state,
        SourceMountState::Excluded,
        "(c) dangling symlink marker excludes mount"
    );
    assert_eq!(
        disk_derived[3].state,
        SourceMountState::Excluded,
        "(c) symlinked CACHEDIR.TAG excludes mount"
    );
}
