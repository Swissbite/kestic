// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M7-#276 (part 2): signed suite-structured APT repository builder with DEP-11 AppStream metadata
//! and scaled PNG icons, real local HTTP `apt-get` / `gpgv` verification with tamper rejection, and
//! safe tarball extraction against a minimal dummy `.deb`.

use super::apt_keyrings_and_scripts::{
    APT_REPO_URL, KEYRING_ABS_PATH, derive_sources_via_postinst,
};
use super::metainfo::{assert_dep11_valid, assert_scaled_png};
use super::{
    TEST_PASSPHRASE, builder_script, cached_fixture_dir, cached_passphrase_gpg_key,
    cached_primary_gpg_key, cached_secondary_gpg_key, copy_dir_recursive, deb_cache_key_suffix,
    empty_gnupghome, find_deb_package, sha256_hex, update_hash_with_file,
};
use kestic_test_support::password::assert_no_markerless_secret;
use kestic_test_support::process::KillOnDrop;
use kestic_test_support::tools::short_tempdir;
use kestic_test_support::workspace::workspace_root;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;

struct CachedAptRepo {
    repo_dir: PathBuf,
    build_output: PathBuf,
}

struct CachedDummyTarball {
    tarball: PathBuf,
    sha256sums: PathBuf,
}

/// One signed APT repository built from the real `.deb` with an empty-passphrase disposable key
/// and `--screenshots-tsv`, cached across processes and keyed by all builder inputs.
fn cached_real_apt_repo() -> &'static CachedAptRepo {
    static REPO: OnceLock<CachedAptRepo> = OnceLock::new();
    REPO.get_or_init(|| {
        let deb = find_deb_package();
        let root = workspace_root();
        let key = cached_primary_gpg_key();
        let svg = root.join("packaging/icons/hicolor/scalable/apps/kestic.svg");
        let tsv = root.join("packaging/screenshots.tsv");
        let metainfo = root.join("packaging/net.daester.Kestic.metainfo.xml");

        let mut hasher = Sha256::new();
        hasher.update(deb_cache_key_suffix().as_bytes());
        update_hash_with_file(&mut hasher, "builder", &builder_script());
        update_hash_with_file(&mut hasher, "metainfo", &metainfo);
        update_hash_with_file(&mut hasher, "svg", &svg);
        update_hash_with_file(&mut hasher, "tsv", &tsv);
        update_hash_with_file(&mut hasher, "sec", &key.sec_asc);
        let cache_key = format!("apt-repo-real-{}", &sha256_hex(&hasher.finalize())[..16]);

        let dir = cached_fixture_dir(&cache_key, |staging| {
            let repo_dir = staging.join("repo");
            let out = Command::new("python3")
                .arg(builder_script())
                .args(["build", "--deb"])
                .arg(&deb)
                .args(["--output"])
                .arg(&repo_dir)
                .args(["--svg"])
                .arg(&svg)
                .args(["--screenshots-tsv"])
                .arg(&tsv)
                .args(["--gpg-key"])
                .arg(&key.sec_asc)
                .output()
                .expect("build cached real APT repo");
            let combined = format!(
                "{}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(
                out.status.success(),
                "cached real APT repo build failed:\n{combined}"
            );
            fs::write(staging.join("build.log"), combined).expect("write cached build.log");
        });
        CachedAptRepo {
            repo_dir: dir.join("repo"),
            build_output: dir.join("build.log"),
        }
    })
}

