// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S60: which backend variables count as secrets, and how the shown command and the shell
//! environment of a destination write them (`AC-M6-60-3`, `AC-M6-60-2` (a)).

use kestic_core::destination::generic::EnvVar;
use kestic_core::model::{Destination, DestinationKind};
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::command_kinds::{
    CommandContext, CommandKind, counts_as_secret, shell_environment, show_command,
};
use kestic_test_support::password::{assert_no_secret, strong_password};
use std::path::Path;
use std::process::Command;

const NOTE: &str = "Paste into a new terminal session of its own.";

/// The comment line and the `unset` line every text starts with: the variables of every prefix
/// Kestic clears for any kind or for the flows that change keys, and the restic variables it always removes.
const HEAD: &str = "# Paste into a new terminal session of its own.\n\
    unset -v RESTIC_PASSWORD RESTIC_PASSWORD_FILE RESTIC_REPOSITORY_FILE RESTIC_TLS_CLIENT_CERT \
    RESTIC_CACERT RESTIC_KEY_HINT $(command env | command grep -oE \
    '^(AWS_|RESTIC_AWS_|MINIO_|RESTIC_REST_|B2_|AZURE_|IDENTITY_|MSI_|IMDS_|GOOGLE_|CLOUDSDK_|GCE_|OS_|ST_|RCLONE_|RESTIC_FROM_)[A-Za-z0-9_]*=' \
    | command tr -d =)\n";

fn rest() -> Destination {
    Destination::new(
        "Rest",
        DestinationKind::Rest {
            url: "https://rest.example.org:8000/repo".into(),
            username: Some("alice".into()),
        },
    )
    .expect("rest")
}

fn s3() -> Destination {
    Destination::new(
        "S3",
        DestinationKind::S3 {
            endpoint: "https://s3.example.org".into(),
            bucket: "bucket".into(),
            path: None,
            region: Some("eu-central-1".into()),
        },
    )
    .expect("s3")
}

/// An Azure destination with a plain account name and a secret key, and a variable that an older
/// config saved with «Geheim» switched off although its name marks a secret.
fn generic() -> Destination {
    let mut dest = Destination::new(
        "Azure",
        DestinationKind::Generic {
            url: "azure:container:/repo".into(),
            env: vec![],
        },
    )
    .expect("generic");
    dest.kind = DestinationKind::Generic {
        url: "azure:container:/repo".into(),
        env: vec![
            EnvVar {
                name: "AZURE_ACCOUNT_NAME".into(),
                secret: false,
                value: Some("myaccount".into()),
            },
            EnvVar {
                name: "AZURE_ACCOUNT_KEY".into(),
                secret: true,
                value: None,
            },
            EnvVar {
                name: "AZURE_ACCOUNT_SAS".into(),
                secret: false,
                value: Some(strong_password()),
            },
        ],
    };
    dest
}

/// A REST destination from an older config with `password` in its address.
fn rest_with_login(password: &str) -> Destination {
    let mut dest = rest();
    dest.kind = DestinationKind::Rest {
        url: format!(
            "https://alice:{}@rest.example.org:8000/repo",
            percent_encoded(password)
        ),
        username: None,
    };
    dest
}

