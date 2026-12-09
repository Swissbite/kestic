// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Every kind of restic call `core` makes, and the text «Befehl anzeigen» shows for it: the
//! call as Kestic starts it, built from the same argument functions and the same
//! [`ResticCommandSpec`] as the run, with a placeholder where the call needs a value that only
//! the moment of the run knows (a snapshot ID, a folder). Secrets never appear: the repository
//! password comes through `kestic secret get`, backend credentials as well, read when the shell
//! runs the line.

use crate::adopt::{meta_dump_spec, retag_args};
use crate::backup::{
    BackupRunError, build_backup_command_spec_for_display, build_forget_plan_command_spec,
    forget_ids_args, snapshots_args,
};
use crate::destination::generic::secret_by_default;
use crate::destination::{cat_config_args, init_args};
use crate::keys::{
    KEY_CLEARED_PREFIX, KEY_CLEARED_VARIABLES,
    flow::{key_add_args, key_list_args, key_remove_args},
};
use crate::maintenance::{
    build_check_command_spec, build_prune_command_spec, cat_lock_args, list_locks_args,
};
use crate::meta_snapshot::{meta_backup_args, meta_forget_args};
use crate::model::{Backup, Destination, DestinationKind, ModelError};
use crate::provider::ResolvedRestic;
use crate::restic::{INHERITED_RESTIC_ACCESS, ResticCommandSpec, quote_shell};
use crate::restore::preview::walk_args;
use crate::restore::{RestoreCall, RestorePlan, restore_args};
use crate::snapshot::diff::diff_args;
use crate::snapshot::find::find_args;
use crate::snapshot::ls::ls_args;
use kestic_i18n::codes::RestoreOverwrite;
use std::path::Path;

/// Shown where the call needs the ID of a snapshot.
const SNAPSHOT_ID_PLACEHOLDER: &str = "<snapshot-id>";
/// Shown where the call needs a folder of a snapshot.
const FOLDER_PLACEHOLDER: &str = "<folder>";
/// Shown where a restore needs its target folder.
const TARGET_PLACEHOLDER: &str = "<target-folder>";
/// Shown where the call needs the ID of a lock.
const LOCK_ID_PLACEHOLDER: &str = "<lock-id>";
/// Shown where a search needs its pattern.
const PATTERN_PLACEHOLDER: &str = "<pattern>";
/// Shown where `key add` reads the new password from a temporary file.
const PASSWORD_FILE_PLACEHOLDER: &str = "<password-file>";

/// A kind of restic call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandKind {
    /// `restic backup`.
    Backup,
    /// `restic backup --dry-run -vv`, the test run.
    BackupDryRun,
    /// `restic forget --tag … --dry-run`, the plan of a retention run and its preview.
    ForgetPlan,
    /// `restic forget <id…>`, the removal of the snapshots the plan names.
    ForgetSnapshots,
    /// `restic prune`.
    Prune,
    /// `restic prune --dry-run --no-lock`, the preview of the maintenance.
    PruneDryRun,
    /// `restic check`.
    Check,
    /// `restic unlock`.
    Unlock,
    /// `restic list locks`.
    ListLocks,
    /// `restic cat lock <id>`.
    CatLock,
    /// `restic init`.
    Init,
    /// `restic key add`.
    KeyAdd,
    /// `restic key list`.
    KeyList,
    /// `restic key remove`.
    KeyRemove,
    /// `restic tag`.
    Tag,
    /// `restic dump`.
    Dump,
    /// `restic backup --stdin` for the metadata snapshot.
    MetaBackup,
    /// `restic forget` for metadata snapshots.
    MetaForget,
    /// `restic cat config`, which the check of a destination runs.
    CatConfig,
    /// `restic restore`.
    Restore,
    /// `restic restore --dry-run`, the preview of a restore.
    RestoreDryRun,
    /// `restic snapshots`.
    Snapshots,
    /// `restic ls` for one folder.
    Ls,
    /// `restic ls --recursive`, the walk of what a restore writes.
    LsRecursive,
    /// `restic find`.
    Find,
    /// `restic diff`.
    Diff,
    /// `restic version`, which the check of the restic binary runs.
    Version,
}

impl CommandKind {
    /// Every kind, in the order of the list above.
    pub const ALL: [Self; 27] = [
        Self::Backup,
        Self::BackupDryRun,
        Self::ForgetPlan,
        Self::ForgetSnapshots,
        Self::Prune,
        Self::PruneDryRun,
        Self::Check,
        Self::Unlock,
        Self::ListLocks,
        Self::CatLock,
        Self::Init,
        Self::KeyAdd,
        Self::KeyList,
        Self::KeyRemove,
        Self::Tag,
        Self::Dump,
        Self::MetaBackup,
        Self::MetaForget,
        Self::CatConfig,
        Self::Restore,
        Self::RestoreDryRun,
        Self::Snapshots,
        Self::Ls,
        Self::LsRecursive,
        Self::Find,
        Self::Diff,
        Self::Version,
    ];

    /// The name used across the GUI bridge.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Backup => "backup",
            Self::BackupDryRun => "backup_dry_run",
            Self::ForgetPlan => "forget_plan",
            Self::ForgetSnapshots => "forget_snapshots",
            Self::Prune => "prune",
            Self::PruneDryRun => "prune_dry_run",
            Self::Check => "check",
            Self::Unlock => "unlock",
            Self::ListLocks => "list_locks",
            Self::CatLock => "cat_lock",
            Self::Init => "init",
            Self::KeyAdd => "key_add",
            Self::KeyList => "key_list",
            Self::KeyRemove => "key_remove",
            Self::Tag => "tag",
            Self::Dump => "dump",
            Self::MetaBackup => "meta_backup",
            Self::MetaForget => "meta_forget",
            Self::CatConfig => "cat_config",
            Self::Restore => "restore",
            Self::RestoreDryRun => "restore_dry_run",
            Self::Snapshots => "snapshots",
            Self::Ls => "ls",
            Self::LsRecursive => "ls_recursive",
            Self::Find => "find",
            Self::Diff => "diff",
            Self::Version => "version",
        }
    }

    /// The kind called `name`.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

