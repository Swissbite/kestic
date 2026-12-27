// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shared repository, destination, backup, snapshot, SFTP, release-mock, and German catalog
//! fixtures for `daemon/tests/it/`.

use super::daemon_rig::{TestDaemon, TestDaemonOpts, spawn_test_daemon};
use super::isolation::{
    ResticVariant, find_kestic_binary, isolated_secret_store, restic_variants_latest,
};
use super::restic_spy::{ResticWrapper, restic_cmd};
use kestic_core::clock::{Clock, FakeClock};
use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::destination::{DestinationSetupMode, setup_destination};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, MaintenanceSchedule, Schedule,
    Source, TimeOfDay,
};
use kestic_core::provider::check_binary_version;
use kestic_core::restic::ResticRuntime;
use kestic_core::restic::release::{TrustAnchor, set_test_anchor};
use kestic_core::secrets::SecretValue;
use kestic_daemon::dbus_api::{
    BackendSecrets, ConnectionTestResultDto, HostKeyDto, KesticClient, SnapshotQueryPage,
    SnapshotQueryStatusDto,
};
use kestic_daemon::i18n::{DaemonTranslator, PassthroughTranslator, set_daemon_translator};
use kestic_i18n::codes::ConnectionTestCode;
use kestic_test_support::po::{catalog, translations};
use kestic_test_support::release_mock::{ReleaseFiles, ReleaseMock, Route, TestSigningKey};
use kestic_test_support::repo_template::copy_template_repo;
pub use kestic_test_support::repo_template::{BIG_TREE_MATCHES, BIG_TREE_OTHER_CASE};
use kestic_test_support::runtime_dir::private_runtime_dir;
use kestic_test_support::sftp_server::SftpServerGuard;
use kestic_test_support::tools::RestServerGuard;
use kestic_test_support::wait::wait_for_value;
use kestic_test_support::workspace::workspace_root;
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use time::macros::datetime;

// --- Local & REST repository seeding ----------------------------------------------------------

/// Copies a prepared repository to `repo_dir` and connects it with the real `restic_bin`
/// (`ConnectExisting`), storing its generated password in the isolated test keyring.
pub fn seed_local_destination(
    root: &Path,
    restic_bin: &Path,
    name: &str,
    repo_dir: &Path,
) -> (Destination, String) {
    let clock = FakeClock::new(datetime!(2026-12-01 10:00:00 UTC));
    seed_local_destination_with_clock(root, restic_bin, name, repo_dir, &clock)
}

/// Like [`seed_local_destination`], using an injected [`Clock`].
pub fn seed_local_destination_with_clock(
    root: &Path,
    restic_bin: &Path,
    name: &str,
    repo_dir: &Path,
    clock: &dyn Clock,
) -> (Destination, String) {
    let repo = copy_template_repo(restic_bin, repo_dir);
    let dest = Destination::new(
        name,
        DestinationKind::Local {
            path: repo_dir.to_path_buf(),
        },
    )
    .expect("destination");
    let resolved = check_binary_version(restic_bin).expect("resolve restic");
    let store = isolated_secret_store();
    let kestic = find_kestic_binary();
    let cache = root.join("seed-restic-cache");
    let runtime = ResticRuntime {
        resolved: &resolved,
        kestic_binary: &kestic,
        secret_store: &store,
        clock,
        cache_dir: Some(&cache),
        runtime_dir: Some(private_runtime_dir()),
        ssh_config: None,
    };
    setup_destination(
        &dest,
        DestinationSetupMode::ConnectExisting,
        &SecretValue::from_str_secret(&repo.password),
        &BackendCredentials::none(),
        &runtime,
    )
    .expect("connect repo");
    (dest, repo.password)
}

