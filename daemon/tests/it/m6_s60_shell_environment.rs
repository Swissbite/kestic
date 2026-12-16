// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S60 against the headless keyring on a private session bus, a local `rest-server` with a
//! login and `rclone serve s3`, with restic 0.18.0 and the current version: the shown command
//! and the shell environment of a destination run in `bash` as copied, and contain no secret;
//! `kestic secret get` with `--help`, an unknown name and a name without a saved secret.

use crate::common;
use common::VersionDependent;

use common::{
    find_kestic_binary, isolated_secret_store, restic_binaries_all, run_isolated_test_with_keyring,
};
use kestic_core::destination::credentials::{SECRET_KIND_REST, SECRET_KIND_S3_ACCESS_KEY};
use kestic_core::model::{Destination, DestinationId, DestinationKind};
use kestic_core::provider::check_binary_version;
use kestic_core::restic::command_kinds::{
    CommandContext, CommandKind, shell_environment, show_command,
};
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_test_support::password::{assert_no_secret, s3_key, strong_password};
use kestic_test_support::s3_server::S3ServerGuard;
use kestic_test_support::tools::{RestServerGuard, free_loopback_port};
use std::env;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

/// Runs `script` in `bash` with the test-harness `kestic` first in `PATH` and no restic or
/// backend variable from the test's own environment.
fn bash(script: &str) -> Output {
    let kestic_dir = find_kestic_binary()
        .parent()
        .expect("kestic folder")
        .to_path_buf();
    let mut path = vec![kestic_dir];
    path.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    let mut cmd = Command::new("bash");
    cmd.arg("-c")
        .arg(script)
        .env("PATH", env::join_paths(path).expect("PATH"));
    for (name, _) in env::vars_os() {
        let name = name.to_string_lossy();
        if (name.starts_with("RESTIC_") && name != "RESTIC_CACHE_DIR") || name.starts_with("AWS_") {
            cmd.env_remove(name.as_ref());
        }
    }
    cmd.output().expect("run bash")
}

