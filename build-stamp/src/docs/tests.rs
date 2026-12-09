// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: BSD-2-Clause

//! Tests for the single Markdown documentation source and offline HTML renderer
//! (`AC-M6-13-1`, `AC-M6-13-2`, `AC-M6-13-5`, `AC-M6-13-7`).

use super::{load_docs, render_offline_html};
use kestic_i18n::codes::ErrorKind;
use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn docs_root() -> PathBuf {
    repo_root().join("site/src/content/docs")
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("kestic-docs-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// AC-M6-13-1 (a), (b): handbook Markdown lives in `site/src/content/docs/`, builds cleanly,
/// and fails when an internal `.md` link or `#anchor` target does not exist.
#[test]
fn ac_m6_13_1_docs_source_and_link_check() {
    let root = docs_root();
    assert!(
        root.is_dir(),
        "(a) single Markdown source directory must exist at {}",
        root.display()
    );
    let pages = load_docs(&root).expect("(a) handbook Markdown must load without errors");
    assert!(
        !pages.is_empty(),
        "(a) handbook must contain Markdown pages"
    );

    let out = TempDir::new("render");
    let rendered = render_offline_html(&root, out.path(), "body { color: #111; }")
        .expect("(a) offline HTML render must succeed");
    assert!(
        rendered.iter().any(|p| p.ends_with("index.html")),
        "(a) rendered output must include index.html"
    );
    assert!(
        rendered.iter().any(|p| p.ends_with("docs.css")),
        "(a) rendered output must include docs.css"
    );

    // (b) Dead internal link must fail the build.
    let broken_src = TempDir::new("broken-link");
    fs::write(
        broken_src.path().join("index.md"),
        "---\ntitle: Home\ndescription: Test\nsection: overview\norder: 1\n---\n\nSee [Missing](./does-not-exist.md).\n",
    )
    .expect("write broken index.md");
    let err = load_docs(broken_src.path()).expect_err("(b) dead internal .md link must fail");
    assert!(
        err.contains("does-not-exist.md"),
        "(b) error must name the dead link, got: {err}"
    );

    // (b) Dead internal anchor must fail the build.
    let broken_anchor = TempDir::new("broken-anchor");
    fs::write(
        broken_anchor.path().join("index.md"),
        "---\ntitle: Home\ndescription: Test\nsection: overview\norder: 1\n---\n\nSee [Missing](#no-such-anchor).\n",
    )
    .expect("write broken anchor index.md");
    let err = load_docs(broken_anchor.path()).expect_err("(b) dead internal #anchor must fail");
    assert!(
        err.contains("no-such-anchor"),
        "(b) error must name the dead anchor, got: {err}"
    );

    // (b) Empty link URL must fail the build.
    let empty_link = TempDir::new("empty-link");
    fs::write(
        empty_link.path().join("index.md"),
        "---\ntitle: Home\ndescription: Test\nsection: overview\norder: 1\n---\n\nSee [Empty]().\n",
    )
    .expect("write empty link index.md");
    let err = load_docs(empty_link.path()).expect_err("(b) empty link URL must fail");
    assert!(
        err.contains("empty link URL"),
        "(b) error must report empty link URL, got: {err}"
    );
}

/// AC-M6-13-2 (a)–(h) plus Diátaxis Explanation & FAQ: all required chapters exist, and
/// Troubleshooting has a stable anchor for every `ErrorKind` variant (AC-M6-11-1).
#[test]
fn ac_m6_13_2_all_chapters_and_error_kind_anchors_present() {
    let pages = load_docs(&docs_root()).expect("load handbook docs");

    let required_slugs = [
        ("explanation/concepts", "Diataxis explanation"),
        ("guides/first-backup", "(a) first backup"),
        ("guides/restore-files", "(b) restore files"),
        ("guides/new-computer", "(c) new computer & recovery kit"),
        ("guides/destinations", "(d) destinations"),
        ("guides/exclude-rules", "(e) exclude rules"),
        (
            "guides/schedule-and-retention",
            "(f) schedule and retention",
        ),
        ("troubleshooting", "(g) troubleshooting"),
        (
            "guides/custom-certificate",
            "(h) own server with own certificate",
        ),
        ("reference/known-limitations", "known limitations"),
        ("faq", "FAQ"),
    ];
    for (slug, label) in required_slugs {
        assert!(
            pages.iter().any(|p| p.slug == slug),
            "missing handbook page {slug} ({label})"
        );
    }

    let troubleshooting = pages
        .iter()
        .find(|p| p.slug == "troubleshooting")
        .expect("troubleshooting page");
    for kind in ErrorKind::ALL {
        let anchor = kind.as_str();
        assert!(
            troubleshooting.anchors.iter().any(|a| a == anchor),
            "(g) troubleshooting page missing anchor #{anchor} for ErrorKind::{kind:?}"
        );
    }
}

/// AC-M6-13-5 (a), (b): own-certificate guide explains system-wide installation via
/// `/usr/local/share/ca-certificates/` and `sudo update-ca-certificates`, and states that
/// Kestic has no per-destination CA or client certificate field in the MVP.
#[test]
fn ac_m6_13_5_custom_certificate_guide_content() {
    let pages = load_docs(&docs_root()).expect("load handbook docs");
    let cert_page = pages
        .iter()
        .find(|p| p.slug == "guides/custom-certificate")
        .expect("custom-certificate page");

    assert!(
        cert_page.body.contains("/usr/local/share/ca-certificates/")
            && cert_page.body.contains("sudo update-ca-certificates"),
        "(a) custom-certificate guide must explain /usr/local/share/ca-certificates/ and sudo update-ca-certificates"
    );
    assert!(
        cert_page.body.contains(
            "does not have a separate field for per-destination CA certificates or client certificates"
        ),
        "(b) custom-certificate guide must state that Kestic has no per-destination CA or client certificate field"
    );
}

/// AC-M6-13-7 (a), (b): Known limitations documents that append-only / immutable destinations are
/// unsupported because retention and maintenance run `forget` and `prune`, and the Destinations
/// guide links to it.
#[test]
fn ac_m6_13_7_known_limitations_and_destinations_link() {
    let pages = load_docs(&docs_root()).expect("load handbook docs");
    let limits = pages
        .iter()
        .find(|p| p.slug == "reference/known-limitations")
        .expect("known-limitations page");

    assert!(
        limits.body.contains("append-only")
            && limits.body.contains("forget")
            && limits.body.contains("prune"),
        "(a) known-limitations must explain append-only destinations and forget/prune"
    );

    let destinations = pages
        .iter()
        .find(|p| p.slug == "guides/destinations")
        .expect("destinations page");
    assert!(
        destinations.body.contains("known-limitations.md"),
        "(b) destinations guide must link to known-limitations.md"
    );
}

/// Collects all `id="..."` attribute values from an HTML document.
fn collect_html_ids(html: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut offset = 0;
    while let Some(pos) = html[offset..].find("id=\"") {
        let abs = offset + pos;
        let boundary_ok = abs == 0 || html.as_bytes()[abs - 1].is_ascii_whitespace();
        let after = &html[abs + 4..];
        if let Some(end) = after.find('"') {
            if boundary_ok {
                ids.push(after[..end].to_owned());
            }
            offset = abs + 4 + end + 1;
        } else {
            break;
        }
    }
    ids
}

/// Issue #543 (§2.1, §2.4, §2.5, §2.6): offline HTML has non-duplicated overview `<title>`,
/// zero empty `<a id=...>` anchors or duplicate `id` attributes, heading-level anchors for every
/// `ErrorKind::ALL` and `#append-only-destinations`, a visible `CC-BY-SA-4.0` footer, and a
/// collapsible responsive sidebar drawer.
#[test]
fn issue_543_offline_html_structure_a11y_and_footer() {
    let css =
        fs::read_to_string(repo_root().join("site/src/styles/docs.css")).expect("read docs.css");
    let out = TempDir::new("issue-543-html");
    let rendered =
        render_offline_html(&docs_root(), out.path(), &css).expect("render offline html");

    let index_html = fs::read_to_string(out.path().join("index.html")).expect("read index.html");
    assert!(
        index_html.contains("<title>Kestic Handbook</title>"),
        "overview index.html must use <title>Kestic Handbook</title>"
    );
    assert!(
        !index_html.contains("Kestic Handbook — Kestic Handbook"),
        "overview index.html must not duplicate Kestic Handbook in <title>"
    );

    let first_backup_html = fs::read_to_string(out.path().join("guides/first-backup/index.html"))
        .expect("read guides/first-backup/index.html");
    assert!(
        first_backup_html.contains("<title>Set up your first backup — Kestic Handbook</title>"),
        "subpage must keep '<Title> — Kestic Handbook' <title>"
    );

    for file in rendered
        .iter()
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("html"))
    {
        let html = fs::read_to_string(file).expect("read rendered html");
        assert!(
            !html.contains("<p><a id="),
            "{}: must not emit empty <p><a id=...></a></p> anchors",
            file.display()
        );
        assert!(
            !html.contains("<a id=\""),
            "{}: must attach IDs directly to headings instead of empty <a id=...>",
            file.display()
        );

        let ids = collect_html_ids(&html);
        let mut seen = std::collections::HashSet::new();
        for id in ids {
            assert!(
                seen.insert(id.clone()),
                "{}: duplicate HTML id=\"{id}\"",
                file.display()
            );
        }

        assert!(
            html.contains("<footer class=\"docs-footer\"")
                && html.contains("CC-BY-SA-4.0")
                && html.contains("https://github.com/Swissbite/kestic"),
            "{}: must include visible CC-BY-SA-4.0 + GitHub footer",
            file.display()
        );
        assert!(
            html.contains("<details class=\"sidebar-drawer\" open>")
                && html.contains("<summary class=\"sidebar-toggle\">"),
            "{}: must include responsive sidebar drawer markup",
            file.display()
        );
    }

    let troubleshooting_html = fs::read_to_string(out.path().join("troubleshooting/index.html"))
        .expect("read troubleshooting/index.html");
    for kind in ErrorKind::ALL {
        let heading_marker = format!("<h2 id=\"{}\">", kind.as_str());
        assert!(
            troubleshooting_html.contains(&heading_marker),
            "troubleshooting/index.html must attach id directly to <h2>: missing {heading_marker}"
        );
    }

    let limits_html = fs::read_to_string(out.path().join("reference/known-limitations/index.html"))
        .expect("read known-limitations/index.html");
    assert!(
        limits_html.contains("<h2 id=\"append-only-destinations\">"),
        "known-limitations/index.html must attach append-only-destinations directly to <h2>"
    );
}

/// Issue #543 (§2.3, §4): custom-certificate renders all 4 steps in a single unbroken `<ol>`
/// (no `<ol start=`) and mentions SAN and that no restart is required.
#[test]
fn issue_543_custom_certificate_single_ol() {
    let css =
        fs::read_to_string(repo_root().join("site/src/styles/docs.css")).expect("read docs.css");
    let out = TempDir::new("issue-543-cert");
    render_offline_html(&docs_root(), out.path(), &css).expect("render offline html");

    let cert_html = fs::read_to_string(out.path().join("guides/custom-certificate/index.html"))
        .expect("read custom-certificate/index.html");
    assert_eq!(
        cert_html.matches("<ol>").count(),
        1,
        "custom-certificate steps must render as a single <ol>"
    );
    assert!(
        !cert_html.contains("<ol start="),
        "custom-certificate must not split the numbered list with <ol start=...>"
    );

    let cert_md = fs::read_to_string(docs_root().join("guides/custom-certificate.md"))
        .expect("read custom-certificate.md");
    assert!(
        cert_md.contains("Subject Alternative Name") && cert_md.contains("SAN"),
        "custom-certificate.md must mention the Subject Alternative Name (SAN) requirement"
    );
    assert!(
        cert_md.to_ascii_lowercase().contains("restart"),
        "custom-certificate.md must clarify that no Kestic restart is needed"
    );
}

/// Issue #543 (§1.1, §1.5, §1.6, §2.6, §4): troubleshooting factual fixes, in-page TOC,
/// bug tracker link, and real-world pitfalls.
#[test]
fn issue_543_troubleshooting_factual_and_toc_checks() {
    let md = fs::read_to_string(docs_root().join("troubleshooting/index.md"))
        .expect("read troubleshooting/index.md");
    let css =
        fs::read_to_string(repo_root().join("site/src/styles/docs.css")).expect("read docs.css");
    let out = TempDir::new("issue-543-ts");
    render_offline_html(&docs_root(), out.path(), &css).expect("render offline html");
    let html = fs::read_to_string(out.path().join("troubleshooting/index.html"))
        .expect("read troubleshooting/index.html");

    // Rendered sidebar sub-navigation links to every ErrorKind anchor (replacing manual Quick jump).
    let toc_start = html
        .find("<ul class=\"sidebar-toc\">")
        .expect("troubleshooting/index.html must render <ul class=\"sidebar-toc\">");
    let toc_end = html[toc_start..]
        .find("</ul>")
        .map(|i| toc_start + i)
        .expect("closing </ul> for sidebar-toc");
    let toc_html = &html[toc_start..toc_end];
    for kind in ErrorKind::ALL {
        let toc_link = format!("href=\"#{}\"", kind.as_str());
        assert!(
            toc_html.contains(&toc_link),
            "troubleshooting/index.html sidebar-toc missing link {toc_link}"
        );
    }

    // wrong_password must not recommend "Back up now anyway" or pasting the recovery passphrase
    // into Update Saved Password… to rotate via Change Repository Password… (which hits
    // RemovalRefused).
    let wp_start = md
        .find("id=\"wrong_password\"")
        .expect("wrong_password section");
    let wp_end = md[wp_start..]
        .find("id=\"repo_missing\"")
        .map(|i| wp_start + i)
        .expect("repo_missing section");
    let wp_section = &md[wp_start..wp_end];
    assert!(
        wp_section.contains("Update Saved Password…"),
        "wrong_password must direct users to Update Saved Password…"
    );
    assert!(
        !wp_section.contains("use **Back up now anyway**")
            && !wp_section.contains("Back up now anyway"),
        "wrong_password must not recommend 'Back up now anyway' for a wrong password"
    );
    assert!(
        !wp_section.contains("paste the recovery passphrase into **Update Saved Password…**"),
        "wrong_password must not instruct pasting recovery passphrase into Update Saved Password…"
    );

    // locked must use the real UI action labels (Release Lock… / Unlock…), not Unlock repository…
    let locked_start = md.find("id=\"locked\"").expect("locked section");
    let locked_end = md[locked_start..]
        .find("id=\"destination_unreachable\"")
        .map(|i| locked_start + i)
        .expect("destination_unreachable section");
    let locked_section = &md[locked_start..locked_end];
    assert!(
        locked_section.contains("Release Lock…") && locked_section.contains("Unlock…"),
        "locked section must name Release Lock… and Unlock…"
    );
    assert!(
        !md.contains("Unlock repository…"),
        "troubleshooting/index.md must not reference nonexistent 'Unlock repository…'"
    );

    // journalctl command must use the real syslog identifier `kestic`, not `kestic-daemon`.
    assert!(
        !md.contains("-t kestic-daemon"),
        "troubleshooting/index.md must not use nonexistent syslog tag '-t kestic-daemon'"
    );
    assert!(
        md.contains("journalctl --user -t kestic"),
        "troubleshooting/index.md must use 'journalctl --user -t kestic'"
    );

    // restic_unavailable must separate error messages from resolution list.
    let ru_start = html
        .find("<h2 id=\"restic_unavailable\">")
        .expect("restic_unavailable heading");
    let ru_end = html[ru_start..]
        .find("<h2 id=\"host_key_unknown\">")
        .map(|i| ru_start + i)
        .expect("host_key_unknown heading");
    let ru_html = &html[ru_start..ru_end];
    assert!(
        ru_html.matches("<ul>").count() >= 2,
        "restic_unavailable must separate Messages list from What to do list, got:\n{ru_html}"
    );

    // host_key_changed mentions ssh-keygen -R.
    assert!(
        md.contains("ssh-keygen -R"),
        "host_key_changed must mention ssh-keygen -R"
    );

    // reporting-a-bug contains GitHub issues link and Export Diagnostics…
    assert!(
        md.contains("https://github.com/Swissbite/kestic/issues"),
        "troubleshooting/index.md must link to GitHub issue tracker"
    );
    assert!(
        md.contains("Export Diagnostics…"),
        "troubleshooting/index.md must keep exact string Export Diagnostics…"
    );
}

/// Issue #543 (§3.2, §3.3, §3.4): zero developer jargon "MVP", consistent US English, and no
/// forbidden glossary terms across all handbook Markdown files.
#[test]
fn issue_543_terminology_and_no_mvp_jargon() {
    let pages = load_docs(&docs_root()).expect("load handbook docs");
    for page in &pages {
        let full = format!("{}\n{}\n{}", page.title, page.description, page.body);
        assert!(
            !full
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|w| w == "MVP"),
            "{}: contains developer jargon 'MVP'",
            page.rel_md_path.display()
        );
        for british in ["organised", "unrecognised", "initialise", "clean up is"] {
            assert!(
                !full.to_ascii_lowercase().contains(british),
                "{}: contains inconsistent wording '{british}'",
                page.rel_md_path.display()
            );
        }
        assert!(
            !full.to_ascii_lowercase().contains("advanced mode"),
            "{}: contains forbidden glossary term 'Advanced mode'",
            page.rel_md_path.display()
        );
    }
}