/// Writes `num_files` incompressible blobs of `bytes_per_file` bytes below `dir`.
pub fn write_incompressible_dataset(dir: &Path, num_files: usize, bytes_per_file: usize) {
    fs::create_dir_all(dir).expect("mkdir dataset");
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut buf = vec![0u8; bytes_per_file];
    for idx in 0..num_files {
        for chunk in buf.as_chunks_mut::<8>().0 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *chunk = state.to_le_bytes();
        }
        let path = dir.join(format!("blob_{idx:03}.bin"));
        let mut f = fs::File::create(&path).expect("create dataset file");
        f.write_all(&buf).expect("write dataset file");
    }
}

/// What [`add_local_backup`] created: the destination, the backup and their directories.
pub struct LocalBackupFixture {
    pub dest: Destination,
    pub backup: Backup,
    pub backup_id_str: String,
    pub repo_dir: PathBuf,
    pub src_dir: PathBuf,
    /// Generated password of the repository.
    pub password: String,
}

/// Copies a prepared repository (for `restic`'s version) to `repo_dir` and adds it as local
/// destination `name` through the daemon API (`"connect"`); `configure` adjusts the destination
/// before it is added. Returns the destination and its generated password.
pub fn add_local_destination(
    client: &KesticClient,
    restic: &Path,
    repo_dir: &Path,
    name: &str,
    configure: impl FnOnce(&mut Destination),
) -> (Destination, String) {
    let repo = copy_template_repo(restic, repo_dir);
    let mut dest = Destination::new(
        name,
        DestinationKind::Local {
            path: repo_dir.to_path_buf(),
        },
    )
    .expect("dest");
    configure(&mut dest);
    let custom_maintenance = dest.maintenance.clone();
    client
        .add_destination(&dest, "connect", &repo.password, &BackendSecrets::default())
        .expect("add destination");
    if custom_maintenance != MaintenanceSchedule::default() {
        client
            .update_destination_maintenance(dest.id.as_str(), &custom_maintenance)
            .expect("update destination maintenance");
    }
    (dest, repo.password)
}

/// Copies a prepared repository into the directory of the local destination `dest` and connects
/// it through the daemon API (`"connect"`). Returns the generated repository password.
pub fn connect_local_repo(client: &KesticClient, restic: &Path, dest: &Destination) -> String {
    let DestinationKind::Local { path } = &dest.kind else {
        panic!("connect_local_repo needs a local destination");
    };
    let repo = copy_template_repo(restic, path);
    client
        .add_destination(dest, "connect", &repo.password, &BackendSecrets::default())
        .expect("add local destination");
    repo.password
}

/// Copies a prepared repository into the directory behind `server` and connects it as REST
/// destination `dest` through the daemon API (`"connect"`, with the server password when the
/// server has authentication). Returns the generated repository password.
pub fn connect_rest_repo(
    client: &KesticClient,
    restic: &Path,
    server: &RestServerGuard,
    dest: &Destination,
) -> String {
    let repo = copy_template_repo(restic, &server.repo_dir());
    let backend = server
        .auth()
        .map_or_else(BackendSecrets::default, |(_, password)| {
            BackendSecrets::rest(password)
        });
    client
        .add_destination(dest, "connect", &repo.password, &backend)
        .expect("add REST destination");
    repo.password
}

/// Creates a folder backup `name` (daily 12:00) on destination `dest_id` through the daemon API;
/// `src_dir` gets a one-file source. The returned backup carries the id assigned by the daemon.
pub fn add_folder_backup(
    client: &KesticClient,
    src_dir: &Path,
    dest_id: &DestinationId,
    name: &str,
    configure: impl FnOnce(&mut Backup),
) -> Backup {
    fs::create_dir_all(src_dir).expect("mkdir src");
    fs::write(src_dir.join("data.txt"), format!("payload {name}")).expect("write src");
    let mut backup = Backup::new(name, Source::folder(src_dir), dest_id.clone()).expect("backup");
    backup.schedule = Schedule::Daily {
        time: TimeOfDay::NOON,
    };
    configure(&mut backup);
    let backup_id_str = client.add_backup(&backup).expect("add backup");
    backup.id = BackupId::parse(&backup_id_str).expect("backup id");
    backup
}

