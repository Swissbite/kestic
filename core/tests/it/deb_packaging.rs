// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Unit and integration tests for `.deb` packaging, QML Depends, notifyrc, autostart,
//! `Suggests`/`gpgv`, Qt 6.10 compatibility, AppStream metainfo, man pages, CLI hardening,
//! offline HTML handbook, systemd user shutdown drop-in, and the signed APT repository.

mod apt_keyrings_and_scripts;
mod apt_repo_http;
mod binary_hardening;
mod cli;
mod docs_html;
mod manpage;
mod metainfo;

use kestic_test_support::process::KillOnDrop;
use kestic_test_support::tools::short_tempdir;
use kestic_test_support::workspace::{find_kestic_binary, find_target_dir, workspace_root};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

const DROPIN_REL: &str =
    "usr/lib/systemd/user/app-net.daester.Kestic.daemon@autostart.service.d/shutdown.conf";

pub(super) const TEST_PASSPHRASE: &str = "p@ss 'with' \"spaces\" & $1!";

pub(super) struct TestGpgKey {
    pub(super) sec_asc: PathBuf,
    pub(super) pub_asc: PathBuf,
    pub(super) pub_gpg: PathBuf,
}

pub(super) fn builder_script() -> PathBuf {
    workspace_root().join("scripts/build-apt-repo.py")
}

pub(super) fn empty_gnupghome(dir: &Path) -> PathBuf {
    let home = dir.join("gnupg-empty");
    fs::create_dir_all(&home).expect("create empty gnupghome");
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).expect("chmod 700 gnupghome");
    home
}

pub(super) fn kill_gpg_agent(gnupghome: &Path) {
    let status = Command::new("gpgconf")
        .arg("--homedir")
        .arg(gnupghome)
        .args(["--kill", "gpg-agent"])
        .status()
        .expect("run gpgconf --kill gpg-agent");
    assert!(
        status.success(),
        "gpgconf --kill gpg-agent failed for {} with {status}",
        gnupghome.display()
    );
}

