// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Restic command construction, secret redaction, shell formatting, and environment isolation.

use crate::destination::credentials::{BackendCredentials, BackendSecretSlot};
use crate::destination::sftp;
use crate::model::{Destination, DestinationId};
use crate::restic::Transport;
use crate::secrets::{SecretError, SecretStore, SecretValue};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use thiserror::Error;

/// Secret kind selector passed to `kestic secret get <dest-id> [kind]`.
pub const SECRET_KIND_REPO: &str = "repo";
pub use crate::destination::credentials::SECRET_KIND_REST;

/// The variables [`remove_inherited_restic_access`] removes.
pub(crate) const INHERITED_RESTIC_ACCESS: [&str; 5] = [
    "RESTIC_PASSWORD",
    "RESTIC_PASSWORD_FILE",
    "RESTIC_REPOSITORY_FILE",
    "RESTIC_TLS_CLIENT_CERT",
    "RESTIC_CACERT",
];

/// Replaces any known secret values in `text` with `***REDACTED***`, also where restic wrote
/// them escaped inside a JSON message, TOML string, shell quote, or Rust debug format.
pub fn redact_secrets(text: &str, secrets: &[&str]) -> String {
    let mut forms: Vec<String> = Vec::with_capacity(secrets.len() * 8);
    let push_with_json = |forms: &mut Vec<String>, variant: String| {
        if variant.is_empty() {
            return;
        }
        let go = go_json_escaped(&variant);
        if go != variant {
            let rfc = json_escaped(&variant, true);
            if rfc != go {
                forms.push(rfc);
            }
            forms.push(go);
        }
        forms.push(variant);
    };
    for secret in secrets.iter().filter(|s| !s.is_empty()) {
        if secret.contains('\'') {
            push_with_json(&mut forms, secret.replace('\'', "'\\''"));
            push_with_json(&mut forms, secret.replace('\'', "'\"'\"'"));
        }
        let shlex_quoted = quote_shell(secret);
        if shlex_quoted != *secret {
            if let Some(inner) = shlex_quoted
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
            {
                push_with_json(&mut forms, inner.to_string());
            }
            for raw_prefix in ["", "$x", "x ", "x\\"] {
                for raw_suffix in ["", "$x", " x", "\\x"] {
                    if raw_prefix.is_empty() && raw_suffix.is_empty() {
                        continue;
                    }
                    let quoted = quote_shell(&format!("{raw_prefix}{secret}{raw_suffix}"));
                    if let Some(mid) = strip_shlex_affixes(&quoted, raw_prefix, raw_suffix)
                        && !mid.is_empty()
                    {
                        push_with_json(&mut forms, mid.to_string());
                    }
                }
            }
            push_with_json(&mut forms, shlex_quoted);
        }
        let dq = shell_double_quoted_escaped(secret);
        if dq != *secret {
            push_with_json(&mut forms, dq);
        }
        let dbg = format!("{secret:?}");
        if let Some(inner) = dbg.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
            && inner != *secret
        {
            push_with_json(&mut forms, inner.to_string());
        }
        push_with_json(&mut forms, (*secret).to_string());
    }
    // Longest first: a secret that contains a shorter one must not be cut apart before its turn.
    forms.sort_by_key(|s| std::cmp::Reverse(s.len()));
    forms.dedup();
    let mut out = text.to_string();
    for form in forms {
        out = out.replace(&form, "***REDACTED***");
    }
    out
}

fn strip_shlex_affixes<'a>(quoted: &'a str, raw_prefix: &str, raw_suffix: &str) -> Option<&'a str> {
    let after_prefix = match raw_prefix {
        "" => quoted,
        "$x" => quoted.strip_prefix("'$x")?,
        "x " => quoted.strip_prefix("'x ")?,
        "x\\" => quoted.strip_prefix("\"x\\\\")?,
        _ => return None,
    };
    match raw_suffix {
        "" => Some(after_prefix),
        "$x" => after_prefix.strip_suffix("$x'"),
        " x" => after_prefix
            .strip_suffix(" x'")
            .or_else(|| after_prefix.strip_suffix(" x\"")),
        "\\x" => after_prefix.strip_suffix("\\\\x\""),
        _ => None,
    }
}

