// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Spec, docs, D-Bus API, Qt requirement, and accessibility documentation sync tests:
//! - M6-S42 / M9-155 / M9-706 / M9-707 / M15-747: `docs/spec/dbus-api.md` fields & `code_enum!`s
//! - M6-S61 / M9-216 / M9-217: guiding principle, expert-mode rule, catalog spelling, showcase
//! - M6-S22: consistent Qt version requirement across spec and showcase site
//! - M6-S09: Kirigami theme colors in QML and `ACCESSIBILITY.md` links

use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::fs;

fn read(rel: &str) -> String {
    fs::read_to_string(workspace_root().join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

/// Extracts a QML block starting at the line matching `marker` and balanced by `{` / `}`.
fn qml_block(text: &str, marker: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.contains(marker))
        .unwrap_or_else(|| panic!("QML marker not found: {marker}"));

    let mut open_idx = start;
    while open_idx > 0 && !lines[open_idx].contains('{') {
        open_idx -= 1;
    }

    let mut depth: i32 = 0;
    let mut block = Vec::new();
    for line in &lines[open_idx..] {
        block.push(*line);
        for ch in line.chars() {
            if ch == '{' {
                depth += 1;
            } else if ch == '}' {
                depth -= 1;
            }
        }
        if depth <= 0 && !block.is_empty() {
            break;
        }
    }
    block.join("\n")
}

/// Strips `//` line comments and `/* ... */` block comments outside double-quoted strings.
fn strip_rust_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let next = bytes.get(i + 1).copied();
        if b == b'/' && next == Some(b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if b == b'/' && next == Some(b'*') {
            let mut depth = 1usize;
            i += 2;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    i += 2;
                } else {
                    if bytes[i] == b'\n' {
                        out.push(b'\n');
                    }
                    i += 1;
                }
            }
        } else if b == b'"' {
            out.push(b);
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                out.push(bytes[i]);
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    out.push(bytes[i + 1]);
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if i < bytes.len() {
                out.push(bytes[i]);
                i += 1;
            }
        } else {
            out.push(b);
            i += 1;
        }
    }
    String::from_utf8(out).expect("utf-8 preserved")
}

/// Parses every `code_enum! { Name { Variant => "wire_code", ... } }` declaration in `src`,
/// skipping comments and handling rustfmt-wrapped multi-line `Variant =>\n "code",` entries.
fn parse_code_enums(raw_src: &str) -> Vec<(String, Vec<(String, String)>)> {
    let src = strip_rust_comments(raw_src);
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(rel) = src[pos..].find("code_enum!") {
        let after = pos + rel + "code_enum!".len();
        let Some(open_rel) = src[after..].find('{') else {
            break;
        };
        let mut idx = after + open_rel + 1;
        let mut depth = 1usize;
        while idx < src.len() && depth > 0 {
            match src.as_bytes()[idx] {
                b'{' => depth += 1,
                b'}' => depth -= 1,
                _ => {}
            }
            idx += 1;
        }
        let body = &src[after + open_rel + 1..idx - 1];
        pos = idx;
        let Some(inner_open) = body.find('{') else {
            continue;
        };
        let Some(inner_close) = body.rfind('}') else {
            continue;
        };
        let enum_name = body[..inner_open]
            .split_whitespace()
            .next_back()
            .expect("code_enum name")
            .to_string();
        let mut variants = Vec::new();
        for entry in body[inner_open + 1..inner_close].split(',') {
            let Some((left, right)) = entry.split_once("=>") else {
                continue;
            };
            let variant = left
                .split_whitespace()
                .next_back()
                .unwrap_or("")
                .to_string();
            let code_raw = right.trim();
            if let Some(code) = code_raw.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
                && !variant.is_empty()
            {
                variants.push((variant, code.to_string()));
            }
        }
        out.push((enum_name, variants));
    }
    out
}

