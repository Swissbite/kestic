// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Prints the generated `kestic(1)` man page to stdout for `just deb`.

use std::env;
use std::io::{self, Write};

fn main() -> io::Result<()> {
    let version = env::args().nth(1).unwrap_or_else(|| "0.0.0".to_string());
    let page = kestic_core::cli::render_man_page(&version);
    io::stdout().write_all(page.as_bytes())
}
