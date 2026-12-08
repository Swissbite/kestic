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
///
/// The part before the host runs to the next `/`, and the last `@` in it ends the user info: a
/// password may hold `,`, quotes and further `@`. An address without a path followed by an option
/// holding an `@` loses its host in the shown text; that errs on the safe side.
pub fn redact_url_passwords(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        let mut end = tail.find('/').unwrap_or(tail.len());
        // A `/` that belongs to the next `://` must stay with it.
        if tail[..end].ends_with(':') && tail[end..].starts_with("//") {
            end -= 1;
        }
        let (authority, after) = tail.split_at(end);
        let Some((userinfo, host)) = authority.rsplit_once('@') else {
            rest = tail;
            continue;
        };
        out.push_str(userinfo.split_once(':').map_or(userinfo, |(user, _)| user));
        if userinfo.contains(':') {
            out.push(':');
            out.push_str(PASSWORD_PLACEHOLDER);
        }
        out.push('@');
        out.push_str(host);
        rest = after;
    }
    out.push_str(rest);
    out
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
