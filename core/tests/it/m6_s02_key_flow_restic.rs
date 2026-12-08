// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S02a against real restic 0.18.0 and the latest version: the recovery key outlives a
//! changed Alltags password (AC-M6-02-7), `key list` marks the current key in both versions
//! (AC-M6-02-13), and a full add → prove → secure → remove leaves a proven key (AC-M6-02-14).

use crate::common;
use common::VersionDependent;

use common::ResticRig;
use kestic_core::keys::files::{FlowKind, KeyRuntimeDir};
use kestic_core::keys::flow::{
    ExpectedRole, KeyFlow, KeyFlowDeps, KeyFlowError, KeyFlowLimits, RemovalGrant, Staying,
    StayingAccess,
};
use kestic_core::keys::list::{KeyList, created_plausible};
use kestic_core::keys::secret_text::SecretText;
use kestic_core::model::Destination;
use kestic_test_support::password::strong_password;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Repo {
    _dir: tempfile::TempDir,
    rig: ResticRig,
    destination: Destination,
    password: String,
    repo: PathBuf,
    runtime: PathBuf,
    dir: PathBuf,
}

fn repo(restic: &Path) -> Repo {
    let dir = kestic_test_support::tools::short_tempdir("kestic-keyflow-real");
    let rig = ResticRig::new(
        dir.path(),
        restic,
        time::macros::datetime!(2026-11-27 12:00 UTC),
    );
    let repo = dir.path().join("repo");
    let (destination, password) = rig.local_repo("real", &repo);
    let runtime = dir.path().join("run");
    fs::create_dir(&runtime).expect("runtime");
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).expect("chmod");
    Repo {
        dir: dir.path().to_path_buf(),
        _dir: dir,
        rig,
        destination,
        password,
        repo,
        runtime,
    }
}

impl Repo {
    fn flow(&self) -> KeyFlow<'_> {
        let deps = KeyFlowDeps {
            resolved: &self.rig.resolved,
            kestic_binary: &self.rig.helper,
            secret_store: &self.rig.store,
            clock: &self.rig.clock,
            cache_dir: Some(&self.rig.cache_dir),
            runtime_dir: KeyRuntimeDir::open(Some(self.runtime.as_os_str())).expect("runtime"),
            limits: KeyFlowLimits::default(),
            ssh_config: None,
        };
        KeyFlow::new(deps, &self.destination).expect("flow")
    }

    /// Runs restic directly with `password` in a file.
    fn restic(&self, password: &[u8], args: &[&str]) -> Output {
        let file = self.dir.join("direct.pw");
        fs::write(&file, password).expect("password file");
        let out = Command::new(&self.rig.resolved.binary)
            .arg("-r")
            .arg(&self.repo)
            .arg("--password-file")
            .arg(&file)
            .args(args)
            .env("RESTIC_CACHE_DIR", &self.rig.cache_dir)
            .output()
            .expect("run restic");
        fs::remove_file(&file).expect("remove password file");
        out
    }

    fn list(&self, password: &[u8], hint: Option<&str>) -> KeyList {
        let mut args = vec!["key", "list", "--json"];
        if let Some(h) = hint {
            args.extend(["--key-hint", h]);
        }
        let out = self.restic(password, &args);
        assert!(
            out.status.success(),
            "key list: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        KeyList::parse(&String::from_utf8_lossy(&out.stdout)).expect("key list")
    }

    fn opens(&self, password: &[u8]) -> Option<i32> {
        self.restic(password, &["snapshots", "--json"])
            .status
            .code()
    }
}

fn kit(text: &str) -> SecretText {
    SecretText::from_string(text.to_owned())
}