/// Generates a disposable Ed25519 signing key in a short `/tmp` homedir (so `gpg-agent` sockets
/// stay under the 108-byte `AF_UNIX` limit), exports `(sec.asc, pub.asc, pub.gpg)` into `out_dir`,
/// stops `gpg-agent`, and drops the temp homedir before returning.
fn generate_test_gpg_key_into(out_dir: &Path, name: &str, email: &str, passphrase: &str) {
    struct GpgAgentGuard<'a>(&'a Path);
    impl Drop for GpgAgentGuard<'_> {
        fn drop(&mut self) {
            if std::thread::panicking() {
                let _ = Command::new("gpgconf")
                    .arg("--homedir")
                    .arg(self.0)
                    .args(["--kill", "gpg-agent"])
                    .status();
            } else {
                kill_gpg_agent(self.0);
            }
        }
    }

    let temp = short_tempdir("kestic-gpg-gen");
    let home = temp.path().join("h");
    fs::create_dir_all(&home).expect("create gnupg home");
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).expect("chmod 700 gnupg");
    let _agent_guard = GpgAgentGuard(&home);

    let mut batch = format!(
        "Key-Type: eddsa\nKey-Curve: ed25519\nKey-Usage: sign\nName-Real: {name}\nName-Email: {email}\nExpire-Date: 0\n"
    );
    if passphrase.is_empty() {
        batch.push_str("%no-protection\n");
    } else {
        batch.push_str(&format!("Passphrase: {passphrase}\n"));
    }
    batch.push_str("%commit\n");

    let mut gen_cmd = Command::new("gpg")
        .arg("--homedir")
        .arg(&home)
        .args(["--batch", "--pinentry-mode", "loopback", "--gen-key"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn gpg --gen-key");
    gen_cmd
        .stdin
        .take()
        .expect("stdin")
        .write_all(batch.as_bytes())
        .expect("write gpg batch");
    let out = gen_cmd.wait_with_output().expect("wait gpg --gen-key");
    assert!(
        out.status.success(),
        "gpg --gen-key failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let sec_asc = out_dir.join("sec.asc");
    let pub_asc = out_dir.join("pub.asc");
    let pub_gpg = out_dir.join("pub.gpg");

    let mut exp_sec = Command::new("gpg")
        .arg("--homedir")
        .arg(&home)
        .args([
            "--batch",
            "--yes",
            "--pinentry-mode",
            "loopback",
            "--passphrase-fd",
            "0",
            "--armor",
            "--export-secret-keys",
            "--output",
        ])
        .arg(&sec_asc)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn gpg --export-secret-keys");
    exp_sec
        .stdin
        .take()
        .expect("stdin")
        .write_all(passphrase.as_bytes())
        .expect("write passphrase");
    let sec_out = exp_sec
        .wait_with_output()
        .expect("wait gpg --export-secret-keys");
    assert!(
        sec_out.status.success(),
        "gpg --export-secret-keys failed:\n{}",
        String::from_utf8_lossy(&sec_out.stderr)
    );

    for (args, dest) in [
        (
            &["--batch", "--yes", "--armor", "--export", "-o"][..],
            &pub_asc,
        ),
        (&["--batch", "--yes", "--export", "-o"][..], &pub_gpg),
    ] {
        let out = Command::new("gpg")
            .arg("--homedir")
            .arg(&home)
            .args(args)
            .arg(dest)
            .output()
            .expect("export public key");
        assert!(
            out.status.success(),
            "gpg export failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn cached_gpg_key(slot: &str, name: &str, email: &str, passphrase: &str) -> TestGpgKey {
    let mut hasher = Sha256::new();
    for part in [
        name,
        email,
        if passphrase.is_empty() {
            "empty"
        } else {
            "pass"
        },
        passphrase,
    ] {
        hasher.update(part.as_bytes());
        hasher.update([0u8]);
    }
    let key = format!("apt-gpg-{slot}-{}", &sha256_hex(&hasher.finalize())[..16]);
    let dir = cached_fixture_dir(&key, |staging| {
        generate_test_gpg_key_into(staging, name, email, passphrase);
    });
    TestGpgKey {
        sec_asc: dir.join("sec.asc"),
        pub_asc: dir.join("pub.asc"),
        pub_gpg: dir.join("pub.gpg"),
    }
}

pub(super) fn cached_primary_gpg_key() -> &'static TestGpgKey {
    static KEY: OnceLock<TestGpgKey> = OnceLock::new();
    KEY.get_or_init(|| cached_gpg_key("primary", "GoodKey", "good@example.invalid", ""))
}

pub(super) fn cached_secondary_gpg_key() -> &'static TestGpgKey {
    static KEY: OnceLock<TestGpgKey> = OnceLock::new();
    KEY.get_or_init(|| cached_gpg_key("secondary", "WrongKey", "wrong@example.invalid", ""))
}

pub(super) fn cached_passphrase_gpg_key() -> &'static TestGpgKey {
    static KEY: OnceLock<TestGpgKey> = OnceLock::new();
    KEY.get_or_init(|| {
        cached_gpg_key(
            "passphrase",
            "KesticTest",
            "test@example.invalid",
            TEST_PASSPHRASE,
        )
    })
}

pub(super) fn find_deb_package() -> PathBuf {
    static DEB_PATH: OnceLock<PathBuf> = OnceLock::new();
    DEB_PATH
        .get_or_init(|| {
            let deb_dir = find_target_dir().join("debian");
            let entries = fs::read_dir(&deb_dir).unwrap_or_else(|e| {
                panic!(
                    "target/debian not readable at {} ({}); run `just deb` or `just verify` first",
                    deb_dir.display(),
                    e
                )
            });

            let mut debs: Vec<PathBuf> = entries
                .filter_map(std::result::Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("kestic_") && n.ends_with(".deb"))
                })
                .collect();
            // The newest package: version strings do not sort as text (`~m6.9` after `~m6.10`).
            debs.sort_by_key(|p| fs::metadata(p).and_then(|m| m.modified()).ok());
            debs.pop().unwrap_or_else(|| {
                panic!(
                    "no kestic_*.deb found in {}; run `just deb` or `just verify` first",
                    deb_dir.display()
                )
            })
        })
        .clone()
}