/// Checks every `code_enum!` from `i18n/src/codes.rs` against its own row(s)/section in
/// `dbus_spec`, returning a list of concrete mismatches.
fn missing_dbus_code_entries(
    dbus_spec: &str,
    enums: &[(String, Vec<(String, String)>)],
) -> Vec<String> {
    let error_section: String = dbus_spec
        .split("## Error Names")
        .nth(1)
        .map_or_default(|s| s.split("\n## ").next().unwrap_or(s).to_string());
    let mut missing = Vec::new();

    for (name, variants) in enums {
        if name == "ServiceErrorCode" {
            if error_section.is_empty() {
                missing.push("ServiceErrorCode: `## Error Names` section not found".to_string());
                continue;
            }
            for (variant, _code) in variants {
                // D-Bus error names are PascalCase `net.daester.Kestic.Error.<Variant>`.
                if variant == "DaemonUnreachable" {
                    if !dbus_spec.contains("DaemonUnreachable")
                        && !dbus_spec.contains("`daemon_unreachable`")
                    {
                        missing.push(format!("{name}::{variant} missing in dbus-api.md"));
                    }
                } else {
                    let needle = format!("`net.daester.Kestic.Error.{variant}`");
                    if !error_section.contains(&needle) {
                        missing.push(format!(
                            "{name}::{variant}: missing {needle} in Error Names"
                        ));
                    }
                }
            }
            continue;
        }

        let scope: String = match name.as_str() {
            "KeyFlowCode" => dbus_spec
                .lines()
                .filter(|l| l.contains("`KeyFlowCode`"))
                .collect::<Vec<_>>()
                .join("\n"),
            "RunKindCode" => dbus_spec
                .lines()
                .filter(|l| l.contains("`RunKindCode`"))
                .collect::<Vec<_>>()
                .join("\n"),
            "ErrorKind" => dbus_spec
                .lines()
                .filter(|l| l.contains("`codes::ErrorKind`") || l.contains("`ErrorKind`"))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => {
                let needle = format!("`codes::{name}`");
                dbus_spec
                    .lines()
                    .filter(|l| l.starts_with('|') && l.contains(&needle))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        };

        if scope.is_empty() {
            missing.push(format!("{name}: no matching row/line in dbus-api.md"));
            continue;
        }
        for (_variant, code) in variants {
            let quoted = format!("`{code}`");
            if !scope.contains(&quoted) {
                missing.push(format!(
                    "{name}: missing wire code {quoted} in its dbus-api.md row"
                ));
            }
        }
    }
    missing
}

/// Self-test for `parse_code_enums`: doc-comment braces and rustfmt-wrapped multi-line entries.
#[test]
fn parse_code_enums_skips_comments_and_handles_multiline_entries() {
    let sample = "code_enum! {\n /// Holds { a }\n Foo {\n Long =>\n \"long_code\",\n }\n}";
    assert_eq!(
        parse_code_enums(sample),
        vec![(
            "Foo".to_string(),
            vec![("Long".to_string(), "long_code".to_string())],
        )]
    );
}

/// Every `code_enum!` in `i18n/src/codes.rs` (scoped to its own table row/section) and the
/// `messages::Label` reference from `i18n/src/messages/status.rs` are documented in
/// `docs/spec/dbus-api.md`.
#[test]
fn every_code_enum_and_wire_code_is_documented_in_dbus_api_spec() {
    let codes_src = read("i18n/src/codes.rs");
    let enums = parse_code_enums(&codes_src);
    assert!(
        enums.len() >= 30,
        "expected >= 30 code_enum! declarations in i18n/src/codes.rs, found {}",
        enums.len()
    );
    let dbus_spec = read("docs/spec/dbus-api.md");
    let missing = missing_dbus_code_entries(&dbus_spec, &enums);
    assert!(
        missing.is_empty(),
        "docs/spec/dbus-api.md is missing code_enum! entries:\n{}",
        missing.join("\n")
    );
    assert!(
        dbus_spec.contains("`messages::Label`"),
        "docs/spec/dbus-api.md must reference messages::Label"
    );
}

/// Negative self-test: deleting a duplicated wire code from one enum's row fails even when the
/// same wire code still appears in another enum's row.
#[test]
fn dbus_code_enum_check_catches_missing_duplicated_wire_code() {
    let mut dbus_spec = read("docs/spec/dbus-api.md");
    let enums = parse_code_enums(&read("i18n/src/codes.rs"));
    let original_row = dbus_spec
        .lines()
        .find(|l| l.starts_with('|') && l.contains("`codes::TestRecoveryKitStatus`"))
        .expect("TestRecoveryKitStatus row")
        .to_string();
    let broken_row = original_row.replace("`wrong_password`, ", "");
    assert_ne!(original_row, broken_row);
    dbus_spec = dbus_spec.replace(&original_row, &broken_row);
    assert!(
        dbus_spec.contains("`wrong_password`"),
        "precondition: wrong_password still appears in ErrorKind row"
    );
    let missing = missing_dbus_code_entries(&dbus_spec, &enums);
    assert!(
        missing
            .iter()
            .any(|m| m.contains("TestRecoveryKitStatus") && m.contains("`wrong_password`")),
        "expected missing duplicated wire code for TestRecoveryKitStatus, got {missing:?}"
    );
}

/// AC-M6-42-1 (c): `dbus-api.md` describes the field.
#[test]
fn ac_m6_42_1_c_dbus_api_documents_last_success() {
    let spec = read("docs/spec/dbus-api.md");
    let line = spec
        .lines()
        .find(|l| l.contains("last_success_at_unix"))
        .expect("(c) dbus-api.md names last_success_at_unix");
    assert!(
        line.contains("Warning") && line.contains("Success"),
        "(c) the description names which runs count: {line}"
    );
}

/// AC-M6-42-1 (c), (d): `dbus-api.md` describes the field for a missing snapshot.
#[test]
fn ac_m6_42_1_c_dbus_api_documents_last_snapshot_missing() {
    let spec = read("docs/spec/dbus-api.md");
    let line = spec
        .lines()
        .find(|l| l.contains("last_snapshot_missing"))
        .expect("(c) dbus-api.md names last_snapshot_missing");
    assert!(
        line.contains("ListBackupSnapshots") && line.contains("ListDestinationSnapshots"),
        "(d) the description names the lists that check it: {line}"
    );
}

/// AC-M9-155-4: `dbus-api.md` documents `errors` on `ActiveRunProgressDto` / `RunProgress`.
#[test]
fn ac_m9_155_4_dbus_api_spec_documents_active_run_errors() {
    let spec = read("docs/spec/dbus-api.md");
    let line = spec
        .lines()
        .find(|l| l.starts_with("| `RunProgress` |"))
        .expect("AC-M9-155-4: dbus-api.md has RunProgress row");
    assert!(
        line.contains("`errors`"),
        "AC-M9-155-4: RunProgress row must name `errors`: {line}"
    );
}

/// AC-M9-706-6: spec documents removable-drive identity, OnConnect scheduling, and connection tracking.
#[test]
fn ac_m9_706_6_spec_documents_removable_design() {
    let arch = read("docs/spec/architecture.md");
    let domain = read("docs/spec/domain-model.md");
    let dbus = read("docs/spec/dbus-api.md");
    let sched = read("docs/spec/verhalten/zeitsteuerung.md");

    assert!(arch.contains("fs_uuid") && arch.contains("mount_relative_path"));
    assert!(domain.contains("OnConnect") && domain.contains("last_connected_at_unix"));
    assert!(dbus.contains("last_connected_at_unix"));
    assert!(sched.contains("AC-M9-706-1") && sched.contains("AC-M9-706-6"));
}

/// AC-M9-707-4: spec documents safe-removal protection, `EjectDestination`, `DriveBusy`,
/// and the targeted F3 exception for removable drives.
#[test]
fn ac_m9_707_4_spec_documents_safe_removal_and_f3_exception() {
    let dbus = read("docs/spec/dbus-api.md");
    let ui_spec = read("docs/spec/verhalten/oberflaeche.md");
    let sched = read("docs/spec/verhalten/zeitsteuerung.md");
    let tray_ui = read("docs/spec/ui/tray-und-benachrichtigungen.md");
    let notifyrc = read("packaging/kestic.notifyrc");

    assert!(
        dbus.contains("EjectDestination") && dbus.contains("net.daester.Kestic.Error.DriveBusy"),
        "dbus-api.md documents EjectDestination and DriveBusy"
    );
    assert!(
        ui_spec.contains("RemovableBackupFinished") && ui_spec.contains("AC-M9-707-2"),
        "oberflaeche.md documents F3 exception for removable drives"
    );
    assert!(
        sched.contains("AC-M9-707-1") && sched.contains("AC-M9-707-4"),
        "zeitsteuerung.md documents AC-M9-707-1..4"
    );
    assert!(
        tray_ui.contains("RemovableBackupFinished"),
        "tray-und-benachrichtigungen.md documents RemovableBackupFinished"
    );
    assert!(
        notifyrc.contains("[Event/RemovableBackupFinished]"),
        "kestic.notifyrc defines [Event/RemovableBackupFinished]"
    );
}

/// AC-M15-747-1 & D-Bus spec parity: verify `SetRecoveryKitReminder` uses D-Bus signature `u`,
/// `codes::EjectOutcome` lists both wire codes, and `AC-M15-747-1` names `DestinationDetailPage`
/// Maintenance section and `"Apply Retention Now…"`.
#[test]
fn ac_m15_747_1_and_dbus_spec_parity_checks() {
    let dbus = read("docs/spec/dbus-api.md");
    let ui_spec = read("docs/spec/verhalten/oberflaeche.md");

    let reminder_row = dbus
        .lines()
        .find(|l| l.starts_with("| `SetRecoveryKitReminder` |"))
        .expect("SetRecoveryKitReminder row");
    assert!(
        reminder_row.contains("(interval_months: u) -> ()"),
        "SetRecoveryKitReminder must document D-Bus signature `(interval_months: u) -> ()`: {reminder_row}"
    );

    let eject_code_row = dbus
        .lines()
        .find(|l| l.contains("codes::EjectOutcome"))
        .expect("codes::EjectOutcome row");
    assert!(
        eject_code_row.contains("`ejected`")
            && eject_code_row.contains("`unmounted_other_volumes_mounted`"),
        "codes::EjectOutcome row must list both wire codes: {eject_code_row}"
    );

    let ac_747 = ui_spec
        .lines()
        .find(|l| l.contains("**AC-M15-747-1**"))
        .expect("AC-M15-747-1 line");
    assert!(
        ac_747.contains("DestinationDetailPage")
            && ac_747.contains("Maintenance section")
            && ac_747.contains("Apply Retention Now…"),
        "AC-M15-747-1 must name DestinationDetailPage Maintenance section and Apply Retention Now…: {ac_747}"
    );
}

/// M6-S61 (1): `docs/spec/decisions.md` and `AGENTS.md` both state the guiding principle.
#[test]
fn ac_m6_61_1_guiding_principle_in_decisions_and_agents() {
    let decisions = read("docs/spec/decisions.md");
    let decisions_line = decisions
        .lines()
        .find(|l| l.starts_with("| Guiding principle"))
        .expect("(a) docs/spec/decisions.md must have a `Guiding principle` row");

    let agents = read("AGENTS.md");
    let agents_line = agents
        .lines()
        .find(|l| l.starts_with("**Guiding principle:**"))
        .expect("(a) AGENTS.md must have a `**Guiding principle:**` paragraph");

    for (name, line) in [
        ("docs/spec/decisions.md", decisions_line),
        ("AGENTS.md", agents_line),
    ] {
        assert!(
            line.contains("everyday users"),
            "(a) {name} must state simple for everyday users"
        );
        assert!(
            line.contains("hides nothing")
                && line.contains("reachable")
                && line.contains("troubleshooting")
                && line.contains("shell path"),
            "(b) {name} must state nothing is hidden and values for troubleshooting/shell path are reachable"
        );
        assert!(
            line.contains("exotic GUI options") && line.contains("never \"run restic by hand\""),
            "(c) {name} must state documented shell path instead of exotic GUI options and never \"run restic by hand\""
        );
    }
}

/// M6-S61 (3): `docs/spec/ui/index.md` states the expert-mode rule and compliant QML blocks do
/// not gate snapshot/repository ID, Show Command, or Commands tab on `expert_mode`.
#[test]
fn ac_m6_61_3_expert_mode_rule_in_ui_index_and_non_hidden_checks() {
    let ui_index = read("docs/spec/ui/index.md");
    let k2 = ui_index
        .lines()
        .find(|l| l.starts_with("| **K2** |"))
        .expect("K2 row in docs/spec/ui/index.md");
    assert!(
        k2.contains("Snapshot ID") && k2.contains("Repository ID") && k2.contains("Show Command"),
        "(a) ui/index.md K2 row must name Snapshot ID, Repository ID, and Show Command in the expert-mode rule"
    );
    assert!(
        k2.contains("always reachable")
            && k2.contains("way out of an error")
            && k2.contains("without expert mode"),
        "(b) ui/index.md K2 row must state those values and ways out are always reachable without expert mode"
    );

    let dest_detail = read("gui/src/destination/DestinationDetailPage.qml");
    let repo_block = qml_block(&dest_detail, "objectName: \"destRepositoryLabel\"");
    assert!(
        repo_block.contains("currentData.repositoryId") && !repo_block.contains("expert_mode"),
        "(c) destRepositoryLabel must show repositoryId without expert_mode:\n{repo_block}"
    );

    let run_detail = read("gui/src/run/RunDetailPage.qml");
    let action_block = qml_block(&run_detail, "id: runDetailShowCommandAction");
    assert!(
        action_block.contains("openShowCommandDialog") && !action_block.contains("expert_mode"),
        "(d) runDetailShowCommandAction must not gate Show Command on expert_mode:\n{action_block}"
    );
    let tab_block = qml_block(&run_detail, "id: commandsTabButton");
    assert!(
        tab_block.contains("i18n(\"Commands\")") && !tab_block.contains("expert_mode"),
        "(d) commandsTabButton must not gate Commands tab on expert_mode:\n{tab_block}"
    );
}

/// AC-M9-216-5 (Spec): docs consistently specify English spec language, Standard German
/// `po/de/kestic.po`, and build-generated `de_CH`/`de_LI` via `msgfilter`.
#[test]
fn ac_m9_216_5_spec_documents_catalog_spelling() {
    let agents = read("AGENTS.md");
    assert!(
        agents.contains("Specification language: English")
            && agents.contains("po/de/kestic.po")
            && agents.contains("Standard German")
            && agents.contains("de_CH")
            && agents.contains("de_LI")
            && agents.contains("msgfilter"),
        "AGENTS.md must document English spec language, Standard German po/de/kestic.po, and build-generated de_CH/de_LI via msgfilter"
    );

    let reqs = read("docs/spec/requirements.md");
    let nfr06 = reqs
        .lines()
        .find(|l| l.starts_with("| NFR-06 |"))
        .expect("NFR-06 row in docs/spec/requirements.md");
    assert!(
        nfr06.contains("Standard German")
            && nfr06.contains("msgfilter")
            && nfr06.contains("de_CH")
            && nfr06.contains("de_LI")
            && nfr06.contains("po/kestic.pot"),
        "NFR-06 must document Standard German, msgfilter, generated de_CH/de_LI, and po/kestic.pot"
    );

    let ui_index = read("docs/spec/ui/index.md");
    let u11 = ui_index
        .lines()
        .find(|l| l.starts_with("| U11 |"))
        .expect("U11 row in docs/spec/ui/index.md");
    assert!(
        u11.contains("Standard German") && u11.contains("de_CH") && u11.contains("de_LI"),
        "U11 must document Standard German in po/de and generated de_CH/de_LI"
    );

    let stil = read("docs/spec/ui/stil-und-texte.md");
    assert!(
        !stil.contains("[angenommen]") && !stil.contains("[assumed]"),
        "docs/spec/ui/stil-und-texte.md must not carry a tentative [assumed] marker on catalog spelling"
    );
    assert!(
        stil.contains("Standard German")
            && stil.contains("msgfilter")
            && stil.contains("de_CH")
            && stil.contains("de_LI"),
        "docs/spec/ui/stil-und-texte.md must document Standard German and generated de_CH and de_LI via msgfilter"
    );

    let decisions = read("docs/spec/decisions.md");
    let i18n_row = decisions
        .lines()
        .find(|l| l.starts_with("| Translation catalogs (i18n)"))
        .expect("docs/spec/decisions.md must have a Translation catalogs (i18n) row");
    assert!(
        i18n_row.contains("Standard German")
            && i18n_row.contains("msgfilter")
            && i18n_row.contains("de_CH")
            && i18n_row.contains("de_LI"),
        "docs/spec/decisions.md Translation catalogs row must document Standard German and msgfilter-generated de_CH/de_LI"
    );

    let oberflaeche = read("docs/spec/verhalten/oberflaeche.md");
    for id in [
        "AC-M9-216-1",
        "AC-M9-216-2",
        "AC-M9-216-3",
        "AC-M9-216-4",
        "AC-M9-216-5",
    ] {
        assert!(
            oberflaeche.contains(id),
            "docs/spec/verhalten/oberflaeche.md missing {id}"
        );
    }
}

/// AC-M9-217-5 (a): `decisions.md` and `architecture.md` document the multilingual showcase routes,
/// `hreflang`, language detection via `navigator.languages`, and `kestic-lang` persistence.
#[test]
fn ac_m9_217_5_a_spec_documents_multilingual_showcase() {
    let decisions = read("docs/spec/decisions.md");
    let architecture = read("docs/spec/architecture.md");

    for required in [
        "/kestic/",
        "/kestic/de/",
        "/kestic/de-ch/",
        "navigator.languages",
        "kestic-lang",
        "hreflang",
        "x-default",
    ] {
        assert!(
            decisions.contains(required),
            "docs/spec/decisions.md must document `{required}` for AC-M9-217-5 (a)"
        );
    }

    for required in [
        "## Showcase Site",
        "/de/",
        "/de-ch/",
        "hreflang",
        "kestic-lang",
        "navigator.languages",
        "site/src/integrations/site-i18n-verify.ts",
    ] {
        assert!(
            architecture.contains(required),
            "docs/spec/architecture.md must document `{required}` for AC-M9-217-5 (a)"
        );
    }
}

/// The Qt versions a text requires: the number after «Qt ≥ » and before « or newer» in
/// «Qt 6.10 or newer».
fn qt_requirements(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (i, _) in text.match_indices("Qt ") {
        let rest = &text[i + 3..];
        let (rest, from_ge) = match rest.strip_prefix("≥ ") {
            Some(r) => (r, true),
            None => (rest, false),
        };
        let version: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let version = version.trim_end_matches('.').to_string();
        if version.is_empty() {
            continue;
        }
        let after = &rest[version.len()..];
        if from_ge || after.starts_with(" or newer") {
            found.push(version);
        }
    }
    found
}

/// Every version-like mention of Qt in a text: «Qt 6.10.2», «Qt ≥ 6.10», «Qt 6.10 or newer».
fn qt_versions_mentioned(text: &str) -> Vec<String> {
    text.match_indices("Qt ")
        .filter_map(|(i, _)| {
            let rest = &text[i + 3..];
            let rest = rest.strip_prefix("≥ ").unwrap_or(rest);
            let version: String = rest
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            let version = version.trim_end_matches('.').to_string();
            version.contains('.').then_some(version)
        })
        .collect()
}

/// AC-M6-22-3 (a) & AC-M9-217-5 (b): NFR-01, architecture.md, and the showcase site (EN and DE)
/// name the same Qt requirement, Qt 6.10 or newer.
#[test]
fn ac_m6_22_3_qt_requirement_same_everywhere() {
    let requirements = read("docs/spec/requirements.md");
    let nfr_01 = requirements
        .lines()
        .find(|l| l.starts_with("| NFR-01 |"))
        .expect("NFR-01 row in requirements.md");
    let architecture = read("docs/spec/architecture.md");
    let native_packages = architecture
        .split("\n## ")
        .find(|s| s.starts_with("Native Packages"))
        .expect("architecture.md §Native Packages");
    let en_site = read("site/src/i18n/en.ts");
    let de_site = read("site/src/i18n/de.ts");

    assert_eq!(qt_requirements(nfr_01), ["6.10"], "NFR-01: {nfr_01}");
    assert_eq!(
        qt_requirements(native_packages),
        ["6.10"],
        "architecture.md §Native Packages"
    );
    for (label, site) in [
        ("site/src/i18n/en.ts", en_site),
        ("site/src/i18n/de.ts", de_site),
    ] {
        let site_requirements = qt_requirements(&site);
        assert!(
            !site_requirements.is_empty(),
            "{label} names no Qt requirement"
        );
        assert_eq!(
            qt_versions_mentioned(&site),
            site_requirements,
            "{label} names a Qt version that is not the requirement"
        );
        assert!(
            site_requirements.iter().all(|v| v == "6.10"),
            "{label} requires Qt {site_requirements:?}, not 6.10"
        );
    }
}

fn strip_line_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let bytes = line.as_bytes();
    for i in 0..bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
            continue;
        }
        if b == b'\\' && (in_single || in_double) {
            escaped = true;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
        } else if b == b'\'' && !in_double {
            in_single = !in_single;
        } else if b == b'/'
            && !in_single
            && !in_double
            && i + 1 < bytes.len()
            && bytes[i + 1] == b'/'
        {
            return &line[..i];
        }
    }
    line
}

