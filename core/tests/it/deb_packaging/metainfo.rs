// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S23: the AppStream metainfo in the repository, how `just verify` builds and checks it,
//! and the shipped metainfo in the `.deb`, so that software centres such as Discover show
//! name, developer and licence.

use super::{deb_control, unpacked_deb_root};
use kestic_test_support::metainfo::{SHIPPED, TEMPLATE, elements, text};
use kestic_test_support::po::{catalog, translations};
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn read(rel: &str) -> String {
    fs::read_to_string(workspace_root().join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

/// Body of the recipe `name` in the justfile: the indented lines after `name:`.
fn recipe(justfile: &str, name: &str) -> String {
    let header = format!("{name}:");
    justfile
        .lines()
        .skip_while(|line| *line != header)
        .skip(1)
        .take_while(|line| line.is_empty() || line.starts_with(' '))
        .collect::<Vec<_>>()
        .join("\n")
}

/// AC-M6-23-2 (b): `just verify` builds the `.deb` with `just deb` (a step of
/// `scripts/verify-parallel.sh`, which runs each step as `just <step>`), and that recipe validates
/// the metainfo with `appstreamcli` (warnings fail it) before packaging it.
#[test]
fn ac_m6_23_2_just_verify_validates_metainfo() {
    let justfile = read("justfile");
    let verify = recipe(&justfile, "verify");
    let deb = recipe(&justfile, "deb");
    assert!(
        verify
            .trim_start()
            .starts_with("scripts/verify-parallel.sh"),
        "(b) `just verify` does not run its steps through scripts/verify-parallel.sh:\n{verify}"
    );
    assert!(
        verify
            .lines()
            .any(|l| l.trim().trim_end_matches('\\').trim_end() == "deb"),
        "(b) `just verify` does not run `just deb`:\n{verify}"
    );
    let validate = deb
        .find("appstreamcli validate --no-net")
        .unwrap_or_else(|| panic!("(b) `just deb` does not run appstreamcli validate:\n{deb}"));
    let package = deb.find("cargo deb ").expect("`just deb` runs cargo deb");
    assert!(
        validate < package,
        "(b) the metainfo must be validated before it is packaged"
    );
}

/// AC-M6-23-3 (a): no metainfo file in the repository has a `<release>` entry written by hand;
/// the entry comes from the build version (`build-stamp/src/metainfo.rs`).
#[test]
fn ac_m6_23_3_repository_has_no_hand_written_release() {
    let packaging = workspace_root().join("packaging");
    let metainfo_files: Vec<_> = fs::read_dir(&packaging)
        .expect("read packaging/")
        .map(|e| e.expect("entry").path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".metainfo.xml") || n.ends_with(".appdata.xml"))
        })
        .collect();
    assert_eq!(
        metainfo_files,
        vec![workspace_root().join(TEMPLATE)],
        "exactly one metainfo template"
    );
    let template = read(TEMPLATE);
    assert!(
        !template.contains("<release"),
        "(a) {TEMPLATE} must not contain a <release> or <releases> entry"
    );
}

/// The lines `name`, `source`, `caption` of `packaging/screenshots.tsv`.
fn screenshot_list() -> Vec<(String, String, String)> {
    read("packaging/screenshots.tsv")
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let fields: Vec<&str> = l.split('\t').collect();
            assert_eq!(fields.len(), 3, "malformed line {l:?}");
            (
                fields[0].to_owned(),
                fields[1].to_owned(),
                fields[2].to_owned(),
            )
        })
        .collect()
}

