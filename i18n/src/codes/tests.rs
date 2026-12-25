// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use serde::Serialize;

fn json<T: Serialize>(value: T) -> String {
    serde_json::to_string(&value).expect("serialize code")
}

/// The typed codes keep the exact JSON strings of the former string fields.
#[test]
fn codes_serialize_as_the_former_snake_case_strings() {
    assert_eq!(json(ErrorKind::RepoMissing), "\"repo_missing\"");
    assert_eq!(
        json(ErrorKind::IncompleteSnapshot),
        "\"incomplete_snapshot\""
    );
    assert_eq!(json(PendingReasonCode::Queue), "\"queue\"");
    assert_eq!(json(PendingReasonCode::WrongNetwork), "\"wrong_network\"");
    assert_eq!(json(SourceStatus::DriveNotMounted), "\"drive_not_mounted\"");
    assert_eq!(json(SkipReason::PermanentError), "\"permanent_error\"");
    assert_eq!(
        json(ResticStatusCode::InvalidCustomPath),
        "\"invalid_custom_path\""
    );
    assert_eq!(
        json(BlockingKind::SecretStoreLocked),
        "\"secret_store_locked\""
    );
    assert_eq!(json(OverallStatusKind::NeverRun), "\"never_run\"");
    assert_eq!(json(InterruptionReason::Sleep), "\"sleep\"");
    assert_eq!(json(InterruptionReason::Stop), "\"stop\"");
}

/// `parse` finds every variant by its code string and rejects unknown codes.
#[test]
fn parse_finds_every_code() {
    for v in BlockedReason::ALL {
        assert_eq!(BlockedReason::parse(v.as_str()), Some(v));
        assert_eq!(BlockedReason::parse("nope"), None);
    }
    for v in SkipReason::ALL {
        assert_eq!(SkipReason::parse(v.as_str()), Some(v));
        assert_eq!(SkipReason::parse("nope"), None);
    }
    for v in ResticStatusCode::ALL {
        assert_eq!(ResticStatusCode::parse(v.as_str()), Some(v));
        assert_eq!(ResticStatusCode::parse("nope"), None);
    }
    for v in OverallStatusKind::ALL {
        assert_eq!(OverallStatusKind::parse(v.as_str()), Some(v));
        assert_eq!(OverallStatusKind::parse("nope"), None);
    }
    for v in ErrorKind::ALL {
        assert_eq!(ErrorKind::parse(v.as_str()), Some(v));
        assert_eq!(ErrorKind::parse("nope"), None);
    }
    for v in SourceStatus::ALL {
        assert_eq!(SourceStatus::parse(v.as_str()), Some(v));
        assert_eq!(SourceStatus::parse("nope"), None);
    }
    for v in BlockingKind::ALL {
        assert_eq!(BlockingKind::parse(v.as_str()), Some(v));
        assert_eq!(BlockingKind::parse("nope"), None);
    }
    for v in PendingReasonCode::ALL {
        assert_eq!(PendingReasonCode::parse(v.as_str()), Some(v));
        assert_eq!(PendingReasonCode::parse("nope"), None);
    }
    for v in RecoveryAction::ALL {
        assert_eq!(RecoveryAction::parse(v.as_str()), Some(v));
        assert_eq!(RecoveryAction::parse("nope"), None);
    }
    for v in ConnectionTestCode::ALL {
        assert_eq!(ConnectionTestCode::parse(v.as_str()), Some(v));
        assert_eq!(ConnectionTestCode::parse("nope"), None);
    }
    for v in ConnectionNoteCode::ALL {
        assert_eq!(ConnectionNoteCode::parse(v.as_str()), Some(v));
        assert_eq!(ConnectionNoteCode::parse("nope"), None);
    }
    for v in DestinationTypeCode::ALL {
        assert_eq!(DestinationTypeCode::parse(v.as_str()), Some(v));
        assert_eq!(DestinationTypeCode::parse("nope"), None);
    }
    for v in SnapshotQueryKind::ALL {
        assert_eq!(SnapshotQueryKind::parse(v.as_str()), Some(v));
        assert_eq!(SnapshotQueryKind::parse("nope"), None);
    }
    for v in SnapshotChange::ALL {
        assert_eq!(SnapshotChange::parse(v.as_str()), Some(v));
        assert_eq!(SnapshotChange::parse("nope"), None);
    }
    for v in RunProgressPhase::ALL {
        assert_eq!(RunProgressPhase::parse(v.as_str()), Some(v));
        assert_eq!(RunProgressPhase::parse("nope"), None);
    }
    for v in RunKindCode::ALL {
        assert_eq!(RunKindCode::parse(v.as_str()), Some(v));
    }
    for v in RestoreOverwrite::ALL {
        assert_eq!(RestoreOverwrite::parse(v.as_str()), Some(v));
    }
    for v in RestoreOutcome::ALL {
        assert_eq!(RestoreOutcome::parse(v.as_str()), Some(v));
    }
    for v in RestoreTargetCode::ALL {
        assert_eq!(RestoreTargetCode::parse(v.as_str()), Some(v));
    }
    for v in RestoreNoteCode::ALL {
        assert_eq!(RestoreNoteCode::parse(v.as_str()), Some(v));
    }
    for v in KeyRole::ALL {
        assert_eq!(KeyRole::parse(v.as_str()), Some(v));
        assert_eq!(KeyRole::parse("nope"), None);
    }
    for v in InterruptionReason::ALL {
        assert_eq!(InterruptionReason::parse(v.as_str()), Some(v));
        assert_eq!(InterruptionReason::parse("nope"), None);
    }
    for v in EjectOutcome::ALL {
        assert_eq!(EjectOutcome::parse(v.as_str()), Some(v));
        assert_eq!(EjectOutcome::parse("nope"), None);
    }
}

#[test]
fn error_kind_permanent_classification() {
    let permanent = [
        ErrorKind::WrongPassword,
        ErrorKind::RepoMissing,
        ErrorKind::AuthFailed,
        ErrorKind::HostKeyUnknown,
        ErrorKind::HostKeyChanged,
        ErrorKind::CertificateUntrusted,
    ];
    for kind in ErrorKind::ALL {
        assert_eq!(kind.is_permanent(), permanent.contains(&kind), "{kind:?}");
    }
}
