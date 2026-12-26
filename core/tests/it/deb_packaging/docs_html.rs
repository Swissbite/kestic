// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M7 (#402, #562): Astro-built self-contained offline HTML handbook bundled in `.deb` under
//! `/usr/share/doc/kestic/html/`.

use super::{deb_contents, unpacked_deb_root};
use kestic_i18n::codes::ErrorKind;
use kestic_test_support::workspace::workspace_root;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

fn handbook_html_root() -> PathBuf {
    if let Ok(dir) = std::env::var("KESTIC_SITE_HTML_DIR") {
        let p = PathBuf::from(&dir);
        return if p.is_absolute() {
            p
        } else {
            workspace_root().join(p)
        };
    }
    unpacked_deb_root().join("usr/share/doc/kestic/html")
}

fn read_deb_html(rel: &str) -> String {
    let path = handbook_html_root().join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn extract_page_toc_list<'a>(html: &'a str, rel: &str) -> &'a str {
    let start = html
        .find("<ul class=\"page-toc-list\">")
        .unwrap_or_else(|| panic!("{rel} in .deb must render <ul class=\"page-toc-list\">"));
    let end = html[start..].find("</ul>").map_or_else(
        || panic!("{rel}: closing </ul> for page-toc-list"),
        |i| start + i,
    );
    &html[start..end]
}

fn normalize_rel_path(base_dir: &Path, href_path: &str) -> Option<String> {
    let joined = if href_path.is_empty() {
        return None;
    } else {
        base_dir.join(href_path)
    };
    let mut parts: Vec<String> = Vec::new();
    for comp in joined.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts.join("/"))
}

