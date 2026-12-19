// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Secret storage abstraction and in-memory / file fallback backends.

use crate::destination::generic::{GenericInputError, validate_variable_name};
use crate::model::{DestinationId, ModelError};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicUsize, Ordering},
};

/// Typed kind of a secret stored for a destination in the password store.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SecretKind {
    /// Repository password (`"repo"`).
    Repo,
    /// REST server password (`"rest"`).
    Rest,
    /// S3 access key ID (`"s3_access_key"`).
    S3AccessKey,
    /// S3 secret access key (`"s3_secret_key"`).
    S3SecretKey,
    /// Secret environment variable of a generic destination (`"env_<VAR>"`).
    GenericEnv(String),
}

impl SecretKind {
    /// Constructs a generic environment variable secret kind after validating the variable name.
    pub fn generic_env(var_name: &str) -> Result<Self, GenericInputError> {
        validate_variable_name(var_name)?;
        Ok(Self::GenericEnv(var_name.to_string()))
    }

    /// Parses a wire/CLI secret kind name (`repo`, `rest`, `s3_access_key`, `s3_secret_key`,
    /// or `env_<VALID_VAR>`).
    pub fn parse(raw: &str) -> Result<Self, ModelError> {
        match raw {
            "repo" => Ok(Self::Repo),
            "rest" => Ok(Self::Rest),
            "s3_access_key" => Ok(Self::S3AccessKey),
            "s3_secret_key" => Ok(Self::S3SecretKey),
            other => match other.strip_prefix("env_") {
                Some(var_name) => Self::generic_env(var_name).map_err(ModelError::Generic),
                None => Err(ModelError::InvalidDestination(format!(
                    "unknown secret kind '{raw}'"
                ))),
            },
        }
    }

    /// Wire attribute / storage key name (`"repo"`, `"rest"`, `"s3_access_key"`,
    /// `"s3_secret_key"`, or `"env_<VAR>"`).
    pub fn key_name(&self) -> Cow<'static, str> {
        match self {
            Self::Repo => Cow::Borrowed("repo"),
            Self::Rest => Cow::Borrowed("rest"),
            Self::S3AccessKey => Cow::Borrowed("s3_access_key"),
            Self::S3SecretKey => Cow::Borrowed("s3_secret_key"),
            Self::GenericEnv(var) => Cow::Owned(format!("env_{var}")),
        }
    }
}

impl fmt::Display for SecretKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.key_name())
    }
}

/// Wrapper for secret UTF-8/byte values whose `Debug` output is always redacted
/// and whose buffer is overwritten with zeros on drop.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretValue(Vec<u8>);

impl SecretValue {
    /// Creates a [`SecretValue`] from a UTF-8 string.
    pub fn from_str_secret(secret: impl Into<String>) -> Self {
        Self(secret.into().into_bytes())
    }

    /// Creates a [`SecretValue`] from raw bytes.
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    /// Returns the raw secret bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Returns the secret as UTF-8 if valid.
    pub fn as_str(&self) -> Result<&str, SecretError> {
        std::str::from_utf8(&self.0).map_err(|_| SecretError::InvalidUtf8)
    }
}

impl Drop for SecretValue {
    fn drop(&mut self) {
        self.0.fill(0);
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretValue([REDACTED])")
    }
}

/// Errors produced by [`SecretStore`] backends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretError {
    /// Collection or item requires interactive unlocking (e.g. KWallet without PAM).
    LockedOrPromptRequired(String),
    /// Secret Service D-Bus daemon or file path unavailable.
    BackendUnavailable(String),
    /// Stored bytes were not valid UTF-8.
    InvalidUtf8,
    /// Underlying I/O or serialization failure.
    Io(String),
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LockedOrPromptRequired(msg) => write!(f, "secret store locked: {msg}"),
            Self::BackendUnavailable(msg) => write!(f, "secret backend unavailable: {msg}"),
            Self::InvalidUtf8 => write!(f, "secret is not valid UTF-8"),
            Self::Io(msg) => write!(f, "secret store I/O error: {msg}"),
        }
    }
}

impl std::error::Error for SecretError {}

/// Password store abstraction implemented by Secret Service (`org.freedesktop.secrets`),
/// [`InMemorySecretStore`], and [`FileSecretStore`].
pub trait SecretStore {
    fn set_secret(
        &self,
        target_id: &DestinationId,
        kind: &SecretKind,
        value: &SecretValue,
    ) -> Result<(), SecretError>;
    fn get_secret(
        &self,
        target_id: &DestinationId,
        kind: &SecretKind,
    ) -> Result<Option<SecretValue>, SecretError>;
    fn delete_secret(
        &self,
        target_id: &DestinationId,
        kind: &SecretKind,
    ) -> Result<(), SecretError>;

    /// Non-interactive probe checking whether the secret store is unlocked and usable
    /// without blocking on UI prompts.
    fn check_availability(&self) -> Result<(), SecretError> {
        let probe = DestinationId::parse("aaaaaaaa").expect("static valid probe destination ID");
        self.get_secret(&probe, &SecretKind::Repo).map(|_| ())
    }

