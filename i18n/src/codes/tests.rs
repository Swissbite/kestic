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
    macro_rules! check_code_enum {
        ($ty:ty) => {
            for v in <$ty>::ALL {
                assert_eq!(<$ty>::parse(v.as_str()), Some(v));
            }
            assert_eq!(<$ty>::parse("nope"), None);
        };
    }

    check_code_enum!(RecoveryAction);
    check_code_enum!(ErrorKind);
    check_code_enum!(InterruptionReason);
    check_code_enum!(PendingReasonCode);
    check_code_enum!(RunProgressPhase);
    check_code_enum!(SourceStatus);
    check_code_enum!(BlockedReason);
    check_code_enum!(SkipReason);
    check_code_enum!(ResticStatusCode);
    check_code_enum!(ResticPathProblem);
    check_code_enum!(ResticSourceCode);
    check_code_enum!(BlockingKind);
    check_code_enum!(ConnectionTestCode);
    check_code_enum!(DestinationUpdateOutcome);
    check_code_enum!(KeyRole);
    check_code_enum!(TestRecoveryKitStatus);
    check_code_enum!(ConnectionNoteCode);
    check_code_enum!(DestinationTypeCode);
    check_code_enum!(KeyFlowCode);
    check_code_enum!(ServiceErrorCode);
    check_code_enum!(ResticInstallCode);
    check_code_enum!(ResticInstallPhase);
    check_code_enum!(ResticInstallOutcome);
    check_code_enum!(OverallStatusKind);
    check_code_enum!(SnapshotQueryKind);
    check_code_enum!(SnapshotChange);
    check_code_enum!(RunKindCode);
    check_code_enum!(EjectOutcome);
    check_code_enum!(RestoreOverwrite);
    check_code_enum!(RestoreOutcome);
    check_code_enum!(RestoreTargetCode);
    check_code_enum!(RestoreNoteCode);
}

fn strip_line_comments(src: &str) -> String {
    src.lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

fn missing_code_enum_checks(codes_raw: &str, tests_raw: &str) -> Vec<String> {
    let codes_src = strip_line_comments(codes_raw);
    let tests_src = strip_line_comments(tests_raw);
    let mut declared = Vec::new();
    let mut pos = 0;
    while let Some(rel) = codes_src[pos..].find("code_enum!") {
        let after = pos + rel + "code_enum!".len();
        let Some(open_rel) = codes_src[after..].find('{') else {
            break;
        };
        let start = after + open_rel + 1;
        let Some(inner_rel) = codes_src[start..].find('{') else {
            break;
        };
        let name = codes_src[start..start + inner_rel]
            .split_whitespace()
            .next_back()
            .expect("code_enum name");
        declared.push(name);
        pos = start + inner_rel + 1;
    }
    declared
        .into_iter()
        .filter(|name| !tests_src.contains(&format!("check_code_enum!({name});")))
        .map(str::to_owned)
        .collect()
}

/// Every `code_enum!` declared in `i18n/src/codes.rs` is covered by `parse_finds_every_code`.
#[test]
fn parse_test_covers_every_declared_code_enum() {
    let codes_src = include_str!("../codes.rs");
    let tests_src = include_str!("tests.rs");
    assert!(
        strip_line_comments(codes_src).matches("code_enum!").count() >= 30,
        "expected >= 30 code_enum! declarations"
    );
    let missing = missing_code_enum_checks(codes_src, tests_src);
    assert!(
        missing.is_empty(),
        "code_enum! declarations missing from parse_finds_every_code: {missing:?}"
    );
    assert_eq!(
        missing_code_enum_checks(
            "code_enum! {\n /// Holds { x }\n ErrorKind { A => \"a\" }\n}",
            "// check_code_enum!(ErrorKind);\n"
        ),
        vec!["ErrorKind".to_string()],
        "commented-out check_code_enum! must be reported missing"
    );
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