/// A UI site where «Befehl anzeigen» offers a [`CommandKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSite {
    pub kind: CommandKind,
    /// Relative path under `gui/src/`.
    pub qml_file: &'static str,
    /// `objectName` of the QML action or button.
    pub action_object_name: &'static str,
}

/// Every UI site offering «Befehl anzeigen», used to verify `CommandKind` completeness.
pub const COMMAND_SITES: &[CommandSite] = &[
    CommandSite {
        kind: CommandKind::Backup,
        qml_file: "backup/BackupDetailPage.qml",
        action_object_name: "backupDetailShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::BackupDryRun,
        qml_file: "backup/BackupPreviewPage.qml",
        action_object_name: "showDryRunCommandAction",
    },
    CommandSite {
        kind: CommandKind::ForgetPlan,
        qml_file: "backup/BackupPreviewPage.qml",
        action_object_name: "showRetentionCommandAction",
    },
    CommandSite {
        kind: CommandKind::ForgetSnapshots,
        qml_file: "backup/BackupDetailPage.qml",
        action_object_name: "backupDetailShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::Prune,
        qml_file: "destination/DestinationMaintenancePage.qml",
        action_object_name: "maintenanceShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::PruneDryRun,
        qml_file: "destination/DestinationMaintenancePage.qml",
        action_object_name: "prunePreviewShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::Check,
        qml_file: "destination/DestinationMaintenancePage.qml",
        action_object_name: "maintenanceShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::Unlock,
        qml_file: "destination/DestinationDetailPage.qml",
        action_object_name: "destLockShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::ListLocks,
        qml_file: "destination/DestinationDetailPage.qml",
        action_object_name: "destLockShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::CatLock,
        qml_file: "destination/DestinationDetailPage.qml",
        action_object_name: "destLockShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::Init,
        qml_file: "wizard/AddDestinationWizard.qml",
        action_object_name: "wizDestShowCommandButton",
    },
    CommandSite {
        kind: CommandKind::KeyAdd,
        qml_file: "wizard/AddDestinationWizard.qml",
        action_object_name: "wizDestShowCommandButton",
    },
    CommandSite {
        kind: CommandKind::CatConfig,
        qml_file: "destination/DestinationDetailPage.qml",
        action_object_name: "destShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::Restore,
        qml_file: "restore/RestoreDialog.qml",
        action_object_name: "restoreShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::RestoreDryRun,
        qml_file: "restore/RestoreDialog.qml",
        action_object_name: "restoreShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::LsRecursive,
        qml_file: "restore/RestoreDialog.qml",
        action_object_name: "restoreShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::Snapshots,
        qml_file: "backup/BackupSnapshotsPage.qml",
        action_object_name: "backupSnapshotsShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::Ls,
        qml_file: "restore/RestoreBrowsePage.qml",
        action_object_name: "restoreBrowseShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::Find,
        qml_file: "restore/RestoreSearchPage.qml",
        action_object_name: "restoreSearchShowCommandButton",
    },
    CommandSite {
        kind: CommandKind::Diff,
        qml_file: "restore/RestoreComparePage.qml",
        action_object_name: "restoreCompareShowCommandButton",
    },
    CommandSite {
        kind: CommandKind::Version,
        qml_file: "settings/SettingsDialog.qml",
        action_object_name: "resticShowCommandButton",
    },
    CommandSite {
        kind: CommandKind::KeyList,
        qml_file: "destination/RecoveryKitPage.qml",
        action_object_name: "recoveryKitShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::KeyRemove,
        qml_file: "destination/RecoveryKitPage.qml",
        action_object_name: "recoveryKitShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::Dump,
        qml_file: "destination/AdoptBackupsPage.qml",
        action_object_name: "adoptShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::Tag,
        qml_file: "destination/AdoptBackupsPage.qml",
        action_object_name: "adoptShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::MetaBackup,
        qml_file: "destination/AdoptBackupsPage.qml",
        action_object_name: "adoptShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::MetaForget,
        qml_file: "destination/AdoptBackupsPage.qml",
        action_object_name: "adoptShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::CatConfig,
        qml_file: "destination/UpdatePasswordDialog.qml",
        action_object_name: "updatePasswordShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::Init,
        qml_file: "destination/DestinationEditPage.qml",
        action_object_name: "destEditShowCommandAction",
    },
    CommandSite {
        kind: CommandKind::Backup,
        qml_file: "wizard/NewBackupWizard.qml",
        action_object_name: "wizBackupShowCommandButton",
    },
    CommandSite {
        kind: CommandKind::Snapshots,
        qml_file: "restore/RestoreSnapshotsPage.qml",
        action_object_name: "restoreSnapshotsShowCommandAction",
    },
];

/// What the text of a call is built from.
pub struct CommandContext<'a> {
    pub destination: &'a Destination,
    /// The backup of the call; the calls of one backup need it.
    pub backup: Option<&'a Backup>,
    pub resolved: &'a ResolvedRestic,
    pub kestic_binary: &'a Path,
    /// The state folder, where the exclude file of a backup lies.
    pub state_dir: &'a Path,
}

fn needs_backup(kind: CommandKind) -> BackupRunError {
    ModelError::InvalidBackup(format!("`{}` needs a backup", kind.name())).into()
}