/// Creates a folder backup `name` (daily 12:00) with a one-file source and a local destination
/// (a copy of the prepared repository, [`add_local_destination`]) through the daemon API.
pub fn add_local_backup(
    client: &KesticClient,
    restic: &Path,
    root: &Path,
    sub: &str,
    name: &str,
    configure: impl FnOnce(&mut Backup),
) -> LocalBackupFixture {
    let repo_dir = root.join(sub).join(format!("repo-{name}"));
    let src_dir = root.join(sub).join(format!("src-{name}"));
    let (dest, password) =
        add_local_destination(client, restic, &repo_dir, &format!("Dest {name}"), |_| {});
    let backup = add_folder_backup(client, &src_dir, &dest.id, name, configure);
    LocalBackupFixture {
        dest,
        backup_id_str: backup.id.as_str().to_string(),
        backup,
        repo_dir,
        src_dir,
        password,
    }
}

// --- Snapshot & variant helpers ---------------------------------------------------------------

/// A fixture around a daemon started for one restic version.
pub trait VariantFixture {
    /// Stops the daemon of the fixture.
    fn stop(self);
}

/// Runs `body` against the current restic (see [`restic_variants_latest`]) with the fixture
/// `start` creates for it below the test root `root`, and stops the fixture's daemon afterwards.
pub fn for_each_variant_with<F: VariantFixture>(
    root: &Path,
    start: impl Fn(&Path, &ResticVariant) -> F,
    body: impl Fn(&F, &ResticVariant),
) {
    for_variants_with(restic_variants_latest(), root, start, body);
}

/// Like [`for_each_variant_with`], once per variant of `variants`.
pub fn for_variants_with<F: VariantFixture>(
    variants: Vec<ResticVariant>,
    root: &Path,
    start: impl Fn(&Path, &ResticVariant) -> F,
    body: impl Fn(&F, &ResticVariant),
) {
    for variant in variants {
        let fixture = start(root, &variant);
        body(&fixture, &variant);
        fixture.stop();
    }
}

/// A page of up to 1000 entries without filter.
pub fn big_page() -> SnapshotQueryPage {
    SnapshotQueryPage {
        limit: 1000,
        ..SnapshotQueryPage::default()
    }
}

/// Waits until snapshot query `query_id` is no longer running and returns its status with
/// `page`.
pub fn wait_query(
    client: &KesticClient,
    query_id: &str,
    page: &SnapshotQueryPage,
) -> SnapshotQueryStatusDto {
    wait_for_value(
        Duration::from_secs(90),
        &format!("snapshot query {query_id} to end"),
        || {
            client
                .get_snapshot_query_status(query_id, page)
                .expect("GetSnapshotQueryStatus")
        },
        |st| st.state != "running",
    )
}

/// A snapshot to write with restic: tag (empty: none), time in UTC (restic format «2026-11-15
/// 12:00:00», which restic reads in the time zone of `TZ`) and host.
pub struct RawSnapshot<'a> {
    pub tag: &'a str,
    pub time: &'a str,
    pub host: &'a str,
}

/// `--tag <tag>`, or nothing for a snapshot without tag.
fn tag_args(tag: &str) -> Vec<&str> {
    if tag.is_empty() {
        Vec::new()
    } else {
        vec!["--tag", tag]
    }
}