/// Issue #543 (§1.2, §1.3, §1.4, §4, §5.3): factual fixes and M7 features documented across
/// handbook pages.
#[test]
fn issue_543_m7_features_and_factual_fixes() {
    let excludes = fs::read_to_string(docs_root().join("guides/exclude-rules.md"))
        .expect("read exclude-rules.md");
    assert!(
        excludes.contains("https://restic.readthedocs.io/"),
        "exclude-rules.md must link to restic exclude documentation"
    );
    assert!(
        excludes.contains("cannot") && excludes.contains('!'),
        "exclude-rules.md must warn that ! cannot re-include files inside an excluded parent folder"
    );

    let new_pc = fs::read_to_string(docs_root().join("guides/new-computer.md"))
        .expect("read new-computer.md");
    assert!(
        new_pc.contains("Copy Shell Environment"),
        "new-computer.md must document Copy Shell Environment separately"
    );
    assert!(
        new_pc.contains("Change Repository Password…"),
        "new-computer.md must document Change Repository Password…"
    );
    assert!(
        new_pc.contains("Save to Removable Media…"),
        "new-computer.md must document Save to Removable Media…"
    );

    let delete_guide = fs::read_to_string(docs_root().join("guides/delete-snapshots.md"))
        .expect("read delete-snapshots.md");
    assert!(
        delete_guide.contains("Delete Permanently"),
        "delete-snapshots.md must document Delete Snapshots… / Delete Permanently"
    );

    let sched = fs::read_to_string(docs_root().join("guides/schedule-and-retention.md"))
        .expect("read schedule-and-retention.md");
    assert!(
        sched.contains("1")
            && sched.contains("23")
            && sched.to_ascii_lowercase().contains("hourly"),
        "schedule-and-retention.md must document hourly (1–23 hours) schedules"
    );

    let destinations = fs::read_to_string(docs_root().join("guides/destinations.md"))
        .expect("read destinations.md");
    assert!(
        destinations.contains("Test Connection") && destinations.contains("Expert Mode"),
        "destinations.md must describe default Test Connection auto-detection and note Expert Mode for explicit repository mode"
    );
    assert!(
        new_pc.contains("Test Connection") && new_pc.contains("Expert Mode"),
        "new-computer.md must describe default Test Connection auto-detection and note Expert Mode for explicit repository mode"
    );

    let limits = fs::read_to_string(docs_root().join("reference/known-limitations.md"))
        .expect("read known-limitations.md");
    assert!(
        limits.contains("Copy Shell Environment")
            && limits.contains("https://github.com/Swissbite/kestic/issues"),
        "known-limitations.md must include welcoming Shell Environment + GitHub feature-request note"
    );
}