/// AC-M6-23-4 (b): the screenshots come from one list in the repository: the template has none of
/// its own, every name is a fixed `screenshot-….png` independent of the test names, every source
/// is a screenshot the GUI smoke tests write (`smoke_artifact("<name>", …)` in
/// `daemon/tests/m<n>_gui_smoke.rs`), and every caption has a German translation.
#[test]
fn ac_m6_23_4_screenshots_come_from_one_list() {
    assert!(
        !read(TEMPLATE).contains("<screenshot"),
        "(b) {TEMPLATE} must not list screenshots of its own"
    );
    let list = screenshot_list();
    assert!(!list.is_empty(), "(b) the list names screenshots");
    let catalog: HashMap<String, String> = catalog(&workspace_root())
        .into_iter()
        .filter(|e| !e.plural)
        .map(|e| (e.msgid().to_owned(), e.german()[0].clone()))
        .collect();
    let smoke_dir = workspace_root().join("daemon/tests/it");
    let smoke_sources: Vec<(String, String)> = fs::read_dir(&smoke_dir)
        .expect("read daemon/tests/it")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with("_gui_smoke.rs"))
        })
        .map(|p| {
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .expect("utf-8 smoke filename")
                .to_owned();
            let mut content = fs::read_to_string(&p)
                .unwrap_or_else(|e| panic!("read daemon/tests/it/{name}: {e}"));
            let sub_dir = p.with_extension("");
            if sub_dir.is_dir() {
                for sub in files_with_ext(&sub_dir, "rs") {
                    let sub_text = fs::read_to_string(&sub)
                        .unwrap_or_else(|e| panic!("read {}: {e}", sub.display()));
                    content.push('\n');
                    content.push_str(&sub_text);
                }
            }
            (name, content)
        })
        .collect();
    let mut names = BTreeSet::new();
    for (name, source, caption) in &list {
        let stem = name
            .strip_prefix("screenshot-")
            .and_then(|n| n.strip_suffix(".png"));
        assert!(
            stem.is_some_and(|s| !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')),
            "(b) {name} is no fixed screenshot-….png name"
        );
        assert!(names.insert(name.clone()), "(b) {name} listed twice");
        assert_ne!(name, source, "(b) the name must not be the test file name");

        let (milestone, rest) = source.split_once('-').expect("source m<n>-…");
        let rest = rest.strip_suffix(".png").expect("source is a PNG");
        let mut parts = rest.rsplitn(3, '-');
        let (lang, layout, screen) = (parts.next(), parts.next(), parts.next());
        let found_in_smoke = screen.is_some_and(|s| {
            let prefix =
                format!("target/smoke-artifacts/{milestone}-{{name}}-{{layout}}-{{lang}}.png");
            let milestone_call = format!("{milestone}_artifact(\"{s}\"");
            let smoke_call = format!("smoke_artifact(\"{s}\"");
            let literal = format!("target/smoke-artifacts/{source}");
            smoke_sources.iter().any(|(_, smoke)| {
                (smoke.contains(&prefix)
                    && (smoke.contains(&milestone_call) || smoke.contains(&smoke_call)))
                    || smoke.contains(&literal)
            })
        });
        assert!(
            found_in_smoke
                && layout.is_some_and(|l| l == "wide" || l == "narrow")
                && lang.is_some_and(|l| l == "en" || l == "de"),
            "(b) {source} is no screenshot of daemon/tests/it/*_gui_smoke.rs"
        );
        assert!(
            catalog.get(caption).is_some_and(|de| !de.is_empty()),
            "(b) caption {caption:?} has no German translation in po/de/kestic.po"
        );
    }
}

fn shipped_metainfo(root: &Path) -> String {
    fs::read_to_string(root.join(SHIPPED))
        .unwrap_or_else(|e| panic!("(a) the .deb has no /{SHIPPED}: {e}"))
}

/// Every untranslated `<tag>` in `xml` is followed by its German (`de`) and Swiss/Liechtenstein
/// (`de-CH`, `de-LI`) translations from the catalog.
fn assert_translated(xml: &str, tag: &str, catalog: &HashMap<String, String>) {
    let all = elements(xml, tag);
    let originals: Vec<_> = all.iter().filter(|e| e.lang().is_none()).collect();
    assert!(!originals.is_empty(), "(b) no <{tag}> in the metainfo");
    for original in originals {
        let expected = catalog.get(&original.text).unwrap_or_else(|| {
            panic!("(b) <{tag}> {:?} missing in po/de/kestic.po", original.text)
        });
        assert!(
            all.iter()
                .any(|e| e.lang() == Some("de") && e.text == *expected),
            "(b) <{tag}> {:?} has no German translation {expected:?}",
            original.text
        );
        let expected_ch = expected
            .replace('ß', "ss")
            .replace('„', "«")
            .replace('“', "»");
        for variant in ["de-CH", "de-LI"] {
            assert!(
                all.iter()
                    .any(|e| e.lang() == Some(variant) && e.text == expected_ch),
                "(b) <{tag}> {:?} has no {variant} translation {expected_ch:?}",
                original.text
            );
        }
    }
}

/// `xml` without the `<developer>` block, whose `<name>` is not the name of the component.
fn without_developer(xml: &str) -> String {
    let start = xml.find("<developer").expect("(b) <developer> block");
    let end = xml[start..].find("</developer>").expect("</developer>") + start;
    format!("{}{}", &xml[..start], &xml[end + "</developer>".len()..])
}