fn assert_success(out: &Output, what: &str) {
    assert!(
        out.status.success(),
        "{what} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The number of snapshots in the JSON output of `restic snapshots --json`.
fn snapshot_count(out: &Output, what: &str) -> usize {
    let list: Vec<serde_json::Value> =
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{what}: no JSON ({e})"));
    list.len()
}

/// A destination with its secrets saved in the keyring.
struct Saved {
    dest: Destination,
    secrets: Vec<String>,
}

fn save(dest: Destination, backend: &[(SecretKind, &str)]) -> Saved {
    let store = isolated_secret_store();
    let repo_password = strong_password();
    store
        .set_secret(
            &dest.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret(&repo_password),
        )
        .expect("repository password");
    let mut secrets = vec![repo_password];
    for (kind, value) in backend {
        store
            .set_secret(&dest.id, kind, &SecretValue::from_str_secret(*value))
            .expect("backend secret");
        secrets.push((*value).to_string());
    }
    Saved { dest, secrets }
}

/// Asserts that `text` holds no form of `secret`: every form [`assert_no_secret`] knows for a
/// generated password, the plain text for an S3 key, which carries no marker.
fn assert_none_of(text: &str, secret: &str, what: &str) {
    if secret.chars().all(char::is_alphanumeric) {
        assert!(!text.contains(secret), "{what} contains an S3 key");
    } else {
        assert_no_secret(text, secret, what);
    }
}

/// AC-M6-60-1 and AC-M6-60-2 (b), (c) for one destination and one restic: `init` and
/// `snapshots` as shown, then a backup and `restic snapshots` in a shell with the copied
/// environment.
fn run_as_copied(saved: &Saved, restic: &Path, source: &Path, what: &str) {
    let resolved = check_binary_version(restic).expect("restic version");
    let kestic = find_kestic_binary();
    let state = source.with_extension("state");
    let ctx = CommandContext {
        destination: &saved.dest,
        backup: None,
        resolved: &resolved,
        kestic_binary: &kestic,
        state_dir: &state,
    };
    let init = show_command(CommandKind::Init, &ctx).expect("init command");
    let snapshots = show_command(CommandKind::Snapshots, &ctx).expect("snapshots command");
    let environment =
        shell_environment(&saved.dest, "Paste into a new terminal session of its own.");
    for secret in &saved.secrets {
        assert_none_of(&init, secret, &format!("AC-M6-60-1 (c) {what}: init"));
        assert_none_of(
            &snapshots,
            secret,
            &format!("AC-M6-60-1 (c) {what}: snapshots"),
        );
        assert_none_of(&environment, secret, &format!("AC-M6-60-2 (c) {what}"));
    }

    assert_success(&bash(&init), &format!("AC-M6-60-1 (a) {what}: {init}"));
    let backup = format!(
        "{environment}'{}' backup --quiet '{}'",
        restic.display(),
        source.display()
    );
    assert_success(&bash(&backup), &format!("AC-M6-60-2 (b) {what}: backup"));
    let listed = bash(&snapshots);
    assert_success(&listed, &format!("AC-M6-60-1 (b) {what}: {snapshots}"));
    assert_eq!(
        snapshot_count(&listed, what),
        1,
        "AC-M6-60-1 (b) {what}: the shown command lists the snapshot"
    );
    let listed = bash(&format!(
        "{environment}'{}' snapshots --json",
        restic.display()
    ));
    assert_success(&listed, &format!("AC-M6-60-2 (b) {what}: snapshots"));
    assert_eq!(
        snapshot_count(&listed, what),
        1,
        "AC-M6-60-2 (b) {what}: the shell environment lists the snapshot"
    );
}

/// AC-M6-60-1 (a), (b), (c) and AC-M6-60-2 (b), (c): a REST destination with a login and an S3
/// destination, with restic 0.18.0 and the current version.
#[test]
fn ac_m6_60_1_and_2_commands_and_environment_run_as_copied() {
    run_isolated_test_with_keyring(
        "ac_m6_60_1_and_2_commands_and_environment_run_as_copied",
        "KESTIC_M6_60_1_INNER",
        |root| {
            let source = root.join("source");
            fs::create_dir_all(&source).expect("source");
            fs::write(source.join("note.txt"), "S60").expect("file");
            for (label, restic) in
                restic_binaries_all(VersionDependent::AcceptanceCriterion("AC-M6-60-1"))
            {
                let rest_password = strong_password();
                let rest = RestServerGuard::start_on_port(
                    &root.join(format!("rest-{label}")),
                    free_loopback_port(),
                    Some(("alice", &rest_password)),
                );
                let dest = Destination::new(
                    "Rest",
                    DestinationKind::Rest {
                        url: rest.url,
                        username: Some("alice".into()),
                    },
                )
                .expect("REST destination");
                let saved = save(dest, &[(SecretKind::Rest, &rest_password)]);
                run_as_copied(&saved, &restic, &source, &format!("REST, restic {label}"));

                let s3 = S3ServerGuard::start(&root.join(format!("s3-{label}")), "bucket");
                let dest = Destination::new(
                    "S3",
                    DestinationKind::S3 {
                        endpoint: s3.endpoint.clone(),
                        bucket: "bucket".into(),
                        path: Some("repo".into()),
                        region: Some("us-east-1".into()),
                    },
                )
                .expect("S3 destination");
                let saved = save(
                    dest,
                    &[
                        (SecretKind::S3AccessKey, &s3.access_key),
                        (SecretKind::S3SecretKey, &s3.secret_key),
                    ],
                );
                run_as_copied(&saved, &restic, &source, &format!("S3, restic {label}"));
            }
        },
    );
}

fn kestic(args: &[&str]) -> Output {
    Command::new(find_kestic_binary())
        .args(args)
        .env_remove("LC_ALL")
        .env_remove("LC_MESSAGES")
        .env("LANG", "en_US.UTF-8")
        .env("LANGUAGE", "en")
        .env("QT_QPA_PLATFORM", "offscreen")
        .output()
        .expect("run kestic")
}

/// AC-M6-60-4 (a), (b), (c): `kestic secret get --help` names the call, the names and the exit
/// codes; an unknown name ends with exit 2 and a message; a known name without a saved secret
/// with exit 1; neither prints anything on stdout.
#[test]
fn ac_m6_60_4_secret_get_help_and_names() {
    run_isolated_test_with_keyring(
        "ac_m6_60_4_secret_get_help_and_names",
        "KESTIC_M6_60_4_INNER",
        |_root| {
            let store = isolated_secret_store();
            let dest_id = DestinationId::parse("k7m2q3xa").expect("dest id");
            store
                .set_secret(
                    &dest_id,
                    &SecretKind::Repo,
                    &SecretValue::from_str_secret(strong_password()),
                )
                .expect("repository password");

            let help = kestic(&["secret", "get", "--help"]);
            let text = String::from_utf8_lossy(&help.stdout);
            assert_eq!(help.status.code(), Some(0), "(a) exit code");
            assert!(
                text.contains("kestic secret get <destination-id> [<name>]"),
                "(a) the call: {text}"
            );
            for name in [
                "repo",
                "rest",
                "s3_access_key",
                "s3_secret_key",
                "env_<VARIABLE>",
            ] {
                assert!(
                    text.lines()
                        .any(|line| line.starts_with(&format!("  {name} "))),
                    "(a) the name {name} on its own line: {text}"
                );
            }
            assert!(text.contains("Exit codes:"), "(a) the exit codes: {text}");
            for code in ["  0  ", "  1  ", "  2  "] {
                assert!(text.contains(code), "(a) exit code {code}: {text}");
            }

            let unknown = kestic(&["secret", "get", dest_id.as_str(), "password"]);
            let message = String::from_utf8_lossy(&unknown.stderr);
            assert_eq!(unknown.status.code(), Some(2), "(b) exit code");
            assert!(unknown.stdout.is_empty(), "(b) nothing on stdout");
            assert!(
                message.contains("Unknown secret name ‘password’."),
                "(b) the name: {message}"
            );
            assert!(
                message.contains("kestic secret get <destination-id> [<name>]"),
                "(b) the call: {message}"
            );

            let missing = kestic(&["secret", "get", dest_id.as_str(), SECRET_KIND_REST]);
            assert_eq!(missing.status.code(), Some(1), "(c) exit code");
            assert!(missing.stdout.is_empty(), "(c) nothing on stdout");
        },
    );
}

/// AC-M6-60-4 (c) with NFR-02: with the repository password and the REST password saved for two
/// destinations A and B, `kestic secret get` prints exactly the asked secret of the asked
/// destination and nothing of the other one; a name saved only for B ends with exit 1 for A.
#[test]
fn ac_m6_60_4_secret_get_per_destination() {
    run_isolated_test_with_keyring(
        "ac_m6_60_4_secret_get_per_destination",
        "KESTIC_M6_60_4_PER_DESTINATION_INNER",
        |_root| {
            let store = isolated_secret_store();
            let a = DestinationId::parse("a3n2w2pe").expect("dest id a");
            let b = DestinationId::parse("b5r2t6yq").expect("dest id b");
            let a_repo = strong_password();
            let a_rest = strong_password();
            let b_repo = strong_password();
            let b_rest = strong_password();
            let b_key = s3_key(20);
            for (id, kind, value) in [
                (&a, SecretKind::Repo, &a_repo),
                (&a, SecretKind::Rest, &a_rest),
                (&b, SecretKind::Repo, &b_repo),
                (&b, SecretKind::Rest, &b_rest),
                (&b, SecretKind::S3AccessKey, &b_key),
            ] {
                store
                    .set_secret(id, &kind, &SecretValue::from_str_secret(value))
                    .expect("save secret");
            }

            let repo = kestic(&["secret", "get", a.as_str()]);
            assert_eq!(
                repo.status.code(),
                Some(0),
                "A's repository password: exit code"
            );
            assert!(
                repo.stdout == a_repo.as_bytes(),
                "A's repository password: stdout is not exactly that password"
            );

            let rest = kestic(&["secret", "get", b.as_str(), SECRET_KIND_REST]);
            let text = String::from_utf8_lossy(&rest.stdout);
            assert_eq!(rest.status.code(), Some(0), "B's REST password: exit code");
            assert!(
                rest.stdout == b_rest.as_bytes(),
                "B's REST password: stdout is not exactly that password"
            );
            assert_no_secret(
                &text,
                &a_repo,
                "B's REST password holds A's repository password",
            );
            assert_no_secret(&text, &a_rest, "B's REST password holds A's REST password");

            let only_b = kestic(&["secret", "get", a.as_str(), SECRET_KIND_S3_ACCESS_KEY]);
            assert_eq!(
                only_b.status.code(),
                Some(1),
                "(c) a name saved only for B: exit code for A"
            );
            assert!(
                only_b.stdout.is_empty(),
                "(c) a name saved only for B: nothing on stdout for A"
            );
        },
    );
}
