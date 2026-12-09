// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{
    DEFAULT_JOURNAL_DAYS, DiagnosticBuildStamp, DiagnosticConfigSource, DiagnosticFileError,
    DiagnosticReportInput, DiagnosticResticInfo, JournalOutput, JournalReader, MAX_DIAGNOSTIC_RUNS,
    SystemJournalReader, build_diagnostic_report, redact_diagnostic_text,
    resolve_diagnostic_save_path, sanitize_untrusted_label, suggested_filename,
    write_diagnostic_file, write_diagnostic_file_with,
};
use crate::clock::{Clock, FakeClock};
use crate::config::AppConfig;
use crate::destination::generic::EnvVar;
use crate::destination::local::NotALocalPath;
use crate::keys::recovery_kit::new_kit_passphrase;
use crate::model::{
    Backup, CommandRecord, Destination, DestinationKind, Run, RunKind, RunStatus, Source,
};
use crate::restic::quote_shell;
use kestic_test_support::password::{
    assert_no_markerless_secret, assert_no_secret, s3_key, strong_password,
};
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;
use std::time::Instant;
use time::Duration;
use time::macros::datetime;

fn base_restic_info() -> DiagnosticResticInfo {
    DiagnosticResticInfo {
        configured_provider: "automatic".to_string(),
        active_source: Some("system".to_string()),
        version: Some("0.18.1".to_string()),
        binary_path: Some("/usr/bin/restic".to_string()),
        system_version: Some("0.18.1".to_string()),
        app_managed_version: None,
        available: true,
        detail: None,
    }
}

/// AC-M7-425-1 (a), (b), (c), (d), (e), (f): report contains all required sections and Clock filename.
#[test]
fn ac_m7_425_1_report_includes_all_sections_and_clock_filename() {
    let clock = FakeClock::new(datetime!(2026-12-09 14:32:10 UTC));
    assert_eq!(
        suggested_filename(&clock),
        "kestic-diagnostics-2026-12-09.txt",
        "(f) suggested filename uses Clock UTC date"
    );

    let dest = Destination::new(
        "Local NAS",
        DestinationKind::Local {
            path: PathBuf::from("/srv/kestic-repo"),
        },
    )
    .expect("destination");
    let backup =
        Backup::new("Home", Source::folder("/home/alice"), dest.id.clone()).expect("backup");
    let mut cfg = AppConfig::default();
    cfg.destinations.push(dest);
    cfg.backups.push(backup.clone());

    let mut run = Run::new_backup(&clock, &backup).expect("run");
    run.commands.push(CommandRecord {
        executable: "/usr/bin/restic".to_string(),
        args: vec![
            "-r".to_string(),
            "/srv/kestic-repo".to_string(),
            "backup".to_string(),
        ],
        env_keys: vec!["RESTIC_PASSWORD_COMMAND".to_string()],
        started_at: clock.now_utc(),
        duration_ms: 420,
        exit_code: 12,
    });
    run.finish(&clock, RunStatus::Error, Some(12));

    let since = clock.now_utc() - Duration::days(DEFAULT_JOURNAL_DAYS);
    let report = build_diagnostic_report(
        &DiagnosticReportInput {
            generated_at: clock.now_utc(),
            gui_build: Some(DiagnosticBuildStamp {
                version: "0.7.1".to_string(),
                commit: "1111111".to_string(),
            }),
            daemon_build: DiagnosticBuildStamp {
                version: "0.7.0".to_string(),
                commit: "2222222".to_string(),
            },
            restic: base_restic_info(),
            secret_store_note: "unlocked".to_string(),
            journal_since: since,
            journal: Ok(JournalOutput {
                lines: vec![
                    "2026-12-09T10:00:00+00:00 host kestic[12]: started".to_string(),
                    "2026-12-09T10:05:00+0000 host kestic[12]: short-iso within window".to_string(),
                    "2026-12-01T10:00:00+00:00 host kestic[12]: too old".to_string(),
                    "2026-12-01T10:00:00+0000 host kestic[12]: too old short-iso".to_string(),
                ],
                truncated: false,
            }),
            runs: vec![run],
            config: DiagnosticConfigSource::Loaded(cfg),
        },
        &[],
    );

    assert!(
        report.contains("0.7.1 (1111111)") && report.contains("0.7.0 (2222222)"),
        "(a) distinct GUI & daemon versions & commits"
    );
    assert!(
        report.contains("0.18.1")
            && report.contains("/usr/bin/restic")
            && report.contains("automatic"),
        "(b) restic info"
    );
    assert!(
        report.contains("2026-12-09T10:00:00+00:00 host kestic[12]: started"),
        "(c) journal within window"
    );
    assert!(
        report.contains("short-iso within window"),
        "(c) colonless short-iso line within window kept"
    );
    assert!(
        !report.contains("too old"),
        "(c) journal lines older than 7 days filtered at Clock boundary"
    );
    assert!(
        report.contains("exit_code=12") && report.contains("status=error"),
        "(d) run exit code and status"
    );
    assert!(
        report.contains("Local NAS") && report.contains("config_version"),
        "(e) config TOML present"
    );
}

/// AC-M7-425-1 (c): SystemJournalReader builds expected query args and handles missing binary.
#[test]
fn ac_m7_425_1_journal_reader_queries_and_handles_missing_binary() {
    let dir = tempfile::tempdir().expect("tempdir");
    let args_log = dir.path().join("args.txt");
    let script = dir.path().join("fake-journalctl.sh");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nprintf '2026-12-09T12:00:00+00:00 h kestic[1]: line one\\n'\n",
            args_log.display()
        ),
    )
    .expect("write script");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");

    let reader = SystemJournalReader::with_program(&script);
    let since = datetime!(2026-12-02 12:00:00 UTC);
    let out = reader.read_lines(since, 250).expect("read fake journal");
    assert_eq!(
        out.lines,
        vec!["2026-12-09T12:00:00+00:00 h kestic[1]: line one"]
    );
    assert!(!out.truncated);

    let recorded = fs::read_to_string(&args_log).expect("read args");
    assert!(recorded.contains("--user"));
    assert!(recorded.contains("2026-12-02 12:00:00 UTC"));
    assert!(recorded.contains("_COMM=kestic"));
    assert!(recorded.contains("SYSLOG_IDENTIFIER=kestic"));
    assert!(
        recorded.contains("_SYSTEMD_USER_UNIT=app-net.daester.Kestic.daemon@autostart.service")
    );

    let missing = SystemJournalReader::with_program(dir.path().join("no-such-journalctl"));
    assert!(
        missing.read_lines(since, 100).is_err(),
        "missing binary returns Err"
    );
}

/// AC-M7-425-1 (c): SystemJournalReader handles timeout, non-UTF-8 bytes, truncation cap, and
/// non-zero exit status cleanly.
#[test]
fn ac_m7_425_1_journal_reader_timeout_size_cap_non_utf8_and_window_bounds() {
    let dir = tempfile::tempdir().expect("tempdir");
    let since = datetime!(2026-12-02 12:00:00 UTC);

    let non_utf8 = dir.path().join("non-utf8.sh");
    fs::write(
        &non_utf8,
        "#!/bin/sh\nprintf 'line1\\nok \\377\\376 end\\nline3\\n'\n",
    )
    .expect("write non-utf8");
    fs::set_permissions(&non_utf8, fs::Permissions::from_mode(0o755)).expect("chmod");
    let out = SystemJournalReader::with_program(&non_utf8)
        .read_lines(since, 2)
        .expect("lossy UTF-8");
    assert_eq!(out.lines.len(), 2, "capped to max_lines");
    assert!(out.truncated, "truncated flag set when capped");
    assert!(
        out.lines[0].contains('\u{FFFD}')
            && out.lines[0].contains("ok ")
            && out.lines[0].contains(" end"),
        "non-UTF-8 bytes in kept line decoded lossily"
    );
    assert_eq!(out.lines[1], "line3", "newest line retained");

    let failing = dir.path().join("fail.sh");
    fs::write(
        &failing,
        "#!/bin/sh\necho 'permission denied' >&2\nexit 1\n",
    )
    .expect("write fail");
    fs::set_permissions(&failing, fs::Permissions::from_mode(0o755)).expect("chmod");
    let err = SystemJournalReader::with_program(&failing)
        .read_lines(since, 10)
        .expect_err("non-zero exit returns Err");
    assert!(err.contains("permission denied"));

    // Hanging journalctl (or background child keeping stdout open) times out cleanly.
    let hanging = dir.path().join("hang.sh");
    fs::write(&hanging, "#!/bin/sh\nsleep 30 &\nexec sleep 30\n").expect("write hang");
    fs::set_permissions(&hanging, fs::Permissions::from_mode(0o755)).expect("chmod");
    let started = Instant::now();
    let timeout_err = SystemJournalReader::with_program(&hanging)
        .with_timeout(std::time::Duration::from_millis(200))
        .read_lines(since, 10)
        .expect_err("hanging journalctl must time out");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(3),
        "timeout should abort promptly, took {:?}",
        started.elapsed()
    );
    assert!(timeout_err.contains("journalctl failed"), "{timeout_err}");

    // Sanitize untrusted build stamps.
    assert_eq!(sanitize_untrusted_label("0.7.0\n## Fake"), "0.7.0 ## Fake");
}