/// The specification of the call of `kind`; `None` for [`CommandKind::Version`], which names no
/// destination.
fn command_spec(
    kind: CommandKind,
    ctx: &CommandContext<'_>,
) -> Result<Option<ResticCommandSpec>, BackupRunError> {
    let CommandContext {
        destination,
        backup,
        resolved,
        kestic_binary,
        state_dir,
    } = *ctx;
    let plain = |args: Vec<String>, low_priority: bool, json_output: bool| {
        let mut spec =
            ResticCommandSpec::for_destination(&resolved.binary, kestic_binary, destination, args);
        spec.low_priority = low_priority;
        spec.json_output = json_output;
        Some(spec)
    };
    let one_id = [SNAPSHOT_ID_PLACEHOLDER.to_string()];
    let plan = RestorePlan {
        snapshot_id: SNAPSHOT_ID_PLACEHOLDER.to_string(),
        folder: FOLDER_PLACEHOLDER.to_string(),
        includes: Vec::new(),
    };
    Ok(match kind {
        CommandKind::Backup => Some(build_backup_command_spec_for_display(
            backup.ok_or_else(|| needs_backup(kind))?,
            destination,
            state_dir,
            resolved,
            kestic_binary,
            false,
        )?),
        CommandKind::BackupDryRun => Some(build_backup_command_spec_for_display(
            backup.ok_or_else(|| needs_backup(kind))?,
            destination,
            state_dir,
            resolved,
            kestic_binary,
            true,
        )?),
        CommandKind::ForgetPlan => Some(build_forget_plan_command_spec(
            backup.ok_or_else(|| needs_backup(kind))?,
            destination,
            resolved,
            kestic_binary,
        )?),
        CommandKind::ForgetSnapshots => plain(forget_ids_args(&one_id), true, true),
        CommandKind::Prune => Some(build_prune_command_spec(
            destination,
            false,
            false,
            resolved,
            kestic_binary,
        )),
        CommandKind::PruneDryRun => Some(build_prune_command_spec(
            destination,
            true,
            true,
            resolved,
            kestic_binary,
        )),
        CommandKind::Check => Some(build_check_command_spec(
            destination,
            resolved,
            kestic_binary,
        )),
        CommandKind::Unlock => Some(ResticCommandSpec::unlock(
            &resolved.binary,
            kestic_binary,
            destination,
        )),
        CommandKind::ListLocks => plain(list_locks_args(), false, false),
        CommandKind::CatLock => plain(cat_lock_args(LOCK_ID_PLACEHOLDER), false, false),
        CommandKind::Init => plain(init_args(), false, true),
        CommandKind::KeyAdd => plain(
            key_add_args(Path::new(PASSWORD_FILE_PLACEHOLDER), None),
            false,
            false,
        ),
        CommandKind::KeyList => plain(key_list_args(None), false, true),
        CommandKind::KeyRemove => plain(key_remove_args("<key-id>", None), false, false),
        CommandKind::Tag => plain(
            retag_args("<old-backup-id>", "<new-backup-id>", &one_id),
            false,
            true,
        ),
        CommandKind::Dump => Some(meta_dump_spec(
            SNAPSHOT_ID_PLACEHOLDER,
            destination,
            resolved,
            kestic_binary,
        )),
        CommandKind::MetaBackup => plain(meta_backup_args("<backup-id>"), true, true),
        CommandKind::MetaForget => plain(meta_forget_args("<backup-id>"), true, true),
        CommandKind::CatConfig => plain(cat_config_args(), false, true),
        CommandKind::Restore => plain(
            restore_args(
                &plan,
                Path::new(TARGET_PLACEHOLDER),
                RestoreOverwrite::Never,
                if destination.read_only {
                    RestoreCall::RunNoLock
                } else {
                    RestoreCall::Run
                },
            ),
            true,
            true,
        ),
        CommandKind::RestoreDryRun => plain(
            restore_args(
                &plan,
                Path::new(TARGET_PLACEHOLDER),
                RestoreOverwrite::Never,
                RestoreCall::DryRun,
            ),
            false,
            true,
        ),
        CommandKind::Snapshots => {
            let filter: Vec<String> = backup.map_or_default(|b| vec!["--tag".to_string(), b.tag()]);
            plain(snapshots_args(&filter), false, true)
        }
        CommandKind::Ls => plain(
            ls_args(SNAPSHOT_ID_PLACEHOLDER, FOLDER_PLACEHOLDER),
            false,
            true,
        ),
        CommandKind::LsRecursive => plain(walk_args(&plan, &[]), false, true),
        CommandKind::Find => plain(
            find_args(&[SNAPSHOT_ID_PLACEHOLDER], PATTERN_PLACEHOLDER),
            false,
            true,
        ),
        CommandKind::Diff => plain(diff_args("<snapshot-id-1>", "<snapshot-id-2>"), false, true),
        CommandKind::Version => None,
    })
}

/// Shown instead of a value that could be a credential.
const VALUE_PLACEHOLDER: &str = "<value>";
/// Shown instead of the password of an address with a login.
pub(crate) const PASSWORD_PLACEHOLDER: &str = "<password>";

/// Whether the value of a backend variable counts as a secret and stays out of a shown text.
///
/// Credentials Kestic keeps in the password store never reach the text as a value; they are read
/// through `kestic secret get` when the shell runs it. A value from the configuration counts as a
/// secret when the name of its variable holds `KEY`, `SECRET`, `TOKEN`, `PASS`, `SAS` or
/// `CREDENTIAL`, like a variable an older configuration saved with «Geheim» switched off.
pub fn counts_as_secret(name: &str) -> bool {
    secret_by_default(name)
}

/// `text` with the password of every `scheme://user:password@host` replaced.
pub fn redact_url_passwords(text: &str) -> String {
    redact_url_passwords_with(text, PASSWORD_PLACEHOLDER)
}

