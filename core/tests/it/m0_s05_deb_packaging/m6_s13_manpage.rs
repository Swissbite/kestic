// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S13 & #389: `kestic.1.gz` in `/usr/share/man/man1/` (AC-M6-13-4) and
//! `/usr/share/man/de/man1/kestic.1.gz` (AC-M9-389-5).

use super::{find_deb_package, unpacked_deb_root};
use kestic_core::cli::{CliCall, EXIT_CODES, EXIT_CODES_DE, ManLanguage};
use kestic_test_support::tools::short_tempdir;
use std::fs;
use std::process::Command;

fn verify_manpage_in_deb(deb_rel: &str, lang: ManLanguage) -> String {
    let deb = find_deb_package();
    let list = Command::new("dpkg-deb")
        .arg("-c")
        .arg(&deb)
        .output()
        .expect("run dpkg-deb -c");
    assert!(list.status.success(), "dpkg-deb -c failed");
    let contents = String::from_utf8_lossy(&list.stdout);
    let deb_member = format!("./{deb_rel}");
    assert!(
        contents.contains(&deb_member),
        "(a) .deb must contain /{deb_rel}:\n{contents}"
    );

    let root = unpacked_deb_root();
    let gz_path = root.join(deb_rel);
    assert!(gz_path.is_file(), "(a) extracted {deb_rel} must exist");

    let temp = short_tempdir("kestic-m6-s13-man");
    let gunzip = Command::new("gzip")
        .args(["-dc"])
        .arg(&gz_path)
        .output()
        .expect("decompress kestic.1.gz");
    assert!(gunzip.status.success(), "gzip -dc failed");
    let man_path = temp.path().join("kestic.1");
    let page = String::from_utf8(gunzip.stdout).expect("man page utf-8");
    fs::write(&man_path, &page).expect("write decompressed kestic.1");

    let exit_codes = match lang {
        ManLanguage::En => EXIT_CODES,
        ManLanguage::De => EXIT_CODES_DE,
    };
    for call in CliCall::ALL {
        assert!(
            page.contains(call.command_line()),
            "(c) man page missing call {}",
            call.command_line()
        );
        let desc = match lang {
            ManLanguage::En => call.description_en(),
            ManLanguage::De => call.description_de(),
        };
        assert!(
            page.contains(desc),
            "(b) man page missing description for {}",
            call.command_line()
        );
    }
    for (code, desc) in exit_codes {
        assert!(
            page.contains(&code.to_string()) && page.contains(desc),
            "(c) man page missing exit code {code}"
        );
    }

    // Ubuntu's minimized container images divert `/usr/bin/man` to `/usr/bin/man.REAL` even after
    // `man-db` is installed; use `man.REAL` when present, otherwise `man`.
    let man_bin = if std::path::Path::new("/usr/bin/man.REAL").is_file() {
        "/usr/bin/man.REAL"
    } else {
        "man"
    };
    let man_out = Command::new(man_bin)
        .args(["--warnings", "-l"])
        .arg(&man_path)
        .env("LC_ALL", "C.UTF-8")
        .env("MANWIDTH", "80")
        .output()
        .expect("run man --warnings -l");
    let man_stderr = String::from_utf8_lossy(&man_out.stderr);
    let man_stdout = String::from_utf8_lossy(&man_out.stdout);
    assert!(
        man_out.status.success(),
        "(b) man --warnings -l failed: {man_stderr}"
    );
    assert!(
        man_stderr.trim().is_empty(),
        "(b) man --warnings -l produced warnings:\n{man_stderr}"
    );
    assert!(
        man_stdout.contains("KESTIC(1)") && man_stdout.contains("kestic secret get"),
        "(b) man --warnings -l did not render the man page:\n{man_stdout}"
    );
    page
}

/// AC-M6-13-4 (a), (b), (c): the `.deb` contains `/usr/share/man/man1/kestic.1.gz`, generated from
/// the same call table in `core` as `kestic --help`, naming every call and the exit codes.
#[test]
fn ac_m6_13_4_manpage_in_deb_and_matches_table() {
    verify_manpage_in_deb("usr/share/man/man1/kestic.1.gz", ManLanguage::En);
}

/// AC-M9-389-5 (a), (b): the `.deb` contains `/usr/share/man/de/man1/kestic.1.gz` in standard
/// German (`ß`), generated from `CliCall::ALL` and `EXIT_CODES_DE` and warning-free under `man`.
#[test]
fn ac_m9_389_5_german_manpage_in_deb_and_matches_table() {
    let page = verify_manpage_in_deb("usr/share/man/de/man1/kestic.1.gz", ManLanguage::De);
    assert!(
        page.contains(".SH BEZEICHNUNG")
            && page.contains("ACCESSIBILITY.md")
            && page.contains("abschließenden"),
        "German man page must use standard German (ß) and link ACCESSIBILITY.md"
    );
}
