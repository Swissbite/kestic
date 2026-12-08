// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::is_write_refusal_error;

/// AC-M6-06-10: write-refusal classification recognizes local/SFTP permission denied, read-only
/// filesystem, REST 403/405, S3 AccessDenied, and append-only/immutable errors, while rejecting
/// transient, SSH login, and generic failures.
#[test]
fn ac_m6_06_10_write_refusal_classification() {
    for refused in [
        "Save(<lock/abcd>) failed: open /repo/locks/abcd: permission denied",
        "Fatal: open /repo/keys/1234: read-only file system",
        "Save(<key/1234>) failed: sftp: permission denied (SSH_FX_PERMISSION_DENIED)",
        "subprocess ssh: Welcome banner\nSave(<key/1234>) failed: sftp: permission denied (SSH_FX_PERMISSION_DENIED)",
        "Save(<lock/abcd>) failed: open /tmp/my\"repo/locks/abcd: permission denied\nunable to create lock in backend: open /tmp/my\"repo/locks/abcd: permission denied",
        "Save(<lock/abcd>) returned error: unexpected HTTP response (403): 403 Forbidden",
        "Save(<key/abcd>) failed: unexpected HTTP response (405): 405 Method Not Allowed",
        "Save(<lock/abcd>) returned error, retrying after 12.06s: unexpected HTTP response (405): 405 Method Not Allowed",
        "Save(<key/abcd>) failed: s3: AccessDenied: Access Denied",
        "Save(<key/abcd>) failed: repository is in append-only mode",
        "Save(<key/abcd>) failed: object lock immutable bucket",
    ] {
        assert!(
            is_write_refusal_error(refused),
            "expected write refusal for: {refused}"
        );
    }

    for not_refused in [
        "injected add error",
        "Fatal: wrong password or no key found",
        "Fatal: unable to create lock in backend: repository is already locked by PID 123",
        "subprocess ssh: Permission denied (publickey,password).",
        "Fatal: unable to open repo sftp:u@h:/readonly/repo: unable to start the sftp session, error: ssh: handshake failed: permission denied",
        "Fatal: open /mnt/readonly/repo/keys/1234: no space left on device",
        "Fatal: open /tmp/my \"readonly\" dir/repo/keys/1234: no space left on device",
        "write /tmp/read-only-backup/data: no space left on device",
        "write /media/user/Read Only Disk/data: no space left on device",
        "open /media/user/read-only disk/locks/x: no space left on device",
        "dial tcp: lookup readonly-nas: no such host",
        "rename /tmp/readonly-dest/a /tmp/readonly-dest/b: no space left on device",
        "Save(<key/1234>) failed: Put \"https://readonly.example.test/keys/1234\": dial tcp 127.0.0.1:9000: connect: connection refused",
        "Save(<key/1234>) failed: Put \"https://host/my readonly bucket/keys/1234\": dial tcp 127.0.0.1:9000: i/o timeout",
        "Fatal: unable to access /media/user/my read-only disk/keys/1234: no space left on device",
        "Fatal: dial tcp 127.0.0.1:9000: connect: connection refused",
        "",
    ] {
        assert!(
            !is_write_refusal_error(not_refused),
            "must NOT classify as write refusal: {not_refused}"
        );
    }
}
