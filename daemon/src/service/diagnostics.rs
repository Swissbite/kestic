// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Builds redacted diagnostic reports for `ExportDiagnostics` without holding the `DaemonCore`
//! mutex across secret store, filesystem, or journal I/O.

use super::error::KesticServiceErr;
use super::state::DaemonCore;
use crate::dbus_api::{DiagnosticExportDto, ResticStatusDto, SecretStoreStatusDto};
use crate::{build_commit, daemon_version};
use kestic_core::destination::credentials::{
    SECRET_KIND_REST, SECRET_KIND_S3_ACCESS_KEY, SECRET_KIND_S3_SECRET_KEY,
};
use kestic_core::destination::generic::{
    secret_kind as generic_secret_kind, validate_variable_name,
};
use kestic_core::diagnostics::{
    DEFAULT_JOURNAL_DAYS, DiagnosticBuildStamp, DiagnosticConfigSource, DiagnosticReportInput,
    DiagnosticResticInfo, MAX_JOURNAL_LINES, build_diagnostic_report, suggested_filename,
};
use kestic_core::model::{Destination, Run};
use kestic_core::restic::SECRET_KIND_REPO;
use kestic_core::secrets::{SecretError, SecretStore, SecretValue};
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::ResticSourceCode;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex};
use time::{Duration, OffsetDateTime};

const MAX_RAW_CONFIG_BYTES: u64 = 256 * 1024;

struct ExportSnapshot {
    now: OffsetDateTime,
    suggested_name: String,
    config_path: std::path::PathBuf,
    has_config_file: bool,
    config_load_error: Option<String>,
    config: kestic_core::config::AppConfig,
    restic_dto: ResticStatusDto,
    secret_dto: SecretStoreStatusDto,
    runs: Vec<Run>,
    secret_store: Arc<dyn SecretStore + Send + Sync>,
    journal_reader: Arc<dyn kestic_core::diagnostics::JournalReader>,
    ephemeral_secrets: Vec<SecretValue>,
}

/// Generates a redacted [`DiagnosticExportDto`] for `ExportDiagnostics`.
pub(crate) fn build_diagnostic_report_unlocked(
    core: &Arc<Mutex<DaemonCore>>,
    gui_version: &str,
    gui_build_commit: &str,
) -> Result<DiagnosticExportDto, KesticServiceErr> {
    let snap = {
        let guard = core.lock_unpoisoned();
        let now = guard.clock.now_utc();
        let ephemeral_secrets = guard
            .ephemeral
            .old_daily_key_offers
            .values()
            .filter(|offer| offer.expires_at > now)
            .map(|offer| offer.recovery_passphrase().to_secret_value())
            .collect();
        let (restic_dto, secret_dto, _) = guard.probes.cached_probe.clone();
        let runs = guard
            .history
            .list_runs()
            .unwrap_or_else(|_| guard.caches.runs.clone());
        ExportSnapshot {
            now,
            suggested_name: suggested_filename(guard.clock.as_ref()),
            config_path: guard.config_path.clone(),
            has_config_file: guard.has_config_file,
            config_load_error: guard.config_load_error.clone(),
            config: guard.config.clone(),
            restic_dto,
            secret_dto,
            runs,
            secret_store: Arc::clone(&guard.secret_store),
            journal_reader: Arc::clone(&guard.journal_reader),
            ephemeral_secrets,
        }
    };

    let (mut secrets_owned, secret_store_note) = collect_all_secrets(
        &snap.config.destinations,
        &snap.runs,
        snap.secret_store.as_ref(),
        &snap.secret_dto,
    );
    secrets_owned.extend(snap.ephemeral_secrets);

    let secret_slices: Vec<&str> = secrets_owned
        .iter()
        .filter_map(|s| s.as_str().ok())
        .collect();

    let journal_since = snap.now - Duration::days(DEFAULT_JOURNAL_DAYS);
    let journal = snap
        .journal_reader
        .read_lines(journal_since, MAX_JOURNAL_LINES);

    let config_source = load_config_source(
        &snap.config_path,
        snap.has_config_file,
        snap.config_load_error,
        snap.config,
    );

    let gui_build = if gui_version.trim().is_empty() && gui_build_commit.trim().is_empty() {
        None
    } else {
        Some(DiagnosticBuildStamp {
            version: gui_version.to_string(),
            commit: gui_build_commit.to_string(),
        })
    };

    let input = DiagnosticReportInput {
        generated_at: snap.now,
        gui_build,
        daemon_build: DiagnosticBuildStamp {
            version: daemon_version().to_string(),
            commit: build_commit().to_string(),
        },
        restic: to_diagnostic_restic(&snap.restic_dto),
        secret_store_note,
        journal_since,
        journal,
        runs: snap.runs,
        config: config_source,
    };

    let report = build_diagnostic_report(&input, &secret_slices);
    Ok(DiagnosticExportDto {
        suggested_filename: snap.suggested_name,
        report,
    })
}