/// `text` with the password of every `scheme://user:password@host` replaced by `placeholder`.
///
/// Stops URL scanning at whitespace, quotes, or angle brackets so a passwordless URL followed by
/// an email address (`https://host user@example.org`) is not misparsed, and allows `/` inside a
/// password when the segment before `/` carries `user:` rather than a numeric `host:port`.
pub(crate) fn redact_url_passwords_with(text: &str, placeholder: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        let url_end = tail
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>'))
            .unwrap_or(tail.len());
        let url_part = &tail[..url_end];
        let auth_end = url_part.find('/').unwrap_or(url_part.len());
        let authority = &url_part[..auth_end];
        let line_end = {
            let eol = tail.find(['\n', '\r']).unwrap_or(tail.len());
            let has_non_digit_password = authority
                .split_once(':')
                .is_some_and(|(_, p)| !p.is_empty() && !p.bytes().all(|b| b.is_ascii_digit()));
            if has_non_digit_password {
                eol
            } else {
                eol.min(find_next_url_scheme_offset(tail, url_end).unwrap_or(tail.len()))
            }
        };
        let glued_delim = tail
            .as_bytes()
            .get(url_end)
            .is_some_and(|b| matches!(b, b'"' | b'\'' | b'<' | b'>'));
        let is_ipv6_host = authority.starts_with('[') && host_len_at(authority) == authority.len();
        if !is_ipv6_host
            && let Some((userinfo, host_part)) = authority.rsplit_once('@')
            && is_valid_url_host_or_rclone_path(host_part, userinfo)
        {
            let host_looks_real = is_real_url_host(host_part);
            let path_tail = &tail[auth_end..url_end];
            let has_slash_host_in_url = find_host_slash_at(path_tail, path_tail.len()).is_some();
            let has_any_host_in_url = find_valid_host_at_in_slice(path_tail).is_some();
            let has_later_slash_host_on_line =
                find_host_slash_at(&tail[url_end..line_end], line_end - url_end).is_some();
            let take_fast_path = !userinfo.contains(':')
                || (!has_slash_host_in_url
                    && !has_any_host_in_url
                    && ((auth_end < url_end && host_looks_real) || !has_later_slash_host_on_line));
            if take_fast_path {
                let at_idx = userinfo.len();
                append_redacted_userinfo(&mut out, userinfo, placeholder);
                out.push('@');
                rest = &tail[at_idx + 1..];
                continue;
            }
        }
        if !is_ipv6_host
            && let Some((user, after_colon)) = authority.split_once(':')
            && !is_host_like_port(
                user,
                after_colon,
                &tail[auth_end..url_end],
                auth_end < url_end,
                glued_delim,
            )
        {
            let plain_limit = line_end;
            let slash_in_url = find_host_slash_at(tail, url_end);
            let slash_on_line = find_host_slash_at(tail, line_end);
            let host_in_url = find_host_at(tail, auth_end, url_end, url_end);
            let real_slash_in_url = slash_in_url.is_some_and(|s| {
                let after = &tail[s + 1..];
                let hlen = host_len_at(after);
                is_real_url_host(&after[..hlen])
            });
            let best_at = if real_slash_in_url {
                match (slash_in_url, host_in_url) {
                    (Some(s), Some(h)) => Some(s.max(h)),
                    _ => slash_in_url,
                }
            } else if let Some(l) = slash_on_line.filter(|&l| l >= url_end) {
                Some(l)
            } else {
                match (slash_in_url, host_in_url) {
                    (Some(s), Some(h)) => Some(s.max(h)),
                    _ => slash_in_url
                        .or(host_in_url)
                        .or_else(|| find_host_at(tail, auth_end, url_end, plain_limit)),
                }
            };
            if let Some(at_idx) = best_at {
                out.push_str(user);
                out.push(':');
                out.push_str(placeholder);
                out.push('@');
                rest = &tail[at_idx + 1..];
                continue;
            }
        }
        if auth_end == 0 {
            out.push_str(url_part);
            rest = &tail[url_end..];
        } else {
            out.push_str(&tail[..auth_end]);
            rest = &tail[auth_end..];
        }
    }
    out.push_str(rest);
    out
}

fn find_next_url_scheme_offset(tail: &str, from: usize) -> Option<usize> {
    const KNOWN_SCHEMES: [&str; 15] = [
        "http", "https", "ftp", "ftps", "sftp", "ssh", "smb", "s3", "rest", "rclone", "file", "b2",
        "azure", "gs", "swift",
    ];
    let mut search = from;
    while let Some(rel) = tail[search..].find("://") {
        let idx = search + rel;
        let prefix = &tail[from..idx];
        let scheme = prefix
            .rsplit(|c: char| {
                c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | '<' | '(' | '[' | '{')
            })
            .next()
            .unwrap_or("");
        if KNOWN_SCHEMES.iter().any(|s| scheme.eq_ignore_ascii_case(s)) {
            return Some(idx);
        }
        search = idx + 3;
    }
    None
}

fn is_real_url_host(host_part: &str) -> bool {
    if host_part.starts_with('[') {
        return is_valid_url_host_port(host_part);
    }
    let host = host_part.split_once(':').map_or(host_part, |(h, _)| h);
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    if !host.contains('.') {
        return false;
    }
    let is_ipv4 =
        host.split('.').count() == 4 && host.split('.').all(|octet| octet.parse::<u8>().is_ok());
    let has_alpha_tld = host
        .rsplit('.')
        .next()
        .is_some_and(|tld| tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic()));
    is_ipv4 || has_alpha_tld
}

fn is_valid_url_host_or_rclone_path(host_part: &str, userinfo: &str) -> bool {
    if is_valid_url_host_port(host_part) {
        return true;
    }
    if !userinfo.contains(':') {
        return false;
    }
    if host_part.starts_with('[') {
        return host_part
            .split_once("]:")
            .is_some_and(|(h, p)| !p.is_empty() && is_valid_url_host_port(&format!("{h}]")));
    }
    host_part
        .split_once(':')
        .is_some_and(|(h, p)| !h.is_empty() && !p.is_empty() && is_valid_url_host_port(h))
}