fn contains_hex_color_literal(code: &str) -> bool {
    let trimmed = code.trim();
    if trimmed.contains("i18n") && !trimmed.contains("color") {
        return false;
    }
    let bytes = code.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'#' {
            let rest = &code[i + 1..];
            let hex_len = rest.bytes().take_while(u8::is_ascii_hexdigit).count();
            let next_is_alnum = rest
                .as_bytes()
                .get(hex_len)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
            if matches!(hex_len, 3 | 4 | 6 | 8) && !next_is_alnum {
                return true;
            }
        }
    }
    false
}

/// AC-M6-09-5 (a), (b): No QML file under `gui/src/` contains a color literal, and all colors come
/// from `Kirigami.Theme.*`.
#[test]
fn ac_m6_09_5_qml_uses_only_kirigami_theme_colors() {
    let qml_dir = workspace_root().join("gui/src");
    let files = files_with_ext(&qml_dir, "qml");
    assert!(!files.is_empty(), "expected QML files under gui/src/");

    let mut violations = Vec::new();
    let forbidden_qt_fns = ["Qt.rgba(", "Qt.rgb(", "Qt.hsla(", "Qt.hsva(", "Qt.color("];

    for path in files {
        let rel = path
            .strip_prefix(workspace_root())
            .unwrap_or(&path)
            .display()
            .to_string();
        let content = fs::read_to_string(&path).expect("read QML file");
        let mut in_block_comment = false;

        for (idx, raw_line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let mut line = raw_line;
            if in_block_comment {
                if let Some(end) = line.find("*/") {
                    line = &line[end + 2..];
                    in_block_comment = false;
                } else {
                    continue;
                }
            }
            while let Some(start) = line.find("/*") {
                if let Some(end) = line[start + 2..].find("*/") {
                    let after = &line[start + 2 + end + 2..];
                    line = if after.is_empty() {
                        &line[..start]
                    } else {
                        after
                    };
                } else {
                    line = &line[..start];
                    in_block_comment = true;
                    break;
                }
            }
            let code = strip_line_comment(line);

            if contains_hex_color_literal(code) {
                violations.push(format!("{rel}:{line_no}: hex color literal: {code}"));
            }
            for pat in forbidden_qt_fns {
                if code.contains(pat) {
                    violations.push(format!("{rel}:{line_no}: forbidden {pat}: {code}"));
                }
            }

            for stmt in code.split(';') {
                let trimmed = stmt.trim();
                let Some((lhs, rhs_raw)) = trimmed.split_once(':') else {
                    continue;
                };
                let lhs = lhs.trim();
                let rhs = rhs_raw.trim();
                let is_color_prop = lhs == "color"
                    || lhs == "border.color"
                    || lhs == "shadow.color"
                    || lhs == "ringColor"
                    || lhs == "bandColor"
                    || lhs.starts_with("property color ");
                if !is_color_prop {
                    continue;
                }
                if rhs.starts_with('"') || rhs.starts_with('\'') {
                    let unquoted = rhs.trim_matches(|c| c == '"' || c == '\'');
                    if unquoted != "transparent" {
                        violations.push(format!(
                            "{rel}:{line_no}: (a) named color literal {rhs}: {code}"
                        ));
                    }
                } else if rhs.contains("palette.")
                    || rhs.contains("Qt.lighter")
                    || rhs.contains("Qt.darker")
                    || rhs.contains("Qt.tint")
                    || (!rhs.is_empty()
                        && !rhs.contains("Kirigami.Theme.")
                        && !rhs.contains("Kirigami.ColorUtils.")
                        && !rhs.contains("iconColorFor")
                        && !rhs.contains("laneColor")
                        && !rhs.contains("theme.")
                        && !rhs.contains("ringColor")
                        && !rhs.contains("bandColor")
                        && !rhs.contains("rowColor")
                        && !rhs.contains("tickColor")
                        && !rhs.contains("accent")
                        && !rhs.ends_with('?')
                        && !rhs.contains("activeFocus")
                        && !rhs.contains("shownSelected"))
                {
                    violations.push(format!(
                        "{rel}:{line_no}: (b) color not from Kirigami.Theme.*: {trimmed}"
                    ));
                }
            }
        }
    }

    assert!(
        violations.is_empty(),
        "AC-M6-09-5 violations:\n{}",
        violations.join("\n")
    );
}

