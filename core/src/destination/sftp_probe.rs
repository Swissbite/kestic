// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! SFTP writability probe over `ssh -s -- <host> sftp` for new SFTP repositories.

use crate::destination::DestinationError;
use crate::destination::known_hosts::{
    ChangedHostKey, HostKeyCheck, HostKeyError, SCAN_TIMEOUT, check_host_key,
};
use crate::destination::sftp::{KnownHostsPaths, SshFailure, sftp_ssh_args, ssh_failure};
use crate::process::child_guard::ChildGuard;
use crate::process::watchdog::{Watchdog, wait_shared};
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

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
pub(super) fn sftp_ancestor_chain(path: &str) -> Vec<String> {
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
pub(super) fn probe_sftp_writable(
    host: &str,
    port: u16,
    user: &str,
    path: &str,
    timeout: Duration,
    ssh_config: Option<&Path>,
) -> Result<(), DestinationError> {
    let paths = KnownHostsPaths::from_env()
        .map_err(HostKeyError::from)?
        .with_ssh_config(ssh_config);
    let mut cmd = build_sftp_command(host, port, user, &paths);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);

    let deadline = Instant::now() + timeout;
    let mut guard = ChildGuard::spawn(&mut cmd)?;
    let (mut stdin, mut stdout, stderr, pgid) = {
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
            started.id(),
        )
    };
    let child = guard.shared();
    let watchdog = Watchdog::start(Arc::clone(&child), timeout, KILL_GRACE);
    let stderr_rx = spawn_stderr_reader(stderr);

    let session_res = run_sftp_probe(&mut stdin, &mut stdout, path);
    drop(stdin);
    drop(stdout);

    let wait_res = wait_shared(&child);
    guard.mark_waited();
    let timed_out = watchdog.stop();

    if timed_out {
        crate::restic::send_sigkill_to_process_group(pgid);
        return Err(probe_timed_out(timeout));
    }
    let _ = wait_res?;
    let stderr_text =
        match stderr_rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(text) => text,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Reaped child's PID might be reused, but its process group stays reserved while a
                // grandchild holds stderr open.
                crate::restic::send_sigkill_to_process_group(pgid);
                return Err(probe_timed_out(timeout));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => String::new(),
        };
    map_session_result_with(
        session_res,
        &stderr_text,
        || check_host_key(host, port, user, &paths, SCAN_TIMEOUT),
        &paths.kestic,
    )
}

fn probe_timed_out(timeout: Duration) -> DestinationError {
    DestinationError::NotResponding(format!(
        "SFTP writability check did not finish within {} s",
        timeout.as_secs()
    ))
}

fn build_sftp_command(host: &str, port: u16, user: &str, paths: &KnownHostsPaths) -> Command {
    let mut cmd = Command::new("ssh");
    cmd.args(sftp_ssh_args(host, port, user, paths));
    cmd
}

#[derive(Debug)]
enum SessionError {
    NotWritable(String),
    CommandFailed(String),
    Transport(String),
}

fn map_session_result_with(
    res: Result<(), SessionError>,
    stderr_text: &str,
    recheck_host_key: impl FnOnce() -> Result<HostKeyCheck, HostKeyError>,
    fallback_known_hosts: &Path,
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
            Some(
                ref failure @ (SshFailure::HostKeyVerificationFailed(ref line)
                | SshFailure::HostKeyChanged(ref line)),
            ) => match recheck_host_key() {
                Ok(HostKeyCheck::Unknown(key)) => {
                    Err(DestinationError::HostKeyUnknown(Box::new(key)))
                }
                Ok(HostKeyCheck::Changed(file)) => Err(DestinationError::HostKeyChanged(file)),
                Err(err) => Err(DestinationError::HostKeyCheck(err)),
                Ok(HostKeyCheck::Known | HostKeyCheck::NoKey(_)) => {
                    if matches!(failure, SshFailure::HostKeyChanged(_)) {
                        Err(DestinationError::HostKeyChanged(ChangedHostKey::in_file(
                            fallback_known_hosts,
                        )))
                    } else {
                        Err(DestinationError::HostKeyCheck(HostKeyError::Tool {
                            program: "ssh".to_string(),
                            detail: line.clone(),
                        }))
                    }
                }
            },
            _ => Err(DestinationError::Unreachable(non_empty_or(
                stderr_text,
                &detail,
            ))),
        },
    }
}

#[cfg(test)]
fn map_session_result(
    res: Result<(), SessionError>,
    stderr_text: &str,
) -> Result<(), DestinationError> {
    map_session_result_with(
        res,
        stderr_text,
        || Ok(HostKeyCheck::NoKey(String::new())),
        Path::new("known_hosts"),
    )
}

