// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

pub mod key_flow_fake;
pub mod zurich;

use std::path::{Path, PathBuf};

use kestic_core::keys::flow::KeyFlowError;
pub use kestic_test_support::restic_rig::{
    ResticRig, TempResticEnv, execute_backup, execute_backup_dry_run, restic_cache_dir,
};
pub use kestic_test_support::restic_versions::{self, VersionDependent};

/// `(label, binary_path)` of the current restic only; see [`restic_versions`] for when a test
/// runs against both versions instead ([`restic_binaries_all`]).
///
/// Each path is an isolation wrapper: restic child processes always run with `HOME` and all
/// `XDG_*` directories inside `target/tmp`, never in the real user profile.
pub fn restic_binaries_latest() -> Vec<(&'static str, PathBuf)> {
    isolated(restic_versions::latest())
}

/// `(label, binary_path)` of restic 0.18.0 and of the current restic for a test whose behaviour
/// differs between them (`reason`); isolation wrappers like [`restic_binaries_latest`].
pub fn restic_binaries_all(reason: VersionDependent) -> Vec<(&'static str, PathBuf)> {
    isolated(restic_versions::all(reason))
}

fn isolated(binaries: Vec<(&'static str, PathBuf)>) -> Vec<(&'static str, PathBuf)> {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
    binaries
        .into_iter()
        .map(|(label, real)| {
            (
                label,
                kestic_test_support::restic_rig::isolated_restic(root, &real, label),
            )
        })
        .collect()
}

/// The wrapped latest restic, for scenarios that need only one binary.
pub fn latest_restic() -> PathBuf {
    kestic_test_support::restic_rig::latest_restic(Path::new(env!("CARGO_TARGET_TMPDIR")))
}

/// The kind of a key-flow error, without the values it carries, for assertion messages.
pub fn flow_error_kind(err: &KeyFlowError) -> &'static str {
    match err {
        KeyFlowError::RuntimeDir(_) => "RuntimeDir(..)",
        KeyFlowError::PasswordUnusable(_) => "PasswordUnusable(..)",
        KeyFlowError::PasswordInUse => "PasswordInUse",
        KeyFlowError::NotConfirmed => "NotConfirmed",
        KeyFlowError::StoredPasswordWrong => "StoredPasswordWrong",
        KeyFlowError::NotAdded => "NotAdded",
        KeyFlowError::Unverifiable { .. } => "Unverifiable { .. }",
        KeyFlowError::ProofFailed => "ProofFailed",
        KeyFlowError::SecretNotSecured(_) => "SecretNotSecured(..)",
        KeyFlowError::RemovalRefused(_) => "RemovalRefused(..)",
        KeyFlowError::NotRemoved => "NotRemoved",
        KeyFlowError::StayingKeyLost => "StayingKeyLost",
        KeyFlowError::SecretStoreLocked(_) => "SecretStoreLocked",
        KeyFlowError::ReadOnlyRepository(_) => "ReadOnlyRepository(..)",
        KeyFlowError::Failed { .. } => "Failed { .. }",
    }
}

/// The kind of a key-flow result, without the values it carries, for assertion messages.
pub fn flow_result_kind<T>(result: &Result<T, KeyFlowError>) -> &'static str {
    match result {
        Ok(_) => "Ok(..)",
        Err(err) => flow_error_kind(err),
    }
}