/// Issue #543 (§2.2, §2.6): docs.css includes blockquote callout styling, keyboard focus styles,
/// light/dark fallback variables without relying solely on light-dark(), footer styling, and
/// narrow-viewport sidebar rules that keep collapsed drawers reopenable on desktop.
#[test]
fn issue_543_docs_css_a11y_and_fallbacks() {
    let css =
        fs::read_to_string(repo_root().join("site/src/styles/docs.css")).expect("read docs.css");
    assert!(
        css.contains(".content blockquote"),
        "docs.css must style blockquote callouts"
    );
    assert!(
        css.contains(":focus-visible"),
        "docs.css must define :focus-visible keyboard focus styles"
    );
    assert!(
        css.contains("@media (prefers-color-scheme: dark)"),
        "docs.css must provide @media (prefers-color-scheme: dark) fallback colors"
    );
    assert!(
        css.contains(".docs-footer"),
        "docs.css must style the visible license footer"
    );
    assert!(
        css.contains(".sidebar-drawer[open] > .sidebar-toggle")
            && css.contains("@media (max-width: 820px)"),
        "docs.css must hide the desktop toggle only when the drawer is open and style <= 820px"
    );

    let docs_links = fs::read_to_string(repo_root().join("site/src/integrations/docs-links.ts"))
        .expect("read docs-links.ts");
    assert!(
        !docs_links.contains("split(\"\\n---\\n\", 2)"),
        "docs-links.ts must not truncate bodies at horizontal rules via split(..., 2)"
    );
    assert!(
        docs_links.contains("anchor === \"\""),
        "docs-links.ts must reject empty # fragments in internal links"
    );
}

