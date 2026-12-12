// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! SFTP destinations: field checks, the restic repository address
//! `sftp://<user>@<host>:<port>/<path>`, the `known_hosts` files ssh reads and the ssh options
//! Kestic hands to restic in `sftp.args`.

use crate::model::ModelError;
use crate::restic::install;
use std::net::Ipv6Addr;
use std::path::{Path, PathBuf};

/// Port of an SFTP destination when none is given.
pub const DEFAULT_PORT: u16 = 22;

/// Seconds ssh waits for the TCP connection (`ConnectTimeout`).
const SSH_CONNECT_TIMEOUT_SECS: u64 = 10;

/// Checks the fields of an SFTP destination: a host name or IP address, a port, a user name and
/// a path. A host or user starting with `-` would reach ssh as an option.
pub fn validate(host: &str, port: u16, user: &str, path: &str) -> Result<(), ModelError> {
    let invalid = |msg: String| Err(ModelError::InvalidDestination(msg));
    if !is_valid_host(host) {
        return invalid(format!(
            "invalid SFTP host ‘{}’: a host name (letters, digits, dots, hyphens) or an IP address",
            host.escape_default()
        ));
    }
    if port == 0 {
        return invalid("SFTP port must be between 1 and 65535".to_string());
    }
    // ssh hands the user name to the commands of the user's configuration (`%r`, `%u` in
    // `Match exec`, `ProxyCommand`), which `ssh -G` already runs: no character a shell reads.
    let user = user.trim();
    if !is_valid_user(user) {
        return invalid(format!(
            "invalid SFTP user ‘{}’: only letters, digits, ‘.’, ‘_’ and ‘-’, not starting with ‘-’",
            user.escape_default()
        ));
    }
    check_path(path)
}

/// Checks the path on the server: not empty, no control characters and not starting with `~`.
pub fn check_path(path: &str) -> Result<(), ModelError> {
    let invalid = |msg: &str| Err(ModelError::InvalidDestination(msg.to_string()));
    let path = path.trim();
    if path.is_empty() {
        return invalid("SFTP path must not be empty");
    }
    if path.chars().any(char::is_control) {
        return invalid("SFTP path must not contain control characters");
    }
    // restic refuses a path starting with `~`: it would not be expanded on the server.
    if path.starts_with('~') {
        return invalid(
            "SFTP path must not start with ‘~’; enter it relative to the home folder instead",
        );
    }
    Ok(())
}

/// Refuses a path with a `..` folder in it (`/srv/x/../repo`). With symbolic links on the server
/// `..` need not lead to the folder the text suggests, so the path cannot be compared with
/// others; a name such as `a..b` is an ordinary folder.
pub fn refuse_parent_segments(path: &str) -> Result<(), ModelError> {
    if path.trim().split('/').any(|segment| segment == "..") {
        return Err(ModelError::ParentSegmentInSftpPath);
    }
    Ok(())
}

/// The port in `text`: only digits, 1 to 65535.
pub fn parse_port(text: &str) -> Option<u16> {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|port| *port > 0)
}

/// Whether `user` (trimmed) is a user name Kestic hands to ssh: letters (also non-ASCII),
/// ASCII digits, `.`, `_` and `-`, not starting with `-`.
pub fn is_valid_user(user: &str) -> bool {
    let user = user.trim();
    !user.is_empty()
        && !user.starts_with('-')
        && user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c.is_alphabetic() || matches!(c, '.' | '_' | '-'))
}

/// Whether `host` is a host name (ASCII, `~/.ssh/config` alias, or internationalized domain name)
/// or an IP address (`::1` or `[::1]`) Kestic passes to ssh.
pub fn is_valid_host(host: &str) -> bool {
    let host = host.trim();
    bare_ipv6(host).is_some() || normalize_domain_host(host).is_some()
}

/// Maximum raw UTF-8 byte length accepted before running IDN normalization.
const MAX_IDN_INPUT_BYTES: usize = 1024;

