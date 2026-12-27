// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Prepared restic repositories for tests.
//!
//! `restic init` costs seconds, and every restic command spends most of its time in the scrypt
//! key derivation. One template repository per restic version and test run is therefore created
//! once and stored with a cheap scrypt key (N=1024, r=1, p=1), as restic's own test suite does.
//! Each test copies it and gets its own password and its own repository ID, so a mix-up of
//! destination secrets or a shared restic cache still makes tests fail.

use crate::password::strong_password;
use crate::random::{hex, random_bytes};
use crate::workspace::find_target_dir;
use aes::cipher::{BlockCipherEncrypt, KeyInit, KeyIvInit, StreamCipher};
use base64::prelude::{BASE64_STANDARD, Engine};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

/// Bumped whenever the template layout changes, so an old template is never reused.
const TEMPLATE_FORMAT: u32 = 1;

/// Cheap scrypt parameters for test keys: log2(N), r, p.
const TEST_KDF: (u8, u32, u32) = (10, 1, 1);

/// A repository copied from the template, with its own password and repository ID.
pub struct TestRepo {
    pub path: PathBuf,
    pub password: String,
    pub repo_id: String,
    /// Full 64-hex key ID of the primary (`password`) key.
    pub daily_key_id: String,
    /// Full 64-hex key ID of the optional second (recovery kit) key.
    pub kit_key_id: Option<String>,
}

/// Copies the template repository of `restic`'s version to `dest` (created if missing, must be
/// empty), then gives the copy a fresh [`strong_password`] and a fresh repository ID.
pub fn copy_template_repo(restic: &Path, dest: &Path) -> TestRepo {
    copy_template_repo_with_passwords(restic, dest, &strong_password(), None)
}

/// Copies the template repository of `restic`'s version to `dest` (created if missing, must be
/// empty), gives it a fresh repository ID, and writes cheap-[`TEST_KDF`] keys for `daily_pw`
/// and optional `kit_pw`. Passwords are used verbatim (exact raw UTF-8 bytes, without trimming
/// whitespace or stripping a UTF-8 BOM, matching `RESTIC_PASSWORD`).
pub fn copy_template_repo_with_passwords(
    restic: &Path,
    dest: &Path,
    daily_pw: &str,
    kit_pw: Option<&str>,
) -> TestRepo {
    let (template, template_password) = template_repo(restic);
    materialize_repo_copy(&template, &template_password, dest, daily_pw, kit_pw)
}

fn materialize_repo_copy(
    template: &Path,
    template_password: &str,
    dest: &Path,
    daily_pw: &str,
    kit_pw: Option<&str>,
) -> TestRepo {
    copy_dir(template, dest);

    let (key_path, key_json) = read_single_key(dest);
    let master = open_key(&key_json, template_password);
    let daily_key_id = write_key(dest, &key_json, &master, daily_pw);
    let kit_key_id = kit_pw.map(|pw| write_key(dest, &key_json, &master, pw));
    fs::remove_file(&key_path).expect("remove template key");

    let repo_id = hex(&random_bytes(32));
    rewrite_config_id(dest, &master, &repo_id);
    TestRepo {
        path: dest.to_path_buf(),
        password: daily_pw.to_string(),
        repo_id,
        daily_key_id,
        kit_key_id,
    }
}

/// Adds an additional cheap-[`TEST_KDF`] key protected by `new_pw` (with optional `hostname`
/// metadata) to an existing repository, using `existing_pw` to unlock the master key, and returns
/// the new key's 64-hex ID.
pub fn add_test_key(
    repo: &Path,
    existing_pw: &str,
    new_pw: &str,
    hostname: Option<&str>,
) -> String {
    let (mut template_key, master) = open_matching_key_with_json(repo, existing_pw);
    if let Some(host) = hostname {
        template_key["hostname"] = Value::from(host);
    }
    write_key(repo, &template_key, &master, new_pw)
}

/// Writes a valid restic-encrypted exclusive lock file into `repo/locks/` using the repository's
/// master key decrypted with `password`, returning the lock file's 64-hex ID.
pub fn write_exclusive_lock(repo: &Path, password: &str) -> String {
    let master = open_matching_key(repo, password);
    let keys = Keys::from_master_json(&master);
    let lock = serde_json::json!({
        "time": utc_now_rfc3339(),
        "exclusive": true,
        "hostname": "kestic-test-lock-holder",
        "username": "kestic-test",
        "pid": 1,
        "uid": 1000,
        "gid": 1000,
    });
    let sealed = keys.seal(&serde_json::to_vec(&lock).expect("lock json"));
    let lock_id = hex(&Sha256::digest(&sealed));
    let dir = repo.join("locks");
    fs::create_dir_all(&dir).expect("create locks dir");
    write_read_only(&dir.join(&lock_id), &sealed);
    lock_id
}

/// Number of root folders of [`big_tree`] whose name contains the filter text «bericht».
pub const BIG_TREE_MATCHES: usize = 37;
/// Of these, the names written in another case («BeRiCHT»).
pub const BIG_TREE_OTHER_CASE: usize = 5;

const BIG_TREE_TIME: &str = "2026-11-14 12:00:00";
const BIG_TREE_HOST: &str = "laptop";

/// A copied `big_tree` template repository along with its snapshot ID and root path.
pub struct BigTreeRepo {
    pub repo: TestRepo,
    pub snapshot_id: String,
    pub src_path: PathBuf,
}

#[derive(Clone)]
struct BigTreeTemplate {
    repo_dir: PathBuf,
    password: String,
    snapshot_id: String,
    src_path: PathBuf,
}

