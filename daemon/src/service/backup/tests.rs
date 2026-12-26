// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{RunDetailSnapshot, build_transparent_commands, format_exclude_rule_for_item};
use kestic_core::clock::{Clock, FakeClock};
use kestic_core::destination::sftp::{KnownHostsPaths, restic_options_for};
use kestic_core::model::{Backup, CommandRecord, DestinationId, ResticProvider, Run, Source};
use std::path::PathBuf;
use std::process::Command;
use time::macros::datetime;

fn parse_argv_with_shell(shell: &str, cmd: &str) -> Vec<String> {
    let script = format!("set -- {cmd}; printf '%s\\0' \"$@\"");
    let out = Command::new(shell)
        .args(["-c", &script])
        .output()
        .expect("spawn shell");
    assert!(
        out.status.success(),
        "{shell} failed to parse command `{cmd}`: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bytes = out.stdout.strip_suffix(b"\0").unwrap_or(&out.stdout);
    if bytes.is_empty() {
        return Vec::new();
    }
    bytes
        .split(|&b| b == 0)
        .map(|s| String::from_utf8(s.to_vec()).expect("utf8 arg"))
        .collect()
}

/// Issue #379: «exclude this item» for a file with `[ ] $` in its name writes an expert rule
/// that matches exactly that file: (a) it is an expert rule, (b) the name is masked.
#[test]
fn issue_379_file_rule_takes_the_name_literally() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let file = dir.path().join("Beleg [1] $X.txt");
    std::fs::write(&file, b"x").expect("write file");
    let preview = format_exclude_rule_for_item(&file.to_string_lossy()).expect("format the rule");
    assert!(preview.is_expert_rule, "(a) expert rule");
    assert!(!preview.is_dir, "(a) not a folder rule");
    assert_eq!(
        preview.rule,
        format!("{}/Beleg \\[1\\] [$]X.txt", dir.path().display()),
        "(b) masked name"
    );
}

/// Issue #548 (#548-2 (a)): when a run's destination was deleted (`destination: None`), the
/// History fallback quotes `executable` and every `arg` so `sh` and `bash` reconstruct the
/// exact original argv (including spaces, shell metacharacters, SFTP `-o sftp.args=...`, and
/// an empty `args` list without trailing whitespace).
#[test]
fn issue_548_history_fallback_quotes_executable_and_args_round_trip() {
    let clock = FakeClock::new(datetime!(2026-12-09 12:00:00 UTC));
    let dest_id = DestinationId::generate().expect("dest id");
    let backup =
        Backup::new("Home", Source::folder("/home/alice bob/My Docs"), dest_id).expect("backup");
    let mut run = Run::new_backup(&clock, &backup).expect("run");

    let kh_paths = KnownHostsPaths {
        kestic: PathBuf::from("/home/alice bob/.local/share/kestic/known_hosts"),
        user: PathBuf::from("/home/alice bob/.ssh/known_hosts"),
        system: PathBuf::from("/etc/ssh/ssh_known_hosts"),
        ssh_config: None,
    };
    let sftp_opts = restic_options_for(&kh_paths).expect("sftp options");

    let executable = "/opt/my restic/bin/restic".to_string();
    let mut args = vec![
        "-r".to_string(),
        "sftp://alice@nas.local:22//srv/my repo".to_string(),
    ];
    args.extend(sftp_opts);
    args.extend([
        "--json".to_string(),
        "backup".to_string(),
        "--tag".to_string(),
        "a'b \"c\" $HOME".to_string(),
        "/home/alice bob/My Docs".to_string(),
    ]);
    run.push_command(CommandRecord {
        executable: executable.clone(),
        args: args.clone(),
        env_keys: vec!["RESTIC_PASSWORD_COMMAND".to_string()],
        started_at: clock.now_utc(),
        duration_ms: 150,
        exit_code: 0,
    });
    run.push_command(CommandRecord {
        executable: "/opt/my restic/bin/restic".to_string(),
        args: Vec::new(),
        env_keys: Vec::new(),
        started_at: clock.now_utc(),
        duration_ms: 10,
        exit_code: 0,
    });

    let snap = RunDetailSnapshot {
        run,
        backup_name: Some("Home".to_string()),
        destination_name: "Deleted SFTP".to_string(),
        backup: None,
        destination: None,
        provider: ResticProvider::System,
        kestic_binary: PathBuf::from("kestic"),
        program_search_path: None,
        state_dir: PathBuf::from("/tmp/kestic-state"),
    };

    let cmds = build_transparent_commands(&snap);
    assert_eq!(cmds.len(), 2, "(a) one formatted command per CommandRecord");
    for cmd in &cmds {
        assert!(
            !cmd.contains('\n'),
            "(a) fallback command must not contain unescaped newlines: {cmd:?}"
        );
    }
    assert_eq!(
        cmds[1], "'/opt/my restic/bin/restic'",
        "(a) empty args must not leave trailing whitespace"
    );

    let mut expected_argv = Vec::with_capacity(1 + args.len());
    expected_argv.push(executable);
    expected_argv.extend(args);
    for shell in ["sh", "bash"] {
        assert_eq!(
            parse_argv_with_shell(shell, &cmds[0]),
            expected_argv,
            "(a) {shell} must parse deleted-destination fallback back to exact argv: {}",
            cmds[0]
        );
        assert_eq!(
            parse_argv_with_shell(shell, &cmds[1]),
            vec!["/opt/my restic/bin/restic".to_string()],
            "(a) {shell} must parse zero-arg command back to exact executable"
        );
    }
}