/// Whether `host` is a valid ASCII host name or `~/.ssh/config` alias: letters, digits, `.`,
/// `-` and `_`, up to 253 bytes (each label up to 63 bytes), not starting with `-` or `.`, and
/// no empty labels (`..`).
fn is_valid_ascii_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && !host.starts_with(['-', '.'])
        && !host.contains("..")
        && host.split('.').all(|label| label.len() <= 63)
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// Invisible Unicode formatting characters that UTS #46 would silently drop or turn into
/// visually indistinguishable hosts.
fn is_invisible_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}' // soft hyphen
            | '\u{034F}' // combining grapheme joiner
            | '\u{061C}' // arabic letter mark
            | '\u{180B}'..='\u{180F}' // mongolian free variation selectors & vowel separator
            | '\u{200B}'..='\u{200F}' // zero-width / bidi marks
            | '\u{202A}'..='\u{202E}' // bidi embedding / override
            | '\u{2060}'..='\u{206F}' // word joiner / invisible operators / bidi isolates
            | '\u{FE00}'..='\u{FE0F}' // variation selectors
            | '\u{FEFF}' // BOM / zero-width no-break space
            | '\u{E0100}'..='\u{E01EF}' // variation selectors supplement
    )
}

/// UTS #46 domain label separators.
fn is_label_separator(c: char) -> bool {
    matches!(c, '.' | '\u{3002}' | '\u{FF0E}' | '\u{FF61}')
}

/// Whether `c` is `-`/`.` or maps to a string starting or ending with `-`/`.` under UTS #46.
/// Probing `c` in its own label keeps RFC 5893 Bidi checks independent of surrounding scripts.
fn maps_to_hyphen_or_dot(c: char) -> bool {
    if matches!(c, '-' | '.') {
        return true;
    }
    if c.is_ascii() {
        return false;
    }
    matches!(
        url::Host::parse(&format!("{c}.a")),
        Ok(url::Host::Domain(probe))
            if probe.strip_suffix(".a").is_none_or(|mapped| {
                mapped.starts_with(['-', '.']) || mapped.ends_with(['-', '.'])
            })
    )
}

/// Whether `host` contains any non-ASCII character that UTS #46 silently drops during
/// normalization (removing that character still produces the exact same ASCII host).
fn has_ignored_char(host: &str, ascii: &str) -> bool {
    host.char_indices()
        .filter(|(_, c)| !c.is_ascii())
        .any(|(idx, c)| {
            let mut without = String::with_capacity(host.len() - c.len_utf8());
            without.push_str(&host[..idx]);
            without.push_str(&host[idx + c.len_utf8()..]);
            matches!(url::Host::parse(&without), Ok(url::Host::Domain(other)) if other == ascii)
        })
}

/// Normalizes a non-IPv6 host name to an ASCII host name: pure ASCII host names and
/// `~/.ssh/config` aliases keep their spelling, while internationalized domain names convert to
/// ASCII Punycode. Returns `None` for invalid, overlong, invisible-format or confusable inputs.
fn normalize_domain_host(host: &str) -> Option<String> {
    if host.is_ascii() {
        return is_valid_ascii_host(host).then(|| host.to_string());
    }
    if host.len() > MAX_IDN_INPUT_BYTES
        || host.starts_with(['-', '.'])
        || host.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || is_invisible_format_char(c)
                || (c.is_ascii() && !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')))
        })
    {
        return None;
    }
    // Punycode prepends `xn--`, so a label starting or ending with `-` (or a Unicode confusable
    // such as fullwidth `－`) would be hidden in the encoded label.
    if host.split(is_label_separator).any(|label| {
        label.chars().next().is_some_and(maps_to_hyphen_or_dot)
            || label.chars().next_back().is_some_and(maps_to_hyphen_or_dot)
    }) {
        return None;
    }
    let url::Host::Domain(ascii) = url::Host::parse(host).ok()? else {
        return None;
    };
    if !is_valid_ascii_host(&ascii)
        || ascii
            .split('.')
            .any(|label| label.starts_with('-') || label.ends_with('-'))
        || has_ignored_char(host, &ascii)
    {
        return None;
    }
    Some(ascii)
}

/// The IPv6 address of `host` (`::1` or `[::1]`), if it is one.
fn bare_ipv6(host: &str) -> Option<Ipv6Addr> {
    let inner = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    inner.parse().ok()
}

/// The host as ssh gets it: trimmed, an IPv6 address without brackets, and an internationalized
/// domain name in ASCII Punycode.
pub fn ssh_host(host: &str) -> String {
    let host = host.trim();
    if let Some(ip) = bare_ipv6(host) {
        return ip.to_string();
    }
    normalize_domain_host(host).unwrap_or_else(|| host.to_string())
}

