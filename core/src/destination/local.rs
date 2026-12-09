// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Local repository folders: network addresses of the KDE file dialog (KIO, e.g. `smb://…`)
//! are no paths restic can use, and folders on a CIFS/SMB share get a warning.

use crate::model::{Destination, DestinationKind};
use crate::mount::{
    MountInspector, normalize_lexical_path, parse_mountinfo, resolve_mount_for_path,
};
use kestic_i18n::codes::ConnectionNoteCode;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};
use thiserror::Error;

/// Filesystem types of CIFS/SMB mounts in `/proc/self/mountinfo`.
const CIFS_FS_TYPES: [&str; 3] = ["cifs", "smb3", "smbfs"];

/// FUSE mounts of the desktop that show network shares as folders, with the first path
/// component below the mount point that marks an SMB share (`…/kio-fuse-XXXX/smb/nas/share`,
/// `…/gvfs/smb-share:server=nas,share=x`).
const FUSE_SMB_PREFIXES: [(&str, &str); 2] =
    [("fuse.kio-fuse", "smb"), ("fuse.gvfsd-fuse", "smb-share:")];

/// A folder chosen in the file dialog that is a network address, not a local path.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("not a local path: '{0}'")]
pub struct NotALocalPath(pub String);

/// URL scheme of `text` when it is a network address such as `smb://nas/share` or `sftp://host/x`
/// rather than a local path; `None` for plain paths and `file:` URLs.
pub(crate) fn kio_address_scheme(text: &str) -> Option<&str> {
    let (scheme, _) = text.split_once(':')?;
    let mut chars = scheme.chars();
    let starts_with_letter = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
    let valid = starts_with_letter
        && scheme.len() >= 2
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    (valid && !scheme.eq_ignore_ascii_case("file")).then_some(scheme)
}

fn is_valid_display_host(host_part: &str) -> bool {
    if host_part.is_empty() || !host_part.bytes().any(|b| b.is_ascii_alphanumeric()) {
        return false;
    }
    if host_part.starts_with('[') {
        let valid_inner = |inner: &str| {
            !inner.is_empty()
                && inner
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.' | '%' | '_' | '-'))
        };
        if let Some(inner) = host_part
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
        {
            return valid_inner(inner);
        }
        return host_part.split_once("]:").is_some_and(|(h, p)| {
            h.len() > 1 && !p.is_empty() && !p.contains('/') && valid_inner(&h[1..])
        });
    }
    if let Some((host, port)) = host_part.split_once(':') {
        !host.is_empty()
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
            && !port.is_empty()
            && port.bytes().all(|b| b.is_ascii_digit())
    } else {
        host_part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    }
}

fn is_real_display_host(host_part: &str) -> bool {
    if !is_valid_display_host(host_part) {
        return false;
    }
    if host_part.starts_with('[') {
        return true;
    }
    let host = host_part.split_once(':').map_or(host_part, |(h, _)| h);
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    if !host.contains('.') {
        return false;
    }
    let is_ipv4 =
        host.split('.').count() == 4 && host.split('.').all(|octet| octet.parse::<u8>().is_ok());
    let has_alpha_tld = host
        .rsplit('.')
        .next()
        .is_some_and(|tld| tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic()));
    is_ipv4 || has_alpha_tld
}

fn find_last_host_slash_at(slice: &str) -> Option<usize> {
    let mut best = None;
    for (rel, _) in slice.match_indices('@') {
        let host = &slice[rel + 1..];
        let Some(slash) = host.find('/') else {
            continue;
        };
        if is_valid_display_host(&host[..slash]) {
            best = Some(rel);
        }
    }
    best
}

fn find_trailing_host_at(slice: &str) -> Option<usize> {
    let (before_at, after_at) = slice.rsplit_once('@')?;
    let host_part = after_at.split(['?', '#']).next().unwrap_or(after_at);
    if !host_part.contains('/') && is_valid_display_host(host_part) {
        Some(before_at.len())
    } else {
        None
    }
}