/// Writes `snap` into the local repository `repo` with `restic`; the source below `work` gets a
/// file whose content differs per snapshot, so each snapshot adds new data.
pub fn write_snapshot(
    restic: &Path,
    repo: &Path,
    password: &str,
    work: &Path,
    snap: &RawSnapshot<'_>,
) {
    let src = work.join(format!("raw-{}", snap.tag.replace(':', "-")));
    fs::create_dir_all(&src).expect("mkdir raw source");
    fs::write(
        src.join("data.txt"),
        format!("{} {} {}", snap.tag, snap.time, snap.host).repeat(200),
    )
    .expect("write raw source");
    let out = restic_cmd(restic, repo, password)
        .args(["backup", "--no-cache", "--json"])
        .args(tag_args(snap.tag))
        .args(["--time", snap.time, "--host", snap.host])
        .env("TZ", "UTC")
        .arg(&src)
        .output()
        .expect("run restic backup");
    assert!(
        out.status.success(),
        "restic backup {}: {}",
        snap.tag,
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Backs up the folder `src` into `repo` as one snapshot with the tag, time and host of
/// `snap`; returns the full snapshot ID.
pub fn backup_dir(
    restic: &Path,
    repo: &Path,
    password: &str,
    src: &Path,
    snap: &RawSnapshot<'_>,
) -> String {
    let out = restic_cmd(restic, repo, password)
        .args(["backup", "--no-cache", "--json"])
        .args(tag_args(snap.tag))
        .args(["--time", snap.time, "--host", snap.host])
        .env("TZ", "UTC")
        .arg(src)
        .output()
        .expect("run restic backup");
    assert!(
        out.status.success(),
        "restic backup {}: {}",
        src.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v["message_type"] == "summary")
        .and_then(|v| v["snapshot_id"].as_str().map(str::to_string))
        .expect("snapshot_id in the backup summary")
}

/// The nodes `restic ls --json <snapshot_id> <dir>` prints for `dir`, without the first node
/// (the folder itself).
pub fn restic_ls_nodes(
    restic: &Path,
    repo: &Path,
    password: &str,
    snapshot_id: &str,
    dir: &str,
) -> Vec<serde_json::Value> {
    let out = restic_cmd(restic, repo, password)
        .args(["ls", "--no-cache", "--json", snapshot_id, dir])
        .output()
        .expect("run restic ls");
    assert!(out.status.success(), "restic ls {dir}");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["message_type"] == "node" && v["path"] != dir)
        .collect()
}

/// A folder `src` below `work` with files, sub-folders and a nested folder:
/// `a.txt` (5 bytes), `b.bin` (1000 bytes), `docs/x.txt`, `docs/deep/y.txt` and `empty/`.
pub fn small_tree(work: &Path) -> PathBuf {
    let src = work.join("src");
    fs::create_dir_all(src.join("docs/deep")).expect("mkdir docs/deep");
    fs::create_dir_all(src.join("empty")).expect("mkdir empty");
    fs::write(src.join("a.txt"), "hello").expect("write a.txt");
    fs::write(src.join("b.bin"), vec![7u8; 1000]).expect("write b.bin");
    fs::write(src.join("docs/x.txt"), "x").expect("write x.txt");
    fs::write(src.join("docs/deep/y.txt"), "yy").expect("write y.txt");
    src
}

/// Paths `restic find --json --snapshot <snapshot_id> <pattern>` reports, to check what a
/// snapshot holds independently of Kestic.
pub fn restic_find_paths(
    restic: &Path,
    repo: &Path,
    password: &str,
    snapshot_id: &str,
    pattern: &str,
) -> Vec<String> {
    let out = restic_cmd(restic, repo, password)
        .args([
            "find",
            "--no-cache",
            "--json",
            "--snapshot",
            snapshot_id,
            pattern,
        ])
        .output()
        .expect("run restic find");
    assert!(out.status.success(), "restic find {pattern}");
    let groups: Vec<serde_json::Value> =
        serde_json::from_slice(&out.stdout).expect("restic find --json output");
    groups
        .iter()
        .flat_map(|g| g["matches"].as_array().cloned().unwrap_or_default())
        .filter_map(|m| m["path"].as_str().map(str::to_string))
        .collect()
}

/// Writes `name` (with `content`) into the folder `dir`, creating it.
pub fn write_file(dir: &Path, name: &str, content: &str) {
    fs::create_dir_all(dir).expect("mkdir");
    fs::write(dir.join(name), content).expect("write file");
}

/// Backs up `content` as the file `path` (absolute, without the leading `/`) with
/// `restic backup --stdin --stdin-filename`, so the snapshot holds a path that does not exist
/// here (e.g. `home/alt/Dokumente/a.txt`); returns the full snapshot ID.
pub fn backup_stdin(
    restic: &Path,
    repo: &Path,
    password: &str,
    path: &str,
    content: &str,
    snap: &RawSnapshot<'_>,
) -> String {
    let mut child = restic_cmd(restic, repo, password)
        .args(["backup", "--no-cache", "--json"])
        .args(tag_args(snap.tag))
        .args(["--time", snap.time, "--host", snap.host])
        .env("TZ", "UTC")
        .args(["--stdin", "--stdin-filename", path])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run restic backup --stdin");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(content.as_bytes())
        .expect("write stdin");
    let out = child.wait_with_output().expect("restic backup --stdin");
    assert!(out.status.success(), "restic backup --stdin failed");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v["message_type"] == "summary")
        .and_then(|v| v["snapshot_id"].as_str().map(str::to_string))
        .expect("snapshot_id in the backup summary")
}