/// AC-M6-23-1: the `.deb` contains (a) the metainfo with the component ID of the `.desktop` file
/// it ships, and (b) name, summary and description in English with their German translations
/// from `po/de/kestic.po`, the developer, both licences, icon, launchable, the URLs for homepage,
/// bug tracker and help and the content rating.
#[test]
fn ac_m6_23_1_deb_ships_appstream_metainfo() {
    let root = unpacked_deb_root();
    let xml = shipped_metainfo(root);
    let desktop = "net.daester.Kestic.desktop";
    assert!(
        root.join("usr/share/applications").join(desktop).is_file(),
        "the .deb ships {desktop}"
    );
    assert_eq!(
        text(&xml, "id").as_deref(),
        desktop.strip_suffix(".desktop"),
        "(a) component ID = ID of the .desktop file"
    );

    let catalog = translations(&catalog(&workspace_root()));
    let component_name = without_developer(&xml);
    assert_eq!(
        text(&component_name, "name").as_deref(),
        Some("Kestic"),
        "(b) name"
    );
    assert_translated(&component_name, "name", &catalog);
    assert!(
        text(&xml, "summary").is_some_and(|s| !s.is_empty()),
        "(b) summary"
    );
    assert_translated(&xml, "summary", &catalog);
    let description = text(&xml, "description").expect("(b) description");
    assert!(
        elements(&description, "p").len() >= 2,
        "(b) description has paragraphs"
    );
    assert_translated(&description, "p", &catalog);
    assert_translated(&description, "li", &catalog);
    let developer = text(&xml, "developer").expect("(b) developer");
    assert_eq!(
        text(&developer, "name").as_deref(),
        Some("David Däster"),
        "(b) developer"
    );
    assert_eq!(
        text(&xml, "project_license").as_deref(),
        Some("GPL-3.0-or-later"),
        "(b) project_license"
    );
    assert_eq!(
        text(&xml, "metadata_license").as_deref(),
        Some("CC0-1.0"),
        "(b) metadata_license"
    );
    let icon = elements(&xml, "icon");
    assert_eq!(icon.len(), 1, "(b) one icon");
    assert_eq!(icon[0].attr("type"), Some("stock"), "(b) icon type");
    assert!(
        root.join("usr/share/icons/hicolor/scalable/apps")
            .join(format!("{}.svg", icon[0].text))
            .is_file(),
        "(b) the icon {:?} is shipped",
        icon[0].text
    );
    let launchable = elements(&xml, "launchable");
    assert_eq!(launchable.len(), 1, "(b) one launchable");
    assert_eq!(
        launchable[0].attr("type"),
        Some("desktop-id"),
        "(b) launchable type"
    );
    assert_eq!(launchable[0].text, desktop, "(b) launchable");
    let urls: HashMap<String, String> = elements(&xml, "url")
        .into_iter()
        .map(|u| (u.attr("type").unwrap_or_default().to_owned(), u.text))
        .collect();
    assert_eq!(
        urls.get("homepage").map(String::as_str),
        Some("https://swissbite.github.io/kestic/"),
        "(b) homepage"
    );
    assert_eq!(
        urls.get("bugtracker").map(String::as_str),
        Some("https://github.com/Swissbite/kestic/issues"),
        "(b) bug tracker"
    );
    assert_eq!(
        urls.get("help").map(String::as_str),
        Some("https://github.com/Swissbite/kestic#readme"),
        "(b) help"
    );
    let rating = elements(&xml, "content_rating");
    assert_eq!(rating.len(), 1, "(b) content_rating");
    assert_eq!(
        rating[0].attr("type"),
        Some("oars-1.1"),
        "(b) content_rating type"
    );
}

/// AC-M6-23-2 (a): `appstreamcli validate` accepts the shipped metainfo with exit 0 and no
/// warning. Without network, so the result does not depend on the website being reachable.
#[test]
fn ac_m6_23_2_shipped_metainfo_validates_without_warnings() {
    let root = unpacked_deb_root();
    let out = Command::new("appstreamcli")
        .args(["validate", "--no-net", "--no-color"])
        .arg(root.join(SHIPPED))
        .output()
        .expect("run appstreamcli (package appstream, scripts/bootstrap.sh)");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.status.success(),
        "(a) exit {:?}:\n{report}",
        out.status.code()
    );
    let warnings: Vec<&str> = report.lines().filter(|l| l.starts_with("W:")).collect();
    assert!(warnings.is_empty(), "(a) warnings: {warnings:#?}");
}