/// Builds a 1,000-folder, 100,000-file tree below `work`: every 27th folder name contains
/// «bericht» (37 in total, the first 5 as «BeRiCHT»).
pub fn big_tree(work: &Path) -> PathBuf {
    let root = work.join("big");
    for i in 0..1000usize {
        let name = match (i % 27, i / 27) {
            (0, k) if k < BIG_TREE_OTHER_CASE => format!("d{i:04}-BeRiCHT"),
            (0, k) if k < BIG_TREE_MATCHES => format!("d{i:04}-bericht"),
            _ => format!("d{i:04}"),
        };
        let dir = root.join(name);
        fs::create_dir_all(&dir).expect("mkdir big folder");
        for f in 0..100 {
            fs::write(dir.join(format!("f{f:03}")), b"").expect("write big file");
        }
    }
    root
}

/// Copies the cached `big_tree` template repository for `restic`'s version into `dest` with a
/// fresh password and repository ID.
pub fn copy_big_tree_template_repo(restic: &Path, dest: &Path) -> BigTreeRepo {
    let template = big_tree_template(restic);
    let repo = materialize_repo_copy(
        &template.repo_dir,
        &template.password,
        dest,
        &strong_password(),
        None,
    );
    BigTreeRepo {
        repo,
        snapshot_id: template.snapshot_id,
        src_path: template.src_path,
    }
}

fn big_tree_template(restic: &Path) -> BigTreeTemplate {
    static CACHE: OnceLock<Mutex<HashMap<(PathBuf, String), BigTreeTemplate>>> = OnceLock::new();
    let run_dir = fixtures_run_dir();
    let version = restic_version(restic);
    let key = (run_dir.clone(), version.clone());
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(existing) = cache.lock().expect("big_tree cache").get(&key)
        && existing.repo_dir.join("config").is_file()
    {
        return existing.clone();
    }
    let dir = run_dir.join(format!("big-tree-{version}"));
    let template = big_tree_template_in(&dir, restic);
    cache
        .lock()
        .expect("big_tree cache")
        .insert(key, template.clone());
    template
}

fn big_tree_template_in(dir: &Path, restic: &Path) -> BigTreeTemplate {
    big_tree_template_in_with_count(dir, restic, None)
}

fn big_tree_template_in_with_count(
    dir: &Path,
    restic: &Path,
    build_count: Option<&AtomicUsize>,
) -> BigTreeTemplate {
    static BUILD_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    if !dir.join("ready").is_file() {
        let _guard = BUILD_LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .expect("big_tree build lock");
        if !dir.join("ready").is_file() {
            if let Some(count) = build_count {
                count.fetch_add(1, Ordering::SeqCst);
            }
            create_big_tree_template(restic, dir);
        }
    }
    let password = fs::read_to_string(dir.join("password")).expect("read big_tree password");
    let snapshot_id =
        fs::read_to_string(dir.join("snapshot_id")).expect("read big_tree snapshot_id");
    let src_path =
        PathBuf::from(fs::read_to_string(dir.join("src_path")).expect("read big_tree src_path"));
    BigTreeTemplate {
        repo_dir: dir.join("repo"),
        password,
        snapshot_id: snapshot_id.trim().to_string(),
        src_path,
    }
}

fn create_big_tree_template(restic: &Path, dir: &Path) {
    let parent = dir.parent().expect("big_tree parent");
    fs::create_dir_all(parent).expect("create fixtures dir");
    let staging = tempfile::Builder::new()
        .prefix(".staging-big-tree-")
        .tempdir_in(parent)
        .expect("create big_tree staging dir");
    let root = staging.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).expect("chmod staging");

    let repo = root.join("repo");
    let base = copy_template_repo(restic, &repo);
    let password_file = root.join("password");
    fs::write(&password_file, &base.password).expect("write big_tree password");
    fs::set_permissions(&password_file, fs::Permissions::from_mode(0o600)).expect("chmod 0600");

    // Build the 100k-file source outside `.staging-*` so the recorded snapshot path stays clean,
    // and drop it immediately after backing up so the cache directory remains small.
    let src_temp = tempfile::Builder::new()
        .prefix("kestic-big-tree-src-")
        .tempdir_in(parent)
        .expect("create big_tree source tempdir");
    let src_path = big_tree(src_temp.path());
    let repo_arg = repo.to_str().expect("utf-8 repo path");
    let src_arg = src_path.to_str().expect("utf-8 src path");
    let out = Command::new(restic)
        .env_clear()
        .env("PATH", env::var_os("PATH").unwrap_or_default())
        .env("HOME", root)
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("RESTIC_CACHE_DIR", root.join("cache"))
        .env("TZ", "UTC")
        .arg("--password-file")
        .arg(&password_file)
        .args([
            "-r",
            repo_arg,
            "backup",
            "--no-cache",
            "--json",
            "--time",
            BIG_TREE_TIME,
            "--host",
            BIG_TREE_HOST,
            src_arg,
        ])
        .output()
        .expect("run restic backup for big_tree template");
    assert!(
        out.status.success(),
        "restic backup for big_tree template failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    drop(src_temp);
    let snapshot_id = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v["message_type"] == "summary")
        .and_then(|v| v["snapshot_id"].as_str().map(str::to_string))
        .expect("snapshot_id in big_tree backup summary");

    fs::remove_dir_all(root.join("cache")).ok();
    fs::write(root.join("snapshot_id"), &snapshot_id).expect("write snapshot_id");
    fs::write(root.join("src_path"), src_arg).expect("write src_path");
    fs::write(root.join("ready"), b"").expect("write ready marker");

    let built = staging.keep();
    if fs::rename(&built, dir).is_err() {
        fs::remove_dir_all(&built).expect("discard losing big_tree staging copy");
        assert!(
            dir.join("ready").is_file(),
            "big_tree template {} missing after concurrent creation",
            dir.display()
        );
    }
}