/// `address` without user name and password (`smb://user:pw@nas/x` → `smb://nas/x`), so it can
/// be shown in a message.
pub(crate) fn address_for_display(address: &str) -> String {
    let Some((scheme, rest)) = address.split_once("://") else {
        return address.to_string();
    };
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.starts_with('[') && authority.contains(']') && !authority.contains('@') {
        return address.to_string();
    }
    if let Some((user, after_colon)) = authority.split_once(':') {
        let digit_port = !after_colon.is_empty() && after_colon.bytes().all(|b| b.is_ascii_digit());
        let path_tail = &rest[authority_end..];
        if !user.is_empty()
            && digit_port
            && authority_end < rest.len()
            && !authority.contains('@')
            && (user.contains('.') || user.eq_ignore_ascii_case("localhost"))
            && find_last_host_slash_at(path_tail).is_none_or(|r| {
                let after = &path_tail[r + 1..];
                let slash = after.find('/').unwrap_or(after.len());
                !is_real_display_host(&after[..slash])
            })
        {
            return address.to_string();
        }
        let slash_at = find_last_host_slash_at(path_tail).map(|r| authority_end + r);
        let trailing_at = find_trailing_host_at(path_tail).map(|r| authority_end + r);
        let auth_host_looks_real = authority
            .rsplit_once('@')
            .is_some_and(|(_, h)| is_real_display_host(h));
        if auth_host_looks_real
            && slash_at.is_none()
            && trailing_at.is_none()
            && let Some(at) = authority.rfind('@')
        {
            return format!("{scheme}://{}", &rest[at + 1..]);
        }
        if let Some(at) = trailing_at.max(slash_at) {
            return format!("{scheme}://{}", &rest[at + 1..]);
        }
        if let Some(at) = authority.rfind('@') {
            return format!("{scheme}://{}", &rest[at + 1..]);
        }
        if !digit_port && let Some(at) = rest.rfind('@') {
            return format!("{scheme}://{}", &rest[at + 1..]);
        }
    } else if let Some(at) = authority.rfind('@') {
        return format!("{scheme}://{}", &rest[at + 1..]);
    }
    address.to_string()
}

/// Local folder for the URL or path the folder dialog returns: a `file://` URL becomes its
/// decoded path, a plain path stays as it is, any other address is rejected.
pub fn local_path_from_dialog_url(url: &str) -> Result<PathBuf, NotALocalPath> {
    if let Some(rest) = strip_prefix_ignore_case(url, "file://") {
        let path_start = rest.find('/').unwrap_or(rest.len());
        let host = &rest[..path_start];
        if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
            return Err(NotALocalPath(address_for_display(url)));
        }
        let bytes = percent_decode(&rest[path_start..]);
        return Ok(PathBuf::from(OsString::from_vec(bytes)));
    }
    if kio_address_scheme(url).is_some() {
        return Err(NotALocalPath(address_for_display(url)));
    }
    Ok(PathBuf::from(url))
}

/// The folder a folder dialog opens at, as a `file://` URL: `current` (an absolute local path,
/// surrounding blanks ignored) or, when it does not exist (yet), its nearest existing parent
/// folder; `home` when `current` is empty or no absolute path, and `/` when `home` is no
/// absolute path either.
pub fn folder_dialog_start(current: &str, home: &Path) -> String {
    let home = if home.is_absolute() {
        home
    } else {
        Path::new("/")
    };
    let current = Path::new(current.trim());
    let start = if current.is_absolute() {
        current
            .ancestors()
            .find(|folder| folder.is_dir())
            .unwrap_or(home)
    } else {
        home
    };
    file_url(start)
}

/// `path` as a `file://` URL; every byte but the unreserved characters and `/` is
/// percent-encoded.
fn file_url(path: &Path) -> String {
    let mut url = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'.' | b'_' | b'~') {
            url.push(char::from(byte));
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            url.push('%');
            url.push(char::from(HEX[usize::from(byte >> 4)]));
            url.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
    }
    url
}

fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// Decodes `%XX` escapes; a `%` without two hex digits stays as it is.
fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = text.get(i + 1..i + 3)
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

