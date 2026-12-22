// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Backup execution with `kestic:<backup-id>` tags, `--group-by tags`, exclude files,
//! dry-run previews, and retention (`forget`) execution.

mod dry_run;
pub mod input;
pub mod progress;
pub mod retention;
mod run;
mod snapshots;
pub mod source;

pub use dry_run::{
    BackupDryRunResult, ExcludedFolderEstimate, derive_mount_states, execute_backup_dry_run_with,
    execute_ephemeral_backup_dry_run,
};
pub(crate) use retention::forget_ids_args;
pub use retention::{
    ForgetPreviewResult, ForgetPreviewSnapshot, RetentionRun, UntaggedRetentionRun,
    build_forget_ids_command_spec, build_forget_plan_command_spec, execute_forget_dry_run_with,
    execute_retention, execute_untagged_retention, is_forget_lock_failure,
    parse_forget_json_output,
};
pub use run::{
    BackupExecutionContext, BackupRunError, build_backup_command_spec,
    build_backup_command_spec_with_home, check_source_available_with, default_state_dir,
    exclude_file_path, execute_backup_after_host_key_check, execute_backup_with_inspector,
    write_exclude_file_for_destination, write_exclude_file_with_home,
};
pub(crate) use run::{build_backup_command_spec_for_display, check_command_succeeded};
pub(crate) use snapshots::{
    Priority, run_reading, run_streaming, run_streaming_to_end_with_events, snapshots_args,
};
pub use snapshots::{
    SnapshotListAccess, list_destination_snapshots, list_meta_snapshots_after_host_key_check,
    list_meta_snapshots_for_backup, list_snapshots_for_backup,
};
pub use source::{Source, SourceIdentity, SourceKind};
