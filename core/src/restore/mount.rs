// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Read-only FUSE mounting via `restic mount` under `$XDG_RUNTIME_DIR/kestic/mounts/<dest-id>`.

use crate::model::{Destination, DestinationId};
use crate::mount::{parse_mountinfo, read_mountinfo_lossy};
use crate::process::child_guard::ChildGuard;
use crate::provider::ResolvedRestic;
use crate::restic::exec::spawn_mount_process;
use crate::restic::gate::ReadLease;
use crate::restic::{
    ResticCommandSpec, ResticFailureKind, ResticRunError, classify_exit_for, redact_secrets,
    send_sigkill_to_group,
};
use crate::secrets::{SecretError, SecretStore};
use rustix::process::{Pid, Signal, getuid, kill_process};
use std::env;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const MOUNT_READY_TIMEOUT: Duration = Duration::from_secs(15);
const MOUNT_POLL_INTERVAL: Duration = Duration::from_millis(50);
const UNMOUNT_GRACE: Duration = Duration::from_secs(5);
const MAX_STDERR_BYTES: usize = 64 * 1024;

/// Errors from FUSE mount/unmount and mountpoint management.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MountError {
    #[error("FUSE is not available: {0}")]
    FuseUnavailable(String),
    #[error("password store is locked: {0}")]
    SecretStoreLocked(String),
    #[error("$XDG_RUNTIME_DIR is not usable for mountpoints: {0}")]
    RuntimeDirUnusable(String),
    #[error("invalid destination or snapshot id for mount: {0}")]
    InvalidInput(String),
    #[error("restic mount failed ({kind:?}): {detail}")]
    ResticFailed {
        kind: ResticFailureKind,
        detail: String,
    },
    #[error("mount I/O error: {0}")]
    Io(String),
}

/// Abstracts OS FUSE availability checks and `restic mount` process lifecycle for CI tests.
pub trait FuseMountDriver: Send + Sync {
    /// Checks whether FUSE (`/dev/fuse` and `fusermount3`) is available on this system.
    fn check_fuse_available(&self) -> Result<(), MountError>;

    /// Starts `restic mount` for `spec` on `mount_point` and waits until it is mounted.
    fn start_mount(
        &self,
        spec: &ResticCommandSpec,
        dest: &Destination,
        secret_store: &dyn SecretStore,
        mount_point: &Path,
        shutdown_flag: &AtomicBool,
    ) -> Result<Box<dyn MountedHandle>, MountError>;
}

/// Handle to a running `restic mount` instance.
pub trait MountedHandle: Send {
    /// Returns whether the underlying mount process is still alive.
    fn is_alive(&mut self) -> bool;

    /// Cleanly unmounts the FUSE filesystem (`SIGINT`/`SIGTERM`, `fusermount -u` fallback)
    /// and removes the empty mountpoint directory.
    fn unmount(&mut self) -> Result<(), MountError>;

    /// Unmounts on daemon shutdown, allowing lazy `-uz` fallback on `EBUSY` in a single pass.
    fn unmount_for_shutdown(&mut self) -> Result<(), MountError> {
        self.unmount()
    }
}

/// Production FUSE mount driver using `/dev/fuse`, `fusermount3`, and `restic mount`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemFuseMountDriver;

fn pid_from_u32(pid: u32) -> Option<Pid> {
    i32::try_from(pid).ok().and_then(Pid::from_raw)
}

fn spawn_stderr_drain(
    stderr: Option<std::process::ChildStderr>,
) -> (Arc<Mutex<Vec<u8>>>, Option<thread::JoinHandle<()>>) {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let handle = stderr.map(|mut stream| {
        let sink = Arc::clone(&buf);
        thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            while let Ok(n) = stream.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                if let Ok(mut guard) = sink.lock()
                    && guard.len() < MAX_STDERR_BYTES
                {
                    let take = (MAX_STDERR_BYTES - guard.len()).min(n);
                    guard.extend_from_slice(&chunk[..take]);
                }
            }
        })
    });
    (buf, handle)
}

