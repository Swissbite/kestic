// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S49a: the text «Befehl anzeigen» shows for every kind of restic call
//! (`AC-M6-49-3`, and the sites built in S49a for `AC-M6-49-1`).

mod common;

use common::ResticRig;
use kestic_core::destination::credentials::{
    SECRET_KIND_REST, SECRET_KIND_S3_ACCESS_KEY, SECRET_KIND_S3_SECRET_KEY,
};
use kestic_core::destination::generic;
use kestic_core::destination::generic::EnvVar;
use kestic_core::model::{Backup, Destination, DestinationKind, Source};
use kestic_core::restic::command_kinds::{CommandContext, CommandKind, show_command};
use kestic_core::secrets::{SecretStore, SecretValue};
use tempfile::TempDir;
use time::macros::datetime;

const REST_PASSWORD: &str = "rest-pw-Zq81xK";
const S3_ACCESS: &str = "AKIAS49ACCESSKEY";
const S3_SECRET: &str = "s3-secret-Vb27mQ";
const GENERIC_SECRET: &str = "generic-secret-Lm93tR";
const URL_PASSWORD: &str = "pw-Url77";
const RCLONE_PASSWORD: &str = "pw-Rc88";
const COMMA_REST_PASSWORD: &str = "pw,Cm42";
const COMMA_RCLONE_PASSWORD: &str = "pw,Rq17";
const QUOTE_REST_PASSWORD: &str = "pw'Qt31";
const TWO_URLS_PASSWORD: &str = "pw-Tw55";
const UNION_PASSWORD: &str = "pw-Un66";
const PLAIN_VALUE: &str = "plain-k3y";
const REPO_PASSWORD: &str = "repo-pw-Hd55wN";

struct Fixture {
    dest: Destination,
    secrets: Vec<(String, String)>,
    names: Vec<&'static str>,
}

/// A destination whose kind was accepted from an older config and would not pass `new` today.
fn legacy(name: &str, kind: DestinationKind) -> Destination {
    let mut dest = Destination::new(
        name,
        DestinationKind::Generic {
            url: "b2:bucket:repo".into(),
            env: vec![],
        },
    )
    .expect("legacy destination");
    dest.kind = kind;
    dest
}

fn destinations() -> Vec<Fixture> {
    let rest = Destination::new(
        "Rest",
        DestinationKind::Rest {
            url: "https://rest.example.org:8000/repo".into(),
            username: Some("alice".into()),
        },
    )
    .expect("rest");
    let s3 = Destination::new(
        "S3",
        DestinationKind::S3 {
            endpoint: "https://s3.example.org".into(),
            bucket: "bucket".into(),
            path: None,
            region: None,
        },
    )
    .expect("s3");
    let generic = Destination::new(
        "Generic",
        DestinationKind::Generic {
            url: "b2:bucket:repo".into(),
            env: vec![EnvVar {
                name: "B2_ACCOUNT_KEY".into(),
                secret: true,
                value: None,
            }],
        },
    )
    .expect("generic");
    // Addresses with a login and a variable whose «Geheim» switch is off are still accepted from
    // an older config; their values must stay out of the text as well.
    let mut rest_login = Destination::new(
        "RestLogin",
        DestinationKind::Rest {
            url: "https://rest.example.org:8000/repo".into(),
            username: None,
        },
    )
    .expect("rest login");
    rest_login.kind = DestinationKind::Rest {
        url: format!("https://alice:{URL_PASSWORD}@rest.example.org:8000/repo"),
        username: None,
    };
    let mut rclone = Destination::new(
        "Rclone",
        DestinationKind::Generic {
            url: "b2:bucket:repo".into(),
            env: vec![EnvVar {
                name: "B2_ACCOUNT_KEY".into(),
                secret: false,
                value: Some(PLAIN_VALUE.into()),
            }],
        },
    )
    .expect("rclone");
    rclone.kind = DestinationKind::Generic {
        url: format!("rclone::webdav,url=https://u:{RCLONE_PASSWORD}@h.example.org:path"),
        env: vec![EnvVar {
            name: "B2_ACCOUNT_KEY".into(),
            secret: false,
            value: Some(PLAIN_VALUE.into()),
        }],
    };
    let comma_rest = legacy(
        "CommaRest",
        DestinationKind::Rest {
            url: format!("https://alice:{COMMA_REST_PASSWORD}@rest.example.org:8000/repo"),
            username: None,
        },
    );
    let comma_rclone = legacy(
        "CommaRclone",
        DestinationKind::Generic {
            url: format!(
                "rclone::webdav,url='https://u:{COMMA_RCLONE_PASSWORD}@h.example.org/dav':path"
            ),
            env: vec![],
        },
    );
    let quote_rest = legacy(
        "QuoteRest",
        DestinationKind::Rest {
            url: format!("https://alice:{QUOTE_REST_PASSWORD}@rest.example.org:8000/repo"),
            username: None,
        },
    );
    let two_urls = legacy(
        "TwoUrls",
        DestinationKind::Generic {
            url: format!(
                "rclone::webdav,url=https://h1,url2=https://b:{TWO_URLS_PASSWORD}@h2.example.org/x:path"
            ),
            env: vec![],
        },
    );
    let union = legacy(
        "Union",
        DestinationKind::Generic {
            url: format!(
                "rclone::union,upstreams='https://u1:pw1@h1 https://u2:{UNION_PASSWORD}@h2',user=me@example.com,x=https://u3:{UNION_PASSWORD}@h3/d:path"
            ),
            env: vec![],
        },
    );
    let generic_kind = generic::secret_kind("B2_ACCOUNT_KEY");
    let fixture =
        |dest: Destination, secrets: Vec<(&str, &str)>, names: Vec<&'static str>| Fixture {
            dest,
            secrets: secrets
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            names,
        };
    vec![
        fixture(rest_login, vec![], vec![]),
        fixture(rclone, vec![], vec![]),
        fixture(comma_rest, vec![], vec![]),
        fixture(quote_rest, vec![], vec![]),
        fixture(two_urls, vec![], vec![]),
        fixture(union, vec![], vec![]),
        fixture(comma_rclone, vec![], vec![]),
        fixture(
            rest,
            vec![(SECRET_KIND_REST, REST_PASSWORD)],
            vec!["RESTIC_REST_PASSWORD"],
        ),
        fixture(
            s3,
            vec![
                (SECRET_KIND_S3_ACCESS_KEY, S3_ACCESS),
                (SECRET_KIND_S3_SECRET_KEY, S3_SECRET),
            ],
            vec!["AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY"],
        ),
        fixture(
            generic,
            vec![(generic_kind.as_str(), GENERIC_SECRET)],
            vec!["B2_ACCOUNT_KEY"],
        ),
    ]
}

