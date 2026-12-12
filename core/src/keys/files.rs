// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Files of the key flows below `$XDG_RUNTIME_DIR/kestic/` (a tmpfs only the user can enter):
//!
//! - `pw/pw-<pid>-<random>`: a password restic reads with `--password-file` or
//!   `--new-password-file`. Mode 0600 from the moment it exists, never overwritten, deleted
//!   when its `PasswordFile` is dropped. A daemon that died leaves its files; the next daemon
//!   deletes those whose process is gone.
//! - `key-flows/key-flow-<destination id>.json`: a record of a running key flow, without any
//!   secret, so a flow cut short by a daemon restart can be noticed at the next start.
//!
//! Without a usable `$XDG_RUNTIME_DIR` no key flow runs; there is no fallback to `/tmp`.

use crate::keys::secret_text::SecretText;
use crate::model::DestinationId;
use crate::secrets::SecretValue;
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Why the runtime directory cannot hold a password.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyFilesError {
    #[error("$XDG_RUNTIME_DIR is not set")]
    RuntimeDirMissing,
    #[error("$XDG_RUNTIME_DIR is not usable: {0}")]
    RuntimeDirUnusable(String),
    #[error("cannot write a key flow file: {0}")]
    Io(String),
    #[error("the system random generator failed: {0}")]
    Random(String),
}

impl From<std::io::Error> for KeyFilesError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

/// `$XDG_RUNTIME_DIR/kestic/pw` and `$XDG_RUNTIME_DIR/kestic/key-flows`, checked and ready.
#[derive(Debug, Clone)]
pub struct KeyRuntimeDir {
    pw: PathBuf,
    flows: PathBuf,
}

const PW_PREFIX: &str = "pw-";
const RECORD_PREFIX: &str = "key-flow-";

fn unusable(path: &Path, why: &str) -> KeyFilesError {
    KeyFilesError::RuntimeDirUnusable(format!("{}: {why}", path.display()))
}

/// A directory below the runtime directory: created with 0700, or, if it exists, a real
/// directory (no symlink) of this user, narrowed to 0700.
fn private_dir(path: &Path, uid: u32) -> Result<(), KeyFilesError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => existing_private_dir(path, &meta, uid),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            match fs::DirBuilder::new().mode(0o700).create(path) {
                Ok(()) => {
                    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
                    Ok(())
                }
                // Another caller created it in between: check it like any existing directory.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    existing_private_dir(path, &fs::symlink_metadata(path)?, uid)
                }
                Err(e) => Err(e.into()),
            }
        }
        Err(e) => Err(e.into()),
    }
}

