// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_core::config::AppConfig;

#[test]
fn ac_m6_49_1_wizard_command_texts_preserves_braced_excludes_and_one_file_system() {
    let config = AppConfig::default();
    let resolved = resolved_from_report("/usr/bin/restic", "0.18.0").expect("resolved restic");
    let fields = r#"{"kind":"local","name":"Wiz","location":"/tmp/wiz-repo"}"#;
    let braced = WizardBackupDraft {
        name: "Docs".into(),
        source_path: "/tmp/src".into(),
        excludes_input: "{*.tmp,*.bak}".into(),
        excludes_is_json: false,
        one_file_system: false,
    };
    let cmd = wizard_command_texts_for(
        &config,
        &resolved,
        &[CommandKind::Backup],
        "",
        fields,
        &braced,
    );
    assert!(
        cmd.contains("--exclude-file"),
        "(a) braced exclude pattern must not be dropped: {cmd}"
    );
    assert!(
        !cmd.contains("--one-file-system"),
        "(b) unchecked one_file_system must not emit --one-file-system: {cmd}"
    );

    let json_draft = WizardBackupDraft {
        name: "Docs".into(),
        source_path: "/tmp/src".into(),
        excludes_input: r#"{"lines":[],"one_file_system":false}"#.into(),
        excludes_is_json: true,
        one_file_system: false,
    };
    let cmd_json = wizard_command_texts_for(
        &config,
        &resolved,
        &[CommandKind::Backup],
        "",
        fields,
        &json_draft,
    );
    assert!(
        !cmd_json.contains("--one-file-system"),
        "(c) JSON excludes with one_file_system: false must not emit --one-file-system: {cmd_json}"
    );
}

#[test]
fn ac_m6_49_1_retention_command_shows_only_dry_run_forget_plan() {
    use kestic_core::model::{Destination, DestinationKind, KeepCount};

    let mut config = AppConfig::default();
    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: PathBuf::from("/tmp/ret-repo"),
        },
    )
    .expect("local destination");
    let dest_id = dest.id.clone();
    config.destinations.push(dest);

    let mut backup =
        Backup::new("Docs", Source::folder(PathBuf::from("/tmp/src")), dest_id).expect("backup");
    let backup_id = backup.id.as_str().to_string();
    backup.retention = RetentionPolicy {
        keep_daily: Some(KeepCount::Count(7)),
        ..RetentionPolicy::default()
    };
    config.backups.push(backup);

    let resolved = resolved_from_report("/usr/bin/restic", "0.18.0").expect("resolved restic");
    let draft_retention = RetentionPolicy {
        keep_last: Some(KeepCount::Count(2)),
        keep_daily: Some(KeepCount::Count(3)),
        ..RetentionPolicy::default()
    };

    let cmd = render_command_texts(
        &config,
        &resolved,
        &RETENTION_COMMAND_KINDS,
        Some(&backup_id),
        None,
        Some(draft_retention),
        &std::collections::HashSet::new(),
    );
    assert!(
        cmd.contains(" forget "),
        "(a) retention command must show forget plan: {cmd}"
    );
    assert!(
        cmd.contains("--dry-run --no-lock"),
        "(b) retention command must be dry-run without lock: {cmd}"
    );
    assert!(
        cmd.contains("--keep-last 2")
            && cmd.contains("--keep-daily 3")
            && !cmd.contains("--keep-daily 7"),
        "(b2) retention command must reflect draft policy rather than saved policy: {cmd}"
    );
    assert!(
        !cmd.contains("<snapshot-id>"),
        "(c) retention command must not show destructive forget <snapshot-id>: {cmd}"
    );
    assert_eq!(
        cmd.lines().count(),
        1,
        "(d) retention command must be a single line: {cmd}"
    );
}

#[test]
fn ac_m6_49_1_backup_transparent_command_includes_backup_plan_and_forget_snapshots() {
    use kestic_core::model::{Destination, DestinationKind, KeepCount};

    let mut config = AppConfig::default();
    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: PathBuf::from("/tmp/bak-repo"),
        },
    )
    .expect("local destination");
    let dest_id = dest.id.clone();
    config.destinations.push(dest);

    let mut backup =
        Backup::new("Docs", Source::folder(PathBuf::from("/tmp/src")), dest_id).expect("backup");
    let backup_id = backup.id.as_str().to_string();
    backup.retention = RetentionPolicy {
        keep_daily: Some(KeepCount::Count(7)),
        ..RetentionPolicy::default()
    };
    config.backups.push(backup);

    let resolved = resolved_from_report("/usr/bin/restic", "0.18.0").expect("resolved restic");
    let cmd = render_command_texts(
        &config,
        &resolved,
        &BACKUP_TRANSPARENT_COMMAND_KINDS,
        Some(&backup_id),
        None,
        None,
        &std::collections::HashSet::new(),
    );
    let lines: Vec<&str> = cmd.lines().collect();
    assert_eq!(
        lines.len(),
        3,
        "(a) backup transparent command must emit 3 lines (backup, forget plan, forget snapshots): {cmd}"
    );
    assert!(
        lines[0].contains(" backup "),
        "(b) first line must be backup: {}",
        lines[0]
    );
    assert!(
        lines[1].contains(" forget ") && lines[1].contains("--dry-run --no-lock"),
        "(c) second line must be dry-run forget plan: {}",
        lines[1]
    );
    assert!(
        lines[2].contains(" forget ")
            && lines[2].contains("<snapshot-id>")
            && !lines[2].contains("--dry-run"),
        "(d) third line must be forget <snapshot-id> without --dry-run: {}",
        lines[2]
    );
}

