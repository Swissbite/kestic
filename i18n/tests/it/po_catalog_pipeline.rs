// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! NFR-06 (M1-S16, #216): GNU gettext string extraction, POT template sync, completeness gates
//! across all `po/<lang>/kestic.po` catalogs, and standard-German vs Swiss-German rules.

#[path = "../../../gui/build_po.rs"]
mod build_po;

use kestic_test_support::po::{PoEntry, discover_po_catalogs, parse_po_file};
use kestic_test_support::source_texts::{msgid_literals, production_source};
use kestic_test_support::tools::short_tempdir;
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

fn extract_pot(root: &Path, out_pot: &Path) {
    let script = root.join("scripts/extract-pot.sh");
    assert!(
        script.is_file(),
        "missing POT extraction script at {}",
        script.display()
    );
    let out = Command::new(&script)
        .arg(root)
        .arg(out_pot)
        .output()
        .expect("run scripts/extract-pot.sh");
    assert!(
        out.status.success(),
        "scripts/extract-pot.sh failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn extract_placeholders(text: &str) -> BTreeSet<String> {
    let bytes = text.as_bytes();
    let mut out = BTreeSet::new();
    for i in 0..bytes.len().saturating_sub(1) {
        if bytes[i] == b'%' && (b'1'..=b'9').contains(&bytes[i + 1]) {
            out.insert(format!("%{}", bytes[i + 1] as char));
        }
    }
    out
}

fn check_catalog_completeness(lang: &str, po_file: &Path, pot_file: &Path) {
    let cmp_out = Command::new("msgcmp")
        .arg(po_file)
        .arg(pot_file)
        .output()
        .expect("run msgcmp");
    assert!(
        cmp_out.status.success(),
        "msgcmp found missing or untranslated msgids in {} ({lang}):\n{}",
        po_file.display(),
        String::from_utf8_lossy(&cmp_out.stderr)
    );

    let untranslated = Command::new("msgattrib")
        .arg("--untranslated")
        .arg(po_file)
        .output()
        .expect("run msgattrib --untranslated");
    assert!(untranslated.status.success(), "msgattrib failed");
    assert!(
        String::from_utf8_lossy(&untranslated.stdout)
            .trim()
            .is_empty(),
        "{} ({lang}) still has untranslated entries:\n{}",
        po_file.display(),
        String::from_utf8_lossy(&untranslated.stdout)
    );

    let fuzzy = Command::new("msgattrib")
        .arg("--only-fuzzy")
        .arg(po_file)
        .output()
        .expect("run msgattrib --only-fuzzy");
    assert!(fuzzy.status.success(), "msgattrib --only-fuzzy failed");
    assert!(
        String::from_utf8_lossy(&fuzzy.stdout).trim().is_empty(),
        "{} ({lang}) still has fuzzy entries:\n{}",
        po_file.display(),
        String::from_utf8_lossy(&fuzzy.stdout)
    );

    let obsolete = Command::new("msgattrib")
        .arg("--only-obsolete")
        .arg(po_file)
        .output()
        .expect("run msgattrib --only-obsolete");
    assert!(
        obsolete.status.success(),
        "msgattrib --only-obsolete failed"
    );
    assert!(
        String::from_utf8_lossy(&obsolete.stdout).trim().is_empty(),
        "{} ({lang}) still has obsolete #~ entries:\n{}",
        po_file.display(),
        String::from_utf8_lossy(&obsolete.stdout)
    );

    let msgfmt_out = Command::new("msgfmt")
        .args(["--check", "-o", "/dev/null"])
        .arg(po_file)
        .output()
        .expect("run msgfmt --check");
    assert!(
        msgfmt_out.status.success(),
        "msgfmt --check failed on {} ({lang}):\n{}",
        po_file.display(),
        String::from_utf8_lossy(&msgfmt_out.stderr)
    );
    let msgfmt_err = String::from_utf8_lossy(&msgfmt_out.stderr);
    assert!(
        msgfmt_err.trim().is_empty(),
        "msgfmt --check emitted warnings on {} ({lang}):\n{msgfmt_err}",
        po_file.display()
    );
}

fn empty_translation_findings(entries: &[PoEntry]) -> Vec<String> {
    let mut empty = Vec::new();
    for entry in entries {
        let start = if entry.plural { 2 } else { 1 };
        for (idx, tr) in entry.texts[start..].iter().enumerate() {
            if tr.trim().is_empty() {
                empty.push(format!("{:?} (form {idx})", entry.msgid()));
            }
        }
    }
    empty
}

fn placeholder_findings(lang: &str, entries: &[PoEntry]) -> Vec<String> {
    let mut findings = Vec::new();
    for tr_empty in empty_translation_findings(entries) {
        findings.push(format!(
            "{lang}: untranslated singular/plural form: {tr_empty}"
        ));
    }
    for entry in entries {
        if entry.plural {
            let singular_ph = extract_placeholders(&entry.texts[0]);
            let plural_ph = extract_placeholders(&entry.texts[1]);
            let allowed: BTreeSet<String> = singular_ph.union(&plural_ph).cloned().collect();
            for (idx, tr) in entry.texts[2..].iter().enumerate() {
                let tr_ph = extract_placeholders(tr);
                if !tr_ph.is_subset(&allowed) {
                    findings.push(format!(
                        "{lang}: plural form {idx} of {:?} uses unknown placeholders {tr_ph:?} (allowed {allowed:?}) in {tr:?}",
                        entry.msgid()
                    ));
                }
                for req in &plural_ph {
                    if (req != "%1" || idx > 0) && !tr_ph.contains(req) {
                        findings.push(format!(
                            "{lang}: plural form {idx} of {:?} missing placeholder {req} in {tr:?}",
                            entry.msgid()
                        ));
                    }
                }
            }
        } else {
            let expected = extract_placeholders(entry.msgid());
            for tr in &entry.texts[1..] {
                let actual = extract_placeholders(tr);
                if actual != expected {
                    findings.push(format!(
                        "{lang}: placeholder mismatch for {:?} -> {tr:?} (expected {expected:?}, got {actual:?})",
                        entry.msgid()
                    ));
                }
            }
        }
    }
    findings
}

fn check_placeholders(lang: &str, entries: &[PoEntry]) {
    let findings = placeholder_findings(lang, entries);
    assert!(findings.is_empty(), "{findings:#?}");
}

fn msg_keys(entries: &[PoEntry]) -> BTreeSet<(String, Option<String>)> {
    entries
        .iter()
        .map(|e| {
            let plural = e.plural.then(|| e.texts[1].clone());
            (e.msgid().to_owned(), plural)
        })
        .collect()
}

/// NFR-06 (M1-S16, #216): Extracts every translatable string from Rust, QML, AppStream metainfo,
/// screenshot captions, `.desktop`, and `kestic.notifyrc`, and enforces 100% translation, 0 fuzzy,
/// 0 `msgfmt --check` warnings, and placeholder parity across every `po/<lang>/kestic.po`.
/// Also enforces standard German (`ß`, `„…“`, `%1\u{a0}%`) in `po/de/kestic.po` and generated
/// Swiss German (`ss`, `«…»`, `%1%`) in `de_CH` and `de_LI`.
#[test]
fn nfr_06_m1_all_rust_and_qml_i18n_strings_extracted_and_translated() {
    let root = workspace_root();
    let temp = short_tempdir("kestic-m1-s16-lint");
    let pot_file = temp.path().join("extracted.pot");
    extract_pot(&root, &pot_file);

    let catalogs = discover_po_catalogs(&root.join("po"));
    assert!(
        catalogs.contains_key("de"),
        "expected po/de/kestic.po to exist"
    );

    for (lang, po_file) in &catalogs {
        check_catalog_completeness(lang, po_file, &pot_file);
        let entries = parse_po_file(po_file);
        check_placeholders(lang, &entries);
    }

    // AC-M9-216-1 (a): po/de/kestic.po uses standard German spelling with ß and %1\u{a0}%.
    let de_entries = parse_po_file(&catalogs["de"]);
    let de_text = fs::read_to_string(&catalogs["de"]).expect("read po/de/kestic.po");
    assert!(
        de_text.contains("Größe")
            && de_text.contains("schließen")
            && de_text.contains("ausschließen"),
        "AC-M9-216-1 (a): po/de/kestic.po must use standard German spelling with `ß`"
    );
    let de_percent = de_entries
        .iter()
        .find(|e| e.msgid() == "%1%")
        .expect("%1% entry in po/de/kestic.po");
    assert_eq!(
        de_percent.german(),
        ["%1\u{a0}%"],
        "AC-M9-216-1 (a): po/de/kestic.po percent pattern must be `%1\\u{{a0}}%`"
    );

    // AC-M9-216-1 (b): de_CH and de_LI generated via msgfilter (ß -> ss, „…“ -> «…», %1%).
    let stage = temp.path().join("stage");
    let gen_script = root.join("scripts/po-generate-variants.sh");
    assert!(
        gen_script.is_file(),
        "missing variant generator script at {}",
        gen_script.display()
    );
    let gen_out = Command::new(&gen_script)
        .arg(root.join("po"))
        .arg(&stage)
        .output()
        .expect("run scripts/po-generate-variants.sh");
    assert!(
        gen_out.status.success(),
        "po-generate-variants.sh failed:\n{}",
        String::from_utf8_lossy(&gen_out.stderr)
    );
    let linguas = fs::read_to_string(stage.join("LINGUAS")).expect("read LINGUAS");
    let linguas_set: BTreeSet<&str> = linguas.lines().map(str::trim).collect();
    for expected_lang in ["de", "de_CH", "de_LI"] {
        assert!(
            linguas_set.contains(expected_lang),
            "AC-M9-216-1 (b): LINGUAS missing {expected_lang}: {linguas:?}"
        );
    }
    for variant in ["de_CH", "de_LI"] {
        let variant_po = stage.join(format!("{variant}.po"));
        let variant_text = fs::read_to_string(&variant_po).expect("read variant PO");
        let variant_entries = parse_po_file(&variant_po);
        assert!(
            variant_entries
                .iter()
                .flat_map(|e| e.german().iter())
                .all(|tr| !tr.contains('ß')),
            "AC-M9-216-1 (b): generated {variant}.po must contain no `ß`"
        );
        assert!(
            variant_entries
                .iter()
                .flat_map(|e| e.german().iter())
                .all(|tr| !tr.contains('„') && !tr.contains('“')),
            "AC-M9-216-1 (b): generated {variant}.po must contain no German „…“ quotes"
        );
        assert!(
            variant_entries
                .iter()
                .flat_map(|e| e.german().iter())
                .any(|tr| tr.contains('«') && tr.contains('»')),
            "AC-M9-216-1 (b): generated {variant}.po must use Swiss «…» guillemets"
        );
        assert!(
            variant_text.contains(&format!("Language: {variant}\\n"))
                && variant_text.contains("Plural-Forms: nplurals=2; plural=(n != 1);\\n"),
            "AC-M9-216-1 (b): generated {variant}.po header missing Language or Plural-Forms"
        );
        let percent = variant_entries
            .iter()
            .find(|e| e.msgid() == "%1%")
            .expect("%1% entry in variant PO");
        assert_eq!(
            percent.german(),
            ["%1%"],
            "AC-M9-216-1 (b): generated {variant}.po percent pattern must be `%1%`"
        );
        check_catalog_completeness(variant, &variant_po, &pot_file);
        check_placeholders(variant, &variant_entries);
    }
}

/// AC-M9-216-3: Committed `po/kestic.pot` matches the strings extracted from all sources, carries
/// an SPDX header, and declares UTF-8 charset.
#[test]
fn ac_m9_216_3_pot_template_in_sync_with_sources() {
    let root = workspace_root();
    let committed_pot = root.join("po/kestic.pot");
    assert!(
        committed_pot.is_file(),
        "AC-M9-216-3: committed template {} is missing",
        committed_pot.display()
    );
    let pot_text = fs::read_to_string(&committed_pot).expect("read po/kestic.pot");
    assert!(
        pot_text.contains("SPDX-License-Identifier: GPL-3.0-or-later"),
        "AC-M9-216-3: po/kestic.pot must carry SPDX-License-Identifier: GPL-3.0-or-later"
    );
    assert!(
        pot_text.contains("charset=UTF-8"),
        "AC-M9-216-3: po/kestic.pot must declare charset=UTF-8"
    );

    let temp = short_tempdir("kestic-pot-sync");
    let extracted_pot = temp.path().join("extracted.pot");
    extract_pot(&root, &extracted_pot);

    let committed_keys = msg_keys(&parse_po_file(&committed_pot));
    let extracted_keys = msg_keys(&parse_po_file(&extracted_pot));
    let missing_in_pot: Vec<_> = extracted_keys.difference(&committed_keys).collect();
    let stale_in_pot: Vec<_> = committed_keys.difference(&extracted_keys).collect();
    assert!(
        missing_in_pot.is_empty() && stale_in_pot.is_empty(),
        "AC-M9-216-3: po/kestic.pot is out of sync with sources (run `just pot`).\nMissing: {missing_in_pot:#?}\nStale: {stale_in_pot:#?}"
    );

    let committed_msgids: BTreeSet<String> = committed_keys
        .into_iter()
        .map(|(m, _)| m.replace('\n', "n"))
        .collect();
    let mut missing_rust_qml = Vec::new();
    for (dir, ext) in [
        ("daemon/src", "rs"),
        ("gui/src", "rs"),
        ("i18n/src", "rs"),
        ("gui/src", "qml"),
    ] {
        for file in files_with_ext(&root.join(dir), ext) {
            let p = file.to_string_lossy();
            if p.ends_with("/tests.rs") || p.ends_with("_tests.rs") {
                continue;
            }
            let code_only: String = production_source(&file)
                .lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .collect::<Vec<_>>()
                .join("\n");
            for lit in msgid_literals(&code_only) {
                if !committed_msgids.contains(&lit) {
                    missing_rust_qml.push(format!("{}: {lit:?}", file.display()));
                }
            }
        }
    }
    assert!(
        missing_rust_qml.is_empty(),
        "AC-M9-216-3: Rust/QML i18n literals missing from po/kestic.pot: {missing_rust_qml:#?}"
    );
}

/// AC-M9-216-2 (d): Adding one `po/fr/kestic.po` file in a dry-run copy is picked up automatically
/// by `po-generate-variants.sh`, passes completeness/placeholder gates, and compiles with `msgfmt`;
/// an incomplete or fuzzy catalog is rejected.
#[test]
fn ac_m9_216_2_one_file_new_language_dry_run_and_gate() {
    let root = workspace_root();
    let temp = short_tempdir("kestic-new-lang");
    let pot_file = root.join("po/kestic.pot");

    let po_copy = temp.path().join("po");
    fs::create_dir_all(po_copy.join("de")).expect("mkdir po/de");
    fs::copy(root.join("po/de/kestic.po"), po_copy.join("de/kestic.po")).expect("copy de po");

    // Generate a 100%-translated stub po/fr/kestic.po from po/kestic.pot using msgen.
    let fr_dir = po_copy.join("fr");
    fs::create_dir_all(&fr_dir).expect("mkdir po/fr");
    let fr_raw = temp.path().join("fr_raw.po");
    let msgen = Command::new("msgen")
        .arg("--no-wrap")
        .arg("-o")
        .arg(&fr_raw)
        .arg(&pot_file)
        .output()
        .expect("run msgen");
    assert!(
        msgen.status.success(),
        "msgen failed: {}",
        String::from_utf8_lossy(&msgen.stderr)
    );
    let fr_po = fr_dir.join("kestic.po");
    let fr_text = fs::read_to_string(&fr_raw)
        .expect("read fr_raw.po")
        .replace("#, fuzzy\n", "")
        .replace("Language: \\n", "Language: fr\\n")
        .replace(
            "Language-Team: LANGUAGE <LL@li.org>\\n",
            "Language-Team: French\\n",
        )
        .replace(
            "Last-Translator: FULL NAME <EMAIL@ADDRESS>\\n",
            "Last-Translator: Test\\n",
        )
        .replace(
            "PO-Revision-Date: YEAR-MO-DA HO:MI+ZONE\\n",
            "PO-Revision-Date: 2026-01-01 00:00+0000\\n",
        )
        .replace(
            "Plural-Forms: nplurals=INTEGER; plural=EXPRESSION;\\n",
            "Plural-Forms: nplurals=2; plural=(n > 1);\\n",
        );
    fs::write(&fr_po, fr_text).expect("write po/fr/kestic.po");

    let stage = temp.path().join("stage");
    let gen_out = Command::new(root.join("scripts/po-generate-variants.sh"))
        .arg(&po_copy)
        .arg(&stage)
        .output()
        .expect("run po-generate-variants.sh");
    assert!(
        gen_out.status.success(),
        "po-generate-variants.sh failed:\n{}",
        String::from_utf8_lossy(&gen_out.stderr)
    );
    let linguas = fs::read_to_string(stage.join("LINGUAS")).expect("read LINGUAS");
    assert!(
        linguas.lines().any(|l| l.trim() == "fr"),
        "AC-M9-216-2 (d): LINGUAS must include fr: {linguas:?}"
    );
    let staged_fr = stage.join("fr.po");
    check_catalog_completeness("fr", &staged_fr, &pot_file);
    check_placeholders("fr", &parse_po_file(&staged_fr));
    let mo_out = temp.path().join("fr.mo");
    let msgfmt = Command::new("msgfmt")
        .args(["--check", "-o"])
        .arg(&mo_out)
        .arg(&staged_fr)
        .output()
        .expect("compile fr.mo");
    assert!(msgfmt.status.success(), "msgfmt on fr failed");
    assert!(mo_out.is_file() && fs::metadata(&mo_out).expect("stat").len() > 0);
}

/// Negative gates for `AC-M9-216-2`: untranslated, fuzzy, missing `msgid`, empty plural form,
/// placeholder mismatches, `msgfmt --check` plural error, manual `de_CH` override, and invalid
/// locale directory names.
#[test]
fn ac_m9_216_2_negative_po_and_locale_name_gates() {
    let root = workspace_root();
    let temp = short_tempdir("kestic-neg-lang");

    // Negative check: untranslated and fuzzy entries are flagged by msgattrib.
    let bad_po = temp.path().join("bad.po");
    fs::write(
        &bad_po,
        "msgid \"\"\nmsgstr \"\"\n\"Language: xx\\n\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\n\
         msgid \"A\"\nmsgstr \"\"\n\n#, fuzzy\nmsgid \"B\"\nmsgstr \"B\"\n",
    )
    .expect("write bad.po");
    let bad_untrans = Command::new("msgattrib")
        .arg("--untranslated")
        .arg(&bad_po)
        .output()
        .expect("msgattrib --untranslated");
    assert!(
        !String::from_utf8_lossy(&bad_untrans.stdout)
            .trim()
            .is_empty(),
        "AC-M9-216-2 (b): untranslated entry must be detected"
    );
    let bad_fuzzy = Command::new("msgattrib")
        .arg("--only-fuzzy")
        .arg(&bad_po)
        .output()
        .expect("msgattrib --only-fuzzy");
    assert!(
        !String::from_utf8_lossy(&bad_fuzzy.stdout).trim().is_empty(),
        "AC-M9-216-2 (b): fuzzy entry must be detected"
    );

    // Negative check: msgcmp rejects a catalog missing a msgid present in the POT.
    let small_pot = temp.path().join("small.pot");
    fs::write(
        &small_pot,
        "msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\n\
         msgid \"Present\"\nmsgstr \"\"\n\nmsgid \"MissingKey\"\nmsgstr \"\"\n",
    )
    .expect("write small.pot");
    let incomplete_po = temp.path().join("incomplete.po");
    fs::write(
        &incomplete_po,
        "msgid \"\"\nmsgstr \"\"\n\"Language: xx\\n\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\n\
         msgid \"Present\"\nmsgstr \"Da\"\n",
    )
    .expect("write incomplete.po");
    let cmp_missing = Command::new("msgcmp")
        .arg(&incomplete_po)
        .arg(&small_pot)
        .output()
        .expect("run msgcmp on missing msgid");
    assert!(
        !cmp_missing.status.success(),
        "msgcmp must reject a catalog missing a msgid from POT"
    );

    // Negative check: plural empty msgstr[1] and placeholder mismatches (missing %2, extra %3, missing %1 in plural).
    let partial_plural_po = temp.path().join("partial_plural.po");
    fs::write(
        &partial_plural_po,
        "msgid \"\"\nmsgstr \"\"\n\"Language: fr\\n\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\"Plural-Forms: nplurals=2; plural=(n > 1);\\n\"\n\n\
         msgid \"day\"\nmsgid_plural \"days\"\nmsgstr[0] \"jour\"\nmsgstr[1] \"\"\n",
    )
    .expect("write partial_plural.po");
    let empty_forms = empty_translation_findings(&parse_po_file(&partial_plural_po));
    assert!(
        !empty_forms.is_empty(),
        "AC-M9-216-2 (b): empty msgstr[1] in plural entry must be detected"
    );

    let bad_ph_po = temp.path().join("bad_placeholders.po");
    fs::write(
        &bad_ph_po,
        "msgid \"\"\nmsgstr \"\"\n\"Language: fr\\n\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\"Plural-Forms: nplurals=2; plural=(n > 1);\\n\"\n\n\
         msgid \"Copy %1 to %2\"\nmsgstr \"Copier %1\"\n\n\
         msgid \"Open %1\"\nmsgstr \"Ouvrir %1 et %3\"\n\n\
         msgid \"%1 item\"\nmsgid_plural \"%1 items\"\nmsgstr[0] \"un élément\"\nmsgstr[1] \"plusieurs éléments\"\n",
    )
    .expect("write bad_placeholders.po");
    let ph_findings = placeholder_findings("fr", &parse_po_file(&bad_ph_po));
    assert_eq!(
        ph_findings.len(),
        3,
        "expected 3 placeholder findings (missing %2, extra %3, missing %1 in plural): {ph_findings:#?}"
    );

    // Negative check: msgfmt --check rejects broken plural form count.
    let bad_plural_hdr = temp.path().join("bad_plural_hdr.po");
    fs::write(
        &bad_plural_hdr,
        "msgid \"\"\nmsgstr \"\"\n\"Language: fr\\n\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\"Plural-Forms: nplurals=2; plural=(n > 1);\\n\"\n\n\
         msgid \"%1 item\"\nmsgid_plural \"%1 items\"\nmsgstr[0] \"%1 élément\"\n",
    )
    .expect("write bad_plural_hdr.po");
    let msgfmt_bad = Command::new("msgfmt")
        .args(["--check", "-o", "/dev/null"])
        .arg(&bad_plural_hdr)
        .output()
        .expect("run msgfmt --check on broken plural");
    assert!(
        !msgfmt_bad.status.success(),
        "msgfmt --check must fail when msgstr[1] is missing for nplurals=2"
    );

    // Manual po/de_CH/kestic.po override is preserved instead of overwritten by msgfilter.
    let po_copy = temp.path().join("po");
    fs::create_dir_all(po_copy.join("de")).expect("mkdir po/de");
    fs::copy(root.join("po/de/kestic.po"), po_copy.join("de/kestic.po")).expect("copy de po");
    let override_po = po_copy.join("de_CH/kestic.po");
    fs::create_dir_all(override_po.parent().expect("parent")).expect("mkdir de_CH");
    fs::write(
        &override_po,
        "msgid \"\"\nmsgstr \"\"\n\"Language: de_CH\\n\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\n\
         msgid \"OverrideMarker\"\nmsgstr \"Manuelle Überschreibung\"\n",
    )
    .expect("write override de_CH");
    let stage = temp.path().join("stage");
    let gen_override = Command::new(root.join("scripts/po-generate-variants.sh"))
        .arg(&po_copy)
        .arg(&stage)
        .output()
        .expect("run po-generate-variants.sh with manual override");
    assert!(gen_override.status.success());
    let staged_ch = fs::read_to_string(stage.join("de_CH.po")).expect("read staged de_CH.po");
    assert!(
        staged_ch.contains("OverrideMarker"),
        "manual po/de_CH/kestic.po override must be preserved"
    );

    // Invalid locale directory name is rejected by both po-generate-variants.sh and build_po::is_safe_locale_name.
    assert!(build_po::is_safe_locale_name("de_CH"));
    assert!(build_po::is_safe_locale_name("sr@latin"));
    for bad_name in ["", "-evil", "../de", "de/CH", "de..CH", "de ch", "bad-loc"] {
        assert!(
            !build_po::is_safe_locale_name(bad_name),
            "is_safe_locale_name must reject {bad_name:?}"
        );
    }
    let bad_dir_po = po_copy.join("-evil");
    fs::create_dir_all(&bad_dir_po).expect("mkdir -evil");
    fs::write(bad_dir_po.join("kestic.po"), "").expect("write -evil po");
    let gen_bad = Command::new(root.join("scripts/po-generate-variants.sh"))
        .arg(&po_copy)
        .arg(&stage)
        .output()
        .expect("run po-generate-variants.sh on invalid dir");
    assert!(
        !gen_bad.status.success(),
        "po-generate-variants.sh must reject invalid locale directory name"
    );
}

/// AC-M9-216-2 (a): `gui/build.rs` watches `po/` (`rerun-if-changed`) and dynamically discovers and
/// compiles every `po/<lang>/kestic.po` plus generated `de_CH`/`de_LI`, pruning removed locales.
#[test]
fn ac_m9_216_2_a_build_rs_discovers_and_watches_po_catalogs() {
    let root = workspace_root();
    let build_rs = fs::read_to_string(root.join("gui/build.rs")).expect("read gui/build.rs");
    assert!(
        build_rs.contains("build_po::po_rerun_paths")
            && build_rs.contains("cargo:rerun-if-changed=")
            && build_rs.contains("build_po::compile_all_catalogs"),
        "AC-M9-216-2 (a): gui/build.rs must invoke build_po::po_rerun_paths and build_po::compile_all_catalogs"
    );

    let temp = short_tempdir("kestic-build-po");
    let fake_ws = temp.path().join("ws");
    let po_dir = fake_ws.join("po");
    let scripts_dir = fake_ws.join("scripts");
    fs::create_dir_all(po_dir.join("de")).expect("mkdir po/de");
    fs::create_dir_all(po_dir.join("fr")).expect("mkdir po/fr");
    fs::create_dir_all(&scripts_dir).expect("mkdir scripts");
    fs::copy(root.join("po/de/kestic.po"), po_dir.join("de/kestic.po")).expect("copy de po");
    fs::copy(root.join("po/de/kestic.po"), po_dir.join("fr/kestic.po")).expect("copy fr stub");
    fs::copy(
        root.join("scripts/po-generate-variants.sh"),
        scripts_dir.join("po-generate-variants.sh"),
    )
    .expect("copy po-generate-variants.sh");

    let rerun = build_po::po_rerun_paths(&po_dir, &scripts_dir.join("po-generate-variants.sh"));
    assert!(rerun.contains(&po_dir), "rerun must watch po/");
    assert!(
        rerun.contains(&po_dir.join("fr/kestic.po")),
        "rerun must watch discovered po/fr/kestic.po"
    );

    let out_dir = temp.path().join("out");
    let locale_root = temp.path().join("locale");
    fs::create_dir_all(&out_dir).expect("mkdir out");
    let langs =
        build_po::compile_all_catalogs(&fake_ws, &out_dir, std::slice::from_ref(&locale_root));
    for lang in ["de", "de_CH", "de_LI", "fr"] {
        assert!(langs.contains(&lang.to_string()), "missing {lang}");
        assert!(
            locale_root
                .join(lang)
                .join("LC_MESSAGES/kestic.mo")
                .is_file(),
            "missing compiled {lang}/LC_MESSAGES/kestic.mo"
        );
    }

    fs::remove_dir_all(po_dir.join("fr")).expect("remove po/fr");
    let langs_after =
        build_po::compile_all_catalogs(&fake_ws, &out_dir, std::slice::from_ref(&locale_root));
    assert!(!langs_after.contains(&"fr".to_string()));
    assert!(
        !locale_root.join("fr").exists(),
        "removed locale dir fr must be pruned"
    );
}

/// AC-M9-216-5: `CONTRIBUTING.md` documents «Translating Kestic» and is linked from `README.md`.
#[test]
fn ac_m9_216_5_contributing_documents_translation_workflow() {
    let root = workspace_root();
    let contrib_path = root.join("CONTRIBUTING.md");
    assert!(
        contrib_path.is_file(),
        "AC-M9-216-5: CONTRIBUTING.md is missing"
    );
    let contrib = fs::read_to_string(&contrib_path).expect("read CONTRIBUTING.md");
    assert!(
        contrib.contains("Translating Kestic"),
        "AC-M9-216-5: CONTRIBUTING.md must have a «Translating Kestic» section"
    );
    assert!(
        contrib.contains("po/kestic.pot")
            && contrib.contains("po/<lang>/kestic.po")
            && contrib.contains("SPDX")
            && contrib.contains("100%")
            && contrib.contains("fuzzy"),
        "AC-M9-216-5: CONTRIBUTING.md must describe copying po/kestic.pot to po/<lang>/kestic.po, 100% translated with 0 fuzzy, and SPDX header"
    );
    assert!(
        !contrib.contains("\\u00a0"),
        "AC-M9-216-5: CONTRIBUTING.md must not suggest invalid PO escape \\u00a0"
    );
    let readme = fs::read_to_string(root.join("README.md")).expect("read README.md");
    assert!(
        readme.contains("CONTRIBUTING.md"),
        "AC-M9-216-5: README.md must link to CONTRIBUTING.md"
    );
}
