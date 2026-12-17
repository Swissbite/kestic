// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Prints the generated `kestic(1)` man page to stdout for `just deb`.

use kestic_core::cli::{ManLanguage, render_man_page_for};
use std::env;
use std::io::{self, Write};
use std::process;

fn main() -> io::Result<()> {
    let version = env::args().nth(1).unwrap_or_else(|| "0.0.0".to_string());
    let lang = match env::args().nth(2).as_deref() {
        None | Some("en") => ManLanguage::En,
        Some("de") => ManLanguage::De,
        Some(other) => {
            eprintln!("Unknown manpage language: {other} (expected 'en' or 'de')");
            process::exit(2);
        }
    };
    let page = render_man_page_for(&version, lang);
    io::stdout().write_all(page.as_bytes())
}