fn collect_all_secrets(
    destinations: &[Destination],
    runs: &[Run],
    store: &dyn SecretStore,
    last_probe: &SecretStoreStatusDto,
) -> (Vec<SecretValue>, String) {
    let mut owned = Vec::new();
    let mut notes: Vec<String> = Vec::new();

    if let Err(err) = store.check_availability() {
        notes.push(format_secret_err(&err));
    }

    let mut dest_kinds: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for dest in destinations {
        let kinds = dest_kinds.entry(dest.id.as_str().to_string()).or_default();
        kinds.insert(SECRET_KIND_REPO.to_string());
        for slot in dest.kind.backend_secret_slots() {
            kinds.insert(slot.kind);
        }
    }

    // Aggregate history slots across all runs per destination (even when `config.toml` failed to
    // parse or a destination's backend changed) so older runs' secrets are still collected.
    for run in runs {
        let kinds = dest_kinds
            .entry(run.destination_id.as_str().to_string())
            .or_default();
        kinds.insert(SECRET_KIND_REPO.to_string());
        kinds.insert(SECRET_KIND_REST.to_string());
        kinds.insert(SECRET_KIND_S3_ACCESS_KEY.to_string());
        kinds.insert(SECRET_KIND_S3_SECRET_KEY.to_string());
        for cmd in &run.commands {
            for env_key in &cmd.env_keys {
                if validate_variable_name(env_key).is_ok() {
                    kinds.insert(generic_secret_kind(env_key));
                }
            }
        }
    }

    for (dest_id, kinds) in dest_kinds {
        let kinds_vec: Vec<String> = kinds.into_iter().collect();
        collect_dest_secrets(&dest_id, &kinds_vec, store, &mut owned, &mut notes);
    }

    notes.sort();
    notes.dedup();
    let summary = if !notes.is_empty() {
        format!(
            "locked or partially unreadable ({}; structural redaction applied)",
            notes.join("; ")
        )
    } else if !last_probe.available {
        format!(
            "locked or unavailable ({})",
            last_probe.detail.as_deref().unwrap_or("last probe failed")
        )
    } else {
        "unlocked".to_string()
    };

    (owned, summary)
}

fn collect_dest_secrets(
    dest_id: &str,
    kinds: &[String],
    store: &dyn SecretStore,
    owned: &mut Vec<SecretValue>,
    notes: &mut Vec<String>,
) {
    for kind in kinds {
        match store.get_secret(dest_id, kind) {
            Ok(Some(val)) => {
                if val.as_str().is_err() {
                    notes.push("non-UTF-8 secret encountered".to_string());
                    let lossy = String::from_utf8_lossy(val.as_bytes()).into_owned();
                    owned.push(SecretValue::from_str_secret(lossy));
                }
                owned.push(val);
            }
            Ok(None) => {}
            Err(err) => {
                notes.push(format_secret_err(&err));
            }
        }
    }
}

fn format_secret_err(err: &SecretError) -> String {
    match err {
        SecretError::LockedOrPromptRequired(msg) => format!("locked: {msg}"),
        SecretError::BackendUnavailable(msg) => format!("unavailable: {msg}"),
        SecretError::InvalidUtf8 => "invalid UTF-8 secret".to_string(),
        SecretError::Io(msg) => format!("I/O error: {msg}"),
    }
}

fn load_config_source(
    config_path: &Path,
    has_config_file: bool,
    config_load_error: Option<String>,
    config: kestic_core::config::AppConfig,
) -> DiagnosticConfigSource {
    if let Some(err) = config_load_error {
        let (full_err, raw_content) = match read_bounded_lossy(config_path) {
            Ok(raw) => (err, Some(raw)),
            Err(read_err) => (format!("{err}; file read failed: {read_err}"), None),
        };
        DiagnosticConfigSource::Unreadable {
            error: full_err,
            raw_content,
        }
    } else if !has_config_file {
        DiagnosticConfigSource::Missing
    } else {
        DiagnosticConfigSource::Loaded(config)
    }
}

