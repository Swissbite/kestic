// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Diagnostic report generation, shared log/config redaction, and safe file export (FR-50).

use crate::clock::Clock;
use crate::config::AppConfig;
use crate::destination::local::{NotALocalPath, local_path_from_dialog_url};
use crate::keys::recovery_kit::redact_recovery_passphrases;
use crate::model::{DestinationKind, Run, RunKind};
use crate::process::bounded_command::{OUTPUT_LIMIT, output_within};
use crate::restic::command_kinds::{
    counts_as_secret, redact_option_secrets_with, redact_url_passwords_with,
};
use crate::restic::redact_secrets;
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

/// Replacement token used for redacted values in diagnostic reports (matches log redaction).
pub const DIAGNOSTIC_REDACTED: &str = "***REDACTED***";
/// Default number of days of daemon journal entries included in a diagnostic report.
pub const DEFAULT_JOURNAL_DAYS: i64 = 7;
/// Maximum number of journal lines kept in a diagnostic report.
pub const MAX_JOURNAL_LINES: usize = 2000;
/// Maximum number of recent runs included in a diagnostic report.
pub const MAX_DIAGNOSTIC_RUNS: usize = 50;

const JOURNAL_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_UNTRUSTED_LABEL_LEN: usize = 128;

const SAFE_KEY_SUFFIXES: [&str; 10] = [
    "_file", "_ref", "_refs", "_key_id", "_key_ids", "_via_env", "_path", "_count", "_status",
    "_kind",
];

const ASSIGNMENT_SECRET_PARTS: [&str; 9] = [
    "password",
    "passphrase",
    "passwd",
    "secret",
    "token",
    "credential",
    "bearer",
    "access_key",
    "sas",
];

/// Output of reading daemon journal lines for diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalOutput {
    pub lines: Vec<String>,
    pub truncated: bool,
}

/// Source of daemon journal lines, injectable for isolated tests.
pub trait JournalReader: Send + Sync {
    fn read_lines(&self, since: OffsetDateTime, max_lines: usize) -> Result<JournalOutput, String>;
}

/// Systemd user journal reader invoking `journalctl` with a bounded timeout and output limit.
#[derive(Debug, Clone)]
pub struct SystemJournalReader {
    program: PathBuf,
    timeout: Duration,
}

impl Default for SystemJournalReader {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemJournalReader {
    /// Creates a reader using `journalctl` from `PATH`.
    pub fn new() -> Self {
        Self {
            program: PathBuf::from("journalctl"),
            timeout: JOURNAL_TIMEOUT,
        }
    }

    /// Creates a reader invoking an explicit `journalctl` binary path (used in tests).
    pub fn with_program(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            timeout: JOURNAL_TIMEOUT,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

impl JournalReader for SystemJournalReader {
    fn read_lines(&self, since: OffsetDateTime, max_lines: usize) -> Result<JournalOutput, String> {
        let utc = since.to_offset(UtcOffset::UTC);
        let since_str = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
            utc.year(),
            u8::from(utc.month()),
            utc.day(),
            utc.hour(),
            utc.minute(),
            utc.second()
        );
        let max_arg = max_lines.max(1).to_string();
        let mut cmd = Command::new(&self.program);
        cmd.args([
            "--user",
            "--no-pager",
            "--output=short-iso",
            "--since",
            &since_str,
            "--lines",
            &max_arg,
            "_COMM=kestic",
            "+",
            "SYSLOG_IDENTIFIER=kestic",
            "+",
            "_SYSTEMD_USER_UNIT=app-net.daester.Kestic.daemon@autostart.service",
        ]);
        let output =
            output_within(cmd, self.timeout).map_err(|e| format!("journalctl failed: {e}"))?;
        if !output.status.success() {
            let err_text = String::from_utf8_lossy(&output.stderr);
            let detail = err_text.trim();
            return Err(if detail.is_empty() {
                format!("journalctl exited with {}", output.status)
            } else {
                format!("journalctl exited with {}: {detail}", output.status)
            });
        }
        let byte_limit = usize::try_from(OUTPUT_LIMIT).unwrap_or(usize::MAX);
        let mut truncated = output.stdout.len() >= byte_limit;
        let decoded = String::from_utf8_lossy(&output.stdout);
        let mut lines: Vec<String> = decoded
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with("-- No entries --"))
            .map(ToOwned::to_owned)
            .collect();
        if lines.len() > max_lines {
            let drop_count = lines.len() - max_lines;
            lines.drain(..drop_count);
            truncated = true;
        }
        Ok(JournalOutput { lines, truncated })
    }
}

/// Version and build commit of a Kestic binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticBuildStamp {
    pub version: String,
    pub commit: String,
}