fn rewrite_snapshot(
    restic: &Path,
    repo: &Path,
    password: &str,
    snapshot_id: &str,
    mutate: impl FnOnce(&mut Value),
) -> String {
    let out = Command::new(restic)
        .env_clear()
        .env("PATH", env::var_os("PATH").unwrap_or_default())
        .arg("-r")
        .arg(repo)
        .args(["cat", "--no-cache", "snapshot", snapshot_id])
        .env("RESTIC_PASSWORD", password)
        .output()
        .expect("run restic cat snapshot");
    assert!(out.status.success(), "restic cat snapshot {snapshot_id}");
    let mut snapshot: Value = serde_json::from_slice(&out.stdout).expect("snapshot json");
    mutate(&mut snapshot);
    let keys = Keys::from_master_json(&open_matching_key(repo, password));
    // restic reads an unpacked file that starts with `{` as uncompressed JSON.
    let sealed = keys.seal(&serde_json::to_vec(&snapshot).expect("snapshot json"));
    let new_id = hex(&Sha256::digest(&sealed));
    let dir = repo.join("snapshots");
    write_read_only(&dir.join(&new_id), &sealed);
    fs::remove_file(dir.join(snapshot_id)).expect("remove old snapshot file");
    new_id
}

/// Rewrites the tags of `snapshot_id` in `repo` and returns the new snapshot ID.
pub fn set_snapshot_tags(
    restic: &Path,
    repo: &Path,
    password: &str,
    snapshot_id: &str,
    tags: &[&str],
) -> String {
    rewrite_snapshot(restic, repo, password, snapshot_id, |snapshot| {
        if tags.is_empty() {
            if let Some(map) = snapshot.as_object_mut() {
                map.remove("tags");
            }
        } else {
            snapshot["tags"] = Value::from(tags);
        }
    })
}

/// Rewrites snapshot `snapshot_id` of the local repository `repo` as if user `username` with
/// `uid` had made it (restic records the user running `backup`, which a test cannot change).
/// Returns the new snapshot ID: a snapshot file is named by the SHA-256 of its contents.
pub fn set_snapshot_owner(
    restic: &Path,
    repo: &Path,
    password: &str,
    snapshot_id: &str,
    owner: (u32, &str),
) -> String {
    rewrite_snapshot(restic, repo, password, snapshot_id, |snapshot| {
        // restic leaves `uid` out when it is 0 (root), so a root-made snapshot looks the same.
        if owner.0 == 0 {
            if let Some(map) = snapshot.as_object_mut() {
                map.remove("uid");
            }
        } else {
            snapshot["uid"] = Value::from(owner.0);
        }
        snapshot["username"] = Value::from(owner.1);
    })
}

/// Encryption and MAC keys as restic uses them: AES-256 key plus Poly1305-AES (`k`, `r`).
struct Keys {
    encrypt: Vec<u8>,
    mac_k: Vec<u8>,
    mac_r: Vec<u8>,
}

impl Keys {
    /// Keys derived from a password with scrypt, split like restic: 32 + 16 + 16 bytes.
    fn derive(password: &str, salt: &[u8], (log_n, r, p): (u8, u32, u32)) -> Self {
        let params = scrypt::Params::new(log_n, r, p).expect("scrypt params");
        let mut out = [0u8; 64];
        scrypt::scrypt(password.as_bytes(), salt, &params, &mut out).expect("scrypt");
        Self {
            encrypt: out[..32].to_vec(),
            mac_k: out[32..48].to_vec(),
            mac_r: out[48..].to_vec(),
        }
    }

    /// The master key from its decrypted JSON (`{"mac":{"k","r"},"encrypt"}`).
    fn from_master_json(master: &Value) -> Self {
        let field = |v: &Value| {
            BASE64_STANDARD
                .decode(v.as_str().expect("string"))
                .expect("b64")
        };
        Self {
            encrypt: field(&master["encrypt"]),
            mac_k: field(&master["mac"]["k"]),
            mac_r: field(&master["mac"]["r"]),
        }
    }

    /// Poly1305-AES over `ciphertext`: key `r || AES-128_k(iv)`.
    fn mac(&self, iv: &[u8], ciphertext: &[u8]) -> Vec<u8> {
        let mut s = aes::Block::try_from(iv).expect("16-byte iv");
        aes::Aes128::new_from_slice(&self.mac_k)
            .expect("mac k")
            .encrypt_block(&mut s);
        let mut key = self.mac_r.clone();
        key.extend_from_slice(&s);
        poly1305::Poly1305::new_from_slice(&key)
            .expect("poly1305 key")
            .compute_unpadded(ciphertext)
            .to_vec()
    }

    fn apply_ctr(&self, iv: &[u8], data: &mut [u8]) {
        ctr::Ctr128BE::<aes::Aes256>::new_from_slices(&self.encrypt, iv)
            .expect("aes-256-ctr")
            .apply_keystream(data);
    }