fn run_sftp_probe(
    stdin: &mut impl Write,
    stdout: &mut impl Read,
    path: &str,
) -> Result<(), SessionError> {
    send_packet(stdin, SSH_FXP_INIT, &SFTP_VERSION.to_be_bytes())?;
    let (ptype, payload) = read_packet(stdout)?;
    if ptype != SSH_FXP_VERSION {
        return Err(SessionError::Transport(format!(
            "unexpected SFTP handshake reply type {ptype}"
        )));
    }
    take_u32(&payload)?;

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
    if ptype != SSH_FXP_STATUS {
        return Err(SessionError::Transport(format!(
            "unexpected SFTP CLOSE reply type {ptype}"
        )));
    }
    let (code, msg) = parse_status(&payload)?;
    if code != SSH_FX_OK {
        return Err(SessionError::CommandFailed(non_empty_or(
            &msg,
            "close failed",
        )));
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
    if ptype != SSH_FXP_STATUS {
        return Err(SessionError::Transport(format!(
            "unexpected SFTP REMOVE reply type {ptype}"
        )));
    }
    let (code, msg) = parse_status(&payload)?;
    if code != SSH_FX_OK {
        return Err(SessionError::CommandFailed(non_empty_or(&msg, probe_path)));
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

fn sanitize_sftp_message(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c.is_control() {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

fn parse_status(payload: &[u8]) -> Result<(u32, String), SessionError> {
    let (code, rest) = take_u32(payload)?;
    let msg = match take_sftp_bytes(rest) {
        Ok((bytes, _)) => sanitize_sftp_message(&String::from_utf8_lossy(bytes)),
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

fn spawn_stderr_reader(stderr: Option<std::process::ChildStderr>) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let text = stderr.map_or_else(String::new, read_stderr_from);
        let _ = tx.send(text);
    });
    rx
}

fn read_stderr_from(mut stream: impl Read) -> String {
    let mut buf = Vec::new();
    let _ = stream.by_ref().take(STDERR_LIMIT).read_to_end(&mut buf);
    let _ = std::io::copy(&mut stream, &mut std::io::sink());
    String::from_utf8_lossy(&buf)
        .lines()
        .map(|line| format!("subprocess ssh: {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn io_err(msg: &str) -> std::io::Error {
    std::io::Error::other(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_sftp_reply(ptype: u8, id: u32, body: &[u8]) -> Vec<u8> {
        let mut payload = Vec::with_capacity(5 + body.len());
        payload.push(ptype);
        payload.extend_from_slice(&id.to_be_bytes());
        payload.extend_from_slice(body);
        let len = u32::try_from(payload.len()).expect("reply fits u32");
        let mut packet = Vec::with_capacity(4 + payload.len());
        packet.extend_from_slice(&len.to_be_bytes());
        packet.extend_from_slice(&payload);
        packet
    }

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

    #[test]
    fn send_close_rejects_unexpected_reply_type() {
        let mut stdin = Vec::new();
        let reply = encode_sftp_reply(SSH_FXP_HANDLE, 7, &[0, 0, 0, 1, b'h']);
        let mut stdout = std::io::Cursor::new(reply);
        let mut next_id = 7;

        let err = match send_close(&mut stdin, &mut stdout, b"h", &mut next_id) {
            Err(err) => err,
            Ok(()) => panic!("expected CLOSE with HANDLE reply to fail"),
        };
        assert!(matches!(
            err,
            SessionError::Transport(ref msg) if msg.contains("unexpected SFTP CLOSE reply type")
        ));
    }

    #[test]
    fn send_close_uses_fallback_for_empty_status_message() {
        let mut stdin = Vec::new();
        let mut body = Vec::new();
        body.extend_from_slice(&SSH_FX_FAILURE.to_be_bytes());
        push_sftp_string(&mut body, b"   ");
        let reply = encode_sftp_reply(SSH_FXP_STATUS, 9, &body);
        let mut stdout = std::io::Cursor::new(reply);
        let mut next_id = 9;

        let err = match send_close(&mut stdin, &mut stdout, b"h", &mut next_id) {
            Err(err) => err,
            Ok(()) => panic!("expected failed CLOSE status to fail"),
        };
        assert!(matches!(
            err,
            SessionError::CommandFailed(ref msg) if msg == "close failed"
        ));
    }

    #[test]
    fn send_remove_rejects_unexpected_reply_type() {
        let mut stdin = Vec::new();
        let reply = encode_sftp_reply(SSH_FXP_ATTRS, 11, &[0, 0, 0, 0]);
        let mut stdout = std::io::Cursor::new(reply);
        let mut next_id = 11;

        let err = match send_remove(&mut stdin, &mut stdout, "/repo/.probe", &mut next_id) {
            Err(err) => err,
            Ok(()) => panic!("expected REMOVE with ATTRS reply to fail"),
        };
        assert!(matches!(
            err,
            SessionError::Transport(ref msg) if msg.contains("unexpected SFTP REMOVE reply type")
        ));
    }

    #[test]
    fn read_stderr_from_caps_output_and_drains_remainder() {
        let excess_len = usize::try_from(STDERR_LIMIT).expect("limit") + 1024;
        let payload = vec![b'x'; excess_len];
        let mut cursor = std::io::Cursor::new(payload);
        let text = read_stderr_from(&mut cursor);

        assert_eq!(cursor.position(), u64::try_from(excess_len).expect("len"));
        let expected_len = "subprocess ssh: ".len() + usize::try_from(STDERR_LIMIT).expect("limit");
        assert_eq!(text.len(), expected_len);
    }

    #[test]
    fn map_session_result_prefers_stderr_over_transport_eof() {
        let err = map_session_result(
            Err(SessionError::Transport(
                "failed to fill whole buffer".into(),
            )),
            "subprocess ssh: Connection refused",
        )
        .expect_err("transport error");
        assert!(matches!(
            err,
            DestinationError::Unreachable(ref msg)
                if msg == "subprocess ssh: Connection refused"
        ));

        let fallback = map_session_result(
            Err(SessionError::Transport(
                "failed to fill whole buffer".into(),
            )),
            "   ",
        )
        .expect_err("transport error");
        assert!(matches!(
            fallback,
            DestinationError::Unreachable(ref msg) if msg == "failed to fill whole buffer"
        ));
    }

    #[test]
    fn run_sftp_probe_rejects_truncated_version_payload() {
        let mut stdin = Vec::new();
        // Packet length 3: type SSH_FXP_VERSION (2) + 2-byte truncated version payload.
        let mut stdout = std::io::Cursor::new(vec![0, 0, 0, 3, SSH_FXP_VERSION, 0, 3]);
        let err = run_sftp_probe(&mut stdin, &mut stdout, "/repo")
            .expect_err("truncated version payload must fail");
        assert!(matches!(
            err,
            SessionError::Transport(ref msg) if msg.contains("truncated SFTP integer")
        ));
    }

    #[test]
    fn parse_status_escapes_control_characters() {
        let mut body = Vec::new();
        body.extend_from_slice(&SSH_FX_PERMISSION_DENIED.to_be_bytes());
        push_sftp_string(&mut body, b"denied\x1b[31m\nfake line");
        let (code, msg) = parse_status(&body).expect("status");
        assert_eq!(code, SSH_FX_PERMISSION_DENIED);
        assert_eq!(msg, "denied\\u{1b}[31m\\nfake line");
    }

    #[test]
    fn map_session_result_handles_host_key_unknown_and_changed() {
        use crate::destination::known_hosts::ScannedHostKey;

        let scanned = ScannedHostKey {
            name: "h.example".to_string(),
            host: "h.example".to_string(),
            port: 22,
            key_type: "ssh-ed25519".to_string(),
            key: "AAAAC3NzaC1lZDI1NTE5AAAAI".to_string(),
            fingerprint_sha256: "SHA256:abc".to_string(),
        };
        let unknown_err = map_session_result_with(
            Err(SessionError::Transport("eof".into())),
            "subprocess ssh: Host key verification failed.",
            || Ok(HostKeyCheck::Unknown(scanned.clone())),
            Path::new("/tmp/known_hosts"),
        )
        .expect_err("host key unknown");
        assert!(matches!(
            unknown_err,
            DestinationError::HostKeyUnknown(ref k) if k.name == "h.example"
        ));

        let changed_err = map_session_result_with(
            Err(SessionError::Transport("eof".into())),
            "subprocess ssh: Host key for h.example has changed and you have requested strict checking.\n\
             subprocess ssh: Host key verification failed.",
            || Ok(HostKeyCheck::NoKey(String::new())),
            Path::new("/tmp/known_hosts"),
        )
        .expect_err("host key changed");
        assert!(matches!(
            changed_err,
            DestinationError::HostKeyChanged(ref c) if c.file == Path::new("/tmp/known_hosts")
        ));
    }
}