/// Status and version details of `restic` for the diagnostic report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticResticInfo {
    pub configured_provider: String,
    pub active_source: Option<String>,
    pub version: Option<String>,
    pub binary_path: Option<String>,
    pub system_version: Option<String>,
    pub app_managed_version: Option<String>,
    pub available: bool,
    pub detail: Option<String>,
}

/// State of `config.toml` when building a diagnostic report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiagnosticConfigSource {
    Loaded(AppConfig),
    Unreadable {
        error: String,
        raw_content: Option<String>,
    },
    Missing,
}

/// Inputs required to render a redacted diagnostic report.
#[derive(Debug, Clone)]
pub struct DiagnosticReportInput {
    pub generated_at: OffsetDateTime,
    pub gui_build: Option<DiagnosticBuildStamp>,
    pub daemon_build: DiagnosticBuildStamp,
    pub restic: DiagnosticResticInfo,
    pub secret_store_note: String,
    pub journal_since: OffsetDateTime,
    pub journal: Result<JournalOutput, String>,
    pub runs: Vec<Run>,
    pub config: DiagnosticConfigSource,
}

/// Errors when writing a diagnostic report to a user-selected file.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DiagnosticFileError {
    #[error("file already exists")]
    Exists,
    #[error("{0}")]
    Failed(String),
}