/// Minimal valid dummy `.deb` (matching `scripts/test-build-apt-repo.sh`) packaged into a signed
/// `apt-repo.tar.gz` + `SHA256SUMS` for fast unpack and tamper-rejection checks.
fn cached_dummy_apt_tarball() -> &'static CachedDummyTarball {
    static TARBALL: OnceLock<CachedDummyTarball> = OnceLock::new();
    TARBALL.get_or_init(|| {
        let root = workspace_root();
        let key = cached_primary_gpg_key();
        let svg = root.join("packaging/icons/hicolor/scalable/apps/kestic.svg");
        let metainfo = root.join("packaging/net.daester.Kestic.metainfo.xml");

        let mut hasher = Sha256::new();
        update_hash_with_file(&mut hasher, "builder", &builder_script());
        update_hash_with_file(&mut hasher, "metainfo", &metainfo);
        update_hash_with_file(&mut hasher, "svg", &svg);
        update_hash_with_file(&mut hasher, "sec", &key.sec_asc);
        let cache_key = format!("apt-dummy-tarball-{}", &sha256_hex(&hasher.finalize())[..16]);

        let dir = cached_fixture_dir(&cache_key, |staging| {
            let pkg = staging.join("pkg");
            fs::create_dir_all(pkg.join("DEBIAN")).expect("mkdir DEBIAN");
            fs::create_dir_all(pkg.join("usr/share/metainfo")).expect("mkdir metainfo");
            fs::write(
                pkg.join("DEBIAN/control"),
                concat!(
                    "Package: kestic\n",
                    "Version: 0.7.0-1\n",
                    "Architecture: amd64\n",
                    "Maintainer: David Däster <david@daester.net>\n",
                    "Homepage: https://swissbite.github.io/kestic/\n",
                    "Description: Native KDE Plasma backup manager powered by restic\n",
                    " Kestic makes restic backups easy.\n",
                ),
            )
            .expect("write dummy control");
            let xml = fs::read_to_string(&metainfo)
                .expect("read metainfo")
                .replace(
                    "</component>",
                    "  <releases><release version=\"0.7.0\" date=\"2026-12-09\"/></releases>\n</component>",
                );
            fs::write(
                pkg.join("usr/share/metainfo/net.daester.Kestic.metainfo.xml"),
                xml,
            )
            .expect("write dummy metainfo");
            let dummy_deb = staging.join("kestic_0.7.0-1_amd64.deb");
            let pack = Command::new("dpkg-deb")
                .args(["--build", "--root-owner-group"])
                .arg(&pkg)
                .arg(&dummy_deb)
                .output()
                .expect("build dummy deb");
            assert!(
                pack.status.success(),
                "dpkg-deb --build dummy deb failed:\n{}",
                String::from_utf8_lossy(&pack.stderr)
            );
            fs::remove_dir_all(&pkg).expect("remove dummy pkg staging dir");

            let repo_dir = staging.join("repo");
            let tarball = staging.join("apt-repo.tar.gz");
            let build = Command::new("python3")
                .arg(builder_script())
                .args(["build", "--deb"])
                .arg(&dummy_deb)
                .args(["--output"])
                .arg(&repo_dir)
                .args(["--svg"])
                .arg(&svg)
                .args(["--gpg-key"])
                .arg(&key.sec_asc)
                .args(["--tarball"])
                .arg(&tarball)
                .output()
                .expect("build dummy apt tarball");
            assert!(
                build.status.success(),
                "build dummy apt tarball failed:\n{}",
                String::from_utf8_lossy(&build.stderr)
            );
            fs::remove_dir_all(&repo_dir).expect("remove dummy repo dir");

            let sha_out = Command::new("sha256sum")
                .arg("apt-repo.tar.gz")
                .current_dir(staging)
                .output()
                .expect("sha256sum dummy tarball");
            assert!(sha_out.status.success(), "sha256sum dummy tarball failed");
            fs::write(staging.join("SHA256SUMS"), &sha_out.stdout).expect("write SHA256SUMS");
        });
        CachedDummyTarball {
            tarball: dir.join("apt-repo.tar.gz"),
            sha256sums: dir.join("SHA256SUMS"),
        }
    })
}

fn run_unpack(tarball: &Path, dest: &Path, verify_key: &Path, sha256sums: Option<&Path>) -> Output {
    let mut cmd = Command::new("python3");
    cmd.arg(builder_script())
        .args(["unpack", "--tarball"])
        .arg(tarball)
        .args(["--dest"])
        .arg(dest)
        .args(["--verify-key"])
        .arg(verify_key);
    if let Some(sums) = sha256sums {
        cmd.args(["--sha256sums"]).arg(sums);
    }
    cmd.output().expect("run build-apt-repo.py unpack")
}