/// The `username` restic recorded in snapshot `snapshot_id` (the user running the tests).
pub fn snapshot_username(restic: &Path, repo: &Path, password: &str, snapshot_id: &str) -> String {
    let out = restic_cmd(restic, repo, password)
        .args(["snapshots", "--no-cache", "--json", snapshot_id])
        .output()
        .expect("run restic snapshots");
    assert!(out.status.success(), "restic snapshots {snapshot_id}");
    let list: serde_json::Value = serde_json::from_slice(&out.stdout).expect("snapshots JSON");
    list[0]["username"]
        .as_str()
        .expect("username in the snapshot")
        .to_string()
}

/// Full snapshot ID → `summary.data_added` of every snapshot `restic snapshots --json` lists
/// (`None` for a snapshot without it).
pub fn restic_data_added(
    restic: &Path,
    repo: &Path,
    password: &str,
) -> HashMap<String, Option<u64>> {
    let out = restic_cmd(restic, repo, password)
        .args(["snapshots", "--no-cache", "--json"])
        .output()
        .expect("run restic snapshots");
    assert!(out.status.success(), "restic snapshots");
    let list: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).expect("snapshots JSON");
    list.iter()
        .map(|s| {
            (
                s["id"].as_str().expect("snapshot id").to_string(),
                s["summary"]["data_added"].as_u64(),
            )
        })
        .collect()
}

// --- SFTP test daemon rig & host-key helpers --------------------------------------------------

/// Local `sshd` server paired with an isolated on-request daemon configured with `ssh_config`.
pub struct SftpDaemonRig {
    pub daemon: TestDaemon,
    pub wrapper: ResticWrapper,
    pub server: SftpServerGuard,
    pub dir: PathBuf,
    pub clock: Option<Arc<FakeClock>>,
}

impl SftpDaemonRig {
    /// Starts an SFTP server and an on-request daemon using `variant` and a system clock.
    pub fn start(root: &Path, variant: &ResticVariant, base: &str) -> Self {
        Self::start_with_clock(root, variant, base, None)
    }

    /// Starts an SFTP server and an on-request daemon with an optional [`FakeClock`].
    pub fn start_with_clock(
        root: &Path,
        variant: &ResticVariant,
        base: &str,
        clock: Option<Arc<FakeClock>>,
    ) -> Self {
        let sub = variant.sub(base);
        let bus = variant.bus_name(base);
        let dir = root.join(&sub);
        let server = SftpServerGuard::start(&dir.join("sshd"));
        let wrapper = ResticWrapper::create(&dir.join("wrapper"), &variant.bin);
        let mut opts = TestDaemonOpts {
            ssh_config: Some(server.ssh_config.clone()),
            ..TestDaemonOpts::on_request(&sub, &bus, &wrapper.path)
        };
        if let Some(clock) = &clock {
            opts.clock = clock.clone();
        }
        let daemon = spawn_test_daemon(root, opts);
        Self {
            daemon,
            wrapper,
            server,
            dir,
            clock,
        }
    }
}

