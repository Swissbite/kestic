// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Host keys of SFTP servers: which name ssh looks the server up by (`ssh -G`), what the three
//! `known_hosts` files say about it (`ssh-keygen -F`), which keys the server shows
//! (`ssh-keyscan`), and Kestic's own `known_hosts` file, the only one Kestic writes.

use crate::destination::sftp;
use crate::destination::sftp::{
    DEFAULT_PORT, KnownHostsPathError, KnownHostsPaths, SshFailure, ssh_config_args, ssh_host,
};
use crate::process::bounded_command::output_with_stdin;
use crate::sync::LockUnpoisoned;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, mpsc};
use std::time::Duration;

/// Key types Kestic asks a server for, in the order it prefers them.
const SCAN_TYPES: &str = "ed25519,ecdsa,rsa";

/// Longest `ssh-keyscan` waits for a server.
pub(super) const SCAN_TIMEOUT: Duration = Duration::from_secs(10);

/// Longest Kestic waits for `ssh -G`, `ssh-keygen` or `ssh-keyscan` (whose own limit is
/// [`SCAN_TIMEOUT`]).
const TOOL_TIMEOUT: Duration = Duration::from_secs(12);

/// Every write of Kestic's `known_hosts` file in this process, one after the other.
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// How ssh reaches a server after `~/.ssh/config`: the host name, the port and the name of its
/// `known_hosts` entries (`HostKeyAlias`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct SshTarget {
    hostname: String,
    port: u16,
    host_key_alias: Option<String>,
}

impl SshTarget {
    /// The name ssh looks up in `known_hosts`: the alias, else the host on port 22 and
    /// `[host]:port` on any other port.
    fn known_hosts_name(&self) -> String {
        match &self.host_key_alias {
            Some(alias) => alias.clone(),
            None if self.port == DEFAULT_PORT => self.hostname.clone(),
            None => format!("[{}]:{}", self.hostname, self.port),
        }
    }
}

/// A host key shown by a server that no `known_hosts` file knows yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedHostKey {
    /// Name of the `known_hosts` line (see `SshTarget::known_hosts_name`).
    pub name: String,
    pub host: String,
    pub port: u16,
    pub key_type: String,
    /// The key in base64, as in `known_hosts`.
    pub(super) key: String,
    /// `SHA256:…` as `ssh-keygen -l` shows it.
    pub fingerprint_sha256: String,
}

/// What the `known_hosts` files say about the key a server shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostKeyCheck {
    /// A file has the key the server shows.
    Known,
    /// No file knows the server; the key to ask the user about.
    Unknown(ScannedHostKey),
    /// A file has another key of the same type for this server.
    Changed(Box<ChangedHostKey>),
    /// The server showed no key (not reachable, no ssh server); `String` is the reason.
    NoKey(String),
}

/// A server whose key differs from the one a `known_hosts` file has for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedHostKey {
    /// The file with the old entry.
    pub file: PathBuf,
    /// What the user may confirm instead: only when the old entry is in Kestic's own file, no
    /// other file knows the server and no key of it is revoked.
    pub replacement: Option<HostKeyReplacement>,
}

impl ChangedHostKey {
    /// A changed key that Kestic offers no replacement for.
    pub(super) fn in_file(file: &Path) -> Box<Self> {
        Box::new(Self {
            file: file.to_path_buf(),
            replacement: None,
        })
    }
}

/// The key a server shows now, and the one Kestic's `known_hosts` file has for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostKeyReplacement {
    pub new: ScannedHostKey,
    pub old_key_type: String,
    /// The old key in base64, as in `known_hosts`.
    pub(super) old_key: String,
    pub old_fingerprint_sha256: String,
    /// The other keys Kestic's file had for the server when the replacement was offered, as
    /// type and base64 key; replacing removes their lines too.
    pub(super) kept: Vec<(String, String)>,
}