/// AC-M6-09-6 (a), (b), (c): `ACCESSIBILITY.md` exists in the repo root, is in English and short,
/// states commitment, supported environments, verification path, known limitations, and reporting
/// channel, and is linked from `README.md` and the S13 man page.
#[test]
fn ac_m6_09_6_accessibility_md_and_links() {
    let root = workspace_root();
    let a11y_path = root.join("ACCESSIBILITY.md");
    assert!(
        a11y_path.is_file(),
        "(a) ACCESSIBILITY.md must exist at repo root"
    );
    let doc = fs::read_to_string(&a11y_path).expect("read ACCESSIBILITY.md");
    let lower = doc.to_lowercase();

    let line_count = doc.lines().count();
    assert!(
        line_count > 10 && line_count <= 150,
        "(a) ACCESSIBILITY.md should be concise (got {line_count} lines)"
    );
    assert!(
        lower.contains("accessibility") && lower.contains("keyboard"),
        "(a) ACCESSIBILITY.md must be in English"
    );

    assert!(
        lower.contains("keyboard") && lower.contains("screen reader") && lower.contains("color"),
        "(b) must state commitment (keyboard, screen reader, status never only by color)"
    );
    assert!(
        lower.contains("plasma 6")
            && lower.contains("breeze")
            && lower.contains("high contrast")
            && lower.contains("orca")
            && lower.contains("scaling")
            && lower.contains("tuxedo os"),
        "(b) must name supported environments (Plasma 6, Breeze light/dark/High Contrast, Orca, scaling, tested system)"
    );
    assert!(
        doc.contains("AC-M6-09-2")
            && doc.contains("AC-M6-09-3")
            && lower.contains("just verify")
            && lower.contains("ui review")
            && lower.contains("manual acceptance"),
        "(b) must describe verification path (AC-M6-09-2, AC-M6-09-3, just verify, UI review, manual acceptance)"
    );
    assert!(
        lower.contains("known limitations")
            && doc.contains("https://github.com/Swissbite/kestic/issues")
            && lower.contains("accessibility")
            && lower.contains("label"),
        "(b) must document known limitations with issue links and reporting channel with label `accessibility`"
    );

    let readme = read("README.md");
    assert!(
        readme.contains("ACCESSIBILITY.md"),
        "(c) README.md must link to ACCESSIBILITY.md"
    );
    assert!(
        readme.contains("**No telemetry or phone-home:**"),
        "README.md must include No telemetry or phone-home bullet under Security and threat model"
    );
    let man_page = kestic_core::cli::render_man_page("0.6.0");
    assert!(
        man_page.contains("ACCESSIBILITY.md"),
        "(c) S13 man page must link to ACCESSIBILITY.md"
    );
}

