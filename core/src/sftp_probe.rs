// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! SFTP writability probe over `ssh -s -- <host> sftp` for new SFTP repositories.

use crate::child_guard::ChildGuard;
use crate::destination::DestinationError;
use crate::known_hosts::HostKeyError;
use crate::sftp::{
    KnownHostsPaths, SshFailure, ssh_config_args, ssh_failure, ssh_host, strict_ssh_options,
};
use crate::sync::LockUnpoisoned;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

const SSH_FXP_INIT: u8 = 1;
const SSH_FXP_VERSION: u8 = 2;
const SSH_FXP_OPEN: u8 = 3;
const SSH_FXP_CLOSE: u8 = 4;
const SSH_FXP_LSTAT: u8 = 7;
const SSH_FXP_REMOVE: u8 = 13;
const SSH_FXP_STAT: u8 = 17;
const SSH_FXP_STATUS: u8 = 101;
const SSH_FXP_HANDLE: u8 = 102;
const SSH_FXP_ATTRS: u8 = 105;

const SSH_FX_OK: u32 = 0;
const SSH_FX_NO_SUCH_FILE: u32 = 2;
const SSH_FX_PERMISSION_DENIED: u32 = 3;
const SSH_FX_FAILURE: u32 = 4;

const SSH_FXF_WRITE: u32 = 0x0000_0002;
const SSH_FXF_CREAT: u32 = 0x0000_0008;
const SSH_FXF_EXCL: u32 = 0x0000_0020;

const SSH_FILEXFER_ATTR_SIZE: u32 = 0x0000_0001;
const SSH_FILEXFER_ATTR_UIDGID: u32 = 0x0000_0002;
const SSH_FILEXFER_ATTR_PERMISSIONS: u32 = 0x0000_0004;

const SFTP_VERSION: u32 = 3;
const MAX_PACKET_LEN: usize = 256 * 1024;
const STDERR_LIMIT: u64 = 64 * 1024;
const KILL_GRACE: Duration = Duration::from_secs(2);

/// Normalized ancestor chain from `path` up to `/` (for absolute paths) or `.` (for relative
/// paths), deepest path first.
pub(crate) fn sftp_ancestor_chain(path: &str) -> Vec<String> {
    let trimmed = path.trim();
    let is_abs = trimmed.starts_with('/');
    let segments: Vec<&str> = trimmed
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    if segments.is_empty() {
        return vec![if is_abs { "/" } else { "." }.to_string()];
    }
    let mut chain = Vec::with_capacity(segments.len() + 1);
    for len in (1..=segments.len()).rev() {
        let joined = segments[..len].join("/");
        chain.push(if is_abs { format!("/{joined}") } else { joined });
    }
    chain.push(if is_abs { "/" } else { "." }.to_string());
    chain
}

/// Checks whether a new repository at `path` on the SFTP server can be written by probing the
/// deepest existing ancestor folder with a temporary file that is closed and removed immediately.
pub fn probe_sftp_writable(
    host: &str,
    port: u16,
    user: &str,
    path: &str,
    timeout: Duration,
) -> Result<(), DestinationError> {
    let paths = KnownHostsPaths::from_env().map_err(HostKeyError::from)?;
    let mut cmd = build_sftp_command(host, port, user, &paths);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);

    let mut guard = ChildGuard::spawn(&mut cmd)?;
    let (mut stdin, mut stdout, stderr) = {
        let mut started = guard.lock();
        (
            started
                .stdin
                .take()
                .ok_or_else(|| io_err("missing stdin"))?,
            started
                .stdout
                .take()
                .ok_or_else(|| io_err("missing stdout"))?,
            started.stderr.take(),
        )
    };
    let child = guard.shared();
    let watchdog = ProbeWatchdog::start(Arc::clone(&child), timeout);
    let stderr_handle = thread::spawn(move || read_stderr(stderr));

    let session_res = run_sftp_probe(&mut stdin, &mut stdout, path);
    drop(stdin);
    drop(stdout);

    let wait_res = wait_shared(&child);
    guard.mark_waited();
    let timed_out = watchdog.stop();
    let stderr_text = stderr_handle.join().unwrap_or_default();

    if timed_out {
        return Err(DestinationError::NotResponding(format!(
            "SFTP writability check did not finish within {} s",
            timeout.as_secs()
        )));
    }
    let _ = wait_res?;
    map_session_result(session_res, &stderr_text)
}