fn existing_private_dir(path: &Path, meta: &fs::Metadata, uid: u32) -> Result<(), KeyFilesError> {
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(unusable(path, "not a directory"));
    }
    if meta.uid() != uid {
        return Err(unusable(path, "owned by another user"));
    }
    if meta.mode() & 0o777 != 0o700 {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

impl KeyRuntimeDir {
    /// Checks `xdg_runtime_dir` (the value of `$XDG_RUNTIME_DIR`): set, absolute, a real
    /// directory of this user that no one else can enter. Then creates or checks `kestic/`,
    /// `kestic/pw/` and `kestic/key-flows/`.
    pub fn open(xdg_runtime_dir: Option<&OsStr>) -> Result<Self, KeyFilesError> {
        let raw = xdg_runtime_dir
            .filter(|v| !v.is_empty())
            .ok_or(KeyFilesError::RuntimeDirMissing)?;
        let base = Path::new(raw);
        if !base.is_absolute() {
            return Err(unusable(base, "not an absolute path"));
        }
        let uid = rustix::process::getuid().as_raw();
        let meta = fs::symlink_metadata(base).map_err(|_| unusable(base, "does not exist"))?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(unusable(base, "not a directory"));
        }
        if meta.uid() != uid {
            return Err(unusable(base, "owned by another user"));
        }
        if meta.mode() & 0o077 != 0 {
            return Err(unusable(base, "others can enter it"));
        }
        let kestic = base.join("kestic");
        let dir = Self {
            pw: kestic.join("pw"),
            flows: kestic.join("key-flows"),
        };
        for path in [&kestic, &dir.pw, &dir.flows] {
            private_dir(path, uid)?;
        }
        Ok(dir)
    }

    /// [`Self::open`] with the daemon's `$XDG_RUNTIME_DIR`.
    pub fn from_env() -> Result<Self, KeyFilesError> {
        Self::open(std::env::var_os("XDG_RUNTIME_DIR").as_deref())
    }

    /// The directory of the password files.
    pub fn password_dir(&self) -> &Path {
        &self.pw
    }

    /// Writes `secret` to a new file (mode 0600, no newline) for restic to read.
    pub(super) fn write_password(
        &self,
        secret: &SecretText,
    ) -> Result<PasswordFile, KeyFilesError> {
        self.write_password_bytes(secret.expose())
    }

    /// [`Self::write_password`] for a password from the password store, as a connection test
    /// passes it to restic.
    pub(crate) fn write_stored_password(
        &self,
        secret: &SecretValue,
    ) -> Result<PasswordFile, KeyFilesError> {
        self.write_password_bytes(secret.as_bytes())
    }

    fn write_password_bytes(&self, secret: &[u8]) -> Result<PasswordFile, KeyFilesError> {
        let nonce =
            crate::model::RunId::generate().map_err(|e| KeyFilesError::Random(e.to_string()))?;
        let path = self
            .pw
            .join(format!("{PW_PREFIX}{}-{nonce}", std::process::id()));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        // The guard exists before the first byte is written, so an error removes the file.
        let guard = PasswordFile { path };
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        file.write_all(secret)?;
        file.sync_all()?;
        Ok(guard)
    }

    /// Deletes password files of processes that no longer run (a daemon that died during a
    /// flow); files of this and of every other running process stay. Returns the number deleted.
    pub fn remove_orphaned_password_files(&self) -> usize {
        self.remove_password_files(|pid| pid != std::process::id() && !process_alive(pid))
    }

    /// Deletes the password files of this process (daemon shutdown).
    pub fn remove_own_password_files(&self) -> usize {
        self.remove_password_files(|pid| pid == std::process::id())
    }

    fn remove_password_files(&self, owner_matches: impl Fn(u32) -> bool) -> usize {
        let Ok(entries) = fs::read_dir(&self.pw) else {
            return 0;
        };
        let mut removed = 0;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(pid) = name
                .to_str()
                .and_then(|n| n.strip_prefix(PW_PREFIX))
                .and_then(|rest| rest.split_once('-'))
                .and_then(|(pid, _)| pid.parse::<u32>().ok())
            else {
                continue;
            };
            let is_file = entry
                .file_type()
                .is_ok_and(|t| t.is_file() && !t.is_symlink());
            if is_file && owner_matches(pid) && fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
        removed
    }

    fn record_path(&self, destination: &DestinationId) -> PathBuf {
        self.flows
            .join(format!("{RECORD_PREFIX}{}.json", destination.as_str()))
    }

    /// Writes `record` atomically (new temp file 0600, then rename) for its destination.
    pub(super) fn write_record(&self, record: &FlowRecord) -> Result<(), KeyFilesError> {
        let destination = DestinationId::parse(record.destination_id.clone())
            .map_err(|e| KeyFilesError::Io(e.to_string()))?;
        let nonce =
            crate::model::RunId::generate().map_err(|e| KeyFilesError::Random(e.to_string()))?;
        let tmp = self.flows.join(format!(".tmp-{nonce}"));
        let json = serde_json::to_vec(record).map_err(|e| KeyFilesError::Io(e.to_string()))?;
        let written = (|| -> std::io::Result<()> {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)?;
            file.write_all(&json)?;
            file.sync_all()?;
            fs::rename(&tmp, self.record_path(&destination))
        })();
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        written.map_err(Into::into)
    }

    /// Removes the record of `destination`, if any.
    pub fn remove_record(&self, destination: &DestinationId) -> Result<(), KeyFilesError> {
        match fs::remove_file(self.record_path(destination)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Every record left in `key-flows/`, read before the password files are cleaned up. A
    /// record that cannot be parsed (torn by a crash) is returned as `None` for its destination.
    pub fn read_records(&self) -> Vec<RecordFound> {
        let Ok(entries) = fs::read_dir(&self.flows) else {
            return Vec::new();
        };
        let mut found: Vec<RecordFound> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name();
                let id = name
                    .to_str()?
                    .strip_prefix(RECORD_PREFIX)?
                    .strip_suffix(".json")?;
                let destination = DestinationId::parse(id).ok()?;
                let record = fs::read(entry.path())
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<FlowRecord>(&bytes).ok())
                    .filter(|r| r.destination_id == destination.as_str());
                Some(RecordFound {
                    destination,
                    record,
                })
            })
            .collect();
        found.sort_by(|a, b| a.destination.as_str().cmp(b.destination.as_str()));
        found
    }
}

/// Whether a process with this ID runs.
fn process_alive(pid: u32) -> bool {
    Path::new("/proc").join(pid.to_string()).exists()
}

/// A password file; deleted when dropped, also after a restic error or an early return.
pub(crate) struct PasswordFile {
    path: PathBuf,
}

impl PasswordFile {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for PasswordFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// What kind of key flow a record belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowKind {
    CreateRecoveryKit,
    /// A new recovery key that replaces the recorded one.
    RenewRecoveryKit,
    /// A new everyday key added while connecting with a recovery passphrase.
    ConnectRecoveryPassphrase,
    /// A new everyday key added while changing the repository password.
    ChangePassword,
}

/// A running key flow, without any secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowRecord {
    pub kind: FlowKind,
    pub destination_id: String,
    /// IDs of `key list` before the first `key add`.
    pub before_ids: Vec<String>,
    /// The key adopted by the flow, once known.
    pub new_id: Option<String>,
    /// RFC 3339, from the `Clock`.
    pub started: String,
    /// The daemon that runs the flow; a record of a running process is no interrupted flow.
    pub pid: u32,
}

impl FlowRecord {
    /// Whether the process that wrote the record still runs (and is not this one).
    pub fn owner_runs(&self) -> bool {
        self.pid != std::process::id() && process_alive(self.pid)
    }
}

/// A record found in `key-flows/`; `record` is `None` if the file could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordFound {
    pub destination: DestinationId,
    pub record: Option<FlowRecord>,
}

#[cfg(test)]
mod tests;