    /// Decrypts restic's `iv || ciphertext || mac`, returning `None` on length or MAC mismatch.
    fn try_open(&self, blob: &[u8]) -> Option<Vec<u8>> {
        if blob.len() < 32 {
            return None;
        }
        let (iv, rest) = blob.split_at(16);
        let (ciphertext, tag) = rest.split_at(rest.len() - 16);
        if self.mac(iv, ciphertext) != tag {
            return None;
        }
        let mut plain = ciphertext.to_vec();
        self.apply_ctr(iv, &mut plain);
        Some(plain)
    }

    /// Decrypts restic's `iv || ciphertext || mac`; panics if the MAC does not match.
    fn open(&self, blob: &[u8], what: &str) -> Vec<u8> {
        assert!(blob.len() >= 32, "{what}: ciphertext too short");
        self.try_open(blob).unwrap_or_else(|| {
            panic!("{what}: MAC mismatch (wrong password or changed restic format)")
        })
    }

    /// Encrypts `plain` as restic's `iv || ciphertext || mac` with a fresh IV.
    fn seal(&self, plain: &[u8]) -> Vec<u8> {
        let iv = random_bytes(16);
        let mut ciphertext = plain.to_vec();
        self.apply_ctr(&iv, &mut ciphertext);
        let tag = self.mac(&iv, &ciphertext);
        [iv, ciphertext, tag].concat()
    }
}

/// Path and contents of the only key file in `repo/keys`.
fn read_single_key(repo: &Path) -> (PathBuf, Value) {
    let keys: Vec<PathBuf> = fs::read_dir(repo.join("keys"))
        .expect("read keys dir")
        .map(|e| e.expect("key entry").path())
        .collect();
    assert_eq!(keys.len(), 1, "template must hold exactly one key");
    let json: Value =
        serde_json::from_slice(&fs::read(&keys[0]).expect("read key")).expect("key json");
    assert_eq!(
        json["kdf"], "scrypt",
        "restic key KDF changed; update repo_template.rs"
    );
    (keys[0].clone(), json)
}

/// Attempts to decrypt `key` (a restic key file) with `password`, returning `None` on wrong key.
fn try_open_key(key: &Value, password: &str) -> Option<Value> {
    let number = |name: &str| key[name].as_u64().expect("kdf parameter");
    let n = number("N");
    assert!(n.is_power_of_two(), "scrypt N must be a power of two");
    let params = (
        u8::try_from(n.trailing_zeros()).expect("log2 N"),
        u32::try_from(number("r")).expect("r"),
        u32::try_from(number("p")).expect("p"),
    );
    let salt = BASE64_STANDARD
        .decode(key["salt"].as_str().expect("salt"))
        .expect("salt b64");
    let data = BASE64_STANDARD
        .decode(key["data"].as_str().expect("data"))
        .expect("data b64");
    let plain = Keys::derive(password, &salt, params).try_open(&data)?;
    Some(serde_json::from_slice(&plain).expect("master key json"))
}

/// The decrypted master key JSON of `key` (a restic key file).
fn open_key(key: &Value, password: &str) -> Value {
    try_open_key(key, password)
        .expect("key file: MAC mismatch (wrong password or changed restic format)")
}

/// Decrypts the master key from whichever key file in `repo/keys/` matches `password`, returning
/// both that key file's JSON metadata and the decrypted master key JSON.
fn open_matching_key_with_json(repo: &Path, password: &str) -> (Value, Value) {
    for entry in fs::read_dir(repo.join("keys")).expect("read keys dir") {
        let path = entry.expect("key entry").path();
        let json: Value =
            serde_json::from_slice(&fs::read(&path).expect("read key")).expect("key json");
        assert_eq!(
            json["kdf"], "scrypt",
            "restic key KDF changed; update repo_template.rs"
        );
        if let Some(master) = try_open_key(&json, password) {
            return (json, master);
        }
    }
    panic!("no key in {} matches password", repo.join("keys").display());
}

/// Decrypts the master key from whichever key file in `repo/keys/` matches `password`.
fn open_matching_key(repo: &Path, password: &str) -> Value {
    open_matching_key_with_json(repo, password).1
}

/// Current wall-clock UTC time formatted as RFC 3339 (`YYYY-MM-DDTHH:MM:SSZ`) for restic lock JSON.
fn utc_now_rfc3339() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time after unix epoch")
        .as_secs();
    let days = (secs / 86_400).cast_signed();
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;
    // Civil date from Unix days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Writes a new key file for `master` protected by `password` with [`TEST_KDF`], named by the
/// SHA-256 of its contents like every restic key file, and returns that 64-hex key ID.
fn write_key(repo: &Path, template_key: &Value, master: &Value, password: &str) -> String {
    let salt = random_bytes(64);
    let plain = serde_json::to_vec(master).expect("master json");
    let data = Keys::derive(password, &salt, TEST_KDF).seal(&plain);
    let (log_n, r, p) = TEST_KDF;
    let mut key = template_key.clone();
    key["N"] = Value::from(1u64 << log_n);
    key["r"] = Value::from(r);
    key["p"] = Value::from(p);
    key["salt"] = Value::from(BASE64_STANDARD.encode(&salt));
    key["data"] = Value::from(BASE64_STANDARD.encode(&data));
    let raw = serde_json::to_vec(&key).expect("key json");
    let key_id = hex(&Sha256::digest(&raw));
    write_read_only(&repo.join("keys").join(&key_id), &raw);
    key_id
}

/// Re-encrypts the repository `config` with `repo_id` as its ID.
fn rewrite_config_id(repo: &Path, master: &Value, repo_id: &str) {
    let keys = Keys::from_master_json(master);
    let path = repo.join("config");
    let mut config: Value =
        serde_json::from_slice(&keys.open(&fs::read(&path).expect("read config"), "config"))
            .expect("config json");
    config["id"] = Value::from(repo_id);
    let sealed = keys.seal(&serde_json::to_vec(&config).expect("config json"));
    fs::remove_file(&path).expect("remove old config");
    write_read_only(&path, &sealed);
}