/// Default filename for a diagnostic export on the current UTC date from `clock`.
pub fn suggested_filename(clock: &dyn Clock) -> String {
    let date = clock.now_utc().to_offset(UtcOffset::UTC).date();
    format!(
        "kestic-diagnostics-{:04}-{:02}-{:02}.txt",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

/// Sanitizes untrusted metadata strings (such as D-Bus-supplied GUI build stamps) by replacing
/// control characters with spaces and capping length.
pub fn sanitize_untrusted_label(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_UNTRUSTED_LABEL_LEN));
    for ch in raw.chars() {
        if ch.is_control() {
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
        if out.len() >= MAX_UNTRUSTED_LABEL_LEN {
            break;
        }
    }
    out.trim().to_string()
}

/// Returns a copy of `config` with any secret-bearing fields redacted and any extracted secrets.
pub fn sanitize_config(config: &AppConfig) -> (AppConfig, Vec<String>) {
    let mut sanitized = config.clone();
    let mut extracted = Vec::new();
    for dest in &mut sanitized.destinations {
        match &mut dest.kind {
            DestinationKind::Rest { url, .. } => {
                *url = redact_url_passwords_with(url, DIAGNOSTIC_REDACTED);
            }
            DestinationKind::S3 { endpoint, .. } => {
                *endpoint = redact_url_passwords_with(endpoint, DIAGNOSTIC_REDACTED);
            }
            DestinationKind::Generic { url, env } => {
                *url = redact_option_secrets_with(
                    &redact_url_passwords_with(url, DIAGNOSTIC_REDACTED),
                    DIAGNOSTIC_REDACTED,
                );
                for var in env {
                    if var.secret || counts_as_secret(&var.name) {
                        if let Some(val) = var.value.take()
                            && !val.is_empty()
                        {
                            extracted.push(val);
                            var.value = Some(DIAGNOSTIC_REDACTED.to_string());
                        }
                    } else if let Some(val) = &mut var.value {
                        *val = redact_option_secrets_with(
                            &redact_url_passwords_with(val, DIAGNOSTIC_REDACTED),
                            DIAGNOSTIC_REDACTED,
                        );
                    }
                }
            }
            DestinationKind::Local { .. } | DestinationKind::Sftp { .. } => {}
        }
    }
    (sanitized, extracted)
}

/// Passes `text` through the shared log redaction pipeline and structural redaction rules.
pub fn redact_diagnostic_text(text: &str, secrets: &[&str]) -> String {
    let step1 = redact_secrets(text, secrets);
    let step2 = redact_url_passwords_with(&step1, DIAGNOSTIC_REDACTED);
    let step3 = redact_option_secrets_with(&step2, DIAGNOSTIC_REDACTED);
    let step4 = redact_recovery_passphrases(&step3, DIAGNOSTIC_REDACTED);
    redact_secret_assignments_and_auth(&step4)
}

fn redact_secret_assignments_and_auth(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for chunk in text.split_inclusive('\n') {
        let (line, nl) = match chunk.strip_suffix('\n') {
            Some(l) => (l, "\n"),
            None => (chunk, ""),
        };
        out.push_str(&redact_assignment_line(line));
        out.push_str(nl);
    }
    out
}

fn redact_assignment_line(line: &str) -> String {
    if let Some(auth_idx) = find_ascii_case_insensitive(line, "authorization:") {
        let prefix = &line[..auth_idx + "authorization:".len()];
        return format!("{prefix} {DIAGNOSTIC_REDACTED}");
    }
    let Some(eq_idx) = line.find('=') else {
        return line.to_string();
    };
    let lhs = &line[..eq_idx];
    let key = lhs
        .trim()
        .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .next()
        .unwrap_or("");
    if !is_assignment_secret_key(key) {
        return line.to_string();
    }
    let rhs = &line[eq_idx + 1..];
    let leading_ws: String = rhs.chars().take_while(|c| c.is_whitespace()).collect();
    let val = rhs[leading_ws.len()..].trim_end();
    if val.is_empty() || val == "\"\"" || val == "''" {
        return line.to_string();
    }
    let quoted = val.starts_with('"') && val.ends_with('"') && val.len() >= 2;
    let single_quoted = val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2;
    let redacted_rhs = if quoted {
        format!("\"{DIAGNOSTIC_REDACTED}\"")
    } else if single_quoted {
        format!("'{DIAGNOSTIC_REDACTED}'")
    } else {
        DIAGNOSTIC_REDACTED.to_string()
    };
    format!("{lhs}={leading_ws}{redacted_rhs}")
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    haystack
        .to_ascii_lowercase()
        .find(&needle.to_ascii_lowercase())
}

fn is_assignment_secret_key(key: &str) -> bool {
    if key.is_empty() {
        return false;
    }
    let lower = key.to_ascii_lowercase();
    if lower == "restic_password_command" || SAFE_KEY_SUFFIXES.iter().any(|s| lower.ends_with(s)) {
        return false;
    }
    counts_as_secret(key)
        || ASSIGNMENT_SECRET_PARTS
            .iter()
            .any(|part| lower.contains(part))
}

/// Renders the full diagnostic report and redacts the entire text through the shared pipeline.
pub fn build_diagnostic_report(input: &DiagnosticReportInput, extra_secrets: &[&str]) -> String {
    let mut owned_secrets: Vec<String> = Vec::new();
    let config_section = render_config_section(&input.config, &mut owned_secrets);

    let mut report = String::with_capacity(8192);
    let _ = writeln!(report, "# Kestic Diagnostic Report");
    let _ = writeln!(report, "Generated: {}", format_rfc3339(input.generated_at));
    let _ = writeln!(report);
    append_versions_section(&mut report, input);
    append_restic_section(&mut report, &input.restic);
    append_runs_section(&mut report, &input.runs);
    append_journal_section(&mut report, input.journal_since, &input.journal);
    let _ = writeln!(report, "## Configuration (without secrets)");
    report.push_str(&config_section);

    let mut all_secrets: Vec<&str> = Vec::with_capacity(extra_secrets.len() + owned_secrets.len());
    all_secrets.extend_from_slice(extra_secrets);
    all_secrets.extend(owned_secrets.iter().map(String::as_str));
    redact_diagnostic_text(&report, &all_secrets)
}

fn format_rfc3339(at: OffsetDateTime) -> String {
    at.to_offset(UtcOffset::UTC)
        .replace_nanosecond(0)
        .unwrap_or(at)
        .format(&Rfc3339)
        .unwrap_or_else(|_| at.unix_timestamp().to_string())
}

fn append_versions_section(out: &mut String, input: &DiagnosticReportInput) {
    let _ = writeln!(out, "## Kestic Version");
    if let Some(gui) = &input.gui_build {
        let ver = sanitize_untrusted_label(&gui.version);
        let commit = sanitize_untrusted_label(&gui.commit);
        let _ = writeln!(out, "GUI: {} ({})", non_empty(&ver), non_empty(&commit));
    } else {
        let _ = writeln!(out, "GUI: unknown");
    }
    let daemon_ver = sanitize_untrusted_label(&input.daemon_build.version);
    let daemon_commit = sanitize_untrusted_label(&input.daemon_build.commit);
    let _ = writeln!(
        out,
        "Background service: {} ({})",
        non_empty(&daemon_ver),
        non_empty(&daemon_commit)
    );
    let _ = writeln!(out, "Secret store: {}", input.secret_store_note);
    let _ = writeln!(out);
}

fn non_empty(value: &str) -> &str {
    if value.is_empty() { "unknown" } else { value }
}

fn append_restic_section(out: &mut String, restic: &DiagnosticResticInfo) {
    let _ = writeln!(out, "## restic");
    let _ = writeln!(out, "Configured source: {}", restic.configured_provider);
    let _ = writeln!(
        out,
        "Active source: {}",
        restic.active_source.as_deref().unwrap_or("none")
    );
    let _ = writeln!(
        out,
        "Version: {}",
        restic.version.as_deref().unwrap_or("unavailable")
    );
    let _ = writeln!(
        out,
        "Binary path: {}",
        restic.binary_path.as_deref().unwrap_or("unavailable")
    );
    if let Some(sys) = &restic.system_version {
        let _ = writeln!(out, "System restic version: {sys}");
    }
    if let Some(app) = &restic.app_managed_version {
        let _ = writeln!(out, "App-managed restic version: {app}");
    }
    let _ = writeln!(out, "Available: {}", restic.available);
    if let Some(detail) = &restic.detail
        && !detail.trim().is_empty()
    {
        let _ = writeln!(out, "Detail: {}", detail.trim());
    }
    let _ = writeln!(out);
}

fn append_runs_section(out: &mut String, runs: &[Run]) {
    let _ = writeln!(out, "## Recent Runs");
    if runs.is_empty() {
        let _ = writeln!(out, "(no recorded runs)");
        let _ = writeln!(out);
        return;
    }
    let shown = runs.len().min(MAX_DIAGNOSTIC_RUNS);
    if runs.len() > shown {
        let _ = writeln!(out, "(showing newest {shown} of {} runs)", runs.len());
    }
    for run in runs.iter().take(shown) {
        let kind = match &run.kind {
            RunKind::Backup { backup_id } => format!("backup:{backup_id}"),
            RunKind::Maintenance => "maintenance".to_string(),
            RunKind::Restore {
                backup_id: Some(id),
            } => format!("restore:{id}"),
            RunKind::Restore { backup_id: None } => "restore".to_string(),
            RunKind::Meta {
                backup_id: Some(id),
            } => format!("meta:{id}"),
            RunKind::Meta { backup_id: None } => "meta".to_string(),
        };
        let finished = run
            .finished_at
            .map_or_else(|| "-".to_string(), format_rfc3339);
        let duration = run
            .duration_ms
            .map_or_else(|| "-".to_string(), |ms| format!("{ms}ms"));
        let exit = run
            .exit_code
            .map_or_else(|| "-".to_string(), |c| c.to_string());
        let _ = writeln!(
            out,
            "- id={} kind={} dest={} status={} started={} finished={} duration={} exit_code={}",
            run.id,
            kind,
            run.destination_id,
            run.status.wire_name(),
            format_rfc3339(run.started_at),
            finished,
            duration,
            exit,
        );
        if let Some(err) = run.error_kind {
            let _ = writeln!(out, "  error_kind={}", err.as_str());
        }
        if let Some(reason) = run.pending_reason {
            let _ = writeln!(out, "  pending_reason={}", reason.wire_name());
        }
        if let Some(interruption) = run.interruption_reason {
            let _ = writeln!(out, "  interruption_reason={}", interruption.as_str());
        }
        if let Some(summary) = &run.summary_message {
            let _ = writeln!(out, "  summary={summary}");
        }
        for cmd in &run.commands {
            let _ = writeln!(
                out,
                "  cmd: {} {} (exit={}, duration={}ms, env_keys=[{}])",
                cmd.executable,
                cmd.args.join(" "),
                cmd.exit_code,
                cmd.duration_ms,
                cmd.env_keys.join(", "),
            );
        }
    }
    let _ = writeln!(out);
}

fn append_journal_section(
    out: &mut String,
    since: OffsetDateTime,
    journal: &Result<JournalOutput, String>,
) {
    let _ = writeln!(out, "## Daemon Journal (since {})", format_rfc3339(since));
    match journal {
        Ok(data) => {
            let mut kept = 0usize;
            for line in &data.lines {
                if let Some(ts) = line.split_whitespace().next()
                    && let Ok(parsed) = OffsetDateTime::parse(ts, &Rfc3339)
                    && parsed < since
                {
                    continue;
                }
                let _ = writeln!(out, "{line}");
                kept += 1;
            }
            if kept == 0 {
                let _ = writeln!(out, "(no journal entries in window)");
            } else if data.truncated {
                let _ = writeln!(out, "(journal output truncated to limits)");
            }
        }
        Err(err) => {
            let _ = writeln!(out, "(journal unavailable: {err})");
        }
    }
    let _ = writeln!(out);
}

fn render_config_section(
    config: &DiagnosticConfigSource,
    owned_secrets: &mut Vec<String>,
) -> String {
    match config {
        DiagnosticConfigSource::Loaded(cfg) => {
            let (sanitized, extracted) = sanitize_config(cfg);
            owned_secrets.extend(extracted);
            toml::to_string_pretty(&sanitized)
                .unwrap_or_else(|e| format!("(failed to serialize configuration: {e})\n"))
        }
        DiagnosticConfigSource::Unreadable { error, raw_content } => {
            let mut text = format!("(configuration unreadable: {error})\n");
            if let Some(raw) = raw_content {
                text.push_str("--- raw configuration (redacted) ---\n");
                text.push_str(raw);
                if !raw.ends_with('\n') {
                    text.push('\n');
                }
            }
            text
        }
        DiagnosticConfigSource::Missing => "(no configuration file present yet)\n".to_string(),
    }
}

/// Resolves a user-selected dialog URL or path for diagnostic saving, rejecting non-local, empty,
/// single-slash `file:/...`, or NUL-containing paths and redacting any URL credentials in errors.
pub fn resolve_diagnostic_save_path(url: &str) -> Result<PathBuf, NotALocalPath> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err(NotALocalPath(String::new()));
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("file:") && !lower.starts_with("file://") {
        return Err(NotALocalPath(trimmed.to_string()));
    }
    let path = local_path_from_dialog_url(trimmed)?;
    let bytes = path.as_os_str().as_bytes();
    if bytes.is_empty() || bytes.contains(&0) {
        return Err(NotALocalPath(trimmed.to_string()));
    }
    Ok(path)
}

/// Writes `content` to a new file at `path` with mode `0600` (`create_new`, never overwriting).
pub fn write_diagnostic_file(path: &Path, content: &str) -> Result<(), DiagnosticFileError> {
    write_diagnostic_file_with(path, |file| file.write_all(content.as_bytes()))
}

fn write_diagnostic_file_with(
    path: &Path,
    writer: impl FnOnce(&mut fs::File) -> std::io::Result<()>,
) -> Result<(), DiagnosticFileError> {
    if path.as_os_str().is_empty() {
        return Err(DiagnosticFileError::Failed("empty file path".to_string()));
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => DiagnosticFileError::Exists,
            _ => DiagnosticFileError::Failed(e.to_string()),
        })?;
    let written = file
        .set_permissions(fs::Permissions::from_mode(0o600))
        .and_then(|()| writer(&mut file))
        .and_then(|()| file.sync_all());
    drop(file);
    written.map_err(|e| {
        fs::remove_file(path).ok();
        DiagnosticFileError::Failed(e.to_string())
    })
}

#[cfg(test)]
mod tests;