fn shell_double_quoted_escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | '"' | '$' | '`') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `text` as Go's `encoding/json` writes it inside a JSON string (restic's `--json` output),
/// without the quotes: besides quotes, backslashes and control characters it escapes `<`, `>`,
/// `&`, U+2028 and U+2029.
fn go_json_escaped(text: &str) -> String {
    json_escaped(text, false)
}

fn json_escaped(text: &str, short_bf: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' if short_bf => out.push_str("\\b"),
            '\x0c' if short_bf => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' if !short_bf => {
                out.push_str(&format!("\\u{:04x}", u32::from(c)));
            }
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out
}

/// Errors encountered before or while spawning a restic child process.
#[derive(Debug, Error)]
pub enum ResticRunError {
    #[error("failed to read repository secret: {0}")]
    Secret(#[from] SecretError),
    #[error("missing backend credential `{kind}` in secret store for destination `{destination}`")]
    MissingBackendSecret {
        destination: DestinationId,
        kind: String,
    },
    /// The destination's backend needs one of the credential variables `variables` entered in
    /// the destination itself, and none is (an `azure:` or `gs:` destination).
    #[error("destination `{destination}` needs one of these variables entered in it: {variables}")]
    CredentialsNotEntered {
        destination: DestinationId,
        variables: String,
    },
    #[error("failed to spawn restic command: {0}")]
    Io(#[from] std::io::Error),
}

/// Specification for running a restic command safely via `RESTIC_PASSWORD_COMMAND`.
#[derive(Debug, Clone)]
pub struct ResticCommandSpec {
    pub restic_binary: PathBuf,
    pub kestic_binary: PathBuf,
    pub destination_id: DestinationId,
    pub(crate) repository_uri: String,
    /// How restic reaches the destination (which error output can name ssh or a host key).
    pub(crate) transport: Transport,
    /// Backend options (`-o key=value`) after the repository: `sftp.args` for SFTP.
    pub(crate) backend_options: Vec<String>,
    pub subcommand_args: Vec<String>,
    /// Name prefixes of variables in the caller's environment restic must not see (inherited
    /// backend credentials and settings).
    pub(crate) backend_env_cleared_prefixes: Vec<&'static str>,
    /// Backend variables that are not secret (REST user name, S3 region).
    pub(crate) backend_env: Vec<(String, String)>,
    /// Backend credentials restic reads from the environment.
    pub(crate) backend_secret_slots: Vec<BackendSecretSlot>,
    pub low_priority: bool,
    pub json_output: bool,
    pub password_via_env: bool,
    pub password_command_override: Option<String>,
    pub(crate) password_file_override: Option<PathBuf>,
    pub cache_dir: Option<PathBuf>,
    /// Bytes written to restic's standard input (`backup --stdin`); `None` gives restic no input.
    pub(crate) stdin: Option<Arc<[u8]>>,
}

impl ResticCommandSpec {
    /// Creates a new specification for running restic against `destination`.
    pub fn for_destination(
        restic_binary: impl Into<PathBuf>,
        kestic_binary: impl Into<PathBuf>,
        destination: &Destination,
        subcommand_args: Vec<String>,
    ) -> Self {
        Self {
            restic_binary: restic_binary.into(),
            kestic_binary: kestic_binary.into(),
            destination_id: destination.id.clone(),
            repository_uri: destination.kind.repository_uri(),
            transport: Transport::of(&destination.kind),
            backend_options: destination.kind.restic_backend_options(),
            subcommand_args,
            backend_env_cleared_prefixes: destination.kind.backend_env_cleared_prefixes(),
            backend_env: destination.kind.backend_plain_env(),
            backend_secret_slots: destination.kind.backend_secret_slots(),
            low_priority: true,
            json_output: true,
            password_via_env: destination.password_via_env,
            password_command_override: None,
            password_file_override: None,
            cache_dir: None,
            stdin: None,
        }
    }

    /// Lets ssh read `config` instead of the user's configuration when restic reaches an SFTP
    /// destination (see [`crate::destination::sftp::KnownHostsPaths::ssh_config`]); other
    /// destinations are left as they are.
    #[must_use]
    pub(crate) fn with_ssh_config(mut self, config: Option<&Path>) -> Self {
        if self.transport == Transport::Sftp {
            self.backend_options = sftp::restic_options(config);
        }
        self
    }

    /// Sets an explicit `RESTIC_CACHE_DIR` for this command invocation.
    pub fn with_cache_dir(mut self, dir: Option<&Path>) -> Self {
        self.cache_dir = dir.map(Path::to_path_buf);
        self
    }

    /// Creates a specification for running `restic unlock` against `destination`.
    pub fn unlock(
        restic_binary: impl Into<PathBuf>,
        kestic_binary: impl Into<PathBuf>,
        destination: &Destination,
    ) -> Self {
        let mut spec = Self::for_destination(
            restic_binary,
            kestic_binary,
            destination,
            vec!["unlock".to_string()],
        );
        spec.low_priority = false;
        spec
    }

    /// Formats the command invocation for user inspection / clipboard.
    ///
    /// Never includes plaintext secrets.
    pub fn to_transparent_shell_command(&self) -> String {
        let mut parts = Vec::new();
        if let Some(input) = &self.stdin {
            parts.push("printf".to_string());
            parts.push("'%s'".to_string());
            parts.push(quote_shell(&String::from_utf8_lossy(input)));
            parts.push("|".to_string());
        }
        parts.extend(self.shell_assignments());
        if self.low_priority {
            parts.push("ionice".to_string());
            parts.push("-c".to_string());
            parts.push("3".to_string());
            parts.push("nice".to_string());
            parts.push("-n".to_string());
            parts.push("10".to_string());
        }

        parts.push(quote_shell(&self.restic_binary.to_string_lossy()));
        for arg in self.restic_argv() {
            parts.push(quote_shell(&arg));
        }
        parts.join(" ")
    }

    /// The variables restic needs besides its arguments, as shell assignments `NAME=value`: the
    /// password command (or `RESTIC_PASSWORD` helper for `password_via_env`), the plain backend
    /// settings, and every backend credential read through `kestic secret get <id> <name>` when
    /// the shell runs the line.
    pub(super) fn shell_assignments(&self) -> Vec<String> {
        let mut parts = if self.password_via_env && self.password_command_override.is_none() {
            // Kept literally in `$(...)` form as required for pasted shell snippets; Kestic's own
            // process runs pass the raw secret via `Command::env("RESTIC_PASSWORD", ...)`.
            vec![format!(
                "RESTIC_PASSWORD=\"$(kestic secret get {})\"",
                self.destination_id
            )]
        } else {
            let pw_cmd = self
                .password_command_override
                .clone()
                .unwrap_or_else(|| format!("kestic secret get {}", self.destination_id));
            vec![format!("RESTIC_PASSWORD_COMMAND={}", quote_shell(&pw_cmd))]
        };
        for (name, value) in &self.backend_env {
            parts.push(format!("{name}={}", quote_shell(value)));
        }
        for slot in &self.backend_secret_slots {
            parts.push(format!(
                "{}=\"$(kestic secret get {} {})\"",
                slot.env_name, self.destination_id, slot.kind
            ));
        }
        parts
    }

    /// Returns the argument vector passed directly to `restic`.
    pub fn restic_argv(&self) -> Vec<String> {
        let mut args = vec!["-r".to_string(), self.repository_uri.clone()];
        args.extend(self.backend_options.iter().cloned());
        if self.json_output && !self.subcommand_args.iter().any(|a| a == "--json") {
            args.push("--json".to_string());
        }
        args.extend(self.subcommand_args.iter().cloned());
        args
    }

    pub(super) fn resolve_invocation(&self) -> (PathBuf, Vec<String>) {
        let restic_args = self.restic_argv();
        if !self.low_priority {
            return (self.restic_binary.clone(), restic_args);
        }

        let has_ionice = which::which("ionice").is_ok();
        let has_nice = which::which("nice").is_ok();

        match (has_ionice, has_nice) {
            (true, true) => {
                let mut args = vec![
                    "-c".to_string(),
                    "3".to_string(),
                    "nice".to_string(),
                    "-n".to_string(),
                    "10".to_string(),
                    self.restic_binary.to_string_lossy().into_owned(),
                ];
                args.extend(restic_args);
                (PathBuf::from("ionice"), args)
            }
            (false, true) => {
                let mut args = vec![
                    "-n".to_string(),
                    "10".to_string(),
                    self.restic_binary.to_string_lossy().into_owned(),
                ];
                args.extend(restic_args);
                (PathBuf::from("nice"), args)
            }
            (true, false) => {
                let mut args = vec![
                    "-c".to_string(),
                    "3".to_string(),
                    self.restic_binary.to_string_lossy().into_owned(),
                ];
                args.extend(restic_args);
                (PathBuf::from("ionice"), args)
            }
            (false, false) => (self.restic_binary.clone(), restic_args),
        }
    }
}

/// A recorded restic invocation split back into its parts: the inverse of the low-priority
/// wrapper `ionice -c 3 [nice -n 10] <restic>` / `nice -n 10 <restic>` that
/// [`ResticCommandSpec`] adds when it runs restic, and of `-r <repo> [-o <option>…] [--json]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedInvocation {
    pub restic_binary: String,
    pub low_priority: bool,
    pub json_output: bool,
    pub subcommand_args: Vec<String>,
}

/// Splits a recorded `executable` + `args` (history `CommandRecord`) into a [`RecordedInvocation`].
pub fn parse_recorded_invocation(executable: &str, args: &[String]) -> RecordedInvocation {
    let tokens: Vec<&str> = std::iter::once(executable)
        .chain(args.iter().map(String::as_str))
        .collect();
    let is_program = |token: Option<&&str>, name: &str| {
        token.is_some_and(|t| Path::new(t).file_name().is_some_and(|n| n == name))
    };
    let mut i = 0;
    let mut low_priority = false;
    if is_program(tokens.get(i), "ionice")
        && tokens.get(i + 1) == Some(&"-c")
        && tokens.len() > i + 3
    {
        i += 3;
        low_priority = true;
    }
    if is_program(tokens.get(i), "nice") && tokens.get(i + 1) == Some(&"-n") && tokens.len() > i + 3
    {
        i += 3;
        low_priority = true;
    }
    let restic_binary = tokens.get(i).copied().unwrap_or(executable).to_string();
    let mut rest = tokens.get(i + 1..).unwrap_or(&[]);
    if rest.first() == Some(&"-r") && rest.len() >= 2 {
        rest = &rest[2..];
    }
    while rest.first() == Some(&"-o") && rest.len() >= 2 {
        rest = &rest[2..];
    }
    let json_output = rest.first() == Some(&"--json");
    if json_output {
        rest = &rest[1..];
    }
    RecordedInvocation {
        restic_binary,
        low_priority,
        json_output,
        subcommand_args: rest.iter().map(|s| (*s).to_string()).collect(),
    }
}

pub fn quote_shell(raw: &str) -> String {
    // `try_quote` refuses a NUL byte; single quotes with every `'` escaped keep the rest inert.
    shlex::try_quote(raw).map_or_else(
        |_| format!("'{}'", raw.replace('\'', "'\\''")),
        |cow| cow.into_owned(),
    )
}

/// Removes the password and repository file restic would take from the caller's environment:
/// restic refuses a password file next to Kestic's password and a repository file next to `-r`,
/// so inherited ones would make every call fail. Also removes the inherited TLS client
/// certificate and CA certificate, which would send a key to, or trust, a server the user did
/// not set up for this destination; a generic destination can set them itself.
pub(crate) fn remove_inherited_restic_access(cmd: &mut Command) {
    for name in INHERITED_RESTIC_ACCESS {
        cmd.env_remove(name);
    }
}

pub(super) struct ResolvedRunSecrets {
    pub(super) backend: BackendCredentials,
    pub(super) repo_password_for_redaction: Option<SecretValue>,
}

/// Refuses to start restic for `destination` when its backend needs a credential variable
/// entered in the destination and none is (with the secret values in `backend`): restic would
/// otherwise log in with credentials it finds on the machine.
pub fn refuse_credentials_not_entered(
    destination: &Destination,
    backend: &BackendCredentials,
) -> Result<(), ResticRunError> {
    match destination.kind.missing_credential_variables(backend) {
        Some(variables) => Err(ResticRunError::CredentialsNotEntered {
            destination: destination.id.clone(),
            variables,
        }),
        None => Ok(()),
    }
}

pub(super) fn resolve_restic_secrets(
    destination: &Destination,
    secret_store: Option<&dyn SecretStore>,
) -> Result<ResolvedRunSecrets, ResticRunError> {
    let mut backend = BackendCredentials::none();
    let mut repo_password_for_redaction: Option<SecretValue> = None;
    if let Some(store) = secret_store {
        if let Some(pw) = store.get_secret(&destination.id, &crate::secrets::SecretKind::Repo)? {
            repo_password_for_redaction = Some(pw);
        }
        backend = BackendCredentials::load_stored(destination, store)?;
    }
    refuse_credentials_not_entered(destination, &backend)?;
    if secret_store.is_some()
        && let Some(kind) = backend.first_missing(&destination.kind)
    {
        return Err(ResticRunError::MissingBackendSecret {
            destination: destination.id.clone(),
            kind: kind.key_name().into_owned(),
        });
    }
    Ok(ResolvedRunSecrets {
        backend,
        repo_password_for_redaction,
    })
}

/// Removes inherited environment variables whose names start with any prefix in `prefixes`.
pub(crate) fn clear_env_prefixes(cmd: &mut Command, prefixes: &[&str]) {
    if prefixes.is_empty() {
        return;
    }
    for (name, _) in std::env::vars_os() {
        let bytes = name.as_encoded_bytes();
        if prefixes
            .iter()
            .any(|prefix| bytes.starts_with(prefix.as_bytes()))
        {
            cmd.env_remove(&name);
        }
    }
}

/// Builds the `RESTIC_PASSWORD_COMMAND` value invoking `kestic secret get <destination_id>`.
pub(crate) fn secret_get_command(kestic_binary: &Path, destination_id: &DestinationId) -> String {
    format!(
        "{} secret get {destination_id}",
        quote_shell(&kestic_binary.to_string_lossy()),
    )
}

/// Sets the cache directory and the backend variables of `spec` (credentials from `backend`) on
/// `cmd`; returns the names of the variables set so a command record can list them without
/// values.
pub(crate) fn apply_backend_env(
    cmd: &mut Command,
    spec: &ResticCommandSpec,
    backend: &BackendCredentials,
) -> Result<Vec<String>, SecretError> {
    let mut env_keys = Vec::new();
    clear_env_prefixes(cmd, &spec.backend_env_cleared_prefixes);
    for (name, value) in &spec.backend_env {
        cmd.env(name, value);
        env_keys.push(name.clone());
    }
    env_keys.extend(backend.apply_env(cmd, &spec.backend_secret_slots)?);
    // Set last, so a variable of a generic destination cannot move Kestic's own cache.
    if let Some(ref cache_dir) = spec.cache_dir {
        cmd.env("RESTIC_CACHE_DIR", cache_dir);
        env_keys.push("RESTIC_CACHE_DIR".to_string());
    }
    Ok(env_keys)
}

/// One logical line of shell text prepared for argument-level wrapping.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandLineForWrap {
    pub raw: String,
    pub is_comment: bool,
    pub tokens: Vec<String>,
}