/// Issue #772 (#747): When `backup_id` is empty for maintenance Show Command, prefer backups with
/// `pending_forget == true` from `DaemonStateDto.backups`, and emit only prune+check when no
/// forget kinds are requested (`pendingForgetCount == 0`).
#[test]
fn issue_772_maintenance_command_prefers_pending_forget_and_omits_when_zero() {
    use kestic_core::model::{Destination, DestinationKind, KeepCount};
    use std::collections::HashSet;

    let mut config = AppConfig::default();
    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: PathBuf::from("/tmp/maint-repo"),
        },
    )
    .expect("local destination");
    let dest_id = dest.id.clone();
    let dest_id_str = dest_id.as_str().to_string();
    config.destinations.push(dest);

    let mut clean_backup = Backup::new(
        "Clean",
        Source::folder(PathBuf::from("/tmp/a")),
        dest_id.clone(),
    )
    .expect("clean backup");
    clean_backup.retention = RetentionPolicy {
        keep_daily: Some(KeepCount::Count(14)),
        keep_weekly: None,
        keep_monthly: None,
        ..RetentionPolicy::default()
    };
    let clean_id = clean_backup.id.clone();
    let clean_tag = clean_backup.tag();
    config.backups.push(clean_backup);

    let mut pending_backup =
        Backup::new("Pending", Source::folder(PathBuf::from("/tmp/b")), dest_id)
            .expect("pending backup");
    pending_backup.retention = RetentionPolicy {
        keep_last: Some(KeepCount::Count(3)),
        keep_daily: None,
        keep_weekly: None,
        keep_monthly: None,
        ..RetentionPolicy::default()
    };
    let pending_id = pending_backup.id.clone();
    let pending_tag = pending_backup.tag();
    config.backups.push(pending_backup);

    let resolved = resolved_from_report("/usr/bin/restic", "0.18.0").expect("resolved restic");
    let pending_ids: HashSet<BackupId> = [pending_id.clone()].into_iter().collect();

    // (a) pendingForgetCount > 0: prefers pending_forget backup's tag and retention policy.
    let cmd_pending = render_command_texts(
        &config,
        &resolved,
        &[
            CommandKind::ForgetPlan,
            CommandKind::ForgetSnapshots,
            CommandKind::Prune,
            CommandKind::Check,
        ],
        None,
        Some(&dest_id_str),
        None,
        &pending_ids,
    );
    assert!(
        cmd_pending.contains(&pending_tag) && cmd_pending.contains("--keep-last 3"),
        "(a) maintenance Show Command must prefer pending_forget backup: {cmd_pending}"
    );
    assert!(
        !cmd_pending.contains(&clean_tag) && !cmd_pending.contains("--keep-daily 14"),
        "(a) maintenance Show Command must not pick non-pending backup when pending exists: {cmd_pending}"
    );
    assert!(
        cmd_pending.contains(" prune") && cmd_pending.contains(" check"),
        "(a) maintenance Show Command must include prune and check: {cmd_pending}"
    );

    // (b) pendingForgetCount == 0: prune + check only, no forget commands.
    let cmd_zero = render_command_texts(
        &config,
        &resolved,
        &[CommandKind::Prune, CommandKind::Check],
        None,
        Some(&dest_id_str),
        None,
        &HashSet::new(),
    );
    assert!(
        !cmd_zero.contains(" forget "),
        "(b) pendingForgetCount == 0 must omit forget commands: {cmd_zero}"
    );
    assert!(
        cmd_zero.contains(" prune") && cmd_zero.contains(" check"),
        "(b) pendingForgetCount == 0 must still include prune and check: {cmd_zero}"
    );

    // (c) Multiple pending_forget backups on the same destination emit ForgetPlan for each.
    let both_pending: HashSet<BackupId> = [clean_id, pending_id].into_iter().collect();
    let cmd_both = render_command_texts(
        &config,
        &resolved,
        &[
            CommandKind::ForgetPlan,
            CommandKind::ForgetSnapshots,
            CommandKind::Prune,
            CommandKind::Check,
        ],
        None,
        Some(&dest_id_str),
        None,
        &both_pending,
    );
    assert!(
        cmd_both.contains(&clean_tag) && cmd_both.contains(&pending_tag),
        "(c) multiple pending_forget backups must each appear in ForgetPlan: {cmd_both}"
    );
}