/// AC-M6-02-7 (a): after a kit was added through the engine, changing the Alltags password with
/// `key passwd` leaves the passphrase working: the old Alltags password gives exit 12, the kit
/// key keeps its ID and data, and `--key-hint <kit>` with the passphrase marks it current.
#[test]
fn ac_m6_02_7_passphrase_survives_key_passwd() {
    for (label, restic) in common::restic_binaries_all(VersionDependent::KeyList) {
        let r = repo(&restic);
        let first_text = strong_password();
        let passphrase = kit(&first_text);
        let flow = r.flow();
        let kit = flow
            .create_recovery_key(&passphrase, true)
            .unwrap_or_else(|e| panic!("{label}: kit: {}", common::flow_error_kind(&e)))
            .entry;
        flow.finish().expect("finish");
        let p = first_text.as_bytes();

        let new_daily = r.dir.join("new-daily.pw");
        fs::write(&new_daily, strong_password()).expect("write");
        let passwd = r.restic(
            r.password.as_bytes(),
            &[
                "key",
                "passwd",
                "--new-password-file",
                &new_daily.to_string_lossy(),
            ],
        );
        assert!(passwd.status.success(), "{label}: key passwd");

        assert_eq!(r.opens(p), Some(0), "{label}: (a) passphrase still opens");
        assert_eq!(
            r.opens(r.password.as_bytes()),
            Some(12),
            "{label}: old Alltags password"
        );
        let after = r.list(p, Some(&kit.id));
        let listed = after.get(&kit.id).expect("kit key still listed");
        assert_eq!(listed.user_name, kit.user_name, "{label}: same user");
        assert_eq!(listed.host_name, kit.host_name, "{label}: same host");
        assert_eq!(listed.created, kit.created, "{label}: same creation");
        assert_eq!(
            after.current().id,
            kit.id,
            "{label}: hint marks the kit current"
        );
    }
}

/// AC-M6-02-13: `key list --json` marks the key that opened the repository as `current` in
/// both versions, and the recorded `created` of a new key is plausible against a fresh list.
#[test]
fn ac_m6_02_13_current_marker_in_both_versions() {
    for (label, restic) in
        common::restic_binaries_all(VersionDependent::AcceptanceCriterion("AC-M6-02-13"))
    {
        let r = repo(&restic);
        let marker_text = strong_password();
        let passphrase = kit(&marker_text);
        let kit = r
            .flow()
            .create_recovery_key(&passphrase, true)
            .unwrap_or_else(|e| panic!("{label}: kit: {}", common::flow_error_kind(&e)))
            .entry;
        let by_daily = r.list(r.password.as_bytes(), None);
        let by_kit = r.list(marker_text.as_bytes(), None);
        assert_ne!(
            by_daily.current().id,
            kit.id,
            "{label}: daily password marks its key"
        );
        assert_eq!(
            by_kit.current().id,
            kit.id,
            "{label}: passphrase marks the kit"
        );
        let fresh = by_daily.get(&kit.id).expect("listed");
        assert!(
            created_plausible(&kit.created, &fresh.created),
            "{label}: created plausible"
        );
    }
}

/// AC-M6-02-14 (a): renewing a kit on the engine with real restic removes the old recovery key
/// only after the new one is proven: the old ID is gone, the Alltags key still opens, the old
/// passphrase gives exit 12 and the new one opens.
#[test]
fn ac_m6_02_14_real_restic_remove_leaves_proven_key() {
    for (label, restic) in common::restic_binaries_all(VersionDependent::KeyList) {
        let r = repo(&restic);
        let old_text = strong_password();
        let old = kit(&old_text);
        let old_kit = r
            .flow()
            .create_recovery_key(&old, true)
            .unwrap_or_else(|e| panic!("{label}: first kit: {}", common::flow_error_kind(&e)))
            .entry;
        let daily_id = r.list(r.password.as_bytes(), None).current().id.clone();

        let flow = r.flow();
        let new_text = strong_password();
        let new = kit(&new_text);
        let added = flow
            .add_key(&new, FlowKind::CreateRecoveryKit, 1)
            .expect("added");
        let proven = flow.prove(&added, &new).expect("proven");
        let secured = flow.confirm_recovery_kit(&added, true).expect("confirmed");
        let grant = RemovalGrant::new(&added, &proven, &secured).expect("grant");
        flow.remove_key(
            &grant,
            &old_kit.id,
            &ExpectedRole::RecoveryKey {
                user_name: &old_kit.user_name,
                host_name: &old_kit.host_name,
                created: &old_kit.created,
            },
            &[
                Staying {
                    id: added.entry().id.clone(),
                    access: StayingAccess::Secret(&new),
                },
                Staying {
                    id: daily_id.clone(),
                    access: StayingAccess::Stored,
                },
            ],
            &[],
        )
        .unwrap_or_else(|e| panic!("{label}: removal: {}", common::flow_error_kind(&e)));

        let after = r.list(r.password.as_bytes(), None);
        assert!(
            after.get(&old_kit.id).is_none(),
            "{label}: (a) old kit gone"
        );
        assert_eq!(
            after.current().id,
            daily_id,
            "{label}: (a) Alltags key opens"
        );
        assert_eq!(
            r.opens(old_text.as_bytes()),
            Some(12),
            "{label}: old passphrase exit 12"
        );
        assert_eq!(
            r.opens(new_text.as_bytes()),
            Some(0),
            "{label}: new passphrase opens"
        );
    }
}