/// AC-M6-23-3 (b): the `.deb` has one release entry, for exactly its own version (the package
/// version without the Debian revision), generated by `just deb` from the Git tags or the
/// `KESTIC_VERSION` the release workflow sets from the tag.
#[test]
fn ac_m6_23_3_deb_has_release_of_its_version() {
    let control = deb_control();
    let version = control
        .lines()
        .find_map(|l| l.strip_prefix("Version: "))
        .and_then(|v| v.trim().strip_suffix("-1"))
        .expect("package version with revision -1")
        .to_owned();
    let root = unpacked_deb_root();
    let releases = elements(&shipped_metainfo(root), "release");
    assert_eq!(releases.len(), 1, "(b) exactly one release entry");
    assert_eq!(
        releases[0].attr("version"),
        Some(version.as_str()),
        "(b) release entry for the package version"
    );
    assert!(
        releases[0].attr("date").is_some_and(|d| d.len() == 10),
        "(b) release entry has a date"
    );
}

/// AC-M6-23-4 (a): the screenshots of the shipped metainfo are assets of the package's own
/// release (`v<version>` with `~` as `-`); a development build (`+` in the version, as in the CI
/// runs of `just verify`) and a pre-release of an integration branch (`~m<n>.<k>`, published
/// without screenshots) ship none.
#[test]
fn ac_m6_23_4_deb_screenshots_are_assets_of_its_own_release() {
    let control = deb_control();
    let version = control
        .lines()
        .find_map(|l| l.strip_prefix("Version: "))
        .and_then(|v| v.trim().strip_suffix("-1"))
        .expect("package version with revision -1")
        .to_owned();
    let root = unpacked_deb_root();
    let images = elements(&shipped_metainfo(root), "image");
    let integration_pre_release = version.split_once("~m").is_some_and(|(_, rest)| {
        rest.split('.')
            .all(|p| p.bytes().all(|b| b.is_ascii_digit()))
    });
    if version.contains('+') || version.starts_with("0.0.0~dev") || integration_pre_release {
        assert!(
            images.is_empty(),
            "(a) a build without release ships no screenshots"
        );
    } else {
        let prefix = format!(
            "https://github.com/Swissbite/kestic/releases/download/v{}/screenshot-",
            version.replace('~', "-")
        );
        assert!(!images.is_empty(), "(a) a release build ships screenshots");
        for image in images {
            assert!(
                image.text.starts_with(&prefix),
                "(a) {} is no asset of the release of {version}",
                image.text
            );
        }
    }
}

/// The `.deb` `DEBIAN/control` file declares the project homepage so software centres (such as
/// Discover when opening a standalone local `.deb`) show it.
#[test]
fn deb_control_sets_homepage() {
    let control = deb_control();
    let homepage = control
        .lines()
        .find_map(|l| l.strip_prefix("Homepage: "))
        .map(str::trim);
    assert_eq!(
        homepage,
        Some("https://swissbite.github.io/kestic/"),
        "DEBIAN/control must declare Homepage:\n{control}"
    );
}

