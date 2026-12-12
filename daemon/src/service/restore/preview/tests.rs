// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn valid_snap() -> String {
    "a".repeat(64)
}

/// AC-M4-05-17 (a) & M4-S05: `check_params` refuses invalid paths (`..`, relative, empty, NUL),
/// non-UTF-8 (`U+FFFD`) selections, `/` as target, and selections exceeding the 512 KiB argument
/// limit with `InvalidInput` before restic ever starts.
#[test]
fn ac_m4_05_17_check_params_refuses_invalid_inputs() {
    let snap = valid_snap();

    for bad in ["/src/../x", "rel/x", "", "/src/a\0b"] {
        let sel_err = check_params(&snap, &[bad.to_string()], None, RestoreOverwrite::Never);
        assert!(
            matches!(sel_err, Err(KesticServiceErr::InvalidInput(_))),
            "AC-M4-05-17 (a) selection {bad:?}: {sel_err:?}"
        );
        let tgt = RestoreTarget::NewFolder {
            dir: bad.to_string(),
        };
        let tgt_err = check_params(
            &snap,
            &["/src/a.txt".to_string()],
            Some(&tgt),
            RestoreOverwrite::Never,
        );
        assert!(
            matches!(tgt_err, Err(KesticServiceErr::InvalidInput(_))),
            "AC-M4-05-17 (a) target {bad:?}: {tgt_err:?}"
        );
    }

    let non_utf8 = check_params(
        &snap,
        &[
            "/src/a.txt".to_string(),
            "/src/bad\u{FFFD}name.txt".to_string(),
        ],
        None,
        RestoreOverwrite::Never,
    );
    assert!(
        matches!(non_utf8, Err(KesticServiceErr::InvalidInput(_))),
        "U+FFFD name refused: {non_utf8:?}"
    );

    for root_target in [
        RestoreTarget::NewFolder { dir: "/".into() },
        RestoreTarget::Original { dir: "/".into() },
    ] {
        let root_err = check_params(
            &snap,
            &["/src/a.txt".to_string()],
            Some(&root_target),
            RestoreOverwrite::Never,
        );
        assert!(
            matches!(root_err, Err(KesticServiceErr::InvalidInput(_))),
            "/ is never a target ({root_target:?}): {root_err:?}"
        );
    }

    let huge: Vec<String> = (0..40_000).map(|i| format!("/src/docs/f{i:05}")).collect();
    let huge_err = check_params(&snap, &huge, None, RestoreOverwrite::Never);
    assert!(
        matches!(huge_err, Err(KesticServiceErr::InvalidInput(_))),
        "over-limit selection refused: {huge_err:?}"
    );
}

/// M4-S05 & AC-M4-05-15: `RestoreContext::with_kestic_dirs` covers config, state, and data dirs;
/// `execute_restore_preview` refuses targets inside Kestic's own folders (`KesticData`),
/// selections reaching Kestic's config folder (`KesticData`), and `NewFolder` targets inside a
/// secondary local repository (`InsideRepository`) — all without running a `restic restore` dry run.
#[test]
fn execute_restore_preview_refuses_kestic_dirs_and_other_local_repos() {
    use kestic_core::clock::FakeClock;
    use kestic_core::provider::check_binary_version;
    use kestic_core::secrets::InMemorySecretStore;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use time::macros::datetime;

    let tmp = tempfile::TempDir::new().expect("tempdir");
    let root = fs::canonicalize(tmp.path()).expect("canonical tempdir");
    let cfg_parent = root.join("cfg");
    let kestic_cfg = cfg_parent.join("kestic");
    let state_dir = root.join("state/kestic");
    let repo_primary = root.join("repo-primary");
    let repo_other = root.join("repo-other");
    for d in [&kestic_cfg, &state_dir, &repo_primary, &repo_other] {
        fs::create_dir_all(d).expect("mkdir");
    }
    fs::write(cfg_parent.join("other.txt"), "other").expect("write other.txt");
    fs::write(kestic_cfg.join("config.toml"), "").expect("write config.toml");

    let snap_id = valid_snap();
    let cfg_parent_str = cfg_parent.to_string_lossy().into_owned();
    let fake_restic = root.join("fake-restic.sh");
    let script = format!(
        r#"#!/bin/sh
case "$*" in
  *"version"*)
    printf '{{"message_type":"version","version":"0.18.0","go_version":"go1.24","go_os":"linux","go_arch":"amd64"}}\n'
    exit 0
    ;;
  *"snapshots"*)
    printf '[{{"id":"{snap_id}","short_id":"aaaaaaaa","time":"2026-12-01T12:00:00Z","paths":["{cfg_parent_str}"],"hostname":"h","username":"u","uid":1000}}]\n'
    exit 0
    ;;
  *" ls "*)
    printf '{{"message_type":"snapshot","struct_type":"snapshot","id":"{snap_id}","short_id":"aaaaaaaa","time":"2026-12-01T12:00:00Z","paths":["{cfg_parent_str}"],"hostname":"h","username":"u","uid":1000}}\n'
    eval "last=\$$#"
    if [ "$last" = "{cfg_parent_str}/other.txt" ]; then
      printf '{{"message_type":"node","struct_type":"node","name":"other.txt","path":"{cfg_parent_str}/other.txt","type":"file","size":5}}\n'
    else
      printf '{{"message_type":"node","struct_type":"node","name":"cfg","path":"{cfg_parent_str}","type":"dir"}}\n'
      printf '{{"message_type":"node","struct_type":"node","name":"other.txt","path":"{cfg_parent_str}/other.txt","type":"file","size":5}}\n'
      printf '{{"message_type":"node","struct_type":"node","name":"kestic","path":"{cfg_parent_str}/kestic","type":"dir"}}\n'
      printf '{{"message_type":"node","struct_type":"node","name":"config.toml","path":"{cfg_parent_str}/kestic/config.toml","type":"file","size":1}}\n'
    fi
    exit 0
    ;;
  *"restore"*)
    echo "unexpected dry run" >&2
    exit 99
    ;;