fn build_sftp_command(host: &str, port: u16, user: &str, paths: &KnownHostsPaths) -> Command {
    let mut cmd = Command::new("ssh");
    cmd.args(ssh_config_args());
    cmd.args([
        "-o".to_string(),
        format!(
            "UserKnownHostsFile=\"{}\" \"{}\"",
            paths.kestic.display(),
            paths.user.display()
        ),
    ]);
    for option in strict_ssh_options() {
        cmd.args(["-o".to_string(), option]);
    }
    cmd.args([
        "-p".to_string(),
        port.to_string(),
        "-l".to_string(),
        user.trim().to_string(),
        "-s".to_string(),
        "--".to_string(),
        ssh_host(host),
        "sftp".to_string(),
    ]);
    cmd
}

enum SessionError {
    NotWritable(String),
    CommandFailed(String),
    Transport(String),
}

fn map_session_result(
    res: Result<(), SessionError>,
    stderr_text: &str,
) -> Result<(), DestinationError> {
    match res {
        Ok(()) => Ok(()),
        Err(SessionError::NotWritable(msg)) => Err(DestinationError::NotWritable(msg)),
        Err(SessionError::CommandFailed(msg)) => Err(DestinationError::CommandFailed {
            exit_code: 1,
            message: msg,
            kind: crate::restic::ResticFailureKind::GenericFailure,
        }),
        Err(SessionError::Transport(detail)) => match ssh_failure(stderr_text) {
            Some(SshFailure::KeyRejected(line)) => Err(DestinationError::SshKeyRejected(line)),
            Some(SshFailure::SubsystemRefused(line)) => Err(DestinationError::Unreachable(line)),
            _ => Err(DestinationError::Unreachable(detail)),
        },
    }
}

fn run_sftp_probe(
    stdin: &mut impl Write,
    stdout: &mut impl Read,
    path: &str,
) -> Result<(), SessionError> {
    send_packet(stdin, SSH_FXP_INIT, &SFTP_VERSION.to_be_bytes())?;
    let (ptype, _payload) = read_packet(stdout)?;
    if ptype != SSH_FXP_VERSION {
        return Err(SessionError::Transport(format!(
            "unexpected SFTP handshake reply type {ptype}"
        )));
    }

    let mut next_id = 1u32;
    let dir = find_writable_ancestor(stdin, stdout, path, &mut next_id)?;
    let nonce =
        crate::model::RunId::generate().map_err(|e| SessionError::Transport(e.to_string()))?;
    let name = format!(".kestic-write-probe-{nonce}");
    let probe_path = match dir.as_str() {
        "/" => format!("/{name}"),
        "." => name,
        other => format!("{other}/{name}"),
    };
    probe_create_and_remove(stdin, stdout, &probe_path, &mut next_id)
}

fn find_writable_ancestor(
    stdin: &mut impl Write,
    stdout: &mut impl Read,
    path: &str,
    next_id: &mut u32,
) -> Result<String, SessionError> {
    let chain = sftp_ancestor_chain(path);
    for (idx, candidate) in chain.iter().enumerate() {
        let has_parent = idx + 1 < chain.len();
        let (ptype, payload) = send_stat(stdin, stdout, SSH_FXP_STAT, candidate, next_id)?;
        match ptype {
            SSH_FXP_ATTRS => {
                if !attrs_allow_directory(&payload)? {
                    return Err(SessionError::NotWritable(format!(
                        "'{candidate}' is not a folder"
                    )));
                }
                return Ok(candidate.clone());
            }
            SSH_FXP_STATUS => {
                let (code, msg) = parse_status(&payload)?;
                match code {
                    SSH_FX_NO_SUCH_FILE => {
                        check_lstat_for_missing_target(
                            stdin, stdout, candidate, has_parent, next_id,
                        )?;
                    }
                    SSH_FX_PERMISSION_DENIED => {
                        return Err(SessionError::NotWritable(non_empty_or(&msg, candidate)));
                    }
                    // `SSH_FX_FAILURE` is also returned for `ENOTDIR` or `ELOOP`; check `LSTAT`
                    // so a symlink loop stops here while deeper segments continue to the ancestor.
                    SSH_FX_FAILURE if has_parent => {
                        check_lstat_for_missing_target(
                            stdin, stdout, candidate, has_parent, next_id,
                        )?;
                    }
                    SSH_FX_FAILURE => {
                        return Err(SessionError::NotWritable(non_empty_or(&msg, candidate)));
                    }
                    _ => return Err(SessionError::CommandFailed(non_empty_or(&msg, candidate))),
                }
            }
            other => {
                return Err(SessionError::Transport(format!(
                    "unexpected SFTP STAT reply type {other}"
                )));
            }
        }
    }
    Err(SessionError::NotWritable(path.to_string()))
}