fn is_host_like_port(
    user: &str,
    after_colon: &str,
    path_tail: &str,
    has_slash: bool,
    glued_delim: bool,
) -> bool {
    let has_real_slash_host = find_host_slash_at(path_tail, path_tail.len()).is_some_and(|s| {
        let after = &path_tail[s + 1..];
        let hlen = host_len_at(after);
        is_real_url_host(&after[..hlen])
    });
    !after_colon.is_empty()
        && after_colon.bytes().all(|b| b.is_ascii_digit())
        && has_slash
        && !glued_delim
        && !has_real_slash_host
        && (user.contains('.') || user.eq_ignore_ascii_case("localhost"))
}

fn find_valid_host_at_in_slice(slice: &str) -> Option<usize> {
    let mut best = None;
    for (rel, ch) in slice.char_indices() {
        if ch != '@' {
            continue;
        }
        let after = &slice[rel + 1..];
        let host_len = host_len_at(after);
        if host_len == 0 {
            continue;
        }
        let host = &after[..host_len];
        if !is_valid_url_host_port(host) {
            continue;
        }
        let next = after.as_bytes().get(host_len).copied();
        let ipv6_rclone_path = after.starts_with('[')
            && next == Some(b':')
            && after
                .get(host_len + 1..)
                .is_some_and(|r| !r.is_empty() && !r.starts_with(char::is_whitespace));
        if next.is_none()
            || next == Some(b'/')
            || ipv6_rclone_path
            || next.is_some_and(|b| {
                b.is_ascii_whitespace()
                    || matches!(
                        b,
                        b'"' | b'\'' | b')' | b'>' | b']' | b'}' | b',' | b';' | b'?' | b'#'
                    )
            })
        {
            best = Some(rel);
        }
    }
    best
}

fn is_valid_url_host_port(host_part: &str) -> bool {
    if host_part.is_empty() {
        return false;
    }
    if host_part.starts_with('[') {
        return host_len_at(host_part) == host_part.len();
    }
    if let Some((host, port)) = host_part.split_once(':') {
        !host.is_empty()
            && host.bytes().any(|b| b.is_ascii_alphanumeric())
            && !port.is_empty()
            && port.bytes().all(|b| b.is_ascii_digit())
    } else {
        host_len_at(host_part) == host_part.len()
            && host_part.bytes().any(|b| b.is_ascii_alphanumeric())
    }
}

fn host_len_at(after: &str) -> usize {
    if after.starts_with('[')
        && let Some(close) = after.find(']')
    {
        let inner = &after[1..close];
        if !inner.is_empty()
            && inner
                .chars()
                .all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.' | '%' | '_' | '-'))
        {
            let rest = &after[close + 1..];
            let port_len = if let Some(digits) = rest.strip_prefix(':') {
                let dlen = digits
                    .find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(digits.len());
                let valid_port_end = digits
                    .as_bytes()
                    .get(dlen)
                    .is_none_or(|b| !b.is_ascii_alphanumeric() && !matches!(b, b'_' | b'-'));
                if dlen > 0 && valid_port_end {
                    1 + dlen
                } else {
                    0
                }
            } else {
                0
            };
            return close + 1 + port_len;
        }
    }
    after
        .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '.' | '-' | '_' | ':'))
        .unwrap_or(after.len())
}

/// Finds the rightmost `@<host>/` on `tail[..limit]` when a password may contain `@` or `/`.
fn find_host_slash_at(tail: &str, limit: usize) -> Option<usize> {
    let slice = &tail[..limit];
    let mut best = None;
    for (rel, ch) in slice.char_indices() {
        if ch != '@' {
            continue;
        }
        let after = &slice[rel + 1..];
        let host_len = host_len_at(after);
        if host_len > 0
            && after[..host_len].bytes().any(|b| b.is_ascii_alphanumeric())
            && after.as_bytes().get(host_len) == Some(&b'/')
        {
            best = Some(rel);
        }
    }
    best
}

/// Finds the `@` introducing the host of a URL whose password contained `/` or whitespace/quotes.
fn find_host_at(tail: &str, auth_end: usize, url_end: usize, limit: usize) -> Option<usize> {
    if let Some(at_rel) = find_valid_host_at_in_slice(&tail[auth_end..url_end]) {
        return Some(auth_end + at_rel);
    }
    if limit <= auth_end {
        return None;
    }
    let slice = &tail[auth_end..limit];
    // Prefer the rightmost `@<host>/` on the line, otherwise `@<host>` at token boundary.
    let mut best_with_slash = None;
    let mut best_plain = None;
    for (rel, ch) in slice.char_indices() {
        if ch != '@' {
            continue;
        }
        let after = &slice[rel + 1..];
        let host_len = host_len_at(after);
        if host_len == 0 {
            continue;
        }
        let host = &after[..host_len];
        if !host.bytes().any(|b| b.is_ascii_alphanumeric()) {
            continue;
        }
        let next = after.as_bytes().get(host_len).copied();
        let ipv6_rclone_path = after.starts_with('[')
            && next == Some(b':')
            && after
                .get(host_len + 1..)
                .is_some_and(|r| !r.is_empty() && !r.starts_with(char::is_whitespace));
        if next == Some(b'/') || ipv6_rclone_path {
            best_with_slash = Some(auth_end + rel);
        } else if next.is_none()
            || next.is_some_and(|b| {
                b.is_ascii_whitespace()
                    || matches!(
                        b,
                        b'"' | b'\'' | b')' | b'>' | b']' | b'}' | b',' | b';' | b'?' | b'#'
                    )
            })
        {
            best_plain = Some(auth_end + rel);
        }
    }
    best_with_slash.or(best_plain)
}

fn append_redacted_userinfo(out: &mut String, userinfo: &str, placeholder: &str) {
    out.push_str(userinfo.split_once(':').map_or(userinfo, |(user, _)| user));
    if userinfo.contains(':') {
        out.push(':');
        out.push_str(placeholder);
    }
}

/// Long unambiguous substrings matching secret option or assignment names anywhere.
const UNAMBIGUOUS_SECRET_SUBSTRINGS: [&str; 9] = [
    "password",
    "passphrase",
    "passwd",
    "secret",
    "token",
    "bearer",
    "credential",
    "signature",
    "authorization",
];