/// `text` with every byte outside the unreserved characters of a URL written as `%XX`, as a
/// password stands in the user part of an address.
fn percent_encoded(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// The value the config of `dest` holds for the variable `name`.
fn config_value(dest: &Destination, name: &str) -> String {
    let DestinationKind::Generic { env, .. } = &dest.kind else {
        panic!("not a generic destination");
    };
    env.iter()
        .find(|var| var.name == name)
        .and_then(|var| var.value.clone())
        .expect("value in the config")
}

/// AC-M6-60-3 (b), (c): a value from the config counts as a secret only when the name of its
/// variable holds `KEY`, `SECRET`, `TOKEN`, `PASS`, `SAS` or `CREDENTIAL`.
#[test]
fn ac_m6_60_3_which_variables_count_as_secrets() {
    for name in [
        "RESTIC_REST_USERNAME",
        "AWS_DEFAULT_REGION",
        "AZURE_ACCOUNT_NAME",
        "B2_ACCOUNT_ID",
        "GOOGLE_PROJECT_ID",
        "OS_AUTH_URL",
        "OS_USERNAME",
    ] {
        assert!(!counts_as_secret(name), "(b) {name} is shown in clear text");
    }
    for name in [
        "B2_ACCOUNT_KEY",
        "AWS_SECRET_ACCESS_KEY",
        "GOOGLE_ACCESS_TOKEN",
        "OS_PASSWORD",
        "AZURE_ACCOUNT_SAS",
        "GOOGLE_APPLICATION_CREDENTIALS",
        "rclone_pass",
    ] {
        assert!(counts_as_secret(name), "(c) {name} counts as a secret");
    }
}

/// AC-M6-60-3 (a), (b), (c) and AC-M6-60-2 (a): the shell environment of each kind writes one
/// `export` line per variable; credentials come from `kestic secret get <id> <name>`, plain
/// values stay readable, and a legacy value or a password in the address is replaced.
#[test]
fn ac_m6_60_3_shell_environment_per_kind() {
    let dest = rest();
    let id = dest.id.as_str().to_owned();
    assert_eq!(
        shell_environment(&dest, NOTE),
        format!(
            "{HEAD}export RESTIC_REPOSITORY=rest:https://rest.example.org:8000/repo\n\
             export RESTIC_PASSWORD_COMMAND='kestic secret get {id}'\n\
             export RESTIC_REST_USERNAME=alice\n\
             export RESTIC_REST_PASSWORD=\"$(kestic secret get {id} rest)\"\n"
        ),
        "(a), (b) REST"
    );

    let dest = s3();
    let id = dest.id.as_str().to_owned();
    assert_eq!(
        shell_environment(&dest, NOTE),
        format!(
            "{HEAD}export RESTIC_REPOSITORY=s3:https://s3.example.org/bucket\n\
             export RESTIC_PASSWORD_COMMAND='kestic secret get {id}'\n\
             export AWS_DEFAULT_REGION=eu-central-1\n\
             export AWS_ACCESS_KEY_ID=\"$(kestic secret get {id} s3_access_key)\"\n\
             export AWS_SECRET_ACCESS_KEY=\"$(kestic secret get {id} s3_secret_key)\"\n"
        ),
        "(a), (b) S3"
    );

    let dest = generic();
    let id = dest.id.as_str().to_owned();
    let text = shell_environment(&dest, NOTE);
    assert_no_secret(
        &text,
        &config_value(&dest, "AZURE_ACCOUNT_SAS"),
        "(c) the shell environment holds the legacy value",
    );
    assert!(
        text.contains("export AZURE_ACCOUNT_SAS='<value>'\n"),
        "(c) a legacy value whose name marks a secret is replaced: {text}"
    );
    assert!(
        text.contains(&format!(
            "export AZURE_ACCOUNT_KEY=\"$(kestic secret get {id} env_AZURE_ACCOUNT_KEY)\"\n"
        )),
        "(a) a secret variable from the password store: {text}"
    );
    assert!(
        text.contains("export AZURE_ACCOUNT_NAME=myaccount\n"),
        "(b) a plain value in clear text: {text}"
    );

    let password = strong_password();
    let dest = rest_with_login(&password);
    let text = shell_environment(&dest, NOTE);
    assert_no_secret(
        &text,
        &password,
        "(c) the shell environment holds the password",
    );
    assert!(
        text.contains("rest:https://alice:<password>@rest.example.org:8000/repo"),
        "(c) the password in the address is replaced: {text}"
    );
}

/// AC-M6-60-2 (a): the shell environment writes each variable in the same form as the shown
/// command.
#[test]
fn ac_m6_60_2_a_same_form_as_the_command() {
    let resolved = ResolvedRestic {
        binary: "/usr/bin/restic".into(),
        version: semver::Version::new(0, 18, 0),
    };
    for dest in [rest(), s3(), generic()] {
        let ctx = CommandContext {
            destination: &dest,
            backup: None,
            resolved: &resolved,
            kestic_binary: Path::new("/usr/bin/kestic"),
            state_dir: Path::new("/tmp/state"),
        };
        let command = show_command(CommandKind::Snapshots, &ctx).expect("command");
        let environment = shell_environment(&dest, NOTE);
        let lines: Vec<&str> = environment
            .lines()
            .skip_while(|line| line.starts_with('#') || line.starts_with("unset "))
            .collect();
        assert!(
            lines.iter().all(|line| line.starts_with("export ")),
            "(a) {}: after the comment and unset lines only export lines: {environment}",
            dest.name
        );
        for line in lines.iter().skip(1) {
            let assignment = line.trim_start_matches("export ");
            assert!(
                command.contains(&format!("{assignment} ")),
                "(a) {}: {assignment} also in the command: {command}",
                dest.name
            );
        }
        let names_in_command = command.split(' ').filter_map(|word| {
            let (name, _) = word.split_once('=')?;
            let is_name = !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
            is_name.then_some(name)
        });
        for name in names_in_command {
            assert!(
                lines
                    .iter()
                    .any(|line| line.starts_with(&format!("export {name}="))),
                "(a) {}: {name} from the command also in the environment: {environment}",
                dest.name
            );
        }
        assert!(
            lines[0].starts_with("export RESTIC_REPOSITORY="),
            "(a) {}: the repository first: {environment}",
            dest.name
        );
    }
}

/// AC-M6-60-3 (b) with AC-M6-49-3 (a): a plain value from the config stays readable, but a
/// password inside an address in it is replaced like the one in the repository address.
#[test]
fn ac_m6_60_3_b_password_in_a_plain_address_is_replaced() {
    let password = strong_password();
    let mut dest = generic();
    dest.kind = DestinationKind::Generic {
        url: "swift:container:/repo".into(),
        env: vec![EnvVar {
            name: "OS_AUTH_URL".into(),
            secret: false,
            value: Some(format!(
                "https://alice:{}@keystone.example.org/v3",
                percent_encoded(&password)
            )),
        }],
    };
    let text = shell_environment(&dest, NOTE);
    assert_no_secret(
        &text,
        &password,
        "(b) the shell environment holds the password",
    );
    assert!(
        text.contains("export OS_AUTH_URL='https://alice:<password>@keystone.example.org/v3'\n"),
        "(b) the address stays readable without its password: {text}"
    );
}

/// Runs the shell environment of `first`, then of `second`, in one `bash` with a stub for
/// `kestic`, and returns the exported variables afterwards.
fn exported_after(first: &Destination, second: &Destination) -> String {
    exported_after_in(first, second, "")
}

/// [`exported_after`] with `preamble` (aliases, functions of the user's shell) run first.
fn exported_after_in(first: &Destination, second: &Destination, preamble: &str) -> String {
    let script = format!(
        "{preamble}kestic() {{ echo stub; }}\n{}{}/usr/bin/env\n",
        shell_environment(first, NOTE),
        shell_environment(second, NOTE)
    );
    let out = Command::new("bash")
        .arg("--noprofile")
        .arg("--norc")
        .arg("-c")
        .arg(&script)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .output()
        .expect("bash");
    assert!(out.status.success(), "bash: {out:?}");
    String::from_utf8(out.stdout).expect("utf-8")
}

fn local() -> Destination {
    Destination::new(
        "Local",
        DestinationKind::Local {
            path: "/media/backup/repo".into(),
        },
    )
    .expect("local")
}

/// AC-M6-60-2 (d): the first line is a comment that the text is meant for a new terminal session
/// of its own, for every kind.
#[test]
fn ac_m6_60_2_d_session_comment_first() {
    for dest in [local(), rest(), s3(), generic()] {
        let text = shell_environment(&dest, NOTE);
        assert_eq!(
            text.lines().next(),
            Some("# Paste into a new terminal session of its own."),
            "(d) {}: the comment line first: {text}",
            dest.name
        );
    }
    let text = shell_environment(&local(), "first\nsecond");
    assert_eq!(
        text.lines().next(),
        Some("# first"),
        "(d) a note never adds a line that runs: {text}"
    );
    assert!(!text.contains("second"), "(d) only the first line: {text}");
}

/// AC-M6-60-2 (a): after the text of destination A and then of destination B, none of A's
/// variables with a prefix or name Kestic clears is left, whatever the kinds of A and B.
#[test]
fn ac_m6_60_2_a_a_then_b_leaves_none_of_a() {
    let text = shell_environment(&rest(), NOTE);
    let mut lines = text.lines().skip(1);
    assert!(
        lines.next().is_some_and(|line| line.starts_with("unset ")),
        "(a) unset after the comment: {text}"
    );
    assert!(
        lines.all(|line| line.starts_with("export ")),
        "(a) then only export lines: {text}"
    );

    let env = exported_after(&s3(), &local());
    for name in [
        "AWS_ACCESS_KEY_ID",
        "AWS_SECRET_ACCESS_KEY",
        "AWS_DEFAULT_REGION",
    ] {
        assert!(
            !env.contains(&format!("{name}=")),
            "(a) S3 then Local: A's {name} is gone: {env}"
        );
    }

    let env = exported_after(&rest(), &s3());
    for name in ["RESTIC_REST_USERNAME", "RESTIC_REST_PASSWORD"] {
        assert!(
            !env.contains(&format!("{name}=")),
            "(a) REST then S3: A's {name} is gone: {env}"
        );
    }

    let env = exported_after_in(
        &local(),
        &local(),
        "export RESTIC_PASSWORD=a RESTIC_PASSWORD_FILE=/a RESTIC_REPOSITORY_FILE=/a \
         RESTIC_TLS_CLIENT_CERT=/a RESTIC_CACERT=/a RESTIC_KEY_HINT=a\n",
    );
    for name in [
        "RESTIC_PASSWORD",
        "RESTIC_PASSWORD_FILE",
        "RESTIC_REPOSITORY_FILE",
        "RESTIC_TLS_CLIENT_CERT",
        "RESTIC_CACERT",
        "RESTIC_KEY_HINT",
    ] {
        assert!(
            !env.lines()
                .any(|line| line.starts_with(&format!("{name}="))),
            "(a) {name}, which Kestic always removes, is gone: {env}"
        );
    }

    let mut rest_b = rest();
    rest_b.kind = DestinationKind::Rest {
        url: "https://other.example.org:8000/repo".into(),
        username: None,
    };
    let env = exported_after(&rest(), &rest_b);
    assert!(
        !env.contains("RESTIC_REST_USERNAME="),
        "(a) REST: A's user name is gone: {env}"
    );
    assert!(
        !env.contains("RESTIC_REST_PASSWORD="),
        "(a) REST: A's password is gone: {env}"
    );

    let mut s3_b = s3();
    s3_b.kind = DestinationKind::S3 {
        endpoint: "https://other.example.org".into(),
        bucket: "other".into(),
        path: None,
        region: None,
    };
    let env = exported_after(&s3(), &s3_b);
    assert!(
        !env.contains("AWS_DEFAULT_REGION="),
        "(a) S3: A's region is gone: {env}"
    );

    let mut generic_b = generic();
    generic_b.kind = DestinationKind::Generic {
        url: "azure:other:/repo".into(),
        env: vec![EnvVar {
            name: "AZURE_ACCOUNT_KEY".into(),
            secret: true,
            value: None,
        }],
    };
    let env = exported_after(&generic(), &generic_b);
    assert!(
        !env.contains("AZURE_ACCOUNT_NAME="),
        "(a) generic: A's plain variable is gone: {env}"
    );
    assert!(
        !env.contains("AZURE_ACCOUNT_SAS="),
        "(a) generic: A's legacy variable is gone: {env}"
    );
    assert!(
        env.contains("AZURE_ACCOUNT_KEY=stub"),
        "(a) generic: B's own variable is set: {env}"
    );

    let mut generic_from = generic();
    generic_from.kind = DestinationKind::Generic {
        url: "azure:from:/repo".into(),
        env: vec![
            EnvVar {
                name: "RESTIC_FROM_PASSWORD".into(),
                secret: true,
                value: None,
            },
            EnvVar {
                name: "RESTIC_FROM_REPOSITORY".into(),
                secret: false,
                value: Some("/x".into()),
            },
        ],
    };
    let env = exported_after(&generic_from, &local());
    for name in ["RESTIC_FROM_PASSWORD", "RESTIC_FROM_REPOSITORY"] {
        assert!(
            !env.lines()
                .any(|line| line.starts_with(&format!("{name}="))),
            "(a) generic then Local: A's {name}, which the key flows clear, is gone: {env}"
        );
    }

    let env = exported_after_in(
        &local(),
        &local(),
        "RESTIC_PASSWORD() { :; }\nexport -f RESTIC_PASSWORD\n",
    );
    assert!(
        env.contains("BASH_FUNC_RESTIC_PASSWORD%%="),
        "(a) a shell function named like a cleared variable stays: {env}"
    );

    let env = exported_after_in(
        &rest(),
        &rest_b,
        "shopt -s expand_aliases\nalias grep='grep --color=always'\nalias tr=false\n\
         env() { echo RESTIC_REST_X=1; }\n",
    );
    assert!(
        !env.contains("RESTIC_REST_PASSWORD="),
        "(a) aliases and functions of the user's shell do not stop the unset line: {env}"
    );
}

/// AC-M6-06-11 (c) + AC-M6-06-10 (c): a destination with `password_via_env = true` and
/// `read_only = true` renders `RESTIC_PASSWORD="$(kestic secret get <id>)"` in «Show Command»
/// and `shell_environment` (while unsetting any prior `RESTIC_PASSWORD_COMMAND`), passes
/// `--no-lock` on `CommandKind::Restore` for `read_only = true`, and leaves `RESTIC_PASSWORD`
/// working after switching from a normal destination in a real shell.
#[test]
fn ac_m6_06_11_c_password_via_env_command_and_shell_env() {
    let mut ro_dest = rest();
    ro_dest.read_only = true;
    ro_dest.password_via_env = true;
    let id = ro_dest.id.as_str().to_owned();
    let resolved = ResolvedRestic {
        binary: Path::new("/usr/bin/restic").to_path_buf(),
        version: semver::Version::new(0, 20, 0),
    };
    let ctx = CommandContext {
        destination: &ro_dest,
        backup: None,
        resolved: &resolved,
        kestic_binary: Path::new("/usr/bin/kestic"),
        state_dir: Path::new("/tmp/state"),
    };

    let restore_cmd = show_command(CommandKind::Restore, &ctx).expect("restore command");
    let expected_pw = format!("RESTIC_PASSWORD=\"$(kestic secret get {id})\"");
    assert!(
        restore_cmd.contains(&expected_pw),
        "AC-M6-06-11 (c): Show Command uses RESTIC_PASSWORD helper: {restore_cmd}"
    );
    assert!(
        !restore_cmd.contains("RESTIC_PASSWORD_COMMAND="),
        "AC-M6-06-11 (c): Show Command must not emit RESTIC_PASSWORD_COMMAND: {restore_cmd}"
    );
    assert!(
        restore_cmd.contains("--no-lock"),
        "AC-M6-06-10 (c): read-only restore Show Command includes --no-lock: {restore_cmd}"
    );

    let env_text = shell_environment(&ro_dest, NOTE);
    assert!(
        env_text.contains(&format!("export {expected_pw}\n")),
        "AC-M6-06-11 (c): shell_environment exports RESTIC_PASSWORD helper: {env_text}"
    );
    assert!(
        !env_text.contains("export RESTIC_PASSWORD_COMMAND="),
        "AC-M6-06-11 (c): shell_environment must not export RESTIC_PASSWORD_COMMAND: {env_text}"
    );

    let after_normal = exported_after(&rest(), &ro_dest);
    assert!(
        after_normal.lines().any(|l| l == "RESTIC_PASSWORD=stub"),
        "AC-M6-06-11 (c): RESTIC_PASSWORD is exported after switching from normal destination: {after_normal}"
    );
    assert!(
        !after_normal
            .lines()
            .any(|l| l.starts_with("RESTIC_PASSWORD_COMMAND=")),
        "AC-M6-06-11 (c): prior RESTIC_PASSWORD_COMMAND is unset: {after_normal}"
    );
}