fn write_read_only(path: &Path, contents: &[u8]) {
    fs::write(path, contents).expect("write repository file");
    fs::set_permissions(path, fs::Permissions::from_mode(0o400)).expect("chmod 0400");
}

/// Copies `src` recursively into `dst`, keeping restic's owner-only directory permissions.
fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("create destination dir");
    let mode = fs::metadata(src)
        .expect("template dir metadata")
        .permissions();
    fs::set_permissions(dst, mode).expect("copy dir permissions");
    for entry in fs::read_dir(src).expect("read template dir") {
        let entry = entry.expect("template entry");
        let target = dst.join(entry.file_name());
        if entry.file_type().expect("file type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy template file");
        }
    }
}

/// `x.y.z` from `restic version`.
fn restic_version(restic: &Path) -> String {
    let out = Command::new(restic)
        .arg("version")
        .output()
        .expect("run restic version");
    let text = String::from_utf8_lossy(&out.stdout);
    text.split_whitespace()
        .nth(1)
        .filter(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'))
        .unwrap_or_else(|| panic!("unexpected `restic version` output: {text}"))
        .to_string()
}

/// Directory of the current test run's templates: `KESTIC_TEST_FIXTURE_RUN` (a fresh id per
/// `just test`/`just verify` run) or `local` for plain `cargo test`, where the template is reused
/// until `TEMPLATE_FORMAT` changes or `target/` is cleaned.
fn fixtures_run_dir() -> PathBuf {
    let run = env::var("KESTIC_TEST_FIXTURE_RUN")
        .ok()
        .filter(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .unwrap_or_else(|| "local".to_string());
    find_target_dir()
        .join("kestic-test-fixtures")
        .join(run)
        .join(format!("v{TEMPLATE_FORMAT}"))
}

/// The template repository and its password for `restic`'s version, created on first use.
fn template_repo(restic: &Path) -> (PathBuf, String) {
    template_in(&fixtures_run_dir().join(restic_version(restic)), restic)
}

/// The template repository in `dir` and its password, created there on first use.
fn template_in(dir: &Path, restic: &Path) -> (PathBuf, String) {
    if !dir.join("ready").is_file() {
        create_template(restic, dir);
    }
    let password = fs::read_to_string(dir.join("password")).expect("read template password");
    (dir.join("repo"), password)
}

/// Runs restic with an isolated environment (home, caches and config inside `home`).
fn run_restic(restic: &Path, home: &Path, password_file: &Path, args: &[&str]) -> Output {
    let path = env::var_os("PATH").unwrap_or_default();
    Command::new(restic)
        .env_clear()
        .env("PATH", path)
        .env("HOME", home)
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("RESTIC_CACHE_DIR", home.join("cache"))
        .arg("--password-file")
        .arg(password_file)
        .args(args)
        .output()
        .expect("run restic")
}

/// Builds the template in a private staging directory next to `dir` and moves it into place
/// atomically. A concurrent test process that loses the race discards its own staging copy.
fn create_template(restic: &Path, dir: &Path) {
    let parent = dir.parent().expect("template parent");
    fs::create_dir_all(parent).expect("create fixtures dir");
    let staging = tempfile::Builder::new()
        .prefix(".staging-")
        .tempdir_in(parent)
        .expect("create staging dir");
    let root = staging.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).expect("chmod staging");

    let password = strong_password();
    let password_file = root.join("password");
    fs::write(&password_file, &password).expect("write template password");
    fs::set_permissions(&password_file, fs::Permissions::from_mode(0o600)).expect("chmod 0600");

    let repo = root.join("repo");
    let repo_arg = repo.to_str().expect("utf-8 path");
    let init = run_restic(restic, root, &password_file, &["-r", repo_arg, "init"]);
    assert!(
        init.status.success(),
        "restic init for the test template failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let (key_path, key_json) = read_single_key(&repo);
    let master = open_key(&key_json, &password);
    write_key(&repo, &key_json, &master, &password);
    fs::remove_file(key_path).expect("remove expensive key");

    let check = run_restic(
        restic,
        root,
        &password_file,
        &["-r", repo_arg, "--no-lock", "cat", "config"],
    );
    assert!(
        check.status.success(),
        "restic rejects the re-wrapped template key: {}",
        String::from_utf8_lossy(&check.stderr)
    );
    fs::remove_dir_all(root.join("cache")).ok();
    fs::write(root.join("ready"), b"").expect("write ready marker");

    let built = staging.keep();
    if fs::rename(&built, dir).is_err() {
        fs::remove_dir_all(&built).expect("discard losing staging copy");
        assert!(
            dir.join("ready").is_file(),
            "template {} missing after concurrent creation",
            dir.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::restic_versions::{self, VersionDependent};

    /// restic's exit code for a wrong repository password.
    const EXIT_WRONG_PASSWORD: i32 = 12;

    /// Runs restic without lock against `repo` with `password` in an isolated home.
    fn restic_on(restic: &Path, repo: &TestRepo, password: &str, args: &[&str]) -> Output {
        let home = tempfile::tempdir().expect("home");
        let pw_file = home.path().join("pw");
        fs::write(&pw_file, password).expect("write pw");
        let mut full = vec!["-r", repo.path.to_str().expect("utf-8 path"), "--no-lock"];
        full.extend_from_slice(args);
        run_restic(restic, home.path(), &pw_file, &full)
    }

    fn config_id(restic: &Path, repo: &TestRepo) -> Value {
        let out = restic_on(restic, repo, &repo.password, &["cat", "config"]);
        assert!(out.status.success(), "copy does not open with its password");
        serde_json::from_slice::<Value>(&out.stdout).expect("config json")["id"].clone()
    }

    #[test]
    fn template_copies_open_with_own_password_and_id_for_each_restic_version() {
        for (label, restic) in restic_versions::all(VersionDependent::RepositoryFormat) {
            let tmp = tempfile::tempdir().expect("tmp");
            let a = copy_template_repo(&restic, &tmp.path().join("a"));
            let b = copy_template_repo(&restic, &tmp.path().join("b"));

            // (a) each copy opens with its own password and reports its own repository ID
            assert_eq!(
                config_id(&restic, &a),
                a.repo_id.as_str(),
                "{label}: id of a"
            );
            assert_eq!(
                config_id(&restic, &b),
                b.repo_id.as_str(),
                "{label}: id of b"
            );
            assert_ne!(a.repo_id, b.repo_id, "{label}: repository IDs differ");

            // (b) a random password and the other copy's password are both rejected
            let wrong = restic_on(&restic, &a, &strong_password(), &["cat", "config"]);
            assert_eq!(
                wrong.status.code(),
                Some(EXIT_WRONG_PASSWORD),
                "{label}: random pw"
            );
            let crossed = restic_on(&restic, &b, &a.password, &["cat", "config"]);
            assert_eq!(
                crossed.status.code(),
                Some(EXIT_WRONG_PASSWORD),
                "{label}: a's pw on b"
            );

            // (c) the copy's key uses the cheap test KDF
            let (_, key) = read_single_key(&a.path);
            assert_eq!(key["N"], 1u64 << TEST_KDF.0, "{label}: scrypt N");

            // (d) restic can back up into a copy and the repository checks clean
            let src = tmp.path().join("src");
            fs::create_dir_all(&src).expect("src");
            fs::write(src.join("f"), b"data").expect("file");
            let src_arg = src.to_str().expect("src");
            let backup = restic_on(&restic, &b, &b.password, &["backup", src_arg]);
            assert!(backup.status.success(), "{label}: backup into copy");
            let check = restic_on(&restic, &b, &b.password, &["check"]);
            assert!(check.status.success(), "{label}: check of copy");
        }
    }

    /// Runs restic with `RESTIC_PASSWORD` env var (verbatim bytes, no trimming/BOM strip).
    fn restic_on_env(restic: &Path, repo: &Path, password: &str, extra_args: &[&str]) -> Output {
        let home = tempfile::tempdir().expect("home");
        let path = env::var_os("PATH").unwrap_or_default();
        Command::new(restic)
            .env_clear()
            .env("PATH", path)
            .env("HOME", home.path())
            .env("XDG_CACHE_HOME", home.path().join("cache"))
            .env("XDG_CONFIG_HOME", home.path().join("config"))
            .env("RESTIC_CACHE_DIR", home.path().join("cache"))
            .env("RESTIC_PASSWORD", password)
            .arg("-r")
            .arg(repo)
            .args(extra_args)
            .output()
            .expect("run restic with RESTIC_PASSWORD")
    }

    #[test]
    fn copy_template_repo_with_passwords_opens_with_daily_kit_edge_ws_and_bom() {
        for (label, restic) in restic_versions::all(VersionDependent::RepositoryFormat) {
            let tmp = tempfile::tempdir().expect("tmp");

            // (a) Two-key repo: both daily_pw and kit_pw open the repo, use TEST_KDF, and their
            // reported key IDs match `restic key list --json`.
            let daily_pw = strong_password();
            let kit_pw = strong_password();
            let two_key = copy_template_repo_with_passwords(
                &restic,
                &tmp.path().join("two-key"),
                &daily_pw,
                Some(&kit_pw),
            );
            assert_eq!(two_key.password, daily_pw, "{label}: stored daily password");
            let kit_id = two_key.kit_key_id.as_deref().expect("kit_key_id present");
            assert_ne!(two_key.daily_key_id, kit_id, "{label}: distinct key IDs");

            let out_daily = restic_on_env(
                &restic,
                &two_key.path,
                &daily_pw,
                &["--no-lock", "key", "list", "--json"],
            );
            assert!(out_daily.status.success(), "{label}: daily key opens repo");
            let daily_keys: Vec<Value> =
                serde_json::from_slice(&out_daily.stdout).expect("key list json");
            assert_eq!(daily_keys.len(), 2, "{label}: exactly 2 keys");
            assert!(
                daily_keys
                    .iter()
                    .any(|k| k["id"] == two_key.daily_key_id && k["current"] == Value::Bool(true)),
                "{label}: daily_key_id is marked current"
            );

            let out_kit = restic_on_env(
                &restic,
                &two_key.path,
                &kit_pw,
                &["--no-lock", "key", "list", "--json"],
            );
            assert!(out_kit.status.success(), "{label}: kit key opens repo");
            let kit_keys: Vec<Value> =
                serde_json::from_slice(&out_kit.stdout).expect("kit key list json");
            assert!(
                kit_keys
                    .iter()
                    .any(|k| k["id"] == kit_id && k["current"] == Value::Bool(true)),
                "{label}: kit_key_id is marked current"
            );

            // Every key file in the repo uses TEST_KDF.
            for entry in fs::read_dir(two_key.path.join("keys")).expect("keys dir") {
                let raw = fs::read(entry.expect("entry").path()).expect("read key");
                let json: Value = serde_json::from_slice(&raw).expect("key json");
                assert_eq!(json["N"], 1u64 << TEST_KDF.0, "{label}: cheap scrypt N");
            }

            // (b) Edge-whitespace and UTF-8 BOM passwords are preserved verbatim (no trimming).
            let edge_pw = format!("  {} \t", strong_password());
            let bom_pw = format!("\u{feff}{}", strong_password());
            let special = copy_template_repo_with_passwords(
                &restic,
                &tmp.path().join("special"),
                &edge_pw,
                Some(&bom_pw),
            );
            let open_edge = restic_on_env(
                &restic,
                &special.path,
                &edge_pw,
                &["--no-lock", "cat", "config"],
            );
            assert!(open_edge.status.success(), "{label}: edge-whitespace opens");
            let trimmed_edge = restic_on_env(
                &restic,
                &special.path,
                edge_pw.trim(),
                &["--no-lock", "cat", "config"],
            );
            assert_eq!(
                trimmed_edge.status.code(),
                Some(EXIT_WRONG_PASSWORD),
                "{label}: trimmed edge password rejected"
            );
            let open_bom = restic_on_env(
                &restic,
                &special.path,
                &bom_pw,
                &["--no-lock", "cat", "config"],
            );
            assert!(open_bom.status.success(), "{label}: BOM password opens");
            let stripped_bom = restic_on_env(
                &restic,
                &special.path,
                bom_pw.trim_start_matches('\u{feff}'),
                &["--no-lock", "cat", "config"],
            );
            assert_eq!(
                stripped_bom.status.code(),
                Some(EXIT_WRONG_PASSWORD),
                "{label}: BOM-stripped password rejected"
            );
            // (c) `add_test_key` adds another cheap-KDF key with optional custom hostname.
            let extra_pw = strong_password();
            let extra_id = add_test_key(&two_key.path, &daily_pw, &extra_pw, Some("other-pc"));
            let out_extra = restic_on_env(
                &restic,
                &two_key.path,
                &extra_pw,
                &["--no-lock", "key", "list", "--json"],
            );
            assert!(out_extra.status.success(), "{label}: extra key opens repo");
            let extra_keys: Vec<Value> =
                serde_json::from_slice(&out_extra.stdout).expect("extra key list json");
            assert_eq!(extra_keys.len(), 3, "{label}: now 3 keys");
            assert!(
                extra_keys.iter().any(|k| {
                    k["id"] == extra_id
                        && k["current"] == Value::Bool(true)
                        && k["hostName"] == "other-pc"
                }),
                "{label}: extra key has matching id, current=true, and hostName=other-pc"
            );
        }
    }

    #[test]
    fn write_exclusive_lock_blocks_restic_cat_config_with_exit_11() {
        const EXIT_LOCKED: i32 = 11;
        for (label, restic) in restic_versions::all(VersionDependent::ExitCodes) {
            let tmp = tempfile::tempdir().expect("tmp");
            let daily_pw = strong_password();
            let kit_pw = strong_password();
            let repo = copy_template_repo_with_passwords(
                &restic,
                &tmp.path().join("locked"),
                &daily_pw,
                Some(&kit_pw),
            );
            let lock_id = write_exclusive_lock(&repo.path, &kit_pw);
            assert!(
                repo.path.join("locks").join(&lock_id).is_file(),
                "{label}: lock file created"
            );
            // `restic cat config` (without `--no-lock`) must fail with Exit 11.
            let locked = restic_on_env(&restic, &repo.path, &daily_pw, &["cat", "config"]);
            assert_eq!(
                locked.status.code(),
                Some(EXIT_LOCKED),
                "{label}: exclusive lock causes exit 11, stderr: {}",
                String::from_utf8_lossy(&locked.stderr)
            );
            // `--no-lock` still succeeds.
            let unlocked_read = restic_on_env(
                &restic,
                &repo.path,
                &daily_pw,
                &["--no-lock", "cat", "config"],
            );
            assert!(
                unlocked_read.status.success(),
                "{label}: --no-lock succeeds despite exclusive lock"
            );
        }
    }

    #[test]
    fn concurrent_first_use_builds_one_template_and_leaves_no_staging() {
        let (_, restic) = restic_versions::latest().pop().expect("restic");
        let parent = tempfile::tempdir().expect("fixtures parent");
        let dir = parent.path().join("version");
        let passwords: Vec<String> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..4)
                .map(|_| scope.spawn(|| template_in(&dir, &restic).1))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("template thread"))
                .collect()
        });
        // (a) every caller sees the same template password
        assert!(passwords.iter().all(|p| *p == passwords[0]));
        // (b) only the finished template remains, no staging directory
        let entries: Vec<String> = fs::read_dir(parent.path())
            .expect("read parent")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["version".to_string()]);
    }

    #[test]
    fn big_tree_template_copies_open_with_own_password_id_and_tags() {
        for (label, restic) in restic_versions::all(VersionDependent::RepositoryFormat) {
            let tmp = tempfile::tempdir().expect("tmp");
            let a = copy_big_tree_template_repo(&restic, &tmp.path().join("a"));
            let b = copy_big_tree_template_repo(&restic, &tmp.path().join("b"));

            assert_ne!(a.repo.password, b.repo.password, "{label}: distinct pw");
            assert_ne!(a.repo.repo_id, b.repo.repo_id, "{label}: distinct id");
            assert!(
                !a.src_path.to_string_lossy().contains(".staging-"),
                "{label}: no staging segment in src_path: {}",
                a.src_path.display()
            );

            let snap_out = restic_on_env(
                &restic,
                &a.repo.path,
                &a.repo.password,
                &["--no-lock", "snapshots", "--json", &a.snapshot_id],
            );
            assert!(snap_out.status.success(), "{label}: snapshots json");
            let snaps: Vec<Value> = serde_json::from_slice(&snap_out.stdout).expect("snaps json");
            assert_eq!(snaps.len(), 1, "{label}: one snapshot");
            assert!(
                snaps[0]["time"]
                    .as_str()
                    .is_some_and(|t| t.starts_with("2026-11-14T12:00:00")),
                "{label}: deterministic time: {:?}",
                snaps[0]["time"]
            );
            assert_eq!(
                snaps[0]["hostname"], "laptop",
                "{label}: deterministic host"
            );

            let src_arg = a.src_path.to_str().expect("utf-8 src_path");
            let ls_out = restic_on_env(
                &restic,
                &a.repo.path,
                &a.repo.password,
                &["--no-lock", "ls", "--json", &a.snapshot_id, src_arg],
            );
            assert!(ls_out.status.success(), "{label}: restic ls big_tree");
            let dirs: Vec<Value> = String::from_utf8_lossy(&ls_out.stdout)
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .filter(|v| v["message_type"] == "node" && v["path"] != src_arg)
                .collect();
            assert_eq!(dirs.len(), 1000, "{label}: 1000 top folders");
            let lower_matches = dirs
                .iter()
                .filter(|v| {
                    v["name"]
                        .as_str()
                        .is_some_and(|n| n.to_lowercase().contains("bericht"))
                })
                .count();
            let upper_matches = dirs
                .iter()
                .filter(|v| v["name"].as_str().is_some_and(|n| n.contains("BeRiCHT")))
                .count();
            assert_eq!(lower_matches, BIG_TREE_MATCHES, "{label}: bericht matches");
            assert_eq!(
                upper_matches, BIG_TREE_OTHER_CASE,
                "{label}: BeRiCHT matches"
            );

            let tagged_id = set_snapshot_tags(
                &restic,
                &a.repo.path,
                &a.repo.password,
                &a.snapshot_id,
                &["kestic:backup-1", "with space"],
            );
            let tagged_out = restic_on_env(
                &restic,
                &a.repo.path,
                &a.repo.password,
                &["--no-lock", "snapshots", "--json", &tagged_id],
            );
            assert!(tagged_out.status.success(), "{label}: read tagged snapshot");
            let tagged_snaps: Vec<Value> =
                serde_json::from_slice(&tagged_out.stdout).expect("tagged snaps");
            assert_eq!(
                tagged_snaps[0]["tags"],
                serde_json::json!(["kestic:backup-1", "with space"]),
                "{label}: custom tags preserved"
            );

            let cleared_id =
                set_snapshot_tags(&restic, &a.repo.path, &a.repo.password, &tagged_id, &[]);
            let cleared_out = restic_on_env(
                &restic,
                &a.repo.path,
                &a.repo.password,
                &["--no-lock", "snapshots", "--json", &cleared_id],
            );
            assert!(
                cleared_out.status.success(),
                "{label}: read cleared snapshot"
            );
            let cleared_snaps: Vec<Value> =
                serde_json::from_slice(&cleared_out.stdout).expect("cleared snaps");
            assert!(
                cleared_snaps[0]
                    .get("tags")
                    .is_none_or(|t| t.is_null() || t.as_array().is_some_and(Vec::is_empty)),
                "{label}: empty tags cleared: {:?}",
                cleared_snaps[0].get("tags")
            );

            let bad_id = std::panic::catch_unwind(|| {
                set_snapshot_tags(
                    &restic,
                    &a.repo.path,
                    &a.repo.password,
                    "deadbeef",
                    &["kestic:x"],
                );
            });
            assert!(
                bad_id.is_err(),
                "{label}: invalid snapshot ID panics cleanly"
            );

            let extra_src = tmp.path().join("extra");
            fs::create_dir_all(&extra_src).expect("extra");
            fs::write(extra_src.join("f.txt"), b"ok").expect("write extra");
            let extra_arg = extra_src.to_str().expect("extra utf-8");
            let backup = restic_on_env(
                &restic,
                &b.repo.path,
                &b.repo.password,
                &["backup", extra_arg],
            );
            assert!(
                backup.status.success(),
                "{label}: subsequent backup into copy"
            );
            let check = restic_on_env(&restic, &b.repo.path, &b.repo.password, &["check"]);
            assert!(check.status.success(), "{label}: check after backup");
        }
    }

    #[test]
    fn big_tree_concurrent_first_use_builds_one_template_and_leaves_no_staging() {
        let (_, restic) = restic_versions::latest().pop().expect("restic");
        let parent = tempfile::tempdir().expect("big_tree fixtures parent");
        let dir = parent.path().join("version");
        let builds = AtomicUsize::new(0);
        let results: Vec<(String, String)> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        let t = big_tree_template_in_with_count(&dir, &restic, Some(&builds));
                        (t.password, t.snapshot_id)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("big_tree template thread"))
                .collect()
        });
        assert_eq!(
            builds.load(Ordering::SeqCst),
            1,
            "concurrent cold start builds template exactly once"
        );
        assert!(results.iter().all(|r| r == &results[0]));
        let entries: Vec<String> = fs::read_dir(parent.path())
            .expect("read parent")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["version".to_string()]);
    }
}