const MAX_SYMLINK_HOPS: usize = 40;

enum OwnedComponent {
    Prefix(OsString),
    RootDir,
    CurDir,
    ParentDir,
    Normal(OsString),
}

fn push_path_components_front(queue: &mut VecDeque<OwnedComponent>, path: &Path) {
    let owned: Vec<OwnedComponent> = path
        .components()
        .map(|comp| match comp {
            Component::Prefix(p) => OwnedComponent::Prefix(p.as_os_str().to_os_string()),
            Component::RootDir => OwnedComponent::RootDir,
            Component::CurDir => OwnedComponent::CurDir,
            Component::ParentDir => OwnedComponent::ParentDir,
            Component::Normal(n) => OwnedComponent::Normal(n.to_os_string()),
        })
        .collect();
    for item in owned.into_iter().rev() {
        queue.push_front(item);
    }
}

/// Normalizes a local repository path by resolving symlinks component-by-component (including
/// dangling symlinks and symlinks before missing trailing segments) and normalizing `.`/`..`.
pub fn canonicalize_local_path(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }

    let mut cur = PathBuf::new();
    let mut queue = VecDeque::new();
    push_path_components_front(&mut queue, path);
    let mut hops = 0usize;

    while let Some(comp) = queue.pop_front() {
        match comp {
            OwnedComponent::Prefix(p) => cur.push(p),
            OwnedComponent::RootDir => {
                cur.clear();
                cur.push(Path::new("/"));
            }
            OwnedComponent::CurDir => {}
            OwnedComponent::ParentDir => {
                if matches!(cur.components().next_back(), Some(Component::Normal(_))) {
                    cur.pop();
                } else if !cur.has_root() {
                    cur.push("..");
                }
            }
            OwnedComponent::Normal(name) => {
                cur.push(name);
                if let Ok(canon) = std::fs::canonicalize(&cur) {
                    cur = canon;
                } else if hops < MAX_SYMLINK_HOPS
                    && let Ok(target) = std::fs::read_link(&cur)
                {
                    hops += 1;
                    cur.pop();
                    if target.is_absolute() {
                        cur.clear();
                    }
                    push_path_components_front(&mut queue, &target);
                }
            }
        }
    }
    cur
}

/// Whether Kestic can create files in the folder `path`: it creates and removes an empty file
/// with a random name there. The error says why not.
pub fn probe_writable(path: &Path) -> std::io::Result<()> {
    let nonce = crate::model::RunId::generate()
        .map_or_else(|_| "0".to_string(), |r| r.as_str().to_string());
    let probe = path.join(format!(".kestic-write-probe-{nonce}"));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)?;
    // The folder is writable; a probe left behind is an empty file with Kestic's prefix.
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

/// Whether `path` lies on a CIFS/SMB share according to `inspector`'s mountinfo: a CIFS mount
/// or an SMB share shown by the FUSE mount of KIO or GVfs.
fn is_on_cifs_share(path: &Path, inspector: &dyn MountInspector) -> bool {
    let Ok(raw) = inspector.read_mountinfo() else {
        return false;
    };
    let entries = parse_mountinfo(&raw);
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let Some(entry) = resolve_mount_for_path(&resolved, &entries) else {
        return false;
    };
    if CIFS_FS_TYPES.contains(&entry.fs_type.as_str()) {
        return true;
    }
    let first_below_mount = normalize_lexical_path(&resolved)
        .strip_prefix(normalize_lexical_path(&entry.mount_point))
        .ok()
        .and_then(|rel| rel.components().next())
        .map(|c| c.as_os_str().to_string_lossy().into_owned());
    FUSE_SMB_PREFIXES.iter().any(|(fs_type, prefix)| {
        entry.fs_type == *fs_type
            && first_below_mount.as_deref().is_some_and(|first| {
                first == *prefix || (prefix.ends_with(':') && first.starts_with(prefix))
            })
    })
}

