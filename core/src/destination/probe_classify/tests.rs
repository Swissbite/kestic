// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests for probe error classification and retry-line filtering.

use super::*;
use crate::restic::ResticFailureKind;

#[test]
fn retry_duration_is_not_read_as_http_status() {
    let missing = "Stat(<config/>) returned error, retrying after 1.403627s: Stat: The specified bucket does not exist";
    let refused = "Stat(<config/>) returned error, retrying after 401.5ms: dial tcp 127.0.0.1:9: connect: connection refused";
    let signature = "Stat(<config/>) returned error, retrying after 1.2s: Stat: The request signature we calculated does not match the signature you provided.";
    assert!(conclusive_retry_error(missing).is_some());
    assert_eq!(
        classify_probe(
            crate::restic::Transport::Other,
            1,
            Some("Stat: The specified bucket does not exist"),
            ""
        )
        .kind,
        ResticFailureKind::RepositoryMissing
    );
    // A bucket called `nosuchbucket` in the repository address is no missing bucket.
    assert_eq!(
        classify_probe(
            crate::restic::Transport::Other,
            10,
            Some("Fatal: repository does not exist: unable to open config file: Stat: The specified key does not exist.\nIs there a repository at the following location?\ns3:http://127.0.0.1:9000/nosuchbucket"),
            ""
        )
        .kind,
        ResticFailureKind::RepositoryMissing
    );
    assert!(!is_missing_bucket(
        "Is there a repository at the following location?\ns3:http://127.0.0.1:9000/nosuchbucket"
    ));
    assert!(is_missing_bucket(
        "Stat: The specified bucket does not exist"
    ));
    // A run keeps its own reading: a missing bucket is no permanent «repository missing».
    let run = crate::restic::classify_exit(
        1,
        Some("Fatal: unable to open config file: Stat: The specified bucket does not exist"),
        Vec::new(),
        "",
    );
    assert_ne!(run.kind, ResticFailureKind::RepositoryMissing);
    assert!(!run.kind.is_permanent());
    assert!(conclusive_retry_error(refused).is_some());
    assert!(conclusive_retry_error(signature).is_some());
    // The probe reports the error without the duration.
    let reported = |line: &str| {
        classify_probe(
            crate::restic::Transport::Other,
            1,
            conclusive_retry_error(line),
            "",
        )
        .kind
    };
    assert_eq!(reported(refused), ResticFailureKind::DestinationUnreachable);
    assert_eq!(
        reported(
            "Stat(<config/>) returned error, retrying after 403.2ms: Stat: The specified bucket does not exist"
        ),
        ResticFailureKind::RepositoryMissing
    );
    assert_eq!(reported(signature), ResticFailureKind::BackendAuthFailed);
    assert!(
        conclusive_retry_error(
            "Load(<lock/1>) returned error, retrying after 1.4s: unexpected HTTP 500"
        )
        .is_none()
    );
    assert!(conclusive_retry_error("Stat: The specified bucket does not exist").is_none());
    // M5-S01: a server's banner, passed on as a line of ssh, stops no probe.
    assert!(
        conclusive_retry_error("subprocess ssh: Maintenance, retrying after 1s: 401 Unauthorized")
            .is_none()
    );
    let refused_on_port = "Stat(<config/>) returned error, retrying after 508.8ms: Stat: Get \"http://127.0.0.1:40312/bucket/?location=\": dial tcp 127.0.0.1:40312: connect: connection refused";
    assert_eq!(
        crate::restic::classify_exit(1, Some(refused_on_port), Vec::new(), "").kind,
        ResticFailureKind::DestinationUnreachable
    );
    assert!(
        conclusive_retry_error(
            "Stat(<config/>) returned error, retrying after 1.403s: Stat: Please reduce your request rate."
        )
        .is_none()
    );
}
