// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M7-#276: signed suite-structured APT repository with DEP-11 AppStream metadata for KDE Discover,
//! pinned production archive keyring in the `.deb`, debconf-managed deb822 APT source, safe
//! tarball extraction, and zero in-app update-check call-home.

use super::{deb_control, find_deb_package};
use kestic_test_support::password::assert_no_markerless_secret;
use kestic_test_support::process::KillOnDrop;
use kestic_test_support::tools::short_tempdir;
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PROD_KEY_FPR: &str = "46C96074D57229245BA4E98F596127B1F4B95338";
const PROD_KEY_UID: &str = "Kestic Package Signing Key <david@daester.net>";
const APT_REPO_URL: &str = "https://swissbite.github.io/kestic/apt";
const KEYRING_PKG_PATH: &str = "usr/share/keyrings/kestic-archive-keyring.gpg";
const KEYRING_ABS_PATH: &str = "/usr/share/keyrings/kestic-archive-keyring.gpg";

fn builder_script() -> PathBuf {
    workspace_root().join("scripts/build-apt-repo.py")
}

fn empty_gnupghome(dir: &Path) -> PathBuf {
    let home = dir.join("gnupg-empty");
    fs::create_dir_all(&home).expect("create empty gnupghome");
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).expect("chmod 700 gnupghome");
    home
}

fn kill_gpg_agent(gnupghome: &Path) {
    let _ = Command::new("gpgconf")
        .arg("--homedir")
        .arg(gnupghome)
        .args(["--kill", "gpg-agent"])
        .status();
}

/// Generates a disposable Ed25519 signing key in `dir`; returns `(sec_asc, pub_asc, pub_gpg)`.
fn generate_test_gpg_key(
    dir: &Path,
    name: &str,
    email: &str,
    passphrase: &str,
) -> (PathBuf, PathBuf, PathBuf) {
    let home = dir.join(format!("gnupg-{name}"));
    fs::create_dir_all(&home).expect("create gnupg home");
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).expect("chmod 700 gnupg");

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

    let sec_asc = dir.join(format!("{name}-sec.asc"));
    let pub_asc = dir.join(format!("{name}-pub.asc"));
    let pub_gpg = dir.join(format!("{name}-pub.gpg"));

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
    let out = exp_sec.wait_with_output().expect("wait export secret");
    assert!(
        out.status.success(),
        "export secret key failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let out = Command::new("gpg")
        .arg("--homedir")
        .arg(&home)
        .args(["--batch", "--yes", "--armor", "--export", "--output"])
        .arg(&pub_asc)
        .output()
        .expect("export public asc");
    assert!(out.status.success(), "export public asc failed");

    let out = Command::new("gpg")
        .arg("--homedir")
        .arg(&home)
        .args(["--batch", "--yes", "--export", "--output"])
        .arg(&pub_gpg)
        .output()
        .expect("export public gpg");
    assert!(out.status.success(), "export public gpg failed");

    kill_gpg_agent(&home);
    (sec_asc, pub_asc, pub_gpg)
}

/// Runs a maintainer script under an isolated debconf database and `DPKG_ROOT`.
fn run_debconf_script(
    dpkg_root: &Path,
    script: &Path,
    args: &[&str],
    extra_envs: &[(&str, &str)],
) -> std::process::Output {
    let mut cmd = Command::new("/usr/share/debconf/frontend");
    cmd.arg(script)
        .args(args)
        .env("DEBIAN_FRONTEND", "noninteractive")
        .env("DEBCONF_SYSTEMRC", "/.debconf/debconf.conf")
        .env("DEBCONF_PACKAGE", "kestic")
        .env("DPKG_MAINTSCRIPT_PACKAGE", "kestic")
        .env("DPKG_ROOT", dpkg_root);
    for (k, v) in extra_envs {
        cmd.env(k, v);
    }
    cmd.output().expect("run debconf frontend")
}

/// Creates an isolated debconf database inside `dpkg_root/.debconf` and loads `templates` into it.
fn init_isolated_debconf(dpkg_root: &Path, templates: &Path) {
    let dir = dpkg_root.join(".debconf");
    fs::create_dir_all(&dir).expect("create .debconf dir");
    let conf = "Config: configdb\nTemplates: templatedb\n\n\
         Name: configdb\nDriver: File\nMode: 644\nFilename: /.debconf/config.dat\n\n\
         Name: templatedb\nDriver: File\nMode: 644\nFilename: /.debconf/templates.dat\n";
    fs::write(dir.join("debconf.conf"), conf).expect("write debconf.conf");
    fs::write(dir.join("config.dat"), "").expect("init config.dat");
    fs::write(dir.join("templates.dat"), "").expect("init templates.dat");

    let reply = debconf_communicate(
        dpkg_root,
        "en",
        &format!("X_LOADTEMPLATEFILE {} kestic\n", templates.display()),
    );
    assert!(
        reply.trim().starts_with('0'),
        "X_LOADTEMPLATEFILE failed: {reply}"
    );
}

