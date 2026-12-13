// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Tests for the XDG Desktop Portal `FileChooser` client and exclude-folder deduplication.

use super::*;
use kestic_test_support::bus::PrivateDbusGuard;
use kestic_test_support::wait::wait_until_within;
use std::collections::HashMap;
use std::env::temp_dir;
use std::fs::{create_dir_all, remove_dir_all};
use std::path::PathBuf;
use std::process;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use zbus::object_server::SignalEmitter;
use zbus::{OwnedObjectPath, OwnedVariant, Variant, interface};

#[derive(Default)]
struct RecordedOpenFile {
    calls: usize,
    close_calls: usize,
    title: String,
    directory: Option<bool>,
    multiple: Option<bool>,
    current_folder: Option<Vec<u8>>,
}

#[derive(Clone)]
struct FakePortalConfig {
    response_code: u32,
    uris: Vec<String>,
    emit_response: bool,
}

struct FakePortalFileChooser {
    config: FakePortalConfig,
    req_path: OwnedObjectPath,
    recorded: Arc<Mutex<RecordedOpenFile>>,
}

#[interface(name = "org.freedesktop.portal.FileChooser")]
impl FakePortalFileChooser {
    async fn open_file(
        &self,
        #[zbus(connection)] conn: &Connection,
        _parent_window: &str,
        title: &str,
        options: HashMap<String, OwnedVariant>,
    ) -> OwnedObjectPath {
        {
            let mut rec = self.recorded.lock().expect("lock recorded");
            rec.calls += 1;
            rec.title = title.to_string();
            rec.directory = options
                .get("directory")
                .and_then(|v| bool::try_from(v).ok());
            rec.multiple = options.get("multiple").and_then(|v| bool::try_from(v).ok());
            rec.current_folder = options
                .get("current_folder")
                .and_then(|v| Vec::<u8>::try_from(v.clone()).ok());
        }

        let conn = conn.clone();
        let req_path = self.req_path.clone();
        let response_code = self.config.response_code;
        let uris = self.config.uris.clone();
        if self.config.emit_response {
            thread::spawn(move || {
                zbus::block_on(async move {
                    let emitter = SignalEmitter::new(&conn, req_path.as_str()).expect("emitter");
                    let mut results: HashMap<String, Variant<'_>> = HashMap::new();
                    if response_code == 0 {
                        results.insert("uris".to_string(), Variant::from(uris));
                    }
                    FakePortalRequest::response(&emitter, response_code, results)
                        .await
                        .expect("emit Response");
                });
            });
        }

        self.req_path.clone()
    }
}

struct FakePortalRequest {
    recorded: Arc<Mutex<RecordedOpenFile>>,
}

#[interface(name = "org.freedesktop.portal.Request")]
impl FakePortalRequest {
    #[zbus(signal)]
    async fn response(
        emitter: &SignalEmitter<'_>,
        response: u32,
        results: HashMap<String, Variant<'_>>,
    ) -> zbus::Result<()>;

    fn close(&self) {
        self.recorded.lock().expect("lock recorded").close_calls += 1;
    }
}

struct FakePortalDesktopHandle {
    _conn: Connection,
    recorded: Arc<Mutex<RecordedOpenFile>>,
}

impl FakePortalDesktopHandle {
    fn start(address: &str, config: FakePortalConfig) -> Self {
        let recorded = Arc::new(Mutex::new(RecordedOpenFile::default()));
        let req_path =
            OwnedObjectPath::try_from("/org/freedesktop/portal/desktop/request/kestic/1")
                .expect("req path");
        let chooser = FakePortalFileChooser {
            config,
            req_path: req_path.clone(),
            recorded: Arc::clone(&recorded),
        };
        let request = FakePortalRequest {
            recorded: Arc::clone(&recorded),
        };
        let conn = zbus::block_on(async move {
            zbus::connection::Builder::address(address)
                .name("org.freedesktop.portal.Desktop")
                .serve_at("/org/freedesktop/portal/desktop", chooser)
                .serve_at(req_path, request)
                .build()
                .await
                .expect("build fake portal desktop")
        });
        Self {
            _conn: conn,
            recorded,
        }
    }
}