fn unmount_point_with_fusermount_in(
    mount_point: &Path,
    fusermount_bin: &Path,
    lazy_on_ebusy: bool,
    mountinfo_path: &Path,
) -> Result<(), MountError> {
    let mut fusermount_ok = Command::new(fusermount_bin)
        .arg("-u")
        .arg(mount_point)
        .status()
        .is_ok_and(|s| s.success());
    if !fusermount_ok && lazy_on_ebusy && is_mounted_in_proc_file(mountinfo_path, mount_point) {
        fusermount_ok = Command::new(fusermount_bin)
            .arg("-uz")
            .arg(mount_point)
            .status()
            .is_ok_and(|s| s.success());
    }
    if !fusermount_ok && is_mounted_in_proc_file(mountinfo_path, mount_point) {
        return Err(MountError::Io(format!(
            "fusermount -u failed for {}",
            mount_point.display()
        )));
    }
    match fs::remove_dir(mount_point) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(MountError::Io(format!(
            "failed to remove mountpoint {}: {e}",
            mount_point.display()
        ))),
    }
}

fn unmount_child_and_cleanup_in(
    child_slot: &mut Option<ChildGuard>,
    mount_point: &Path,
    fusermount_bin: &Path,
    lazy_on_ebusy: bool,
    mountinfo_path: &Path,
) -> Result<(), MountError> {
    if let Some(child) = child_slot.as_mut() {
        let mut exited = matches!(child.lock().try_wait(), Ok(Some(_)));
        if exited {
            child.mark_waited();
        } else {
            let child_pid = { child.lock().id() };
            if let Some(pid) = pid_from_u32(child_pid) {
                let _ = kill_process(pid, Signal::INT);
            }

            let deadline = Instant::now() + UNMOUNT_GRACE;
            while Instant::now() < deadline {
                if matches!(child.lock().try_wait(), Ok(Some(_))) {
                    child.mark_waited();
                    exited = true;
                    break;
                }
                thread::sleep(MOUNT_POLL_INTERVAL);
            }

            if !exited || is_mounted_in_proc_file(mountinfo_path, mount_point) {
                let mut fusermount_ok = Command::new(fusermount_bin)
                    .arg("-u")
                    .arg(mount_point)
                    .status()
                    .is_ok_and(|s| s.success());
                if !fusermount_ok
                    && lazy_on_ebusy
                    && is_mounted_in_proc_file(mountinfo_path, mount_point)
                {
                    fusermount_ok = Command::new(fusermount_bin)
                        .arg("-uz")
                        .arg(mount_point)
                        .status()
                        .is_ok_and(|s| s.success());
                }
                if !exited {
                    if let Some(pid) = pid_from_u32(child_pid) {
                        let _ = kill_process(pid, Signal::TERM);
                    }
                    let term_deadline = Instant::now() + Duration::from_secs(2);
                    while Instant::now() < term_deadline {
                        if matches!(child.lock().try_wait(), Ok(Some(_))) {
                            child.mark_waited();
                            exited = true;
                            break;
                        }
                        thread::sleep(MOUNT_POLL_INTERVAL);
                    }
                }
                if !fusermount_ok && is_mounted_in_proc_file(mountinfo_path, mount_point) {
                    if exited {
                        *child_slot = None;
                    }
                    return Err(MountError::Io(format!(
                        "fusermount -u failed for {}",
                        mount_point.display()
                    )));
                }
                if !exited {
                    send_sigkill_to_group(child_pid);
                    let _ = child.wait();
                }
            }
            *child_slot = None;
            return match fs::remove_dir(mount_point) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(MountError::Io(format!(
                    "failed to remove mountpoint {}: {e}",
                    mount_point.display()
                ))),
            };
        }
        *child_slot = None;
    }
    unmount_point_with_fusermount_in(mount_point, fusermount_bin, lazy_on_ebusy, mountinfo_path)
}

fn unmount_child_and_cleanup(
    child_slot: &mut Option<ChildGuard>,
    mount_point: &Path,
    fusermount_bin: &Path,
    lazy_on_ebusy: bool,
) -> Result<(), MountError> {
    unmount_child_and_cleanup_in(
        child_slot,
        mount_point,
        fusermount_bin,
        lazy_on_ebusy,
        Path::new("/proc/self/mountinfo"),
    )
}

