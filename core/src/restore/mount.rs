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
use crate::runtime_dir::{RuntimeDirError, ensure_private_dir, validate_runtime_base};
use crate::secrets::{SecretError, SecretStore};
use crate::snapshot::short_id;
use rustix::process::{Pid, Signal, kill_process};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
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
    #[error("mountpoint is busy: {0}")]
    Busy(String),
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

    /// Forces an unmount (`fusermount -uz` fallback on `EBUSY`) and removes the mountpoint.
    fn unmount_force(&mut self) -> Result<(), MountError> {
        self.unmount_for_shutdown()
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

enum FusermountOutcome {
    Unmounted,
    Busy(String),
    Failed(String),
}

fn is_ebusy_stderr(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("resource busy")
        || lower.contains("target is busy")
        || lower.contains("mount point is busy")
        || lower.contains("ebusy")
}

fn run_fusermount(
    fusermount_bin: &Path,
    mount_point: &Path,
    lazy_on_ebusy: bool,
    mountinfo_path: &Path,
) -> FusermountOutcome {
    let output = Command::new(fusermount_bin)
        .arg("-u")
        .arg(mount_point)
        .env("LC_ALL", "C")
        .output();
    let (ok, stderr_text) = match output {
        Ok(out) => (
            out.status.success(),
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ),
        Err(err) => (false, err.to_string()),
    };
    if ok || !is_mounted_in_proc_file(mountinfo_path, mount_point) {
        return FusermountOutcome::Unmounted;
    }
    if lazy_on_ebusy {
        let lazy_output = Command::new(fusermount_bin)
            .arg("-uz")
            .arg(mount_point)
            .env("LC_ALL", "C")
            .output();
        let (lazy_ok, lazy_stderr) = match lazy_output {
            Ok(out) => (
                out.status.success(),
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ),
            Err(err) => (false, err.to_string()),
        };
        if lazy_ok || !is_mounted_in_proc_file(mountinfo_path, mount_point) {
            return FusermountOutcome::Unmounted;
        }
        let detail = if lazy_stderr.is_empty() {
            format!("fusermount -uz failed for {}", mount_point.display())
        } else {
            format!(
                "fusermount -uz failed for {}: {lazy_stderr}",
                mount_point.display()
            )
        };
        return FusermountOutcome::Failed(detail);
    }
    let detail = if stderr_text.is_empty() {
        format!("fusermount -u failed for {}", mount_point.display())
    } else {
        format!(
            "fusermount -u failed for {}: {stderr_text}",
            mount_point.display()
        )
    };
    if is_ebusy_stderr(&stderr_text) {
        FusermountOutcome::Busy(detail)
    } else {
        FusermountOutcome::Failed(detail)
    }
}

fn remove_mount_dir(mount_point: &Path) -> Result<(), MountError> {
    match fs::remove_dir(mount_point) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(MountError::Io(format!(
            "failed to remove mountpoint {}: {e}",
            mount_point.display()
        ))),
    }
}

fn wait_for_child_exit(child: &mut ChildGuard, grace: Duration) -> bool {
    let deadline = Instant::now() + grace;
    while Instant::now() < deadline {
        if matches!(child.lock().try_wait(), Ok(Some(_))) {
            child.mark_waited();
            return true;
        }
        thread::sleep(MOUNT_POLL_INTERVAL);
    }
    false
}