/// Issue #549 (a): portal `FileChooser.OpenFile` is called with `directory=true`,
/// `multiple=true`, and `current_folder` set to the backup's source folder, and returns all
/// selected local folders.
#[test]
fn issue_549_portal_multi_folder_selection_and_current_folder() {
    let bus = PrivateDbusGuard::start();
    let _portal = FakePortalDesktopHandle::start(
        &bus.address,
        FakePortalConfig {
            response_code: 0,
            uris: vec![
                "file:///tmp/projects".to_string(),
                "file:///tmp/cache%20dir".to_string(),
            ],
            emit_response: true,
        },
    );

    let outcome = zbus::block_on(async {
        let conn = zbus::connection::Builder::address(bus.address.as_str())
            .build()
            .await
            .expect("client conn");
        choose_folders_on_connection(
            &conn,
            "Choose Folders to Exclude",
            Some("/home/alice/src"),
            None,
            None,
        )
        .await
    });

    assert_eq!(
        outcome,
        PortalOutcome::Selected(vec![
            "/tmp/projects".to_string(),
            "/tmp/cache dir".to_string(),
        ]),
        "(a) returns all selected local folder paths"
    );

    let rec = _portal.recorded.lock().expect("lock");
    assert_eq!(rec.calls, 1, "(a) OpenFile called once");
    assert_eq!(
        rec.title, "Choose Folders to Exclude",
        "(a) title forwarded"
    );
    assert_eq!(rec.directory, Some(true), "(a) directory=true");
    assert_eq!(rec.multiple, Some(true), "(a) multiple=true");
    assert_eq!(
        rec.current_folder.as_deref(),
        Some(b"/home/alice/src\0".as_slice()),
        "(a) current_folder is nul-terminated source folder"
    );
}

/// Issue #549 (b): merging selected folders normalizes paths and deduplicates both within the
/// selection and against existing excluded folders.
#[test]
fn issue_549_merge_exclude_folders_deduplicates_and_normalizes() {
    let home = PathBuf::from("/home/alice");
    let existing = vec!["$HOME/projects".to_string(), "/tmp/vms".to_string()];
    let candidates = vec![
        "/home/alice/projects".to_string(),
        "/tmp/vms/".to_string(),
        "/tmp/cache".to_string(),
        "/tmp/cache".to_string(),
    ];

    let merged = merge_exclude_folders(&existing, &candidates, Some(&home));
    assert_eq!(
        merged,
        vec![
            "$HOME/projects".to_string(),
            "/tmp/vms".to_string(),
            "/tmp/cache".to_string(),
        ],
        "(b) deduplicated and normalized"
    );
}

/// Issue #549 (c): user cancel (`response == 1`) returns `PortalOutcome::Cancelled` and never
/// triggers the `FolderDialog` fallback.
#[test]
fn issue_549_portal_cancel_does_not_trigger_fallback() {
    let bus = PrivateDbusGuard::start();
    let _portal = FakePortalDesktopHandle::start(
        &bus.address,
        FakePortalConfig {
            response_code: 1,
            uris: vec![],
            emit_response: true,
        },
    );

    let outcome = zbus::block_on(async {
        let conn = zbus::connection::Builder::address(bus.address.as_str())
            .build()
            .await
            .expect("client conn");
        choose_folders_on_connection(&conn, "Exclude Folders", None, None, None).await
    });

    assert_eq!(
        outcome,
        PortalOutcome::Cancelled,
        "(c) response == 1 yields Cancelled, not Fallback"
    );
}

/// Issue #549 (d): when no portal owns `org.freedesktop.portal.Desktop`, or when the portal
/// returns an error response (`response == 2`), `choose_folders_on_connection` returns
/// `PortalOutcome::Fallback`.
#[test]
fn issue_549_portal_unavailable_and_error_trigger_fallback() {
    let empty_bus = PrivateDbusGuard::start();
    let unavailable = zbus::block_on(async {
        let conn = zbus::connection::Builder::address(empty_bus.address.as_str())
            .build()
            .await
            .expect("client conn");
        choose_folders_on_connection(&conn, "Exclude Folders", None, None, None).await
    });
    assert_eq!(
        unavailable,
        PortalOutcome::Fallback,
        "(d) missing portal owner triggers Fallback"
    );

    let error_bus = PrivateDbusGuard::start();
    let _portal = FakePortalDesktopHandle::start(
        &error_bus.address,
        FakePortalConfig {
            response_code: 2,
            uris: vec![],
            emit_response: true,
        },
    );
    let failed = zbus::block_on(async {
        let conn = zbus::connection::Builder::address(error_bus.address.as_str())
            .build()
            .await
            .expect("client conn");
        choose_folders_on_connection(&conn, "Exclude Folders", None, None, None).await
    });
    assert_eq!(
        failed,
        PortalOutcome::Fallback,
        "(d) response == 2 triggers Fallback"
    );
}