/// Builds an SFTP [`Destination`] pointing at `127.0.0.1:<server.port>` with `path`.
pub fn sftp_destination(name: &str, server: &SftpServerGuard, path: &Path) -> Destination {
    sftp_destination_at(name, "127.0.0.1", server, path)
}

/// Builds an SFTP [`Destination`] pointing at `<host>:<server.port>` with `path`.
pub fn sftp_destination_at(
    name: &str,
    host: &str,
    server: &SftpServerGuard,
    path: &Path,
) -> Destination {
    Destination::new(
        name,
        DestinationKind::Sftp {
            host: host.to_string(),
            port: server.port,
            user: server.user.clone(),
            path: path.to_string_lossy().into_owned(),
        },
    )
    .expect("SFTP destination")
}

/// Tests `dest` with `mode`, asserts `UnknownHostKey`, confirms the offered key via
/// `TrustHostKey`, and returns the offered [`HostKeyDto`].
pub fn trust_sftp_host_key(client: &KesticClient, dest: &Destination, mode: &str) -> HostKeyDto {
    let tested = client
        .test_destination_connection(dest, mode, "", &BackendSecrets::default())
        .expect("TestDestinationConnection");
    assert_eq!(
        tested.error_kind,
        Some(ConnectionTestCode::UnknownHostKey),
        "expected unknown host key, got {tested:?}"
    );
    let key = *tested.host_key.expect("offered host key");
    client
        .trust_host_key(&key.host_key_id)
        .expect("TrustHostKey");
    key
}

/// Trusts `dest`'s host key if the connection test reports an unknown key; otherwise returns the
/// test result as-is.
pub fn trust_sftp_host_key_if_unknown(
    client: &KesticClient,
    dest: &Destination,
    mode: &str,
) -> ConnectionTestResultDto {
    let tested = client
        .test_destination_connection(dest, mode, "", &BackendSecrets::default())
        .expect("TestDestinationConnection");
    if tested.error_kind == Some(ConnectionTestCode::UnknownHostKey) {
        let key = tested.host_key.as_ref().expect("offered host key");
        client
            .trust_host_key(&key.host_key_id)
            .expect("TrustHostKey");
    }
    tested
}

// --- Release mock helpers ---------------------------------------------------------------------

/// Makes the daemon of this process trust `key` and download from `base_url`.
pub fn trust(base_url: &str, key: &TestSigningKey) {
    let key_path = key.public_key_file().to_string_lossy().into_owned();
    let fpr = key.fingerprint().to_string();
    let anchor = TrustAnchor::from_lookup(|name| match name {
        "KESTIC_TEST_RELEASE_URL" => Some(base_url.to_string()),
        "KESTIC_TEST_SIGNING_KEY" => Some(key_path.clone()),
        "KESTIC_TEST_SIGNING_FPR" => Some(fpr.clone()),
        _ => None,
    })
    .expect("test anchor");
    set_test_anchor(Some(anchor));
}

/// A release mock for `files`, trusted by the daemon of this process.
pub fn serve(
    files: &ReleaseFiles,
    key: &TestSigningKey,
    routes: Vec<(String, Route)>,
) -> ReleaseMock {
    let mock = ReleaseMock::start_with(files, routes);
    trust(&mock.base_url(), key);
    mock
}

// --- German catalog translator for GUI smoke scenes -------------------------------------------

struct PoTranslator {
    messages: HashMap<String, String>,
}

impl DaemonTranslator for PoTranslator {
    fn translate(&self, msgid: &str) -> String {
        self.messages
            .get(msgid)
            .filter(|t| !t.is_empty())
            .cloned()
            .unwrap_or_else(|| msgid.to_string())
    }
}

/// Makes the daemon of this test process speak `lang`: standard German from `po/de/kestic.po`,
/// or English (the msgids) for any other language.
pub fn set_daemon_language(lang: &str) {
    if lang == "de" {
        set_daemon_translator(Arc::new(PoTranslator {
            messages: translations(&catalog(&workspace_root())),
        }));
    } else {
        set_daemon_translator(Arc::new(PassthroughTranslator));
    }
}