/// Splits shell command text into logical command lines, keeping newlines inside quotes,
/// `$'...'`, or backslash escapes together and keeping `#` comments on their own line.
pub fn split_shell_commands(text: &str) -> Vec<String> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mode {
        Normal,
        Single,
        AnsiSingle,
        Double,
        Comment,
    }

    let mut commands = Vec::new();
    let mut current = String::new();
    let mut mode = Mode::Normal;
    let mut escaped = false;
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if mode == Mode::Comment {
            if ch == '\n' {
                commands.push(std::mem::take(&mut current));
                mode = Mode::Normal;
            } else {
                current.push(ch);
            }
        } else if escaped {
            current.push(ch);
            escaped = false;
        } else {
            match mode {
                Mode::Single => {
                    current.push(ch);
                    if ch == '\'' {
                        mode = Mode::Normal;
                    }
                }
                Mode::AnsiSingle => {
                    current.push(ch);
                    if ch == '\\' {
                        escaped = true;
                    } else if ch == '\'' {
                        mode = Mode::Normal;
                    }
                }
                Mode::Double => {
                    current.push(ch);
                    if ch == '\\' {
                        escaped = true;
                    } else if ch == '"' {
                        mode = Mode::Normal;
                    }
                }
                Mode::Normal => {
                    if ch == '#'
                        && (current.is_empty() || current.ends_with(' ') || current.ends_with('\t'))
                    {
                        current.push(ch);
                        mode = Mode::Comment;
                    } else if ch == '$' && chars.peek() == Some(&'\'') {
                        chars.next();
                        current.push_str("$'");
                        mode = Mode::AnsiSingle;
                    } else if ch == '\\' {
                        current.push(ch);
                        escaped = true;
                    } else if ch == '\'' {
                        current.push(ch);
                        mode = Mode::Single;
                    } else if ch == '"' {
                        current.push(ch);
                        mode = Mode::Double;
                    } else if ch == '\n' {
                        commands.push(std::mem::take(&mut current));
                    } else {
                        current.push(ch);
                    }
                }
                Mode::Comment => unreachable!(),
            }
        }
    }
    commands.push(current);
    commands
}