pub(super) fn deb_cache_key_suffix() -> String {
    static SUFFIX: OnceLock<String> = OnceLock::new();
    SUFFIX
        .get_or_init(|| {
            let deb_path = find_deb_package();
            let deb_name = deb_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("kestic.deb");
            let mut hasher = Sha256::new();
            update_hash_with_file(&mut hasher, "deb", &deb_path);
            let digest = sha256_hex(&hasher.finalize());
            format!("{deb_name}-{}", &digest[..16])
        })
        .clone()
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

pub(super) fn update_hash_with_file(hasher: &mut Sha256, label: &str, path: &Path) {
    let bytes = fs::read(path).unwrap_or_else(|e| panic!("read {label} ({}): {e}", path.display()));
    hasher.update(label.as_bytes());
    hasher.update([0u8]);
    hasher.update((bytes.len() as u64).to_le_bytes());
    hasher.update(&bytes);
}

pub(super) fn fixture_cache_base() -> PathBuf {
    let run = std::env::var("KESTIC_TEST_FIXTURE_RUN")
        .ok()
        .filter(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .unwrap_or_else(|| "local".to_string());
    find_target_dir().join("kestic-test-fixtures").join(run)
}

/// Cross-process read-only fixture directory cached under `target/kestic-test-fixtures/<run>/<key>`.
/// Uses atomic staging directory creation, a `.ready` marker, and rename with race handling.
pub(super) fn cached_fixture_dir(key: &str, build: impl FnOnce(&Path)) -> PathBuf {
    let base = fixture_cache_base();
    fs::create_dir_all(&base).expect("create fixture cache dir");

    let cache_dir = base.join(key);
    let ready = cache_dir.join(".ready");
    if !ready.is_file() {
        let staging = tempfile::Builder::new()
            .prefix(&format!("{key}.staging."))
            .tempdir_in(&base)
            .expect("create fixture staging dir");
        build(staging.path());
        fs::write(staging.path().join(".ready"), b"ok").expect("write fixture ready marker");
        match fs::rename(staging.path(), &cache_dir) {
            Ok(()) => {
                std::mem::forget(staging);
            }
            Err(_) if ready.is_file() => {}
            Err(e) => {
                panic!(
                    "failed to install cached fixture at {}: {e}",
                    cache_dir.display()
                );
            }
        }
    }
    cache_dir
}

/// Deep-copies a directory tree (no hard links or symlinks shared with the source) so tests may
/// mutate files inside their own temporary copy safely.
pub(super) fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap_or_else(|e| panic!("mkdir {}: {e}", dst.display()));
    for entry in fs::read_dir(src).unwrap_or_else(|e| panic!("read_dir {}: {e}", src.display())) {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        let target = dst.join(entry.file_name());
        let file_type = entry.file_type().expect("file_type");
        if file_type.is_dir() {
            copy_dir_recursive(&path, &target);
        } else {
            fs::copy(&path, &target)
                .unwrap_or_else(|e| panic!("copy {} -> {}: {e}", path.display(), target.display()));
        }
    }
}

/// Shared read-only unpacked root of the current `.deb` package, cached in-process via
/// [`OnceLock`] and across `nextest` processes under `target/kestic-test-fixtures/`. Tests that
/// write scratch files must allocate their own `short_tempdir`.
pub(super) fn unpacked_deb_root() -> &'static Path {
    static UNPACKED: OnceLock<PathBuf> = OnceLock::new();
    UNPACKED
        .get_or_init(|| {
            let deb_path = find_deb_package();
            let key = format!("deb-unpacked-{}", deb_cache_key_suffix());
            let cache_dir = cached_fixture_dir(&key, |staging| {
                let staging_root = staging.join("root");
                fs::create_dir_all(&staging_root).expect("create .deb staging root");
                let status = Command::new("dpkg-deb")
                    .arg("-x")
                    .arg(&deb_path)
                    .arg(&staging_root)
                    .status()
                    .expect("run dpkg-deb -x");
                assert!(status.success(), "dpkg-deb -x failed");
            });
            cache_dir.join("root")
        })
        .as_path()
}

