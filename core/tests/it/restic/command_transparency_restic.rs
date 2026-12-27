// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S49a: the text «Befehl anzeigen» shows for every kind of restic call
//! (`AC-M6-49-3`, and the sites built in S49a for `AC-M6-49-1`).

use crate::common;

use common::ResticRig;
use kestic_core::destination::credentials::{
    SECRET_KIND_REST, SECRET_KIND_S3_ACCESS_KEY, SECRET_KIND_S3_SECRET_KEY,
};
use kestic_core::destination::generic;
use kestic_core::destination::generic::EnvVar;
use kestic_core::model::{Backup, Destination, DestinationKind, ExcludeRules, Source};
use kestic_core::restic::command_kinds::{
    COMMAND_SITES, CommandContext, CommandKind, show_command, show_restore_commands,
};
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_i18n::codes::RestoreOverwrite;
use std::collections::HashSet;
use std::path::Path;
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
                &dest.id,
                &SecretKind::Repo,
                &SecretValue::from_str_secret(REPO_PASSWORD),
            )
            .expect("repo password");
        for (kind, value) in &secrets {
            let parsed_kind = SecretKind::parse(kind).expect("valid secret kind");
            rig.store
                .set_secret(&dest.id, &parsed_kind, &SecretValue::from_str_secret(value))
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
    assert!(
        plan.contains("--dry-run --no-lock"),
        "(b) plan is a dry run without lock: {plan}"
    );
    assert!(
        !plan.contains("<snapshot-id>"),
        "(b2) plan does not remove snapshots: {plan}"
    );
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

/// AC-M6-49-1: the remaining sites built in S49b show the exact restic calls — maintenance
/// (`prune`, `prune_dry_run`, `check`), `restore` and its preview (`restore_dry_run`,
/// `ls_recursive`), wizard `init`, read-only pages (`snapshots`, `ls`, `find`, `diff`), settings
/// `version`, and lock handling (`list_locks`, `cat_lock`, `unlock`).
#[test]
fn ac_m6_49_1_remaining_sites_show_the_call() {
    let (_label, restic_bin) = common::restic_binaries_latest()
        .into_iter()
        .next()
        .expect("restic binary");
    let dir = TempDir::new().expect("tempdir");
    let rig = ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 12:00:00 UTC));
    let (dest, _pw) = rig.local_repo("Local", &dir.path().join("repo"));
    let ctx = CommandContext {
        destination: &dest,
        backup: None,
        resolved: &rig.resolved,
        kestic_binary: &rig.helper,
        state_dir: &dir.path().join("state"),
    };

    let prune = show_command(CommandKind::Prune, &ctx).expect("prune");
    assert!(prune.contains(" prune"), "(a) prune: {prune}");
    assert!(
        !prune.contains("--dry-run"),
        "(a) prune not dry-run: {prune}"
    );

    let prune_dry = show_command(CommandKind::PruneDryRun, &ctx).expect("prune_dry_run");
    assert!(
        prune_dry.contains(" prune "),
        "(b) prune dry-run: {prune_dry}"
    );
    assert!(
        prune_dry.contains("--dry-run"),
        "(b) prune dry-run flag: {prune_dry}"
    );

    let check = show_command(CommandKind::Check, &ctx).expect("check");
    assert!(check.contains(" check"), "(c) check: {check}");

    let restore = show_command(CommandKind::Restore, &ctx).expect("restore");
    assert!(restore.contains(" restore "), "(d) restore: {restore}");
    assert!(
        !restore.contains("--dry-run"),
        "(d) restore not dry-run: {restore}"
    );

    let restore_dry = show_command(CommandKind::RestoreDryRun, &ctx).expect("restore_dry_run");
    assert!(
        restore_dry.contains(" restore "),
        "(e) restore dry-run: {restore_dry}"
    );
    assert!(
        restore_dry.contains("--dry-run"),
        "(e) restore dry-run flag: {restore_dry}"
    );

    let ls_rec = show_command(CommandKind::LsRecursive, &ctx).expect("ls_recursive");
    assert!(ls_rec.contains(" ls "), "(f) ls_recursive: {ls_rec}");
    assert!(
        ls_rec.contains("--recursive"),
        "(f) ls_recursive flag: {ls_rec}"
    );

    let init = show_command(CommandKind::Init, &ctx).expect("init");
    assert!(init.contains(" init"), "(g) init: {init}");

    let snapshots = show_command(CommandKind::Snapshots, &ctx).expect("snapshots");
    assert!(
        snapshots.contains(" snapshots"),
        "(h) snapshots: {snapshots}"
    );

    let ls = show_command(CommandKind::Ls, &ctx).expect("ls");
    assert!(ls.contains(" ls "), "(i) ls: {ls}");

    let find = show_command(CommandKind::Find, &ctx).expect("find");
    assert!(find.contains(" find "), "(j) find: {find}");

    let diff = show_command(CommandKind::Diff, &ctx).expect("diff");
    assert!(diff.contains(" diff "), "(k) diff: {diff}");

    let version = show_command(CommandKind::Version, &ctx).expect("version");
    assert!(
        version.contains(" version --json"),
        "(l) version: {version}"
    );

    let list_locks = show_command(CommandKind::ListLocks, &ctx).expect("list_locks");
    assert!(
        list_locks.contains(" list locks"),
        "(m) list locks: {list_locks}"
    );

    let cat_lock = show_command(CommandKind::CatLock, &ctx).expect("cat_lock");
    assert!(cat_lock.contains(" cat lock "), "(n) cat lock: {cat_lock}");

    let unlock = show_command(CommandKind::Unlock, &ctx).expect("unlock");
    assert!(unlock.contains(" unlock"), "(o) unlock: {unlock}");

    let key_list = show_command(CommandKind::KeyList, &ctx).expect("key_list");
    assert!(key_list.contains(" key list "), "(p) key_list: {key_list}");

    let key_remove = show_command(CommandKind::KeyRemove, &ctx).expect("key_remove");
    assert!(
        key_remove.contains(" key remove "),
        "(q) key_remove: {key_remove}"
    );

    let tag = show_command(CommandKind::Tag, &ctx).expect("tag");
    assert!(tag.contains(" tag "), "(r) tag: {tag}");

    let dump = show_command(CommandKind::Dump, &ctx).expect("dump");
    assert!(dump.contains(" dump "), "(s) dump: {dump}");

    let meta_backup = show_command(CommandKind::MetaBackup, &ctx).expect("meta_backup");
    assert!(
        meta_backup.contains(" backup --stdin "),
        "(t) meta_backup: {meta_backup}"
    );

    let meta_forget = show_command(CommandKind::MetaForget, &ctx).expect("meta_forget");
    assert!(
        meta_forget.contains(" forget --tag 'kestic-meta:<backup-id>'")
            && meta_forget.contains("--keep-last 10"),
        "(u) meta_forget: {meta_forget}"
    );
}