/// Short option/assignment words matched only on token/camelCase boundaries so prose words such
/// as `design`, `author`, or `kansas` stay intact.
const SECRET_WORD_TOKENS: [&str; 17] = [
    "pass",
    "pwd",
    "pw",
    "psk",
    "secret",
    "token",
    "bearer",
    "cookie",
    "key",
    "sig",
    "sas",
    "auth",
    "authorization",
    "credential",
    "password",
    "passwd",
    "passphrase",
];

/// Safe suffixes naming references, flags, or counters rather than secret values.
const SAFE_OPTION_SUFFIXES: [&str; 8] = [
    "_file", "_ref", "_refs", "_via_env", "_path", "_count", "_status", "_kind",
];

/// Exact option/config key names referring to public restic key identifiers rather than secrets.
const SAFE_KEY_ID_NAMES: [&str; 8] = [
    "key_id",
    "key_ids",
    "recovery_kit_key_id",
    "recovery_key_id",
    "daily_key_id",
    "old_daily_key_id",
    "new_daily_key_id",
    "current_key_id",
];

/// `address` with the value of every secret `name=value` option replaced by `<password>`.
pub(crate) fn redact_option_secrets(address: &str) -> String {
    redact_option_secrets_with(address, PASSWORD_PLACEHOLDER)
}

/// `text` with the value of every `name=value` option whose name looks secret replaced by
/// `placeholder`. Recognizes comma/semicolon/query/whitespace-delimited options and JSON `\"`
/// quoted values without swallowing trailing prose.
pub(crate) fn redact_option_secrets_with(text: &str, placeholder: &str) -> String {
    const STARTS: [char; 8] = [',', '?', '&', ';', ' ', '\t', '\n', '\r'];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut at_start = true;
    while !rest.is_empty() {
        let (tail, query) = if at_start {
            at_start = false;
            if let Some(pos) = rest.find(STARTS)
                && pos > 0
                && looks_like_option_prefix(&rest[..pos])
            {
                (rest, false)
            } else if let Some(pos) = rest.find(STARTS) {
                let (head, after) = rest.split_at(pos + 1);
                out.push_str(head);
                let q = matches!(head.chars().last(), Some('?' | '&'));
                (after, q)
            } else if looks_like_option_prefix(rest) {
                (rest, false)
            } else {
                out.push_str(rest);
                break;
            }
        } else if let Some(pos) = rest.find(STARTS) {
            let (head, after) = rest.split_at(pos + 1);
            out.push_str(head);
            let q = matches!(head.chars().last(), Some('?' | '&'));
            (after, q)
        } else {
            out.push_str(rest);
            break;
        };
        let end = option_end(tail, query);
        let (option, after) = tail.split_at(end);
        match option.split_once('=') {
            Some((name, _)) if is_secret_option(name) => {
                out.push_str(name);
                out.push('=');
                out.push_str(placeholder);
            }
            _ => out.push_str(option),
        }
        rest = after;
    }
    out
}

fn looks_like_option_prefix(segment: &str) -> bool {
    let token = segment
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '?' | '&' | ';'))
        .next()
        .unwrap_or("");
    token
        .split_once('=')
        .is_some_and(|(name, _)| is_secret_option(name))
}

/// Where the option at the start of `tail` ends: see `redact_option_secrets_with`.
fn option_end(tail: &str, query: bool) -> usize {
    let Some(eq) = tail.find('=') else {
        return 0;
    };
    let name = &tail[..eq];
    if name.chars().any(char::is_whitespace)
        || (query
            && name
                .chars()
                .any(|c| matches!(c, '&' | '#' | '"' | '\'' | '\\')))
        || !is_secret_option(name)
    {
        return 0;
    }
    let value_start = eq + 1;
    let Some(value) = tail.get(value_start..) else {
        return tail.len();
    };
    if value.chars().next().is_some_and(char::is_whitespace) {
        return 0;
    }
    if let Some(rel) = quoted_value_end(value) {
        return value_start + rel;
    }
    if !query && value.starts_with('[') {
        let mut depth = 0usize;
        let mut i = 0;
        while i < value.len() {
            let slice = &value[i..];
            if let Some(qlen) = quoted_value_end(slice) {
                i += qlen;
                continue;
            }
            let Some(ch) = slice.chars().next() else {
                break;
            };
            if matches!(ch, '\n' | '\r') {
                return 0;
            }
            i += ch.len_utf8();
            if ch == '[' {
                depth += 1;
            } else if ch == ']' {
                depth -= 1;
                if depth == 0 {
                    return value_start + i;
                }
            }
        }
        return 0;
    }
    let unquoted_end = if query {
        value.find(|c: char| matches!(c, '&' | '#' | '"' | '\'' | '\\') || c.is_whitespace())
    } else {
        value.find(|c: char| {
            matches!(c, ',' | ';' | ':' | '?' | '&' | '"' | '\'') || c.is_whitespace()
        })
    };
    unquoted_end.map_or(tail.len(), |rel| value_start + rel)
}

fn is_quote_boundary(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, ',' | ';' | '}' | ']' | ')' | ':' | '&' | '#' | '|')
}

fn count_unescaped_quotes(s: &str) -> usize {
    let mut count = 0usize;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            chars.next();
        } else if c == '"' {
            count += 1;
        }
    }
    count
}

fn double_quoted_value_end(value: &str) -> usize {
    let mut chars = value.char_indices().skip(1).peekable();
    while let Some((i, c)) = chars.next() {
        if c == '\\' {
            chars.next();
            continue;
        }
        if c == '"' {
            let rest = &value[i + 1..];
            let nested_outer_close =
                rest.starts_with('"') && rest[1..].chars().next().is_none_or(is_quote_boundary);
            let is_broken_internal_quote =
                count_unescaped_quotes(rest) == 1 && rest.trim_end().ends_with('"');
            if rest.is_empty()
                || nested_outer_close
                || (rest.chars().next().is_some_and(is_quote_boundary) && !is_broken_internal_quote)
            {
                return i + 1;
            }
        } else if matches!(c, '\n' | '\r') {
            return i;
        }
    }
    value.len()
}