/// Shared read-only unpacked `DEBIAN/` control directory of the current `.deb` package.
pub(super) fn unpacked_deb_control_dir() -> &'static Path {
    static CTRL: OnceLock<PathBuf> = OnceLock::new();
    CTRL.get_or_init(|| {
        let deb_path = find_deb_package();
        let key = format!("deb-ctrl-{}", deb_cache_key_suffix());
        let cache_dir = cached_fixture_dir(&key, |staging| {
            let ctrl_dir = staging.join("ctrl");
            let status = Command::new("dpkg-deb")
                .arg("-e")
                .arg(&deb_path)
                .arg(&ctrl_dir)
                .status()
                .expect("run dpkg-deb -e");
            assert!(status.success(), "dpkg-deb -e failed");
        });
        cache_dir.join("ctrl")
    })
    .as_path()
}

/// Path to the read-only `/usr/bin/kestic` binary inside [`unpacked_deb_root`].
pub(super) fn shipped_binary() -> PathBuf {
    unpacked_deb_root().join("usr/bin/kestic")
}

pub(super) fn deb_control() -> &'static str {
    static CONTROL: OnceLock<String> = OnceLock::new();
    CONTROL.get_or_init(|| {
        let out = Command::new("dpkg-deb")
            .arg("-f")
            .arg(find_deb_package())
            .output()
            .expect("run dpkg-deb -f");
        assert!(out.status.success(), "dpkg-deb -f failed");
        String::from_utf8_lossy(&out.stdout).into_owned()
    })
}

pub(super) fn deb_contents() -> &'static str {
    static CONTENTS: OnceLock<String> = OnceLock::new();
    CONTENTS.get_or_init(|| {
        let out = Command::new("dpkg-deb")
            .arg("-c")
            .arg(find_deb_package())
            .output()
            .expect("run dpkg-deb -c");
        assert!(out.status.success(), "dpkg-deb -c failed");
        String::from_utf8_lossy(&out.stdout).into_owned()
    })
}

