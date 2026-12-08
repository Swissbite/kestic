// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S45: the glossary, the UI index and the German catalogue describe expert mode with the
//! same definition the GUI shows.

use kestic_test_support::workspace::workspace_root;
use std::fs;

const GERMAN: &str = "restic-Syntax, restic-Begriffe, IDs und Tags, Expertenoptionen";

fn read(rel: &str) -> String {
    fs::read_to_string(workspace_root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// AC-M6-45-5 (a): glossary, K2 in the UI index and the German catalogue use one definition.
#[test]
fn ac_m6_45_5_a_spec_and_catalogue_use_the_definition_of_expert_mode() {
    assert!(
        read("docs/spec/glossary.md").contains(GERMAN),
        "(a) glossary"
    );
    assert!(
        read("docs/spec/ui/index.md").contains(GERMAN),
        "(a) ui/index.md K2"
    );
    assert!(
        read("po/de/kestic.po").contains(&format!("msgstr \"{GERMAN}\"")),
        "(a) po/de/kestic.po"
    );
}

/// AC-M6-01-13 (a): glossary defines Backup-Passwort / Backup password, keeps Gespeichertes Passwort,
/// and notes that Alltags-Passwort refers to Backup-Passwort.
#[test]
fn ac_m6_01_13_glossary_defines_backup_password() {
    let glossary = read("docs/spec/glossary.md");
    assert!(
        glossary.contains("Backup-Passwort") && glossary.contains("Backup password"),
        "(a) glossary must define Backup-Passwort / Backup password"
    );
    assert!(
        glossary.contains("Gespeichertes Passwort"),
        "(a) glossary must keep Gespeichertes Passwort"
    );
    assert!(
        glossary.contains("Alltags-Passwort"),
        "(a) glossary must explain that Alltags-Passwort is Backup-Passwort"
    );
}