/// Why the host key could not be checked or written.
#[derive(Debug, thiserror::Error)]
pub enum HostKeyError {
    /// ssh reaches the server through another one (`ProxyJump`, `ProxyCommand`).
    #[error("the server '{0}' is reached through a jump host, which Kestic does not support yet")]
    JumpHost(String),
    /// The ssh configuration gives the server a name (`HostName`, `HostKeyAlias`) that would be
    /// a pattern or a broken line in `known_hosts`.
    #[error(
        "the ssh configuration names the server '{}', which cannot stand in a known_hosts line",
        .0.escape_default()
    )]
    UnusableName(String),
    #[error(transparent)]
    Paths(#[from] KnownHostsPathError),
    #[error("{program} failed: {detail}")]
    Tool { program: String, detail: String },
    /// The program got no answer in time (a server that stops answering).
    #[error("{program} got no answer within {secs} s")]
    NoAnswer { program: String, secs: u64 },
    /// `ssh -G` did not end in time: a command of the ssh configuration (`Match exec`) hangs.
    #[error("ssh did not finish reading its configuration within {secs} s")]
    ConfigNoAnswer { secs: u64 },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl HostKeyError {
    /// Whether a program got no answer in time: from the server, or from a command of the ssh
    /// configuration that may wait for the network. Before a run both count as an unreachable
    /// server, not as a host key problem.
    pub fn is_no_answer(&self) -> bool {
        matches!(self, Self::NoAnswer { .. } | Self::ConfigNoAnswer { .. })
    }
}

/// One `known_hosts` entry for a server: its marker (`@revoked`, if any), type and key.
#[derive(Debug, Clone, PartialEq, Eq)]
struct KnownEntry {
    revoked: bool,
    key_type: String,
    key: String,
}

fn run_tool(
    program: &str,
    args: &[String],
    stdin: Option<&str>,
) -> Result<std::process::Output, HostKeyError> {
    run_tool_within(program, args, stdin, TOOL_TIMEOUT)
}

/// [`run_tool`] that stops the program after `limit`.
fn run_tool_within(
    program: &str,
    args: &[String],
    stdin: Option<&str>,
    limit: Duration,
) -> Result<std::process::Output, HostKeyError> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    // ssh reads the user's configuration (`Match exec`) and resolves names; none of that may hold
    // up a connection test or the check before a run. At the time limit the commands ssh started
    // for the configuration end with it.
    output_with_stdin(cmd, limit, stdin.map(str::as_bytes)).map_err(|err| match err.kind() {
        std::io::ErrorKind::TimedOut => HostKeyError::NoAnswer {
            program: program.to_string(),
            secs: limit.as_secs(),
        },
        _ => HostKeyError::Tool {
            program: program.to_string(),
            detail: err.to_string(),
        },
    })
}

/// Asks ssh how it would reach `host` (`ssh -G`, which only reads the configuration): the user's
/// configuration, or `config` when set (see [`KnownHostsPaths::ssh_config`]).
fn resolve_target(
    host: &str,
    port: u16,
    user: &str,
    config: Option<&Path>,
) -> Result<SshTarget, HostKeyError> {
    resolve_target_within(host, port, user, config, TOOL_TIMEOUT)
}

/// Checks the ssh configuration for `host`, `port`, and `user` via `ssh -G` without
/// connecting to the server (`ssh-keyscan`), so `ProxyJump` / unusable names are still caught.
pub(super) fn check_sftp_ssh_config(
    host: &str,
    port: u16,
    user: &str,
    ssh_config: Option<&Path>,
) -> Result<(), HostKeyError> {
    resolve_target(host, port, user, ssh_config).map(|_| ())
}

/// [`resolve_target`] that stops ssh after `limit` (the user's configuration may run commands).
fn resolve_target_within(
    host: &str,
    port: u16,
    user: &str,
    config: Option<&Path>,
    limit: Duration,
) -> Result<SshTarget, HostKeyError> {
    let host = ssh_host(host);
    let mut args = ssh_config_args(config);
    args.extend([
        "-G".to_string(),
        "-p".to_string(),
        port.to_string(),
        "-l".to_string(),
        user.trim().to_string(),
        "--".to_string(),
        host.clone(),
    ]);
    let out = run_tool_within("ssh", &args, None, limit).map_err(|err| match err {
        HostKeyError::NoAnswer { secs, .. } => HostKeyError::ConfigNoAnswer { secs },
        other => other,
    })?;
    if !out.status.success() {
        return Err(HostKeyError::Tool {
            program: "ssh -G".to_string(),
            detail: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let value = |key: &str| {
        text.lines()
            .filter_map(|line| line.split_once(' '))
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.to_string())
            .filter(|v| !v.is_empty())
    };
    // `none` turns a jump host off; as a name or alias it is a name.
    let jump = |key: &str| value(key).filter(|v| !v.eq_ignore_ascii_case("none"));
    if jump("proxyjump").is_some() || jump("proxycommand").is_some() {
        return Err(HostKeyError::JumpHost(host));
    }
    let target = SshTarget {
        hostname: value("hostname").unwrap_or(host),
        port: value("port").and_then(|p| p.parse().ok()).unwrap_or(port),
        host_key_alias: value("hostkeyalias"),
    };
    for name in std::iter::once(&target.hostname).chain(&target.host_key_alias) {
        if !is_plain_name(name) {
            return Err(HostKeyError::UnusableName(name.clone()));
        }
    }
    Ok(target)
}

/// Whether `name` stands for exactly one host in a `known_hosts` line: no space that splits
/// the line, no pattern (`*`, `?`, `!`), list (`,`) or hash (`|`) character, and no start that
/// makes the line a marker (`@`), a comment (`#`) or an option (`-`).
fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['@', '#', '-'])
        && !name.chars().any(|c| {
            c.is_whitespace() || c.is_control() || matches!(c, '*' | '?' | '!' | ',' | '|')
        })
}