/// Issue #543 (AC-M6-13-1): heading slugifier matches Astro's `github-slugger@2.0.0`,
/// deduplicates repeated headings with `-1`, and rejects collisions with `<main id="main">`.
#[test]
fn issue_543_slug_parity_duplicate_ids_and_main_collision() {
    // Punctuated headings preserve double-hyphen spacing like github-slugger@2.0.0.
    let parity_src = TempDir::new("slug-parity");
    fs::write(
        parity_src.path().join("index.md"),
        "---\ntitle: Home\ndescription: Test\nsection: overview\norder: 1\n---\n\n\
         ## External Drive / USB\n\n\
         See [USB](#external-drive--usb).\n",
    )
    .expect("write parity index.md");
    let pages = load_docs(parity_src.path()).expect("github-slugger double-hyphen anchor passes");
    assert!(
        pages[0].anchors.iter().any(|a| a == "external-drive--usb"),
        "slugifier must produce external-drive--usb matching github-slugger@2.0.0"
    );

    let bad_slug_src = TempDir::new("slug-mismatch");
    fs::write(
        bad_slug_src.path().join("index.md"),
        "---\ntitle: Home\ndescription: Test\nsection: overview\norder: 1\n---\n\n\
         ## External Drive / USB\n\n\
         See [USB](#external-drive-usb).\n",
    )
    .expect("write bad slug index.md");
    load_docs(bad_slug_src.path())
        .expect_err("single-hyphen #external-drive-usb must fail so it cannot diverge from Astro");

    // Duplicate headings render distinct IDs (steps, steps-1).
    let dup_src = TempDir::new("dup-headings");
    fs::write(
        dup_src.path().join("index.md"),
        "---\ntitle: Home\ndescription: Test\nsection: overview\norder: 1\n---\n\n\
         ## Steps\n\nFirst.\n\n## Steps\n\nSecond.\n\nSee [Two](#steps-1).\n",
    )
    .expect("write dup index.md");
    let dup_out = TempDir::new("dup-headings-out");
    render_offline_html(dup_src.path(), dup_out.path(), "").expect("render duplicate headings");
    let dup_html = fs::read_to_string(dup_out.path().join("index.html")).expect("read dup html");
    assert!(
        dup_html.contains("<h2 id=\"steps\">") && dup_html.contains("<h2 id=\"steps-1\">"),
        "duplicate headings must render distinct ids steps and steps-1, got:\n{dup_html}"
    );
    let ids = collect_html_ids(&dup_html);
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!(
        ids.len(),
        unique.len(),
        "rendered HTML must have no duplicate ids"
    );

    // Inline HTML id inside a heading reserves the id in both collect_anchors and rendering.
    let inline_src = TempDir::new("inline-html-heading-id");
    fs::write(
        inline_src.path().join("index.md"),
        "---\ntitle: Home\ndescription: Test\nsection: overview\norder: 1\n---\n\n\
         ## Intro <span id=\"foo\">bar</span>\n\n## Foo\n\nSee [Second](#foo-1).\n",
    )
    .expect("write inline-html index.md");
    let inline_out = TempDir::new("inline-html-heading-id-out");
    render_offline_html(inline_src.path(), inline_out.path(), "")
        .expect("render heading with inline HTML id");
    let inline_html =
        fs::read_to_string(inline_out.path().join("index.html")).expect("read inline html");
    assert!(
        inline_html.contains("<h2 id=\"foo-1\">"),
        "heading following inline HTML id=\"foo\" must render id=\"foo-1\", got:\n{inline_html}"
    );
    let inline_ids = collect_html_ids(&inline_html);
    let inline_unique: std::collections::HashSet<_> = inline_ids.iter().collect();
    assert_eq!(
        inline_ids.len(),
        inline_unique.len(),
        "rendered HTML with inline heading id must have no duplicate ids"
    );

    // Heading colliding with `<main id="main">` is rejected.
    let main_src = TempDir::new("main-collision");
    fs::write(
        main_src.path().join("index.md"),
        "---\ntitle: Home\ndescription: Test\nsection: overview\norder: 1\n---\n\n## Main\n",
    )
    .expect("write main collision index.md");
    let err = load_docs(main_src.path()).expect_err("## Main must be rejected");
    assert!(
        err.contains("main"),
        "collision error must name reserved id 'main', got: {err}"
    );
}