impl FuseMountDriver for SystemFuseMountDriver {
    fn check_fuse_available(&self) -> Result<(), MountError> {
        check_dev_fuse()?;
        let _ = find_fusermount()?;
        Ok(())
    }

    fn start_mount(
        &self,
        spec: &ResticCommandSpec,
        dest: &Destination,
        secret_store: &dyn SecretStore,
        mount_point: &Path,
        shutdown_flag: &AtomicBool,
    ) -> Result<Box<dyn MountedHandle>, MountError> {
        check_dev_fuse()?;
        let fusermount_bin = find_fusermount()?;

        let (lease, mut child, redact_values) = spawn_mount_process(spec, dest, secret_store)
            .map_err(|e| match e {
                ResticRunError::Secret(SecretError::LockedOrPromptRequired(m)) => {
                    MountError::SecretStoreLocked(m)
                }
                other => MountError::Io(other.to_string()),
            })?;
        let stderr_stream = child.lock().stderr.take();
        let (stderr_buf, mut stderr_handle) = spawn_stderr_drain(stderr_stream);
        let redact_refs: Vec<&str> = redact_values.iter().map(String::as_str).collect();
        let deadline = Instant::now() + MOUNT_READY_TIMEOUT;

        loop {
            let exited_status = {
                let mut guard = child.lock();
                guard
                    .try_wait()
                    .map_err(|e| MountError::Io(e.to_string()))?
            };
            if let Some(status) = exited_status {
                child.mark_waited();
                if let Some(jh) = stderr_handle.take() {
                    let _ = jh.join();
                }
                let raw_stderr = stderr_buf
                    .lock()
                    .map_or_default(|g| String::from_utf8_lossy(&g).into_owned());
                let code = status.code().unwrap_or(1);
                let _ = fs::remove_dir(mount_point);
                return Err(classify_mount_exit_error(
                    spec.transport,
                    code,
                    &raw_stderr,
                    &redact_refs,
                ));
            }

            if is_mounted_in_proc(mount_point) {
                return Ok(Box::new(SystemMountedHandle {
                    _lease: Some(lease),
                    child: Some(child),
                    mount_point: mount_point.to_path_buf(),
                    fusermount_bin,
                }));
            }

            if shutdown_flag.load(Ordering::Acquire) || Instant::now() >= deadline {
                let mut slot = Some(child);
                let _ = unmount_child_and_cleanup(&mut slot, mount_point, &fusermount_bin, true);
                return Err(MountError::Io(
                    "timed out or stopped while waiting for restic mount".into(),
                ));
            }

            thread::sleep(MOUNT_POLL_INTERVAL);
        }
    }
}

struct SystemMountedHandle {
    child: Option<ChildGuard>,
    _lease: Option<ReadLease<'static>>,
    mount_point: PathBuf,
    fusermount_bin: PathBuf,
}

impl MountedHandle for SystemMountedHandle {
    fn is_alive(&mut self) -> bool {
        let Some(child) = self.child.as_mut() else {
            return false;
        };
        let exited = {
            let mut guard = child.lock();
            !matches!(guard.try_wait(), Ok(None))
        };
        if exited {
            child.mark_waited();
            self.child = None;
            return false;
        }
        true
    }

    fn unmount(&mut self) -> Result<(), MountError> {
        unmount_child_and_cleanup(
            &mut self.child,
            &self.mount_point,
            &self.fusermount_bin,
            false,
        )
    }

    fn unmount_for_shutdown(&mut self) -> Result<(), MountError> {
        unmount_child_and_cleanup(
            &mut self.child,
            &self.mount_point,
            &self.fusermount_bin,
            true,
        )
    }
}

impl Drop for SystemMountedHandle {
    fn drop(&mut self) {
        if self.child.is_some() || is_mounted_in_proc(&self.mount_point) {
            let _ = unmount_child_and_cleanup(
                &mut self.child,
                &self.mount_point,
                &self.fusermount_bin,
                true,
            );
        }
    }
}