/// The entries for `name` in `file` (`ssh-keygen -F`, which also finds hashed names). A missing
/// file has none.
fn lookup(name: &str, file: &Path) -> Result<Vec<KnownEntry>, HostKeyError> {
    Ok(find(name, file)?.map_or_else(Vec::new, |out| parse_entries(&out)))
}

/// What `ssh-keygen -F` prints for `name` in `file`; `None` when the file is missing or
/// unreadable or has no line for it.
fn find(name: &str, file: &Path) -> Result<Option<String>, HostKeyError> {
    // ssh skips a file it cannot read; so does Kestic.
    if !file.is_file() || fs::File::open(file).is_err() {
        return Ok(None);
    }
    let out = run_tool(
        "ssh-keygen",
        &[
            "-F".to_string(),
            name.to_string(),
            "-f".to_string(),
            file.to_string_lossy().into_owned(),
        ],
        None,
    )?;
    match out.status.code() {
        Some(0) => Ok(Some(String::from_utf8_lossy(&out.stdout).into_owned())),
        Some(1) => Ok(None),
        _ => Err(HostKeyError::Tool {
            program: "ssh-keygen -F".to_string(),
            detail: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        }),
    }
}

fn parse_entries(text: &str) -> Vec<KnownEntry> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let first = fields.next()?;
            let revoked = match first {
                "@revoked" => true,
                // A certificate authority signs host keys; it is no key of this host.
                m if m.starts_with('@') => return None,
                _ => false,
            };
            if revoked {
                fields.next()?;
            }
            let key_type = fields.next()?;
            let key = fields.next()?;
            // ssh ignores a line whose key it cannot read, so it is no key of the host.
            is_key_blob(key_type, key).then(|| KnownEntry {
                revoked,
                key_type: key_type.to_string(),
                key: key.to_string(),
            })
        })
        .collect()
}

/// Whether `key` is a public key of `key_type` as ssh writes it: base64 of length-prefixed
/// fields that fill it exactly, at least the type and one more, the first naming the type.
fn is_key_blob(key_type: &str, key: &str) -> bool {
    let Some(blob) = decode_base64(key) else {
        return false;
    };
    let mut rest = blob.as_slice();
    let mut fields: Vec<&[u8]> = Vec::new();
    while let Some((len, tail)) = rest.split_first_chunk::<4>() {
        let Ok(len) = usize::try_from(u32::from_be_bytes(*len)) else {
            return false;
        };
        if tail.len() < len {
            return false;
        }
        let (field, tail) = tail.split_at(len);
        fields.push(field);
        rest = tail;
    }
    rest.is_empty() && fields.len() >= 2 && fields[0] == key_type.as_bytes()
}

/// Standard base64 with padding; `None` for anything else.
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let body = text.trim_end_matches('=');
    if !text.len().is_multiple_of(4) || text.len() - body.len() > 2 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0_u32, 0_u32);
    for c in body.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from(acc >> bits).ok()?);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// The keys of `types` that `target` shows (`ssh-keyscan`), in the order of [`SCAN_TYPES`], and