/// Whether a local repository's directory or `locks/` subdirectory is unwritable (`EACCES`,
/// `EROFS`, or `EPERM`), e.g. when `restic cat config` exited 11 due to an active exclusive lock.
pub(crate) fn is_local_repo_unwritable(dest: &Destination) -> bool {
    let DestinationKind::Local { path } = &dest.kind else {
        return false;
    };
    let locks = path.join("locks");
    let dirs = [
        Some(path.as_path()),
        locks.is_dir().then_some(locks.as_path()),
    ];
    dirs.into_iter().flatten().any(|dir| {
        matches!(
            rustix::fs::access(dir, rustix::fs::Access::WRITE_OK),
            Err(rustix::io::Errno::ACCESS | rustix::io::Errno::ROFS | rustix::io::Errno::PERM)
        )
    })
}

/// Notes the user confirms before `dest` is added, e.g. a folder on a CIFS/SMB share.
pub fn connection_notes(
    dest: &Destination,
    inspector: &dyn MountInspector,
) -> Vec<ConnectionNoteCode> {
    match &dest.kind {
        DestinationKind::Local { path } if is_on_cifs_share(path, inspector) => {
            vec![ConnectionNoteCode::CifsShare]
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kio_scheme_is_found_only_for_network_addresses() {
        assert_eq!(kio_address_scheme("smb://nas/share"), Some("smb"));
        assert_eq!(kio_address_scheme("sftp://host/x"), Some("sftp"));
        assert_eq!(kio_address_scheme("remote:/"), Some("remote"));
        assert_eq!(kio_address_scheme("/mnt/backup"), None);
        assert_eq!(kio_address_scheme("/mnt/a:b"), None);
        assert_eq!(kio_address_scheme("file:///mnt/backup"), None);
        assert_eq!(kio_address_scheme("backups"), None);
    }

    #[test]
    fn display_drops_user_and_password() {
        assert_eq!(
            address_for_display("smb://user:secret@nas/share"),
            "smb://nas/share"
        );
        assert_eq!(address_for_display("smb://nas/share"), "smb://nas/share");
        assert_eq!(address_for_display("smb://nas/a@b"), "smb://nas/a@b");
        assert_eq!(address_for_display("smb://user:pa/ss@nas/x"), "smb://nas/x");
    }

    #[test]
    fn file_urls_are_decoded() {
        assert_eq!(
            local_path_from_dialog_url("file:///media/user/My%20Disk/b%C3%BCro"),
            Ok(PathBuf::from("/media/user/My Disk/büro"))
        );
        assert_eq!(
            local_path_from_dialog_url("file://localhost/mnt/x"),
            Ok(PathBuf::from("/mnt/x"))
        );
        assert_eq!(
            local_path_from_dialog_url("/mnt/100%"),
            Ok(PathBuf::from("/mnt/100%"))
        );
        assert_eq!(
            local_path_from_dialog_url("file:///a/%+1"),
            Ok(PathBuf::from("/a/%+1"))
        );
        assert_eq!(
            local_path_from_dialog_url("file://nas/share"),
            Err(NotALocalPath("file://nas/share".to_string()))
        );
    }

    #[test]
    fn unwritable_local_repo_is_detected_for_dir_and_locks() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().expect("tempdir");
        let repo = tmp.path().join("repo");
        let locks = repo.join("locks");
        std::fs::create_dir_all(&locks).expect("mkdir");
        let dest =
            Destination::new("Local", DestinationKind::Local { path: repo.clone() }).expect("dest");
        assert!(!is_local_repo_unwritable(&dest));

        std::fs::set_permissions(&locks, std::fs::Permissions::from_mode(0o555)).expect("chmod");
        let locked_unwritable = is_local_repo_unwritable(&dest);
        std::fs::set_permissions(&locks, std::fs::Permissions::from_mode(0o755)).ok();
        assert!(locked_unwritable);

        std::fs::set_permissions(&repo, std::fs::Permissions::from_mode(0o555)).expect("chmod");
        let dir_unwritable = is_local_repo_unwritable(&dest);
        std::fs::set_permissions(&repo, std::fs::Permissions::from_mode(0o755)).ok();
        assert!(dir_unwritable);
    }
}