fn send_stat(
    stdin: &mut impl Write,
    stdout: &mut impl Read,
    op: u8,
    candidate: &str,
    next_id: &mut u32,
) -> Result<(u8, Vec<u8>), SessionError> {
    let id = alloc_id(next_id);
    let mut req = Vec::with_capacity(8 + candidate.len());
    req.extend_from_slice(&id.to_be_bytes());
    push_sftp_string(&mut req, candidate.as_bytes());
    send_packet(stdin, op, &req)?;
    read_reply_for(stdout, id)
}

/// Inspects a path where `STAT` failed: an existing symlink (`LSTAT` returning `SSH_FXP_ATTRS`)
/// that is dangling, loops, or points into an unreadable folder cannot be written through.
fn check_lstat_for_missing_target(
    stdin: &mut impl Write,
    stdout: &mut impl Read,
    candidate: &str,
    has_parent: bool,
    next_id: &mut u32,
) -> Result<(), SessionError> {
    let (ptype, payload) = send_stat(stdin, stdout, SSH_FXP_LSTAT, candidate, next_id)?;
    match ptype {
        SSH_FXP_ATTRS => Err(SessionError::NotWritable(format!(
            "'{candidate}' is not a writable folder"
        ))),
        SSH_FXP_STATUS => {
            let (code, msg) = parse_status(&payload)?;
            match code {
                SSH_FX_NO_SUCH_FILE => Ok(()),
                SSH_FX_FAILURE if has_parent => Ok(()),
                SSH_FX_PERMISSION_DENIED | SSH_FX_FAILURE => {
                    Err(SessionError::NotWritable(non_empty_or(&msg, candidate)))
                }
                _ => Err(SessionError::CommandFailed(non_empty_or(&msg, candidate))),
            }
        }
        other => Err(SessionError::Transport(format!(
            "unexpected SFTP LSTAT reply type {other}"
        ))),
    }
}

fn probe_create_and_remove(
    stdin: &mut impl Write,
    stdout: &mut impl Read,
    probe_path: &str,
    next_id: &mut u32,
) -> Result<(), SessionError> {
    let id = alloc_id(next_id);
    let pflags = SSH_FXF_WRITE | SSH_FXF_CREAT | SSH_FXF_EXCL;
    let mut req = Vec::with_capacity(16 + probe_path.len());
    req.extend_from_slice(&id.to_be_bytes());
    push_sftp_string(&mut req, probe_path.as_bytes());
    req.extend_from_slice(&pflags.to_be_bytes());
    req.extend_from_slice(&0u32.to_be_bytes()); // empty ATTRS flags
    send_packet(stdin, SSH_FXP_OPEN, &req)?;

    let (ptype, payload) = read_reply_for(stdout, id)?;
    match ptype {
        SSH_FXP_HANDLE => {
            let (handle, _) = take_sftp_bytes(&payload)?;
            let close_res = send_close(stdin, stdout, handle, next_id);
            let remove_res = send_remove(stdin, stdout, probe_path, next_id);
            close_res?;
            remove_res
        }
        SSH_FXP_STATUS => {
            let (code, msg) = parse_status(&payload)?;
            match code {
                SSH_FX_PERMISSION_DENIED | SSH_FX_FAILURE => {
                    Err(SessionError::NotWritable(non_empty_or(&msg, probe_path)))
                }
                _ => Err(SessionError::CommandFailed(non_empty_or(&msg, probe_path))),
            }
        }
        other => Err(SessionError::Transport(format!(
            "unexpected SFTP OPEN reply type {other}"
        ))),
    }
}