/// AC-M6-49-1: `key_add` shows `restic key add --new-password-file <password-file>` without
/// secrets, and `version` shows `restic version --json`.
#[test]
fn ac_m6_49_1_key_add_and_version_show_command() {
    let (_label, restic_bin) = common::restic_binaries_latest()
        .into_iter()
        .next()
        .expect("restic binary");
    let dir = TempDir::new().expect("tempdir");
    let rig = ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 12:00:00 UTC));
    let (dest, pw) = rig.local_repo("Local", &dir.path().join("repo"));
    let ctx = CommandContext {
        destination: &dest,
        backup: None,
        resolved: &rig.resolved,
        kestic_binary: &rig.helper,
        state_dir: &dir.path().join("state"),
    };
    let key_add = show_command(CommandKind::KeyAdd, &ctx).expect("key add");
    assert!(
        key_add.contains(" key add "),
        "(a) key add subcommand: {key_add}"
    );
    assert!(
        key_add.contains("--new-password-file '<password-file>'"),
        "(b) key add uses placeholder for new password file: {key_add}"
    );
    assert!(
        !key_add.contains(&pw),
        "(c) key add leaks no password: {key_add}"
    );
    let version = show_command(CommandKind::Version, &ctx).expect("version");
    assert!(
        version.contains(" version --json"),
        "(d) version: {version}"
    );
}

/// AC-M6-49-1: backup-scoped `snapshots` includes `--tag`, `show_restore_commands` reflects
/// the chosen overwrite mode and both preview dry-runs, and `show_command(Backup)` writes no
/// orphaned exclude file to `state_dir`.
#[test]
fn ac_m6_49_1_snapshots_tag_restore_overwrite_and_no_exclude_write() {
    let (_label, restic_bin) = common::restic_binaries_latest()
        .into_iter()
        .next()
        .expect("restic binary");
    let dir = TempDir::new().expect("tempdir");
    let rig = ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 12:00:00 UTC));
    let (dest, _pw) = rig.local_repo("Local", &dir.path().join("repo"));
    let source = TempDir::new().expect("source");
    let mut backup =
        Backup::new("S49", Source::folder(source.path()), dest.id.clone()).expect("backup");
    backup.excludes = ExcludeRules::from_text("{*.tmp,*.bak}");
    let state_dir = dir.path().join("state");
    let ctx = CommandContext {
        destination: &dest,
        backup: Some(&backup),
        resolved: &rig.resolved,
        kestic_binary: &rig.helper,
        state_dir: &state_dir,
    };

    let snaps = show_command(CommandKind::Snapshots, &ctx).expect("snapshots");
    assert!(
        snaps.contains(&format!("--tag {}", backup.tag())),
        "(a) backup-scoped snapshots includes tag: {snaps}"
    );

    let always = show_restore_commands(&ctx, RestoreOverwrite::Always, true);
    assert!(
        always.contains("--overwrite always"),
        "(b) restore always includes --overwrite always: {always}"
    );
    assert!(
        !always.contains("--overwrite never"),
        "(b) restore always omits --overwrite never: {always}"
    );

    let if_newer = show_restore_commands(&ctx, RestoreOverwrite::IfNewer, true);
    assert!(
        if_newer.contains("--overwrite if-newer") && if_newer.contains("--overwrite always"),
        "(c) restore if-newer preview includes both dry-runs: {if_newer}"
    );

    let backup_cmd = show_command(CommandKind::Backup, &ctx).expect("backup");
    assert!(
        backup_cmd.contains("--exclude-file"),
        "(d) backup command includes --exclude-file: {backup_cmd}"
    );
    assert!(
        !state_dir.join("excludes").exists(),
        "(d) show_command must not create state_dir/excludes"
    );
}