/// The host inside a URL: an IPv6 address in brackets, and an internationalized domain name in
/// ASCII Punycode.
fn url_host(host: &str) -> String {
    let host = host.trim();
    if let Some(ip) = bare_ipv6(host) {
        return format!("[{ip}]");
    }
    normalize_domain_host(host).unwrap_or_else(|| host.to_string())
}

/// The host as shown to the user: trimmed, an IPv6 address in brackets, keeping readable
/// internationalized domain names as entered.
fn display_host(host: &str) -> String {
    let host = host.trim();
    bare_ipv6(host).map_or_else(|| host.to_string(), |ip| format!("[{ip}]"))
}

/// restic repository address `sftp://<user>@<host>:<port>/<path>`. A path relative to the home
/// folder follows one slash after the port, an absolute path two (`sftp://u@h:22//srv/repo`).
/// restic decodes the address as URL, so characters with a meaning there are percent-encoded.
pub(crate) fn repository_uri(host: &str, port: u16, user: &str, path: &str) -> String {
    format!(
        "sftp://{}@{}:{port}/{}",
        percent_encode(user.trim()),
        url_host(host),
        percent_encode(path.trim())
    )
}

/// Comparison key of the repository location: user, host in lowercase, port and path without a
/// trailing slash.
pub(crate) fn location_key(host: &str, port: u16, user: &str, path: &str) -> String {
    let path = path.trim();
    // `//` and `/./` name the same folder on the server.
    let segments: Vec<&str> = path
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .collect();
    let root = if path.starts_with('/') { "/" } else { "" };
    format!(
        "sftp:{}@{}:{port}/{root}{}",
        user.trim(),
        ssh_host(host).to_ascii_lowercase(),
        segments.join("/")
    )
}

/// `<user>@<host>:<path>` as shown to the user, with the port when it is not 22.
pub fn display_location(host: &str, port: u16, user: &str, path: &str) -> String {
    let host = display_host(host);
    let host = if port == DEFAULT_PORT {
        host
    } else {
        format!("{host}:{port}")
    };
    format!("{}@{host}:{}", user.trim(), path.trim())
}

fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/!$&'()*+,;=:@".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The files ssh reads for Kestic: the `known_hosts` files (Kestic's own file, the only one
/// Kestic writes, the user's file and the system file) and the ssh configuration. Built from
/// `$XDG_DATA_HOME` and `$HOME`, never from `~`, which OpenSSH resolves through the passwd entry
/// instead of `$HOME`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownHostsPaths {
    pub kestic: PathBuf,
    pub user: PathBuf,
    pub system: PathBuf,
    /// A configuration file every ssh call reads instead of the user's (`-F`), offering only its
    /// identity files (`IdentitiesOnly=yes`); `None` leaves ssh with the user's configuration.
    /// Only tests set it, so no ssh call of a test reads the real `~/.ssh/config`.
    pub ssh_config: Option<PathBuf>,
}

/// Why the `known_hosts` paths cannot be handed to ssh.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KnownHostsPathError {
    #[error("HOME is not set")]
    NoHome,
    /// ssh reads the path list as one quoted option line; a quote, backslash or control
    /// character in a path would change it.
    #[error(
        "the path ‘{0}’ contains a quote, backslash or control character, which ssh options cannot carry"
    )]
    Unquotable(String),
}

impl KnownHostsPaths {
    /// Paths from the environment of this process.
    pub fn from_env() -> Result<Self, KnownHostsPathError> {
        Self::from_vars(
            std::env::var_os("HOME").as_deref(),
            std::env::var_os("XDG_DATA_HOME").as_deref(),
        )
    }

    /// Paths for the values of `HOME` and `XDG_DATA_HOME`; Kestic's file lies in its data folder
    /// ([`crate::restic::install::kestic_data_dir`]).
    pub fn from_vars(
        home: Option<&std::ffi::OsStr>,
        xdg_data_home: Option<&std::ffi::OsStr>,
    ) -> Result<Self, KnownHostsPathError> {
        let data =
            install::kestic_data_dir(home, xdg_data_home).ok_or(KnownHostsPathError::NoHome)?;
        let home = home
            .map(PathBuf::from)
            .filter(|home| home.is_absolute())
            .ok_or(KnownHostsPathError::NoHome)?;
        let paths = Self {
            kestic: data.join("known_hosts"),
            user: home.join(".ssh").join("known_hosts"),
            system: PathBuf::from("/etc/ssh/ssh_known_hosts"),
            ssh_config: None,
        };
        for path in [&paths.kestic, &paths.user] {
            quotable(path)?;
        }
        Ok(paths)
    }