/// Splits a single shell command line into tokens, preserving quotes, `$'...'`, escapes,
/// and trailing `#` comments.
pub fn split_shell_tokens(line: &str) -> Vec<String> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mode {
        Normal,
        Single,
        AnsiSingle,
        Double,
    }

    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut mode = Mode::Normal;
    let mut escaped = false;
    let mut indices = line.char_indices().peekable();

    while let Some((idx, ch)) = indices.next() {
        if escaped {
            current.push(ch);
            escaped = false;
        } else {
            match mode {
                Mode::Single => {
                    current.push(ch);
                    if ch == '\'' {
                        mode = Mode::Normal;
                    }
                }
                Mode::AnsiSingle => {
                    current.push(ch);
                    if ch == '\\' {
                        escaped = true;
                    } else if ch == '\'' {
                        mode = Mode::Normal;
                    }
                }
                Mode::Double => {
                    current.push(ch);
                    if ch == '\\' {
                        escaped = true;
                    } else if ch == '"' {
                        mode = Mode::Normal;
                    }
                }
                Mode::Normal => {
                    if ch == '#' && current.is_empty() {
                        tokens.push(line[idx..].to_string());
                        break;
                    } else if ch == '$' && indices.peek().is_some_and(|&(_, next)| next == '\'') {
                        indices.next();
                        current.push_str("$'");
                        mode = Mode::AnsiSingle;
                    } else if ch == '\\' {
                        current.push(ch);
                        escaped = true;
                    } else if ch == '\'' {
                        current.push(ch);
                        mode = Mode::Single;
                    } else if ch == '"' {
                        current.push(ch);
                        mode = Mode::Double;
                    } else if ch == ' ' || ch == '\t' {
                        if !current.is_empty() {
                            tokens.push(std::mem::take(&mut current));
                        }
                    } else {
                        current.push(ch);
                    }
                }
            }
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// Tokenizes `text` into logical command lines for width-aware argument wrapping in the GUI.
pub fn command_lines_for_wrap(text: &str) -> Vec<CommandLineForWrap> {
    split_shell_commands(text)
        .into_iter()
        .map(|raw| {
            let is_comment = raw.trim().starts_with('#');
            let tokens = if is_comment {
                Vec::new()
            } else {
                split_shell_tokens(&raw)
            };
            CommandLineForWrap {
                raw,
                is_comment,
                tokens,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