fn debconf_communicate(dpkg_root: &Path, lang: &str, commands: &str) -> String {
    let mut child = Command::new("debconf-communicate")
        .arg("kestic")
        .env("DEBCONF_SYSTEMRC", "/.debconf/debconf.conf")
        .env("DPKG_ROOT", dpkg_root)
        .env("LANG", "en_US.UTF-8")
        .env("LANGUAGE", lang)
        .env_remove("LC_ALL")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn debconf-communicate");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(commands.as_bytes())
        .expect("write debconf commands");
    let out = child.wait_with_output().expect("wait debconf-communicate");
    assert!(
        out.status.success(),
        "debconf-communicate failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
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

/// Reads PNG width and height from the IHDR chunk and checks that pixels exist outside `0..48`.
fn assert_scaled_png(bytes: &[u8], expected_size: u32, label: &str) {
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

/// AC-M7-276-1: The `.deb` ships `/usr/share/keyrings/kestic-archive-keyring.gpg` (`0644`,
/// binary dearmored OpenPGP matching `packaging/apt/kestic-archive-keyring.asc`) with exact
/// fingerprint, single key (`pub == 1`, `sec == 0`, `uid == 1`), `gpgv` packet validity,
/// `debconf (>= 0.5) | debconf-2.0` in `Depends`, and idempotent `just deb` dearmoring.
#[test]
fn ac_m7_276_1_deb_ships_pinned_archive_keyring() {
    let deb = find_deb_package();
    let root = workspace_root();
    let tmp = short_tempdir("kestic-276-1");

    // (a) Mode 0644 in `.deb` and binary non-armored OpenPGP matching repo `.asc`
    let contents_out = Command::new("dpkg-deb")
        .args(["-c"])
        .arg(&deb)
        .output()
        .expect("dpkg-deb -c");
    assert!(contents_out.status.success(), "dpkg-deb -c failed");
    let contents = String::from_utf8_lossy(&contents_out.stdout);
    let keyring_line = contents
        .lines()
        .find(|l| l.ends_with(&format!("./{KEYRING_PKG_PATH}")))
        .unwrap_or_else(|| panic!("(a) missing ./{KEYRING_PKG_PATH} in .deb:\n{contents}"));
    assert!(
        keyring_line.starts_with("-rw-r--r--"),
        "(a) keyring mode must be 0644, got: {keyring_line}"
    );

    let packaged_gpg = super::unpacked_deb_root().join(KEYRING_PKG_PATH);
    let gpg_bytes = fs::read(&packaged_gpg).expect("(a) read packaged keyring");
    assert!(
        !gpg_bytes.is_empty()
            && !gpg_bytes.starts_with(b"-----BEGIN PGP")
            && (gpg_bytes[0] & 0x80) != 0,
        "(a) keyring must be binary non-armored OpenPGP"
    );

    let repo_asc = root.join("packaging/apt/kestic-archive-keyring.asc");
    assert!(
        repo_asc.is_file(),
        "(a) missing repo keyring {}",
        repo_asc.display()
    );
    let expected_gpg = tmp.path().join("expected.gpg");
    let dearmor = Command::new("gpg")
        .args(["--batch", "--yes", "--dearmor", "-o"])
        .arg(&expected_gpg)
        .arg(&repo_asc)
        .output()
        .expect("gpg --dearmor");
    assert!(dearmor.status.success(), "gpg --dearmor failed");
    assert_eq!(
        gpg_bytes,
        fs::read(&expected_gpg).expect("read expected.gpg"),
        "(a) packaged binary keyring must match dearmored packaging/apt/kestic-archive-keyring.asc"
    );

    // (b) Exact single key, fingerprint, UID, Ed25519, and gpgv packet validity
    let gnupg = empty_gnupghome(tmp.path());
    let show = Command::new("gpg")
        .arg("--homedir")
        .arg(&gnupg)
        .args(["--show-keys", "--with-colons", "--with-fingerprint"])
        .arg(&packaged_gpg)
        .output()
        .expect("gpg --show-keys");
    assert!(show.status.success(), "(b) gpg --show-keys failed");
    let colons = String::from_utf8_lossy(&show.stdout);
    let pub_lines: Vec<&str> = colons.lines().filter(|l| l.starts_with("pub:")).collect();
    let sec_lines: Vec<&str> = colons.lines().filter(|l| l.starts_with("sec:")).collect();
    let uid_lines: Vec<&str> = colons.lines().filter(|l| l.starts_with("uid:")).collect();
    let fpr_lines: Vec<&str> = colons.lines().filter(|l| l.starts_with("fpr:")).collect();
    assert_eq!(pub_lines.len(), 1, "(b) expected pub == 1:\n{colons}");
    assert_eq!(sec_lines.len(), 0, "(b) expected sec == 0:\n{colons}");
    assert_eq!(uid_lines.len(), 1, "(b) expected uid == 1:\n{colons}");
    assert_eq!(
        fpr_lines.len(),
        1,
        "(b) expected single primary fpr:\n{colons}"
    );
    assert!(
        pub_lines[0].contains(":22:") && pub_lines[0].contains("ed25519"),
        "(b) key must be Ed25519:\n{colons}"
    );
    let fpr = fpr_lines[0].split(':').nth(9).unwrap_or("");
    assert_eq!(fpr, PROD_KEY_FPR, "(b) fingerprint mismatch");
    let uid = uid_lines[0].split(':').nth(9).unwrap_or("");
    assert_eq!(uid, PROD_KEY_UID, "(b) UID mismatch");

    // Verify gpgv actually parses --keyring against a real detached signature (unknown key, not keyring error)
    let (probe_sec, _, _) =
        generate_test_gpg_key(tmp.path(), "ProbeKey", "probe@example.invalid", "");
    let probe_gnupg = tmp.path().join("gnupg-probe-sign");
    fs::create_dir_all(&probe_gnupg).expect("mkdir probe sign");
    fs::set_permissions(&probe_gnupg, fs::Permissions::from_mode(0o700)).expect("chmod");
    let imp = Command::new("gpg")
        .arg("--homedir")
        .arg(&probe_gnupg)
        .args(["--batch", "--import"])
        .arg(&probe_sec)
        .output()
        .expect("import probe key");
    assert!(imp.status.success(), "import probe key failed");
    let dummy = tmp.path().join("dummy.txt");
    let dummy_sig = tmp.path().join("dummy.sig");
    fs::write(&dummy, "probe\n").expect("write dummy");
    let sign = Command::new("gpg")
        .arg("--homedir")
        .arg(&probe_gnupg)
        .args(["--batch", "--yes", "--detach-sign", "--armor", "-o"])
        .arg(&dummy_sig)
        .arg(&dummy)
        .output()
        .expect("sign dummy");
    kill_gpg_agent(&probe_gnupg);
    assert!(sign.status.success(), "sign dummy failed");
    let gpgv_out = Command::new("gpgv")
        .arg("--homedir")
        .arg(&gnupg)
        .arg("--keyring")
        .arg(&packaged_gpg)
        .arg(&dummy_sig)
        .arg(&dummy)
        .output()
        .expect("run gpgv probe");
    let gpgv_err = String::from_utf8_lossy(&gpgv_out.stderr);
    assert!(
        !gpgv_out.status.success()
            && gpgv_err.contains("No public key")
            && !gpgv_err.contains("not a valid OpenPGP")
            && !gpgv_err.contains("invalid keyring"),
        "(b) gpgv did not parse keyring cleanly:\n{gpgv_err}"
    );

    // (c) Exact OR-alternative in DEBIAN/control and idempotent dearmor in justfile
    let control = deb_control();
    let depends_line = control
        .lines()
        .find(|l| l.starts_with("Depends: "))
        .expect("(c) Depends line");
    assert!(
        depends_line.contains("debconf (>= 0.5) | debconf-2.0"),
        "(c) Depends must include `debconf (>= 0.5) | debconf-2.0`, got:\n{depends_line}"
    );
    let justfile = fs::read_to_string(root.join("justfile")).expect("read justfile");
    assert!(
        justfile.contains("gpg --batch --yes --dearmor"),
        "(a) justfile deb recipe must use `gpg --batch --yes --dearmor` for idempotent rebuilds"
    );
}

/// AC-M7-276-2: Maintainer scripts (`config`, `templates`, `postinst`, `postrm`) in the `.deb`
/// pass debconf/shell validation and manage `/etc/apt/sources.list.d/kestic.sources` safely under
/// isolated `DPKG_ROOT` (consent `true`/`false`, `umask 077`, symlinks, user-authored files,
/// Debian Policy 10.7.3 upgrade deletion preservation, `abort-upgrade`, `postrm` remove/upgrade/purge,
/// and missing `confmodule`).
#[test]
fn ac_m7_276_2_debconf_and_maintainer_scripts_manage_apt_source() {
    let deb = find_deb_package();
    let tmp = short_tempdir("kestic-276-2");
    let ctrl = tmp.path().join("control");
    let status = Command::new("dpkg-deb")
        .args(["-e"])
        .arg(&deb)
        .arg(&ctrl)
        .status()
        .expect("dpkg-deb -e");
    assert!(status.success(), "dpkg-deb -e failed");

    // (a) Script presence, permissions, POSIX sh syntax, templates validation (EN + DE)
    for (name, expected_mode) in [
        ("config", 0o755),
        ("postinst", 0o755),
        ("postrm", 0o755),
        ("templates", 0o644),
    ] {
        let p = ctrl.join(name);
        assert!(p.is_file(), "(a) missing DEBIAN/{name}");
        let mode = fs::metadata(&p).expect("stat").permissions().mode() & 0o777;
        assert_eq!(mode, expected_mode, "(a) DEBIAN/{name} mode");
        if name != "templates" {
            let sh = Command::new("sh")
                .args(["-n"])
                .arg(&p)
                .output()
                .expect("sh -n");
            assert!(
                sh.status.success(),
                "(a) sh -n failed for {name}:\n{}",
                String::from_utf8_lossy(&sh.stderr)
            );
        }
    }
    let templates_path = ctrl.join("templates");
    let templates_text = fs::read_to_string(&templates_path).expect("read templates");
    assert!(
        !templates_text
            .lines()
            .any(|l| l.trim_start().starts_with('#')),
        "(a) DEBIAN/templates must not contain `#` comment lines"
    );
    let dpkg_root = tmp.path().join("root-fresh");
    fs::create_dir_all(&dpkg_root).expect("mkdir fresh root");
    init_isolated_debconf(&dpkg_root, &templates_path);
    let perl_ok = Command::new("perl")
        .args([
            "-MDebconf::Db",
            "-MDebconf::Template",
            "-e",
            "Debconf::Db->load; Debconf::Template->load($ARGV[0], 'kestic');",
        ])
        .arg(&templates_path)
        .env("DEBCONF_SYSTEMRC", "/.debconf/debconf.conf")
        .env("DPKG_ROOT", &dpkg_root)
        .output()
        .expect("Debconf::Template->load");
    assert!(
        perl_ok.status.success(),
        "(a) Debconf::Template->load failed:\n{}",
        String::from_utf8_lossy(&perl_ok.stderr)
    );
    let get_default = debconf_communicate(&dpkg_root, "en", "GET kestic/add-apt-source\n");
    assert_eq!(get_default.trim(), "0 true", "(a) default must be true");
    let desc_en = debconf_communicate(
        &dpkg_root,
        "en",
        "METAGET kestic/add-apt-source description\n",
    );
    let desc_de = debconf_communicate(
        &dpkg_root,
        "de",
        "METAGET kestic/add-apt-source description\n",
    );
    assert!(desc_en.starts_with("0 "), "(a) EN description: {desc_en}");
    assert!(desc_de.starts_with("0 "), "(a) DE description: {desc_de}");
    assert_ne!(
        desc_en.trim(),
        desc_de.trim(),
        "(a) DE translation must differ from EN"
    );

    // (b) Fresh DPKG_ROOT with umask 077 -> creates 0644 deb822 without leaking DPKG_ROOT
    let cfg_out = run_debconf_script(&dpkg_root, &ctrl.join("config"), &["configure", ""], &[]);
    assert!(
        cfg_out.status.success(),
        "(b) config failed:\n{}",
        String::from_utf8_lossy(&cfg_out.stderr)
    );
    let umask_out = Command::new("sh")
        .args([
            "-c",
            "umask 077 && exec /usr/share/debconf/frontend \"$1\" configure \"\"",
            "sh",
        ])
        .arg(ctrl.join("postinst"))
        .env("DEBIAN_FRONTEND", "noninteractive")
        .env("DEBCONF_SYSTEMRC", "/.debconf/debconf.conf")
        .env("DEBCONF_PACKAGE", "kestic")
        .env("DPKG_MAINTSCRIPT_PACKAGE", "kestic")
        .env("DPKG_ROOT", &dpkg_root)
        .output()
        .expect("run postinst under umask 077");
    assert!(
        umask_out.status.success(),
        "(b) postinst configure failed:\n{}",
        String::from_utf8_lossy(&umask_out.stderr)
    );
    let sources_dir = dpkg_root.join("etc/apt/sources.list.d");
    let dir_mode = fs::metadata(&sources_dir)
        .expect("stat sources.list.d")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(
        dir_mode, 0o755,
        "(b) sources.list.d must be 0755 even under umask 077"
    );
    let sources_file = sources_dir.join("kestic.sources");
    assert_managed_sources_file(&dpkg_root, &sources_file, "(b) under umask 077");

    // (c) Symlinks, user-authored files, false preseed, upgrade pre/post-0.7.0, abort-upgrade
    assert_postinst_safety_cases(tmp.path(), &ctrl, &dpkg_root, &sources_file);

    // (d) postrm remove, upgrade, purge (managed, user-authored, symlink, missing confmodule)
    assert_postrm_cases(tmp.path(), &ctrl, &dpkg_root, &sources_file);
}

fn assert_managed_sources_file(dpkg_root: &Path, sources_file: &Path, label: &str) {
    assert!(sources_file.is_file(), "{label} kestic.sources not created");
    let mode = fs::metadata(sources_file)
        .expect("stat sources")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o644, "{label} kestic.sources must be 0644");
    let content = fs::read_to_string(sources_file).expect("read kestic.sources");
    for expected in [
        "# Managed by kestic package (debconf: kestic/add-apt-source)",
        "Types: deb",
        &format!("URIs: {APT_REPO_URL}"),
        "Suites: stable",
        "Components: main",
        "Architectures: amd64",
        &format!("Signed-By: {KEYRING_ABS_PATH}"),
    ] {
        assert!(
            content.lines().any(|l| l == expected),
            "{label} missing deb822 line `{expected}` in:\n{content}"
        );
    }
    assert!(
        !content.contains(&dpkg_root.to_string_lossy().to_string()),
        "{label} DPKG_ROOT leaked into kestic.sources:\n{content}"
    );
}

fn assert_postinst_upgrade_cases(ctrl: &Path, dpkg_root: &Path, sources_file: &Path) {
    // Pre-0.7.0 upgrades (where kestic.sources did not exist yet) with consent true must create it.
    for prev_ver in ["0.6.0", "0.6.0-1", "0.7.0~m7.34-1"] {
        fs::remove_file(sources_file).expect("remove sources before pre-0.7.0 upgrade");
        let upg = run_debconf_script(
            dpkg_root,
            &ctrl.join("postinst"),
            &["configure", prev_ver],
            &[],
        );
        assert!(
            upg.status.success(),
            "(c) pre-0.7.0 upgrade postinst ({prev_ver}) failed:\n{}",
            String::from_utf8_lossy(&upg.stderr)
        );
        assert_managed_sources_file(
            dpkg_root,
            sources_file,
            &format!("(c) pre-0.7.0 upgrade ({prev_ver})"),
        );
    }

    // Pre-0.7.0 upgrade with preseeded false must not create kestic.sources.
    fs::remove_file(sources_file).expect("remove sources before pre-0.7.0 false upgrade");
    let set_false = debconf_communicate(
        dpkg_root,
        "en",
        "SET kestic/add-apt-source false\nFSET kestic/add-apt-source seen true\n",
    );
    assert!(
        set_false.lines().all(|l| l.starts_with("0 ")),
        "(c) preseed false before pre-0.7.0 upgrade: {set_false}"
    );
    let upg_false = run_debconf_script(
        dpkg_root,
        &ctrl.join("postinst"),
        &["configure", "0.6.0-1"],
        &[],
    );
    assert!(
        upg_false.status.success(),
        "(c) pre-0.7.0 upgrade postinst with false failed:\n{}",
        String::from_utf8_lossy(&upg_false.stderr)
    );
    assert!(
        !sources_file.exists(),
        "(c) pre-0.7.0 upgrade with false must not create kestic.sources"
    );
    let set_true = debconf_communicate(dpkg_root, "en", "SET kestic/add-apt-source true\n");
    assert!(
        set_true.starts_with("0 "),
        "(c) restore debconf true: {set_true}"
    );

    // Debian Policy 10.7.3: upgrades from >= 0.7.0 (or malformed/option-like prev_ver) must preserve
    // admin deletion and not recreate kestic.sources.
    for prev_ver in ["0.7.0", "0.7.0-1", "0.7.1-1", "--help"] {
        let upg = run_debconf_script(
            dpkg_root,
            &ctrl.join("postinst"),
            &["configure", prev_ver],
            &[],
        );
        assert!(
            upg.status.success(),
            "(c) post-0.7.0 upgrade postinst ({prev_ver}) failed:\n{}",
            String::from_utf8_lossy(&upg.stderr)
        );
        assert!(
            !sources_file.exists(),
            "(c) Policy 10.7.3: upgrade from {prev_ver} must preserve admin deletion"
        );
    }

    // abort-upgrade is a no-op for both pre- and post-0.7.0 previous versions.
    for prev_ver in ["0.6.0-1", "0.7.0-1"] {
        let abort = run_debconf_script(
            dpkg_root,
            &ctrl.join("postinst"),
            &["abort-upgrade", prev_ver],
            &[],
        );
        assert!(
            abort.status.success(),
            "(c) abort-upgrade ({prev_ver}) failed:\n{}",
            String::from_utf8_lossy(&abort.stderr)
        );
        assert!(
            !sources_file.exists(),
            "(c) abort-upgrade ({prev_ver}) must be no-op"
        );
    }

    // Reconfigure with true from >= 0.7.0 recreates the managed file.
    let reconf = run_debconf_script(
        dpkg_root,
        &ctrl.join("postinst"),
        &["configure", "0.7.0-1"],
        &[("DEBCONF_RECONFIGURE", "1")],
    );
    assert!(
        reconf.status.success(),
        "(c) reconfigure true failed:\n{}",
        String::from_utf8_lossy(&reconf.stderr)
    );
    assert_managed_sources_file(dpkg_root, sources_file, "(c) reconfigure true");
}

fn assert_postinst_safety_cases(base: &Path, ctrl: &Path, dpkg_root: &Path, sources_file: &Path) {
    assert_postinst_upgrade_cases(ctrl, dpkg_root, sources_file);

    // Admin-edited file keeping line 1 header intact must be preserved under both true and false
    let edited_with_header = format!(
        "{}Enabled: no\n",
        fs::read_to_string(sources_file).expect("read managed")
    );
    fs::write(sources_file, &edited_with_header).expect("write header-edited sources");
    let out = run_debconf_script(
        dpkg_root,
        &ctrl.join("postinst"),
        &["configure", "0.7.0-1"],
        &[],
    );
    assert!(out.status.success(), "(c) postinst true on header-edited");
    assert_eq!(
        fs::read_to_string(sources_file).expect("read"),
        edited_with_header,
        "(c) upgrade true must not overwrite admin-edited file keeping header"
    );
    let _ = debconf_communicate(
        dpkg_root,
        "en",
        "SET kestic/add-apt-source false\nFSET kestic/add-apt-source seen true\n",
    );
    let out = run_debconf_script(dpkg_root, &ctrl.join("postinst"), &["configure", ""], &[]);
    assert!(out.status.success(), "(c) postinst false on header-edited");
    assert_eq!(
        fs::read_to_string(sources_file).expect("read"),
        edited_with_header,
        "(c) false must not delete admin-edited file keeping header"
    );

    // Restore unmodified managed file, then test preseed false removes unmodified managed file
    fs::remove_file(sources_file).expect("rm header-edited");
    let _ = debconf_communicate(dpkg_root, "en", "SET kestic/add-apt-source true\n");
    assert!(
        run_debconf_script(dpkg_root, &ctrl.join("postinst"), &["configure", ""], &[])
            .status
            .success()
    );
    let set_false = debconf_communicate(
        dpkg_root,
        "en",
        "SET kestic/add-apt-source false\nFSET kestic/add-apt-source seen true\n",
    );
    assert!(
        set_false.lines().all(|l| l.starts_with("0 ")),
        "(c) preseed false: {set_false}"
    );
    let out = run_debconf_script(dpkg_root, &ctrl.join("config"), &["configure", ""], &[]);
    assert!(out.status.success(), "(c) config false failed");
    let out = run_debconf_script(dpkg_root, &ctrl.join("postinst"), &["configure", ""], &[]);
    assert!(out.status.success(), "(c) postinst false failed");
    assert!(
        !sources_file.exists(),
        "(c) postinst false must remove managed file"
    );

    // User-authored file preserved under both false and true
    let custom =
        "Types: deb\nURIs: https://mirror.example/kestic\nSuites: stable\nComponents: main\n";
    fs::write(sources_file, custom).expect("write custom sources");
    let out = run_debconf_script(dpkg_root, &ctrl.join("postinst"), &["configure", ""], &[]);
    assert!(out.status.success(), "(c) postinst false on custom");
    assert_eq!(
        fs::read_to_string(sources_file).expect("read"),
        custom,
        "(c) false must keep user file"
    );

    let _ = debconf_communicate(dpkg_root, "en", "SET kestic/add-apt-source true\n");
    for prev_ver in ["", "0.6.0-1"] {
        let out = run_debconf_script(
            dpkg_root,
            &ctrl.join("postinst"),
            &["configure", prev_ver],
            &[],
        );
        assert!(
            out.status.success(),
            "(c) postinst true on custom ({prev_ver})"
        );
        assert_eq!(
            fs::read_to_string(sources_file).expect("read"),
            custom,
            "(c) true must keep user file ({prev_ver})"
        );
    }

    // Symlink (target & dangling) and symlinked sources.list.d dir never followed or removed
    let victim = base.join("victim.txt");
    fs::write(&victim, "untouched\n").expect("write victim");
    fs::remove_file(sources_file).expect("rm custom");
    symlink(&victim, sources_file).expect("symlink kestic.sources");
    for prev_ver in ["", "0.6.0-1"] {
        let out = run_debconf_script(
            dpkg_root,
            &ctrl.join("postinst"),
            &["configure", prev_ver],
            &[],
        );
        assert!(
            out.status.success(),
            "(c) postinst true on symlink ({prev_ver})"
        );
        assert_eq!(
            fs::read_to_string(&victim).expect("read victim"),
            "untouched\n",
            "(c) symlink target modified ({prev_ver})"
        );
    }
    let _ = debconf_communicate(dpkg_root, "en", "SET kestic/add-apt-source false\n");
    let out = run_debconf_script(dpkg_root, &ctrl.join("postinst"), &["configure", ""], &[]);
    assert!(out.status.success(), "(c) postinst false on symlink");
    assert!(
        sources_file.symlink_metadata().is_ok(),
        "(c) false must not remove symlink"
    );
    fs::remove_file(sources_file).expect("rm symlink");

    // Dangling symlink
    symlink(base.join("dangling-target"), sources_file).expect("dangling symlink");
    let _ = debconf_communicate(dpkg_root, "en", "SET kestic/add-apt-source true\n");
    let out = run_debconf_script(dpkg_root, &ctrl.join("postinst"), &["configure", ""], &[]);
    assert!(
        out.status.success(),
        "(c) postinst true on dangling symlink"
    );
    assert!(
        !base.join("dangling-target").exists(),
        "(c) dangling symlink followed"
    );
    fs::remove_file(sources_file).expect("rm dangling");

    // Symlinked sources.list.d dir
    let sym_root = base.join("root-symdir");
    let external_dir = base.join("external-dir");
    fs::create_dir_all(sym_root.join("etc/apt")).expect("mkdir etc/apt");
    fs::create_dir_all(&external_dir).expect("mkdir external");
    init_isolated_debconf(&sym_root, &ctrl.join("templates"));
    symlink(&external_dir, sym_root.join("etc/apt/sources.list.d"))
        .expect("symlink sources.list.d");
    for prev_ver in ["", "0.6.0-1"] {
        let out = run_debconf_script(
            &sym_root,
            &ctrl.join("postinst"),
            &["configure", prev_ver],
            &[],
        );
        assert!(
            out.status.success(),
            "(c) postinst on symlinked dir ({prev_ver})"
        );
        assert!(
            !external_dir.join("kestic.sources").exists(),
            "(c) wrote through symlinked sources.list.d ({prev_ver})"
        );
    }
}

fn assert_postrm_cases(base: &Path, ctrl: &Path, dpkg_root: &Path, sources_file: &Path) {
    // Recreate managed file first
    let _ = debconf_communicate(dpkg_root, "en", "SET kestic/add-apt-source true\n");
    let out = run_debconf_script(dpkg_root, &ctrl.join("postinst"), &["configure", ""], &[]);
    assert!(out.status.success(), "(d) setup managed file");
    assert!(sources_file.is_file(), "(d) managed file exists");

    // remove and upgrade leave kestic.sources intact
    for args in [&["remove"][..], &["upgrade", "0.7.0-1"][..]] {
        let out = run_debconf_script(dpkg_root, &ctrl.join("postrm"), args, &[]);
        assert!(out.status.success(), "(d) postrm {args:?} failed");
        assert!(
            sources_file.is_file(),
            "(d) postrm {args:?} removed kestic.sources"
        );
    }

    // purge removes managed file and calls db_purge
    let out = run_debconf_script(dpkg_root, &ctrl.join("postrm"), &["purge"], &[]);
    assert!(out.status.success(), "(d) postrm purge failed");
    assert!(
        !sources_file.exists(),
        "(d) postrm purge did not remove managed file"
    );
    let config_dat =
        fs::read_to_string(dpkg_root.join(".debconf/config.dat")).expect("read config.dat");
    assert!(
        !config_dat.contains("Name: kestic/add-apt-source"),
        "(d) db_purge did not remove debconf entry:\n{config_dat}"
    );

    // purge keeps user-authored files (both without header and with header + edits) and symlinks
    let edited_with_header = "\
# Managed by kestic package (debconf: kestic/add-apt-source)
Types: deb
URIs: https://custom.example/apt
Suites: stable
Components: main
Architectures: amd64
Signed-By: /usr/share/keyrings/kestic-archive-keyring.gpg
";
    for (label, body) in [
        (
            "custom",
            "Types: deb\nURIs: https://custom.example/apt\nSuites: stable\nComponents: main\n",
        ),
        ("header-edited", edited_with_header),
    ] {
        fs::write(sources_file, body).expect("write user file");
        let out = run_debconf_script(dpkg_root, &ctrl.join("postrm"), &["purge"], &[]);
        assert!(out.status.success(), "(d) postrm purge on {label}");
        assert_eq!(
            fs::read_to_string(sources_file).expect("read preserved"),
            body,
            "(d) postrm purge deleted/modified {label} file"
        );
        fs::remove_file(sources_file).expect("rm user file");
    }

    let victim = base.join("purge-victim.txt");
    fs::write(&victim, "keep\n").expect("write victim");
    symlink(&victim, sources_file).expect("symlink for purge");
    let out = run_debconf_script(dpkg_root, &ctrl.join("postrm"), &["purge"], &[]);
    assert!(out.status.success(), "(d) postrm purge on symlink");
    assert!(
        sources_file.symlink_metadata().is_ok(),
        "(d) postrm purge removed symlink"
    );
    assert_eq!(
        fs::read_to_string(&victim).expect("read"),
        "keep\n",
        "(d) postrm purge touched target"
    );
    fs::remove_file(sources_file).expect("rm symlink");

    // postrm purge when /usr/share/debconf/confmodule is absent
    let postrm_src = fs::read_to_string(ctrl.join("postrm")).expect("read postrm");
    let no_confmodule = base.join("postrm-no-confmodule");
    fs::write(
        &no_confmodule,
        postrm_src.replace("/usr/share/debconf/confmodule", "/nonexistent/confmodule"),
    )
    .expect("write postrm copy");
    fs::set_permissions(&no_confmodule, fs::Permissions::from_mode(0o755)).expect("chmod");
    let out = Command::new(&no_confmodule)
        .arg("purge")
        .env("DPKG_ROOT", dpkg_root)
        .output()
        .expect("run postrm without confmodule");
    assert!(
        out.status.success(),
        "(d) postrm purge without confmodule failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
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
    let passphrase = "p@ss 'with' \"spaces\" & $1!";
    let (sec_asc, _pub_asc, _pub_gpg) =
        generate_test_gpg_key(tmp.path(), "KesticTest", "test@example.invalid", passphrase);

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
        .arg(&sec_asc)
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
    assert_release_and_empty_passphrase(tmp.path(), &repo_dir, &deb, &root);
}

fn assert_release_and_empty_passphrase(tmp: &Path, repo_dir: &Path, deb: &Path, root: &Path) {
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

    // Also verify empty passphrase & dev `.deb` fallback with --screenshots-tsv
    let (empty_sec, _, _) = generate_test_gpg_key(tmp, "EmptyPass", "empty@example.invalid", "");
    let dev_repo = tmp.join("repo-dev");
    let dev_out = Command::new("python3")
        .arg(builder_script())
        .args(["build", "--deb"])
        .arg(deb)
        .args(["--output"])
        .arg(&dev_repo)
        .args(["--svg"])
        .arg(root.join("packaging/icons/hicolor/scalable/apps/kestic.svg"))
        .args(["--screenshots-tsv"])
        .arg(root.join("packaging/screenshots.tsv"))
        .args(["--gpg-key"])
        .arg(&empty_sec)
        .output()
        .expect("run build with empty passphrase");
    assert!(
        dev_out.status.success(),
        "(d) empty passphrase / dev fallback build failed:\n{}",
        String::from_utf8_lossy(&dev_out.stderr)
    );
}

fn assert_dep11_valid(tmp: &Path, repo_dir: &Path) {
    let gz = repo_dir.join("dists/stable/main/dep11/Components-amd64.yml.gz");
    let yml_path = tmp.path_join_or_direct("Components-amd64.yml");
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

    let xml_path = tmp.path_join_or_direct("roundtrip.xml");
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

trait PathJoinExt {
    fn path_join_or_direct(&self, name: &str) -> PathBuf;
}
impl PathJoinExt for Path {
    fn path_join_or_direct(&self, name: &str) -> PathBuf {
        self.join(name)
    }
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
    let root = workspace_root();
    let tmp = short_tempdir("kestic-276-4");

    let (good_sec, _good_asc, good_gpg) =
        generate_test_gpg_key(tmp.path(), "GoodKey", "good@example.invalid", "");
    let (_wrong_sec, _wrong_asc, wrong_gpg) =
        generate_test_gpg_key(tmp.path(), "WrongKey", "wrong@example.invalid", "");

    let repo_dir = tmp.path().join("repo");
    let build = Command::new("python3")
        .arg(builder_script())
        .args(["build", "--deb"])
        .arg(&deb)
        .args(["--output"])
        .arg(&repo_dir)
        .args(["--svg"])
        .arg(root.join("packaging/icons/hicolor/scalable/apps/kestic.svg"))
        .args(["--gpg-key"])
        .arg(&good_sec)
        .output()
        .expect("build test repo");
    assert!(
        build.status.success(),
        "build test repo failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    // (a) gpgv positive + negative checks
    assert_gpgv_checks(tmp.path(), &repo_dir, &good_gpg, &wrong_gpg);

    // Derive kestic.sources directly via postinst
    let sources_template = derive_sources_via_postinst(tmp.path(), &deb);

    // (b) Serve over local HTTP, run real non-root apt-get update, apt-cache show, apt-get download
    let (_server, port) = start_local_http_server(&repo_dir);
    let apt_ok = tmp.path().join("apt-ok");
    let conf_ok = setup_isolated_apt(&apt_ok, port, &good_gpg, &sources_template);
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
        &good_gpg,
        &wrong_gpg,
        &sources_template,
        &deb_name,
    );
}

fn assert_gpgv_checks(tmp: &Path, repo_dir: &Path, good_gpg: &Path, wrong_gpg: &Path) {
    let gnupg = empty_gnupghome(tmp);
    let verified = tmp.join("verified-release");
    let ok_in = Command::new("gpgv")
        .args(["--homedir"])
        .arg(&gnupg)
        .args(["--keyring"])
        .arg(good_gpg)
        .args(["--output"])
        .arg(&verified)
        .arg(repo_dir.join("dists/stable/InRelease"))
        .output()
        .expect("gpgv InRelease");
    assert!(
        ok_in.status.success(),
        "(a) gpgv InRelease failed:\n{}",
        String::from_utf8_lossy(&ok_in.stderr)
    );
    assert_eq!(
        fs::read(&verified).expect("read verified"),
        fs::read(repo_dir.join("dists/stable/Release")).expect("read Release"),
        "(a) InRelease verified payload must equal Release"
    );
    let ok_det = Command::new("gpgv")
        .args(["--homedir"])
        .arg(&gnupg)
        .args(["--keyring"])
        .arg(good_gpg)
        .arg(repo_dir.join("dists/stable/Release.gpg"))
        .arg(repo_dir.join("dists/stable/Release"))
        .output()
        .expect("gpgv Release.gpg");
    assert!(ok_det.status.success(), "(a) gpgv Release.gpg failed");

    let bad_key = Command::new("gpgv")
        .args(["--homedir"])
        .arg(&gnupg)
        .args(["--keyring"])
        .arg(wrong_gpg)
        .arg(repo_dir.join("dists/stable/InRelease"))
        .output()
        .expect("gpgv wrong key");
    assert!(!bad_key.status.success(), "(a) gpgv must reject wrong key");

    // Direct gpgv rejection on tampered InRelease and tampered Release
    let tampered_in = tmp.join("tampered-InRelease");
    let in_text =
        fs::read_to_string(repo_dir.join("dists/stable/InRelease")).expect("read InRelease");
    fs::write(&tampered_in, in_text.replace("Suite: stable", "Suite: bad"))
        .expect("write tampered InRelease");
    let bad_in = Command::new("gpgv")
        .args(["--homedir"])
        .arg(&gnupg)
        .args(["--keyring"])
        .arg(good_gpg)
        .arg(&tampered_in)
        .output()
        .expect("gpgv tampered InRelease");
    assert!(
        !bad_in.status.success(),
        "(a) gpgv must reject tampered InRelease"
    );

    let tampered_rel = tmp.join("tampered-Release");
    let rel_text = fs::read_to_string(repo_dir.join("dists/stable/Release")).expect("read Release");
    fs::write(
        &tampered_rel,
        rel_text.replace("Suite: stable", "Suite: bad"),
    )
    .expect("write tampered Release");
    let bad_det = Command::new("gpgv")
        .args(["--homedir"])
        .arg(&gnupg)
        .args(["--keyring"])
        .arg(good_gpg)
        .arg(repo_dir.join("dists/stable/Release.gpg"))
        .arg(&tampered_rel)
        .output()
        .expect("gpgv tampered Release");
    assert!(
        !bad_det.status.success(),
        "(a) gpgv must reject tampered Release against Release.gpg"
    );
}

fn derive_sources_via_postinst(tmp: &Path, deb: &Path) -> String {
    let ctrl = tmp.join("ctrl");
    assert!(
        Command::new("dpkg-deb")
            .args(["-e"])
            .arg(deb)
            .arg(&ctrl)
            .status()
            .expect("dpkg-deb -e")
            .success()
    );
    let dpkg_root = tmp.join("dpkg-root");
    fs::create_dir_all(&dpkg_root).expect("mkdir");
    init_isolated_debconf(&dpkg_root, &ctrl.join("templates"));
    assert!(
        run_debconf_script(&dpkg_root, &ctrl.join("postinst"), &["configure", ""], &[])
            .status
            .success()
    );
    fs::read_to_string(dpkg_root.join("etc/apt/sources.list.d/kestic.sources"))
        .expect("read postinst sources")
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
    // 1. Wrong key
    let apt_wrong = base.join("apt-wrong-key");
    let conf = setup_isolated_apt(&apt_wrong, port, wrong_gpg, sources_template);
    let out = run_apt(
        "apt-get",
        &conf,
        &apt_wrong.join("gnupg"),
        &["update"],
        None,
    );
    assert!(
        !out.status.success(),
        "(c) apt-get update must fail with wrong key"
    );

    // Helper: mutate one file, run fresh apt-get update, restore original bytes
    let check_tamper = |label: &str, rel: &str, mutator: &dyn Fn(&[u8]) -> Vec<u8>| {
        let target = repo_dir.join(rel);
        let orig = fs::read(&target).expect("read orig");
        fs::write(&target, mutator(&orig)).expect("write tampered");
        let dir = base.join(format!("apt-tamper-{label}"));
        let conf = setup_isolated_apt(&dir, port, good_gpg, sources_template);
        let out = run_apt("apt-get", &conf, &dir.join("gnupg"), &["update"], None);
        fs::write(&target, &orig).expect("restore orig");
        assert!(
            !out.status.success(),
            "(c) apt-get update succeeded despite tampered {label} ({rel})"
        );
    };

    check_tamper("inrelease", "dists/stable/InRelease", &|b| {
        let mut s = String::from_utf8_lossy(b).into_owned();
        s = s.replace("Suite: stable", "Suite: evil");
        s.into_bytes()
    });
    check_tamper(
        "packages-gz",
        "dists/stable/main/binary-amd64/Packages.gz",
        &|b| {
            let mut v = b.to_vec();
            if let Some(last) = v.last_mut() {
                *last ^= 0xFF;
            }
            v
        },
    );
    check_tamper(
        "dep11-yml",
        "dists/stable/main/dep11/Components-amd64.yml.gz",
        &|b| {
            let mut v = b.to_vec();
            if let Some(last) = v.last_mut() {
                *last ^= 0xFF;
            }
            v
        },
    );
    check_tamper(
        "dep11-icons",
        "dists/stable/main/dep11/icons-64x64.tar.gz",
        &|b| {
            let mut v = b.to_vec();
            if let Some(last) = v.last_mut() {
                *last ^= 0xFF;
            }
            v
        },
    );

    // Tampered Release.gpg with InRelease removed, and both signatures removed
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
    let d_rgpg = base.join("apt-tamper-release-gpg");
    let c_rgpg = setup_isolated_apt(&d_rgpg, port, good_gpg, sources_template);
    assert!(
        !run_apt("apt-get", &c_rgpg, &d_rgpg.join("gnupg"), &["update"], None)
            .status
            .success(),
        "(c) apt-get update must fail on tampered Release.gpg"
    );
    fs::remove_file(&release_gpg).expect("remove Release.gpg");
    let d_nosig = base.join("apt-tamper-nosig");
    let c_nosig = setup_isolated_apt(&d_nosig, port, good_gpg, sources_template);
    assert!(
        !run_apt(
            "apt-get",
            &c_nosig,
            &d_nosig.join("gnupg"),
            &["update"],
            None
        )
        .status
        .success(),
        "(c) apt-get update must fail when signatures are missing"
    );
    fs::write(&inrelease, &orig_in).expect("restore InRelease");
    fs::write(&release_gpg, &orig_gpg).expect("restore Release.gpg");

    // Tampered .deb rejected by apt-get download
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
    let deb = find_deb_package();
    let root = workspace_root();
    let tmp = short_tempdir("kestic-276-5");
    let (sec_asc, pub_asc, pub_gpg) =
        generate_test_gpg_key(tmp.path(), "UnpackKey", "unpack@example.invalid", "");
    let (_wrong_sec, _wrong_asc, wrong_gpg) =
        generate_test_gpg_key(tmp.path(), "OtherKey", "other@example.invalid", "");

    let repo_dir = tmp.path().join("repo");
    let tarball = tmp.path().join("apt-repo.tar.gz");
    let build = Command::new("python3")
        .arg(builder_script())
        .args(["build", "--deb"])
        .arg(&deb)
        .args(["--output"])
        .arg(&repo_dir)
        .args(["--svg"])
        .arg(root.join("packaging/icons/hicolor/scalable/apps/kestic.svg"))
        .args(["--gpg-key"])
        .arg(&sec_asc)
        .args(["--tarball"])
        .arg(&tarball)
        .output()
        .expect("build tarball");
    assert!(
        build.status.success(),
        "build tarball failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    // Write valid SHA256SUMS for tarball
    let sha_out = Command::new("sha256sum")
        .arg("apt-repo.tar.gz")
        .current_dir(tmp.path())
        .output()
        .expect("sha256sum");
    let sums = tmp.path().join("SHA256SUMS");
    fs::write(&sums, &sha_out.stdout).expect("write SHA256SUMS");

    // (a) Valid unpack with both .asc and .gpg keys + --sha256sums
    for (tag, key) in [("asc", &pub_asc), ("gpg", &pub_gpg)] {
        let dest = tmp.path().join(format!("dest-{tag}"));
        let out = Command::new("python3")
            .arg(builder_script())
            .args(["unpack", "--tarball"])
            .arg(&tarball)
            .args(["--dest"])
            .arg(&dest)
            .args(["--verify-key"])
            .arg(key)
            .args(["--sha256sums"])
            .arg(&sums)
            .output()
            .expect("unpack");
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

    let fail_key = Command::new("python3")
        .arg(builder_script())
        .args(["unpack", "--tarball"])
        .arg(&tarball)
        .args(["--dest"])
        .arg(&preserved)
        .args(["--verify-key"])
        .arg(&wrong_gpg)
        .output()
        .expect("unpack wrong key");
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
    let fail_sums = Command::new("python3")
        .arg(builder_script())
        .args(["unpack", "--tarball"])
        .arg(&tarball)
        .args(["--dest"])
        .arg(&preserved)
        .args(["--verify-key"])
        .arg(&pub_gpg)
        .args(["--sha256sums"])
        .arg(&bad_sums)
        .output()
        .expect("unpack bad sums");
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
    let fail_sym = Command::new("python3")
        .arg(builder_script())
        .args(["unpack", "--tarball"])
        .arg(&tarball)
        .args(["--dest"])
        .arg(&sym_dest)
        .args(["--verify-key"])
        .arg(&pub_gpg)
        .output()
        .expect("unpack symlink dest");
    assert!(
        !fail_sym.status.success(),
        "(b) unpack must refuse symlink dest"
    );
    assert_eq!(
        fs::read_to_string(preserved.join("sentinel.txt")).expect("read"),
        "original\n"
    );

    // Symlinked ancestor directory, dangling symlink parent, regular-file dest, leading-blank .asc key, stdlib-only check
    assert_unpack_extra_guards(tmp.path(), &tarball, &pub_asc, &pub_gpg);
}

fn assert_unpack_extra_guards(tmp: &Path, tarball: &Path, pub_asc: &Path, pub_gpg: &Path) {
    // Symlinked ancestor directory must be refused before mkdir creates subdirs outside
    let outside = tmp.join("outside");
    fs::create_dir_all(&outside).expect("mkdir outside");
    let sym_parent = tmp.join("sym-parent");
    symlink(&outside, &sym_parent).expect("symlink parent");
    let nested_dest = sym_parent.join("sub/apt");
    let fail_anc = Command::new("python3")
        .arg(builder_script())
        .args(["unpack", "--tarball"])
        .arg(tarball)
        .args(["--dest"])
        .arg(&nested_dest)
        .args(["--verify-key"])
        .arg(pub_gpg)
        .output()
        .expect("unpack symlinked ancestor");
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
    let fail_reg = Command::new("python3")
        .arg(builder_script())
        .args(["unpack", "--tarball"])
        .arg(tarball)
        .args(["--dest"])
        .arg(&reg_dest)
        .args(["--verify-key"])
        .arg(pub_gpg)
        .output()
        .expect("unpack onto regular file");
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
    let ok_blank = Command::new("python3")
        .arg(builder_script())
        .args(["unpack", "--tarball"])
        .arg(tarball)
        .args(["--dest"])
        .arg(tmp.join("dest-blank-asc"))
        .args(["--verify-key"])
        .arg(&blank_asc)
        .output()
        .expect("unpack leading-blank asc");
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

/// AC-M7-276-6 & AC-M9-217-5 (b): (a) Zero in-app update-check / APT URL references in
/// `{core,daemon,gui}/src/`; (b) `site/src/components/InstallSection.astro` documents the signed
/// APT repository.
#[test]
fn ac_m7_276_6_no_in_app_update_check_and_site_documents_apt() {
    let root = workspace_root();

    // (a) Zero call-home / APT URL references in app source crates
    let forbidden = [
        "swissbite.github.io/kestic/apt",
        "kestic-archive-keyring",
        "kestic.sources",
        "repos/Swissbite/kestic/releases/latest",
    ];
    for crate_src in ["core/src", "daemon/src", "gui/src"] {
        for ext in ["rs", "qml", "cpp", "h"] {
            for file in files_with_ext(&root.join(crate_src), ext) {
                let text = fs::read_to_string(&file).expect("read source");
                for needle in forbidden {
                    assert!(
                        !text.contains(needle),
                        "(a) forbidden in-app update/APT reference `{needle}` in {}",
                        file.display()
                    );
                }
            }
        }
    }

    // (b) Showcase site documents the signed APT source
    let install_section = fs::read_to_string(root.join("site/src/components/InstallSection.astro"))
        .expect("read InstallSection.astro");
    assert!(
        install_section.contains(APT_REPO_URL),
        "(b) site/src/components/InstallSection.astro must document {APT_REPO_URL}"
    );
    assert!(
        install_section.contains("kestic-archive-keyring.gpg"),
        "(b) site/src/components/InstallSection.astro must mention kestic-archive-keyring.gpg"
    );
}