fn collect_html_hrefs(html_body: &str) -> Vec<String> {
    let mut hrefs = Vec::new();
    let mut rest = html_body;
    while let Some(pos) = rest.find("href=\"") {
        let prev = rest[..pos].chars().next_back();
        let after = &rest[pos + 6..];
        if prev.is_none_or(char::is_whitespace)
            && let Some(end) = after.find('"')
        {
            hrefs.push(after[..end].to_owned());
            rest = &after[end + 1..];
            continue;
        }
        rest = after;
    }
    hrefs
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

fn assert_offline_switcher(body_only: &str, rel: &str) {
    assert!(
        !body_only.contains("data-lang-choice"),
        "{rel}: offline HTML must not carry data-lang-choice (AC-M9-217-4 (b))"
    );
    assert!(
        body_only.contains("class=\"lang-switcher\"")
            && body_only.contains(">EN</a>")
            && body_only.contains(">DE</a>")
            && body_only.contains(">DE-CH</a>"),
        "{rel}: offline HTML must render EN | DE | DE-CH language switcher"
    );
}

fn verify_all_offline_links(
    ids_by_page: &BTreeMap<String, HashSet<String>>,
    hrefs_by_page: &BTreeMap<String, Vec<String>>,
) {
    for (rel, hrefs) in hrefs_by_page {
        let base_dir = Path::new(rel).parent().unwrap_or_else(|| Path::new(""));
        for href in hrefs {
            if href.starts_with("https://")
                || href.starts_with("http://")
                || href.starts_with("mailto:")
                || href.starts_with("data:image/")
            {
                continue;
            }
            if let Some(frag) = href.strip_prefix('#') {
                assert!(
                    !frag.is_empty() && ids_by_page[rel].contains(frag),
                    "{rel}: dead same-page anchor #{frag}"
                );
                continue;
            }
            let (path_part, frag_opt) = match href.split_once('#') {
                Some((p, f)) => (p, Some(f)),
                None => (href.as_str(), None),
            };
            let target_rel = normalize_rel_path(base_dir, path_part)
                .unwrap_or_else(|| panic!("{rel}: invalid relative href {href:?}"));
            let target_ids = ids_by_page
                .get(&target_rel)
                .unwrap_or_else(|| panic!("{rel}: broken link {href:?} -> {target_rel}"));
            if let Some(frag) = frag_opt {
                assert!(
                    !frag.is_empty() && target_ids.contains(frag),
                    "{rel}: broken anchor {href:?} -> {target_rel}#{frag}"
                );
            }
        }
    }
}

/// AC-M6-13-1 (a), (b) & AC-M9-389-3 (b): Astro-built offline HTML handbook is bundled in
/// `/usr/share/doc/kestic/html/` of the `.deb` with all 39 pages (`en`, `de`, `de-ch`), relative
/// `index.html` links, zero root-relative `/kestic/` or `/_astro/` paths, zero
/// `<script type="module">`, inlined CSS and compiled classic `docs-nav` script, `EN | DE | DE-CH`
/// switcher without `data-lang-choice`, visible `CC-BY-SA-4.0` footer, zero duplicate IDs, and
/// zero `.js` files in `site/src/`.
#[test]
fn ac_m6_13_1_offline_html_bundled_in_deb() {
    if std::env::var_os("KESTIC_SITE_HTML_DIR").is_none() {
        let contents = deb_contents();
        assert!(
            contents.contains("./usr/share/doc/kestic/html/index.html"),
            ".deb must contain /usr/share/doc/kestic/html/index.html:\n{contents}"
        );
        assert!(
            !contents.contains("/usr/share/doc/kestic/html/docs.css")
                && !contents.contains("/_astro/"),
            ".deb must inline CSS without standalone docs.css or /_astro/ assets:\n{contents}"
        );
    }

    let html_root = handbook_html_root();
    assert!(
        !html_root.join("docs.css").exists() && !html_root.join("_astro").exists(),
        "unpacked html root must not contain docs.css or _astro/"
    );
    assert!(
        html_root.join("de-ch").is_dir(),
        "unpacked html root must contain de-ch/"
    );

    let expected_pages = expected_html_pages_from_docs_md();
    let mut ids_by_page: BTreeMap<String, HashSet<String>> = BTreeMap::new();
    let mut hrefs_by_page: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for rel in &expected_pages {
        let p = html_root.join(rel);
        assert!(
            p.is_file(),
            "extracted offline HTML missing {}",
            p.display()
        );
        let raw = fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {rel}: {e}"));
        let expected_lang_attr = if rel.starts_with("de-ch/") {
            "<html lang=\"de-CH\">"
        } else if rel.starts_with("de/") {
            "<html lang=\"de\">"
        } else {
            "<html lang=\"en\">"
        };
        assert!(
            raw.contains(expected_lang_attr),
            "{rel}: offline HTML must declare {expected_lang_attr}"
        );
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
        let style_start = raw
            .find("<style")
            .unwrap_or_else(|| panic!("{rel}: offline HTML must inline <style>"));
        let style_end = raw[style_start..]
            .find("</style>")
            .map_or_else(|| panic!("{rel}: unclosed <style>"), |i| style_start + i);
        let style_block = &raw[style_start..style_end];
        assert!(
            style_block.contains(".page-toc")
                && style_block.contains("@media")
                && style_block.contains("1180px")
                && style_block.contains("1179.98px")
                && style_block.contains("scrollbar-width")
                && style_block.contains("[aria-current=location]")
                && style_block.contains("--docs-callout-bg")
                && style_block.contains("prefers-reduced-motion"),
            "{rel}: offline HTML <style> must inline docs.css responsive breakpoints and styles"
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
        assert_offline_switcher(&body_only, rel);
        assert!(
            !body_only.contains("href=\"/kestic/") && !body_only.contains("href=\"/"),
            "{rel}: offline HTML must not contain root-relative links"
        );
        let mut seen = HashSet::new();
        for id in collect_html_ids(&body_only) {
            assert!(!id.is_empty(), "{rel}: empty id attribute is forbidden");
            assert!(seen.insert(id.clone()), "{rel}: duplicate id=\"{id}\"");
        }
        ids_by_page.insert(rel.clone(), seen);
        hrefs_by_page.insert(rel.clone(), collect_html_hrefs(&body_only));
    }

    verify_all_offline_links(&ids_by_page, &hrefs_by_page);

    let site_src = workspace_root().join("site/src");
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
    let docs_root = workspace_root().join("site/src/content/docs");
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
        if let Some(de_suffix) = html_rel.strip_prefix("de/") {
            expected.insert(format!("de-ch/{de_suffix}"));
        }
        expected.insert(html_rel);
    }
    expected
}

/// AC-M6-13-1 (a) & AC-M9-389-3 (a): every `.md` page under `site/src/content/docs/` (plus the
/// build-derived `de-ch` pages) maps 1:1 to the unpacked `.deb` `/usr/share/doc/kestic/html/`
/// tree, and `gui/Cargo.toml` packages them via the `target/release/docs-html/**/*.html` glob.
#[test]
fn ac_m6_13_1_deb_assets_and_html_match_all_docs_markdown() {
    let expected = expected_html_pages_from_docs_md();
    assert!(
        expected.len() >= 39,
        "expected at least 39 en+de+de-ch offline handbook pages, got {expected:?}"
    );

    let html_root = handbook_html_root();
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

    let gui_manifest: toml::Table = fs::read_to_string(workspace_root().join("gui/Cargo.toml"))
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

    let docs_assets: Vec<(&str, &str)> = assets
        .iter()
        .filter_map(|item| {
            let pair = item.as_array().expect("asset tuple");
            let src = pair.first().and_then(toml::Value::as_str).unwrap_or("");
            let dest = pair.get(1).and_then(toml::Value::as_str).unwrap_or("");
            src.starts_with("target/release/docs-html/")
                .then_some((src, dest))
        })
        .collect();
    assert_eq!(
        docs_assets,
        vec![(
            "target/release/docs-html/**/*.html",
            "usr/share/doc/kestic/html/"
        )],
        "AC-M9-389-3 (a): gui/Cargo.toml must use the docs-html/**/*.html glob asset"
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

    let ts_toc = extract_page_toc_list(&troubleshooting_html, "troubleshooting/index.html");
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
    let dest_toc = extract_page_toc_list(&destinations_html, "guides/destinations/index.html");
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
    let root = workspace_root();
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
        if md_path.starts_with(docs_dir.join("de")) {
            assert!(
                !full.contains('«') && !full.contains('»'),
                "{}: German handbook source must use standard „…“ quotes, not Swiss guillemets",
                md_path.display()
            );
            for forbidden in ["Profil", "Job", "Ignore", "Advanced-Modus"] {
                assert!(
                    !full
                        .split(|c: char| !c.is_alphanumeric() && c != '-')
                        .any(|w| w == forbidden),
                    "{}: contains forbidden glossary term '{forbidden}'",
                    md_path.display()
                );
            }
        }
    }
}

/// AC-M9-389-1 & AC-M9-389-3: all 13 German handbook chapters are bundled under
/// `/usr/share/doc/kestic/html/de/` in standard German (`ß`), with all 21 explicit `<h2 id=…>`
/// anchors preserved identically and localized chrome.
#[test]
fn ac_m9_389_1_and_3_german_handbook_in_deb() {
    for (rel, expected_heading) in [
        ("de/index.html", "<h1>Kestic-Handbuch</h1>"),
        (
            "de/explanation/concepts/index.html",
            "<h1>Grundbegriffe</h1>",
        ),
        (
            "de/guides/first-backup/index.html",
            "<h1>Erstes Backup anlegen</h1>",
        ),
        (
            "de/guides/restore-files/index.html",
            "<h1>Dateien wiederherstellen</h1>",
        ),
        (
            "de/guides/new-computer/index.html",
            "<h1>Auf neuen Computer umziehen",
        ),
        ("de/guides/destinations/index.html", "<h1>Ziele</h1>"),
        (
            "de/guides/exclude-rules/index.html",
            "<h1>Ausschluss-Regeln</h1>",
        ),
        (
            "de/guides/schedule-and-retention/index.html",
            "<h1>Zeitplan und Aufbewahrung</h1>",
        ),
        (
            "de/guides/delete-snapshots/index.html",
            "<h1>Snapshots löschen</h1>",
        ),
        (
            "de/guides/custom-certificate/index.html",
            "<h1>Eigener Server mit eigenem Zertifikat</h1>",
        ),
        ("de/troubleshooting/index.html", "<h1>Fehlerbehebung</h1>"),
        (
            "de/reference/known-limitations/index.html",
            "<h1>Bekannte Einschränkungen</h1>",
        ),
        ("de/faq/index.html", "<h1>Häufige Fragen</h1>"),
    ] {
        let html = read_deb_html(rel);
        assert!(
            html.contains(expected_heading),
            "{rel} in .deb missing heading {expected_heading}"
        );
    }

    let de_ts = read_deb_html("de/troubleshooting/index.html");
    for kind in ErrorKind::ALL {
        let marker = format!("id=\"{}\"", kind.as_str());
        assert!(
            de_ts.contains(&marker),
            "de/troubleshooting/index.html missing anchor {marker}"
        );
    }
    let ts_toc = extract_page_toc_list(&de_ts, "de/troubleshooting/index.html");
    for kind in ErrorKind::ALL {
        let link_marker = format!("href=\"#{}\"", kind.as_str());
        assert!(
            ts_toc.contains(&link_marker),
            "de/troubleshooting/index.html page-toc-list missing {link_marker}"
        );
    }
    assert!(
        !ts_toc.contains("href=\"#festplatte-oder-cache-voll-kein-speicherplatz-mehr-frei\"")
            && !ts_toc.contains("href=\"#externes-usb-laufwerk-schreibgeschützt-eingebunden\""),
        "de/troubleshooting/index.html page-toc-list must remain H2-only and exclude H3 anchors"
    );
    assert!(
        de_ts.contains("id=\"diagnosing-unexpected-behavior\"")
            && de_ts.contains("id=\"reporting-a-bug\"")
            && de_ts.contains("Diagnose exportieren…")
            && de_ts.contains("Ziel hinzufügen…")
            && de_ts.contains("config.toml")
            && de_ts.contains("Wiederherstellen nach <code>&lt;path&gt;</code> ist nicht sicher möglich. Stattdessen „In neuen Ordner“ wählen.")
            && de_ts.contains("schließen"),
        "de/troubleshooting/index.html missing diagnostics/reporting anchors, UI labels, or standard German ß"
    );

    let de_sched = read_deb_html("de/guides/schedule-and-retention/index.html");
    assert!(
        de_sched.contains("Netzwerkverbindung erforderlich")
            && de_sched.contains("Bei getaktetem Netzwerk überspringen"),
        "de/guides/schedule-and-retention/index.html must match po/de/kestic.po network condition labels"
    );
    let de_restore = read_deb_html("de/guides/restore-files/index.html");
    assert!(
        de_restore.contains("Wählen…"),
        "de/guides/restore-files/index.html must match po/de/kestic.po Choose… translation"
    );
    let de_delete = read_deb_html("de/guides/delete-snapshots/index.html");
    assert!(
        de_delete.contains("Geschätzter freigegebener Platz")
            && de_delete.contains("<aside class=\"page-toc\" aria-label=\"Auf dieser Seite\">")
            && de_delete.contains("<details class=\"page-toc-drawer\" open>")
            && de_delete.contains("<ul class=\"page-toc-list\">"),
        "de/guides/delete-snapshots/index.html must match po/de/kestic.po Estimated space freed label and localized page-toc"
    );

    let de_faq = read_deb_html("de/faq/index.html");
    assert!(
        de_faq.contains("id=\"erfasst-kestic-telemetrie-oder-sendet-daten-ins-internet\"")
            && de_faq.contains(
                "id=\"what-is-the-difference-between-removing-a-backup-and-deleting-snapshots\""
            )
            && de_faq.contains("id=\"how-do-i-keep-kestic-up-to-date\""),
        "de/faq/index.html must preserve telemetry heading and explicit cross-reference anchors"
    );

    let de_new_pc = read_deb_html("de/guides/new-computer/index.html");
    assert!(
        de_new_pc.contains("id=\"adopt-backups-on-a-new-computer\"")
            && de_new_pc.contains("Ziel hinzufügen…"),
        "de/guides/new-computer/index.html missing adopt-backups-on-a-new-computer anchor or Ziel hinzufügen… label"
    );

    let de_limits = read_deb_html("de/reference/known-limitations/index.html");
    assert!(
        de_limits.contains("id=\"append-only-destinations\"")
            && de_limits.contains("forget")
            && de_limits.contains("prune"),
        "de/reference/known-limitations/index.html missing append-only-destinations anchor"
    );

    let de_dest = read_deb_html("de/guides/destinations/index.html");
    assert!(
        de_dest.contains(
            "href=\"../../reference/known-limitations/index.html#append-only-destinations\""
        ) && de_dest.contains("Ziel hinzufügen…"),
        "de/guides/destinations/index.html must link to append-only-destinations and match Ziel hinzufügen… label"
    );

    let de_cert = read_deb_html("de/guides/custom-certificate/index.html");
    assert!(
        de_cert.contains("/usr/local/share/ca-certificates/")
            && de_cert.contains("sudo update-ca-certificates")
            && de_cert.contains("SAN")
            && !de_cert.contains("<ol start=")
            && de_cert.contains("kein eigenes Feld für CA-Zertifikate oder Client-Zertifikate"),
        "de/guides/custom-certificate/index.html missing required certificate guide content"
    );
}

fn strip_non_prose_blocks(html: &str) -> String {
    let no_script = strip_tag_block(html, "<script", "</script>");
    let no_style = strip_tag_block(&no_script, "<style", "</style>");
    let no_pre = strip_tag_block(&no_style, "<pre", "</pre>");
    strip_tag_block(&no_pre, "<code", "</code>")
}

fn extract_visible_prose_text(html: &str) -> String {
    let stripped = strip_non_prose_blocks(html);
    let mut out = String::with_capacity(stripped.len());
    let mut in_tag = false;
    let mut quote: Option<char> = None;
    for ch in stripped.chars() {
        if !in_tag {
            if ch == '<' {
                in_tag = true;
            } else {
                out.push(ch);
            }
        } else if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch == '>' {
            in_tag = false;
        }
    }
    out
}

fn assert_de_ch_anchors_and_links() {
    let ch_ts = read_deb_html("de-ch/troubleshooting/index.html");
    for kind in ErrorKind::ALL {
        let marker = format!("id=\"{}\"", kind.as_str());
        assert!(
            ch_ts.contains(&marker),
            "de-ch/troubleshooting/index.html missing anchor {marker}"
        );
    }
    let ts_toc = extract_page_toc_list(&ch_ts, "de-ch/troubleshooting/index.html");
    for kind in ErrorKind::ALL {
        let link_marker = format!("href=\"#{}\"", kind.as_str());
        assert!(
            ts_toc.contains(&link_marker),
            "de-ch/troubleshooting/index.html page-toc-list missing {link_marker}"
        );
    }
    assert!(
        !ts_toc.contains("href=\"#festplatte-oder-cache-voll-kein-speicherplatz-mehr-frei\"")
            && !ts_toc.contains("href=\"#externes-usb-laufwerk-schreibgeschützt-eingebunden\""),
        "de-ch/troubleshooting/index.html page-toc-list must exclude H3 anchors"
    );
    for explicit in [
        "id=\"diagnosing-unexpected-behavior\"",
        "id=\"reporting-a-bug\"",
        "id=\"common-real-world-issues\"",
    ] {
        assert!(
            ch_ts.contains(explicit),
            "de-ch/troubleshooting/index.html missing explicit anchor {explicit}"
        );
    }
    assert!(
        ch_ts.contains("schliessen")
            && ch_ts.contains("Wiederherstellen nach <code>&lt;path&gt;</code> ist nicht sicher möglich. Stattdessen «In neuen Ordner» wählen.")
            && !ch_ts.contains("schließen"),
        "de-ch/troubleshooting/index.html must contain Swiss German text"
    );

    let ch_new_pc = read_deb_html("de-ch/guides/new-computer/index.html");
    for explicit in [
        "id=\"adopt-backups-on-a-new-computer\"",
        "id=\"terminal-use-alongside-kestic\"",
        "id=\"emergency-access-without-kestic\"",
    ] {
        assert!(
            ch_new_pc.contains(explicit),
            "de-ch/guides/new-computer/index.html missing anchor {explicit}"
        );
    }

    let ch_limits = read_deb_html("de-ch/reference/known-limitations/index.html");
    assert!(
        ch_limits.contains("id=\"append-only-destinations\""),
        "de-ch/reference/known-limitations/index.html missing #append-only-destinations anchor"
    );
    let ch_faq = read_deb_html("de-ch/faq/index.html");
    assert!(
        ch_faq.contains(
            "id=\"what-is-the-difference-between-removing-a-backup-and-deleting-snapshots\""
        ) && ch_faq.contains("id=\"how-do-i-keep-kestic-up-to-date\""),
        "de-ch/faq/index.html missing shared explicit anchors"
    );

    let en_index = read_deb_html("index.html");
    let de_index = read_deb_html("de/index.html");
    let ch_index = read_deb_html("de-ch/index.html");
    assert!(
        en_index.contains("href=\"de/index.html\"")
            && en_index.contains("href=\"de-ch/index.html\"")
            && en_index.contains("DE-CH")
            && de_index.contains("href=\"../index.html\"")
            && de_index.contains("href=\"../de-ch/index.html\"")
            && ch_index.contains("href=\"../index.html\"")
            && ch_index.contains("href=\"../de/index.html\"")
            && ch_index.contains("«Grundbegriffe»")
            && ch_index.contains("regelmässige"),
        "offline EN/DE/DE-CH index pages must link across all three locales and use Swiss orthography"
    );

    let ch_dest = read_deb_html("de-ch/guides/destinations/index.html");
    let en_dest = read_deb_html("guides/destinations/index.html");
    let de_dest = read_deb_html("de/guides/destinations/index.html");
    assert!(
        ch_dest.contains("href=\"../../../guides/destinations/index.html\"")
            && ch_dest.contains("href=\"../../../de/guides/destinations/index.html\"")
            && ch_dest.contains(
                "href=\"../../reference/known-limitations/index.html#append-only-destinations\""
            )
            && en_dest.contains("href=\"../../de-ch/guides/destinations/index.html\"")
            && de_dest.contains("href=\"../../../de-ch/guides/destinations/index.html\""),
        "nested pages must have working relative EN/DE/DE-CH switcher and known-limitations links"
    );
}

/// AC-M9-389-3 (b) & #651: all 13 Swiss German handbook chapters are bundled under
/// `/usr/share/doc/kestic/html/de-ch/` with Swiss German orthography (`ss`, `«…»`), all 21
/// shared explicit `<h2 id=…>` anchors intact, and working `EN | DE | DE-CH` switcher links.
#[test]
fn ac_m9_389_3_swiss_german_handbook_in_deb() {
    let de_ch_pages = [
        ("index.html", "<h1>Kestic-Handbuch</h1>"),
        ("explanation/concepts/index.html", "<h1>Grundbegriffe</h1>"),
        (
            "guides/first-backup/index.html",
            "<h1>Erstes Backup anlegen</h1>",
        ),
        (
            "guides/restore-files/index.html",
            "<h1>Dateien wiederherstellen</h1>",
        ),
        (
            "guides/new-computer/index.html",
            "<h1>Auf neuen Computer umziehen",
        ),
        ("guides/destinations/index.html", "<h1>Ziele</h1>"),
        (
            "guides/exclude-rules/index.html",
            "<h1>Ausschluss-Regeln</h1>",
        ),
        (
            "guides/schedule-and-retention/index.html",
            "<h1>Zeitplan und Aufbewahrung</h1>",
        ),
        (
            "guides/delete-snapshots/index.html",
            "<h1>Snapshots löschen</h1>",
        ),
        (
            "guides/custom-certificate/index.html",
            "<h1>Eigener Server mit eigenem Zertifikat</h1>",
        ),
        ("troubleshooting/index.html", "<h1>Fehlerbehebung</h1>"),
        (
            "reference/known-limitations/index.html",
            "<h1>Bekannte Einschränkungen</h1>",
        ),
        ("faq/index.html", "<h1>Häufige Fragen</h1>"),
    ];
    for (suffix, expected_heading) in de_ch_pages {
        let de_rel = format!("de/{suffix}");
        let ch_rel = format!("de-ch/{suffix}");
        let de_html = read_deb_html(&de_rel);
        let ch_html = read_deb_html(&ch_rel);
        assert!(
            ch_html.contains("<html lang=\"de-CH\">") && ch_html.contains(expected_heading),
            "{ch_rel} missing lang=\"de-CH\" or heading {expected_heading}"
        );
        let ch_body = strip_non_prose_blocks(&ch_html);
        let ch_prose = extract_visible_prose_text(&ch_html);
        assert!(
            !ch_prose.contains('ß') && !ch_prose.contains('„') && !ch_prose.contains('“'),
            "{ch_rel} must use Swiss German orthography without ß or „/“ in prose"
        );
        let de_ids: BTreeSet<String> = collect_html_ids(&strip_non_prose_blocks(&de_html))
            .into_iter()
            .collect();
        let ch_ids: BTreeSet<String> = collect_html_ids(&ch_body).into_iter().collect();
        assert_eq!(
            ch_ids, de_ids,
            "{ch_rel} must preserve all HTML IDs identically to {de_rel}"
        );
    }

    assert_de_ch_anchors_and_links();
}