    /// Attempts an interactive unlock (e.g. via `org.freedesktop.Secret.Prompt`) when the
    /// secret store is locked.
    fn unlock_interactive(&self) -> Result<(), SecretError> {
        self.check_availability()
    }
}

/// In-memory [`SecretStore`] for fast unit tests.
#[derive(Debug, Default)]
pub struct InMemorySecretStore {
    entries: Mutex<BTreeMap<(DestinationId, SecretKind), Vec<u8>>>,
}

impl InMemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretStore for InMemorySecretStore {
    fn set_secret(
        &self,
        target_id: &DestinationId,
        kind: &SecretKind,
        value: &SecretValue,
    ) -> Result<(), SecretError> {
        let mut guard = self
            .entries
            .lock()
            .map_err(|_| SecretError::Io("mutex poisoned".to_string()))?;
        guard.insert((target_id.clone(), kind.clone()), value.as_bytes().to_vec());
        Ok(())
    }

    fn get_secret(
        &self,
        target_id: &DestinationId,
        kind: &SecretKind,
    ) -> Result<Option<SecretValue>, SecretError> {
        let guard = self
            .entries
            .lock()
            .map_err(|_| SecretError::Io("mutex poisoned".to_string()))?;
        Ok(guard
            .get(&(target_id.clone(), kind.clone()))
            .cloned()
            .map(SecretValue::from_bytes))
    }

    fn delete_secret(
        &self,
        target_id: &DestinationId,
        kind: &SecretKind,
    ) -> Result<(), SecretError> {
        let mut guard = self
            .entries
            .lock()
            .map_err(|_| SecretError::Io("mutex poisoned".to_string()))?;
        guard.remove(&(target_id.clone(), kind.clone()));
        Ok(())
    }
}

/// File-backed fallback [`SecretStore`] for headless test environments without a D-Bus keyring.
/// Never intended for production persistence (production always uses the Secret Service).
#[derive(Debug, Clone)]
pub struct FileSecretStore {
    path: PathBuf,
}

impl FileSecretStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    fn path_lock(&self) -> Arc<Mutex<()>> {
        static LOCKS: OnceLock<Mutex<BTreeMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
        let key = self
            .path
            .parent()
            .and_then(|p| fs::canonicalize(p).ok())
            .and_then(|p| self.path.file_name().map(|n| p.join(n)))
            .unwrap_or_else(|| self.path.clone());
        let map = LOCKS.get_or_init(|| Mutex::new(BTreeMap::new()));
        let mut guard = map
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(guard.entry(key).or_insert_with(|| Arc::new(Mutex::new(()))))
    }

    fn load_map(&self) -> Result<BTreeMap<String, Vec<u8>>, SecretError> {
        if !self.path.exists() {
            return Ok(BTreeMap::new());
        }
        let raw = fs::read_to_string(&self.path)
            .map_err(|err| SecretError::Io(format!("read {}: {err}", self.path.display())))?;
        let mut map = BTreeMap::new();
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((key, hex_val)) = trimmed.split_once('=') else {
                return Err(SecretError::Io("corrupt fallback secret entry".to_string()));
            };
            let bytes = decode_hex(hex_val)?;
            map.insert(key.to_string(), bytes);
        }
        Ok(map)
    }

    fn save_map(&self, map: &BTreeMap<String, Vec<u8>>) -> Result<(), SecretError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| SecretError::Io(format!("mkdir {}: {err}", parent.display())))?;
        }
        let mut content = String::new();
        for (key, val) in map {
            content.push_str(key);
            content.push('=');
            content.push_str(&encode_hex(val));
            content.push('\n');
        }
        let file_name = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("secrets.hex");
        static NEXT_TMP: AtomicUsize = AtomicUsize::new(0);
        let seq = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!(".{file_name}.tmp.{}.{seq}", std::process::id());
        let tmp_path = match self.path.parent() {
            Some(parent) => parent.join(tmp_name),
            None => PathBuf::from(tmp_name),
        };
        let mut file = {
            let mut opts = OpenOptions::new();
            opts.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            opts.open(&tmp_path)
                .map_err(|err| SecretError::Io(format!("create {}: {err}", tmp_path.display())))?
        };
        file.write_all(content.as_bytes())
            .map_err(|err| SecretError::Io(format!("write {}: {err}", tmp_path.display())))?;
        fs::rename(&tmp_path, &self.path)
            .map_err(|err| SecretError::Io(format!("rename {}: {err}", self.path.display())))?;
        Ok(())
    }

    fn make_key(target_id: &DestinationId, kind: &SecretKind) -> String {
        format!("{target_id}:{kind}")
    }
}

impl SecretStore for FileSecretStore {
    fn set_secret(
        &self,
        target_id: &DestinationId,
        kind: &SecretKind,
        value: &SecretValue,
    ) -> Result<(), SecretError> {
        let lock = self.path_lock();
        let _guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let key = Self::make_key(target_id, kind);
        let mut map = self.load_map()?;
        map.insert(key, value.as_bytes().to_vec());
        self.save_map(&map)
    }