fn classify_mount_exit_error(
    transport: crate::restic::Transport,
    code: i32,
    raw_stderr: &str,
    redact_refs: &[&str],
) -> MountError {
    let detail = redact_secrets(raw_stderr.trim(), redact_refs);
    let lower = detail.to_ascii_lowercase();
    if lower.contains("fusermount") || lower.contains("/dev/fuse") {
        return MountError::FuseUnavailable(detail);
    }
    let kind = classify_exit_for(transport, code, None, Vec::new(), &detail).kind;
    MountError::ResticFailed {
        kind,
        detail: if detail.is_empty() {
            format!("restic mount exited with status {code}")
        } else {
            detail
        },
    }
}

fn check_dev_fuse() -> Result<(), MountError> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/fuse")
        .map(|_| ())
        .map_err(|e| MountError::FuseUnavailable(format!("/dev/fuse is not usable: {e}")))
}

fn find_fusermount() -> Result<PathBuf, MountError> {
    let path_var = env::var_os("PATH").unwrap_or_default();
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join("fusermount");
        if let Ok(meta) = fs::metadata(&candidate)
            && meta.is_file()
            && meta.permissions().mode() & 0o111 != 0
        {
            return Ok(candidate);
        }
    }
    Err(MountError::FuseUnavailable(
        "fusermount was not found in PATH".into(),
    ))
}

fn is_mounted_in_proc_file(mountinfo_path: &Path, mount_point: &Path) -> bool {
    let Ok(raw) = read_mountinfo_lossy(mountinfo_path) else {
        return false;
    };
    parse_mountinfo(&raw)
        .into_iter()
        .any(|entry| entry.mount_point == mount_point)
}

fn is_mounted_in_proc(mount_point: &Path) -> bool {
    is_mounted_in_proc_file(Path::new("/proc/self/mountinfo"), mount_point)
}

fn unusable(path: &Path, why: &str) -> MountError {
    MountError::RuntimeDirUnusable(format!("{}: {why}", path.display()))
}

fn private_dir(path: &Path, uid: u32) -> Result<(), MountError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => existing_private_dir(path, &meta, uid),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            match DirBuilder::new().mode(0o700).create(path) {
                Ok(()) => {
                    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
                        .map_err(|err| MountError::Io(err.to_string()))?;
                    Ok(())
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let meta = fs::symlink_metadata(path)
                        .map_err(|err| MountError::Io(err.to_string()))?;
                    existing_private_dir(path, &meta, uid)
                }
                Err(e) => Err(MountError::Io(e.to_string())),
            }
        }
        Err(e) => Err(MountError::Io(e.to_string())),
    }
}

fn existing_private_dir(path: &Path, meta: &fs::Metadata, uid: u32) -> Result<(), MountError> {
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(unusable(path, "not a directory"));
    }
    if meta.uid() != uid {
        return Err(unusable(path, "owned by another user"));
    }
    if meta.mode() & 0o777 != 0o700 {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|err| MountError::Io(err.to_string()))?;
    }
    Ok(())
}

fn validate_runtime_base(runtime_dir: Option<&Path>) -> Result<(PathBuf, u32), MountError> {
    let raw = runtime_dir
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| MountError::RuntimeDirUnusable("$XDG_RUNTIME_DIR is not set".into()))?;
    if !raw.is_absolute() {
        return Err(unusable(raw, "not an absolute path"));
    }
    // Strip trailing `/` or `/.` so `lstat` inspects a symlink itself rather than its target.
    let base: PathBuf = raw.components().collect();
    let uid = getuid().as_raw();
    let meta = fs::symlink_metadata(&base).map_err(|_| unusable(&base, "does not exist"))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(unusable(&base, "not a directory"));
    }
    if meta.uid() != uid {
        return Err(unusable(&base, "owned by another user"));
    }
    if meta.mode() & 0o077 != 0 {
        return Err(unusable(&base, "others can enter it"));
    }
    let canonical = fs::canonicalize(&base).map_err(|e| MountError::Io(e.to_string()))?;
    Ok((canonical, uid))
}