/// AC-M6-49-2: every `CommandKind` in `core` has >= 1 site in `COMMAND_SITES` and `gui/src/`
/// offering «Show Command», with no exemptions.
#[test]
fn ac_m6_49_2_every_command_kind_has_a_site() {
    let covered: HashSet<CommandKind> = COMMAND_SITES.iter().map(|s| s.kind).collect();
    for kind in CommandKind::ALL {
        assert!(
            covered.contains(&kind),
            "(a) CommandKind::{} has no UI site in COMMAND_SITES",
            kind.name()
        );
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root");
    let gui_src = root.join("gui/src");
    for site in COMMAND_SITES {
        let qml_path = gui_src.join(site.qml_file);
        let qml = std::fs::read_to_string(&qml_path).unwrap_or_else(|e| {
            panic!("(a) missing QML file {}: {e}", qml_path.display());
        });
        let needle = format!("objectName: \"{}\"", site.action_object_name);
        assert!(
            qml.contains(&needle),
            "(a) {} does not contain `{needle}` for CommandKind::{}",
            site.qml_file,
            site.kind.name()
        );
    }
    let mut qml_sources = Vec::new();
    let mut dirs = vec![gui_src];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("read gui/src dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().and_then(|e| e.to_str()) == Some("qml") {
                qml_sources.push((
                    path.to_string_lossy().into_owned(),
                    std::fs::read_to_string(&path).expect("read qml"),
                ));
            }
        }
    }
    let mut referenced_kinds = std::collections::BTreeSet::new();
    for (_, src) in &qml_sources {
        for fn_name in ["getCommandText(", "getWizardCommandText("] {
            let mut rest = src.as_str();
            while let Some(pos) = rest.find(fn_name) {
                rest = &rest[pos + fn_name.len()..];
                // Scan the first argument (up to the top-level `,` separating arg 1 from arg 2).
                let mut in_quotes = false;
                let mut quote_start = 0;
                for (i, ch) in rest.char_indices() {
                    if ch == '"' {
                        if in_quotes {
                            let arg = &rest[quote_start..i];
                            for token in arg.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                                referenced_kinds.insert(token.to_owned());
                            }
                            in_quotes = false;
                        } else {
                            in_quotes = true;
                            quote_start = i + 1;
                        }
                    } else if !in_quotes && ch == ',' {
                        break;
                    }
                }
            }
        }
    }
    // `getBackupTransparentCommand` covers Backup, ForgetPlan, ForgetSnapshots (S49a);
    // `getRetentionCommandText` covers ForgetPlan only (dry-run preview).
    let has_backup_cmd = qml_sources
        .iter()
        .any(|(_, src)| src.contains("getBackupTransparentCommand("));
    let has_retention_cmd = qml_sources
        .iter()
        .any(|(_, src)| src.contains("getRetentionCommandText("));
    let has_dry_run_prop = qml_sources
        .iter()
        .any(|(_, src)| src.contains("dryRunResult.transparent_command"));
    let has_restore_cmd = qml_sources
        .iter()
        .any(|(_, src)| src.contains("getRestoreCommandText("));

    let mut missing = Vec::new();
    for kind in CommandKind::ALL {
        let covered = match kind {
            CommandKind::Backup => has_backup_cmd || referenced_kinds.contains(kind.name()),
            CommandKind::BackupDryRun => has_dry_run_prop || referenced_kinds.contains(kind.name()),
            CommandKind::ForgetPlan => {
                has_backup_cmd || has_retention_cmd || referenced_kinds.contains(kind.name())
            }
            CommandKind::ForgetSnapshots => {
                has_backup_cmd || referenced_kinds.contains(kind.name())
            }
            CommandKind::Restore | CommandKind::RestoreDryRun | CommandKind::LsRecursive => {
                has_restore_cmd || referenced_kinds.contains(kind.name())
            }
            _ => referenced_kinds.contains(kind.name()),
        };
        if !covered {
            missing.push(kind.name());
        }
    }
    assert!(
        missing.is_empty(),
        "AC-M6-49-2 (a): every CommandKind must have >= 1 Show Command site in gui/src/, missing: {missing:?}"
    );
}