fn single_quoted_value_end(value: &str) -> usize {
    let mut i = 1;
    while i < value.len() {
        let tail = &value[i..];
        if let Some(esc) = ["'\"'\"'", "'\\''"]
            .iter()
            .find(|pat| tail.starts_with(**pat))
        {
            i += esc.len();
            continue;
        }
        if let Some(rest) = tail.strip_prefix('\'') {
            let nested_outer_close = rest.starts_with('\'')
                && rest[1..]
                    .chars()
                    .next()
                    .is_none_or(|c| matches!(c, '"' | '\\') || is_quote_boundary(c));
            if rest.is_empty()
                || nested_outer_close
                || rest
                    .chars()
                    .next()
                    .is_some_and(|c| matches!(c, '"' | '\\') || is_quote_boundary(c))
            {
                return i + 1;
            }
            if rest.starts_with('\'') {
                i += 2;
                continue;
            }
        }
        let Some(ch) = tail.chars().next() else {
            break;
        };
        if matches!(ch, '\n' | '\r') {
            return i;
        }
        i += ch.len_utf8();
    }
    value.len()
}

/// Finds the closing triple quote of a TOML multi-line basic (`"""`) or literal (`'''`) string.
pub(crate) fn find_multiline_close(slice: &str, delim: &str) -> Option<usize> {
    let mut i = 0;
    while i < slice.len() {
        let rest = &slice[i..];
        if delim == "\"\"\"" && rest.starts_with('\\') {
            i += 1;
            if let Some(ch) = slice[i..].chars().next() {
                i += ch.len_utf8();
            }
            continue;
        }
        if rest.starts_with(delim) {
            return Some(i + delim.len());
        }
        let ch = rest.chars().next()?;
        i += ch.len_utf8();
    }
    None
}

/// Finds the closing triple quote of a JSON-escaped multi-line basic string (`\"\"\"`).
pub(crate) fn find_json_escaped_multiline_close(slice: &str) -> Option<usize> {
    let mut i = 0;
    while i < slice.len() {
        let rest = &slice[i..];
        if rest.starts_with("\\\"\\\"\\\"") {
            return Some(i + 6);
        }
        if rest.starts_with("\\\\\\\"") {
            i += 4;
            continue;
        }
        let ch = rest.chars().next()?;
        if matches!(ch, '"' | '\n' | '\r') {
            return None;
        }
        i += ch.len_utf8();
    }
    None
}

/// Byte length of a `\"\"\"...\"\"\"`, `"""..."""`, `'''...'''`, `\"...\"`, `"..."`, or `'...'`
/// quoted value at the start of `value`, if any.
pub(crate) fn quoted_value_end(value: &str) -> Option<usize> {
    if let Some(after) = value.strip_prefix("\\\"\\\"\\\"") {
        if let Some(close_end) = find_json_escaped_multiline_close(after) {
            return Some(6 + close_end);
        }
        return Some(value.find(['"', '\n', '\r']).unwrap_or(value.len()));
    }
    if let Some(after) = value.strip_prefix("\"\"\"") {
        return Some(find_multiline_close(after, "\"\"\"").map_or(value.len(), |c| 3 + c));
    }
    if let Some(after) = value.strip_prefix("'''") {
        return Some(find_multiline_close(after, "'''").map_or(value.len(), |c| 3 + c));
    }
    if value.starts_with("\\\"") {
        let bytes = value.as_bytes();
        let mut i = 2;
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'\n' || b == b'\r' || b == b'"' {
                return Some(i);
            }
            if b == b'\\' {
                let mut bs = 1;
                while bytes.get(i + bs) == Some(&b'\\') {
                    bs += 1;
                }
                if bytes.get(i + bs) == Some(&b'"') {
                    match bs % 4 {
                        1 => return Some(i + bs + 1),
                        3 => {
                            i += bs + 1;
                            continue;
                        }
                        _ => return Some(i + bs),
                    }
                }
                i += bs;
                if bs % 2 == 1
                    && let Some(ch) = value[i..].chars().next()
                {
                    i += ch.len_utf8();
                }
                continue;
            }
            let Some(ch) = value[i..].chars().next() else {
                break;
            };
            i += ch.len_utf8();
        }
        return Some(value.len());
    }
    if value.starts_with('"') {
        return Some(double_quoted_value_end(value));
    }
    if value.starts_with('\'') {
        return Some(single_quoted_value_end(value));
    }
    None
}