/// Ensures `$XDG_RUNTIME_DIR/kestic/mounts/<dest-id>` exists with `0700` permissions.
pub fn ensure_mount_point(
    runtime_dir: Option<&Path>,
    destination_id: &DestinationId,
) -> Result<PathBuf, MountError> {
    let id = destination_id.as_str();
    if id.is_empty() || id.contains('/') || id.contains('\\') || id == "." || id == ".." {
        return Err(MountError::InvalidInput(format!(
            "invalid destination id '{id}'"
        )));
    }
    let (base, uid) = validate_runtime_base(runtime_dir)?;
    let kestic = base.join("kestic");
    let mounts = kestic.join("mounts");
    let target = mounts.join(id);
    for dir in [&kestic, &mounts] {
        private_dir(dir, uid)?;
    }
    let stale_or_mounted = is_mounted_in_proc(&target)
        || fs::symlink_metadata(&target)
            .err()
            .is_some_and(|e| e.raw_os_error() == Some(107));
    if stale_or_mounted && let Ok(fusermount_bin) = find_fusermount() {
        let ok = Command::new(&fusermount_bin)
            .arg("-u")
            .arg(&target)
            .status()
            .is_ok_and(|s| s.success());
        if !ok && is_mounted_in_proc(&target) {
            let _ = Command::new(fusermount_bin)
                .arg("-uz")
                .arg(&target)
                .status();
        }
    }
    private_dir(&target, uid)?;
    Ok(target)
}

/// Builds the `restic mount` subcommand arguments (`--no-lock` when `read_only` is `true`).
pub fn mount_args_for(mount_point: &Path, read_only: bool) -> Vec<String> {
    let mut args = vec!["mount".to_string()];
    if read_only {
        args.push("--no-lock".to_string());
    }
    args.push(mount_point.to_string_lossy().into_owned());
    args
}

/// Builds the `restic mount` subcommand arguments (default shared lock, no `--no-lock`).
pub fn mount_args(mount_point: &Path) -> Vec<String> {
    mount_args_for(mount_point, false)
}

/// Builds the [`ResticCommandSpec`] for `restic mount` on `dest`.
pub fn build_mount_command_spec(
    resolved: &ResolvedRestic,
    kestic_binary: &Path,
    dest: &Destination,
    mount_point: &Path,
    ssh_config: Option<&Path>,
) -> ResticCommandSpec {
    let mut spec = ResticCommandSpec::for_destination(
        &resolved.binary,
        kestic_binary,
        dest,
        mount_args_for(mount_point, dest.read_only),
    )
    .with_ssh_config(ssh_config);
    spec.low_priority = false;
    spec.json_output = false;
    spec
}

/// Resolves the folder path to open in the file manager for a mounted repository.
pub fn resolve_open_path(mount_point: &Path, snapshot_id: Option<&str>) -> PathBuf {
    let Some(id) = snapshot_id.filter(|s| !s.is_empty()) else {
        return mount_point.to_path_buf();
    };
    let short_id: String = id.chars().take(8).collect();
    for candidate in [
        mount_point.join("snapshots").join(id),
        mount_point.join("snapshots").join(&short_id),
        mount_point.join("ids").join(&short_id),
        mount_point.join("ids").join(id),
    ] {
        if candidate.is_dir() {
            return candidate;
        }
    }
    mount_point.to_path_buf()
}

/// Removes empty, unmounted orphaned directories under `$XDG_RUNTIME_DIR/kestic/mounts/`.
pub fn cleanup_orphaned_mountpoints(
    runtime_dir: Option<&Path>,
    mountinfo: &str,
) -> Result<usize, MountError> {
    let (base, _) = match validate_runtime_base(runtime_dir) {
        Ok(v) => v,
        Err(_) => return Ok(0),
    };
    let mounts = base.join("kestic").join("mounts");
    let Ok(entries) = fs::read_dir(&mounts) else {
        return Ok(0);
    };
    let mounted: Vec<PathBuf> = parse_mountinfo(mountinfo)
        .into_iter()
        .map(|e| e.mount_point)
        .collect();
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if mounted.iter().any(|m| m == &path) {
            continue;
        }
        if fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_symlink() && m.is_dir())
            && fs::remove_dir(&path).is_ok()
        {
            removed += 1;
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests;