/// Issue #553 (§1.1): zero occurrences of wooden `secret-free` wording across all handbook pages.
#[test]
fn issue_553_plain_language_and_structure_checks() {
    let pages = load_docs(&docs_root()).expect("load handbook docs");
    for page in &pages {
        let full = format!("{}\n{}\n{}", page.title, page.description, page.body);
        assert!(
            !full.to_ascii_lowercase().contains("secret-free"),
            "{}: must not use wooden 'secret-free' wording",
            page.rel_md_path.display()
        );
    }
}

/// Issue #553 (§1.2, AC-M6-01-1): `guides/first-backup.md` matches the 5-step wizard 1:1,
/// keeps restic check unnumbered under Before you start, and bridges the 5 steps in the intro.
#[test]
fn issue_553_first_backup_matches_five_step_wizard() {
    let pages = load_docs(&docs_root()).expect("load handbook docs");
    let first = pages
        .iter()
        .find(|p| p.slug == "guides/first-backup")
        .expect("guides/first-backup page");

    let numbered_h2: Vec<&str> = first
        .headings
        .iter()
        .map(|h| h.text.as_str())
        .filter(|t| t.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .collect();
    assert_eq!(
        numbered_h2.len(),
        5,
        "first-backup.md must have exactly 5 numbered wizard H2 steps, got: {numbered_h2:?}"
    );
    for (idx, title) in numbered_h2.iter().enumerate() {
        let expected_prefix = format!("{}. ", idx + 1);
        assert!(
            title.starts_with(&expected_prefix),
            "wizard step {} must start with '{expected_prefix}', got '{title}'",
            idx + 1
        );
    }
    assert!(
        !numbered_h2[0].to_ascii_lowercase().contains("restic"),
        "step 1 must be choosing what to back up, not checking restic: {:?}",
        numbered_h2[0]
    );
    assert!(
        first.body.contains("Before you start") && first.body.to_ascii_lowercase().contains("five"),
        "first-backup.md must have an unnumbered Before you start section and introduce the five steps"
    );
}

/// Issue #553 (§1.3, §1.4): `guides/delete-snapshots.md` is split out right after
/// `schedule-and-retention.md`, linked from `index.md`, `schedule-and-retention.md`, and `faq.md`,
/// while `restore-files.md` stays focused on browsing/restoring without the duplicated callout.
#[test]
fn issue_553_delete_snapshots_split_and_faq_single_source() {
    let pages = load_docs(&docs_root()).expect("load handbook docs");
    let guide_slugs: Vec<&str> = pages
        .iter()
        .filter(|p| p.section == "guides")
        .map(|p| p.slug.as_str())
        .collect();
    let sched_pos = guide_slugs
        .iter()
        .position(|s| *s == "guides/schedule-and-retention")
        .expect("schedule-and-retention in guides");
    let delete_pos = guide_slugs
        .iter()
        .position(|s| *s == "guides/delete-snapshots")
        .expect("delete-snapshots in guides");
    assert_eq!(
        delete_pos,
        sched_pos + 1,
        "delete-snapshots must be ordered immediately after schedule-and-retention, got: {guide_slugs:?}"
    );

    let index_md = fs::read_to_string(docs_root().join("index.md")).expect("read index.md");
    assert!(
        index_md.contains("./guides/delete-snapshots.md"),
        "index.md must list ./guides/delete-snapshots.md"
    );

    let sched_md = fs::read_to_string(docs_root().join("guides/schedule-and-retention.md"))
        .expect("read schedule-and-retention.md");
    assert!(
        sched_md.contains("./delete-snapshots.md"),
        "schedule-and-retention.md must link to ./delete-snapshots.md"
    );

    let restore_md = fs::read_to_string(docs_root().join("guides/restore-files.md"))
        .expect("read restore-files.md");
    assert!(
        !restore_md.contains("Delete snapshots permanently")
            && !restore_md.contains("Removing a backup vs. deleting snapshots"),
        "restore-files.md must not duplicate Delete snapshots permanently or the removing-vs-deleting callout"
    );

    let delete_md = fs::read_to_string(docs_root().join("guides/delete-snapshots.md"))
        .expect("read delete-snapshots.md");
    assert!(
        delete_md.contains("kestic:<backup-id>")
            && delete_md.contains("Copy Shell Environment")
            && delete_md.contains("restic forget")
            && delete_md.contains("--prune"),
        "delete-snapshots.md must explain kestic:<backup-id> scope and Copy Shell Environment fallback"
    );
    assert!(
        delete_md.contains(
            "../faq.md#what-is-the-difference-between-removing-a-backup-and-deleting-snapshots"
        ),
        "delete-snapshots.md must link to faq.md#what-is-the-difference-between-removing-a-backup-and-deleting-snapshots"
    );

    let faq_md = fs::read_to_string(docs_root().join("faq.md")).expect("read faq.md");
    assert!(
        faq_md.contains("./guides/delete-snapshots.md")
            && faq_md.contains("Remove from Kestic…")
            && faq_md.contains("Delete Permanently"),
        "faq.md must be the single source of truth for removing a backup vs. deleting snapshots and link to ./guides/delete-snapshots.md"
    );
}

/// Issue #553 (§1.5): `guides/exclude-rules.md` documents additive combination, exact
/// `--exclude-file` order, independent CLI flags, folder-vs-`!` behavior, and demotes the `!`
/// negation trap to `###`.
#[test]
fn issue_553_exclude_rules_order_and_subsection() {
    let pages = load_docs(&docs_root()).expect("load handbook docs");
    let excludes = pages
        .iter()
        .find(|p| p.slug == "guides/exclude-rules")
        .expect("guides/exclude-rules page");
    let md = &excludes.body;

    assert!(
        md.contains(
            "**Exclude These Folders**, **Templates**, and **Expert Rules** are **combined**"
        ),
        "exclude-rules.md must explicitly state Exclude These Folders, Templates, and Expert Rules are combined"
    );

    let order_start = md
        .find("## How Kestic combines and orders exclude rules")
        .expect("exclude-rules.md must have rule-order section");
    let order_end = md[order_start..]
        .find("## Expert rules and concrete pattern examples")
        .map(|i| order_start + i)
        .expect("exclude-rules.md must have expert-rules section");
    let order_section = &md[order_start..order_end];

    let folders_pos = order_section
        .find("1. **Exclude These Folders**")
        .expect("step 1: Exclude These Folders");
    let trash_pos = order_section
        .find("2. **Exclude trash folders**")
        .expect("step 2: Exclude trash folders");
    let expert_pos = order_section
        .find("3. **Expert Rules**")
        .expect("step 3: Expert Rules");
    let auto_pos = order_section
        .find("4. **Automatic own-repository protection**")
        .expect("step 4: Automatic own-repository protection");
    assert!(
        folders_pos < trash_pos && trash_pos < expert_pos && expert_pos < auto_pos,
        "exclude-rules.md must document exact --exclude-file order 1..4"
    );
    assert!(
        order_section.contains("`folder/*`") && order_section.contains("`!folder/keep`"),
        "exclude-rules.md must explain replacing an excluded folder with folder/* + !folder/keep in Expert Rules"
    );
    assert!(
        order_section.contains("cannot be undone by `!`"),
        "exclude-rules.md must state independent CLI flags cannot be undone by !"
    );
    for needle in [
        "--exclude-file",
        "--exclude-caches",
        "--one-file-system",
        "--exclude-larger-than",
        "--exclude-if-present",
    ] {
        assert!(
            order_section.contains(needle),
            "exclude-rules.md order section must mention {needle}"
        );
    }
    assert!(
        md.contains("### ") && md.contains("negation trap"),
        "exclude-rules.md must demote the ! negation trap to an ### subsection"
    );
    assert!(
        !excludes
            .headings
            .iter()
            .any(|h| h.text.to_ascii_lowercase().contains("negation trap")),
        "the ! negation trap must not be a top-level H2 heading: {:?}",
        excludes.headings
    );
}

/// Issue #553 (§1.6): automatic `<h2>` sub-navigation renders both Markdown `##` and explicit HTML
/// `<h2 id="...">` headings directly under the active sidebar item in offline HTML and Astro,
/// `.sidebar` is sticky + scrollable above 820px, and `troubleshooting/index.md` drops `Quick jump`.
#[test]
fn issue_553_auto_sidebar_h2_subnav_and_sticky_css() {
    let css =
        fs::read_to_string(repo_root().join("site/src/styles/docs.css")).expect("read docs.css");
    let out = TempDir::new("issue-553-toc");
    render_offline_html(&docs_root(), out.path(), &css).expect("render offline html");

    // Troubleshooting: manual Quick jump removed; auto sidebar-toc includes HTML <h2 id=...> and Markdown ## headings.
    let ts_md = fs::read_to_string(docs_root().join("troubleshooting/index.md"))
        .expect("read troubleshooting/index.md");
    assert!(
        !ts_md.contains("## Quick jump"),
        "troubleshooting/index.md must not keep manual ## Quick jump section"
    );
    let ts_html = fs::read_to_string(out.path().join("troubleshooting/index.html"))
        .expect("read troubleshooting/index.html");
    let ts_toc_start = ts_html
        .find("aria-current=\"page\">Troubleshooting</a><ul class=\"sidebar-toc\">")
        .expect("troubleshooting active nav item must be followed immediately by <ul class=\"sidebar-toc\">");
    let ts_toc_end = ts_html[ts_toc_start..]
        .find("</ul>")
        .map(|i| ts_toc_start + i)
        .expect("closing </ul> for troubleshooting sidebar-toc");
    let ts_toc = &ts_html[ts_toc_start..ts_toc_end];
    for kind in ErrorKind::ALL {
        assert!(
            ts_toc.contains(&format!("href=\"#{}\"", kind.as_str())),
            "troubleshooting sidebar-toc missing HTML h2 anchor #{}",
            kind.as_str()
        );
    }
    assert!(
        ts_toc.contains("href=\"#common-real-world-issues\"")
            && ts_toc.contains("href=\"#reporting-a-bug\""),
        "troubleshooting sidebar-toc must also include Markdown ## headings"
    );
    assert_eq!(
        ts_html.matches("<ul class=\"sidebar-toc\">").count(),
        1,
        "only the active sidebar item should render a sidebar-toc sub-list"
    );

    // Known limitations: mixes explicit HTML <h2 id="append-only-destinations"> with Markdown ## headings.
    let limits_html = fs::read_to_string(out.path().join("reference/known-limitations/index.html"))
        .expect("read known-limitations/index.html");
    let limits_toc_start = limits_html
        .find("<ul class=\"sidebar-toc\">")
        .expect("known-limitations must render sidebar-toc");
    let limits_toc_end = limits_html[limits_toc_start..]
        .find("</ul>")
        .map(|i| limits_toc_start + i)
        .expect("closing </ul>");
    let limits_toc = &limits_html[limits_toc_start..limits_toc_end];
    assert!(
        limits_toc.contains("href=\"#append-only-destinations\"")
            && limits_toc.contains("href=\"#per-destination-ca-and-client-certificates\""),
        "known-limitations sidebar-toc must include both explicit HTML <h2> and Markdown ## headings: {limits_toc}"
    );

    // Sticky + scrollable sidebar CSS above 820px with enough padding for 4px focus-visible rings.
    assert!(
        css.contains(".sidebar-toc")
            && css.contains("border-left:")
            && css.contains("position: sticky")
            && css.contains("max-height: calc(100vh - 2rem)")
            && css.contains("overflow-y: auto")
            && css.contains("padding: 0.35rem;"),
        "docs.css must style .sidebar-toc and sticky scrollable .sidebar with >= 0.3rem padding above 820px"
    );

    // Astro page stays Astro 7 compatible (self-contained getStaticPaths) and matches parser rules.
    let astro = fs::read_to_string(repo_root().join("site/src/pages/docs/[...slug].astro"))
        .expect("read [...slug].astro");
    let gsp_start = astro
        .find("export async function getStaticPaths()")
        .expect("getStaticPaths in [...slug].astro");
    let gsp_end = astro[gsp_start..]
        .find("\n}\n")
        .map(|i| gsp_start + i)
        .expect("end of getStaticPaths");
    let gsp_body = &astro[gsp_start..gsp_end];
    assert!(
        !gsp_body.contains("docSlug("),
        "Astro 7 getStaticPaths() must stay self-contained and not call top-level docSlug()"
    );
    assert!(
        astro.contains("class=\"sidebar-toc\"") && astro.contains("collectDocOutline"),
        "[...slug].astro must render <ul class=\"sidebar-toc\"> from shared collectDocOutline"
    );

    let docs_links = fs::read_to_string(repo_root().join("site/src/integrations/docs-links.ts"))
        .expect("read docs-links.ts");
    assert!(
        docs_links.contains("collectDocOutline"),
        "docs-links.ts must share collectDocOutline from docs-markdown.ts"
    );

    let docs_md = fs::read_to_string(repo_root().join("site/src/docs-markdown.ts"))
        .expect("read site/src/docs-markdown.ts");
    for needle in [
        "maskBlockCodeAndComments",
        "normalizeSetextHeadings",
        "maskParagraphInlineCode",
        "splitInlineCodeSpans",
        "stripHtmlTags",
        "findTagEnd",
        "extractIdAttr",
        "decodeHtmlEntities",
        "isThematicBreak",
        "<!-->",
    ] {
        assert!(
            docs_md.contains(needle),
            "site/src/docs-markdown.ts missing parser parity construct: {needle}"
        );
    }
}

/// Issue #553 (AC-M6-13-1): heading/ID parser handles comments, multiline HTML `<h2>`, quoted `>`,
/// uppercase `ID=`, entities, math `<`/`>`, 4-space indented code, spoofed `id=`, Setext
/// SoftBreak, empty `id=""`, and every rendered offline HTML file is listed in `gui/Cargo.toml`.
#[test]
fn issue_553_heading_parser_edge_cases_and_deb_assets() {
    let syn_src = TempDir::new("issue-553-syn");
    fs::write(
        syn_src.path().join("index.md"),
        concat!(
            "---\ntitle: Home\ndescription: Test\nsection: overview\norder: 1\n---\n\n",
            "<!-- <h2 id=\"draft\">Draft</h2> -->\n\n",
            "<div title='note id=\"spoof\"'></div>\n\n",
            "<div title=\"<h2 id='attr_fake'>Attr Fake</h2>\"></div>\n\n",
            "<h2 id=\"custom_id\">HTML &amp; Heading</h2>\n\n",
            "<h2 id=\"nested_gt\">Hello <span title=\"a > b\">World</span></h2>\n\n",
            "<h2 id=\"multi\">\n  Multi &amp; Line\n</h2>\n\n",
            "<h2 title=\"a > b\" id=\"quoted_gt\">Quoted GT</h2>\n\n",
            "<h2 ID=\"upper_id\">Upper ID</h2>\n\n",
            "## Backup &amp; Restore\n\n",
            "## 1 < 2 and 3 > 1\n\n",
            "Setext\nHeading\n-------\n\n",
            "## Repeated\n\n",
            "### Ignored H3\n\n",
            "    ## Indented Code\n\n",
            "```markdown\n## Ignored In Fence\n<h2 id=\"fake\">Fake</h2>\n```\n\n",
            "## Repeated\n",
        ),
    )
    .expect("write synthetic index.md");
    let syn_pages = load_docs(syn_src.path()).expect("load synthetic docs");
    assert!(
        !syn_pages[0]
            .anchors
            .iter()
            .any(|a| a == "draft" || a == "spoof" || a == "attr_fake"),
        "HTML comments and quoted attribute substrings must not reserve anchors: {:?}",
        syn_pages[0].anchors
    );
    let syn_out = TempDir::new("issue-553-syn-out");
    render_offline_html(syn_src.path(), syn_out.path(), "").expect("render synthetic docs");
    let syn_html = fs::read_to_string(syn_out.path().join("index.html")).expect("read syn html");
    let syn_toc_start = syn_html
        .find("<ul class=\"sidebar-toc\">")
        .expect("synthetic sidebar-toc");
    let syn_toc_end = syn_html[syn_toc_start..]
        .find("</ul>")
        .map(|i| syn_toc_start + i)
        .expect("closing </ul>");
    let syn_toc = &syn_html[syn_toc_start..syn_toc_end];
    for expected in [
        "href=\"#custom_id\">HTML &amp; Heading</a>",
        "href=\"#nested_gt\">Hello World</a>",
        "href=\"#multi\">Multi &amp; Line</a>",
        "href=\"#quoted_gt\">Quoted GT</a>",
        "href=\"#upper_id\">Upper ID</a>",
        "href=\"#backup--restore\">Backup &amp; Restore</a>",
        "href=\"#1--2-and-3--1\">1 &lt; 2 and 3 &gt; 1</a>",
        "href=\"#setext-heading\">Setext Heading</a>",
        "href=\"#repeated\">Repeated</a>",
        "href=\"#repeated-1\">Repeated</a>",
    ] {
        assert!(
            syn_toc.contains(expected),
            "synthetic sidebar-toc missing {expected}, got:\n{syn_toc}"
        );
    }
    for forbidden in [
        "Ignored H3",
        "Ignored In Fence",
        "Indented Code",
        "fake",
        "attr_fake",
        "Attr Fake",
        "draft",
        "Draft",
    ] {
        assert!(
            !syn_toc.contains(forbidden),
            "synthetic sidebar-toc must exclude {forbidden}, got:\n{syn_toc}"
        );
    }

    // Empty `id=""` must never allow a broken `[Bad](#)` anchor link to pass validation.
    let empty_id_src = TempDir::new("issue-553-empty-id");
    fs::write(
        empty_id_src.path().join("index.md"),
        "---\ntitle: Home\ndescription: Test\nsection: overview\norder: 1\n---\n\n\
         <div id=\"\"></div>\n\n\
         See [Bad](#).\n",
    )
    .expect("write empty-id index.md");
    load_docs(empty_id_src.path()).expect_err("empty id=\"\" must not satisfy [Bad](#)");

    // Every rendered offline HTML file must be listed in gui/Cargo.toml [package.metadata.deb] assets.
    let css =
        fs::read_to_string(repo_root().join("site/src/styles/docs.css")).expect("read docs.css");
    let out = TempDir::new("issue-553-deb-assets");
    let gui_cargo =
        fs::read_to_string(repo_root().join("gui/Cargo.toml")).expect("read gui/Cargo.toml");
    let all_rendered =
        render_offline_html(&docs_root(), out.path(), &css).expect("render offline html");
    for path in all_rendered {
        let rel = path
            .strip_prefix(out.path())
            .expect("strip out prefix")
            .to_string_lossy()
            .replace('\\', "/");
        let asset_entry = format!("target/release/docs-html/{rel}");
        assert!(
            gui_cargo.contains(&asset_entry),
            "gui/Cargo.toml [package.metadata.deb] assets missing {asset_entry}"
        );
    }
}