fn send_close(
    stdin: &mut impl Write,
    stdout: &mut impl Read,
    handle: &[u8],
    next_id: &mut u32,
) -> Result<(), SessionError> {
    let id = alloc_id(next_id);
    let mut req = Vec::with_capacity(8 + handle.len());
    req.extend_from_slice(&id.to_be_bytes());
    push_sftp_string(&mut req, handle);
    send_packet(stdin, SSH_FXP_CLOSE, &req)?;
    let (ptype, payload) = read_reply_for(stdout, id)?;
    if ptype == SSH_FXP_STATUS {
        let (code, msg) = parse_status(&payload)?;
        if code != SSH_FX_OK {
            return Err(SessionError::CommandFailed(msg));
        }
    }
    Ok(())
}

fn send_remove(
    stdin: &mut impl Write,
    stdout: &mut impl Read,
    probe_path: &str,
    next_id: &mut u32,
) -> Result<(), SessionError> {
    let id = alloc_id(next_id);
    let mut req = Vec::with_capacity(8 + probe_path.len());
    req.extend_from_slice(&id.to_be_bytes());
    push_sftp_string(&mut req, probe_path.as_bytes());
    send_packet(stdin, SSH_FXP_REMOVE, &req)?;
    let (ptype, payload) = read_reply_for(stdout, id)?;
    if ptype == SSH_FXP_STATUS {
        let (code, msg) = parse_status(&payload)?;
        if code != SSH_FX_OK {
            return Err(SessionError::CommandFailed(non_empty_or(&msg, probe_path)));
        }
    }
    Ok(())
}

fn attrs_allow_directory(payload: &[u8]) -> Result<bool, SessionError> {
    let flags = take_u32(payload)?.0;
    let mut rest = &payload[4..];
    if flags & SSH_FILEXFER_ATTR_SIZE != 0 {
        if rest.len() < 8 {
            return Err(SessionError::Transport("truncated SFTP ATTRS size".into()));
        }
        rest = &rest[8..];
    }
    if flags & SSH_FILEXFER_ATTR_UIDGID != 0 {
        if rest.len() < 8 {
            return Err(SessionError::Transport(
                "truncated SFTP ATTRS uid/gid".into(),
            ));
        }
        rest = &rest[8..];
    }
    if flags & SSH_FILEXFER_ATTR_PERMISSIONS != 0 {
        let (perms, _) = take_u32(rest)?;
        let file_type = perms & 0o170_000;
        return Ok(file_type == 0 || file_type == 0o040_000);
    }
    Ok(true)
}

fn alloc_id(next_id: &mut u32) -> u32 {
    let id = *next_id;
    *next_id = next_id.wrapping_add(1);
    id
}

fn non_empty_or(msg: &str, fallback: &str) -> String {
    if msg.trim().is_empty() {
        fallback.to_string()
    } else {
        msg.to_string()
    }
}

fn push_sftp_string(buf: &mut Vec<u8>, bytes: &[u8]) {
    let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(bytes);
}

fn send_packet(stdin: &mut impl Write, ptype: u8, payload: &[u8]) -> Result<(), SessionError> {
    let len = u32::try_from(1 + payload.len())
        .map_err(|_| SessionError::Transport("SFTP packet too large".into()))?;
    stdin
        .write_all(&len.to_be_bytes())
        .and_then(|()| stdin.write_all(&[ptype]))
        .and_then(|()| stdin.write_all(payload))
        .and_then(|()| stdin.flush())
        .map_err(|e| SessionError::Transport(e.to_string()))
}

fn read_packet(stdout: &mut impl Read) -> Result<(u8, Vec<u8>), SessionError> {
    let mut len_buf = [0u8; 4];
    stdout
        .read_exact(&mut len_buf)
        .map_err(|e| SessionError::Transport(e.to_string()))?;
    let len = usize::try_from(u32::from_be_bytes(len_buf)).unwrap_or(usize::MAX);
    if len == 0 || len > MAX_PACKET_LEN {
        return Err(SessionError::Transport(format!(
            "invalid SFTP packet length {len}"
        )));
    }
    let mut body = vec![0u8; len];
    stdout
        .read_exact(&mut body)
        .map_err(|e| SessionError::Transport(e.to_string()))?;
    let ptype = body[0];
    Ok((ptype, body.split_off(1)))
}

fn read_reply_for(stdout: &mut impl Read, expected_id: u32) -> Result<(u8, Vec<u8>), SessionError> {
    let (ptype, payload) = read_packet(stdout)?;
    let (id, rest) = take_u32(&payload)?;
    if id != expected_id {
        return Err(SessionError::Transport(format!(
            "SFTP reply id {id} did not match request {expected_id}"
        )));
    }
    Ok((ptype, rest.to_vec()))
}

