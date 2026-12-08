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
            "does not have a separate field for per-destination CA certificates or client certificates in the MVP"
        ),
        "(b) custom-certificate guide must state that Kestic has no per-destination CA or client certificate field in the MVP"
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
