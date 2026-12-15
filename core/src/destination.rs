// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination initialization, connection verification, password updates, and preflight reachability checks.

pub mod connect;
pub mod credentials;
pub mod generic;
pub mod input;
pub mod known_hosts;
pub mod local;
mod probe;
mod probe_classify;
pub mod repo_identity;
pub mod s3;
mod setup;
pub mod sftp;
mod sftp_probe;
pub mod types;
pub mod update;

pub(crate) use probe::explain_sftp_failure;
pub(crate) use probe_classify::retry_error_reason;
pub use setup::{
    DEFAULT_CONNECT_TIMEOUT, DestinationError, DestinationSetupMode, PasswordUpdateResult,
    PreparedRepository, RepoPasswordDelivery, RepositoryProbe,
    check_existing_repository_with_delivery, check_existing_repository_with_fallback,
    is_repository_write_refused, list_snapshots_with_password_delivery,
    preflight_availability_with_restic, preflight_check_destination, preflight_check_with_restic,
    prepare_connect_with_fallback, prepare_repository, probe_new_repository, probe_repository,
    reachability, remove_destination_secrets, setup_destination, verify_and_update_stored_password,
};
pub(crate) use setup::{
    cat_config_args, dump_with_password_delivery, init_args, verify_sftp_host_key,
};

#[cfg(test)]
use probe::{ProbeOutput, ProbeRuntime, run_with_temp_repo_password_file};
#[cfg(test)]
use probe_classify::{classify_probe, conclusive_retry_error, is_missing_bucket};
#[cfg(test)]
use setup::{is_permission_denied_error, mode_subcommand};

#[cfg(test)]
mod tests;