/// AC-M6-02-14 (b): a staying key is proven by its identity, not by its password: with two keys
/// sharing the Alltags password, (a) a staying key named with a password that opens other keys
/// but not it refuses the removal and leaves the old kit, and (b) the twin key named with that
/// password is proven, so the old kit goes and the twin stays.
#[test]
fn ac_m6_02_14_staying_proof_is_bound_to_key_identity() {
    for (label, restic) in common::restic_binaries_all(VersionDependent::KeyList) {
        let r = repo(&restic);
        let old_text = strong_password();
        let old = kit(&old_text);
        let old_kit = r
            .flow()
            .create_recovery_key(&old, true)
            .unwrap_or_else(|e| panic!("{label}: first kit: {}", common::flow_error_kind(&e)))
            .entry;
        let before = r.list(r.password.as_bytes(), None);
        let twin_file = r.dir.join("twin.pw");
        fs::write(&twin_file, &r.password).expect("twin password");
        let out = r.restic(
            r.password.as_bytes(),
            &[
                "key",
                "add",
                "--new-password-file",
                &twin_file.to_string_lossy(),
            ],
        );
        fs::remove_file(&twin_file).expect("remove twin password");
        assert!(out.status.success(), "{label}: twin key added");
        let twin = r
            .list(r.password.as_bytes(), None)
            .new_since(&before)
            .first()
            .map(|e| e.id.clone())
            .expect("twin key");

        let flow = r.flow();
        let new_text = strong_password();
        let new = kit(&new_text);
        let added = flow
            .add_key(&new, FlowKind::CreateRecoveryKit, 1)
            .expect("added");
        let proven = flow.prove(&added, &new).expect("proven");
        let secured = flow.confirm_recovery_kit(&added, true).expect("confirmed");
        let grant = RemovalGrant::new(&added, &proven, &secured).expect("grant");
        let role = ExpectedRole::RecoveryKey {
            user_name: &old_kit.user_name,
            host_name: &old_kit.host_name,
            created: &old_kit.created,
        };
        let daily = SecretText::from_string(r.password.clone());
        let refused = flow.remove_key(
            &grant,
            &old_kit.id,
            &role,
            &[Staying {
                id: added.entry().id.clone(),
                access: StayingAccess::Secret(&daily),
            }],
            &[],
        );
        assert_eq!(
            refused.err(),
            Some(KeyFlowError::ProofFailed),
            "{label}: (a) proof of another key refused"
        );
        assert!(
            r.list(r.password.as_bytes(), None)
                .get(&old_kit.id)
                .is_some(),
            "{label}: (a) old kit stays"
        );

        flow.remove_key(
            &grant,
            &old_kit.id,
            &role,
            &[Staying {
                id: twin.clone(),
                access: StayingAccess::Secret(&daily),
            }],
            &[],
        )
        .unwrap_or_else(|e| {
            panic!(
                "{label}: (b) removal with the twin: {}",
                common::flow_error_kind(&e)
            )
        });
        let after = r.list(r.password.as_bytes(), Some(&twin));
        assert!(
            after.get(&old_kit.id).is_none(),
            "{label}: (b) old kit gone"
        );
        assert_eq!(
            after.current().id,
            twin,
            "{label}: (b) twin stays and opens"
        );
    }
}

/// AC-M6-02-10: with real restic, a password another key already has is refused before
/// `key add` (keys sharing a password would make `current` ambiguous across versions).
#[test]
fn ac_m6_02_10_shared_password_is_refused() {
    for (label, restic) in common::restic_binaries_latest() {
        let r = repo(&restic);
        let result = r.flow().add_key(
            &SecretText::from_string(r.password.clone()),
            FlowKind::CreateRecoveryKit,
            1,
        );
        assert_eq!(result.err(), Some(KeyFlowError::PasswordInUse), "{label}");
        assert_eq!(
            r.list(r.password.as_bytes(), None).entries().len(),
            1,
            "{label}: no key added"
        );
    }
}
