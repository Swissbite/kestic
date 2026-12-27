// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Full Kestic daemon service (`net.daester.Kestic1` D-Bus server, single-writer config/history,
//! async backup/maintenance workers with cancellation & Plasma JobView/Portal Inhibit,
//! 60s availability cache, SNI tray synchronization, and desktop notifications).

mod adopt;
mod backup;
mod change_password;
mod close_hint;
mod destination;
mod diagnostics;
mod error;
mod foreign_cleanup;
mod maintenance;
mod meta;
mod recovery_kit;
mod removable;
mod restic_install;
mod restic_status;
mod restore;
mod run;
mod runtime;
mod schedule;
mod shutdown;
mod snapshot_delete;
mod state;

pub(crate) use adopt::adopt_backups_async;
pub(crate) use adopt::{list_adoptable_backups_unlocked, repository_summary_unlocked};
pub(crate) use backup::previews::preview_destination_maintenance_unlocked;
pub(crate) use backup::previews::{
    start_backup_dry_run_async, start_draft_backup_dry_run_async, start_retention_preview_async,
};
pub(crate) use backup::runner::{start_backup_async, start_backup_override_async};
pub(crate) use backup::{
    add_exclude_rule_for_item_unlocked, detect_source_unlocked, format_exclude_rule_for_item,
    get_run_detail_unlocked, mounts_below_source_unlocked,
};
pub(crate) use change_password::change_repository_password_unlocked;
pub(crate) use close_hint::window_closed;
pub(crate) use destination::availability::unlock_destination_async;
pub(crate) use destination::availability::{
    drain_queued_backups_async, eject_destination, refresh_availability_unlocked,
    trigger_background_availability_probe,
};
pub(crate) use destination::connect::{
    connect_destination_unlocked, dismiss_old_daily_key_offer_unlocked,
    remove_old_daily_key_unlocked,
};
pub(crate) use destination::host_keys::{replace_host_key_unlocked, trust_host_key_unlocked};
pub(crate) use destination::update::update_destination_unlocked;
pub(crate) use destination::{
    add_destination_unlocked, remove_destination_unlocked, test_destination_connection_unlocked,
    update_destination_password_unlocked,
};
pub(crate) use diagnostics::build_diagnostic_report_unlocked;
pub(crate) use foreign_cleanup::{
    execute_foreign_cleanup_async, get_foreign_cleanup_inventory_unlocked,
    start_foreign_cleanup_preview_async,
};
pub(crate) use maintenance::{run_destination_maintenance_async, start_all_backups_async};
pub(crate) use recovery_kit::{
    KitRequest, activate_recovery_kit_unlocked, remove_key_unlocked, test_recovery_kit_unlocked,
};
pub(crate) use restic_install::{remove_app_managed_restic, start_restic_install_async};
pub(crate) use restore::mount::{
    force_unmount_destination, mount_destination, reap_dead_mounts, unmount_destination,
};
pub(crate) use restore::runner::start_restore_async;
pub(crate) use restore::snapshot_queries::start_snapshot_query_async;
pub(crate) use restore::snapshots::{
    list_backup_snapshots_unlocked, list_destination_snapshots_unlocked,
};
pub use runtime::run_daemon;
pub use shutdown::install_stop_signal;
pub(crate) use snapshot_delete::{delete_snapshots_async, start_delete_snapshots_preview_async};
pub(crate) use state::summary::StatePublication;
pub use state::{DaemonCore, DaemonOutcome, DaemonRunConfig, SimulatedOverallStatus};
pub(crate) use state::{refresh_probe_unlocked, set_restic_provider_unlocked};