#[test]
fn issue_735_get_run_detail_exposes_restore_error_actions() {
    use super::get_run_detail_unlocked;
    use crate::service::DaemonCore;
    use crate::service::state::DaemonRunConfig;
    use kestic_core::clock::FakeClock;
    use kestic_core::model::{Destination, DestinationKind, RestoreStats};
    use kestic_core::restic::RecoveryAction;
    use kestic_core::secrets::InMemorySecretStore;
    use kestic_i18n::codes::{ErrorKind, RestoreOverwrite};
    use std::sync::{Arc, Mutex};
    use time::macros::datetime;

    let clock = FakeClock::new(datetime!(2026-12-21 10:00:00 UTC));
    let dest = Destination::new(
        "NAS",
        DestinationKind::Local {
            path: PathBuf::from("/srv/nas"),
        },
    )
    .expect("dest");

    let mut locked_run = Run::new_restore(&clock, dest.id.clone(), None).expect("restore");
    locked_run
        .set_restore_stats(RestoreStats {
            files_new: 0,
            files_overwritten: 0,
            files_kept: 0,
            bytes_restored: 0,
            target_dir: "/tmp/restore".to_string(),
            overwrite: RestoreOverwrite::Never,
            selection_count: 0,
            error_kind: Some(ErrorKind::Locked),
        })
        .expect("stats");
    locked_run
        .finish_error(&clock, Some(11), Some(ErrorKind::Locked))
        .expect("finish_error");

    let mut pw_run = Run::new_restore(&clock, dest.id.clone(), None).expect("restore");
    pw_run
        .set_restore_stats(RestoreStats {
            files_new: 0,
            files_overwritten: 0,
            files_kept: 0,
            bytes_restored: 0,
            target_dir: "/tmp/restore".to_string(),
            overwrite: RestoreOverwrite::Never,
            selection_count: 0,
            error_kind: Some(ErrorKind::WrongPassword),
        })
        .expect("stats");
    pw_run
        .finish_error(&clock, Some(12), Some(ErrorKind::WrongPassword))
        .expect("finish_error");

    let mut run_level_only = Run::new_restore(&clock, dest.id.clone(), None).expect("restore");
    run_level_only
        .set_restore_stats(RestoreStats {
            files_new: 0,
            files_overwritten: 0,
            files_kept: 0,
            bytes_restored: 0,
            target_dir: "/tmp/restore".to_string(),
            overwrite: RestoreOverwrite::Never,
            selection_count: 0,
            error_kind: None,
        })
        .expect("stats");
    run_level_only
        .finish_error(&clock, Some(11), Some(ErrorKind::Locked))
        .expect("finish_error");
    let run_level_id = run_level_only.id().as_str().to_string();

    let locked_id = locked_run.id().as_str().to_string();
    let pw_id = pw_run.id().as_str().to_string();

    let dir = tempfile::tempdir().expect("tempdir");
    let cfg = DaemonRunConfig {
        bus_name: kestic_test_support::bus::test_bus_name("Test.", "Issue735Restore"),
        config_path: Some(dir.path().join("config.toml")),
        state_dir: Some(dir.path().join("state")),
        clock: Arc::new(clock),
        secret_store: Some(Arc::new(InMemorySecretStore::new())),
        enable_system_monitors: false,
        enable_scheduler: false,
        enable_binary_watch: false,
        program_search_path: Some(std::ffi::OsString::new()),
        ..DaemonRunConfig::default()
    };
    let mut core = DaemonCore::new(&cfg).expect("DaemonCore::new");
    core.config.destinations.push(dest);
    core.history
        .upsert_run(&locked_run, &[])
        .expect("upsert locked_run");
    core.history
        .upsert_run(&pw_run, &[])
        .expect("upsert pw_run");
    core.history
        .upsert_run(&run_level_only, &[])
        .expect("upsert run_level_only");
    let shared = Arc::new(Mutex::new(core));

    let locked_detail =
        get_run_detail_unlocked(&shared, &locked_id).expect("locked restore detail");
    assert_eq!(locked_detail.error_kind, Some(ErrorKind::Locked));
    assert_eq!(
        locked_detail.error_action,
        Some(RecoveryAction::UnlockRepository)
    );

    let pw_detail = get_run_detail_unlocked(&shared, &pw_id).expect("pw restore detail");
    assert_eq!(pw_detail.error_kind, Some(ErrorKind::WrongPassword));
    assert_eq!(
        pw_detail.error_action,
        Some(RecoveryAction::UpdateStoredPassword)
    );

    let run_level_detail =
        get_run_detail_unlocked(&shared, &run_level_id).expect("run-level restore detail");
    assert_eq!(run_level_detail.error_kind, Some(ErrorKind::Locked));
    assert_eq!(
        run_level_detail.error_action,
        Some(RecoveryAction::UnlockRepository)
    );
    assert_eq!(
        super::restore_error_action(ErrorKind::IncompleteSnapshot, Some(3)),
        None
    );
}