fn parse_status(payload: &[u8]) -> Result<(u32, String), SessionError> {
    let (code, rest) = take_u32(payload)?;
    let msg = match take_sftp_bytes(rest) {
        Ok((bytes, _)) => String::from_utf8_lossy(bytes).into_owned(),
        Err(_) => String::new(),
    };
    Ok((code, msg))
}

fn take_u32(bytes: &[u8]) -> Result<(u32, &[u8]), SessionError> {
    if bytes.len() < 4 {
        return Err(SessionError::Transport("truncated SFTP integer".into()));
    }
    let (head, tail) = bytes.split_at(4);
    let arr: [u8; 4] = head
        .try_into()
        .map_err(|_| SessionError::Transport("u32".into()))?;
    Ok((u32::from_be_bytes(arr), tail))
}

fn take_sftp_bytes(bytes: &[u8]) -> Result<(&[u8], &[u8]), SessionError> {
    let (len, rest) = take_u32(bytes)?;
    let len = usize::try_from(len).unwrap_or(usize::MAX);
    if rest.len() < len {
        return Err(SessionError::Transport("truncated SFTP string".into()));
    }
    Ok(rest.split_at(len))
}

fn read_stderr(stderr: Option<std::process::ChildStderr>) -> String {
    let Some(stream) = stderr else {
        return String::new();
    };
    let mut buf = Vec::new();
    let _ = stream.take(STDERR_LIMIT).read_to_end(&mut buf);
    String::from_utf8_lossy(&buf)
        .lines()
        .map(|line| format!("subprocess ssh: {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn io_err(msg: &str) -> std::io::Error {
    std::io::Error::other(msg)
}

type SharedChild = Arc<Mutex<Child>>;

fn wait_shared(child: &SharedChild) -> std::io::Result<std::process::ExitStatus> {
    loop {
        if let Some(status) = child.lock_unpoisoned().try_wait()? {
            return Ok(status);
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn signal_if_running(child: &SharedChild, signal: fn(u32)) {
    let pid = {
        let mut guard = child.lock_unpoisoned();
        guard
            .try_wait()
            .ok()
            .flatten()
            .is_none()
            .then(|| guard.id())
    };
    if let Some(pid) = pid {
        signal(pid);
    }
}

struct ProbeWatchdog {
    done: mpsc::Sender<()>,
    fired: Arc<AtomicBool>,
    thread: thread::JoinHandle<()>,
}

impl ProbeWatchdog {
    fn start(child: SharedChild, limit: Duration) -> Self {
        let (done, done_rx) = mpsc::channel::<()>();
        let fired = Arc::new(AtomicBool::new(false));
        let fired_flag = Arc::clone(&fired);
        let thread = thread::spawn(move || {
            if done_rx.recv_timeout(limit) == Err(mpsc::RecvTimeoutError::Timeout) {
                fired_flag.store(true, Ordering::SeqCst);
                signal_if_running(&child, crate::restic::send_sigterm_to_group);
                if done_rx.recv_timeout(KILL_GRACE) == Err(mpsc::RecvTimeoutError::Timeout) {
                    signal_if_running(&child, crate::restic::send_sigkill_to_group);
                }
            }
        });
        Self {
            done,
            fired,
            thread,
        }
    }

    fn stop(self) -> bool {
        let _ = self.done.send(());
        let _ = self.thread.join();
        self.fired.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sftp_ancestor_chain_covers_absolute_and_relative_paths() {
        assert_eq!(
            sftp_ancestor_chain("/volume1/NetBackup/test-ssh-backup"),
            vec![
                "/volume1/NetBackup/test-ssh-backup",
                "/volume1/NetBackup",
                "/volume1",
                "/",
            ]
        );
        assert_eq!(sftp_ancestor_chain("/"), vec!["/"]);
        assert_eq!(
            sftp_ancestor_chain("  //srv//./repo/  "),
            vec!["/srv/repo", "/srv", "/"]
        );
        assert_eq!(
            sftp_ancestor_chain("backup/sub/repo"),
            vec!["backup/sub/repo", "backup/sub", "backup", "."]
        );
        assert_eq!(sftp_ancestor_chain("repo"), vec!["repo", "."]);
        assert_eq!(sftp_ancestor_chain("."), vec!["."]);
    }
}