esac
exit 1
"#
    );
    fs::write(&fake_restic, script).expect("write fake restic");
    fs::set_permissions(&fake_restic, fs::Permissions::from_mode(0o755)).expect("chmod fake");

    let dest_primary = Destination::new("Primary", DestinationKind::Local { path: repo_primary })
        .expect("primary dest");
    let dest_other = Destination::new(
        "Other",
        DestinationKind::Local {
            path: repo_other.clone(),
        },
    )
    .expect("other dest");
    let mut app_cfg = AppConfig::default();
    app_cfg.destinations.push(dest_primary.clone());
    app_cfg.destinations.push(dest_other);

    let config_path = kestic_cfg.join("config.toml");
    let ctx = RestoreContext::from_config(&app_cfg, dest_primary.clone(), TimezoneSpec::System)
        .with_kestic_dirs(&config_path, &state_dir);
    assert!(
        ctx.kestic_dirs.contains(&kestic_cfg),
        "with_kestic_dirs must include config dir"
    );
    assert!(
        ctx.kestic_dirs.contains(&state_dir),
        "with_kestic_dirs must include state dir"
    );
    if let Some(data_dir) = kestic_core::config::default_data_dir() {
        assert!(
            ctx.kestic_dirs.contains(&data_dir),
            "with_kestic_dirs must include default data dir"
        );
    }

    let resolved = check_binary_version(&fake_restic).expect("resolve fake restic");
    let store = InMemorySecretStore::default();
    let clock = FakeClock::new(datetime!(2026-12-01 12:00 UTC));
    let kestic_bin = root.join("kestic-noop");
    let access = SnapshotListAccess {
        destination: &dest_primary,
        resolved: &resolved,
        kestic_binary: &kestic_bin,
        secret_store: &store,
        clock: &clock,
        extra_env: &[],
        runtime_dir: None,
        ssh_config: None,
    };

    let run_preview = |selection: &[String], target: RestoreTarget| {
        let params = check_params(&snap_id, selection, Some(&target), RestoreOverwrite::Never)
            .expect("valid params");
        execute_restore_preview(&access, &ctx, &params, None, 1 << 20).expect("preview")
    };

    // Target inside config dir -> KesticData, no dry run.
    let in_cfg = run_preview(
        &[format!("{cfg_parent_str}/other.txt")],
        RestoreTarget::NewFolder {
            dir: kestic_cfg.join("restored").to_string_lossy().into_owned(),
        },
    );
    assert_eq!(in_cfg.check.code, RestoreTargetCode::KesticData);
    assert!(!in_cfg.dry_run);

    // Target inside state dir -> KesticData, no dry run.
    let in_state = run_preview(
        &[format!("{cfg_parent_str}/other.txt")],
        RestoreTarget::NewFolder {
            dir: state_dir.join("restored").to_string_lossy().into_owned(),
        },
    );
    assert_eq!(in_state.check.code, RestoreTargetCode::KesticData);
    assert!(!in_state.dry_run);

    // Whole-folder restore at cfg_parent reaching kestic/ config dir -> KesticData, no dry run.
    let reaches_cfg = run_preview(
        &[],
        RestoreTarget::Original {
            dir: cfg_parent_str.clone(),
        },
    );
    assert_eq!(reaches_cfg.check.code, RestoreTargetCode::KesticData);
    assert!(!reaches_cfg.dry_run);

    // NewFolder inside a secondary local repository -> InsideRepository, no dry run.
    let in_other_repo = run_preview(
        &[format!("{cfg_parent_str}/other.txt")],
        RestoreTarget::NewFolder {
            dir: repo_other
                .join("restored-here")
                .to_string_lossy()
                .into_owned(),
        },
    );
    assert_eq!(
        in_other_repo.check.code,
        RestoreTargetCode::InsideRepository
    );
    assert!(!in_other_repo.dry_run);
}
