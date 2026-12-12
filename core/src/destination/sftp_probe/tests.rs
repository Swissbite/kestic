// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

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