/// whether an SSH server answered at all (its banner). Like ssh, it tries the addresses of the
/// host name one after the other until one answers, within `timeout`.
fn scan(
    target: &SshTarget,
    types: &str,
    timeout: Duration,
) -> Result<(Vec<(String, String)>, bool), HostKeyError> {
    let started = std::time::Instant::now();
    let mut result = (Vec::new(), false);
    for address in scan_addresses(target, timeout, resolve) {
        let left = timeout.saturating_sub(started.elapsed());
        if left < Duration::from_secs(1) {
            break;
        }
        result = scan_address(&address, target.port, types, left)?;
        if result.1 || !result.0.is_empty() {
            break;
        }
    }
    Ok(result)
}

/// The addresses of a host name and port, as the system resolves them.
fn resolve(host: &str, port: u16) -> Vec<std::net::IpAddr> {
    use std::net::ToSocketAddrs;
    (host, port)
        .to_socket_addrs()
        .map_or_default(|addrs| addrs.map(|addr| addr.ip()).collect())
}

/// The addresses ssh would try for `target`: the IP address itself, else those the host name
/// resolves to within `limit` (the name itself when it does not resolve in time, so
/// `ssh-keyscan` reports that). A resolver that hangs keeps only its own thread.
fn scan_addresses(
    target: &SshTarget,
    limit: Duration,
    resolver: fn(&str, u16) -> Vec<std::net::IpAddr>,
) -> Vec<String> {
    if target.hostname.parse::<std::net::IpAddr>().is_ok() {
        return vec![target.hostname.clone()];
    }
    let (tx, rx) = mpsc::channel();
    let (host, port) = (target.hostname.clone(), target.port);
    std::thread::spawn(move || tx.send(resolver(&host, port)));
    let mut addresses: Vec<String> = Vec::new();
    for ip in rx.recv_timeout(limit).unwrap_or_default() {
        let ip = ip.to_string();
        if !addresses.contains(&ip) {
            addresses.push(ip);
        }
    }
    if addresses.is_empty() {
        addresses.push(target.hostname.clone());
    }
    addresses
}

/// [`scan`] of one address; `timeout` is cut to whole seconds, at least one.
fn scan_address(
    address: &str,
    port: u16,
    types: &str,
    timeout: Duration,
) -> Result<(Vec<(String, String)>, bool), HostKeyError> {
    let secs = timeout.min(SCAN_TIMEOUT).as_secs().max(1);
    // `-T` does not limit a server that stops after its banner.
    let out = run_tool_within(
        "ssh-keyscan",
        &[
            "-T".to_string(),
            secs.to_string(),
            "-p".to_string(),
            port.to_string(),
            "-t".to_string(),
            types.to_string(),
            "--".to_string(),
            address.to_string(),
        ],
        None,
        Duration::from_secs(secs + 1),
    )?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    // OpenSSH prints the banner comment on stdout, older versions on stderr.
    let answered = stdout
        .lines()
        .chain(String::from_utf8_lossy(&out.stderr).lines())
        .any(|line| line.starts_with('#') && line.contains(" SSH-"));
    let mut keys: Vec<(String, String)> = stdout
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter_map(|line| {
            let mut fields = line.split_whitespace().skip(1);
            Some((fields.next()?.to_string(), fields.next()?.to_string()))
        })
        .collect();
    keys.sort_by_key(|(key_type, _)| type_rank(key_type));
    Ok((keys, answered))
}

/// The `ssh-keyscan -t` list for a server with `entries`: only the types the files know, so a
/// known server gets one connection (servers count connections without login against the
/// address, `PerSourcePenalties`); all of [`SCAN_TYPES`] for an unknown one.
fn scan_types<'a>(entries: impl Iterator<Item = &'a KnownEntry>) -> String {
    let mut types: Vec<&str> = Vec::new();
    for entry in entries {
        let scan_type = match entry.key_type.as_str() {
            "ssh-ed25519" => "ed25519",
            t if t.starts_with("ecdsa-sha2-") => "ecdsa",
            "ssh-rsa" => "rsa",
            _ => return SCAN_TYPES.to_string(),
        };
        if !types.contains(&scan_type) {
            types.push(scan_type);
        }
    }
    if types.is_empty() {
        SCAN_TYPES.to_string()
    } else {
        types.join(",")
    }
}

fn type_rank(key_type: &str) -> u8 {
    if key_type == "ssh-ed25519" {
        0
    } else if key_type.starts_with("ecdsa-") {
        1
    } else {
        2
    }
}