/// Starts a local HTTP/1.1 static server on `127.0.0.1:0` serving `root`; killed on drop.
fn start_local_http_server(root: &Path) -> (KillOnDrop, u16) {
    let py = r#"
import http.server, socketserver, sys
root = sys.argv[1]
class Handler(http.server.SimpleHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def __init__(self, *a, **kw):
        super().__init__(*a, directory=root, **kw)
    def log_message(self, *a):
        pass
class Server(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
srv = Server(("127.0.0.1", 0), Handler)
print(srv.server_address[1], flush=True)
srv.serve_forever()
"#;
    let mut child = Command::new("python3")
        .args(["-u", "-c", py])
        .arg(root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn local http server");
    let mut line = String::new();
    let stdout = child.stdout.take().expect("http server stdout");
    BufReader::new(stdout)
        .read_line(&mut line)
        .expect("read http server port");
    let port: u16 = line
        .trim()
        .parse()
        .unwrap_or_else(|e| panic!("invalid port {line:?}: {e}"));
    (KillOnDrop::new(child), port)
}

/// AC-M7-276-3: `scripts/build-apt-repo.py build` produces a complete signed suite APT repository
/// with DEP-11 metadata passing `appstreamcli convert` + `appstreamcli validate --no-net`, scaled
/// 64x64 and 128x128 PNG icons, English RFC-2822 UTC Date under `LC_ALL=de_DE.UTF-8`, SHA256/SHA512
/// hashes, >= SHA-256 signature digest, special-char and empty passphrases via stdin/env without
/// secret leaks, and clean `GNUPGHOME` teardown.
#[test]
fn ac_m7_276_3_apt_repo_builder_produces_signed_repo_and_valid_dep11() {
    let deb = find_deb_package();
    let root = workspace_root();
    let tmp = short_tempdir("kestic-276-3");
    let passphrase = TEST_PASSPHRASE;
    let sec_asc = &cached_passphrase_gpg_key().sec_asc;

    // Explicit release metainfo with EN+DE description, screenshots + umlauts/special chars + markdown notes
    let metainfo = tmp.path().join("release.metainfo.xml");
    let base_xml = fs::read_to_string(root.join("packaging/net.daester.Kestic.metainfo.xml"))
        .expect("read metainfo");
    let release_xml = base_xml
        .replace(
            "</description>",
            "    <p xml:lang=\"de\">Kestic macht Backups mit <code>restic</code> einfach.</p>\n\
               <ul>\n\
                 <li xml:lang=\"de\">Ziele: lokale Ordner, Server und Cloud</li>\n\
               </ul>\n\
             </description>",
        )
        .replace(
            "</component>",
            "  <summary xml:lang=\"de\">Einfache Backups: «sicher» &amp; klar</summary>\n\
               <screenshots>\n\
                 <screenshot type=\"default\">\n\
                   <caption>Overview: \"status\" &amp; schedules</caption>\n\
                   <image>https://github.com/Swissbite/kestic/releases/download/v0.7.0/screenshot-overview.png</image>\n\
                 </screenshot>\n\
               </screenshots>\n\
               <releases>\n\
                 <release version=\"0.7.0\" date=\"2026-12-09\"/>\n\
               </releases>\n\
             </component>",
        );
    fs::write(&metainfo, release_xml).expect("write release metainfo");

    let notes = tmp.path().join("v0.7.0.md");
    fs::write(
        &notes,
        "---\nmilestones:\n  - M7\n---\n\nSigned **APT** repository with `DEP-11` & icons for Discover: \"Kestic\".\n\nSecond paragraph with <angle> & umlauts äöü.\n",
    )
    .expect("write notes");

    let repo_dir = tmp.path().join("repo");
    let tarball = tmp.path().join("apt-repo.tar.gz");
    let out = Command::new("python3")
        .arg(builder_script())
        .args(["build", "--deb"])
        .arg(&deb)
        .args(["--output"])
        .arg(&repo_dir)
        .args(["--svg"])
        .arg(root.join("packaging/icons/hicolor/scalable/apps/kestic.svg"))
        .args(["--metainfo"])
        .arg(&metainfo)
        .args(["--release-notes"])
        .arg(&notes)
        .args(["--gpg-key"])
        .arg(sec_asc)
        .args(["--gpg-passphrase-env", "TEST_APT_PASSPHRASE", "--tarball"])
        .arg(&tarball)
        .env("TEST_APT_PASSPHRASE", passphrase)
        .env("LC_ALL", "de_DE.UTF-8")
        .output()
        .expect("run build-apt-repo.py build");
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.status.success(),
        "(a) build-apt-repo.py failed:\n{combined}"
    );
    assert_no_markerless_secret(&combined, passphrase, "build-apt-repo.py output");
    assert!(
        !combined.contains("BEGIN PGP PRIVATE KEY"),
        "(d) private key leaked into output"
    );

    // (a) Repo layout & Packages Filename without `./`
    let deb_name = deb.file_name().expect("deb name").to_string_lossy();
    let pool_deb = repo_dir.join("pool/main/k/kestic").join(deb_name.as_ref());
    assert!(pool_deb.is_file(), "(a) missing pool deb");
    for rel in [
        "dists/stable/main/binary-amd64/Packages",
        "dists/stable/main/binary-amd64/Packages.gz",
        "dists/stable/main/dep11/Components-amd64.yml.gz",
        "dists/stable/main/dep11/icons-64x64.tar.gz",
        "dists/stable/main/dep11/icons-128x128.tar.gz",
        "dists/stable/Release",
        "dists/stable/InRelease",
        "dists/stable/Release.gpg",
        "kestic-archive-keyring.gpg",
    ] {
        assert!(repo_dir.join(rel).is_file(), "(a) missing {rel}");
    }
    assert!(tarball.is_file(), "(a) missing apt-repo.tar.gz");
    let packages = fs::read_to_string(repo_dir.join("dists/stable/main/binary-amd64/Packages"))
        .expect("read Packages");
    assert!(
        packages
            .lines()
            .any(|l| l == format!("Filename: pool/main/k/kestic/{deb_name}")),
        "(a) Filename must be pool/main/k/kestic/<deb> without `./`:\n{packages}"
    );

    // (b) DEP-11 YAML contents + appstreamcli convert & validate (0 errors, 0 warnings)
    assert_dep11_valid(tmp.path(), &repo_dir);

    // (c) Scaled 64x64 & 128x128 PNG icons
    for (tar_rel, size) in [
        ("dists/stable/main/dep11/icons-64x64.tar.gz", 64u32),
        ("dists/stable/main/dep11/icons-128x128.tar.gz", 128u32),
    ] {
        let icon_out = Command::new("tar")
            .args(["-xzOf"])
            .arg(repo_dir.join(tar_rel))
            .arg("kestic_kestic.png")
            .output()
            .expect("extract icon png");
        assert!(
            icon_out.status.success(),
            "(c) missing kestic_kestic.png in {tar_rel}"
        );
        assert_scaled_png(&icon_out.stdout, size, tar_rel);
    }

    // (d) Release English RFC-2822 UTC Date, SHA256+SHA512, digest >= SHA-256, empty passphrase test
    assert_release_and_empty_passphrase(&repo_dir);
}

fn assert_release_and_empty_passphrase(repo_dir: &Path) {
    let release = fs::read_to_string(repo_dir.join("dists/stable/Release")).expect("read Release");
    let date_line = release
        .lines()
        .find(|l| l.starts_with("Date: "))
        .expect("(d) Date line");
    assert!(
        (date_line.ends_with(" UTC")
            || date_line.ends_with(" +0000")
            || date_line.ends_with(" GMT"))
            && ["Mon,", "Tue,", "Wed,", "Thu,", "Fri,", "Sat,", "Sun,"]
                .iter()
                .any(|d| date_line.contains(d)),
        "(d) Release Date must be English RFC-2822 UTC even under de_DE.UTF-8: {date_line}"
    );
    assert!(
        release.contains("\nSHA256:\n") && release.contains("\nSHA512:\n"),
        "(d) SHA256+SHA512 required"
    );
    for entry in [
        "main/binary-amd64/Packages",
        "main/binary-amd64/Packages.gz",
        "main/dep11/Components-amd64.yml",
        "main/dep11/Components-amd64.yml.gz",
        "main/dep11/icons-64x64.tar",
        "main/dep11/icons-64x64.tar.gz",
        "main/dep11/icons-128x128.tar",
        "main/dep11/icons-128x128.tar.gz",
    ] {
        assert_eq!(
            release
                .lines()
                .filter(|l| l.ends_with(&format!(" {entry}")))
                .count(),
            2,
            "(d) {entry} must appear in both SHA256 and SHA512:\n{release}"
        );
    }

    let pkt = Command::new("gpg")
        .args(["--batch", "--list-packets"])
        .arg(repo_dir.join("dists/stable/Release.gpg"))
        .output()
        .expect("gpg --list-packets");
    let pkt_str = String::from_utf8_lossy(&pkt.stdout);
    assert!(
        pkt_str.contains("digest algo 8")
            || pkt_str.contains("digest algo 9")
            || pkt_str.contains("digest algo 10"),
        "(d) signature digest must be >= SHA-256:\n{pkt_str}"
    );

    // Also verify empty passphrase & dev `.deb` fallback with --screenshots-tsv via cached real repo
    let cached = cached_real_apt_repo();
    let cached_log = fs::read_to_string(&cached.build_output).expect("read cached build.log");
    assert!(
        !cached_log.contains("BEGIN PGP PRIVATE KEY"),
        "(d) private key leaked into cached empty-passphrase build output"
    );
    assert!(
        cached.repo_dir.join("dists/stable/InRelease").is_file()
            && cached.repo_dir.join("dists/stable/Release").is_file()
            && cached
                .repo_dir
                .join("dists/stable/main/dep11/Components-amd64.yml.gz")
                .is_file(),
        "(d) empty passphrase / dev fallback cached repo missing expected files"
    );
}

/// Configures an isolated non-root APT environment in `apt_dir` pointing at `http://127.0.0.1:<port>`.
fn setup_isolated_apt(
    apt_dir: &Path,
    port: u16,
    keyring: &Path,
    sources_template: &str,
) -> PathBuf {
    for sub in [
        "state/lists/partial",
        "cache/archives/partial",
        "etc/sources.list.d",
        "etc/apt.conf.d",
        "etc/trusted.gpg.d",
        "gnupg",
    ] {
        fs::create_dir_all(apt_dir.join(sub)).expect("mkdir apt subdir");
    }
    fs::set_permissions(apt_dir.join("gnupg"), fs::Permissions::from_mode(0o700))
        .expect("chmod gnupg");
    fs::write(apt_dir.join("state/status"), "").expect("write dpkg status");
    fs::write(apt_dir.join("etc/sources.list"), "").expect("write empty sources.list");
    fs::write(apt_dir.join("etc/trusted.gpg"), "").expect("write empty trusted.gpg");

    // Derive kestic.sources directly from postinst output, swapping only URI and Signed-By
    let sources = sources_template
        .replace(APT_REPO_URL, &format!("http://127.0.0.1:{port}"))
        .replace(KEYRING_ABS_PATH, &keyring.to_string_lossy());
    fs::write(apt_dir.join("etc/sources.list.d/kestic.sources"), sources)
        .expect("write kestic.sources");

    // Copy system 50appstream and enable DEP-11 + DEP-11-icons + DEP-11-icons-large
    let appstream_conf = fs::read_to_string("/etc/apt/apt.conf.d/50appstream")
        .expect("read /etc/apt/apt.conf.d/50appstream");
    fs::write(apt_dir.join("etc/apt.conf.d/50appstream"), &appstream_conf)
        .expect("write 50appstream");
    fs::write(
        apt_dir.join("etc/apt.conf.d/99kestic-dep11"),
        "Acquire::IndexTargets::deb::DEP-11::DefaultEnabled \"true\";\n\
         Acquire::IndexTargets::deb::DEP-11-icons::DefaultEnabled \"true\";\n\
         Acquire::IndexTargets::deb::DEP-11-icons-large::DefaultEnabled \"true\";\n\
         APT::Update::Post-Invoke-Success \"\";\n",
    )
    .expect("write 99kestic-dep11");

    let conf = apt_dir.join("apt.conf");
    fs::write(
        &conf,
        format!(
            "Dir::State \"{d}/state\";\n\
             Dir::State::status \"{d}/state/status\";\n\
             Dir::Cache \"{d}/cache\";\n\
             Dir::Etc \"{d}/etc\";\n\
             Dir::Etc::sourcelist \"{d}/etc/sources.list\";\n\
             Dir::Etc::sourceparts \"{d}/etc/sources.list.d\";\n\
             Dir::Etc::parts \"{d}/etc/apt.conf.d\";\n\
             Dir::Etc::trusted \"{d}/etc/trusted.gpg\";\n\
             Dir::Etc::trustedparts \"{d}/etc/trusted.gpg.d\";\n\
             Acquire::GzipIndexes \"false\";\n\
             Acquire::http::Proxy \"false\";\n\
             APT::Architecture \"amd64\";\n\
             APT::Architectures {{ \"amd64\"; }};\n\
             APT::Sandbox::User \"\";\n\
             {appstream_conf}\n\
             Acquire::IndexTargets::deb::DEP-11::DefaultEnabled \"true\";\n\
             Acquire::IndexTargets::deb::DEP-11-icons::DefaultEnabled \"true\";\n\
             Acquire::IndexTargets::deb::DEP-11-icons-large::DefaultEnabled \"true\";\n\
             APT::Update::Post-Invoke-Success {{}};\n",
            d = apt_dir.display()
        ),
    )
    .expect("write apt.conf");
    conf
}

fn run_apt(
    tool: &str,
    conf: &Path,
    gnupg: &Path,
    args: &[&str],
    cwd: Option<&Path>,
) -> std::process::Output {
    let mut cmd = Command::new(tool);
    cmd.args(args)
        .env("APT_CONFIG", conf)
        .env("GNUPGHOME", gnupg);
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    cmd.output().expect("run apt tool")
}

/// AC-M7-276-4: Serving the generated APT repo over local HTTP (`127.0.0.1:<random-port>`):
/// (a) `gpgv` verifies `InRelease` & `Release.gpg` with the right key and rejects wrong key / tampering;
/// (b) real non-root `apt-get update` with `postinst`-derived `kestic.sources` and DEP-11 targets
/// succeeds, fetches all 4 index/DEP-11 files, `apt-cache show kestic` matches `.deb`, and
/// `apt-get download kestic` succeeds; (c) `apt-get update` fails on wrong key, tampered
/// `InRelease`, tampered `Release.gpg` (with `InRelease` removed), tampered `Packages.gz`,
/// tampered `Components-amd64.yml.gz`, tampered `icons-64x64.tar.gz`, missing signatures, and
/// `apt-get download` fails on tampered `.deb`.
#[test]
fn ac_m7_276_4_real_apt_update_gpgv_and_tamper_rejection() {
    let deb = find_deb_package();
    let tmp = short_tempdir("kestic-276-4");
    let good_gpg = &cached_primary_gpg_key().pub_gpg;
    let wrong_gpg = &cached_secondary_gpg_key().pub_gpg;

    // Deep-copy cached repo so tamper tests mutate only this test's temporary copy.
    let repo_dir = tmp.path().join("repo");
    copy_dir_recursive(&cached_real_apt_repo().repo_dir, &repo_dir);

    // (a) gpgv positive + negative checks
    assert_gpgv_checks(tmp.path(), &repo_dir, good_gpg, wrong_gpg);

    // Derive kestic.sources directly via postinst
    let sources_template = derive_sources_via_postinst(tmp.path());

    // (b) Serve over local HTTP, run real non-root apt-get update, apt-cache show, apt-get download
    let (_server, port) = start_local_http_server(&repo_dir);
    let apt_ok = tmp.path().join("apt-ok");
    let conf_ok = setup_isolated_apt(&apt_ok, port, good_gpg, &sources_template);
    let upd = run_apt(
        "apt-get",
        &conf_ok,
        &apt_ok.join("gnupg"),
        &["update"],
        None,
    );
    assert!(
        upd.status.success(),
        "(b) apt-get update failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&upd.stdout),
        String::from_utf8_lossy(&upd.stderr)
    );
    let lists: Vec<String> = fs::read_dir(apt_ok.join("state/lists"))
        .expect("read lists")
        .filter_map(|e| e.ok().map(|x| x.file_name().to_string_lossy().into_owned()))
        .collect();
    for needle in [
        "Packages",
        "Components-amd64.yml",
        "icons-64x64.tar",
        "icons-128x128.tar",
    ] {
        assert!(
            lists.iter().any(|f| f.contains(needle)),
            "(b) Dir::State::lists missing {needle}, got: {lists:?}\napt stdout:\n{}\napt stderr:\n{}",
            String::from_utf8_lossy(&upd.stdout),
            String::from_utf8_lossy(&upd.stderr)
        );
    }

    let show = run_apt(
        "apt-cache",
        &conf_ok,
        &apt_ok.join("gnupg"),
        &["show", "kestic"],
        None,
    );
    assert!(show.status.success(), "(b) apt-cache show failed");
    let show_text = String::from_utf8_lossy(&show.stdout);
    let deb_name = deb.file_name().expect("deb name").to_string_lossy();
    for expected in [
        "Package: kestic",
        "Architecture: amd64",
        "Homepage: https://swissbite.github.io/kestic/",
        &format!("Filename: pool/main/k/kestic/{deb_name}"),
    ] {
        assert!(
            show_text.contains(expected),
            "(b) apt-cache show missing `{expected}`:\n{show_text}"
        );
    }

    let dl_dir = tmp.path().join("dl");
    fs::create_dir_all(&dl_dir).expect("mkdir dl");
    let dl = run_apt(
        "apt-get",
        &conf_ok,
        &apt_ok.join("gnupg"),
        &["download", "kestic"],
        Some(&dl_dir),
    );
    assert!(
        dl.status.success(),
        "(b) apt-get download kestic failed:\n{}",
        String::from_utf8_lossy(&dl.stderr)
    );
    let downloaded: Vec<PathBuf> = fs::read_dir(&dl_dir)
        .expect("read dl")
        .filter_map(|e| e.ok().map(|x| x.path()))
        .collect();
    assert_eq!(downloaded.len(), 1, "(b) expected 1 downloaded deb");
    assert_eq!(
        fs::read(&downloaded[0]).expect("read dl deb"),
        fs::read(&deb).expect("read orig deb"),
        "(b) downloaded deb bytes differ"
    );

    // (c) Negative tampering & wrong-key tests
    assert_apt_tamper_cases(
        tmp.path(),
        &repo_dir,
        port,
        good_gpg,
        wrong_gpg,
        &sources_template,
        &deb_name,
    );
}

fn run_gpgv(gnupg: &Path, keyring: &Path, extra: &[&str], files: &[&Path]) -> Output {
    let mut cmd = Command::new("gpgv");
    cmd.args(["--homedir"])
        .arg(gnupg)
        .args(["--keyring"])
        .arg(keyring)
        .args(extra);
    for f in files {
        cmd.arg(f);
    }
    cmd.output().expect("run gpgv")
}

fn assert_gpgv_checks(tmp: &Path, repo_dir: &Path, good_gpg: &Path, wrong_gpg: &Path) {
    let gnupg = empty_gnupghome(tmp);
    let inrel = repo_dir.join("dists/stable/InRelease");
    let release = repo_dir.join("dists/stable/Release");
    let rel_gpg = repo_dir.join("dists/stable/Release.gpg");
    let verified = tmp.join("verified-release");

    let ok_in = run_gpgv(
        &gnupg,
        good_gpg,
        &["--output", verified.to_str().unwrap()],
        &[&inrel],
    );
    assert!(
        ok_in.status.success(),
        "(a) gpgv InRelease failed:\n{}",
        String::from_utf8_lossy(&ok_in.stderr)
    );
    assert_eq!(
        fs::read(&verified).expect("read verified"),
        fs::read(&release).expect("read Release"),
        "(a) InRelease payload mismatch"
    );
    assert!(
        run_gpgv(&gnupg, good_gpg, &[], &[&rel_gpg, &release])
            .status
            .success(),
        "(a) gpgv Release.gpg failed"
    );
    assert!(
        !run_gpgv(&gnupg, wrong_gpg, &[], &[&inrel]).status.success(),
        "(a) gpgv must reject wrong key"
    );

    let tampered_in = tmp.join("tampered-InRelease");
    fs::write(
        &tampered_in,
        fs::read_to_string(&inrel)
            .expect("read InRelease")
            .replace("Suite: stable", "Suite: bad"),
    )
    .expect("write");
    assert!(
        !run_gpgv(&gnupg, good_gpg, &[], &[&tampered_in])
            .status
            .success(),
        "(a) gpgv must reject tampered InRelease"
    );

    let tampered_rel = tmp.join("tampered-Release");
    fs::write(
        &tampered_rel,
        fs::read_to_string(&release)
            .expect("read Release")
            .replace("Suite: stable", "Suite: bad"),
    )
    .expect("write");
    assert!(
        !run_gpgv(&gnupg, good_gpg, &[], &[&rel_gpg, &tampered_rel])
            .status
            .success(),
        "(a) gpgv must reject tampered Release"
    );
}

fn assert_apt_tamper_cases(
    base: &Path,
    repo_dir: &Path,
    port: u16,
    good_gpg: &Path,
    wrong_gpg: &Path,
    sources_template: &str,
    deb_name: &str,
) {
    let run_update = |label: &str, keyring: &Path| {
        let dir = base.join(format!("apt-{label}"));
        let conf = setup_isolated_apt(&dir, port, keyring, sources_template);
        run_apt("apt-get", &conf, &dir.join("gnupg"), &["update"], None)
    };
    assert!(
        !run_update("wrong-key", wrong_gpg).status.success(),
        "(c) apt-get update must fail with wrong key"
    );

    let check_tamper = |label: &str, rel: &str, mutator: &dyn Fn(&[u8]) -> Vec<u8>| {
        let target = repo_dir.join(rel);
        let orig = fs::read(&target).expect("read orig");
        fs::write(&target, mutator(&orig)).expect("write tampered");
        let out = run_update(&format!("tamper-{label}"), good_gpg);
        fs::write(&target, &orig).expect("restore orig");
        assert!(
            !out.status.success(),
            "(c) apt-get update succeeded despite tampered {label} ({rel})"
        );
    };
    let flip_last = |b: &[u8]| {
        let mut v = b.to_vec();
        if let Some(last) = v.last_mut() {
            *last ^= 0xFF;
        }
        v
    };
    check_tamper("inrelease", "dists/stable/InRelease", &|b| {
        String::from_utf8_lossy(b)
            .replace("Suite: stable", "Suite: evil")
            .into_bytes()
    });
    check_tamper(
        "packages-gz",
        "dists/stable/main/binary-amd64/Packages.gz",
        &flip_last,
    );
    check_tamper(
        "dep11-yml",
        "dists/stable/main/dep11/Components-amd64.yml.gz",
        &flip_last,
    );
    check_tamper(
        "dep11-icons",
        "dists/stable/main/dep11/icons-64x64.tar.gz",
        &flip_last,
    );

    let inrelease = repo_dir.join("dists/stable/InRelease");
    let release_gpg = repo_dir.join("dists/stable/Release.gpg");
    let orig_in = fs::read(&inrelease).expect("read InRelease");
    let orig_gpg = fs::read(&release_gpg).expect("read Release.gpg");
    fs::remove_file(&inrelease).expect("remove InRelease");
    fs::write(
        &release_gpg,
        b"-----BEGIN PGP SIGNATURE-----\ncorrupt\n-----END PGP SIGNATURE-----\n",
    )
    .expect("tamper Release.gpg");
    assert!(
        !run_update("tamper-release-gpg", good_gpg).status.success(),
        "(c) apt-get update must fail on tampered Release.gpg"
    );
    fs::remove_file(&release_gpg).expect("remove Release.gpg");
    assert!(
        !run_update("tamper-nosig", good_gpg).status.success(),
        "(c) apt-get update must fail when signatures are missing"
    );
    fs::write(&inrelease, &orig_in).expect("restore InRelease");
    fs::write(&release_gpg, &orig_gpg).expect("restore Release.gpg");

    let pool_deb = repo_dir.join("pool/main/k/kestic").join(deb_name);
    let orig_deb = fs::read(&pool_deb).expect("read pool deb");
    let d_dl = base.join("apt-tamper-deb");
    let c_dl = setup_isolated_apt(&d_dl, port, good_gpg, sources_template);
    assert!(
        run_apt("apt-get", &c_dl, &d_dl.join("gnupg"), &["update"], None)
            .status
            .success()
    );
    let mut bad_deb = orig_deb.clone();
    bad_deb[0] ^= 0xFF;
    fs::write(&pool_deb, &bad_deb).expect("tamper deb");
    let dl_out = run_apt(
        "apt-get",
        &c_dl,
        &d_dl.join("gnupg"),
        &["download", "kestic"],
        Some(&d_dl),
    );
    fs::write(&pool_deb, &orig_deb).expect("restore deb");
    assert!(
        !dl_out.status.success(),
        "(c) apt-get download must reject tampered .deb"
    );
}

/// AC-M7-276-5: `scripts/build-apt-repo.py unpack` verifies `InRelease`, `Release.gpg`,
/// `SHA256SUMS`, `Release` index hashes, and `.deb` hashes against `.asc` or `.gpg` `--verify-key`,
/// extracts atomically with safe modes, and rejects malicious or tampered archives without leaving
/// partial output or overwriting a pre-existing destination on failure.
#[test]
fn ac_m7_276_5_safe_tarball_unpack_and_signature_check() {
    let tmp = short_tempdir("kestic-276-5");
    let primary = cached_primary_gpg_key();
    let wrong_gpg = &cached_secondary_gpg_key().pub_gpg;
    let cached = cached_dummy_apt_tarball();
    let tarball = &cached.tarball;
    let sums = &cached.sha256sums;

    // (a) Valid unpack with both .asc and .gpg keys + --sha256sums
    for (tag, key) in [("asc", &primary.pub_asc), ("gpg", &primary.pub_gpg)] {
        let dest = tmp.path().join(format!("dest-{tag}"));
        let out = run_unpack(tarball, &dest, key, Some(sums));
        assert!(
            out.status.success(),
            "(a) unpack with {tag} failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let inrel = dest.join("dists/stable/InRelease");
        assert!(inrel.is_file(), "(a) unpacked InRelease missing");
        let fmode = fs::metadata(&inrel).expect("stat").permissions().mode() & 0o777;
        let dmode = fs::metadata(dest.join("dists/stable"))
            .expect("stat")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(fmode, 0o644, "(a) unpacked file mode must be 0644");
        assert_eq!(dmode, 0o755, "(a) unpacked dir mode must be 0755");
    }

    // (b) Existing dest preserved on wrong key, bad SHA256SUMS, and symlink dest refused
    let preserved = tmp.path().join("preserved-dest");
    fs::create_dir_all(&preserved).expect("mkdir preserved");
    fs::write(preserved.join("sentinel.txt"), "original\n").expect("write sentinel");

    let fail_key = run_unpack(tarball, &preserved, wrong_gpg, None);
    assert!(
        !fail_key.status.success(),
        "(b) unpack must reject wrong key"
    );
    assert_eq!(
        fs::read_to_string(preserved.join("sentinel.txt")).expect("read sentinel"),
        "original\n",
        "(b) pre-existing dest must remain untouched on failure"
    );

    let bad_sums = tmp.path().join("BAD_SHA256SUMS");
    fs::write(
        &bad_sums,
        "0000000000000000000000000000000000000000000000000000000000000000  apt-repo.tar.gz\n",
    )
    .expect("write bad sums");
    let fail_sums = run_unpack(tarball, &preserved, &primary.pub_gpg, Some(&bad_sums));
    assert!(
        !fail_sums.status.success(),
        "(b) unpack must reject bad SHA256SUMS"
    );
    assert_eq!(
        fs::read_to_string(preserved.join("sentinel.txt")).expect("read"),
        "original\n"
    );

    let sym_dest = tmp.path().join("sym-dest");
    symlink(&preserved, &sym_dest).expect("symlink dest");
    let fail_sym = run_unpack(tarball, &sym_dest, &primary.pub_gpg, None);
    assert!(
        !fail_sym.status.success(),
        "(b) unpack must refuse symlink dest"
    );
    assert_eq!(
        fs::read_to_string(preserved.join("sentinel.txt")).expect("read"),
        "original\n"
    );

    // Symlinked ancestor directory, regular-file dest, leading-blank .asc key, stdlib-only check
    assert_unpack_extra_guards(tmp.path(), tarball, &primary.pub_asc, &primary.pub_gpg);
}

fn assert_unpack_extra_guards(tmp: &Path, tarball: &Path, pub_asc: &Path, pub_gpg: &Path) {
    // Symlinked ancestor directory must be refused before mkdir creates subdirs outside
    let outside = tmp.join("outside");
    fs::create_dir_all(&outside).expect("mkdir outside");
    let sym_parent = tmp.join("sym-parent");
    symlink(&outside, &sym_parent).expect("symlink parent");
    let nested_dest = sym_parent.join("sub/apt");
    let fail_anc = run_unpack(tarball, &nested_dest, pub_gpg, None);
    assert!(
        !fail_anc.status.success(),
        "(b) unpack must refuse symlinked ancestor directory"
    );
    assert!(
        !outside.join("sub").exists(),
        "(b) unpack created directory through symlinked ancestor"
    );

    // Existing regular file at dest refused cleanly without overwriting or leaving backup
    let reg_dest = tmp.join("regular-file-dest");
    fs::write(&reg_dest, "keep-file\n").expect("write reg dest");
    let fail_reg = run_unpack(tarball, &reg_dest, pub_gpg, None);
    assert!(
        !fail_reg.status.success(),
        "(b) unpack must refuse non-directory destination"
    );
    assert_eq!(
        fs::read_to_string(&reg_dest).expect("read reg dest"),
        "keep-file\n",
        "(b) regular file at dest was modified"
    );

    // Leading blank line before ASCII-armored verify key works cleanly
    let blank_asc = tmp.join("leading-blank.asc");
    fs::write(
        &blank_asc,
        format!("\n\n{}", fs::read_to_string(pub_asc).expect("read pub_asc")),
    )
    .expect("write blank asc");
    let ok_blank = run_unpack(tarball, &tmp.join("dest-blank-asc"), &blank_asc, None);
    assert!(
        ok_blank.status.success(),
        "(a) unpack must accept ASCII-armored key with leading blank lines:\n{}",
        String::from_utf8_lossy(&ok_blank.stderr)
    );

    // Python stdlib-only check (AC-M7-276-5)
    let py_check = r#"
import ast, pathlib, sys
tree = ast.parse(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
stdlib = set(sys.stdlib_module_names)
bad = []
for node in ast.walk(tree):
    if isinstance(node, ast.Import):
        for alias in node.names:
            top = alias.name.split(".")[0]
            if top not in stdlib:
                bad.append(top)
    elif isinstance(node, ast.ImportFrom) and node.module:
        top = node.module.split(".")[0]
        if top not in stdlib:
            bad.append(top)
assert not bad, f"non-stdlib imports: {sorted(set(bad))}"
"#;
    let out = Command::new("python3")
        .args(["-c", py_check])
        .arg(builder_script())
        .output()
        .expect("check stdlib imports");
    assert!(
        out.status.success(),
        "(a) build-apt-repo.py must use Python stdlib only:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
