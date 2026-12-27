// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[test]
fn ac_m8_552_2_map_mount_error_maps_certificate_and_missing_repo_to_unreachable() {
    let cert_err = map_mount_error(MountError::ResticFailed {
        kind: ResticFailureKind::CertificateUntrusted,
        detail: "x509 unknown authority".to_string(),
    });
    assert!(matches!(
        cert_err,
        KesticServiceErr::DestinationUnreachable(_)
    ));

    let missing_err = map_mount_error(MountError::ResticFailed {
        kind: ResticFailureKind::RepositoryMissing,
        detail: "repository does not exist".to_string(),
    });
    assert!(matches!(
        missing_err,
        KesticServiceErr::DestinationUnreachable(_)
    ));
}