/// `SHA256:…` of a key (`ssh-keygen -l -E sha256`).
fn fingerprint(key_type: &str, key: &str) -> Result<String, HostKeyError> {
    let out = run_tool(
        "ssh-keygen",
        &[
            "-l".to_string(),
            "-E".to_string(),
            "sha256".to_string(),
            "-f".to_string(),
            "-".to_string(),
        ],
        Some(&format!("{key_type} {key}\n")),
    )?;
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .find(|word| word.starts_with("SHA256:"))
        .map(ToOwned::to_owned)
        .ok_or_else(|| HostKeyError::Tool {
            program: "ssh-keygen -l".to_string(),
            detail: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        })
}

/// Compares the keys the server shows with the three `known_hosts` files: a file with another
/// key of the same type (or the shown key revoked) is a changed key, whatever the other files
/// say; else a file with a shown key makes it known.
pub(super) fn check_host_key(
    host: &str,
    port: u16,
    user: &str,
    paths: &KnownHostsPaths,
    timeout: Duration,
) -> Result<HostKeyCheck, HostKeyError> {
    // Asking ssh and the files counts against the time of the scan.
    let started = std::time::Instant::now();
    let target = resolve_target_within(host, port, user, paths.ssh_config.as_deref(), timeout)?;
    let name = target.known_hosts_name();
    let mut entries = Vec::new();
    for file in paths.all() {
        entries.extend(lookup(&name, file)?.into_iter().map(|e| (file, e)));
    }
    let types = scan_types(entries.iter().map(|(_, e)| e));
    let (mut scanned, answered) = scan(&target, &types, timeout.saturating_sub(started.elapsed()))?;
    // The server answered without a key of the known types: ask for all types in the time left,
    // to tell a server that now shows another type from one that did not finish its answer.
    let left = timeout.saturating_sub(started.elapsed());
    if scanned.is_empty() && answered && types != SCAN_TYPES && left >= Duration::from_secs(1) {
        scanned = scan(&target, SCAN_TYPES, left)?.0;
    }
    // A known server that shows keys, but none of a known type, has changed: a new type is not
    // offered for trust, as ssh with strict checking would not accept it either.
    let known_entry = entries.iter().find(|(_, e)| !e.revoked);
    if let Some((file, _)) = known_entry
        && !scanned.is_empty()
        && !scanned
            .iter()
            .any(|(t, _)| entries.iter().any(|(_, e)| !e.revoked && e.key_type == *t))
    {
        return changed(file, &entries, &scanned, &target, paths);
    }
    let Some((first_type, first_key)) = scanned.first().cloned() else {
        return Ok(HostKeyCheck::NoKey(format!(
            "no SSH host key received from {name}"
        )));
    };
    let mut known = false;
    for (file, entry) in &entries {
        let shown = scanned.iter().find(|(t, _)| *t == entry.key_type);
        match shown {
            Some((_, key)) if entry.revoked == (*key == entry.key) => {
                return changed(file, &entries, &scanned, &target, paths);
            }
            Some(_) if !entry.revoked => known = true,
            _ => {}
        }
    }
    if known {
        return Ok(HostKeyCheck::Known);
    }
    Ok(HostKeyCheck::Unknown(ScannedHostKey {
        fingerprint_sha256: fingerprint(&first_type, &first_key)?,
        name,
        host: target.hostname,
        port: target.port,
        key_type: first_type,
        key: first_key,
    }))
}

/// The changed key in `file`, with the replacement the user may confirm when the old entries
/// are only in Kestic's own file and none of them is revoked.
fn changed(
    file: &Path,
    entries: &[(&Path, KnownEntry)],
    scanned: &[(String, String)],
    target: &SshTarget,
    paths: &KnownHostsPaths,
) -> Result<HostKeyCheck, HostKeyError> {
    let only_kestic = entries
        .iter()
        .all(|(f, e)| *f == paths.kestic.as_path() && !e.revoked);
    let name = target.known_hosts_name();
    let replacement = if only_kestic
        && file == paths.kestic.as_path()
        && foreign_file(&name, paths)?.is_none()
        && only_own_lines(&name, &paths.kestic)?
    {
        replacement(entries, scanned, target)
    } else {
        None
    };
    Ok(HostKeyCheck::Changed(Box::new(ChangedHostKey {
        file: file.to_path_buf(),
        replacement,
    })))
}