fn assert_section_contains(label: &str, text: &str, needles: &[&str]) {
    for needle in needles {
        assert!(text.contains(needle), "{label} must contain '{needle}'");
    }
}

fn assert_line_checks(checks: &[(&str, &str, &[&str])]) {
    for (rel, anchor, needles) in checks {
        let text = read(rel);
        let line = text
            .lines()
            .find(|l| l.contains(anchor))
            .unwrap_or_else(|| panic!("{rel} missing line matching '{anchor}'"));
        for needle in *needles {
            assert!(
                line.contains(needle),
                "{rel} line '{anchor}' must contain '{needle}', got: {line}"
            );
        }
    }
}

fn assert_no_retired_manual_ref(root: &std::path::Path, retired: &str) {
    let mut md_files = files_with_ext(&root.join("docs/spec"), "md");
    md_files.extend(files_with_ext(&root.join(".agents/skills"), "md"));
    for entry in fs::read_dir(root).expect("read repo root").flatten() {
        let path = entry.path();
        if path.is_file() && path.extension().is_some_and(|e| e == "md") {
            md_files.push(path);
        }
    }
    md_files.push(root.join("core/tests/it/pdeathsig_isolation.rs"));
    for path in md_files {
        let rel = path.strip_prefix(root).unwrap_or(&path);
        let text =
            fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        assert!(
            !text.to_lowercase().contains(retired),
            "(2) {} must not contain retired reference '{retired}'",
            rel.display()
        );
    }
}