fn read_bounded_lossy(path: &Path) -> Result<String, std::io::Error> {
    let file = File::open(path)?;
    let mut buf = Vec::new();
    file.take(MAX_RAW_CONFIG_BYTES).read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn to_diagnostic_restic(dto: &ResticStatusDto) -> DiagnosticResticInfo {
    let configured_provider = match dto.source {
        ResticSourceCode::Automatic => "automatic",
        ResticSourceCode::System => "system",
        ResticSourceCode::AppManaged => "app_managed",
        ResticSourceCode::Custom => "custom",
    }
    .to_string();

    let active_source = if dto.valid {
        let same_path = |bin: &Option<crate::dbus_api::ResticBinaryDto>| {
            bin.as_ref()
                .is_some_and(|b| dto.binary_path.as_deref() == Some(b.path.as_str()))
        };
        Some(match dto.source {
            ResticSourceCode::Automatic => {
                if same_path(&dto.system) {
                    "automatic (system)".to_string()
                } else if same_path(&dto.app_managed) {
                    "automatic (app_managed)".to_string()
                } else {
                    "automatic".to_string()
                }
            }
            ResticSourceCode::System => "system".to_string(),
            ResticSourceCode::AppManaged => "app_managed".to_string(),
            ResticSourceCode::Custom => "custom".to_string(),
        })
    } else {
        None
    };

    DiagnosticResticInfo {
        configured_provider,
        active_source,
        version: dto.version.clone(),
        binary_path: dto.binary_path.clone(),
        system_version: dto.system.as_ref().and_then(|s| s.version.clone()),
        app_managed_version: dto.app_managed.as_ref().and_then(|a| a.version.clone()),
        available: dto.valid,
        detail: dto.detail.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kestic_core::clock::{Clock, FakeClock};
    use kestic_core::destination::generic::EnvVar;
    use kestic_core::model::{Backup, CommandRecord, DestinationKind, RunStatus, Source};
    use kestic_core::secrets::InMemorySecretStore;
    use std::path::PathBuf;
    use time::macros::datetime;

    /// AC-M7-425-2, AC-M7-425-3: `collect_all_secrets` aggregates env keys across all runs (even
    /// older runs or configured destinations) and picks up non-keyword generic secret keys.
    #[test]
    fn ac_m7_425_2_collect_all_secrets_aggregates_all_runs_and_custom_keys() {
        let clock = FakeClock::new(datetime!(2026-12-09 16:00:00 UTC));
        let dest = Destination::new(
            "Local",
            DestinationKind::Local {
                path: PathBuf::from("/tmp/repo"),
            },
        )
        .expect("dest");
        let older_dest = Destination::new(
            "OldGeneric",
            DestinationKind::Generic {
                url: "rclone::sftp:/b".to_string(),
                env: vec![EnvVar {
                    name: "CUSTOM_FIELD".to_string(),
                    secret: true,
                    value: None,
                }],
            },
        )
        .expect("old dest");
        let backup =
            Backup::new("Home", Source::folder("/home/a"), older_dest.id.clone()).expect("b");

        let mut old_run = Run::new_backup(&clock, &backup).expect("old run");
        old_run.commands.push(CommandRecord {
            executable: "restic".to_string(),
            args: vec![],
            env_keys: vec![
                "RESTIC_PASSWORD_COMMAND".to_string(),
                "CUSTOM_FIELD".to_string(),
                "RESTIC_CUSTOM_TOKEN".to_string(),
            ],
            started_at: clock.now_utc(),
            duration_ms: 10,
            exit_code: 0,
        });
        old_run.finish(&clock, RunStatus::Ok, Some(0));

        let newer_empty_run = Run::new_backup(&clock, &backup).expect("new empty run");

        let store = InMemorySecretStore::new();
        store
            .set_secret(
                older_dest.id.as_str(),
                &generic_secret_kind("CUSTOM_FIELD"),
                &SecretValue::from_str_secret("CustomNonKeywordSecret42"),
            )
            .expect("set generic secret");
        store
            .set_secret(
                older_dest.id.as_str(),
                &generic_secret_kind("RESTIC_CUSTOM_TOKEN"),
                &SecretValue::from_str_secret("ResticCustomTokenSecret77"),
            )
            .expect("set custom restic secret");
        store
            .set_secret(
                dest.id.as_str(),
                SECRET_KIND_REPO,
                &SecretValue::from_str_secret("ConfiguredRepoSecret99"),
            )
            .expect("set repo secret");

        let probe = SecretStoreStatusDto {
            available: true,
            locked: false,
            detail: None,
        };
        let (secrets, summary) =
            collect_all_secrets(&[dest], &[newer_empty_run, old_run], &store, &probe);
        assert_eq!(summary, "unlocked");
        let raw_values: Vec<&str> = secrets.iter().filter_map(|s| s.as_str().ok()).collect();
        assert!(
            raw_values.contains(&"CustomNonKeywordSecret42"),
            "older run custom env secret must be collected even when newer run has no commands"
        );
        assert!(
            raw_values.contains(&"ResticCustomTokenSecret77"),
            "older run custom RESTIC_* generic env secret must be collected"
        );
        assert!(
            raw_values.contains(&"ConfiguredRepoSecret99"),
            "configured destination repo secret must be collected"
        );
    }
}