/// Reads PNG width and height from the IHDR chunk and checks that pixels exist outside `0..48`.
pub(super) fn assert_scaled_png(bytes: &[u8], expected_size: u32, label: &str) {
    assert!(
        bytes.len() > 33 && bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "{label}: invalid PNG header"
    );
    assert_eq!(&bytes[12..16], b"IHDR", "{label}: missing IHDR");
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    assert_eq!(
        (width, height),
        (expected_size, expected_size),
        "{label}: unexpected PNG dimensions"
    );
    // Verify via Python stdlib zlib that alpha pixels exist beyond x/y >= 48 (true scaling).
    let py = r#"
import struct, sys, zlib
data = sys.stdin.buffer.read()
pos = 8
w = h = ct = 0
idat = bytearray()
while pos < len(data):
    ln, tag = struct.unpack(">I4s", data[pos:pos+8])
    chunk = data[pos+8:pos+8+ln]
    pos += 12 + ln
    if tag == b"IHDR":
        w, h, bd, ct = struct.unpack(">IIBB", chunk[:10])
    elif tag == b"IDAT":
        idat.extend(chunk)
raw = zlib.decompress(bytes(idat))
bpp = 4 if ct == 6 else 3
stride = w * bpp
recon = bytearray(h * stride)
for y in range(h):
    f = raw[y * (stride + 1)]
    row = raw[y * (stride + 1) + 1 : (y + 1) * (stride + 1)]
    out_off = y * stride
    for x in range(stride):
        a = recon[out_off + x - bpp] if x >= bpp else 0
        b = recon[out_off - stride + x] if y > 0 else 0
        c = recon[out_off - stride + x - bpp] if (y > 0 and x >= bpp) else 0
        v = row[x]
        if f == 1: v = (v + a) & 255
        elif f == 2: v = (v + b) & 255
        elif f == 3: v = (v + ((a + b) >> 1)) & 255
        elif f == 4:
            p = a + b - c
            pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
            pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
            v = (v + pr) & 255
        recon[out_off + x] = v
outside = 0
for y in range(h):
    for x in range(w):
        if x >= 48 or y >= 48:
            off = y * stride + x * bpp
            if (bpp == 4 and recon[off + 3] > 0) or (bpp == 3 and any(recon[off:off+3])):
                outside += 1
assert outside > 20, f"PNG appears unscaled inside 48x48 (outside pixels={outside})"
"#;
    let mut check = Command::new("python3")
        .args(["-c", py])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn png scaling check");
    check
        .stdin
        .take()
        .expect("stdin")
        .write_all(bytes)
        .expect("write png");
    let out = check.wait_with_output().expect("wait png scaling check");
    assert!(
        out.status.success(),
        "{label}: scaling check failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

pub(super) fn assert_dep11_valid(tmp: &Path, repo_dir: &Path) {
    let gz = repo_dir.join("dists/stable/main/dep11/Components-amd64.yml.gz");
    let yml_path = tmp.join("Components-amd64.yml");
    let gunzip = Command::new("gzip")
        .args(["-dc"])
        .arg(&gz)
        .output()
        .expect("gzip -dc");
    assert!(
        gunzip.status.success(),
        "(b) gunzip Components-amd64.yml.gz failed"
    );
    let yaml = String::from_utf8(gunzip.stdout).expect("(b) UTF-8 YAML");
    fs::write(&yml_path, &yaml).expect("write yml");

    for required in [
        "File: DEP-11",
        "Origin: kestic-stable",
        "Package: kestic",
        "ID: net.daester.Kestic",
        "Name:\n  C: Kestic",
        "Summary:\n  C: Simple and powerful backups with restic",
        "de: \"Einfache Backups: «sicher» & klar\"",
        "Description:\n  C:",
        "de: >-\n    <p>Kestic macht Backups mit <code>restic</code> einfach.</p>",
        "ProjectLicense: GPL-3.0-or-later",
        "David Däster",
        "kestic_kestic.png",
        "stock: kestic",
        "https://github.com/Swissbite/kestic/releases/download/v0.7.0/screenshot-overview.png",
        "<p>Signed APT repository",
    ] {
        assert!(
            yaml.contains(required),
            "(b) DEP-11 missing `{required}`:\n{yaml}"
        );
    }
    assert!(
        !yaml.contains("MediaBaseUrl"),
        "(b) DEP-11 must not set MediaBaseUrl:\n{yaml}"
    );
    assert!(
        !yaml.contains("milestones:"),
        "(b) frontmatter leaked into release notes:\n{yaml}"
    );
    assert!(
        !yaml.contains("**APT**"),
        "(b) raw Markdown leaked into release notes:\n{yaml}"
    );

    let xml_path = tmp.join("roundtrip.xml");
    let conv = Command::new("appstreamcli")
        .args(["convert", "--format", "xml"])
        .arg(&yml_path)
        .arg(&xml_path)
        .output()
        .expect("appstreamcli convert");
    assert!(
        conv.status.success(),
        "(b) appstreamcli convert failed:\n{}",
        String::from_utf8_lossy(&conv.stderr)
    );
    let xml = fs::read_to_string(&xml_path).expect("read roundtrip xml");
    assert!(
        xml.contains("<pkgname>kestic</pkgname>"),
        "(b) converted XML missing <pkgname>kestic</pkgname>"
    );

    let val = Command::new("appstreamcli")
        .args(["validate", "--no-net", "--no-color"])
        .arg(&xml_path)
        .output()
        .expect("appstreamcli validate");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&val.stdout),
        String::from_utf8_lossy(&val.stderr)
    );
    assert!(
        val.status.success(),
        "(b) appstreamcli validate failed:\n{report}"
    );
    let bad: Vec<&str> = report
        .lines()
        .filter(|l| l.starts_with("E:") || l.starts_with("W:"))
        .collect();
    assert!(
        bad.is_empty(),
        "(b) appstreamcli validate had E/W:\n{report}"
    );
}