fn unmount_point_with_fusermount_in(
    mount_point: &Path,
    fusermount_bin: &Path,
    lazy_on_ebusy: bool,
    mountinfo_path: &Path,
) -> Result<(), MountError> {
    match run_fusermount(fusermount_bin, mount_point, lazy_on_ebusy, mountinfo_path) {
        FusermountOutcome::Unmounted => remove_mount_dir(mount_point),
        FusermountOutcome::Busy(msg) => Err(MountError::Busy(msg)),
        FusermountOutcome::Failed(msg) => Err(MountError::Io(msg)),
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
            *child_slot = None;
        } else if !lazy_on_ebusy {
            // Probe fusermount -u while restic mount is still alive so an EBUSY mount returns
            // immediately without killing the child or stalling for UNMOUNT_GRACE.
            let outcome = run_fusermount(fusermount_bin, mount_point, false, mountinfo_path);
            if let FusermountOutcome::Busy(msg) = outcome {
                return Err(MountError::Busy(msg));
            }
            let child_pid = { child.lock().id() };
            if let Some(pid) = pid_from_u32(child_pid) {
                let _ = kill_process(pid, Signal::INT);
            }
            exited = wait_for_child_exit(child, UNMOUNT_GRACE);
            if !exited {
                if let Some(pid) = pid_from_u32(child_pid) {
                    let _ = kill_process(pid, Signal::TERM);
                }
                exited = wait_for_child_exit(child, Duration::from_secs(2));
            }
            if !exited {
                send_sigkill_to_group(child_pid);
                let _ = child.wait();
            }
            *child_slot = None;
            if let FusermountOutcome::Failed(msg) = outcome
                && is_mounted_in_proc_file(mountinfo_path, mount_point)
            {
                return Err(MountError::Io(msg));
            }
            return remove_mount_dir(mount_point);
        } else {
            let child_pid = { child.lock().id() };
            if let Some(pid) = pid_from_u32(child_pid) {
                let _ = kill_process(pid, Signal::INT);
            }
            exited = wait_for_child_exit(child, UNMOUNT_GRACE);

            if !exited || is_mounted_in_proc_file(mountinfo_path, mount_point) {
                let outcome = run_fusermount(fusermount_bin, mount_point, true, mountinfo_path);
                if !exited {
                    if let Some(pid) = pid_from_u32(child_pid) {
                        let _ = kill_process(pid, Signal::TERM);
                    }
                    exited = wait_for_child_exit(child, Duration::from_secs(2));
                }
                if !exited {
                    send_sigkill_to_group(child_pid);
                    let _ = child.wait();
                }
                if let FusermountOutcome::Failed(msg) = outcome {
                    *child_slot = None;
                    return Err(MountError::Io(msg));
                }
            }
            *child_slot = None;
            return remove_mount_dir(mount_point);
        }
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
                    mountinfo_path: PathBuf::from("/proc/self/mountinfo"),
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
    mountinfo_path: PathBuf,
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
        unmount_child_and_cleanup_in(
            &mut self.child,
            &self.mount_point,
            &self.fusermount_bin,
            false,
            &self.mountinfo_path,
        )
    }

    fn unmount_for_shutdown(&mut self) -> Result<(), MountError> {
        unmount_child_and_cleanup_in(
            &mut self.child,
            &self.mount_point,
            &self.fusermount_bin,
            true,
            &self.mountinfo_path,
        )
    }

    fn unmount_force(&mut self) -> Result<(), MountError> {
        self.unmount_for_shutdown()
    }
}

impl Drop for SystemMountedHandle {
    fn drop(&mut self) {
        if self.child.is_some() || is_mounted_in_proc_file(&self.mountinfo_path, &self.mount_point)
        {
            let _ = unmount_child_and_cleanup_in(
                &mut self.child,
                &self.mount_point,
                &self.fusermount_bin,
                true,
                &self.mountinfo_path,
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

impl From<RuntimeDirError> for MountError {
    fn from(err: RuntimeDirError) -> Self {
        match err {
            RuntimeDirError::Missing => {
                Self::RuntimeDirUnusable("$XDG_RUNTIME_DIR is not set".into())
            }
            RuntimeDirError::Unusable(msg) => Self::RuntimeDirUnusable(msg),
            RuntimeDirError::Io(e) => Self::Io(e.to_string()),
        }
    }
}

fn validate_canonical_runtime_base(
    runtime_dir: Option<&Path>,
) -> Result<(PathBuf, u32), MountError> {
    let (base, uid) = validate_runtime_base(runtime_dir)?;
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
    let (base, uid) = validate_canonical_runtime_base(runtime_dir)?;
    let kestic = base.join("kestic");
    let mounts = kestic.join("mounts");
    let target = mounts.join(id);
    for dir in [&kestic, &mounts] {
        ensure_private_dir(dir, uid)?;
    }
    let stale_or_mounted = is_mounted_in_proc(&target)
        || fs::symlink_metadata(&target)
            .err()
            .is_some_and(|e| e.raw_os_error() == Some(107));
    if stale_or_mounted && let Ok(fusermount_bin) = find_fusermount() {
        let _ = run_fusermount(
            &fusermount_bin,
            &target,
            true,
            Path::new("/proc/self/mountinfo"),
        );
    }
    ensure_private_dir(&target, uid)?;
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
#[cfg(test)]
pub(crate) fn mount_args(mount_point: &Path) -> Vec<String> {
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
///
/// When `snapshot_id` is omitted or empty, prefers `<mount_point>/snapshots` (the date-sorted
/// snapshot view) and falls back to `<mount_point>` if `snapshots/` does not exist.
pub fn resolve_open_path(mount_point: &Path, snapshot_id: Option<&str>) -> PathBuf {
    let Some(id) = snapshot_id.filter(|s| !s.is_empty()) else {
        let snapshots_dir = mount_point.join("snapshots");
        if snapshots_dir.is_dir() {
            return snapshots_dir;
        }
        return mount_point.to_path_buf();
    };
    let short = short_id(id);
    for candidate in [
        mount_point.join("snapshots").join(id),
        mount_point.join("snapshots").join(short),
        mount_point.join("ids").join(short),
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
    let (base, _) = match validate_canonical_runtime_base(runtime_dir) {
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