/// AC-M6-49-3: no kind of call shows a password or a credential (a); the repository password and
/// every credential of a backend come from `kestic secret get <id>` (b).
#[test]
fn ac_m6_49_3_no_kind_shows_a_secret() {
    let (_label, restic_bin) = common::restic_binaries_latest()
        .into_iter()
        .next()
        .expect("restic binary");
    let dir = TempDir::new().expect("tempdir");
    let rig = ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 12:00:00 UTC));
    let source = TempDir::new().expect("source");
    for Fixture {
        dest,
        secrets,
        names,
    } in destinations()
    {
        rig.store
            .set_secret(
                dest.id.as_str(),
                "repo",
                &SecretValue::from_str_secret(REPO_PASSWORD),
            )
            .expect("repo password");
        for (kind, value) in &secrets {
            rig.store
                .set_secret(
                    dest.id.as_str(),
                    kind.as_str(),
                    &SecretValue::from_str_secret(value),
                )
                .expect("backend secret");
        }
        let backup =
            Backup::new("S49", Source::folder(source.path()), dest.id.clone()).expect("backup");
        let ctx = CommandContext {
            destination: &dest,
            backup: Some(&backup),
            resolved: &rig.resolved,
            kestic_binary: &rig.helper,
            state_dir: &dir.path().join("state"),
        };
        for kind in CommandKind::ALL {
            let text = show_command(kind, &ctx).expect("text");
            let what = format!("{} / {}: {text}", dest.name, kind.name());
            for secret in [
                REPO_PASSWORD,
                REST_PASSWORD,
                S3_ACCESS,
                S3_SECRET,
                GENERIC_SECRET,
                URL_PASSWORD,
                RCLONE_PASSWORD,
                PLAIN_VALUE,
                COMMA_REST_PASSWORD,
                COMMA_RCLONE_PASSWORD,
                "Qt31",
                TWO_URLS_PASSWORD,
                UNION_PASSWORD,
            ] {
                assert!(!text.contains(secret), "(a) no secret value: {what}");
            }
            if kind == CommandKind::Version {
                continue;
            }
            assert!(
                text.contains(&format!("kestic secret get {}", dest.id)),
                "(b) password from the helper: {what}"
            );
            for name in &names {
                assert!(
                    text.contains(name),
                    "(b) the variable {name} appears by name: {what}"
                );
                assert!(
                    text.contains(&format!("{name}=\"$(kestic secret get {} ", dest.id)),
                    "(b) the variable {name} gets its value from the helper: {what}"
                );
            }
        }
    }
}

/// AC-M6-49-1: the sites built in S49a show the call as it runs — the backup's forget plan and
/// removal, and the check of a destination.
#[test]
fn ac_m6_49_1_retention_and_destination_sites_show_the_call() {
    let (_label, restic_bin) = common::restic_binaries_latest()
        .into_iter()
        .next()
        .expect("restic binary");
    let dir = TempDir::new().expect("tempdir");
    let rig = ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 12:00:00 UTC));
    let (dest, _pw) = rig.local_repo("Local", &dir.path().join("repo"));
    let source = TempDir::new().expect("source");
    let backup =
        Backup::new("S49", Source::folder(source.path()), dest.id.clone()).expect("backup");
    let ctx = CommandContext {
        destination: &dest,
        backup: Some(&backup),
        resolved: &rig.resolved,
        kestic_binary: &rig.helper,
        state_dir: &dir.path().join("state"),
    };
    let plan = show_command(CommandKind::ForgetPlan, &ctx).expect("plan");
    assert!(plan.contains(" forget "), "(a) forget plan: {plan}");
    assert!(plan.contains("--dry-run"), "(b) plan is a dry run: {plan}");
    let remove = show_command(CommandKind::ForgetSnapshots, &ctx).expect("remove");
    assert!(remove.contains(" forget "), "(c) removal forgets: {remove}");
    assert!(
        remove.contains("<snapshot-id>"),
        "(d) removal names the snapshots: {remove}"
    );
    assert!(
        !remove.contains("--dry-run"),
        "(e) removal is not a dry run: {remove}"
    );
    let check = show_command(CommandKind::CatConfig, &ctx).expect("cat config");
    assert!(
        check.contains(" cat --no-lock config"),
        "(f) destination check: {check}"
    );
}