/// Splits `name` on punctuation (`_`, `-`, `.`) and camelCase transitions into lowercase tokens.
fn split_identifier_words(name: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut prev_lower_or_digit = false;
    for ch in name.chars() {
        if !ch.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            prev_lower_or_digit = false;
            continue;
        }
        if ch.is_ascii_uppercase() && prev_lower_or_digit && !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
        cur.push(ch.to_ascii_lowercase());
        prev_lower_or_digit = ch.is_ascii_lowercase() || ch.is_ascii_digit();
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// Returns true when `name` names a credential/secret without false-matching words like
/// `design`, `author`, or `kansas`.
pub(crate) fn has_secret_keyword(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "restic_password_command" || SAFE_KEY_ID_NAMES.contains(&lower.as_str()) {
        return false;
    }
    if SAFE_OPTION_SUFFIXES.iter().any(|suf| lower.ends_with(suf)) {
        return false;
    }
    if UNAMBIGUOUS_SECRET_SUBSTRINGS
        .iter()
        .any(|part| lower.contains(part))
    {
        return true;
    }
    if trimmed.bytes().any(|b| b.is_ascii_uppercase())
        && !trimmed.bytes().any(|b| b.is_ascii_lowercase())
        && secret_by_default(trimmed)
    {
        return true;
    }
    let words = split_identifier_words(trimmed);
    words
        .iter()
        .any(|word| SECRET_WORD_TOKENS.contains(&word.as_str()))
}

fn is_secret_option(name: &str) -> bool {
    has_secret_keyword(name)
}

/// `spec` as it is shown: no password inside an address, and the value of a backend variable
/// from the configuration only where it does not count as a secret.
fn for_display(mut spec: ResticCommandSpec) -> ResticCommandSpec {
    spec.repository_uri = redact_url_passwords(&spec.repository_uri);
    for (name, value) in &mut spec.backend_env {
        *value = if counts_as_secret(name) {
            VALUE_PLACEHOLDER.to_string()
        } else {
            redact_url_passwords(value)
        };
    }
    spec
}

/// The text «Shell-Umgebung kopieren» puts on the clipboard for `destination`: first the first
/// line of `session_note` as a comment, which tells the user to paste it into a new terminal
/// session of its own; then one `unset` line that removes the variables Kestic clears before it
/// starts restic for any kind and the restic variables it always removes, so the credentials of
/// another destination pasted earlier do not reach this one; then one `export` line per variable
/// restic needs to reach it (repository, password command, backend variables), in the same form
/// as the shown command.
pub fn shell_environment(destination: &Destination, session_note: &str) -> String {
    let spec = for_display(ResticCommandSpec::for_destination(
        "restic",
        "kestic",
        destination,
        Vec::new(),
    ));
    let note = format!("# {}\n", session_note.lines().next().unwrap_or_default());
    let repository = format!("RESTIC_REPOSITORY={}", quote_shell(&spec.repository_uri));
    let exports = std::iter::once(repository)
        .chain(spec.shell_assignments())
        .map(|assignment| format!("export {assignment}\n"));
    [note, unset_line(destination.password_via_env)]
        .into_iter()
        .chain(exports)
        .collect()
}

/// A line for `sh`, `bash` and `zsh` that unsets the restic variables Kestic removes before any
/// start of restic, and every exported variable whose name starts with a prefix Kestic clears for
/// any kind or for the flows that change keys. `RESTIC_REPOSITORY` and the exported password
/// variable (`RESTIC_PASSWORD_COMMAND` or `RESTIC_PASSWORD`) are left out, since the `export`
/// lines set them. The prefixes hold only `A-Z` and `_`. `-v` keeps shell functions of the same
/// name; `command` skips aliases and functions of the user's shell, such as a `grep` that adds
/// colours.
fn unset_line(password_via_env: bool) -> String {
    let exported_pw = if password_via_env {
        "RESTIC_PASSWORD"
    } else {
        "RESTIC_PASSWORD_COMMAND"
    };
    let mut names: Vec<&str> = INHERITED_RESTIC_ACCESS
        .into_iter()
        .filter(|&name| name != exported_pw)
        .collect();
    for name in KEY_CLEARED_VARIABLES {
        if !names.contains(&name) && name != "RESTIC_REPOSITORY" && name != exported_pw {
            names.push(name);
        }
    }
    let mut prefixes = DestinationKind::all_backend_env_cleared_prefixes();
    prefixes.push(KEY_CLEARED_PREFIX);
    format!(
        "unset -v {} $(command env | command grep -oE '^({})[A-Za-z0-9_]*=' | command tr -d =)\n",
        names.join(" "),
        prefixes.join("|")
    )
}

/// The text «Befehl anzeigen» shows for [`CommandKind::Version`], which names no destination.
pub fn show_version_command(resolved: &ResolvedRestic) -> String {
    format!(
        "{} version --json",
        quote_shell(&resolved.binary.to_string_lossy())
    )
}
/// The text «Befehl anzeigen» shows for `kind`: one line to paste into a shell.
pub fn show_command(kind: CommandKind, ctx: &CommandContext<'_>) -> Result<String, BackupRunError> {
    Ok(match command_spec(kind, ctx)? {
        Some(spec) => for_display(spec).to_transparent_shell_command(),
        None => show_version_command(ctx.resolved),
    })
}

/// The restore commands shown by «Befehl anzeigen» in the restore dialog: the preview calls
/// (`restore --dry-run` for `overwrite`, a second `--overwrite always` dry-run when
/// `preview_required` and `overwrite != Always`, and `ls --recursive`) followed by `restore`.
pub fn show_restore_commands(
    ctx: &CommandContext<'_>,
    overwrite: RestoreOverwrite,
    preview_required: bool,
) -> String {
    let plan = RestorePlan {
        snapshot_id: SNAPSHOT_ID_PLACEHOLDER.to_string(),
        folder: FOLDER_PLACEHOLDER.to_string(),
        includes: Vec::new(),
    };
    let make = |args: Vec<String>, low_priority: bool| {
        let mut spec = ResticCommandSpec::for_destination(
            &ctx.resolved.binary,
            ctx.kestic_binary,
            ctx.destination,
            args,
        );
        spec.low_priority = low_priority;
        spec.json_output = true;
        for_display(spec).to_transparent_shell_command()
    };
    let target = Path::new(TARGET_PLACEHOLDER);
    let mut lines = Vec::new();
    if preview_required {
        lines.push(make(
            restore_args(&plan, target, overwrite, RestoreCall::DryRun),
            false,
        ));
        if overwrite != RestoreOverwrite::Always {
            lines.push(make(
                restore_args(&plan, target, RestoreOverwrite::Always, RestoreCall::DryRun),
                false,
            ));
        }
        lines.push(make(walk_args(&plan, &[]), false));
    }
    lines.push(make(
        restore_args(
            &plan,
            target,
            overwrite,
            if ctx.destination.read_only {
                RestoreCall::RunNoLock
            } else {
                RestoreCall::Run
            },
        ),
        true,
    ));
    lines.join("\n")
}