    /// These paths with `config` as the ssh configuration file (see [`Self::ssh_config`]).
    #[must_use]
    pub fn with_ssh_config(mut self, config: Option<&Path>) -> Self {
        self.ssh_config = config.map(Path::to_path_buf);
        self
    }

    /// The three `known_hosts` files in the order Kestic looks a server up.
    pub(super) fn all(&self) -> [&Path; 3] {
        [&self.kestic, &self.user, &self.system]
    }
}

fn quotable(path: &Path) -> Result<&str, KnownHostsPathError> {
    let text = path.to_str().unwrap_or_default();
    if text.is_empty()
        || text
            .chars()
            .any(|c| c.is_control() || matches!(c, '\'' | '"' | '\\' | '%' | '$'))
    {
        return Err(KnownHostsPathError::Unquotable(
            path.to_string_lossy().into_owned(),
        ));
    }
    Ok(text)
}

/// ssh options Kestic adds in front of the destination's own: the configuration file `config`
/// (see [`KnownHostsPaths::ssh_config`]), if any.
pub(super) fn ssh_config_args(config: Option<&Path>) -> Vec<String> {
    match config {
        Some(config) => vec![
            "-F".to_string(),
            config.to_string_lossy().into_owned(),
            "-o".to_string(),
            "IdentitiesOnly=yes".to_string(),
        ],
        None => Vec::new(),
    }
}

/// The ssh options of every connection Kestic makes or lets restic make: strict host key
/// checking without any write by ssh, no prompts, and a connect time limit.
fn strict_ssh_options() -> [String; 4] {
    [
        "StrictHostKeyChecking=yes".to_string(),
        "UpdateHostKeys=no".to_string(),
        "BatchMode=yes".to_string(),
        format!("ConnectTimeout={SSH_CONNECT_TIMEOUT_SECS}"),
    ]
}

/// ssh arguments for connecting to `host`:`port` as `user` with `paths` to start the `sftp`
/// subsystem (`-s -- <host> sftp`).
pub(super) fn sftp_ssh_args(
    host: &str,
    port: u16,
    user: &str,
    paths: &KnownHostsPaths,
) -> Vec<String> {
    let mut args = ssh_config_args(paths.ssh_config.as_deref());
    args.extend([
        "-o".to_string(),
        format!(
            "UserKnownHostsFile=\"{}\" \"{}\"",
            paths.kestic.display(),
            paths.user.display()
        ),
    ]);
    for option in strict_ssh_options() {
        args.extend(["-o".to_string(), option]);
    }
    args.extend([
        "-p".to_string(),
        port.to_string(),
        "-l".to_string(),
        user.trim().to_string(),
        "-s".to_string(),
        "--".to_string(),
        ssh_host(host),
        "sftp".to_string(),
    ]);
    args
}

/// The value of restic's `sftp.args`: both `known_hosts` paths explicitly, strict host key
/// checking without any write by ssh, no prompts, and a connect time limit. restic splits it like
/// a shell (single quotes keep the spaces), ssh reads the double-quoted paths of
/// `UserKnownHostsFile` as a list.
fn sftp_args(paths: &KnownHostsPaths) -> Result<String, KnownHostsPathError> {
    let kestic = quotable(&paths.kestic)?;
    let user = quotable(&paths.user)?;
    let mut parts = Vec::new();
    if let Some(config) = &paths.ssh_config {
        let config = quotable(config)?;
        parts.push(format!("-F '{config}' -o IdentitiesOnly=yes"));
    }
    parts.push(format!("-o 'UserKnownHostsFile=\"{kestic}\" \"{user}\"'"));
    parts.extend(strict_ssh_options().map(|option| format!("-o {option}")));
    Ok(parts.join(" "))
}

/// restic arguments that set `sftp.args` for the `known_hosts` files of this process and the ssh
/// configuration file `ssh_config` (see [`restic_options_for`]). Without usable paths ssh gets
/// `/dev/null` as its only `known_hosts` file and refuses every server, never asks and never
/// writes; the check before each access reports the actual cause.
pub(crate) fn restic_options(ssh_config: Option<&Path>) -> Vec<String> {
    KnownHostsPaths::from_env()
        .and_then(|paths| restic_options_for(&paths.with_ssh_config(ssh_config)))
        .unwrap_or_else(|_| {
            option_args(
                "-o UserKnownHostsFile=/dev/null -o StrictHostKeyChecking=yes -o BatchMode=yes",
            )
        })
}

