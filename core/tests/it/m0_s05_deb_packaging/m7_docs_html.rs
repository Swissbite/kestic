// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M7 (#402, #562): Astro-built self-contained offline HTML handbook bundled in `.deb` under
//! `/usr/share/doc/kestic/html/`.

use super::{find_deb_package, unpacked_deb_root};
use kestic_i18n::codes::ErrorKind;
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const REQUIRED_HTML_PAGES: [&str; 13] = [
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
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn read_deb_html(rel: &str) -> String {
    let path = unpacked_deb_root()
        .join("usr/share/doc/kestic/html")
        .join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn strip_tag_block(html: &str, open: &str, close: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find(open) {
        out.push_str(&rest[..start]);
        let after = &rest[start + open.len()..];
        let Some(end) = after.find(close) else {
            return out;
        };
        rest = &after[end + close.len()..];
    }
    out.push_str(rest);
    out
}

fn collect_html_ids(html_body: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut rest = html_body;
    while let Some(pos) = rest.find("id=\"") {
        let prev = rest[..pos].chars().next_back();
        let after = &rest[pos + 4..];
        if prev.is_none_or(|c| c.is_whitespace() || c == '<')
            && let Some(end) = after.find('"')
        {
            ids.push(after[..end].to_owned());
            rest = &after[end + 1..];
            continue;
        }
        rest = after;
    }
    ids
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display())) {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

/// AC-M6-13-1 (a), (b): Astro-built offline HTML handbook is bundled in `/usr/share/doc/kestic/html/`
/// of the `.deb` with all 13 pages, relative `index.html` links, zero root-relative `/kestic/` or
/// `/_astro/` paths, zero `<script type="module">`, inlined CSS and compiled classic `docs-nav`
/// script, visible `CC-BY-SA-4.0` footer, zero duplicate IDs, and zero `.js` files in `site/src/`.
#[test]
fn ac_m6_13_1_offline_html_bundled_in_deb() {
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
    assert!(
        !contents.contains("/usr/share/doc/kestic/html/docs.css") && !contents.contains("/_astro/"),
        ".deb must inline CSS without standalone docs.css or /_astro/ assets:\n{contents}"
    );

    let html_root = unpacked_deb_root().join("usr/share/doc/kestic/html");
    assert!(
        !html_root.join("docs.css").exists() && !html_root.join("_astro").exists(),
        "unpacked html root must not contain docs.css or _astro/"
    );

    for rel in REQUIRED_HTML_PAGES {
        let p = html_root.join(rel);
        assert!(
            p.is_file(),
            "extracted offline HTML missing {}",
            p.display()
        );
        let raw = fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {rel}: {e}"));
        assert!(
            !raw.contains("<script type=\"module\"") && !raw.contains("type='module'"),
            "{rel}: offline HTML must not contain module scripts"
        );
        assert!(
            !raw.contains("<link rel=\"stylesheet\""),
            "{rel}: offline HTML must inline stylesheets instead of <link rel=\"stylesheet\">"
        );
        assert!(
            !raw.contains("/_astro/"),
            "{rel}: offline HTML must not reference /_astro/"
        );
        assert!(
            raw.contains("<style>")
                && raw.contains(".page-toc")
                && raw.contains("1180px")
                && raw.contains("1179.98px")
                && raw.contains("scrollbar-width")
                && raw.contains("[aria-current=location]")
                && raw.contains("--docs-callout-bg")
                && raw.contains("prefers-reduced-motion"),
            "{rel}: offline HTML must inline docs.css styles and transitions"
        );
        assert!(
            raw.contains("DOMParser")
                && raw.contains("importNode")
                && raw.contains("aria-current")
                && !raw.contains("innerHTML"),
            "{rel}: offline HTML must inline compiled docs-nav.ts script without innerHTML"
        );
        assert!(
            raw.contains("CC-BY-SA-4.0"),
            "{rel}: offline HTML must include visible CC-BY-SA-4.0 footer"
        );

        let body_only = strip_tag_block(
            &strip_tag_block(&raw, "<script", "</script>"),
            "<style",
            "</style>",
        );
        assert!(
            !body_only.contains("href=\"/kestic/") && !body_only.contains("href=\"/"),
            "{rel}: offline HTML must not contain root-relative links"
        );
        let mut seen = HashSet::new();
        for id in collect_html_ids(&body_only) {
            assert!(!id.is_empty(), "{rel}: empty id attribute is forbidden");
            assert!(seen.insert(id.clone()), "{rel}: duplicate id=\"{id}\"");
        }
    }

    let site_src = repo_root().join("site/src");
    let mut site_files = Vec::new();
    collect_files(&site_src, &mut site_files);
    for f in site_files {
        assert!(
            f.extension().and_then(|e| e.to_str()) != Some("js"),
            "site/src must contain zero .js files, found {}",
            f.display()
        );
    }
}

fn expected_html_pages_from_docs_md() -> BTreeSet<String> {
    let docs_root = repo_root().join("site/src/content/docs");
    let mut md_files = Vec::new();
    collect_files(&docs_root, &mut md_files);
    let mut expected = BTreeSet::new();
    for path in md_files {
        if path.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        let rel = path
            .strip_prefix(&docs_root)
            .expect("under docs root")
            .to_string_lossy()
            .replace('\\', "/");
        let no_ext = rel.strip_suffix(".md").expect("md suffix");
        let html_rel = if no_ext == "index" {
            "index.html".to_owned()
        } else if no_ext.ends_with("/index") {
            format!("{no_ext}.html")
        } else {
            format!("{no_ext}/index.html")
        };
        expected.insert(html_rel);
    }
    expected
}

/// AC-M6-13-1 (a): every `.md` page under `site/src/content/docs/` maps 1:1 to both the unpacked
/// `.deb` `/usr/share/doc/kestic/html/` tree and `gui/Cargo.toml` `[package.metadata.deb] assets`.
#[test]
fn ac_m6_13_1_deb_assets_and_html_match_all_docs_markdown() {
    let expected = expected_html_pages_from_docs_md();
    assert!(
        expected.len() >= 13,
        "expected at least 13 handbook Markdown pages, got {expected:?}"
    );

    let html_root = unpacked_deb_root().join("usr/share/doc/kestic/html");
    let mut unpacked_files = Vec::new();
    collect_files(&html_root, &mut unpacked_files);
    let actual_deb_html: BTreeSet<String> = unpacked_files
        .into_iter()
        .map(|p| {
            p.strip_prefix(&html_root)
                .expect("under html root")
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    assert_eq!(
        actual_deb_html, expected,
        "unpacked .deb /usr/share/doc/kestic/html/ files must match site/src/content/docs/**/*.md 1:1"
    );

    let gui_manifest: toml::Table = fs::read_to_string(repo_root().join("gui/Cargo.toml"))
        .expect("read gui/Cargo.toml")
        .parse()
        .expect("parse gui/Cargo.toml");
    let assets = gui_manifest
        .get("package")
        .and_then(|p| p.get("metadata"))
        .and_then(|m| m.get("deb"))
        .and_then(|d| d.get("assets"))
        .and_then(toml::Value::as_array)
        .expect("gui/Cargo.toml [package.metadata.deb].assets");

    let mut manifest_docs = BTreeSet::new();
    for item in assets {
        let pair = item.as_array().expect("asset tuple");
        let src = pair.first().and_then(toml::Value::as_str).unwrap_or("");
        let dest = pair.get(1).and_then(toml::Value::as_str).unwrap_or("");
        if let Some(rel) = src.strip_prefix("target/release/docs-html/") {
            assert_eq!(
                dest,
                format!("usr/share/doc/kestic/html/{rel}"),
                "gui/Cargo.toml deb asset destination mismatch for {src}"
            );
            assert!(
                manifest_docs.insert(rel.to_owned()),
                "duplicate docs asset entry in gui/Cargo.toml: {rel}"
            );
        }
    }
    assert_eq!(
        manifest_docs, expected,
        "gui/Cargo.toml docs-html assets must match site/src/content/docs/**/*.md 1:1"
    );
}

/// AC-M6-13-2 (a)–(h) plus Diátaxis Explanation & FAQ, and #568 3-column layout: all required
/// chapters are rendered in the `.deb`, `troubleshooting/index.html` includes every
/// `ErrorKind::ALL` heading anchor and `<ul class="page-toc-list">` link (while left `.sidebar`
/// has no nested `.sidebar-toc`), and `guides/delete-snapshots/index.html` renders active
/// `page-toc`.
#[test]
fn ac_m6_13_2_all_chapters_and_error_kind_anchors_present() {
    for (rel, expected_heading) in [
        ("index.html", "<h1>Kestic Handbook</h1>"),
        ("explanation/concepts/index.html", "<h1>Core concepts</h1>"),
        (
            "guides/first-backup/index.html",
            "<h1>Set up your first backup</h1>",
        ),
        ("guides/restore-files/index.html", "<h1>Restore files</h1>"),
        (
            "guides/new-computer/index.html",
            "<h1>Move to a new computer",
        ),
        ("guides/destinations/index.html", "<h1>Destinations</h1>"),
        ("guides/exclude-rules/index.html", "<h1>Exclude rules</h1>"),
        (
            "guides/schedule-and-retention/index.html",
            "<h1>Schedule and retention</h1>",
        ),
        (
            "guides/delete-snapshots/index.html",
            "<h1>Delete snapshots</h1>",
        ),
        (
            "guides/custom-certificate/index.html",
            "<h1>Own server with own certificate</h1>",
        ),
        ("troubleshooting/index.html", "<h1>Troubleshooting</h1>"),
        (
            "reference/known-limitations/index.html",
            "<h1>Known limitations</h1>",
        ),
        ("faq/index.html", "<h1>Frequently asked questions</h1>"),
    ] {
        let html = read_deb_html(rel);
        assert!(
            html.contains(expected_heading),
            "{rel} in .deb missing heading {expected_heading}"
        );
    }

    let troubleshooting_html = read_deb_html("troubleshooting/index.html");
    for kind in ErrorKind::ALL {
        let marker = format!("id=\"{}\"", kind.as_str());
        assert!(
            troubleshooting_html.contains(&marker),
            "troubleshooting/index.html missing anchor {marker}"
        );
    }

    let ts_toc_start = troubleshooting_html
        .find("<ul class=\"page-toc-list\">")
        .expect("troubleshooting/index.html in .deb must render <ul class=\"page-toc-list\">");
    let ts_toc_end = troubleshooting_html[ts_toc_start..]
        .find("</ul>")
        .map(|i| ts_toc_start + i)
        .expect("closing </ul> for page-toc-list");
    let ts_toc = &troubleshooting_html[ts_toc_start..ts_toc_end];
    for kind in ErrorKind::ALL {
        let link_marker = format!("href=\"#{}\"", kind.as_str());
        assert!(
            ts_toc.contains(&link_marker),
            "troubleshooting/index.html page-toc-list in .deb missing {link_marker}"
        );
    }
    assert!(
        !ts_toc.contains("href=\"#disk-or-cache-full-no-space-left-on-device\"")
            && !ts_toc.contains("href=\"#external-usb-drive-mounted-read-only\""),
        "troubleshooting/index.html page-toc-list must remain H2-only and exclude H3 anchors"
    );

    let destinations_html = read_deb_html("guides/destinations/index.html");
    let dest_toc_start = destinations_html
        .find("<ul class=\"page-toc-list\">")
        .expect("guides/destinations/index.html in .deb must render <ul class=\"page-toc-list\">");
    let dest_toc_end = destinations_html[dest_toc_start..]
        .find("</ul>")
        .map(|i| dest_toc_start + i)
        .expect("closing </ul> for destinations page-toc-list");
    let dest_toc = &destinations_html[dest_toc_start..dest_toc_end];
    assert!(
        !dest_toc.contains("href=\"#rest-server\""),
        "guides/destinations/index.html page-toc-list must remain H2-only and exclude H3 #rest-server"
    );

    let ru_start = troubleshooting_html
        .find("<h2 id=\"restic_unavailable\">")
        .expect("restic_unavailable heading");
    let ru_end = troubleshooting_html[ru_start..]
        .find("<h2 id=\"host_key_unknown\">")
        .map(|i| ru_start + i)
        .expect("host_key_unknown heading");
    assert!(
        troubleshooting_html[ru_start..ru_end]
            .matches("<ul>")
            .count()
            >= 2,
        "restic_unavailable must separate Messages list from What to do list"
    );

    let delete_html = read_deb_html("guides/delete-snapshots/index.html");
    assert!(
        delete_html.contains("aria-current=\"page\">Delete snapshots</a></li>"),
        "guides/delete-snapshots/index.html in .deb must keep left nav free of nested page headings"
    );
    assert!(
        delete_html.contains("<aside class=\"page-toc\" aria-label=\"On this page\">")
            && delete_html.contains("<details class=\"page-toc-drawer\" open>")
            && delete_html.contains("<ul class=\"page-toc-list\">"),
        "guides/delete-snapshots/index.html in .deb must render dedicated .page-toc drawer"
    );
}

/// AC-M6-13-5 (a), (b): own-certificate guide in `.deb` explains system-wide installation via
/// `/usr/local/share/ca-certificates/` and `sudo update-ca-certificates`, states Kestic has no
/// per-destination CA or client certificate field, keeps a single unbroken `<ol>`, and mentions SAN.
#[test]
fn ac_m6_13_5_custom_certificate_guide_content() {
    let html = read_deb_html("guides/custom-certificate/index.html");
    assert!(
        html.contains("/usr/local/share/ca-certificates/")
            && html.contains("sudo update-ca-certificates"),
        "AC-M6-13-5 (a): custom-certificate guide must explain update-ca-certificates"
    );
    assert!(
        html.contains("Kestic does not have a separate field for per-destination CA certificates or client certificates"),
        "AC-M6-13-5 (b): custom-certificate guide must state Kestic has no per-destination CA/client-cert field"
    );
    assert!(
        !html.contains("<ol start=") && html.contains("SAN") && html.contains("restart"),
        "custom-certificate guide must render a single unbroken <ol>, mention SAN, and note restart behavior"
    );
}

/// AC-M6-13-7 (a), (b): Known limitations in `.deb` documents that append-only / immutable
/// destinations are unsupported (`forget`/`prune`), and Destinations links to it via relative `file://`.
#[test]
fn ac_m6_13_7_known_limitations_and_destinations_link() {
    let limits_html = read_deb_html("reference/known-limitations/index.html");
    assert!(
        limits_html.contains("id=\"append-only-destinations\"")
            && limits_html.contains("forget")
            && limits_html.contains("prune"),
        "AC-M6-13-7 (a): known-limitations must document append-only destinations and forget/prune"
    );

    let destinations_html = read_deb_html("guides/destinations/index.html");
    assert!(
        destinations_html.contains(
            "href=\"../../reference/known-limitations/index.html#append-only-destinations\""
        ),
        "AC-M6-13-7 (b): offline destinations HTML must link to ../../reference/known-limitations/index.html#append-only-destinations"
    );
}

/// AC-M7-425-5 (c) & #562 §3: Troubleshooting separates self-diagnosis (`Export Diagnostics…`,
/// non-secret `config.toml`, visible local paths/usernames/hostnames, no telemetry) from privacy-first
/// public bug reporting; FAQ answers telemetry/network privacy; index & README align; handbook
/// Markdown keeps zero "MVP", "secret-free", or forbidden glossary terms.
#[test]
fn issue_562_privacy_no_telemetry_and_handbook_hygiene() {
    let root = repo_root();
    let ts_html = read_deb_html("troubleshooting/index.html");
    assert!(
        ts_html.contains("id=\"diagnosing-unexpected-behavior\"")
            && ts_html.contains("id=\"reporting-a-bug\""),
        "troubleshooting/index.html must separate Diagnosing unexpected behavior and Reporting a bug"
    );
    assert!(
        ts_html.contains("Export Diagnostics…")
            && ts_html.contains("non-secret settings")
            && ts_html
                .contains("local folder paths, usernames, and server hostnames remain visible")
            && ts_html.contains("automatic crash reports"),
        "Diagnosing unexpected behavior must document Export Diagnostics…, non-secret config.toml, visible paths/usernames/hostnames, and no telemetry"
    );
    assert!(
        ts_html.contains("GitHub Issues are public")
            && ts_html.contains("not</strong> attach a full diagnostic dump by default")
            && ts_html.contains("reviewed or masked excerpts"),
        "Reporting a bug must warn that GitHub Issues are public and advise sharing only reviewed/masked excerpts"
    );

    let faq_html = read_deb_html("faq/index.html");
    assert!(
        faq_html.contains("id=\"does-kestic-collect-telemetry-or-send-data-online\"")
            && faq_html.contains("automatic crash reports")
            && faq_html.contains("configured destinations")
            && faq_html.contains("KDE Discover"),
        "faq/index.html must include the no-telemetry & network privacy Q&A"
    );

    let index_md = fs::read_to_string(root.join("site/src/content/docs/index.md"))
        .expect("read site/src/content/docs/index.md");
    assert!(
        index_md.contains("local self-diagnosis") && index_md.contains("telemetry and privacy"),
        "index.md must align Troubleshooting and FAQ summaries"
    );

    let readme = fs::read_to_string(root.join("README.md")).expect("read README.md");
    assert!(
        readme.contains("**No telemetry or phone-home:**"),
        "README.md must include No telemetry or phone-home bullet under Security and threat model"
    );

    let docs_dir = root.join("site/src/content/docs");
    let mut md_files = Vec::new();
    collect_files(&docs_dir, &mut md_files);
    for md_path in md_files {
        if md_path.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        let full = fs::read_to_string(&md_path).expect("read handbook md");
        assert!(
            !full
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|w| w == "MVP"),
            "{}: contains developer jargon 'MVP'",
            md_path.display()
        );
        let lower = full.to_ascii_lowercase();
        assert!(
            !lower.contains("secret-free"),
            "{}: contains wooden 'secret-free' wording",
            md_path.display()
        );
        assert!(
            !lower.contains("advanced mode"),
            "{}: contains forbidden glossary term 'Advanced mode'",
            md_path.display()
        );
        for british in ["organised", "unrecognised", "initialise", "clean up is"] {
            assert!(
                !lower.contains(british),
                "{}: contains inconsistent wording '{british}'",
                md_path.display()
            );
        }
    }
}