/// AC-M7-425-1 & AC-M7-425-2: broken config.toml on disk and URL passwords / secret options in
/// RunHistory commands are redacted, and runs are capped to MAX_DIAGNOSTIC_RUNS.
#[test]
fn ac_m7_425_1_and_2_broken_config_and_run_history_url_redaction() {
    let clock = FakeClock::new(datetime!(2026-12-09 14:32:10 UTC));
    let url_secret = strong_password();
    let opt_secret = s3_key(18);
    let broken_pw = strong_password();

    let mut runs = Vec::new();
    for i in 0..=MAX_DIAGNOSTIC_RUNS + 5 {
        let mut r =
            Run::new_maintenance(&clock, crate::model::DestinationId::generate().expect("id"))
                .expect("run");
        r.kind = RunKind::Maintenance;
        if i == 0 {
            r.summary_message = Some(format!(
                "failed against https://alice:{url_secret}@nas/repo"
            ));
            r.commands.push(CommandRecord {
                executable: "/usr/bin/restic".to_string(),
                args: vec![
                    "-r".to_string(),
                    format!("rclone::sftp,pass={opt_secret}:/srv"),
                    "check".to_string(),
                ],
                env_keys: vec![],
                started_at: clock.now_utc(),
                duration_ms: 10,
                exit_code: 1,
            });
        }
        r.finish(&clock, RunStatus::Error, Some(1));
        runs.push(r);
    }

    let report = build_diagnostic_report(
        &DiagnosticReportInput {
            generated_at: clock.now_utc(),
            gui_build: None,
            daemon_build: DiagnosticBuildStamp {
                version: "0.7.0".to_string(),
                commit: "abcdef0".to_string(),
            },
            restic: base_restic_info(),
            secret_store_note: "unlocked".to_string(),
            journal_since: clock.now_utc() - Duration::days(7),
            journal: Ok(JournalOutput {
                lines: Vec::new(),
                truncated: false,
            }),
            runs,
            config: DiagnosticConfigSource::Unreadable {
                error: "TOML parse error".to_string(),
                raw_content: Some(format!(
                    "password = \"{broken_pw}\"\nurl = \"https://bob:{url_secret}@nas/x\"\n"
                )),
            },
        },
        &[],
    );

    assert_no_secret(&report, &url_secret, "run summary / broken config URL");
    assert_no_markerless_secret(&report, &opt_secret, "run command option");
    assert_no_secret(&report, &broken_pw, "broken config secret");
    assert!(report.contains("TOML parse error"));
    assert!(
        report.contains("(showing newest 50 of 56 runs)"),
        "AC-M7-425-1 (d) caps recent runs at MAX_DIAGNOSTIC_RUNS"
    );
}

