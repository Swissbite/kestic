// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn entry(id: &str, current: bool) -> String {
    format!(
        r#"{{"current":{current},"id":"{id}","userName":"u","hostName":"h","created":"2026-11-27 20:50:14"}}"#
    )
}

fn list(entries: &[String]) -> String {
    format!("[{}]", entries.join(","))
}

#[test]
fn parses_a_well_formed_list() {
    let parsed = KeyList::parse(&list(&[entry(A, true), entry(B, false)])).expect("list");
    assert_eq!(parsed.current().id.as_str(), A);
    assert_eq!(
        parsed.get(B).map(KeyEntry::user_host).as_deref(),
        Some("u@h")
    );
}

/// AC-M6-02-13: the parser fails closed on every malformed list.
#[test]
fn ac_m6_02_13_list_parser_fails_closed() {
    let cases = [
        ("no current", list(&[entry(A, false), entry(B, false)])),
        ("two current", list(&[entry(A, true), entry(B, true)])),
        (
            "missing field",
            format!(r#"[{{"current":true,"id":"{A}","userName":"u","created":"x"}}]"#),
        ),
        (
            "restic error object",
            r#"{"message_type":"exit_error","code":12,"message":"wrong password"}"#.to_owned(),
        ),
        (
            "trailing text",
            format!("{} extra", list(&[entry(A, true)])),
        ),
        ("63 characters", list(&[entry(&A[1..], true)])),
        ("65 characters", list(&[entry(&format!("{A}a"), true)])),
        ("upper case", list(&[entry(&A.to_uppercase(), true)])),
        ("duplicate", list(&[entry(A, true), entry(A, false)])),
    ];
    for (what, text) in cases {
        assert!(KeyList::parse(&text).is_err(), "{what} must be refused");
    }
}

/// AC-M6-02-13 (b): `created` is plausible only for a whole number of 15-minute steps within
/// ±14 hours; any other form fails closed.
#[test]
fn ac_m6_02_13_created_plausibility() {
    let base = "2026-11-27 12:00:00";
    for ok in [
        base,
        "2026-11-27 17:30:00",
        "2026-11-27 17:45:00",
        "2026-11-27 02:30:00",
        "2026-11-28 02:00:00",
    ] {
        assert!(created_plausible(base, ok), "{ok} plausible");
    }
    for refused in [
        "2026-11-27 12:07:00",
        "2026-11-28 02:15:00",
        "2026-11-26 21:45:00",
        "2026-11-29 12:00:00",
        "not a date",
        "2026-11-27 12:00:00.5",
        "2026-11-27T12:00:00Z",
    ] {
        assert!(!created_plausible(base, refused), "{refused} refused");
    }
}
