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
pub fn repository_uri(host: &str, port: u16, user: &str, path: &str) -> String {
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
    pub fn all(&self) -> [&Path; 3] {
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
pub(crate) fn strict_ssh_options() -> [String; 4] {
    [
        "StrictHostKeyChecking=yes".to_string(),
        "UpdateHostKeys=no".to_string(),
        "BatchMode=yes".to_string(),
        format!("ConnectTimeout={SSH_CONNECT_TIMEOUT_SECS}"),
    ]
}

/// ssh arguments for connecting to `host`:`port` as `user` with `paths` to start the `sftp`
/// subsystem (`-s -- <host> sftp`).
pub(crate) fn sftp_ssh_args(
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
pub fn sftp_args(paths: &KnownHostsPaths) -> Result<String, KnownHostsPathError> {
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

/// restic arguments that set `sftp.args` to [`sftp_args`] of `paths`.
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
mod tests {
    use super::*;

    /// M6-S20 (AC-M6-20-3): ssh's line that the server refused the SFTP subsystem counts only as
    /// ssh's last line; a banner with the same words before ssh's own reason does not.
    #[test]
    fn m6_20_refused_subsystem_is_sshs_last_line() {
        let refused = "subprocess ssh: subsystem request failed on channel 0\n\
                       Fatal: unable to open repository: unable to start the sftp session";
        assert_eq!(
            sftp_subsystem_refused(refused).as_deref(),
            Some("subprocess ssh: subsystem request failed on channel 0")
        );
        assert_eq!(
            ssh_failure(refused),
            Some(SshFailure::SubsystemRefused(
                "subprocess ssh: subsystem request failed on channel 0".to_string()
            ))
        );
        let banner = "subprocess ssh: Note: subsystem request failed on channel 0 is rare\n\
                      subprocess ssh: anna@h: Permission denied (publickey).";
        assert_eq!(sftp_subsystem_refused(banner), None);
        assert!(matches!(
            ssh_failure(banner),
            Some(SshFailure::KeyRejected(_))
        ));
        assert_eq!(sftp_subsystem_refused("Fatal: connection refused"), None);
        let banner_before_drop = "subprocess ssh: subsystem request failed on channel 0\n\
                                  Fatal: connection reset by peer";
        assert_eq!(sftp_subsystem_refused(banner_before_drop), None);
        assert_eq!(ssh_failure(banner_before_drop), None);
    }

    /// Issue #481 (#481-1): SFTP host validation accepts valid IDN domains alongside ASCII
    /// host names, `~/.ssh/config` aliases, IPv4 and IPv6, and rejects malformed, overlong,
    /// invisible-format and confusable inputs.
    #[test]
    fn issue_481_idn_host_validation_accepts_valid_and_rejects_invalid() {
        // (a) Valid IDN domains (including mixed case, trimmed spaces, NFD umlauts and RTL).
        for ok in [
            "synology.däster.ch",
            "Synology.DÄSTER.ch",
            "  synology.däster.ch  ",
            "synology.da\u{0308}ster.ch",
            "da\u{0308}.ch",
            "büro.münchen.example",
            "ö-bank.ch",
            "日本語.example",
            "مثال.إختبار",
            "מבחן.example",
        ] {
            assert!(is_valid_host(ok), "(a) IDN host {ok:?} rejected");
            assert!(
                validate(ok, 22, "anna", "/srv/backup").is_ok(),
                "(a) validate rejected {ok:?}"
            );
        }

        // (b) Preserved ASCII host names, ~/.ssh/config aliases, IPv4 and IPv6.
        for ok in [
            "nas.local",
            "synology.xn--dster-gra.ch",
            "my_nas",
            "My_NAS",
            "192.168.1.10",
            "::1",
            "[::1]",
            "fe80::1",
            "[fe80::1]",
        ] {
            assert!(is_valid_host(ok), "(b) host {ok:?} rejected");
        }

        // (c) Rejected invalid, overlong, invisible-format and confusable hosts.
        // 5 labels of 44*'a' + 'ä' = 234 UTF-8 bytes (< 253), but 264 bytes in Punycode (> 253).
        let label = format!("{}ä", "a".repeat(44));
        let overlong_idn = [label.as_str(); 5].join(".");
        assert!(overlong_idn.len() <= 253, "precondition: UTF-8 fits 253");
        // Single IDN label of 57*'a' + 'ä' = 59 UTF-8 bytes, but 65 bytes in Punycode (> 63).
        let overlong_idn_label = format!("{}ä.ch", "a".repeat(57));
        let overlong_ascii = "a".repeat(254);
        let overlong_ascii_label = format!("{}.ch", "a".repeat(64));

        for bad in [
            "",
            "   ",
            "-oProxyCommand=x",
            "-däster.ch",
            "synology.-däster.ch",
            "synology.\u{FF0D}däster.ch",
            "däster-.ch",
            "däster\u{FF0D}.ch",
            "synology-.däster.ch",
            ".nas.local",
            ".däster.ch",
            "nas local",
            "synology däster.ch",
            "synology\tdäster.ch",
            "synology\ndäster.ch",
            "synology.däster.ch:22",
            "synology.däster.ch/path",
            "anna@synology.däster.ch",
            "synology.däster.ch?x=1",
            "synology.däster.ch#frag",
            "synology%2edäster.ch",
            "a..b",
            "synology..däster.ch",
            "synology\u{3002}\u{3002}däster.ch",
            "nas\u{0000}.local",
            "synology\u{0007}.däster.ch",
            "synology\u{00AD}.däster.ch",
            "synology\u{17B4}.däster.ch",
            "synology\u{180B}.däster.ch",
            "synology\u{180C}.däster.ch",
            "synology\u{200B}.däster.ch",
            "\u{200B}synology.däster.ch",
            "synology\u{200C}.däster.ch",
            "synology\u{200D}.däster.ch",
            "synology\u{200E}.däster.ch",
            "synology\u{200F}.däster.ch",
            "synology\u{2060}.däster.ch",
            "synology\u{E0100}.däster.ch",
            "nas\u{E0100}.local",
            "synology.däster.ch\u{FEFF}",
            "\u{FEFF}nas.local",
            "synology\u{00A0}däster.ch",
            "\u{FF0D}v",
            "\u{FF0D}däster.ch",
            "\u{FF0E}däster.ch",
            "\u{3002}däster.ch",
            "a\u{FF0F}b",
            "a\u{FF1A}b",
            "a\u{FF20}b",
            "a\u{FF1B}id",
            "a\u{FF04}b",
            "\u{FF11}\u{FF12}\u{FF17}.\u{FF10}.\u{FF10}.\u{FF11}",
            overlong_idn.as_str(),
            overlong_idn_label.as_str(),
            overlong_ascii.as_str(),
            overlong_ascii_label.as_str(),
        ] {
            assert!(!is_valid_host(bad), "(c) invalid host {bad:?} accepted");
            assert!(
                validate(bad, 22, "anna", "/srv/backup").is_err(),
                "(c) validate accepted {bad:?}"
            );
        }
    }

    /// Issue #481 (#481-2): `ssh_host`, `sftp_ssh_args` and `repository_uri` normalize IDN
    /// domains to ASCII Punycode while preserving ASCII aliases/IPv6, and `display_location`
    /// keeps the readable host entered by the user.
    #[test]
    fn issue_481_idn_host_normalizes_for_ssh_and_uri_while_display_stays_readable() {
        // (a) ssh_host normalizes IDN to Punycode, keeps ASCII alias case, strips IPv6 brackets.
        assert_eq!(ssh_host("synology.däster.ch"), "synology.xn--dster-gra.ch");
        assert_eq!(
            ssh_host("  Synology.DÄSTER.ch  "),
            "synology.xn--dster-gra.ch"
        );
        assert_eq!(ssh_host("مثال.إختبار"), "xn--mgbh0fb.xn--kgbechtv");
        assert_eq!(ssh_host("מבחן.example"), "xn--5dbmtg.example");
        assert_eq!(ssh_host("My_NAS"), "My_NAS");
        assert_eq!(ssh_host("[::1]"), "::1");

        // (b) sftp_ssh_args passes the Punycode host after `--`.
        let paths = KnownHostsPaths {
            kestic: PathBuf::from("/tmp/kestic/known_hosts"),
            user: PathBuf::from("/tmp/user/known_hosts"),
            system: PathBuf::from("/etc/ssh/ssh_known_hosts"),
            ssh_config: None,
        };
        let args = sftp_ssh_args("synology.däster.ch", 22, "anna", &paths);
        assert_eq!(
            &args[args.len() - 3..],
            &["--", "synology.xn--dster-gra.ch", "sftp"],
            "(b) ssh args pass Punycode host"
        );

        // (c) repository_uri embeds ASCII Punycode.
        assert_eq!(
            repository_uri("synology.däster.ch", 22, "anna", "/srv/backup"),
            "sftp://anna@synology.xn--dster-gra.ch:22//srv/backup"
        );
        assert_eq!(
            repository_uri("my_nas", 2222, "anna", "backup"),
            "sftp://anna@my_nas:2222/backup"
        );

        // (d) display_location keeps readable Unicode host (consistent with REST and S3).
        assert_eq!(
            display_location("synology.däster.ch", 22, "anna", "/srv/backup"),
            "anna@synology.däster.ch:/srv/backup"
        );
        assert_eq!(
            display_location("synology.däster.ch", 2222, "anna", "/srv/backup"),
            "anna@synology.däster.ch:2222:/srv/backup"
        );
        assert_eq!(
            display_location("::1", 22, "anna", "/srv/backup"),
            "anna@[::1]:/srv/backup"
        );
    }

    /// Issue #481 (#481-3): `location_key` and `DestinationKind::same_location` equate Unicode
    /// IDN hosts with their ASCII Punycode form.
    #[test]
    fn issue_481_idn_and_punycode_share_location_key_and_same_location() {
        use crate::model::DestinationKind;

        let unicode_key = location_key("synology.däster.ch", 22, "anna", "/srv/repo");
        let mixed_key = location_key("Synology.DÄSTER.ch", 22, "anna", "/srv/repo");
        let puny_key = location_key("synology.xn--dster-gra.ch", 22, "anna", "/srv/repo");
        let upper_puny_key = location_key("SYNOLOGY.XN--DSTER-GRA.CH", 22, "anna", "/srv/repo");
        assert_eq!(
            unicode_key,
            "sftp:anna@synology.xn--dster-gra.ch:22//srv/repo"
        );
        assert_eq!(unicode_key, mixed_key);
        assert_eq!(unicode_key, puny_key);
        assert_eq!(unicode_key, upper_puny_key);

        let unicode_dest = DestinationKind::Sftp {
            host: "synology.däster.ch".to_string(),
            port: 22,
            user: "anna".to_string(),
            path: "/srv/repo".to_string(),
        };
        let puny_dest = DestinationKind::Sftp {
            host: "synology.xn--dster-gra.ch".to_string(),
            port: 22,
            user: "anna".to_string(),
            path: "/srv/repo/".to_string(),
        };
        assert!(unicode_dest.same_location(&puny_dest));
    }

    #[test]
    fn absolute_and_relative_paths_become_the_sftp_url_restic_reads() {
        assert_eq!(
            repository_uri("nas.local", 22, "anna", "/srv/backup"),
            "sftp://anna@nas.local:22//srv/backup"
        );
        assert_eq!(
            repository_uri("nas.local", 2222, "anna", "backup/laptop"),
            "sftp://anna@nas.local:2222/backup/laptop"
        );
        assert_eq!(
            repository_uri("::1", 22, "anna", "/srv/Backup Daten/#1"),
            "sftp://anna@[::1]:22//srv/Backup%20Daten/%231"
        );
    }

    #[test]
    fn the_same_folder_is_the_same_location() {
        let key = |path| location_key("NAS.local", 22, "anna", path);
        assert_eq!(key("/srv/repo"), key("/srv//repo/"));
        assert_eq!(key("/srv/repo"), key("/srv/./repo"));
        assert_ne!(
            key("/srv/repo"),
            key("srv/repo"),
            "relative to the home folder"
        );
        assert_eq!(
            key("/srv/repo"),
            location_key("nas.local", 22, "anna", "/srv/repo")
        );
    }

    /// M5-S01: ssh puts the user name into the commands of the user's configuration (`%r`),
    /// which `ssh -G` already runs: only letters, digits, `.`, `_` and `-` pass.
    #[test]
    fn m5_01_user_names_with_shell_characters_are_refused() {
        for user in [
            "anna;id",
            "a$(id)",
            "a`id`",
            "a|b",
            "a&b",
            "a>b",
            "a<b",
            "a*",
            "a?",
            "a%r",
            "a'b",
            "a\"b",
            "a\\b",
            "a b",
            "a@b",
            "a:b",
            "a/b",
            "a\tb",
            "-oProxyCommand",
            "a!b",
            "a#b",
            "a~b",
            "a½",
            "a²",
            "a①",
            "a٣",
            "a=b",
            "a+b",
            "a(b)",
        ] {
            assert!(
                validate("nas.local", 22, user, "/srv/repo").is_err(),
                "{user:?} accepted"
            );
        }
        for user in [
            "anna",
            "anna.muster",
            "backup_user",
            "web-01",
            "jörg",
            "Anna2",
        ] {
            assert!(
                validate("nas.local", 22, user, "/srv/repo").is_ok(),
                "{user:?} refused"
            );
        }
    }

    /// M5-S01: host key markers and lines of ssh count only for an SFTP destination; Kestic's
    /// own text only at the start of the message, a line of ssh only at the start of a line. A
    /// file name or a server text with the same words is no host key or login failure.
    #[test]
    fn m5_01_host_key_markers_count_only_where_kestic_or_ssh_wrote_them() {
        use crate::restic::{ResticFailureKind, Transport, classify_exit_for};
        let kind =
            |transport, text: &str| classify_exit_for(transport, 1, None, Vec::new(), text).kind;
        let is_host_key = |kind: &ResticFailureKind| {
            matches!(
                kind,
                ResticFailureKind::HostKeyUnknown | ResticFailureKind::HostKeyChanged
            )
        };
        for name in [
            "unknown ssh host key of x",
            "ssh host key changed; the old entry is in x",
            "subprocess ssh: host key verification failed",
            "subprocess ssh: Host key for x has changed and you have requested strict checking",
        ] {
            for text in [
                format!(
                    "ignoring error for /home/u/Downloads/{name}: permission denied\nFatal: There were 1 errors"
                ),
                format!("a: {name}"),
                format!("Fatal: unable to open /srv/a: {name}"),
            ] {
                for transport in [Transport::Sftp, Transport::Other] {
                    let found = kind(transport, &text);
                    assert!(!is_host_key(&found), "{transport:?} {text:?}: {found:?}");
                }
            }
        }

        let unknown = "unknown SSH host key of [127.0.0.1]:2222 (Unknown server)";
        assert_eq!(
            kind(Transport::Sftp, unknown),
            ResticFailureKind::HostKeyUnknown
        );
        assert!(!is_host_key(&kind(Transport::Other, unknown)));
        let changed = "SSH host key changed; the old entry is in /home/u/.ssh/known_hosts \
                       (The server identifies itself differently than before)";
        assert_eq!(
            kind(Transport::Sftp, changed),
            ResticFailureKind::HostKeyChanged
        );
        assert!(!is_host_key(&kind(Transport::Other, changed)));

        let not_started = "Fatal: unable to open repository at sftp://u@h:22//r: unable to start \
                           the sftp session, error: error receiving version packet from server: \
                           server unexpectedly closed connection: unexpected EOF";
        let refused = format!(
            "subprocess ssh: No ED25519 host key is known for [127.0.0.1]:2222\n\
             subprocess ssh: Host key verification failed.\n{not_started}"
        );
        let refused = refused.as_str();
        assert_eq!(
            kind(Transport::Sftp, refused),
            ResticFailureKind::HostKeyUnknown
        );
        assert!(!is_host_key(&kind(Transport::Other, refused)));

        // ssh's login error, from a server banner or a file name.
        let rejected =
            format!("subprocess ssh: anna@h: Permission denied (publickey).\n{not_started}");
        let rejected = rejected.as_str();
        assert_eq!(
            kind(Transport::Sftp, rejected),
            ResticFailureKind::BackendAuthFailed
        );
        assert_ne!(
            kind(Transport::Other, rejected),
            ResticFailureKind::BackendAuthFailed
        );
        let file = "error: open /home/u/Permission denied (publickey).txt: no such file";
        for transport in [Transport::Sftp, Transport::Other] {
            assert_ne!(
                kind(transport, file),
                ResticFailureKind::BackendAuthFailed,
                "{transport:?}"
            );
        }
        // A banner is shown with the same prefix, before ssh's own reason.
        let banner = format!(
            "subprocess ssh: Welcome\n\
             subprocess ssh: Host key verification failed.\n\
             subprocess ssh: anna@h: Permission denied (publickey).\n{not_started}"
        );
        let banner = banner.as_str();
        assert_eq!(
            kind(Transport::Sftp, banner),
            ResticFailureKind::BackendAuthFailed
        );
        assert!(matches!(
            ssh_failure(banner),
            Some(SshFailure::KeyRejected(_))
        ));
        // A stored summary of any refused login reads back as one.
        assert_eq!(
            kind(
                Transport::Sftp,
                "subprocess ssh: u@h: Permission denied (password). (Login to the destination failed)"
            ),
            ResticFailureKind::BackendAuthFailed
        );
        // restic's JSON error lines carry file names, not restic's own message.
        let named = classify_exit_for(
            Transport::Sftp,
            1,
            Some("Fatal: unable to save snapshot: no space left on device"),
            Vec::new(),
            "subprocess ssh: Host key verification failed.\n\
             {\"message_type\":\"error\",\"item\":\"/home/u/unable to start the sftp session\"}",
        )
        .kind;
        assert!(!is_host_key(&named), "{named:?}");
        // A banner that also names the session start is no ssh failure either.
        for swap in [false, true] {
            let (first, second) = if swap {
                (
                    "Host key verification failed.",
                    "Permission denied (publickey).",
                )
            } else {
                (
                    "Permission denied (publickey).",
                    "Host key verification failed.",
                )
            };
            let stderr = format!(
                "subprocess ssh: Welcome\nsubprocess ssh: {first}\nsubprocess ssh: {second}\n\
                 subprocess ssh: Fatal: unable to start the sftp session"
            );
            for msg in [
                Some(
                    "Fatal: create repository at sftp://u@h:22//r failed: MkdirAll /r/index: file does not exist",
                ),
                None,
            ] {
                let found = classify_exit_for(Transport::Sftp, 1, msg, Vec::new(), &stderr).kind;
                assert!(!is_host_key(&found), "{msg:?}: {found:?}");
                assert_ne!(found, ResticFailureKind::BackendAuthFailed, "{msg:?}");
            }
        }
        // After a login, a banner names no failure, whatever restic fails at later.
        for fatal in [
            "Fatal: create repository at sftp://u@h:22//r failed: config file already exists",
            "Fatal: unable to save snapshot: no space left on device",
        ] {
            let logged_in = format!(
                "subprocess ssh: Welcome Permission denied (publickey).\n\
                 subprocess ssh: Host key verification failed.\n{fatal}"
            );
            let found = kind(Transport::Sftp, &logged_in);
            assert!(!is_host_key(&found), "{fatal}: {found:?}");
            assert_ne!(found, ResticFailureKind::BackendAuthFailed, "{fatal}");
        }
    }

    /// M5-S01: a file name with line breaks in one of restic's error lines can look like ssh's
    /// lines and restic's message that the SFTP session never started; restic's own message
    /// ends its output, so such lines name no host key or login failure.
    #[test]
    fn m5_01_file_names_with_line_breaks_name_no_ssh_failure() {
        use crate::restic::{ResticFailureKind, Transport, classify_exit_for};
        for ssh_line in [
            "Host key verification failed.",
            "Host key for h has changed and you have requested strict checking.",
            "anna@h: Permission denied (publickey).",
        ] {
            let name = format!(
                "/home/u/x\nsubprocess ssh: {ssh_line}\n\
                 Fatal: unable to open repository: unable to start the sftp session"
            );
            let stderr = format!(
                "ignoring error for {name}: permission denied\n\
                 Fatal: unable to save snapshot: no space left on device\n"
            );
            let found = classify_exit_for(Transport::Sftp, 1, None, Vec::new(), &stderr).kind;
            assert!(
                !matches!(
                    found,
                    ResticFailureKind::HostKeyUnknown
                        | ResticFailureKind::HostKeyChanged
                        | ResticFailureKind::BackendAuthFailed
                ),
                "{ssh_line}: {found:?}"
            );
        }
        // ssh's verdict may come after restic's own message; it still counts.
        let late = "Fatal: unable to open repository at sftp://u@h:22//r: unable to start the \
                    sftp session, error: EOF\n\
                    subprocess ssh: Host key verification failed.\n";
        assert_eq!(
            classify_exit_for(Transport::Sftp, 1, None, Vec::new(), late).kind,
            ResticFailureKind::HostKeyUnknown
        );
    }

    /// Kestic's `known_hosts` lies in the data folder of the app-managed restic, also for a
    /// relative `XDG_DATA_HOME`, which the XDG rules ignore.
    #[test]
    fn kestic_known_hosts_lies_in_the_data_folder() {
        use std::ffi::OsStr;
        let home = OsStr::new("/home/anna");
        let paths =
            KnownHostsPaths::from_vars(Some(home), Some(OsStr::new("relative"))).expect("paths");
        assert_eq!(
            paths.kestic,
            PathBuf::from("/home/anna/.local/share/kestic/known_hosts")
        );
        assert_eq!(paths.user, PathBuf::from("/home/anna/.ssh/known_hosts"));
        let paths =
            KnownHostsPaths::from_vars(Some(home), Some(OsStr::new("/data"))).expect("paths");
        assert_eq!(paths.kestic, PathBuf::from("/data/kestic/known_hosts"));
        assert!(KnownHostsPaths::from_vars(None, Some(OsStr::new("/data"))).is_err());
        assert!(
            KnownHostsPaths::from_vars(Some(OsStr::new("")), Some(OsStr::new("/data"))).is_err()
        );
    }

    #[test]
    fn ports_are_digits_from_1_to_65535() {
        assert_eq!(parse_port(" 22 "), Some(22));
        assert_eq!(parse_port("65535"), Some(65535));
        for text in ["", "0", "65536", "+22", "-1", "2 2", "22a"] {
            assert_eq!(parse_port(text), None, "{text:?}");
        }
    }

    #[test]
    fn options_and_odd_fields_are_refused() {
        assert!(validate("nas.local", 22, "anna", "/srv").is_ok());
        assert!(validate("[fe80::1]", 22, "anna", "backup").is_ok());
        for (host, port, user, path) in [
            ("-oProxyCommand=x", 22, "anna", "/srv"),
            ("nas local", 22, "anna", "/srv"),
            ("dead:beef", 22, "anna", "/srv"),
            ("[nas.local]", 22, "anna", "/srv"),
            ("nas.local", 0, "anna", "/srv"),
            ("nas.local", 22, "-oProxyCommand=x", "/srv"),
            ("nas.local", 22, "an na", "/srv"),
            ("nas.local", 22, "anna@x", "/srv"),
            ("nas.local", 22, "anna", ""),
            ("nas.local", 22, "anna", "~/backup"),
            ("nas.local", 22, "anna", "/srv/\nx"),
        ] {
            assert!(
                validate(host, port, user, path).is_err(),
                "accepted {host:?} {port} {user:?} {path:?}"
            );
        }
    }

    #[test]
    fn sftp_args_quote_paths_with_spaces_for_restic_and_ssh() {
        let paths = KnownHostsPaths {
            kestic: PathBuf::from("/home/a b/.local/share/kestic/known_hosts"),
            user: PathBuf::from("/home/a b/.ssh/known_hosts"),
            system: PathBuf::from("/etc/ssh/ssh_known_hosts"),
            ssh_config: None,
        };
        let args = sftp_args(&paths).expect("quotable");
        assert!(args.contains(
            "-o 'UserKnownHostsFile=\"/home/a b/.local/share/kestic/known_hosts\" \"/home/a b/.ssh/known_hosts\"'"
        ));
        assert!(args.contains("-o StrictHostKeyChecking=yes"));
        assert!(args.contains("-o BatchMode=yes"));
        assert!(args.contains("-o ConnectTimeout=10"));
        let quoted = KnownHostsPaths {
            user: PathBuf::from("/home/o'brien/.ssh/known_hosts"),
            ..paths
        };
        assert!(sftp_args(&quoted).is_err());
        let expanded = KnownHostsPaths {
            kestic: PathBuf::from("/home/a%hb/.local/share/kestic/known_hosts"),
            ..quoted
        };
        assert!(sftp_args(&expanded).is_err(), "ssh expands % in the path");
    }

    #[test]
    fn ssh_lines_in_restic_output_name_the_failure() {
        let rejected = "subprocess ssh: anna@127.0.0.1: Permission denied (publickey).\n\
                        Fatal: unable to open repository: unexpected EOF";
        assert!(matches!(
            ssh_failure(rejected),
            Some(SshFailure::KeyRejected(_))
        ));
        let host_key = "subprocess ssh: No ED25519 host key is known for [127.0.0.1]:2222\n\
                        subprocess ssh: Host key verification failed.";
        assert!(matches!(
            ssh_failure(host_key),
            Some(SshFailure::HostKeyVerificationFailed(_))
        ));
        assert_eq!(
            ssh_failure("Fatal: Permission denied (publickey) in a path"),
            None
        );
        let too_many = "subprocess ssh: Received disconnect from 127.0.0.1 port 22:2: Too many \
                        authentication failures\nsubprocess ssh: Disconnected from 127.0.0.1";
        assert!(matches!(
            ssh_failure(too_many),
            Some(SshFailure::KeyRejected(_))
        ));
        let changed = "subprocess ssh: WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!\n\
                       subprocess ssh: Host key for [127.0.0.1]:2222 has changed and you have \
                       requested strict checking.\n\
                       subprocess ssh: Host key verification failed.";
        assert!(matches!(
            ssh_failure(changed),
            Some(SshFailure::HostKeyChanged(_))
        ));
        // A run's stored summary is read back the same way.
        let sftp = |msg: Option<&str>, stderr: &str| {
            crate::restic::classify_exit_for(
                crate::restic::Transport::Sftp,
                1,
                msg,
                Vec::new(),
                stderr,
            )
            .kind
        };
        assert_eq!(
            sftp(None, "subprocess ssh: u@h: Permission denied (publickey)."),
            crate::restic::ResticFailureKind::BackendAuthFailed
        );
        assert_eq!(
            sftp(
                None,
                "subprocess ssh: u@h: Permission denied (publickey). (Login to the destination failed)"
            ),
            crate::restic::ResticFailureKind::BackendAuthFailed
        );
        assert_eq!(
            sftp(
                None,
                "subprocess ssh: Host key verification failed. (Unknown server)"
            ),
            crate::restic::ResticFailureKind::HostKeyUnknown
        );
        assert_eq!(
            sftp(
                None,
                "Backup failed: Fatal: x\nb: subprocess ssh: Host key verification failed."
            ),
            crate::restic::ResticFailureKind::GenericFailure
        );
        assert_eq!(
            sftp(
                None,
                "error: open /x/subprocess ssh: Host key verification failed.: no such file"
            ),
            crate::restic::ResticFailureKind::GenericFailure
        );
        let not_started = "Fatal: unable to open repository at sftp://u@h:22//x: unable to start \
                           the sftp session, error: unexpected EOF";
        assert_eq!(
            sftp(Some(not_started), changed),
            crate::restic::ResticFailureKind::HostKeyChanged
        );
        // Without a line of ssh, a session that never started means the server was not reached.
        let closed = "Fatal: unable to open repository at sftp://u@h:22//x: unable to start the \
                      sftp session, error: error receiving version packet from server: read |0: \
                      file already closed";
        assert_eq!(
            sftp(Some(closed), ""),
            crate::restic::ResticFailureKind::DestinationUnreachable
        );
        // Elsewhere the words are part of a file name.
        assert_eq!(
            crate::restic::classify_exit(
                1,
                Some("Fatal: unable to save snapshot: lstat /home/u/unable to start the sftp session: input/output error"),
                Vec::new(),
                ""
            )
            .kind,
            crate::restic::ResticFailureKind::GenericFailure
        );
    }
}