/// Issue #549 (d): if the portal disconnects after returning a request path without emitting
/// `Response`, `choose_folders_on_connection` returns `PortalOutcome::Fallback` instead of
/// hanging.
#[test]
fn issue_549_portal_disconnect_after_open_file_falls_back() {
    let bus = PrivateDbusGuard::start();
    let portal = FakePortalDesktopHandle::start(
        &bus.address,
        FakePortalConfig {
            response_code: 0,
            uris: vec![],
            emit_response: false,
        },
    );
    let recorded = Arc::clone(&portal.recorded);

    let (tx, rx) = channel();
    let addr = bus.address.clone();
    thread::spawn(move || {
        let outcome = zbus::block_on(async {
            let conn = zbus::connection::Builder::address(addr.as_str())
                .build()
                .await
                .expect("client conn");
            choose_folders_on_connection(&conn, "Exclude Folders", None, None, None).await
        });
        let _ = tx.send(outcome);
    });

    wait_until_within(
        Duration::from_secs(5),
        "OpenFile received by portal fake",
        || recorded.lock().expect("lock").calls == 1,
    );
    drop(portal);

    let outcome = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("portal disconnect must unblock choose_folders_on_connection");
    assert_eq!(
        outcome,
        PortalOutcome::Fallback,
        "(d) portal disconnect triggers Fallback"
    );
}

/// Issue #549: cancelling an in-flight portal request closes `org.freedesktop.portal.Request`
/// and unblocks `choose_folders_on_connection` immediately.
#[test]
fn issue_549_portal_cancel_via_forget_closes_request_and_unblocks() {
    let bus = PrivateDbusGuard::start();
    let portal = FakePortalDesktopHandle::start(
        &bus.address,
        FakePortalConfig {
            response_code: 0,
            uris: vec![],
            emit_response: false,
        },
    );
    let recorded = Arc::clone(&portal.recorded);
    let cancel = PortalCancel::new();
    let cancel_worker = Arc::clone(&cancel);

    let (tx, rx) = channel();
    let addr = bus.address.clone();
    thread::spawn(move || {
        let outcome = zbus::block_on(async {
            let conn = zbus::connection::Builder::address(addr.as_str())
                .build()
                .await
                .expect("client conn");
            choose_folders_on_connection(&conn, "Exclude Folders", None, None, Some(&cancel_worker))
                .await
        });
        let _ = tx.send(outcome);
    });

    wait_until_within(
        Duration::from_secs(5),
        "OpenFile received by portal fake",
        || recorded.lock().expect("lock").calls == 1,
    );
    cancel.cancel();

    let outcome = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("cancel must unblock choose_folders_on_connection");
    assert_eq!(outcome, PortalOutcome::Cancelled);
    assert_eq!(
        recorded.lock().expect("lock").close_calls,
        1,
        "Request.Close must be called on portal request"
    );
}

/// Issue #549: `resolve_portal_current_folder` rejects empty/NUL inputs and resolves relative or
/// non-existent paths to the nearest existing ancestor directory or `$HOME`.
#[test]
fn issue_549_resolve_portal_current_folder_handles_invalid_and_missing_paths() {
    let base = temp_dir().join(format!("kestic_fc_test_{}", process::id()));
    let _ = remove_dir_all(&base);
    let home = base.join("home");
    let existing = base.join("existing");
    create_dir_all(&home).expect("create home");
    create_dir_all(&existing).expect("create existing");

    assert_eq!(resolve_portal_current_folder("", Some(&home)), None);
    assert_eq!(
        resolve_portal_current_folder("/tmp/a\0b", Some(&home)),
        None
    );
    assert_eq!(
        resolve_portal_current_folder("relative/dir", Some(&home)),
        Some(home.to_string_lossy().into_owned())
    );
    let missing_sub = existing.join("missing_sub/nested");
    assert_eq!(
        resolve_portal_current_folder(&missing_sub.to_string_lossy(), Some(&home)),
        Some(existing.to_string_lossy().into_owned())
    );
    let _ = remove_dir_all(&base);
}