fn issue_901_line_checks() -> &'static [(&'static str, &'static str, &'static [&'static str])] {
    &[
        (
            "docs/spec/test-strategy.md",
            "Every acceptance criterion (AC)",
            &["Closing issue", "§Manual Acceptance"],
        ),
        (
            "docs/spec/test-strategy.md",
            "| manual |",
            &["Closing issue", "§Manual Acceptance"],
        ),
        (
            "docs/spec/test-strategy.md",
            "Every finding from manual acceptance",
            &["Closing issue"],
        ),
        (
            "docs/spec/test-strategy.md",
            "Smoke screenshots are generated in",
            &["AC-M6-09-7", "High Contrast", "RTL"],
        ),
        (
            "AGENTS.md",
            "docs/spec/test-strategy.md",
            &["manual acceptance"],
        ),
        (
            "AGENTS.md",
            "6. **Verification:**",
            &[
                "Do not check off manual ACs yourself",
                "- [ ]",
                "Closing issue",
                "§Manual Acceptance",
            ],
        ),
        (
            "docs/spec/verhalten/index.md",
            "- **Story:**",
            &["- [ ]", "Closing issue", "§Manual Acceptance", "maintainer"],
        ),
        (
            "docs/spec/verhalten/index.md",
            "- **Milestone:**",
            &[
                "- [ ]",
                "Closing issue",
                "§Manual Acceptance",
                "checked off by the maintainer",
            ],
        ),
        (
            "docs/spec/verhalten/backup.md",
            "AC-M2-11-3",
            &["(→ Closing issue)"],
        ),
        (
            "docs/spec/verhalten/zeitsteuerung.md",
            "AC-M3-09-4",
            &["(→ Closing issue)"],
        ),
        (
            "docs/spec/verhalten/wiederherstellen.md",
            "AC-M8-552-6",
            &["`hauptbereiche.md`, and `po/de/kestic.po`"],
        ),
        (
            "ACCESSIBILITY.md",
            "- **Manual acceptance:**",
            &["closing issue", "#105", "#107"],
        ),
        (
            ".agents/skills/kestic-milestone-autonomy/milestone-lifecycle.md",
            "| **Closing** |",
            &[
                "Closing issue",
                "§Manual Acceptance",
                "checked off only by the maintainer",
                "linking the Closing issue",
            ],
        ),
        (
            ".agents/skills/kestic-milestone-autonomy/milestone-lifecycle.md",
            "- All stories done:",
            &[
                "Closing issue",
                "§Manual Acceptance",
                "checked off only by the maintainer",
                "linked in the Closing PR",
            ],
        ),
        (
            ".agents/skills/kestic-milestone-autonomy/prompts/review-milestone-consistency.md",
            "`architecture.md`,",
            &["`verhalten/*.md`, `milestones/*.md`, and"],
        ),
        (
            ".agents/skills/leitstand/SKILL.md",
            "open manual acceptance checkboxes",
            &[
                "Closing issue",
                "LEITSTAND_THREAD",
                "without ticking manual acceptance checkboxes yourself",
            ],
        ),
    ]
}