    fn get_secret(
        &self,
        target_id: &DestinationId,
        kind: &SecretKind,
    ) -> Result<Option<SecretValue>, SecretError> {
        let key = Self::make_key(target_id, kind);
        let map = self.load_map()?;
        Ok(map.get(&key).cloned().map(SecretValue::from_bytes))
    }

    fn delete_secret(
        &self,
        target_id: &DestinationId,
        kind: &SecretKind,
    ) -> Result<(), SecretError> {
        let lock = self.path_lock();
        let _guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let key = Self::make_key(target_id, kind);
        let mut map = self.load_map()?;
        map.remove(&key);
        self.save_map(&map)
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex(hex: &str) -> Result<Vec<u8>, SecretError> {
    if !hex.len().is_multiple_of(2) {
        return Err(SecretError::Io("odd hex length".to_string()));
    }
    let bytes = hex.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for [hi, lo] in bytes.as_chunks::<2>().0 {
        let hi = from_hex_nibble(*hi)?;
        let lo = from_hex_nibble(*lo)?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn from_hex_nibble(b: u8) -> Result<u8, SecretError> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(SecretError::Io("invalid hex character".to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kestic_test_support::password::{assert_no_secret, strong_password};
    use tempfile::TempDir;

    #[test]
    fn secret_value_debug_is_redacted() {
        let pw = strong_password();
        let dbg = format!("{:?}", SecretValue::from_str_secret(&pw));
        assert_no_secret(&dbg, &pw, "SecretValue Debug");
        assert!(dbg.contains("REDACTED"));
    }

    #[test]
    fn in_memory_and_file_secret_store_roundtrip() {
        let dest = DestinationId::generate().expect("dest id");
        let mem = InMemorySecretStore::new();
        let val = SecretValue::from_str_secret(strong_password());
        mem.set_secret(&dest, &SecretKind::Repo, &val).expect("set");
        assert_eq!(
            mem.get_secret(&dest, &SecretKind::Repo).expect("get"),
            Some(val.clone())
        );
        mem.delete_secret(&dest, &SecretKind::Repo).expect("delete");
        assert_eq!(mem.get_secret(&dest, &SecretKind::Repo).expect("get"), None);

        let tmp = TempDir::new().expect("tempdir");
        let file_store = FileSecretStore::new(tmp.path().join("secrets.hex"));
        file_store
            .set_secret(&dest, &SecretKind::Repo, &val)
            .expect("set");
        assert_eq!(
            file_store
                .get_secret(&dest, &SecretKind::Repo)
                .expect("get"),
            Some(val)
        );
        file_store
            .delete_secret(&dest, &SecretKind::Repo)
            .expect("delete");
        assert_eq!(
            file_store
                .get_secret(&dest, &SecretKind::Repo)
                .expect("get"),
            None
        );
    }

    #[test]
    fn file_secret_store_concurrent_writes_and_reads_are_atomic() {
        let tmp = TempDir::new().expect("tempdir");
        let path = tmp.path().join("secrets.hex");
        let store = FileSecretStore::new(&path);
        let keep_id = DestinationId::parse("aaaaaaaa").expect("id1");
        let churn_id = DestinationId::parse("bbbbbbbb").expect("id2");
        let keep_val = SecretValue::from_str_secret("keep-secret-value".to_string());
        let churn_val = SecretValue::from_str_secret("churn-secret-value".to_string());
        store
            .set_secret(&keep_id, &SecretKind::Repo, &keep_val)
            .expect("seed keep");

        std::thread::scope(|scope| {
            let p1 = path.clone();
            let k1 = keep_id.clone();
            let v1 = keep_val.clone();
            scope.spawn(move || {
                let s1 = FileSecretStore::new(p1);
                for _ in 0..40 {
                    s1.set_secret(&k1, &SecretKind::Repo, &v1)
                        .expect("writer 1 set");
                }
            });
            let p2 = path.clone();
            let c2 = churn_id.clone();
            let v2 = churn_val.clone();
            scope.spawn(move || {
                let s2 = FileSecretStore::new(p2);
                for _ in 0..40 {
                    s2.set_secret(&c2, &SecretKind::Repo, &v2)
                        .expect("writer 2 set");
                    s2.delete_secret(&c2, &SecretKind::Repo)
                        .expect("writer 2 delete");
                }
            });
            let p3 = path.clone();
            let k3 = keep_id.clone();
            let v3 = keep_val.clone();
            scope.spawn(move || {
                let s3 = FileSecretStore::new(p3);
                for _ in 0..80 {
                    let got = s3.get_secret(&k3, &SecretKind::Repo).expect("reader get");
                    assert_eq!(got, Some(v3.clone()));
                }
            });
        });

        assert_eq!(
            store
                .get_secret(&keep_id, &SecretKind::Repo)
                .expect("final keep"),
            Some(keep_val)
        );
        assert_eq!(
            store
                .get_secret(&churn_id, &SecretKind::Repo)
                .expect("final churn"),
            None
        );
    }
}