/// Issue #549: `parse_portal_response` and `merge_exclude_folders` reject non-`file://`,
/// relative, `..`, `!`, and `#` inputs, and normalize `$HOME/a/../b` before deduplicating.
#[test]
fn issue_549_rejects_malformed_uris_and_normalizes_home_dotdot() {
    let mut results = HashMap::new();
    results.insert(
        "uris".to_string(),
        OwnedVariant::try_from(Variant::from(vec![
            "file:///tmp/a".to_string(),
            "!secret".to_string(),
            "#note".to_string(),
            "..".to_string(),
            "relative/dir".to_string(),
            "smb://nas/share".to_string(),
        ]))
        .expect("uris variant"),
    );
    assert_eq!(
        parse_portal_response(0, &results, None),
        PortalOutcome::Selected(vec!["/tmp/a".to_string()]),
        "only valid file:// absolute paths are accepted"
    );

    let home = PathBuf::from("/home/alice");
    let merged = merge_exclude_folders(
        &["$HOME/a/../b".to_string()],
        &[
            "/home/alice/b".to_string(),
            "!bad".to_string(),
            "#comment".to_string(),
            "..".to_string(),
            "relative/dir".to_string(),
        ],
        Some(&home),
    );
    assert_eq!(
        merged,
        vec!["$HOME/a/../b".to_string()],
        "normalizes $HOME/a/../b to $HOME/b for deduplication and drops invalid candidates"
    );

    assert_eq!(
        kestic_core::excludes::normalize_folder_rule("$HOME/..", Some(&home)),
        "/home",
        "$HOME/.. must resolve to /home, not clamp to $HOME"
    );
    assert_eq!(
        kestic_core::excludes::normalize_folder_rule("$HOME/../../etc", Some(&home)),
        "/etc",
        "$HOME/../../etc must resolve to /etc"
    );
    assert_eq!(
        merge_exclude_folders(
            &["$HOME/../../etc".to_string()],
            &["/etc".to_string()],
            Some(&home),
        ),
        vec!["$HOME/../../etc".to_string()],
        "$HOME/../../etc deduplicates against /etc"
    );
}

/// Issue #549: if `org.freedesktop.portal.Desktop` transfers ownership to another connection
/// after `OpenFile` without emitting `Response`, `choose_folders_on_connection` returns
/// `PortalOutcome::Fallback`.
#[test]
fn issue_549_portal_owner_transfer_after_open_file_falls_back() {
    let bus = PrivateDbusGuard::start();
    let portal = FakePortalDesktopHandle::start(
        &bus.address,
        FakePortalConfig {
            response_code: 0,
            uris: vec![],
            emit_response: false,
        },
    );
    let recorded = Arc::clone(&portal.recorded);

    let (tx, rx) = channel();
    let addr = bus.address.clone();
    thread::spawn(move || {
        let outcome = zbus::block_on(async {
            let conn = zbus::connection::Builder::address(addr.as_str())
                .build()
                .await
                .expect("client conn");
            choose_folders_on_connection(&conn, "Exclude Folders", None, None, None).await
        });
        let _ = tx.send(outcome);
    });

    wait_until_within(
        Duration::from_secs(5),
        "OpenFile received by portal fake",
        || recorded.lock().expect("lock").calls == 1,
    );

    // Transfer ownership to a new connection before dropping the first one.
    let addr2 = bus.address.clone();
    let _replacement = zbus::block_on(async move {
        zbus::connection::Builder::address(addr2.as_str())
            .allow_name_replacements(true)
            .build()
            .await
            .expect("replacement conn")
    });
    drop(portal);
    zbus::block_on(async {
        _replacement
            .request_name("org.freedesktop.portal.Desktop")
            .await
            .expect("take over portal name");
    });

    let outcome = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("owner transfer must unblock choose_folders_on_connection");
    assert_eq!(
        outcome,
        PortalOutcome::Fallback,
        "portal ownership transfer triggers Fallback"
    );
}