/// Issue #901: retired manual acceptance file is removed and replaced by Closing issue test cards
/// documented in `docs/spec/test-strategy.md`.
#[test]
fn issue_901_manual_acceptance_closing_issue_workflow() {
    let root = workspace_root();
    let retired = ["manual", "acceptance"].join("-");
    assert!(
        !root.join(format!("docs/spec/{retired}.md")).exists(),
        "(1) docs/spec/{retired}.md must be deleted"
    );
    assert_no_retired_manual_ref(&root, &retired);

    let strategy = read("docs/spec/test-strategy.md");
    let (_, after_limits) = strategy
        .split_once("## Limits of Automation")
        .expect("docs/spec/test-strategy.md must contain ## Limits of Automation");
    let (limits_section, manual_section) = after_limits
        .split_once("## Manual Acceptance")
        .expect("docs/spec/test-strategy.md must contain ## Manual Acceptance");

    assert_section_contains(
        "(3) ## Limits of Automation",
        limits_section,
        &[
            "Closing issue",
            "look & feel",
            "closing the lid",
            "PowerDevil",
            "Portal Inhibit",
            "KWallet",
            "Plasma Autostart",
            "hotspot",
            "NAS",
            "USB",
            "behaviour on the road",
            "Orca",
            "High Contrast",
            "RTL",
        ],
    );
    assert_section_contains(
        "(3) ## Manual Acceptance",
        manual_section,
        &[
            "Test: manual",
            "Closing issue",
            "Never check off yourself",
            "maintainer",
            "kestic-agent thread",
            "LEITSTAND_THREAD",
            "just verify",
            "cargo build --bin kestic",
            "just deb",
            "AC ID",
            "Prerequisites",
            "Exact steps",
            "Expected result",
            "Feedback & cleanup",
            "acceptance blocker",
            "follow-up issue",
        ],
    );
    assert_line_checks(issue_901_line_checks());
}