/// The user's or the system file when ssh-keygen finds any line for `name` there, including
/// one Kestic does not read as a key of the server (a certificate authority): those files are
/// the user's, so Kestic offers nothing that would override them.
fn foreign_file<'a>(
    name: &str,
    paths: &'a KnownHostsPaths,
) -> Result<Option<&'a Path>, HostKeyError> {
    for file in [&paths.user, &paths.system] {
        if find(name, file)?.is_some() {
            return Ok(Some(file.as_path()));
        }
    }
    Ok(None)
}

/// Whether every line of `file` with a key for `name` names the server itself: a pattern line
/// also stands for other servers, so Kestic does not rewrite it.
fn only_own_lines(name: &str, file: &Path) -> Result<bool, HostKeyError> {
    Ok(lookup_lines(name, file)?
        .iter()
        .all(|(_, entry, text)| entry.is_none() || names_server_itself(text, name)))
}

/// Whether a `known_hosts` line names the server itself, hashed or as one of its plain names,
/// with no pattern beside it that ssh would match as well.
fn names_server_itself(line: &str, name: &str) -> bool {
    let mut fields = line.split_whitespace();
    let mut names = fields.next().unwrap_or_default();
    if names.starts_with('@') {
        names = fields.next().unwrap_or_default();
    }
    if names.starts_with('|') {
        return true;
    }
    let items: Vec<&str> = names.split(',').filter(|n| !n.is_empty()).collect();
    items.iter().any(|n| n.eq_ignore_ascii_case(name))
        && !items.iter().any(|n| n.contains(['*', '?', '!']))
}

/// The key the server shows of the type Kestic's entry has (else the one it prefers), and that
/// entry (else Kestic's first one). `None` when ssh-keygen cannot print a fingerprint of either
/// key: the key stays reported as changed, without an offer.
fn replacement(
    entries: &[(&Path, KnownEntry)],
    scanned: &[(String, String)],
    target: &SshTarget,
) -> Option<HostKeyReplacement> {
    // The entry whose type the server shows with another key; when the server shows none of
    // the stored types, its preferred key replaces the first entry.
    let conflict = entries.iter().find_map(|(_, e)| {
        scanned
            .iter()
            .find(|(t, k)| *t == e.key_type && *k != e.key)
            .map(|shown| (e, shown))
    });
    let (old, (new_type, new_key)) =
        conflict.or_else(|| Some((&entries.first()?.1, scanned.first()?)))?;
    let kept = entries
        .iter()
        .map(|(_, e)| e)
        .filter(|e| *e != old)
        .map(|e| (e.key_type.clone(), e.key.clone()))
        .collect();
    Some(HostKeyReplacement {
        new: ScannedHostKey {
            fingerprint_sha256: fingerprint(new_type, new_key).ok()?,
            name: target.known_hosts_name(),
            host: target.hostname.clone(),
            port: target.port,
            key_type: new_type.clone(),
            key: new_key.clone(),
        },
        old_fingerprint_sha256: fingerprint(&old.key_type, &old.key).ok()?,
        old_key_type: old.key_type.clone(),
        old_key: old.key.clone(),
        kept,
    })
}

