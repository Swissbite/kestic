// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M7-#276 (part 1): pinned archive keyring in the `.deb`, debconf-managed deb822 APT source,
//! maintainer scripts under isolated `DPKG_ROOT`, shared cached disposable GPG keys, and zero
//! in-app update-check / APT URL call-home checks.

use super::{
    cached_primary_gpg_key, deb_contents, deb_control, empty_gnupghome, kill_gpg_agent,
    unpacked_deb_control_dir, unpacked_deb_root,
};
use kestic_test_support::tools::short_tempdir;
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::fs;
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::{Command, Stdio};

pub(super) const APT_REPO_URL: &str = "https://swissbite.github.io/kestic/apt";
pub(super) const KEYRING_ABS_PATH: &str = "/usr/share/keyrings/kestic-archive-keyring.gpg";
const PROD_KEY_FPR: &str = "46C96074D57229245BA4E98F596127B1F4B95338";
const PROD_KEY_UID: &str = "Kestic Package Signing Key <david@daester.net>";
const KEYRING_PKG_PATH: &str = "usr/share/keyrings/kestic-archive-keyring.gpg";

/// Runs `commands` through `debconf-communicate` and asserts one `0 ...` reply per non-empty line.
fn assert_debconf_ok(dpkg_root: &Path, commands: &str, label: &str) {
    let expected = commands.lines().filter(|l| !l.trim().is_empty()).count();
    let reply = debconf_communicate(dpkg_root, "en", commands);
    let reply_lines: Vec<&str> = reply.lines().collect();
    assert_eq!(
        reply_lines.len(),
        expected,
        "{label}: expected {expected} debconf reply line(s), got: {reply:?}"
    );
    assert!(
        reply_lines.iter().all(|l| l.starts_with("0 ")),
        "{label}: debconf command failed: {reply:?}"
    );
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

pub(super) fn derive_sources_via_postinst(tmp: &Path) -> String {
    let ctrl = unpacked_deb_control_dir();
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

/// AC-M7-276-1: The `.deb` ships `/usr/share/keyrings/kestic-archive-keyring.gpg` (`0644`,
/// binary dearmored OpenPGP matching `packaging/apt/kestic-archive-keyring.asc`) with exact
/// fingerprint, single key (`pub == 1`, `sec == 0`, `uid == 1`), `gpgv` packet validity,
/// `debconf (>= 0.5) | debconf-2.0` in `Depends`, and idempotent `just deb` dearmoring.
#[test]
fn ac_m7_276_1_deb_ships_pinned_archive_keyring() {
    let root = workspace_root();
    let tmp = short_tempdir("kestic-276-1");

    // (a) Mode 0644 in `.deb` and binary non-armored OpenPGP matching repo `.asc`
    let contents = deb_contents();
    let keyring_line = contents
        .lines()
        .find(|l| l.ends_with(&format!("./{KEYRING_PKG_PATH}")))
        .unwrap_or_else(|| panic!("(a) missing ./{KEYRING_PKG_PATH} in .deb:\n{contents}"));
    assert!(
        keyring_line.starts_with("-rw-r--r--"),
        "(a) keyring mode must be 0644, got: {keyring_line}"
    );

    let packaged_gpg = unpacked_deb_root().join(KEYRING_PKG_PATH);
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
    let probe_sec = &cached_primary_gpg_key().sec_asc;
    let probe_gnupg = tmp.path().join("gnupg-probe-sign");
    fs::create_dir_all(&probe_gnupg).expect("mkdir probe sign");
    fs::set_permissions(&probe_gnupg, fs::Permissions::from_mode(0o700)).expect("chmod");
    let imp = Command::new("gpg")
        .arg("--homedir")
        .arg(&probe_gnupg)
        .args(["--batch", "--import"])
        .arg(probe_sec)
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
    let tmp = short_tempdir("kestic-276-2");
    let ctrl = unpacked_deb_control_dir();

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
    assert_postinst_safety_cases(tmp.path(), ctrl, &dpkg_root, &sources_file);

    // (d) postrm remove, upgrade, purge (managed, user-authored, symlink, missing confmodule)
    assert_postrm_cases(tmp.path(), ctrl, &dpkg_root, &sources_file);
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
    assert_debconf_ok(
        dpkg_root,
        "SET kestic/add-apt-source false\nFSET kestic/add-apt-source seen true\n",
        "(c) preseed false before pre-0.7.0 upgrade",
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
    assert_debconf_ok(
        dpkg_root,
        "SET kestic/add-apt-source true\n",
        "(c) restore debconf true",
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
    assert_debconf_ok(
        dpkg_root,
        "SET kestic/add-apt-source false\nFSET kestic/add-apt-source seen true\n",
        "(c) preseed false on header-edited file",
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
    assert_debconf_ok(
        dpkg_root,
        "SET kestic/add-apt-source true\n",
        "(c) restore debconf true before managed file reset",
    );
    assert!(
        run_debconf_script(dpkg_root, &ctrl.join("postinst"), &["configure", ""], &[])
            .status
            .success()
    );
    assert_debconf_ok(
        dpkg_root,
        "SET kestic/add-apt-source false\nFSET kestic/add-apt-source seen true\n",
        "(c) preseed false",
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

    assert_debconf_ok(
        dpkg_root,
        "SET kestic/add-apt-source true\n",
        "(c) set debconf true before user-file checks",
    );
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

    assert_postinst_symlink_cases(base, ctrl, dpkg_root, sources_file);
}

fn assert_postinst_symlink_cases(base: &Path, ctrl: &Path, dpkg_root: &Path, sources_file: &Path) {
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
    assert_debconf_ok(
        dpkg_root,
        "SET kestic/add-apt-source false\n",
        "(c) set debconf false before symlink check",
    );
    let out = run_debconf_script(dpkg_root, &ctrl.join("postinst"), &["configure", ""], &[]);
    assert!(out.status.success(), "(c) postinst false on symlink");
    assert!(
        sources_file.symlink_metadata().is_ok(),
        "(c) false must not remove symlink"
    );
    fs::remove_file(sources_file).expect("rm symlink");

    // Dangling symlink
    symlink(base.join("dangling-target"), sources_file).expect("dangling symlink");
    assert_debconf_ok(
        dpkg_root,
        "SET kestic/add-apt-source true\n",
        "(c) set debconf true before dangling symlink check",
    );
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
    assert_debconf_ok(
        dpkg_root,
        "SET kestic/add-apt-source true\n",
        "(d) set debconf true before postrm checks",
    );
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
