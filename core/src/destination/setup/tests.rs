// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::path::Path;

#[test]
fn destination_error_failure_kind_maps_all_known_variants() {
    let scanned = ScannedHostKey {
        name: "host".into(),
        host: "host".into(),
        port: 22,
        key_type: "ssh-ed25519".into(),
        key: "AAAA".into(),
        fingerprint_sha256: "SHA256:abc".into(),
    };
    assert_eq!(
        DestinationError::Unreachable("down".into()).failure_kind(),
        Some(ResticFailureKind::DestinationUnreachable)
    );
    assert_eq!(
        DestinationError::NotResponding("timeout".into()).failure_kind(),
        Some(ResticFailureKind::DestinationUnreachable)
    );
    assert_eq!(
        DestinationError::AuthFailed("denied".into()).failure_kind(),
        Some(ResticFailureKind::BackendAuthFailed)
    );
    assert_eq!(
        DestinationError::SshKeyRejected("key".into()).failure_kind(),
        Some(ResticFailureKind::BackendAuthFailed)
    );
    assert_eq!(
        DestinationError::WrongPassword.failure_kind(),
        Some(ResticFailureKind::WrongPassword)
    );
    assert_eq!(
        DestinationError::HostKeyUnknown(Box::new(scanned)).failure_kind(),
        Some(ResticFailureKind::HostKeyUnknown)
    );
    assert_eq!(
        DestinationError::HostKeyChanged(ChangedHostKey::in_file(Path::new("/tmp/known_hosts")))
            .failure_kind(),
        Some(ResticFailureKind::HostKeyChanged)
    );
    assert_eq!(
        DestinationError::UntrustedTls("cert".into()).failure_kind(),
        Some(ResticFailureKind::CertificateUntrusted)
    );
    assert_eq!(
        DestinationError::RepositoryMissing("no repo".into()).failure_kind(),
        Some(ResticFailureKind::RepositoryMissing)
    );
    assert_eq!(
        DestinationError::CommandFailed {
            exit_code: 1,
            message: "locked".into(),
            kind: ResticFailureKind::RepositoryLocked,
        }
        .failure_kind(),
        Some(ResticFailureKind::RepositoryLocked)
    );
    assert_eq!(
        DestinationError::NotWritable("ro".into()).failure_kind(),
        None
    );
}