/// Replaces the lines of the server in Kestic's `known_hosts` file with the key the user
/// confirmed; the other files stay as they are. Looks the name up in all three files again
/// first: an entry for the server in another file, a revoked entry, an entry in Kestic's file
/// that is none of the keys it had at the offer and not the new key, or a line that no longer
/// is what ssh-keygen found for the server is a changed key, and nothing is written.
/// Returns `Known` once written, `Changed` for such a conflict, and `Unknown` when Kestic's file
/// no longer has the old key (the destination was removed meanwhile): the user then trusts the
/// server as a new one.
pub fn replace(
    paths: &KnownHostsPaths,
    replacement: &HostKeyReplacement,
) -> Result<HostKeyCheck, HostKeyError> {
    let new = &replacement.new;
    if !is_plain_name(&new.name) {
        return Err(HostKeyError::UnusableName(new.name.clone()));
    }
    let _guard = WRITE_LOCK.lock_unpoisoned();
    if let Some(file) = foreign_file(&new.name, paths)? {
        return Ok(HostKeyCheck::Changed(ChangedHostKey::in_file(file)));
    }
    let found = lookup_lines(&new.name, &paths.kestic)?;
    let content = read_existing(&paths.kestic)?;
    let lines: Vec<&[u8]> = content.split_inclusive(|&b| b == b'\n').collect();
    let is_old =
        |e: &KnownEntry| e.key_type == replacement.old_key_type && e.key == replacement.old_key;
    let allowed = |e: &KnownEntry| {
        is_old(e)
            || (e.key_type == new.key_type && e.key == new.key)
            || replacement
                .kept
                .iter()
                .any(|(t, k)| *t == e.key_type && *k == e.key)
    };
    let mut remove = Vec::new();
    let mut has_old = false;
    // Lines ssh cannot read as a key of the server (certificate authorities, broken keys) stay.
    for (number, entry, _) in &found {
        let Some(entry) = entry else {
            continue;
        };
        let line = number.checked_sub(1).and_then(|i| lines.get(i).copied());
        if entry.revoked || !allowed(entry) || !still_the_entry(line, entry, &new.name) {
            return Ok(HostKeyCheck::Changed(ChangedHostKey::in_file(
                &paths.kestic,
            )));
        }
        has_old |= is_old(entry);
        remove.push(*number);
    }
    if !has_old {
        return Ok(HostKeyCheck::Unknown(new.clone()));
    }
    let mut next = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if remove.contains(&(index + 1)) {
            next.extend_from_slice(&without_name(line, &new.name));
        } else {
            next.extend_from_slice(line);
        }
    }
    if !next.is_empty() && !next.ends_with(b"\n") {
        next.push(b'\n');
    }
    next.extend_from_slice(format!("{} {} {}\n", new.name, new.key_type, new.key).as_bytes());
    write_atomically(&paths.kestic, &next)?;
    Ok(HostKeyCheck::Known)
}

/// Whether `line` of the file still holds `entry` and names the server `name` itself: the file
/// may have changed since ssh-keygen read it.
fn still_the_entry(line: Option<&[u8]>, entry: &KnownEntry, name: &str) -> bool {
    line.is_some_and(|line| {
        let text = String::from_utf8_lossy(line);
        parse_entries(&text).first() == Some(entry) && names_server_itself(&text, name)
    })
}

/// A line that names the server `name` itself, without `name`: empty when it names no other host
/// (a single or hashed name), else the same bytes with `name` taken out of its list of names.
fn without_name(line: &[u8], name: &str) -> Vec<u8> {
    let is_blank = |b: &u8| *b == b' ' || *b == b'\t';
    let start = line.iter().position(|b| !is_blank(b)).unwrap_or(line.len());
    let end = line[start..]
        .iter()
        .position(is_blank)
        .map_or(line.len(), |n| start + n);
    let names = &line[start..end];
    let others: Vec<&[u8]> = names
        .split(|&b| b == b',')
        .filter(|n| !n.is_empty() && !n.eq_ignore_ascii_case(name.as_bytes()))
        .collect();
    if names.starts_with(b"|") || others.is_empty() {
        return Vec::new();
    }
    [
        &line[..start],
        others.join(&b","[..]).as_slice(),
        &line[end..],
    ]
    .concat()
}

/// The lines of `file` that `ssh-keygen -F` finds for `name`, by line number, each with its
/// entry (`None` for a line whose key ssh cannot read) and its text.
fn lookup_lines(
    name: &str,
    file: &Path,
) -> Result<Vec<(usize, Option<KnownEntry>, String)>, HostKeyError> {
    let Some(out) = find(name, file)? else {
        return Ok(Vec::new());
    };
    let mut lines = Vec::new();
    let mut number = None;
    for line in out.lines() {
        if let Some(found) = line.trim().strip_prefix("# Host ") {
            number = found
                .rsplit_once("found: line ")
                .and_then(|(_, n)| n.split_whitespace().next()?.parse::<usize>().ok());
        } else if let Some(n) = number.take() {
            lines.push((n, parse_entries(line).into_iter().next(), line.to_string()));
        }
    }
    Ok(lines)
}