/// restic arguments that set `sftp.args` to `sftp_args` of `paths`.
pub fn restic_options_for(paths: &KnownHostsPaths) -> Result<Vec<String>, KnownHostsPathError> {
    Ok(option_args(&sftp_args(paths)?))
}

/// `-o sftp.args=<args>`: restic reads the value of `-o` as one CSV field, so it is quoted with
/// doubled inner quotes.
fn option_args(args: &str) -> Vec<String> {
    let option = format!("sftp.args={args}");
    vec![
        "-o".to_string(),
        format!("\"{}\"", option.replace('"', "\"\"")),
    ]
}

/// What ssh reported on its way to the server, from restic's `subprocess ssh:` lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SshFailure {
    /// The server rejected every key (`Permission denied (publickey…)`).
    KeyRejected(String),
    /// ssh refused the server's host key because no file knows it.
    HostKeyVerificationFailed(String),
    /// ssh refused the server's host key because a file has another one.
    HostKeyChanged(String),
    /// The server accepted the login but refused the SFTP subsystem (no `Subsystem sftp`).
    SubsystemRefused(String),
}

impl SshFailure {
    /// The line of ssh.
    pub(crate) fn line(&self) -> &str {
        match self {
            Self::KeyRejected(line)
            | Self::HostKeyVerificationFailed(line)
            | Self::HostKeyChanged(line)
            | Self::SubsystemRefused(line) => line,
        }
    }

    /// Whether the server rejected the SSH key.
    pub(super) fn is_key_rejected(&self) -> bool {
        matches!(self, Self::KeyRejected(_))
    }
}

/// The ssh failure in restic's error output, if any: the line of ssh that names it.
///
/// restic passes the server's banner on with the same prefix as ssh's own lines. ssh names its
/// reason last, after any banner, and a server shows its banner only after ssh accepted its host
/// key: the last line that names a failure is ssh's own.
pub(crate) fn ssh_failure(stderr: &str) -> Option<SshFailure> {
    if let Some(refused) = sftp_subsystem_refused(stderr) {
        return Some(SshFailure::SubsystemRefused(refused));
    }
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("subprocess ssh:"))
        .collect();
    // Many keys offered by the agent can use up the server's attempts before the right one.
    let rejected = |l: &str| {
        l.contains("Permission denied (") || l.contains("Too many authentication failures")
    };
    let refused = |l: &str| l.contains("Host key verification failed");
    let last = lines.iter().rposition(|l| rejected(l) || refused(l))?;
    let line = lines[last];
    if rejected(line) {
        return Some(SshFailure::KeyRejected(line.to_string()));
    }
    // ssh explains a changed key in the lines just before its verdict.
    if let Some(changed) = lines[..last]
        .iter()
        .rev()
        .take_while(|l| !rejected(l))
        .find(|l| l.contains("has changed and you have requested strict checking"))
    {
        return Some(SshFailure::HostKeyChanged((*changed).to_string()));
    }
    Some(SshFailure::HostKeyVerificationFailed(line.to_string()))
}

/// ssh's line saying that the server refused the SFTP subsystem (an sshd without
/// `Subsystem sftp`), when it is ssh's last line in restic's error output: ssh ends right after
/// it, so a server banner with the same words is followed by ssh's own reason.
pub(super) fn sftp_subsystem_refused(stderr: &str) -> Option<String> {
    let lines: Vec<&str> = stderr.lines().map(str::trim).collect();
    let idx = lines
        .iter()
        .rposition(|line| line.starts_with("subprocess ssh:"))?;
    let line = lines[idx];
    if !line.contains("subsystem request failed on channel") {
        return None;
    }
    let non_sftp_fatal = lines[idx + 1..].iter().any(|after| {
        after.to_ascii_lowercase().starts_with("fatal:")
            && !after.contains(crate::restic::SFTP_SESSION_NOT_STARTED)
    });
    if non_sftp_fatal {
        return None;
    }
    Some(line.to_owned())
}

#[cfg(test)]
mod tests;
