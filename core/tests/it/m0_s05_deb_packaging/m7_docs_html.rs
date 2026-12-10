// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M7 (#402): static offline HTML handbook bundled in `.deb` under `/usr/share/doc/kestic/html/`.

use super::{find_deb_package, unpacked_deb_root};
use kestic_i18n::codes::ErrorKind;
use std::fs;
use std::path::Path;
use std::process::Command;

/// Offline HTML handbook is bundled in `/usr/share/doc/kestic/html/` of the `.deb`, contains all
/// Diátaxis pages, uses `index.html` links for `file://` browsing, includes every `ErrorKind`
/// troubleshooting anchor, and documents `Export Diagnostics…` (AC-M7-425-5 (c)).
#[test]
fn ac_m6_13_1_offline_html_bundled_in_deb() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root");
    let troubleshooting_md =
        fs::read_to_string(repo_root.join("site/src/content/docs/troubleshooting/index.md"))
            .expect("read troubleshooting/index.md");
    assert!(
        troubleshooting_md.contains("Export Diagnostics…"),
        "troubleshooting/index.md must mention Export Diagnostics…"
    );

    let deb = find_deb_package();
    let list = Command::new("dpkg-deb")
        .arg("-c")
        .arg(&deb)
        .output()
        .expect("run dpkg-deb -c");
    assert!(list.status.success(), "dpkg-deb -c failed");
    let contents = String::from_utf8_lossy(&list.stdout);
    assert!(
        contents.contains("./usr/share/doc/kestic/html/index.html"),
        ".deb must contain /usr/share/doc/kestic/html/index.html:\n{contents}"
    );

    let html_root = unpacked_deb_root().join("usr/share/doc/kestic/html");
    for rel in [
        "docs.css",
        "index.html",
        "explanation/concepts/index.html",
        "guides/first-backup/index.html",
        "guides/restore-files/index.html",
        "guides/new-computer/index.html",
        "guides/destinations/index.html",
        "guides/exclude-rules/index.html",
        "guides/schedule-and-retention/index.html",
        "guides/delete-snapshots/index.html",
        "guides/custom-certificate/index.html",
        "troubleshooting/index.html",
        "reference/known-limitations/index.html",
        "faq/index.html",
    ] {
        let p = html_root.join(rel);
        assert!(
            p.is_file(),
            "extracted offline HTML missing {}",
            p.display()
        );
    }

    let troubleshooting_html = fs::read_to_string(html_root.join("troubleshooting/index.html"))
        .expect("read troubleshooting/index.html");
    assert!(
        troubleshooting_html.contains("Export Diagnostics…"),
        "troubleshooting/index.html in .deb must mention Export Diagnostics…"
    );
    for kind in ErrorKind::ALL {
        let marker = format!("id=\"{}\"", kind.as_str());
        assert!(
            troubleshooting_html.contains(&marker),
            "troubleshooting/index.html missing anchor {marker}"
        );
    }
    let ts_toc_start = troubleshooting_html
        .find("<ul class=\"sidebar-toc\">")
        .expect("troubleshooting/index.html in .deb must render <ul class=\"sidebar-toc\">");
    let ts_toc_end = troubleshooting_html[ts_toc_start..]
        .find("</ul>")
        .map(|i| ts_toc_start + i)
        .expect("closing </ul> for sidebar-toc");
    let ts_toc = &troubleshooting_html[ts_toc_start..ts_toc_end];
    for kind in ErrorKind::ALL {
        let link_marker = format!("href=\"#{}\"", kind.as_str());
        assert!(
            ts_toc.contains(&link_marker),
            "troubleshooting/index.html sidebar-toc in .deb missing {link_marker}"
        );
    }

    let delete_html = fs::read_to_string(html_root.join("guides/delete-snapshots/index.html"))
        .expect("read guides/delete-snapshots/index.html");
    assert!(
        delete_html
            .contains("aria-current=\"page\">Delete snapshots</a><ul class=\"sidebar-toc\">"),
        "guides/delete-snapshots/index.html in .deb must render active sidebar-toc"
    );

    let destinations_html = fs::read_to_string(html_root.join("guides/destinations/index.html"))
        .expect("read guides/destinations/index.html");
    assert!(
        destinations_html.contains(
            "href=\"../../reference/known-limitations/index.html#append-only-destinations\""
        ),
        "offline destinations HTML must link to ../../reference/known-limitations/index.html#append-only-destinations for file:// browsing"
    );
}