/// Adds `key` to Kestic's `known_hosts` file, as one unhashed line. Looks the name up in all
/// three files again first: a key of the same type written meanwhile is a changed key, and the
/// key itself already there needs no line.
pub fn trust(paths: &KnownHostsPaths, key: &ScannedHostKey) -> Result<HostKeyCheck, HostKeyError> {
    if !is_plain_name(&key.name) {
        return Err(HostKeyError::UnusableName(key.name.clone()));
    }
    let _guard = WRITE_LOCK.lock_unpoisoned();
    let mut known = false;
    for file in paths.all() {
        for entry in lookup(&key.name, file)? {
            if entry.key_type != key.key_type {
                continue;
            }
            // A revoked other key says nothing about this one; [`check_host_key`] reads it so too.
            if entry.revoked && entry.key != key.key {
                continue;
            }
            if entry.revoked || entry.key != key.key {
                return Ok(HostKeyCheck::Changed(ChangedHostKey::in_file(file)));
            }
            known = true;
        }
    }
    if known {
        return Ok(HostKeyCheck::Known);
    }
    let mut content = read_existing(&paths.kestic)?;
    if !content.is_empty() && !content.ends_with(b"\n") {
        content.push(b'\n');
    }
    content.extend_from_slice(format!("{} {} {}\n", key.name, key.key_type, key.key).as_bytes());
    write_atomically(&paths.kestic, &content)?;
    Ok(HostKeyCheck::Known)
}

/// Removes `name` from Kestic's `known_hosts` file (case-insensitively, keeping any other host
/// names on a multi-host line); the other files stay as they are. Returns whether anything changed.
pub fn forget(paths: &KnownHostsPaths, name: &str) -> Result<bool, HostKeyError> {
    let _guard = WRITE_LOCK.lock_unpoisoned();
    // Lines are kept as bytes: a line that is no UTF-8 stays as it is.
    let content = read_existing(&paths.kestic)?;
    let mut changed = false;
    let mut next = Vec::new();
    for line in content
        .split(|&b| b == b'\n')
        .filter(|line| !line.is_empty())
    {
        if line_names(&String::from_utf8_lossy(line)).any(|n| n.eq_ignore_ascii_case(name)) {
            changed = true;
            let remaining = without_name(line, name);
            if !remaining.is_empty() {
                next.extend_from_slice(&remaining);
                next.push(b'\n');
            }
        } else {
            next.extend_from_slice(line);
            next.push(b'\n');
        }
    }
    if !changed {
        return Ok(false);
    }
    write_atomically(&paths.kestic, &next)?;
    Ok(true)
}

/// The host names of a `known_hosts` line (none for comments and marker lines).
fn line_names(line: &str) -> impl Iterator<Item = &str> {
    let first = line.split_whitespace().next().unwrap_or_default();
    let names = if first.starts_with('#') || first.starts_with('@') {
        ""
    } else {
        first
    };
    names.split(',').filter(|n| !n.is_empty())
}

/// Why ssh cannot log in to the server, asked from ssh itself with Kestic's options: restic ends
/// as soon as the SFTP session fails, often before it has passed on the line of ssh that says
/// why. `None` when ssh names no host key or login failure.
pub(super) fn login_failure(
    host: &str,
    port: u16,
    user: &str,
    paths: &KnownHostsPaths,
) -> Option<SshFailure> {
    let args = sftp::sftp_ssh_args(host, port, user, paths);
    let out = run_tool("ssh", &args, None).ok()?;
    let stderr = String::from_utf8_lossy(&out.stderr)
        .lines()
        .map(|line| format!("subprocess ssh: {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    sftp::ssh_failure(&stderr)
}

/// The name of the `known_hosts` lines of an SFTP destination, as ssh resolves its host with the
/// user's configuration or `ssh_config` (see [`KnownHostsPaths::ssh_config`]); the plain host and
/// port when ssh cannot tell.
pub fn known_hosts_name(host: &str, port: u16, user: &str, ssh_config: Option<&Path>) -> String {
    resolve_target(host, port, user, ssh_config)
        .unwrap_or_else(|_| SshTarget {
            hostname: ssh_host(host),
            port,
            host_key_alias: None,
        })
        .known_hosts_name()
}

fn read_existing(path: &Path) -> Result<Vec<u8>, HostKeyError> {
    match fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err.into()),
    }
}

/// Replaces `path` with `content`: a new file only the owner can read (`0600`) in the same
/// folder, synced, then renamed over the old one, and the folder synced.
fn write_atomically(path: &Path, content: &[u8]) -> Result<(), HostKeyError> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("known_hosts path has no folder"))?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let nonce =
        crate::model::RunId::generate().map_err(|e| std::io::Error::other(e.to_string()))?;
    let temp = dir.join(format!(".known_hosts.{nonce}.tmp"));
    let written = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)?;
        file.write_all(content)?;
        file.sync_all()?;
        fs::rename(&temp, path)?;
        fs::File::open(dir)?.sync_all()
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    Ok(written?)
}

#[cfg(test)]
mod tests;