/// AC-M7-425-2 (a), (b): shared redaction covers raw, JSON/TOML-escaped, shell-quoted,
/// Debug-escaped, URL passwords, secret options, recovery passphrases, and secret assignments.
#[test]
fn ac_m7_425_2_redaction_covers_raw_escaped_shell_url_option_and_recovery() {
    let clock = FakeClock::new(datetime!(2026-12-09 14:32:10 UTC));
    let repo_pw = strong_password();
    let rest_pw = strong_password();
    let s3_access = s3_key(20);
    let s3_secret = strong_password();
    let generic_secret = strong_password();
    let kit_phrase = new_kit_passphrase().expect("passphrase");
    let kit_str = kit_phrase.as_str();
    let url_only_secret = s3_key(24);

    let mut cfg = AppConfig::default();
    let generic = Destination::new(
        "Cloud",
        DestinationKind::Generic {
            url: "rclone::sftp:/backups".to_string(),
            env: vec![
                EnvVar {
                    name: "MY_CUSTOM_TOKEN".to_string(),
                    secret: false,
                    value: Some(generic_secret.clone()),
                },
                EnvVar {
                    name: "AWS_DEFAULT_REGION".to_string(),
                    secret: false,
                    value: Some("eu-central-1".to_string()),
                },
            ],
        },
    )
    .expect("generic");
    cfg.destinations.push(generic);

    let json_escaped = serde_json::to_string(&repo_pw).expect("json");
    let journal_lines = vec![
        format!("raw={repo_pw}"),
        format!("json={json_escaped}"),
        format!("shell={}", quote_shell(&rest_pw)),
        format!("s3={s3_access} {s3_secret:?}"),
        format!("recovery={kit_str}"),
        format!("https://user:{url_only_secret}/sub@example.org/repo"),
        format!("rclone::sftp,pass={url_only_secret}:/backups"),
        format!(r#"{{"url":"rclone::sftp,pass=\"json {url_only_secret}\":/backups"}}"#),
        format!("-o sftp.pass={url_only_secret}"),
        format!("AWS_SECRET_ACCESS_KEY={url_only_secret}"),
        format!("url = \"https://nas.local?token={url_only_secret}\""),
        format!("cmd: rclone::sftp,pass={url_only_secret}:/srv"),
        format!("cmd: /usr/bin/restic -r dir=1 -o sftp.pass='sq_{url_only_secret}'"),
        format!("-o s3.secret='sq2_{url_only_secret}'"),
        format!("-o sftp.pass='pa'\\''{url_only_secret}'"),
        format!("rclone::sftp,pass='rcq_{url_only_secret}':/srv"),
        format!("https://alice:1234/{url_only_secret}@nas.local/repo"),
        format!("https://alice:/{url_only_secret}@nas.local/repo"),
        format!("https://alice:\"{url_only_secret}\"@nas.local/repo"),
        format!("https://alice:'{url_only_secret}'@nas.local/repo"),
        format!("https://alice: {url_only_secret}@nas.local/repo"),
        format!("https://alice:sec/r@{url_only_secret}@nas.local:8000"),
        format!("https://alice:pa/{url_only_secret}@[::1]/repo"),
        format!("line1\nsftp.pw={url_only_secret}"),
        format!("status=ok password = \"{url_only_secret}\""),
        format!("msg = \"token={url_only_secret}\""),
        format!(r#"{{"headers":{{"Authorization": "Bearer {url_only_secret}","ok":true}}}}"#),
    ];

    let report = build_diagnostic_report(
        &DiagnosticReportInput {
            generated_at: clock.now_utc(),
            gui_build: None,
            daemon_build: DiagnosticBuildStamp {
                version: "0.7.0".to_string(),
                commit: "abcdef0".to_string(),
            },
            restic: base_restic_info(),
            secret_store_note: "unlocked".to_string(),
            journal_since: clock.now_utc() - Duration::days(7),
            journal: Ok(JournalOutput {
                lines: journal_lines,
                truncated: false,
            }),
            runs: Vec::new(),
            config: DiagnosticConfigSource::Loaded(cfg),
        },
        &[&repo_pw, &rest_pw, &s3_access, &s3_secret, kit_str],
    );

    assert_no_secret(&report, &repo_pw, "repo password");
    assert_no_secret(&report, &rest_pw, "REST password");
    assert_no_markerless_secret(&report, &s3_access, "S3 access key");
    assert_no_secret(&report, &s3_secret, "S3 secret key");
    assert_no_secret(&report, &generic_secret, "generic env secret");
    assert_no_markerless_secret(&report, kit_str, "recovery passphrase");
    for (idx, line) in report.lines().enumerate() {
        assert_no_markerless_secret(
            line,
            &url_only_secret,
            &format!("URL/option secret line {idx}: {line}"),
        );
    }
    assert_no_markerless_secret(&report, &url_only_secret, "URL/option secret");
    assert!(
        report.contains("eu-central-1"),
        "non-secret generic env preserved"
    );
    assert!(
        report.contains(r#""ok":true"#),
        "JSON sibling field after redacted Authorization header preserved"
    );
}

/// AC-M7-425-2 (c): plain paths and safe config references without secrets stay verbatim.
#[test]
fn ac_m7_425_2_plain_paths_stay_verbatim() {
    let secret = strong_password();
    let sample = concat!(
        "Fatal: /volume1/NetBackup/test-ssh-backup failed\n",
        "url = https://nas.local user@example.org\n",
        "repo_password_ref = \"kestic:dest:abc12345:repo\"\n",
        "RESTIC_PASSWORD_COMMAND='kestic secret get abc12345'\n",
        "recovery_kit_key_id = \"4f2a9c0b12345678\"\n",
        "sources = [\"/home/alice/My design=2026/plan.txt\", \"/home/alice/docs,author=bob/f.txt\"]\n",
        "cmd: /usr/bin/restic backup /home/alice/kansas=2026/docs\n",
    );
    let redacted = redact_diagnostic_text(sample, &[&secret]);
    assert!(redacted.contains("/volume1/NetBackup/test-ssh-backup"));
    assert!(redacted.contains("user@example.org"));
    assert!(redacted.contains("kestic:dest:abc12345:repo"));
    assert!(redacted.contains("kestic secret get abc12345"));
    assert!(redacted.contains("4f2a9c0b12345678"));
    assert!(redacted.contains("/home/alice/My design=2026/plan.txt"));
    assert!(redacted.contains("/home/alice/docs,author=bob/f.txt"));
    assert!(redacted.contains("/home/alice/kansas=2026/docs"));
}

/// AC-M7-425-3 (a), (b), (c): degraded sources still produce a redacted report.
#[test]
fn ac_m7_425_3_degraded_sources_still_export_and_redact() {
    let clock = FakeClock::new(datetime!(2026-12-09 14:32:10 UTC));
    let inline_pw = strong_password();
    let multi_pw1 = s3_key(16);
    let multi_pw2 = s3_key(16);
    let inline_tok = s3_key(14);
    let inline_env_val = s3_key(18);
    let inline_table_val = s3_key(18);
    let inline_table_pw = s3_key(18);
    let kit_phrase = new_kit_passphrase().expect("passphrase");
    let kit_str = kit_phrase.as_str();

    let raw_broken = format!(
        "password = \"\"\"\n{multi_pw1}\n\"\"\"\n\
         passphrase = '''\n{multi_pw2}\n'''\n\
         msg = \"token={inline_tok}\"\n\
         inline = {{ password = \"{inline_table_pw}\", value = \"{inline_table_val}\" }}\n\
         [[destinations.kind.env]]\n\
         name = \"AWS_SECRET_ACCESS_KEY\"\n\
         secret = false\n\
         value = \"{inline_env_val}\"\n"
    );

    let report = build_diagnostic_report(
        &DiagnosticReportInput {
            generated_at: clock.now_utc(),
            gui_build: None,
            daemon_build: DiagnosticBuildStamp {
                version: "0.7.0".to_string(),
                commit: "unknown".to_string(),
            },
            restic: base_restic_info(),
            secret_store_note: "unlocked".to_string(),
            journal_since: clock.now_utc() - Duration::days(7),
            journal: Err("journalctl unavailable: not found".to_string()),
            runs: Vec::new(),
            config: DiagnosticConfigSource::Unreadable {
                error: format!("invalid config with https://u:{inline_pw}@host/repo and {kit_str}"),
                raw_content: Some(raw_broken),
            },
        },
        &[],
    );

    assert!(report.contains("unlocked"), "(b) secret note");
    assert!(
        report.contains("journalctl unavailable"),
        "(b) journal note"
    );
    assert_no_secret(&report, &inline_pw, "(c) inline URL password redacted");
    assert_no_markerless_secret(&report, &multi_pw1, "(c) TOML \"\"\" multiline redacted");
    assert_no_markerless_secret(&report, &multi_pw2, "(c) TOML ''' multiline redacted");
    assert_no_markerless_secret(&report, &inline_tok, "(c) quoted multi-assignment redacted");
    assert_no_markerless_secret(&report, &inline_env_val, "(c) env table value redacted");
    assert_no_markerless_secret(
        &report,
        &inline_table_val,
        "(c) inline table value redacted",
    );
    assert_no_markerless_secret(
        &report,
        &inline_table_pw,
        "(c) inline table password redacted",
    );
    assert_no_markerless_secret(&report, kit_str, "(c) inline recovery passphrase redacted");
}

/// AC-M7-425-4 (a), (b), (d): file write uses 0600 regardless of umask and never overwrites
/// existing files, symlinks, or directories.
#[test]
fn ac_m7_425_4_write_diagnostic_file_permissions_no_overwrite_and_cleanup() {
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("diag.txt");
    write_diagnostic_file(&target, "report body").expect("write new file");
    let mode = fs::metadata(&target).expect("meta").permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "(a) file created with mode 0600");

    // Existing regular file must not be overwritten or unlinked.
    let err = write_diagnostic_file(&target, "overwrite").expect_err("(b) existing file refused");
    assert_eq!(err, DiagnosticFileError::Exists);
    assert_eq!(
        fs::read_to_string(&target).expect("keep original"),
        "report body"
    );

    // Live symlink and dangling symlink must not be followed or unlinked.
    let live_link = dir.path().join("live-link.txt");
    symlink(&target, &live_link).expect("live symlink");
    assert!(
        write_diagnostic_file(&live_link, "x").is_err(),
        "(b) live symlink refused"
    );
    assert!(
        fs::symlink_metadata(&live_link).is_ok(),
        "(b) live symlink untouched"
    );

    let dangling_link = dir.path().join("dangling-link.txt");
    symlink(dir.path().join("missing.txt"), &dangling_link).expect("dangling symlink");
    assert!(
        write_diagnostic_file(&dangling_link, "x").is_err(),
        "(b) dangling symlink refused"
    );
    assert!(
        fs::symlink_metadata(&dangling_link).is_ok(),
        "(b) dangling symlink untouched"
    );

    // Directory target fails without removing directory.
    let subdir = dir.path().join("subdir");
    fs::create_dir(&subdir).expect("mkdir");
    assert!(
        write_diagnostic_file(&subdir, "x").is_err(),
        "(b) directory refused"
    );
    assert!(subdir.is_dir(), "(b) directory untouched");

    // Partial file is removed on post-open write failure without touching pre-existing files.
    let partial = dir.path().join("partial.txt");
    let write_err = write_diagnostic_file_with(&partial, |f| {
        f.write_all(b"partial")?;
        Err(std::io::Error::other("simulated disk full"))
    })
    .expect_err("(d) write error returned");
    assert!(matches!(write_err, DiagnosticFileError::Failed(_)));
    assert!(
        !partial.exists(),
        "(d) partial file cleaned up after write error"
    );

    // Child process umask check (000, 022, 0277) isolated from parallel tests.
    kestic_test_support::gui::run_with_temp_home(
        "diagnostics::tests::ac_m7_425_4_write_diagnostic_file_permissions_no_overwrite_and_cleanup",
        "KESTIC_CORE_M7_425_UMASK_INNER",
        |_| {
            let umask_dir = tempfile::tempdir().expect("tempdir");
            let prev = rustix::process::umask(rustix::fs::Mode::empty());
            for (label, mask) in [("000", 0o000), ("022", 0o022), ("0277", 0o277)] {
                rustix::process::umask(rustix::fs::Mode::from_raw_mode(mask));
                let path = umask_dir.path().join(format!("diag-{label}.txt"));
                write_diagnostic_file(&path, "report").expect("write under umask");
                let actual = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
                assert_eq!(actual, 0o600, "(a) mode 0600 under umask {label}");
            }
            rustix::process::umask(prev);
        },
    );
}

/// AC-M7-425-4 (c): rejects non-local, empty, single-slash `file:/...`, and NUL-byte URLs while
/// redacting credentials in errors and preserving non-UTF-8 Linux paths.
#[test]
fn ac_m7_425_4_rejects_non_local_urls() {
    let secret = strong_password();
    for bad in [
        "",
        "file://",
        "file://localhost",
        "file:/tmp/diag.txt",
        "file:///tmp/a%00b.txt",
    ] {
        assert!(
            matches!(resolve_diagnostic_save_path(bad), Err(NotALocalPath(_))),
            "{bad:?} must be rejected"
        );
    }

    let err = resolve_diagnostic_save_path(&format!("smb://alice:{secret}@nas/diag.txt"))
        .expect_err("smb:// rejected");
    assert_no_secret(&err.0, &secret, "non-local error redacts credentials");

    let digit_slash_err = resolve_diagnostic_save_path("smb://alice:1234/s3cr3t@nas/diag.txt")
        .expect_err("digits/pw rejected");
    assert!(
        !digit_slash_err.0.contains("1234/s3cr3t"),
        "digit-prefixed password must be redacted: {}",
        digit_slash_err.0
    );
    let empty_pw_err = resolve_diagnostic_save_path("smb://alice:/s3cr3t@nas/diag.txt")
        .expect_err("empty/slash pw rejected");
    assert!(
        !empty_pw_err.0.contains("s3cr3t"),
        "leading-slash password must be redacted: {}",
        empty_pw_err.0
    );

    let non_utf8 =
        resolve_diagnostic_save_path("file:///tmp/%FFdiag.txt").expect("non-utf8 Linux path");
    assert_eq!(
        non_utf8,
        PathBuf::from(std::ffi::OsString::from_vec(b"/tmp/\xffdiag.txt".to_vec()))
    );

    let single_slash_cred_err =
        resolve_diagnostic_save_path("file:/alice:SingleSlashSecret9@nas/diag.txt")
            .expect_err("single-slash file URL with credentials rejected");
    assert!(
        !single_slash_cred_err.0.contains("SingleSlashSecret9"),
        "AC-M7-425-4: single-slash file:/ error must redact password: {}",
        single_slash_cred_err.0
    );

    let port_url_with_at_path = resolve_diagnostic_save_path("smb://nas.local/share/user@file.txt")
        .expect_err("smb:// URL without port and @ in filename rejected");
    assert!(
        port_url_with_at_path
            .0
            .contains("smb://nas.local/share/user@file.txt"),
        "AC-M7-425-4: passwordless URL must preserve path segment containing @: {}",
        port_url_with_at_path.0
    );

    let at_before_slash_err =
        resolve_diagnostic_save_path("smb://alice:p1@p2/p3SecretMarker@nas/diag.txt")
            .expect_err("smb:// URL with @ before / in password rejected");
    assert!(
        !at_before_slash_err.0.contains("p3SecretMarker"),
        "AC-M7-425-4: @-before-/ password must not leak secret: {}",
        at_before_slash_err.0
    );
    assert_eq!(
        at_before_slash_err.0, "smb://nas/diag.txt",
        "AC-M7-425-4: @-before-/ error keeps host/path"
    );

    let port_url_with_at_dir = resolve_diagnostic_save_path("smb://nas.local/user@dir/file.txt")
        .expect_err("smb:// URL with @ in subfolder rejected");
    assert_eq!(
        port_url_with_at_dir.0, "smb://nas.local/user@dir/file.txt",
        "AC-M7-425-4: passwordless URL must preserve @ in path directory: {}",
        port_url_with_at_dir.0
    );

    let ipv6_port_url_with_at = resolve_diagnostic_save_path("smb://[::1]:445/share/user@file.txt")
        .expect_err("smb:// IPv6 URL with port and @ in filename rejected");
    assert_eq!(
        ipv6_port_url_with_at.0, "smb://[::1]:445/share/user@file.txt",
        "AC-M7-425-4: passwordless IPv6 port URL must preserve @ in path: {}",
        ipv6_port_url_with_at.0
    );

    let port_url_notes = resolve_diagnostic_save_path("smb://nas.local:445/share/notes.txt")
        .expect_err("smb:// URL with port and plain filename rejected");
    assert_eq!(
        port_url_notes.0, "smb://nas.local:445/share/notes.txt",
        "AC-M7-425-4: port URL without @ preserves full path: {}",
        port_url_notes.0
    );

    let pathless_digit_slash_err =
        resolve_diagnostic_save_path("smb://alice:1234/s3cr3t@nas.local")
            .expect_err("pathless smb:// URL with digits/slash password rejected");
    assert!(
        !pathless_digit_slash_err.0.contains("s3cr3t"),
        "AC-M7-425-4: pathless digits/slash password must be redacted: {}",
        pathless_digit_slash_err.0
    );
    assert_eq!(
        pathless_digit_slash_err.0, "smb://nas.local",
        "AC-M7-425-4: pathless digits/slash URL reduces to host"
    );

    let pathless_at_slash_err =
        resolve_diagnostic_save_path("smb://alice:p1@p2/p3Secret@nas.local")
            .expect_err("pathless smb:// URL with @-before-/ password rejected");
    assert!(
        !pathless_at_slash_err.0.contains("p3Secret"),
        "AC-M7-425-4: pathless @-before-/ password must be redacted: {}",
        pathless_at_slash_err.0
    );
    assert_eq!(
        pathless_at_slash_err.0, "smb://nas.local",
        "AC-M7-425-4: pathless @-before-/ URL reduces to host"
    );

    let path_at_after_user =
        resolve_diagnostic_save_path("smb://user:UserPwAt@nas.local/share/user@file.txt")
            .expect_err("smb:// URL with credentials and @ in filename rejected");
    assert!(
        !path_at_after_user.0.contains("UserPwAt"),
        "AC-M7-425-4: credential before host must be redacted: {}",
        path_at_after_user.0
    );
    assert_eq!(
        path_at_after_user.0, "smb://file.txt",
        "AC-M7-425-4: credentialed URL with @host in tail fails closed without leaking password"
    );

    let safe_path_after_cred =
        resolve_diagnostic_save_path("smb://user:UserPwAt@nas.local/share/notes.txt")
            .expect_err("smb:// URL with credentials and normal filename rejected");
    assert_eq!(
        safe_path_after_cred.0, "smb://nas.local/share/notes.txt",
        "AC-M7-425-4: normal path after credentialed host remains intact"
    );
}

/// AC-M7-425-4: nested `@`, digit/slash/space, `@v1.0/` and empty-username URL passwords are
/// stripped cleanly from `NotALocalPath` save errors.
#[test]
fn ac_m7_425_4_nested_and_empty_user_urls_redact_credentials() {
    for nested_url in [
        "smb://alice:1234/foo@bar/Secret123@nas.local",
        "smb://alice:p1@p2/p3/Secret123@nas.local",
    ] {
        let err = resolve_diagnostic_save_path(nested_url).expect_err("nested @ URL rejected");
        assert!(
            !err.0.contains("Secret123"),
            "AC-M7-425-4: nested @ secret leaked in {nested_url}: {}",
            err.0
        );
        assert!(
            !err.0.contains("1234"),
            "AC-M7-425-4: digit prefix leaked in {nested_url}: {}",
            err.0
        );
        assert_eq!(
            err.0, "smb://nas.local",
            "AC-M7-425-4: nested @ URL reduces to host"
        );
    }

    let single_slash_digit_space =
        resolve_diagnostic_save_path("file:/alice:1234/sec ret@nas.local/repo")
            .expect_err("single-slash digit-space file:/ URL rejected");
    assert!(
        !single_slash_digit_space.0.contains("sec ret"),
        "AC-M7-425-4: file:/ digit/slash/space password must be redacted: {}",
        single_slash_digit_space.0
    );

    let single_slash_query_err =
        resolve_diagnostic_save_path("file:/alice:SecretPw99@nas.local?q=1/2")
            .expect_err("single-slash query-slash file:/ URL rejected");
    assert!(
        !single_slash_query_err.0.contains("SecretPw99"),
        "AC-M7-425-4: file:/ query with slash must redact password: {}",
        single_slash_query_err.0
    );

    for (raw, expected) in [
        ("smb://alice:pw@v1.0/Secret123@nas.local", "smb://nas.local"),
        (
            "smb://alice:pw@v1.0/Secret123@nas.local:445",
            "smb://nas.local:445",
        ),
        ("smb://:Sec/ret123@nas.local/repo", "smb://nas.local/repo"),
        ("smb://alice:1234/s3cr3t@[::1]:path", "smb://[::1]:path"),
        (
            "smb://alice.smith:1234/MySecret@nas.local",
            "smb://nas.local",
        ),
        (
            "smb://alice.smith:1234/MySecret@nas.local/repo",
            "smb://nas.local/repo",
        ),
        (
            "smb://alice:1234/s3cr3t@nas.local?share=x",
            "smb://nas.local?share=x",
        ),
        (
            "smb://alice:pw@v1.a/sub/Secret123@nas.local",
            "smb://nas.local",
        ),
        (
            "smb://alice:pw@v1.ab/sub/Secret123@nas.local",
            "smb://nas.local",
        ),
        (
            "smb://alice:Sec@[bad host]/Secret123@nas.local",
            "smb://nas.local",
        ),
    ] {
        let err = resolve_diagnostic_save_path(raw).expect_err("nested/empty-user URL rejected");
        for secret in ["Secret123", "Sec/ret123", "s3cr3t", "MySecret", "alice:"] {
            assert!(
                !err.0.contains(secret),
                "AC-M7-425-4: error leaked {secret} for {raw}: {}",
                err.0
            );
        }
        assert_eq!(
            err.0, expected,
            "AC-M7-425-4: expected host output for {raw}"
        );
    }
}

fn regression_report(
    journal_lines: Vec<String>,
    config: DiagnosticConfigSource,
    extra_secrets: &[&str],
) -> String {
    let clock = FakeClock::new(datetime!(2026-12-09 15:00:00 UTC));
    build_diagnostic_report(
        &DiagnosticReportInput {
            generated_at: clock.now_utc(),
            gui_build: None,
            daemon_build: DiagnosticBuildStamp {
                version: "0.7.0".to_string(),
                commit: "abcdef0".to_string(),
            },
            restic: base_restic_info(),
            secret_store_note: "unlocked".to_string(),
            journal_since: clock.now_utc() - Duration::days(7),
            journal: Ok(JournalOutput {
                lines: journal_lines,
                truncated: false,
            }),
            runs: Vec::new(),
            config,
        },
        extra_secrets,
    )
}

/// AC-M7-425-2, AC-M7-425-3: regression cases for UTF-8 backslash escapes in multiline TOML,
/// multiline chaining, internal unescaped quotes, JSON-escaped keys/values, `Authorization` forms,
/// and unreadable `config.toml` constructs.
#[test]
fn ac_m7_425_2_and_3_utf8_quote_json_and_config_redaction_regressions() {
    let raw_broken = [
        r#"password = """\ä""""#,
        r#"password = """\ä_SecUtf8Single_""""#,
        "password = \"\"\"\n\\ä\n_SecUtf8Multi_\n\"\"\"",
        "password = \"\"\"\nFirstMultiChain\n\"\"\", token = \"\"\"\nSecondMultiChain\n\"\"\"",
        r#"password = "pre"MidSecret123"post""#,
        r#""password" = "QuotedKeySec""#,
        r#"'value' = 'SingleQuotedValueSec'"#,
        "\"name\" = \"CUSTOM_SECRET_ENV\" # inline comment\n\"value\" = \"\"\"\nInlineMultilineSec\n\"\"\"",
        "env = { name = \"INLINE_TOKEN\", value = \"\"\"\nInlineTableMultiSec\n\"\"\" }",
        "[invalid",
    ]
    .join("\n");

    let parse_err_snippet = [
        r#"5 | value = "ParseErrInlineSecret""#,
        r#"{"err":"\"value\"=\"ParseErrQuotedKey\""}"#,
        "  |         ^^^^^^^^^^^^^^^^^^^^^^^^",
    ]
    .join("\n");

    let journal_lines = vec![
        r#"https://nas.local?token="QueryDqSecret""#.to_string(),
        "https://nas.local?token='QuerySqSecret'".to_string(),
        r#"{"url":"https://nas.local?token=\"QueryJsonSecret\""}"#.to_string(),
        r#"msg="AWS_SECRET_ACCESS_KEY='pa'\''ShellAssignSecret'""#.to_string(),
        r#"err="password=\"JsonEscAssignSecret\"""#.to_string(),
        r#"{"err":"\"password\" = \"JsonQuotedKeySecret\""}"#.to_string(),
        r#"{"msg":"password=\"My\\\"InnerEscSecret\""}"#.to_string(),
        r#"{"token":"UnstoredTok123","secret":true,"password":"UnstoredPw123","ok":true}"#
            .to_string(),
        r#"{"Authorization": 'pa'\''AuthSqSecret'}"#.to_string(),
        r#"{\"Authorization\":\"Bearer AuthJsonEscSecret\",\"ok\":true}"#.to_string(),
        r#"{"Authorization": Bearer AuthUnquotedSecret, "ok": true}"#.to_string(),
        r#"{"Authorization": ["Bearer AuthArraySecret"]}"#.to_string(),
        r#"Authorization = "Bearer AuthAssignSecret""#.to_string(),
    ];

    let report = regression_report(
        journal_lines,
        DiagnosticConfigSource::Unreadable {
            error: parse_err_snippet,
            raw_content: Some(raw_broken),
        },
        &[],
    );

    for leaked in [
        "SecUtf8Single",
        "SecUtf8Multi",
        "FirstMultiChain",
        "SecondMultiChain",
        "MidSecret123",
        "QuotedKeySec",
        "SingleQuotedValueSec",
        "InlineMultilineSec",
        "InlineTableMultiSec",
        "ParseErrInlineSecret",
        "ParseErrQuotedKey",
        "JsonQuotedKeySecret",
        "InnerEscSecret",
        "UnstoredTok123",
        "UnstoredPw123",
        "QueryDqSecret",
        "QuerySqSecret",
        "QueryJsonSecret",
        "ShellAssignSecret",
        "JsonEscAssignSecret",
        "AuthSqSecret",
        "AuthJsonEscSecret",
        "AuthUnquotedSecret",
        "AuthArraySecret",
        "AuthAssignSecret",
    ] {
        assert!(
            !report.contains(leaked),
            "AC-M7-425-2: report must not leak {leaked}:\n{report}"
        );
    }
    assert!(
        report.contains(r#""secret":true"#),
        "AC-M7-425-2: bare JSON boolean values under secret-named keys must remain intact"
    );
    assert!(
        report.contains(r#",\"ok\":true"#),
        "AC-M7-425-2: trailing JSON-escaped keys after Authorization must remain intact"
    );
    assert!(
        report.contains(r#", "ok": true"#),
        "AC-M7-425-2: trailing JSON keys after unquoted Authorization must remain intact"
    );
}

/// AC-M7-425-2: regression cases for URL credential parsing edge cases (`<`, `@`-in-password,
/// pathless hosts, `[::1]:8000`, `@` in path filenames) and mixed-quote `shlex` forms.
#[test]
fn ac_m7_425_2_url_and_shlex_redaction_regressions() {
    let mixed_shlex_1 = "a!b\\c";
    let mixed_shlex_2 = "a\\b$c";
    let mixed_shlex_3 = "-'abc$def";
    let mixed_shlex_dollar = "-'a_Marker123456_b$c";

    let journal_lines = vec![
        "https://alice:1234 DigitSpaceSecret@nas.local/repo".to_string(),
        r#"https://alice:1234"DigitQuoteSecret"@nas.local/repo"#.to_string(),
        "https://alice:1234<DigitAngleSecret@nas.local".to_string(),
        "https://alice:1234/a<DigitSlashAngleSecret@nas.local/repo".to_string(),
        "https://alice:foo@bar _SpaceAtSecret_@nas.local/repo".to_string(),
        "https://alice:p1@p2/p3PathlessAtSecret@nas.local".to_string(),
        "https://alice:Sec1@bob/Sec2PathlessHostSecret@nas.local:8000".to_string(),
        "https://alice:UrlPassOne@nas.local/repo status=ok".to_string(),
        "https://nas.local/repo bob@example.org/docs".to_string(),
        "https://[::1]:8000/repo contact@example.org".to_string(),
        "smb://nas.local/share/user@file.txt".to_string(),
        "smb://nas.local/user@dir/file.txt".to_string(),
        "smb://nas.local:445/share/notes.txt".to_string(),
        "(https://alice:sec retParen@nas.local)".to_string(),
        "<https://alice:sec retAngle@nas.local>".to_string(),
        "url=https://alice:sec retComma@nas.local,mode=1".to_string(),
        "https://alice://SchemeInPassSecret@nas.local/repo".to_string(),
        "https://alice@corp:sec retAtUser@nas.local/repo".to_string(),
        "https://alice:-a@b/cAtBeforeSlashSecret@nas.local/repo".to_string(),
        format!(
            "shlex1: {}",
            quote_shell(&format!("err: {mixed_shlex_1} done"))
        ),
        format!("shlex2: {}", quote_shell(&format!("--arg={mixed_shlex_2}"))),
        format!("shlex3: {}", quote_shell(&format!("dir\\{mixed_shlex_3}"))),
        format!(
            "shlex4: {}",
            quote_shell(&format!("$DIR/{mixed_shlex_dollar}"))
        ),
    ];

    let report = regression_report(
        journal_lines,
        DiagnosticConfigSource::Missing,
        &[
            mixed_shlex_1,
            mixed_shlex_2,
            mixed_shlex_3,
            mixed_shlex_dollar,
        ],
    );

    for leaked in [
        "DigitSpaceSecret",
        "DigitQuoteSecret",
        "DigitAngleSecret",
        "DigitSlashAngleSecret",
        "_SpaceAtSecret_",
        "p3PathlessAtSecret",
        "Sec2PathlessHostSecret",
        "UrlPassOne",
        "retParen",
        "retAngle",
        "retComma",
        "SchemeInPassSecret",
        "retAtUser",
        "cAtBeforeSlashSecret",
    ] {
        assert!(
            !report.contains(leaked),
            "AC-M7-425-2: report must not leak {leaked}:\n{report}"
        );
    }
    assert_no_markerless_secret(&report, mixed_shlex_1, "mixed shlex 1");
    assert_no_markerless_secret(&report, mixed_shlex_2, "mixed shlex 2");
    assert_no_markerless_secret(&report, mixed_shlex_3, "mixed shlex 3");
    assert_no_markerless_secret(&report, mixed_shlex_dollar, "mixed shlex dollar prefix");
    assert!(
        report.contains("https://alice:***REDACTED***@nas.local/repo status=ok"),
        "AC-M7-425-2: non-email tail after credentialed URL must remain intact:\n{report}"
    );
    assert!(
        report.contains("https://nas.local/repo bob@example.org/docs"),
        "AC-M7-425-2: path after passwordless URL must remain intact:\n{report}"
    );
    assert!(
        report.contains("https://[::1]:8000/repo contact@example.org"),
        "AC-M7-425-2: passwordless IPv6 host:port + email must remain intact"
    );
    assert!(
        report.contains("smb://nas.local/share/user@file.txt"),
        "AC-M7-425-2: passwordless URL filename containing @ must remain intact"
    );
    assert!(
        report.contains("smb://nas.local/user@dir/file.txt"),
        "AC-M7-425-2: passwordless URL subfolder containing @ must remain intact"
    );
    assert!(
        report.contains("smb://nas.local:445/share/notes.txt"),
        "AC-M7-425-2: port URL without @ must remain intact"
    );
}

/// AC-M7-425-2, AC-M7-425-3: regression tests for `access_key_id` vs `recovery_kit_key_id`,
/// single/double quote boundary edge cases with trailing escapes/unterminated quotes, rclone
/// `:path` URLs, and digits+slash+space / embedded `@<host>/` URL passwords.
#[test]
fn ac_m7_425_2_access_key_id_quote_pair_and_nested_url_redaction() {
    let input = [
        "AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE",
        "rclone::s3,access_key_id=AKIAIOSFODNN7EXAMPLE:bucket",
        r#"{"s3_access_key_id":"AKIAIOSFODNN7EXAMPLE"}"#,
        r#"recovery_kit_key_id = "4f2a9c0b12345678""#,
        r#"{"err":"token='FirstSec'\" password=' LEAKED_SQ_SECRET'"}"#,
        r#"{"token":"Sec1","password":" LEAKED_DQ_SECRET","note":"unterminated"#,
        "https://alice:1234/sec ret@nas.local/repo",
        "https://alice:pw@v1.0/Secret123@nas.local/repo",
        "https://alice:foo@bar/baz qux@nas.local/repo",
        "rclone::webdav,url=https://u:pw-Rc88@h.example.org:path",
    ]
    .join("\n");

    let redacted = redact_diagnostic_text(&input, &[]);
    for leaked in [
        "AKIAIOSFODNN7EXAMPLE",
        "FirstSec",
        "LEAKED_SQ_SECRET",
        "LEAKED_DQ_SECRET",
        "sec ret",
        "Secret123",
        "baz qux",
        "pw-Rc88",
    ] {
        assert!(
            !redacted.contains(leaked),
            "AC-M7-425-2: redacted output must not leak {leaked}:\n{redacted}"
        );
    }
    assert!(
        redacted.contains(r#"recovery_kit_key_id = "4f2a9c0b12345678""#),
        "AC-M7-425-2: key ID reference recovery_kit_key_id must stay intact:\n{redacted}"
    );
    assert!(
        redacted.contains("https://u:***REDACTED***@h.example.org:path"),
        "AC-M7-425-2: rclone :path URL must redact password and preserve :path:\n{redacted}"
    );
}

/// AC-M7-425-2, AC-M7-425-3: regression tests for nested `@v1.0/` pathless/spaced URLs,
/// empty-username `/` URLs, `=` before quoted `:` fields, multiple inline TOML env entries,
/// `B2_APPLICATION_KEY_ID` / `secret_key_id`, IPv6 rclone `:path`, underscore hosts, and space boundaries.
#[test]
fn ac_m7_425_2_nested_url_empty_user_env_and_key_id_redaction() {
    let input = [
        "https://alice:pw@v1.0/Secret123@nas.local",
        "https://alice:pw@v1.0/Secret123@nas.local:8000",
        "https://alice:pw@v1.0/sec ret@nas.local/repo",
        "https://:Sec/ret123@nas.local/repo",
        r#"{"err":"msg=\"password\":\"LeakedColonEq\""}"#,
        r#"{"err":"msg=\"password\": \"LeakedColonSpace\""}"#,
        r#"env = [{ name = "REGION", value = "eu-central-1" }, { name = "AWS_SECRET_ACCESS_KEY", value = "LeakedInlineSec" }]"#,
        "B2_APPLICATION_KEY_ID=B2Sec123",
        "rclone::s3,secret_key_id=SecKey456:bucket",
        r#"recovery_kit_key_id = "4f2a9c0b12345678""#,
        "rclone::webdav,url=https://u:pw-Rc88@[::1]:path",
        "https://alice:pw@rest_server/repo",
        "https://alice:pw/sub@nas.local/repo status=ok",
        "https://nas.local/repo bob@example.org/docs",
    ]
    .join("\n");

    let redacted = redact_diagnostic_text(&input, &[]);
    for leaked in [
        "Secret123",
        "sec ret",
        "Sec/ret123",
        "LeakedColonEq",
        "LeakedColonSpace",
        "LeakedInlineSec",
        "B2Sec123",
        "SecKey456",
        "pw-Rc88",
        "alice:pw",
        "pw/sub",
    ] {
        assert!(
            !redacted.contains(leaked),
            "AC-M7-425-2: redacted output must not leak {leaked}:\n{redacted}"
        );
    }
    assert!(
        redacted.contains("eu-central-1"),
        "AC-M7-425-2: non-secret inline env value must stay intact:\n{redacted}"
    );
    assert!(
        redacted.contains(r#"recovery_kit_key_id = "4f2a9c0b12345678""#),
        "AC-M7-425-2: recovery_kit_key_id must stay intact:\n{redacted}"
    );
    assert!(
        redacted.contains("https://u:***REDACTED***@[::1]:path"),
        "AC-M7-425-2: IPv6 rclone :path URL must preserve @[::1]:path:\n{redacted}"
    );
    assert!(
        redacted.contains("https://alice:***REDACTED***@rest_server/repo"),
        "AC-M7-425-2: underscore hostname must be preserved after redaction:\n{redacted}"
    );
    assert!(
        redacted.contains("https://alice:***REDACTED***@nas.local/repo status=ok"),
        "AC-M7-425-2: trailing option after space must not be swallowed:\n{redacted}"
    );
    assert!(
        redacted.contains("https://nas.local/repo bob@example.org/docs"),
        "AC-M7-425-2: email after passwordless URL must not be swallowed:\n{redacted}"
    );
}

/// AC-M7-425-2, AC-M7-425-3: regression tests for IPv6 rclone `:path` with `/` in password,
/// pathless digit-space URLs, JSON-escaped TOML multiline strings, array RHS values, escaped
/// `\n` before quoted keys, JSON `EnvVar` objects, and passwords containing whitespace + `://`.
#[test]
fn ac_m7_425_2_json_multiline_arrays_env_and_ipv6_rclone_redaction() {
    let journal_lines = vec![
        "rclone::webdav,url=https://u:pw/1@[::1]:path".to_string(),
        "rclone::webdav,url=https://u:pw/1@[::1]:path/sub".to_string(),
        "https://alice:1234/sec ret@nas.local".to_string(),
        "https://:1234/sec ret@nas.local:8000".to_string(),
        "https://alice:1234 DigitSpaceSecret@nas.local".to_string(),
        r#"{"err":"password = \"\"\"JsonMultilineSecret\"\"\"","ok":true}"#.to_string(),
        r#"{"err":"line 5\n\"password\"=\"LeakedNewlineEq\""}"#.to_string(),
        r#"{"err":"line 5\n\"password\":\"LeakedNewlineColon\""}"#.to_string(),
        r#"[{"name":"REGION","value":"eu-central-1"},{"name":"AWS_SECRET_ACCESS_KEY","secret":false,"value":"LeakedJsonEnv"}]"#.to_string(),
        "https://alice:foo bar://baz@nas.local/repo".to_string(),
    ];

    let raw_broken = [
        r#"password = ["ArraySecret1", "ArraySecret2"]"#,
        r#"value = ["ArrayEnvSecret"]"#,
        "[invalid",
    ]
    .join("\n");

    let report = regression_report(
        journal_lines,
        DiagnosticConfigSource::Unreadable {
            error: "array secret test".to_string(),
            raw_content: Some(raw_broken),
        },
        &[],
    );

    for leaked in [
        "pw/1",
        "sec ret",
        "DigitSpaceSecret",
        "JsonMultilineSecret",
        "ArraySecret1",
        "ArraySecret2",
        "ArrayEnvSecret",
        "LeakedNewlineEq",
        "LeakedNewlineColon",
        "LeakedJsonEnv",
        "foo",
        "baz",
    ] {
        assert!(
            !report.contains(leaked),
            "AC-M7-425-2: report must not leak {leaked}:\n{report}"
        );
    }
    assert!(
        report.contains("https://u:***REDACTED***@[::1]:path\n")
            && report.contains("https://u:***REDACTED***@[::1]:path/sub"),
        "AC-M7-425-2: IPv6 rclone :path with / in password must preserve @[::1]:path:\n{report}"
    );
    assert!(
        report.contains(r#""ok":true"#),
        "AC-M7-425-2: JSON sibling after escaped multiline must stay intact:\n{report}"
    );
    assert!(
        report.contains(r#""value":"eu-central-1""#) && report.contains(r#""secret":false"#),
        "AC-M7-425-2: non-secret JSON EnvVar fields must stay intact:\n{report}"
    );
}

/// AC-M7-425-2, AC-M7-425-3: regression tests for option/multiline alignment, multi-line `[`
/// arrays, escaped delimiters (`\n`/`\uXXXX`/`:`), and JSON/TOML `EnvVar` secret flag order.
#[test]
fn ac_m7_425_2_multiline_arrays_escaped_delims_and_env_object_redaction() {
    let journal_lines = vec![
        r#"{"err":"msg: password=\"\"\"JsonMultilineSecret\"\"\"","ok":true}"#.to_string(),
        r#"msg: password="""Json" Secret""""#.to_string(),
        r#"msg: password=["ArrSec1", "ArrSec2"]"#.to_string(),
        r#"{"msg":"err\npw=EscapedNewlineSecret"}"#.to_string(),
        r#"{"msg":"err\nAuthorization: Bearer EscapedAuthSecret"}"#.to_string(),
        r#"log:"password"="ColonQuotedSecret""#.to_string(),
        r#"\u003c"password"="UnicodeBoundSecret""#.to_string(),
        r#"\u003cpw=UnicodeUnquotedSecret"#.to_string(),
        r#"[{"name":"CUSTOM_FIELD","secret":true,"value":"LeakedCustom"}]"#.to_string(),
        r#"[{"value":"LeakedFirst","name":"AWS_SECRET_ACCESS_KEY"}]"#.to_string(),
        r#"{"name":"AWS_SECRET_ACCESS_KEY"} value="LeakedMixed""#.to_string(),
        r#"[{"name":"AWS_SECRET_ACCESS_KEY","value":"Sec1"},{"name":"PUBLIC_REGION","value":"eu-central-1"}]"#.to_string(),
    ];

    let raw_broken = [
        "password = [\n  \"ArrLine1\",\n  [\"ArrLine2\"],\n]",
        "\"password\": [\n  \"JsonArr1\"\n]",
        "Authorization: [\n  \"Bearer AuthArr1\"\n]",
        "err\\nvalue=\"EscapedUnreadableSecret\"",
        "[[destinations.env]]\nname = \"CUSTOM_FIELD\"\nsecret = true\nvalue = \"LeakedTomlCustom\"",
        "[invalid",
    ]
    .join("\n");

    let report = regression_report(
        journal_lines,
        DiagnosticConfigSource::Unreadable {
            error: "multiline array & env object test".to_string(),
            raw_content: Some(raw_broken),
        },
        &[],
    );

    for leaked in [
        "JsonMultilineSecret",
        "Json\" Secret",
        "ArrSec1",
        "ArrSec2",
        "ArrLine1",
        "ArrLine2",
        "JsonArr1",
        "AuthArr1",
        "EscapedNewlineSecret",
        "EscapedAuthSecret",
        "ColonQuotedSecret",
        "UnicodeBoundSecret",
        "UnicodeUnquotedSecret",
        "EscapedUnreadableSecret",
        "LeakedCustom",
        "LeakedFirst",
        "LeakedMixed",
        "LeakedTomlCustom",
        "Sec1",
    ] {
        assert!(
            !report.contains(leaked),
            "AC-M7-425-2: report must not leak {leaked}:\n{report}"
        );
    }
    assert!(
        report.contains(r#"","ok":true}"#),
        "AC-M7-425-2: trailing JSON keys after triple-quoted msg option must remain intact:\n{report}"
    );
    assert!(
        report.contains("eu-central-1"),
        "AC-M7-425-2: non-secret second EnvVar object value must stay intact:\n{report}"
    );
}

/// AC-M7-425-2: regression tests for scheme-in-space-password URLs, dotted-user numeric URL
/// passwords, digit-prefixed IPv6 rclone `:path`, and `@<domain>/sub/<sec>@<real_host>` URLs.
#[test]
fn ac_m7_425_2_url_dotted_user_scheme_ipv6_and_subdir_redaction() {
    let input = [
        "https://alice:foo https://bar@nas.local/repo",
        "https://alice.smith:1234/MySecret@nas.local/repo",
        "https://alice.smith:1234 Secret@nas.local",
        "https://host:1234 Secret@nas.local",
        "rclone::webdav,url=https://u:pw/1@[::1]:123dir/sub",
        "https://alice:pw@v1.a/sub/Secret123@nas.local",
        "https://alice:pw@v1.ab/sub/Secret123@nas.local",
        "https://[::1]:8000/repo contact@example.org",
        "smb://nas.local/share/user@file.txt",
        "smb://nas.local/user@dir/file.txt",
        "smb://nas.local:445/share/notes.txt",
        "rclone::webdav,url=https://u:pw-Rc88@h.example.org:path",
    ]
    .join("\n");

    let redacted = redact_diagnostic_text(&input, &[]);
    for leaked in [
        "alice:foo",
        "https://bar@",
        "MySecret",
        "1234/MySecret",
        "1234 Secret",
        "pw/1",
        "Secret123",
        "pw-Rc88",
    ] {
        assert!(
            !redacted.contains(leaked),
            "AC-M7-425-2: URL redaction must not leak {leaked}:\n{redacted}"
        );
    }
    for preserved in [
        "@[::1]:123dir/sub",
        "https://[::1]:8000/repo contact@example.org",
        "smb://nas.local/share/user@file.txt",
        "smb://nas.local/user@dir/file.txt",
        "smb://nas.local:445/share/notes.txt",
        "https://u:***REDACTED***@h.example.org:path",
    ] {
        assert!(
            redacted.contains(preserved),
            "AC-M7-425-2: non-secret URL form `{preserved}` must stay intact:\n{redacted}"
        );
    }
}

/// AC-M7-425-2, AC-M7-425-3: regression tests for UTF-8 char boundaries in escaped delimiters,
/// unclosed/backslash-ended JSON-escaped triple quotes, multi-line TOML/JSON `EnvVar` field orders,
/// triple-quoted inner `]` inside bracket arrays, and `\b`/`\f` escape keys.
#[test]
fn ac_m7_425_2_utf8_delimiters_json_triple_quotes_and_multiline_env_redaction() {
    let pretty_json_env = [
        "[",
        "  {",
        r#"    "name": "PUBLIC_REGION","#,
        r#"    "value": "eu-central-1""#,
        "  },",
        "  {",
        r#"    "name": "AWS_SECRET_ACCESS_KEY","#,
        r#"    "value": "LeakedPrettyJson""#,
        "  },",
        "  {",
        r#"    "value": "LeakedPrettyJsonRev","#,
        r#"    "name": "AWS_SECRET_ACCESS_KEY""#,
        "  }",
        "]",
    ]
    .join("\n");

    let input = [
        r#"€abc"password"="NoPanicUtf8" €abcauthorization: Bearer NoPanicUtf8"#,
        "a🙂bAuthorization: Bearer NoPanicEmoji",
        r#""🙂a"password"="NoPanicEmojiKey""#,
        r#"€\u003c"password"="SecretUtf8Json" €\nAuthorization: Bearer SecretUtf8Auth"#,
        r#"a🙂\nAuthorization: Bearer SecretEmojiAuth"#,
        r#""🙂\t"password"="SecretEmojiKey""#,
        r#"{"err":"password=\"\"\"UnclosedJsonTripleSecret"}"#,
        r#"{"err":"password=\"\"\"EscapedBackslashSecret\\\\\"\"\"","ok":true}"#,
        r#"{"err":"password=\"\"\"InnerQuote\\\"\"\"StillSecret\"\"\"","ok":true}"#,
        "[[destinations.kind.env]]\nsecret = true\nname = \"CUSTOM_FIELD\"\nvalue = \"LeakedTomlSecretFirst\"",
        "[[destinations.kind.env]]\nvalue = \"LeakedTomlValueFirst\"\nname = \"AWS_SECRET_ACCESS_KEY\"",
        &pretty_json_env,
        "password = [\n  \"\"\"\n  SecretLine1 ]\n  LeakedArrayMultilineSecret\n  \"\"\"\n]",
        r#"{"err":"msg\bpw=BackspaceSecret"}"#,
        r#"{"err":"msg\fpw=FormfeedSecret"}"#,
    ]
    .join("\n");

    let redacted = redact_diagnostic_text(&input, &[]);
    for leaked in [
        "SecretUtf8Json",
        "SecretUtf8Auth",
        "SecretEmojiAuth",
        "SecretEmojiKey",
        "UnclosedJsonTripleSecret",
        "EscapedBackslashSecret",
        "StillSecret",
        "LeakedTomlSecretFirst",
        "LeakedTomlValueFirst",
        "LeakedPrettyJson",
        "LeakedPrettyJsonRev",
        "SecretLine1",
        "LeakedArrayMultilineSecret",
        "BackspaceSecret",
        "FormfeedSecret",
    ] {
        assert!(
            !redacted.contains(leaked),
            "AC-M7-425-2: redacted output must not leak {leaked}:\n{redacted}"
        );
    }
    assert!(
        redacted.contains(r#"","ok":true}"#),
        "AC-M7-425-2: JSON trailing object field after escaped triple quotes must remain intact:\n{redacted}"
    );
    assert!(
        redacted.contains(r#""value": "eu-central-1""#),
        "AC-M7-425-2: non-secret pretty JSON EnvVar value must remain intact:\n{redacted}"
    );
}

/// AC-M7-425-2: regression tests for fail-closed URL query/fragment/dotted-user/later-host forms
/// and unquoted option/doubled-quote boundaries.
#[test]
fn ac_m7_425_2_fail_closed_url_and_option_quote_boundary_redaction() {
    let input = [
        "https://alice:SecretPw99@nas.local?q=1/2",
        "https://alice.smith:1234/MySecret@nas/repo",
        "https://alice:1234 https://SecretPw@nas.local/repo",
        "https://alice:pw@a.bc/d Secret123@nas.local/repo",
        "https://alice:pw@a.bc Secret123@nas.local",
        "https://nas.local?token=abc\"LeakTailQuery",
        "rclone::sftp,pass=abc'LeakTailSq:/srv",
        r#"rclone::sftp,pass="abc"" LeakTailDoubled":/srv"#,
        r#"password = "pre" LeakTailLaterQuote"post", host = "nas.local""#,
        r#"{"url":"https://nas.local?token=QueryValidJsonSecret","ok":true}"#,
    ]
    .join("\n");

    let redacted = redact_diagnostic_text(&input, &[]);
    for leaked in [
        "SecretPw99",
        "MySecret",
        "SecretPw",
        "Secret123",
        "LeakTailQuery",
        "LeakTailSq",
        "LeakTailDoubled",
        "LeakTailLaterQuote",
        "QueryValidJsonSecret",
    ] {
        assert!(
            !redacted.contains(leaked),
            "AC-M7-425-2: redacted output must not leak {leaked}:\n{redacted}"
        );
    }
    assert!(
        redacted.contains(r#"host = "nas.local""#),
        "AC-M7-425-2: sibling quoted assignment after broken quote must remain intact:\n{redacted}"
    );
    assert!(
        redacted.contains(r#"","ok":true}"#),
        "AC-M7-425-2: JSON wrapper after query secret must remain intact:\n{redacted}"
    );
}