pub(super) fn undefined_dynamic_symbols(path: &Path) -> String {
    let out = Command::new("nm")
        .args(["-D", "--undefined-only"])
        .arg(path)
        .output()
        .expect("run nm");
    assert!(out.status.success(), "nm failed on {}", path.display());
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Directory of a tool installation: the variable if set, else the default below `$HOME`. The
/// `deb` recipe in the justfile resolves the same directories for its path remapping.
pub(super) fn tool_home(var: &str, default_below_home: &str) -> PathBuf {
    std::env::var_os(var).filter(|v| !v.is_empty()).map_or_else(
        || PathBuf::from(std::env::var_os("HOME").expect("HOME set")).join(default_below_home),
        PathBuf::from,
    )
}

/// Starts a local HTTP/1.1 static server on `127.0.0.1:0` serving `root`; killed on drop.
pub(super) fn start_local_http_server(root: &Path) -> (KillOnDrop, u16) {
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

/// `Depends`, `Recommends` and `Suggests` of the `.deb` as lists of package names, alternatives
/// (`a | b`) included.
pub(super) fn control_field(control: &str, field: &str) -> Vec<String> {
    let prefix = format!("{field}: ");
    let Some(value) = control.lines().find_map(|l| l.strip_prefix(&prefix)) else {
        return Vec::new();
    };
    value
        .split([',', '|'])
        .filter_map(|p| p.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

/// One alternative of a `Depends` entry: package name and the version relation, if any
/// (`("libqt6qml6", Some((">=", "6.10")))`).
type Relation = (String, Option<(String, String)>);

/// All alternatives of the `Depends` field, `a (>= 1) | b` split into its parts.
fn depends_relations(control: &str) -> Vec<Relation> {
    let Some(value) = control.lines().find_map(|l| l.strip_prefix("Depends: ")) else {
        return Vec::new();
    };
    value
        .split([',', '|'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|part| {
            let (name, rest) = part.split_once(' ').unwrap_or((part, ""));
            let version = rest
                .trim()
                .strip_prefix('(')
                .and_then(|r| r.strip_suffix(')'))
                .and_then(|r| r.trim().split_once(' '))
                .map(|(op, v)| (op.to_string(), v.trim().to_string()));
            (name.to_string(), version)
        })
        .collect()
}

/// `6.10.2` → `[6, 10, 2]`; a Debian revision or epoch is not expected in the Qt bounds.
fn version_parts(version: &str) -> Vec<u32> {
    version
        .split('.')
        .map(|p| p.parse().unwrap_or_else(|_| panic!("version {version}")))
        .collect()
}

/// Parses all non-empty, non-comment `(section, key, value)` entries in a systemd unit/drop-in.
fn unit_entries(content: &str) -> Vec<(String, String, String)> {
    let mut section = String::new();
    let mut entries = Vec::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = name.trim().to_string();
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .unwrap_or_else(|| panic!("invalid systemd drop-in line: {line}"));
        entries.push((
            section.clone(),
            key.trim().to_string(),
            value.trim().to_string(),
        ));
    }
    entries
}

/// AC-M0-05-2: Unit check for autostart desktop entry contents (`TryExec=/usr/bin/kestic`,
/// `Exec=kestic daemon --autostart`), desktop-file validation, and immediate exit without config.
#[test]
fn ac_m0_05_2_autostart_entry_contains_tryexec_and_exec() {
    let root = workspace_root();

    let autostart_path = root.join("packaging/net.daester.Kestic.daemon.desktop");
    let gui_desktop_path = root.join("packaging/net.daester.Kestic.desktop");

    let autostart = fs::read_to_string(&autostart_path).expect("read daemon autostart desktop");
    assert!(
        autostart
            .lines()
            .any(|l| l == "Exec=kestic daemon --autostart"),
        "autostart entry must contain Exec=kestic daemon --autostart"
    );
    assert!(
        autostart.lines().any(|l| l == "TryExec=/usr/bin/kestic"),
        "autostart entry must contain TryExec=/usr/bin/kestic"
    );

    let validate = Command::new("desktop-file-validate")
        .arg(&autostart_path)
        .arg(&gui_desktop_path)
        .output()
        .expect("run desktop-file-validate");
    assert!(
        validate.status.success(),
        "desktop-file-validate failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&validate.stdout),
        String::from_utf8_lossy(&validate.stderr)
    );

    // Also verify `kestic daemon --autostart` exits 0 immediately when no config exists (NFR-11).
    let temp = short_tempdir("kestic-m0-s05-bin");
    fs::create_dir_all(temp.path().join("cfg")).expect("create cfg dir");
    fs::create_dir_all(temp.path().join("home")).expect("create home dir");

    let out = Command::new(find_kestic_binary())
        .args(["daemon", "--autostart"])
        .env("HOME", temp.path().join("home"))
        .env("XDG_CONFIG_HOME", temp.path().join("cfg"))
        .env("QT_QPA_PLATFORM", "offscreen")
        .output()
        .expect("run kestic daemon --autostart");
    assert!(
        out.status.success(),
        "kestic daemon --autostart without config must exit 0, got {:?}",
        out.status.code()
    );
}

/// AC-M0-05-1 & AC-M0-05-2: Inspect built `.deb` via `dpkg-deb -I`, `dpkg-deb -c`, and `dpkg-deb -e`
/// for QML Depends, restic Recommends, notifyrc, GUI desktop, and `/etc/xdg/autostart` Conffile.
#[test]
fn ac_m0_05_1_deb_contains_qml_depends_recommends_notifyrc_and_autostart() {
    let deb_path = find_deb_package();

    let info_out = Command::new("dpkg-deb")
        .arg("-I")
        .arg(&deb_path)
        .output()
        .expect("run dpkg-deb -I");
    assert!(info_out.status.success(), "dpkg-deb -I failed");
    let info = String::from_utf8_lossy(&info_out.stdout);

    for required_dep in [
        "qml6-module-org-kde-kirigami (>= 6.24)",
        "qml6-module-org-kde-kirigamiaddons-datetime (>= 1.11)",
        "qml6-module-org-kde-kirigamiaddons-tableview (>= 1.11)",
    ] {
        assert!(
            info.contains(required_dep),
            ".deb Depends missing `{required_dep}` in:\n{info}"
        );
    }
    assert!(
        info.contains("Recommends: restic (>= 0.18.0)"),
        ".deb missing `Recommends: restic (>= 0.18.0)` in:\n{info}"
    );

    let contents = deb_contents();

    for required_file in [
        "./usr/bin/kestic",
        "./usr/share/knotifications6/kestic.notifyrc",
        "./usr/share/applications/net.daester.Kestic.desktop",
        "./etc/xdg/autostart/net.daester.Kestic.daemon.desktop",
        "./usr/share/icons/hicolor/scalable/apps/kestic.svg",
        "./usr/share/icons/hicolor/scalable/status/kestic-symbolic.svg",
        "./usr/share/locale/de/LC_MESSAGES/kestic.mo",
    ] {
        assert!(
            contents.contains(required_file),
            ".deb missing packaged file `{required_file}` in:\n{contents}"
        );
    }

    // Verify /etc/xdg/autostart/net.daester.Kestic.daemon.desktop is marked as a dpkg conffile.
    let conffiles =
        fs::read_to_string(unpacked_deb_control_dir().join("conffiles")).expect("read conffiles");
    assert!(
        conffiles
            .lines()
            .any(|l| l.trim() == "/etc/xdg/autostart/net.daester.Kestic.daemon.desktop"),
        "autostart desktop file must be listed in conffiles, got:\n{conffiles}"
    );
}

/// M5-S04: the `.deb` suggests `rclone` and `openssh-client` and neither depends on nor
/// recommends them; a missing program stays «needs installation» at run time.
#[test]
fn m5_s04_deb_suggests_rclone_and_openssh_client_only() {
    let control = deb_control();

    let suggests = control_field(control, "Suggests");
    assert!(
        suggests.contains(&"rclone".to_string()),
        "Suggests lacks rclone:\n{control}"
    );
    assert!(
        suggests.contains(&"openssh-client".to_string()),
        "Suggests lacks openssh-client:\n{control}"
    );
    assert!(
        suggests.contains(&"fuse3".to_string()),
        "Suggests lacks fuse3:\n{control}"
    );
    for field in ["Depends", "Recommends"] {
        let packages = control_field(control, field);
        assert!(
            !packages.contains(&"rclone".to_string()),
            "{field} must not name rclone:\n{control}"
        );
        assert!(
            !packages.contains(&"openssh-client".to_string()),
            "{field} must not name openssh-client:\n{control}"
        );
        assert!(
            !packages.contains(&"fuse3".to_string()),
            "{field} must not name fuse3:\n{control}"
        );
    }
}

/// AC-M5-06-13 (a): the `.deb` depends on `gpgv`, which checks the signature of a downloaded
/// restic.
#[test]
fn m5_s06_deb_depends_on_gpgv() {
    let control = deb_control();

    // (a)
    assert!(
        control_field(control, "Depends").contains(&"gpgv".to_string()),
        "Depends lacks gpgv:\n{control}"
    );
}

/// AC-M6-22-1: the `.deb` installs next to any Qt from 6.10 on: (a) `Depends` names no
/// `qt6-*-private-abi` package (they pin one exact Qt patch version), (b) the shipped binary
/// imports no symbol of Qt's private API, and (c) the Qt libraries are bounded only from below,
/// Qt core and QML from exactly 6.10 on, the requirement of NFR-01.
#[test]
fn ac_m6_22_1_deb_needs_qt_6_10_without_private_abi() {
    let control = deb_control();
    let depends = depends_relations(control);
    let shipped = shipped_binary();

    // (a)
    let private_abi: Vec<&Relation> = depends
        .iter()
        .filter(|(name, _)| name.ends_with("-private-abi"))
        .collect();
    assert!(
        private_abi.is_empty(),
        "Depends pins a private Qt ABI {private_abi:?}:\n{control}"
    );

    // (b)
    let objdump = Command::new("objdump")
        .arg("-T")
        .arg(&shipped)
        .output()
        .expect("run objdump -T");
    assert!(objdump.status.success(), "objdump -T failed");
    let private_symbols: Vec<String> = String::from_utf8_lossy(&objdump.stdout)
        .lines()
        .filter(|l| l.contains("Qt_6_PRIVATE_API"))
        .map(str::to_string)
        .collect();
    assert!(
        private_symbols.is_empty(),
        "shipped kestic imports private Qt symbols:\n{}",
        private_symbols.join("\n")
    );

    // (c) no Qt package with an upper bound or an exact version
    let qt: Vec<&Relation> = depends
        .iter()
        .filter(|(name, _)| name.starts_with("libqt6") || name.starts_with("qt6-"))
        .collect();
    let bounded_above: Vec<&&Relation> = qt
        .iter()
        .filter(|(_, v)| v.as_ref().is_some_and(|(op, _)| op != ">=" && op != ">>"))
        .collect();
    assert!(
        bounded_above.is_empty(),
        "Qt packages with an upper bound or exact version {bounded_above:?}:\n{control}"
    );
    // (c) Qt core and QML from 6.10 on: the highest lower bound, manual or from shlibdeps
    for library in ["libqt6core6", "libqt6qml6"] {
        let floor = qt
            .iter()
            .filter(|(name, _)| name.starts_with(library))
            .filter_map(|(_, v)| v.as_ref())
            .filter(|(op, _)| op == ">=")
            .map(|(_, v)| version_parts(v))
            .max();
        assert_eq!(
            floor,
            Some(vec![6, 10]),
            "Depends must require {library}* from 6.10 on, no lower or higher:\n{control}"
        );
    }
}

/// AC-M9-216-2 (c) & AC-M9-216-4: The `.deb` installs every `po/<lang>/kestic.po` plus generated
/// `de_CH` and `de_LI` under `/usr/share/locale/<lang>/LC_MESSAGES/kestic.mo`, and ships
/// localized `.desktop` and `kestic.notifyrc` files passing `desktop-file-validate`.
#[test]
fn ac_m9_216_2_and_4_deb_ships_all_locales_and_localized_desktop_files() {
    let root = workspace_root();
    let mut expected_langs: BTreeSet<String> =
        kestic_test_support::po::discover_po_catalogs(&root.join("po"))
            .into_keys()
            .collect();
    if expected_langs.contains("de") {
        expected_langs.insert("de_CH".to_string());
        expected_langs.insert("de_LI".to_string());
    }
    assert!(
        expected_langs.contains("de")
            && expected_langs.contains("de_CH")
            && expected_langs.contains("de_LI"),
        "expected de, de_CH, de_LI in {expected_langs:?}"
    );

    let contents = deb_contents();

    for lang in &expected_langs {
        let rel = format!("./usr/share/locale/{lang}/LC_MESSAGES/kestic.mo");
        assert!(
            contents.contains(&rel),
            "AC-M9-216-2 (c): .deb missing `{rel}` in:\n{contents}"
        );
    }

    let deb_root = unpacked_deb_root();
    let app_desktop = deb_root.join("usr/share/applications/net.daester.Kestic.desktop");
    let daemon_desktop = deb_root.join("etc/xdg/autostart/net.daester.Kestic.daemon.desktop");
    let validate = Command::new("desktop-file-validate")
        .arg(&app_desktop)
        .arg(&daemon_desktop)
        .output()
        .expect("run desktop-file-validate on shipped .desktop files");
    assert!(
        validate.status.success(),
        "AC-M9-216-4: desktop-file-validate failed:\n{}\n{}",
        String::from_utf8_lossy(&validate.stdout),
        String::from_utf8_lossy(&validate.stderr)
    );
    for desktop_path in [&app_desktop, &daemon_desktop] {
        let text = fs::read_to_string(desktop_path).expect("read shipped desktop file");
        for lang in &expected_langs {
            assert!(
                text.contains(&format!("[{lang}]=")),
                "AC-M9-216-4: {} missing [{lang}] translations:\n{text}",
                desktop_path.display()
            );
        }
    }

    let notifyrc_path = deb_root.join("usr/share/knotifications6/kestic.notifyrc");
    let notifyrc = fs::read_to_string(&notifyrc_path).expect("read shipped kestic.notifyrc");
    for lang in &expected_langs {
        assert!(
            notifyrc.contains(&format!("[{lang}]=")),
            "AC-M9-216-4: kestic.notifyrc missing [{lang}] translations"
        );
    }
    assert!(
        notifyrc.contains(
            "Comment[de]=Kestic sichert nach dem Schließen des Fensters im Hintergrund weiter"
        ),
        "AC-M9-216-4: kestic.notifyrc [de] must use standard German `Schließen`"
    );
    assert!(
        notifyrc.contains(
            "Comment[de_CH]=Kestic sichert nach dem Schliessen des Fensters im Hintergrund weiter"
        ) && notifyrc.contains(
            "Comment[de_LI]=Kestic sichert nach dem Schliessen des Fensters im Hintergrund weiter"
        ),
        "AC-M9-216-4: kestic.notifyrc [de_CH] and [de_LI] must use Swiss German `Schliessen`"
    );
}

/// #485-1d (`AC-M6-36-13`): the `.deb` packages the systemd user drop-in at
/// `/usr/lib/systemd/user/app-net.daester.Kestic.daemon@autostart.service.d/shutdown.conf`
/// with mode 0644, `[Service]` directives `KillMode=mixed` and `TimeoutStopSec=15s`, while
/// keeping `/etc/xdg/autostart/net.daester.Kestic.daemon.desktop` as the autostart conffile.
#[test]
fn deb_contains_systemd_user_shutdown_dropin() {
    let expected_tar_entry = format!("./{DROPIN_REL}");

    // (a) `dpkg-deb -c` lists the drop-in at the exact path with mode 0644.
    let contents = deb_contents();
    let dropin_line = contents
        .lines()
        .find(|line| line.split_whitespace().last() == Some(expected_tar_entry.as_str()))
        .unwrap_or_else(|| {
            panic!(".deb missing `{expected_tar_entry}` in:\n{contents}");
        });
    assert!(
        dropin_line.starts_with("-rw-r--r--"),
        "drop-in must be packaged with mode 0644, got: {dropin_line}"
    );

    // (b) Extracted drop-in matches the repo source and sets only `[Service]`
    // `KillMode=mixed` and `TimeoutStopSec=15s`.
    let root = unpacked_deb_root();

    let packaged = fs::read_to_string(root.join(DROPIN_REL)).expect("read packaged drop-in");
    let source = fs::read_to_string(workspace_root().join(
        "packaging/systemd/user/app-net.daester.Kestic.daemon@autostart.service.d/shutdown.conf",
    ))
    .expect("read source drop-in");
    assert_eq!(
        packaged, source,
        "packaged drop-in must match source file in packaging/"
    );

    let entries = unit_entries(&packaged);
    assert_eq!(
        entries,
        vec![
            (
                "Service".to_string(),
                "KillMode".to_string(),
                "mixed".to_string()
            ),
            (
                "Service".to_string(),
                "TimeoutStopSec".to_string(),
                "15s".to_string()
            ),
        ],
        "drop-in must define only [Service] KillMode=mixed and TimeoutStopSec=15s"
    );

    // (c) Autostart desktop entry remains intact and is a conffile, while the /usr/lib drop-in
    // is not marked as a conffile.
    let autostart =
        fs::read_to_string(root.join("etc/xdg/autostart/net.daester.Kestic.daemon.desktop"))
            .expect("read packaged autostart desktop");
    assert!(
        autostart
            .lines()
            .any(|line| line == "Exec=kestic daemon --autostart"),
        "packaged autostart desktop missing Exec=kestic daemon --autostart:\n{autostart}"
    );
    assert!(
        autostart
            .lines()
            .any(|line| line == "TryExec=/usr/bin/kestic"),
        "packaged autostart desktop missing TryExec=/usr/bin/kestic:\n{autostart}"
    );

    let conffiles =
        fs::read_to_string(unpacked_deb_control_dir().join("conffiles")).expect("read conffiles");
    assert!(
        conffiles
            .lines()
            .any(|line| line.trim() == "/etc/xdg/autostart/net.daester.Kestic.daemon.desktop"),
        "autostart desktop file must remain a conffile:\n{conffiles}"
    );
    assert!(
        !conffiles
            .lines()
            .any(|line| line.trim() == format!("/{DROPIN_REL}")),
        "vendor drop-in under /usr/lib/systemd/user must not be listed in conffiles:\n{conffiles}"
    );
}
