// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Preview of a restore: which files would be new, overwritten, kept or unchanged. Two dry runs
//! of `restic restore` (the chosen mode and, unless it is `always`, `always`) are joined with a
//! recursive `restic ls` of the restored folder, which gives the types, sizes and inodes the dry
//! run leaves out.

use crate::backup::{BackupRunError, SnapshotListAccess, check_command_succeeded, run_streaming};
use crate::restic::CancelHandle;
use crate::restore::{
    RestoreCall, RestoreLine, RestorePlan, check_restore_succeeded, parse_restore_line,
    restore_args, target,
};
use crate::snapshot::ls::RawLsNode;
use crate::snapshot::query_list::{
    ENTRY_OVERHEAD_BYTES, HeldResult, ListBuilder, ListEntry, ListPage, PageRequest, QueryList,
};
use kestic_i18n::codes::{RestoreNoteCode, RestoreOutcome, RestoreOverwrite};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// One file of a preview (`RestorePreviewEntryDto`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestorePreviewEntry {
    /// Path the file gets at the target.
    pub path: String,
    pub outcome: RestoreOutcome,
    pub size: u64,
}

impl ListEntry for RestorePreviewEntry {
    fn path(&self) -> &str {
        &self.path
    }

    fn kind_code(&self) -> Option<&str> {
        Some(self.outcome.as_str())
    }
}

/// Counts of a preview; they cover the whole restore, independent of any filter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewCounts {
    pub new_files: u64,
    pub overwritten_files: u64,
    pub kept_files: u64,
    pub identical_files: u64,
    /// Bytes of the new and overwritten files.
    pub bytes_to_write: u64,
}

impl PreviewCounts {
    fn add(&mut self, outcome: RestoreOutcome, size: u64) {
        match outcome {
            RestoreOutcome::New => self.new_files += 1,
            RestoreOutcome::Overwritten => self.overwritten_files += 1,
            RestoreOutcome::Kept => self.kept_files += 1,
            RestoreOutcome::Identical => self.identical_files += 1,
        }
        if matches!(outcome, RestoreOutcome::New | RestoreOutcome::Overwritten) {
            self.bytes_to_write += size;
        }
    }

    /// Number of files with `outcome`.
    fn of(&self, outcome: RestoreOutcome) -> u64 {
        match outcome {
            RestoreOutcome::New => self.new_files,
            RestoreOutcome::Overwritten => self.overwritten_files,
            RestoreOutcome::Kept => self.kept_files,
            RestoreOutcome::Identical => self.identical_files,
        }
    }
}

/// The classified files of a preview with its notes.
pub struct PreviewClassification {
    pub counts: PreviewCounts,
    pub entries: QueryList<RestorePreviewEntry>,
    pub notes: Vec<RestoreNoteCode>,
    /// Folders with content at the target where the snapshot has a file the restore would
    /// write: restic cannot put the file there, fails, and changes the folder's mode.
    pub(super) blocked: Vec<String>,
}

impl HeldResult for PreviewClassification {
    fn held_bytes(&self) -> u64 {
        self.entries.held_bytes()
    }
}

impl PreviewClassification {
    /// A preview over the memory limit of a query: nothing classified, the list is too large
    /// with `files` entries.
    fn too_large(files: u64) -> Self {
        let mut entries = ListBuilder::new(0);
        entries.push_dropped(files.max(1));
        Self {
            counts: PreviewCounts::default(),
            entries: entries.finish(),
            notes: Vec::new(),
            blocked: Vec::new(),
        }
    }

    /// Whether the preview stopped at the memory limit instead of classifying the files.
    pub fn is_too_large(&self) -> bool {
        self.entries.too_large()
    }

    /// An empty preview (the default target: everything is new there anyway).
    pub fn empty() -> Self {
        Self {
            counts: PreviewCounts::default(),
            entries: ListBuilder::new(0).finish(),
            notes: Vec::new(),
            blocked: Vec::new(),
        }
    }

    /// The page `request` asks for. For a list too large to hold, `matched` of a filter by
    /// kinds only still comes from the exact counts.
    pub fn page(&mut self, request: &PageRequest) -> ListPage<RestorePreviewEntry> {
        let mut page = self.entries.page(request);
        if page.too_large && request.filter.text.is_empty() && !request.filter.kinds.is_empty() {
            page.matched = RestoreOutcome::ALL
                .into_iter()
                .filter(|o| request.filter.kinds.iter().any(|k| k == o.as_str()))
                .map(|o| self.counts.of(o))
                .sum();
        }
        page
    }
}

/// An entry of the restored folder as `restic ls --json --recursive` reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeNode {
    pub is_dir: bool,
    pub size: u64,
    pub inode: Option<u64>,
    /// A folder above the selected entries, not selected itself: restic creates it where it is
    /// missing; anything else than a real folder there is refused (see
    /// `blocked_folders_above`).
    pub above: bool,
}

/// The entries of the restored folder by their path relative to it (starting with `/`, as the
/// dry run names them). restic shows the bytes of a name that are not UTF-8 as U+FFFD, so
/// several entries can share one path; they are kept in the order restic lists them.
#[derive(Debug, Default)]
pub struct SnapshotTree {
    pub nodes: HashMap<String, Vec<TreeNode>>,
    /// Memory of `nodes`, counted like a list entry (path plus overhead).
    pub(super) held_bytes: u64,
    /// The walk exceeded the memory limit of a query: `nodes` is empty, the preview cannot
    /// classify anything.
    pub too_large: bool,
    /// Entries that are no folders, also those dropped for the limit.
    pub files: u64,
}

impl SnapshotTree {
    /// Collects the output lines of `restic ls --json --recursive <id> <folder>`, holding at
    /// most `limit_bytes`.
    fn collector(folder: &str, limit_bytes: u64) -> TreeCollector {
        TreeCollector {
            folder: folder.to_string(),
            tree: SnapshotTree::default(),
            limit_bytes,
        }
    }

    /// Whether the restore of `selected` (paths relative to the restored folder, each starting
    /// with `/`; `None` for the whole folder) writes an entry at `below` or under it. restic
    /// restores a selected folder with everything in it.
    fn writes_below(&self, selected: Option<&[String]>, below: &str) -> bool {
        let under = |path: &str, top: &str| {
            path == top
                || path
                    .strip_prefix(top)
                    .is_some_and(|rest| rest.starts_with('/'))
        };
        self.nodes.keys().any(|path| {
            under(path, below) && selected.is_none_or(|sel| sel.iter().any(|s| under(path, s)))
        })
    }

    /// Adds the folders between the restored folder and each selected entry (`selected`, paths
    /// relative to it): the walk lists only the selected entries, but restic creates the folders
    /// above them, and the dry run reports them. An entry the snapshot lacks matches nothing,
    /// so restic creates no folder for it and none is added. They never count as written below
    /// a repository, because only entries below a selected one do.
    fn add_folders_above(&mut self, selected: Option<&[String]>) {
        let present: Vec<&String> = selected
            .unwrap_or_default()
            .iter()
            .filter(|p| self.nodes.contains_key(p.as_str()))
            .collect();
        for path in present {
            let mut end = path.len();
            while let Some(slash) = path[..end].rfind('/').filter(|&i| i > 0) {
                end = slash;
                self.nodes
                    .entry(path[..end].to_string())
                    .or_insert_with(|| {
                        vec![TreeNode {
                            is_dir: true,
                            size: 0,
                            inode: None,
                            above: true,
                        }]
                    });
            }
        }
    }

    /// Inodes that more than one file of the folder shares (hard links within the snapshot).
    fn shared_inodes(&self) -> BTreeSet<u64> {
        let mut seen = BTreeSet::new();
        let mut shared = BTreeSet::new();
        for node in self.nodes.values().flatten().filter(|n| !n.is_dir) {
            if let Some(inode) = node.inode
                && !seen.insert(inode)
            {
                shared.insert(inode);
            }
        }
        shared
    }
}

/// Collector of [`SnapshotTree::collector`].
struct TreeCollector {
    folder: String,
    tree: SnapshotTree,
    limit_bytes: u64,
}

impl TreeCollector {
    pub(crate) fn push_line(&mut self, line: &str) {
        let Some(node) = RawLsNode::parse(line).filter(RawLsNode::is_node) else {
            return;
        };
        let relative = if self.folder == "/" {
            node.path.as_str()
        } else {
            match node.path.strip_prefix(self.folder.as_str()) {
                Some(rest) if rest.starts_with('/') => rest,
                _ => return,
            }
        };
        let is_dir = node.is_dir();
        if !is_dir {
            self.tree.files += 1;
        }
        if self.tree.too_large {
            return;
        }
        self.tree.held_bytes += relative.len() as u64 + ENTRY_OVERHEAD_BYTES;
        if self.tree.held_bytes > self.limit_bytes {
            self.tree.too_large = true;
            self.tree.nodes = HashMap::new();
            return;
        }
        self.tree
            .nodes
            .entry(relative.to_string())
            .or_default()
            .push(TreeNode {
                is_dir,
                size: node.size.unwrap_or(0),
                inode: node.inode,
                above: false,
            });
    }

    fn finish(self) -> SnapshotTree {
        self.tree
    }
}

/// What a dry run reports for one entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DryRunAction {
    /// restic writes the entry where nothing of its kind is (`restored`).
    Restored,
    /// restic replaces the content of an existing entry (`updated`).
    Updated,
    /// restic leaves the entry as it is (`unchanged` or anything else).
    Unchanged,
}

impl DryRunAction {
    /// The action of a `verbose_status` line.
    fn parse(action: &str) -> Self {
        match action {
            "restored" => Self::Restored,
            "updated" => Self::Updated,
            _ => Self::Unchanged,
        }
    }

    fn writes(self) -> bool {
        self != Self::Unchanged
    }
}

/// The actions of one dry run by the path of the entry relative to the target; entries whose
/// names restic shows alike (U+FFFD) share a path and keep the order of the dry run.
pub type DryRunActions = HashMap<String, Vec<DryRunAction>>;

/// What the preview needs besides the dry runs.
pub struct ClassifyInput<'a> {
    pub tree: &'a SnapshotTree,
    /// Actions of the dry run with the chosen mode.
    pub chosen: &'a DryRunActions,
    /// Actions of the dry run with `always`; `None` when the chosen mode is `always`.
    pub always: Option<&'a DryRunActions>,
    pub overwrite: RestoreOverwrite,
    /// The checked target folder; entries are looked up below it.
    pub target: &'a Path,
    /// Whether the snapshot belongs to another user than the one restoring.
    pub foreign_owner: bool,
    pub limit_bytes: u64,
}

/// What the classification has gathered so far.
struct Classified {
    counts: PreviewCounts,
    builder: ListBuilder<RestorePreviewEntry>,
    notes: Vec<RestoreNoteCode>,
    blocked: Vec<String>,
}

impl Classified {
    fn note(&mut self, code: RestoreNoteCode) {
        if !self.notes.contains(&code) {
            self.notes.push(code);
        }
    }

    fn push(&mut self, at_target: &Path, outcome: RestoreOutcome, size: u64) {
        self.counts.add(outcome, size);
        self.builder.push(RestorePreviewEntry {
            path: at_target.to_string_lossy().into_owned(),
            outcome,
            size,
        });
    }
}

/// One action of the dry run with the chosen mode: the `index`-th one restic reported for
/// `item`.
#[derive(Clone, Copy)]
struct ItemAction<'a> {
    item: &'a String,
    index: usize,
    action: DryRunAction,
}

/// Joins the dry runs with the tree into one outcome per file and the notes. Folders are not
/// counted; an entry the dry run reports as `restored` where the target already has something
/// replaces it and counts as overwritten.
pub fn classify_preview(input: &ClassifyInput<'_>) -> PreviewClassification {
    let shared_inodes = input.tree.shared_inodes();
    let mut out = Classified {
        counts: PreviewCounts::default(),
        builder: ListBuilder::new(input.limit_bytes),
        notes: Vec::new(),
        blocked: Vec::new(),
    };
    let mut items: Vec<(&String, usize, DryRunAction)> = input
        .chosen
        .iter()
        .flat_map(|(item, actions)| actions.iter().enumerate().map(move |(i, a)| (item, i, *a)))
        .collect();
    items.sort();
    for (item, index, action) in items {
        let one = ItemAction {
            item,
            index,
            action,
        };
        classify_item(input, &shared_inodes, &mut out, one);
    }
    if input.foreign_owner {
        out.note(RestoreNoteCode::OwnershipNotRestored);
    }
    // A selection of folders alone counts no file, but restic still creates the folders.
    if input.chosen.is_empty() {
        out.note(RestoreNoteCode::NothingSelectedMatches);
    }
    PreviewClassification {
        counts: out.counts,
        entries: out.builder.finish(),
        blocked: out.blocked,
        notes: RestoreNoteCode::ALL
            .into_iter()
            .filter(|c| out.notes.contains(c))
            .collect(),
    }
}

/// Classifies one action of the dry run with the chosen mode into `out`.
fn classify_item(
    input: &ClassifyInput<'_>,
    shared_inodes: &BTreeSet<u64>,
    out: &mut Classified,
    one: ItemAction<'_>,
) {
    let ItemAction {
        item,
        index,
        action,
    } = one;
    // Below a symbolic link at the target, restic puts a real folder in place of the link
    // and never writes through it: what lies behind the link does not count.
    let found = find_at_target(input.target, item);
    let behind_link = found.behind_link;
    let node = input
        .tree
        .nodes
        .get(item.as_str())
        .and_then(|nodes| nodes.get(index).or(nodes.first()));
    if node.is_some_and(|n| n.above) {
        // Never counted: restic creates it, or keeps the real folder that is there and sets
        // the snapshot's mode and time on it.
        let at = input.target.join(item.trim_start_matches('/'));
        if std::fs::symlink_metadata(&at).is_ok_and(|m| m.is_dir()) {
            out.note(RestoreNoteCode::FolderMetadataReset);
        }
        return;
    }
    let restored = action == DryRunAction::Restored;
    let rank = input.chosen[item][..index]
        .iter()
        .filter(|a| (**a == DryRunAction::Restored) == restored)
        .count();
    let picked = if behind_link {
        None
    } else {
        pick_existing(
            &found.entries,
            item.contains('\u{FFFD}'),
            node.is_some_and(|n| n.is_dir),
            restored,
            rank,
        )
    };
    let at_target = picked.map_or_else(
        || input.target.join(item.trim_start_matches('/')),
        |(p, _)| p.clone(),
    );
    let existing = picked.map(|(_, m)| m.clone());
    if found
        .entries
        .iter()
        .any(|(_, m)| m.file_type().is_symlink())
    {
        out.note(RestoreNoteCode::SymlinkInTarget);
    }
    if node.is_some_and(|n| n.is_dir) {
        // A folder is not counted, unless restic puts it in place of a file or a symbolic
        // link at the target (it does so even with `never`): that entry is overwritten.
        let replaces_file = restored && existing.as_ref().is_some_and(|m| !m.is_dir());
        // restic sets mode and mtime of a folder that exists, even with `never`.
        if existing.as_ref().is_some_and(std::fs::Metadata::is_dir) {
            out.note(RestoreNoteCode::FolderMetadataReset);
        }
        if replaces_file {
            out.push(&at_target, RestoreOutcome::Overwritten, 0);
        }
        return;
    }
    let outcome = file_outcome(input, one, behind_link, existing.is_some());
    let linked_in_snapshot = node
        .and_then(|n| n.inode)
        .is_some_and(|i| shared_inodes.contains(&i));
    // restic cannot put a file where the target has a folder with content: the run fails
    // and gives the folder the file's mode and time. It tries only where the dry run
    // writes the file, or for a file hard-linked in the snapshot (another name links to
    // it). Entries whose names restic shows alike cannot be told apart at the target: any
    // of them that is such a folder counts.
    let tried = action.writes() || linked_in_snapshot;
    if let Some((dir, _)) = found.entries.iter().find(|(p, m)| {
        tried
            && !behind_link
            && m.is_dir()
            && std::fs::read_dir(p).is_ok_and(|mut d| d.next().is_some())
    }) {
        out.blocked.push(dir.to_string_lossy().into_owned());
        return;
    }
    if outcome == RestoreOutcome::Overwritten {
        let linked_at_target = !behind_link
            && found
                .entries
                .iter()
                .any(|(_, m)| m.is_file() && m.nlink() > 1);
        if linked_in_snapshot || linked_at_target {
            out.note(RestoreNoteCode::HardLinksAffected);
        }
    }
    out.push(&at_target, outcome, node.map_or(0, |n| n.size));
}

/// The outcome of a file from the actions of both dry runs.
fn file_outcome(
    input: &ClassifyInput<'_>,
    one: ItemAction<'_>,
    behind_link: bool,
    existing: bool,
) -> RestoreOutcome {
    match one.action {
        // The dry run looks through the link; the run writes into a new, real folder.
        _ if behind_link => RestoreOutcome::New,
        DryRunAction::Restored if existing => RestoreOutcome::Overwritten,
        DryRunAction::Restored => RestoreOutcome::New,
        DryRunAction::Updated => RestoreOutcome::Overwritten,
        DryRunAction::Unchanged if input.overwrite == RestoreOverwrite::Always => {
            RestoreOutcome::Identical
        }
        DryRunAction::Unchanged => match input
            .always
            .and_then(|a| a.get(one.item.as_str()))
            .and_then(|actions| actions.get(one.index))
        {
            Some(a) if a.writes() => RestoreOutcome::Kept,
            _ => RestoreOutcome::Identical,
        },
    }
}

/// The existing entry at the target that belongs to the `rank`-th action of its kind
/// (`restored` or not) for one path. For a plain name that is the one entry. Names restic shows
/// alike (`shown_alike`, U+FFFD) cannot be paired by name: an entry of another type (or a
/// symbolic link) is what a `restored` action replaces, an entry of the same type is what the
/// other actions look at.
fn pick_existing(
    entries: &[(PathBuf, std::fs::Metadata)],
    shown_alike: bool,
    node_is_dir: bool,
    restored: bool,
    rank: usize,
) -> Option<&(PathBuf, std::fs::Metadata)> {
    if !shown_alike {
        return entries.first();
    }
    let replaced = |m: &std::fs::Metadata| m.file_type().is_symlink() || m.is_dir() != node_is_dir;
    entries
        .iter()
        .filter(|(_, m)| replaced(m) == restored)
        .nth(rank)
}

/// What lies at the target for one entry of a dry run.
pub(super) struct AtTarget {
    /// Whether a folder above the entry is a symbolic link at the target.
    pub(super) behind_link: bool,
    /// The existing entries (`lstat`) with that name, sorted by their real name. A name with
    /// U+FFFD matches every real name that restic shows that way, so there can be several.
    pub(super) entries: Vec<(PathBuf, std::fs::Metadata)>,
}

/// The folders above the selection where the target has something else than a real folder: a
/// file, or a symbolic link of any kind. With `--include`, restic follows a link to a folder
/// there and writes into another folder, replaces a link or a file at the folder holding a
/// selected entry, and fails at a file, a dangling link or a link loop further up; the dry run
/// tells none of this apart.
fn blocked_folders_above(tree: &SnapshotTree, target: &Path) -> Vec<String> {
    let mut blocked: Vec<String> = tree
        .nodes
        .iter()
        .filter(|(_, nodes)| nodes.iter().any(|n| n.above))
        .map(|(path, _)| target.join(path.trim_start_matches('/')))
        .filter(|at| std::fs::symlink_metadata(at).is_ok_and(|m| !m.is_dir()))
        .map(|at| at.to_string_lossy().into_owned())
        .collect();
    blocked.sort();
    blocked
}

/// The folders above the selected entries of `plan` (`selection`) where the target has
/// something else than a real folder; see `blocked_folders_above`. Used right before the
/// run, without the walked tree: the selected entries are never below one another, so every
/// folder above one of them is a folder restic creates, not a selected one.
pub fn blocked_above_selection(
    plan: &RestorePlan,
    selection: &[String],
    target: &Path,
) -> Vec<String> {
    let mut tree = SnapshotTree::default();
    let selected = crate::restore::selected_paths(plan, selection);
    for path in selected.as_deref().unwrap_or_default() {
        tree.nodes.entry(path.clone()).or_default().push(TreeNode {
            is_dir: false,
            size: 0,
            inode: None,
            above: false,
        });
    }
    tree.add_folders_above(selected.as_deref());
    blocked_folders_above(&tree, target)
}

/// For the run, without the walked tree: the first selected entry of `selection` that is a
/// FIFO, a socket or a device at `target` (restic would hang opening it). Entries below a
/// selected folder, and a restore of the whole folder, are only checked by the preview.
pub fn special_file_in_selection(
    plan: &RestorePlan,
    selection: &[String],
    target: &Path,
) -> Option<String> {
    use std::os::unix::fs::FileTypeExt;
    crate::restore::selected_paths(plan, selection)?
        .iter()
        .find_map(|path| {
            find_at_target(target, path)
                .entries
                .into_iter()
                .find(|(_, m)| {
                    let t = m.file_type();
                    t.is_fifo() || t.is_socket() || t.is_block_device() || t.is_char_device()
                })
                .map(|(p, _)| p.to_string_lossy().into_owned())
        })
}

/// For the run, without the walked tree: the first of `folders` below `target` that a selected
/// entry of `selection` holds or lies in. A restore of the whole folder is only checked by the
/// preview, which knows what the snapshot has there.
pub fn selection_reaches_folder(
    plan: &RestorePlan,
    selection: &[String],
    target: &Path,
    folders: &[std::path::PathBuf],
) -> Option<String> {
    let selected = crate::restore::selected_paths(plan, selection)?;
    let under = |path: &str, top: &str| {
        path == top
            || path
                .strip_prefix(top)
                .is_some_and(|rest| rest.starts_with('/'))
    };
    target::repositories_below(target, folders)
        .into_iter()
        .find(|folder| {
            selected
                .iter()
                .any(|s| under(folder, s) || under(s, folder))
        })
        .map(|folder| {
            target
                .join(folder.trim_start_matches('/'))
                .to_string_lossy()
                .into_owned()
        })
}

/// Looks up `item` (relative to `target`, starting with `/`) at the target. A segment with
/// U+FFFD is matched against the real names of its folder, shown the way restic shows them.
pub(super) fn find_at_target(target: &Path, item: &str) -> AtTarget {
    let parts: Vec<&str> = item.split('/').filter(|s| !s.is_empty()).collect();
    let mut candidates = vec![target.to_path_buf()];
    for (i, part) in parts.iter().enumerate() {
        let mut next = Vec::new();
        for dir in &candidates {
            if part.contains('\u{FFFD}') {
                let Ok(read) = std::fs::read_dir(dir) else {
                    continue;
                };
                let mut found: Vec<PathBuf> = read
                    .flatten()
                    .filter(|e| e.file_name().to_string_lossy() == *part)
                    .map(|e| e.path())
                    .collect();
                found.sort();
                next.extend(found);
            } else {
                let path = dir.join(part);
                if std::fs::symlink_metadata(&path).is_ok() {
                    next.push(path);
                }
            }
        }
        let last = i + 1 == parts.len();
        if !last
            && next
                .iter()
                .any(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()))
        {
            return AtTarget {
                behind_link: true,
                entries: Vec::new(),
            };
        }
        candidates = next;
    }
    AtTarget {
        behind_link: false,
        entries: candidates
            .into_iter()
            .filter_map(|p| std::fs::symlink_metadata(&p).ok().map(|m| (p, m)))
            .collect(),
    }
}

/// Whether the restore of `selection` with `plan` into the resolved `target` would write into
/// one of `folders` below it (the repository of a local destination, Kestic's own folders):
/// only entries of the selection count, so a snapshot without such a folder, or a selection
/// outside it, restores as usual.
pub fn writes_into_folders(
    tree: &SnapshotTree,
    plan: &RestorePlan,
    selection: &[String],
    target: &Path,
    folders: &[std::path::PathBuf],
) -> bool {
    let selected = crate::restore::selected_paths(plan, selection);
    target::repositories_below(target, folders)
        .iter()
        .any(|repo| tree.writes_below(selected.as_deref(), repo))
}

/// Mount points below `target` from `mountinfo` that the restore of `selection` with `plan`
/// would write into, sorted and deduplicated.
pub fn mounts_written_into(
    tree: &SnapshotTree,
    plan: &RestorePlan,
    selection: &[String],
    target: &Path,
    mountinfo: &str,
) -> Vec<String> {
    let selected = crate::restore::selected_paths(plan, selection);
    let resolved_target = std::fs::canonicalize(target)
        .unwrap_or_else(|_| crate::mount::normalize_lexical_path(target));
    crate::mount::mounts_below_resolved(&resolved_target, mountinfo)
        .into_iter()
        .filter(|mp| {
            let Ok(rest) = mp.strip_prefix(&resolved_target) else {
                return false;
            };
            let rel = format!("/{}", rest.to_string_lossy());
            tree.writes_below(selected.as_deref(), &rel)
        })
        .map(|mp| mp.to_string_lossy().into_owned())
        .collect()
}

/// Walks what the restore of `plan` writes (`restic ls --json --recursive --no-lock`): the
/// selected entries of `selection` with everything below them, or the restored folder when the
/// whole folder is restored. Nothing else of the snapshot is read or held.
pub fn walk_folder(
    access: &SnapshotListAccess<'_>,
    plan: &RestorePlan,
    selection: &[String],
    cancel: Option<&CancelHandle>,
    limit_bytes: u64,
) -> Result<SnapshotTree, BackupRunError> {
    let args = walk_args(plan, selection);
    let mut collector = SnapshotTree::collector(&plan.folder, limit_bytes);
    let res = run_streaming(access, args, cancel, &mut |line| collector.push_line(line))?;
    check_command_succeeded(&res)?;
    let mut tree = collector.finish();
    if !tree.too_large {
        tree.add_folders_above(crate::restore::selected_paths(plan, selection).as_deref());
    }
    Ok(tree)
}

/// The arguments of the `restic ls` that walks what the restore of `plan` writes.
pub(crate) fn walk_args(plan: &RestorePlan, selection: &[String]) -> Vec<String> {
    let paths = walk_paths(plan, selection);
    walk_args_raw(plan.snapshot_id.as_str(), &paths)
}

pub(crate) fn walk_args_raw(snapshot_id: &str, paths: &[String]) -> Vec<String> {
    let mut args = vec![
        "ls".to_string(),
        "--no-lock".to_string(),
        "--recursive".to_string(),
        snapshot_id.to_string(),
    ];
    args.extend(paths.iter().cloned());
    args
}

/// The paths `restic ls` lists for the walk of `plan`: the selected entries when the plan
/// restores only them (`--include`), otherwise its folder.
fn walk_paths(plan: &RestorePlan, selection: &[String]) -> Vec<String> {
    if plan.includes.is_empty() || selection.is_empty() {
        vec![plan.folder.clone()]
    } else {
        selection.to_vec()
    }
}

/// One dry run of `plan` into `target` with `overwrite` (`--dry-run --no-lock -vv`); `None`
/// when what it reports would hold more than `limit_bytes`.
fn dry_run(
    access: &SnapshotListAccess<'_>,
    plan: &RestorePlan,
    target: &Path,
    overwrite: RestoreOverwrite,
    cancel: Option<&CancelHandle>,
    limit_bytes: u64,
) -> Result<Option<(DryRunActions, u64)>, BackupRunError> {
    let args = restore_args(plan, target, overwrite, RestoreCall::DryRun);
    let mut actions = DryRunActions::new();
    let mut held: u64 = 0;
    let mut too_large = false;
    let res = run_streaming(access, args, cancel, &mut |line| {
        if too_large {
            return;
        }
        if let RestoreLine::Item(item) = parse_restore_line(line) {
            held += item.item.len() as u64 + ENTRY_OVERHEAD_BYTES;
            if held > limit_bytes {
                too_large = true;
                actions = DryRunActions::new();
                return;
            }
            actions
                .entry(item.item)
                .or_default()
                .push(DryRunAction::parse(&item.action));
        }
    })?;
    if too_large {
        // A dry run that failed says why, not that its list grew too large.
        if below_replaced_files(&res).is_none() {
            check_restore_succeeded(&res, plan)?;
        }
        return Ok(None);
    }
    // Where the target has a file and the snapshot a folder with content, the dry run cannot
    // look below the file and fails («not a directory»); the run itself puts the folder in
    // place of the file, so the entries below it are new.
    if let Some(items) = below_replaced_files(&res) {
        for item in items {
            actions.insert(item, vec![DryRunAction::Restored]);
        }
        return Ok(Some((actions, held)));
    }
    check_restore_succeeded(&res, plan)?;
    Ok(Some((actions, held)))
}

/// The items of a dry run that failed only because entries lie below a file at the target.
fn below_replaced_files(res: &crate::restic::ResticExecutionResult) -> Option<Vec<String>> {
    if res.exit_code != 1 || res.errors.is_empty() {
        return None;
    }
    let error_lines: Vec<&String> = res
        .log_lines
        .iter()
        .filter(|l| l.contains("\"message_type\":\"error\""))
        .collect();
    // The error text (`error.message`) ends with the cause; the path in front of it and the
    // item may contain anything.
    let cause_is_not_a_directory = |line: &str| {
        serde_json::from_str::<serde_json::Value>(line).is_ok_and(|v| {
            v["error"]["message"]
                .as_str()
                .is_some_and(|m| m.trim_end().ends_with(": not a directory"))
        })
    };
    let only_these = error_lines.len() == res.errors.len()
        && error_lines.iter().all(|l| cause_is_not_a_directory(l));
    if !only_these {
        return None;
    }
    res.errors.iter().map(|e| e.item.clone()).collect()
}

/// The first entry at `target` that is a FIFO, a socket or a device where the snapshot tree
/// has a file.
fn special_file_at_target(tree: &SnapshotTree, target: &Path) -> Option<String> {
    use std::os::unix::fs::FileTypeExt;
    let mut files: Vec<&String> = tree
        .nodes
        .iter()
        .filter(|(_, nodes)| nodes.iter().any(|n| !n.is_dir && !n.above))
        .map(|(path, _)| path)
        .collect();
    files.sort();
    files.into_iter().find_map(|path| {
        find_at_target(target, path)
            .entries
            .into_iter()
            .find(|(_, m)| {
                let t = m.file_type();
                t.is_fifo() || t.is_socket() || t.is_block_device() || t.is_char_device()
            })
            .map(|(p, _)| p.to_string_lossy().into_owned())
    })
}

/// What the dry runs of a preview need.
pub struct PreviewRun<'a> {
    pub plan: &'a RestorePlan,
    /// The restored folder from [`walk_folder`].
    pub tree: &'a SnapshotTree,
    /// The checked target folder.
    pub target: &'a Path,
    pub overwrite: RestoreOverwrite,
    /// Whether the snapshot belongs to another user than the one restoring.
    pub foreign_owner: bool,
    pub limit_bytes: u64,
}

/// Runs the dry runs of a preview and classifies them.
pub fn execute_preview(
    access: &SnapshotListAccess<'_>,
    run: &PreviewRun<'_>,
    cancel: Option<&CancelHandle>,
) -> Result<PreviewClassification, BackupRunError> {
    let PreviewRun {
        plan,
        tree,
        target,
        overwrite,
        foreign_owner,
        limit_bytes,
    } = *run;
    // Checked before any dry run: a link loop there makes the dry run itself fail.
    if let Some(first) = blocked_folders_above(tree, target).first() {
        return Err(BackupRunError::InvalidTarget {
            path: first.clone(),
            reason: "not a real folder where restic needs one above the selection".to_string(),
        });
    }
    // restic hangs opening a FIFO, socket or device where it writes a file, and SIGTERM does
    // not stop it there: such a target is refused before any dry run.
    if let Some(path) = special_file_at_target(tree, target) {
        return Err(BackupRunError::InvalidTarget {
            path,
            reason: "a FIFO, socket or device where the snapshot has a file".to_string(),
        });
    }
    // The walk and both dry runs together hold at most the limit of one query; beyond it the
    // preview stops with a list that is too large instead of growing without bound.
    let files = tree.files;
    if tree.too_large {
        return Ok(PreviewClassification::too_large(files));
    }
    let budget = limit_bytes.saturating_sub(tree.held_bytes);
    let Some((chosen, held)) = dry_run(access, plan, target, overwrite, cancel, budget)? else {
        return Ok(PreviewClassification::too_large(files));
    };
    let always = if overwrite == RestoreOverwrite::Always {
        None
    } else {
        let budget = budget.saturating_sub(held);
        let always = dry_run(
            access,
            plan,
            target,
            RestoreOverwrite::Always,
            cancel,
            budget,
        )?;
        let Some((always, _)) = always else {
            return Ok(PreviewClassification::too_large(files));
        };
        Some(always)
    };
    let classification = classify_preview(&ClassifyInput {
        tree,
        chosen: &chosen,
        always: always.as_ref(),
        overwrite,
        target,
        foreign_owner,
        limit_bytes,
    });
    // Such a target would fail and lose its folder's mode: the restore is refused up front.
    if let Some(first) = classification.blocked.first() {
        return Err(BackupRunError::InvalidTarget {
            path: first.clone(),
            reason: "a folder with content where the snapshot has a file".to_string(),
        });
    }
    Ok(classification)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::SnapshotId;
    use std::os::unix::fs::symlink;

    fn snap_id() -> SnapshotId {
        SnapshotId::parse("abc12345").expect("snapshot id")
    }

    fn tree(paths: &[&str]) -> SnapshotTree {
        let mut tree = SnapshotTree::default();
        for p in paths {
            tree.nodes
                .entry((*p).to_string())
                .or_default()
                .push(TreeNode {
                    is_dir: false,
                    size: 0,
                    inode: None,
                    above: false,
                });
        }
        tree
    }

    #[test]
    fn walk_reads_only_the_selected_entries() {
        let plan = |folder: &str, includes: &[&str]| RestorePlan {
            snapshot_id: snap_id(),
            folder: folder.to_string(),
            includes: includes.iter().map(|i| (*i).to_string()).collect(),
        };
        let sel = ["/h/u/a.txt".to_string(), "/h/u/docs".to_string()];
        assert_eq!(
            walk_paths(
                &plan("/h/u", &["--include=/a.txt", "--include=/docs"]),
                &sel
            ),
            sel.to_vec(),
            "the selected entries, not their common folder"
        );
        assert_eq!(
            walk_paths(&plan("/h/u/docs", &[]), &["/h/u/docs".to_string()]),
            vec!["/h/u/docs".to_string()],
            "a selected folder restored as a whole"
        );
        assert_eq!(
            walk_paths(&plan("/h/u", &[]), &[]),
            vec!["/h/u".to_string()],
            "nothing selected: the whole folder"
        );
    }

    #[test]
    fn folders_above_selected_entries_are_folders() {
        let mut t = tree(&["/a.txt", "/docs/deep/y.txt"]);
        t.add_folders_above(Some(&[
            "/a.txt".to_string(),
            "/docs/deep/y.txt".to_string(),
        ]));
        let is_dir = |p: &str| t.nodes.get(p).map(|n| n[0].is_dir);
        assert_eq!(is_dir("/docs"), Some(true), "the folder in between");
        assert_eq!(
            is_dir("/docs/deep"),
            Some(true),
            "the folder holding the file"
        );
        assert_eq!(
            is_dir("/docs/deep/y.txt"),
            Some(false),
            "the file stays a file"
        );
        assert_eq!(is_dir("/a.txt"), Some(false), "a file at the top");
        assert_eq!(t.nodes.len(), 4, "nothing else is added");
    }

    /// restic creates no folder for a selected entry the snapshot lacks (checked with 0.18.0
    /// and 0.20.0: `--include` of a missing path leaves a link at its parent alone), so the
    /// preview does not check folders above it.
    #[test]
    fn folders_above_a_missing_entry_are_not_checked() {
        let selected = ["/docs/deep/y.txt".to_string(), "/docs/ghost/q".to_string()];
        let mut t = tree(&["/docs/deep/y.txt"]);
        t.add_folders_above(Some(&selected));
        assert!(t.nodes.contains_key("/docs/deep"), "above a found entry");
        assert!(
            !t.nodes.contains_key("/docs/ghost"),
            "nothing above the missing entry"
        );
        assert!(
            !t.writes_below(Some(&selected), "/docs/ghost"),
            "no write below a repository there"
        );
    }

    /// Right before the run: a protected folder below the target counts when a selected entry
    /// holds it or lies in it; one beside the selection and a restore of the whole folder do not.
    #[test]
    fn selection_reaching_a_folder_below_the_target() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let t = std::fs::canonicalize(tmp.path()).expect("canonical");
        std::fs::create_dir_all(t.join("a/repo")).expect("mkdir");
        let folders = [t.join("a/repo")];
        let plan = |includes: &[&str]| RestorePlan {
            snapshot_id: snap_id(),
            folder: "/s".to_string(),
            includes: includes.iter().map(|i| format!("--include={i}")).collect(),
        };
        let reaches = |sel: &[&str]| {
            let selection: Vec<String> = sel.iter().map(|e| format!("/s{e}")).collect();
            selection_reaches_folder(&plan(sel), &selection, &t, &folders)
        };
        let repo = t.join("a/repo").to_string_lossy().into_owned();
        assert_eq!(
            reaches(&["/a"]),
            Some(repo.clone()),
            "a selected folder holds it"
        );
        assert_eq!(
            reaches(&["/a/repo/x"]),
            Some(repo),
            "a selected entry lies in it"
        );
        assert_eq!(reaches(&["/b"]), None, "beside the selection");
        assert_eq!(
            selection_reaches_folder(&plan(&[]), &[], &t, &folders),
            None,
            "the whole folder is left to the preview"
        );
    }

    #[test]
    fn folders_above_the_selection_must_be_real_folders() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let t = tmp.path();
        std::fs::create_dir_all(t.join("real/sub")).expect("real folders");
        std::fs::write(t.join("file"), "x").expect("file");
        std::fs::create_dir(t.join("other")).expect("other");
        symlink(t.join("other"), t.join("link")).expect("link");
        symlink(t.join("nowhere"), t.join("dangling")).expect("dangling");
        let plan = RestorePlan {
            snapshot_id: snap_id(),
            folder: "/s".to_string(),
            includes: vec!["--include=/x".to_string(), "--include=/y".to_string()],
        };
        let blocked = |entries: &[&str]| {
            let selection: Vec<String> = entries.iter().map(|e| format!("/s{e}")).collect();
            blocked_above_selection(&plan, &selection, t)
        };
        let at = |p: &str| vec![t.join(p).to_string_lossy().into_owned()];
        assert!(blocked(&["/a", "/real/sub/f"]).is_empty(), "real folders");
        assert!(
            blocked(&["/a", "/missing/f"]).is_empty(),
            "a folder restic creates"
        );
        assert_eq!(blocked(&["/a", "/file/f"]), at("file"), "a file");
        assert_eq!(
            blocked(&["/a", "/link/f"]),
            at("link"),
            "a link to a folder"
        );
        assert_eq!(
            blocked(&["/a", "/dangling/f"]),
            at("dangling"),
            "a dangling link"
        );
    }

    #[test]
    fn only_selected_entries_below_a_folder_count() {
        let t = tree(&["/a.txt", "/vault", "/vault/config", "/vaulty/x"]);
        assert!(t.writes_below(None, "/vault"), "everything selected");
        let outside = ["/a.txt".to_string(), "/vaulty".to_string()];
        assert!(
            !t.writes_below(Some(&outside), "/vault"),
            "selection outside"
        );
        let inside = ["/vault/config".to_string()];
        assert!(t.writes_below(Some(&inside), "/vault"), "entry inside");
        assert!(
            !tree(&["/a.txt"]).writes_below(None, "/vault"),
            "no entries there"
        );
    }

    /// AC-M6-59-1: restoring to the original location with a mount below a restored path
    /// (fixed mountinfo) (a) lists that mount and (b) does not list mounts outside the restored
    /// paths.
    #[test]
    fn ac_m6_59_1_preview_lists_mounts_written_into_only() {
        let t = tree(&[
            "/Documents",
            "/Documents/a.txt",
            "/NAS",
            "/NAS/photo.jpg",
            "/Photos",
            "/Photos/vacation.jpg",
        ]);
        let plan = RestorePlan {
            snapshot_id: snap_id(),
            folder: "/home/user".to_string(),
            includes: vec![
                "--include=/Documents".to_string(),
                "--include=/NAS".to_string(),
            ],
        };
        let selection = vec![
            "/home/user/Documents".to_string(),
            "/home/user/NAS".to_string(),
        ];
        let mountinfo = "\
25 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw
26 25 259:3 / /home/user rw,relatime shared:2 - ext4 /dev/nvme0n1p3 rw
101 26 0:45 / /home/user/NAS rw,relatime - nfs4 nas:/share rw
102 26 0:46 / /home/user/Photos/External rw,relatime - ext4 /dev/sdb1 rw
103 26 0:47 / /home/user/EmptyMount rw,relatime - ext4 /dev/sdc1 rw
104 25 8:17 / /media/usb rw,relatime - ext4 /dev/sdd1 rw
";
        let mounts = mounts_written_into(&t, &plan, &selection, Path::new("/home/user"), mountinfo);
        assert!(
            mounts.contains(&"/home/user/NAS".to_string()),
            "(a) lists the mount below the restored path: {mounts:?}"
        );
        assert!(
            !mounts.contains(&"/home/user/Photos/External".to_string())
                && !mounts.contains(&"/home/user/EmptyMount".to_string())
                && !mounts.contains(&"/media/usb".to_string())
                && !mounts.contains(&"/home/user".to_string())
                && !mounts.contains(&"/".to_string()),
            "(b) does not list mounts outside the restored paths: {mounts:?}"
        );
        assert_eq!(mounts.len(), 1, "(b) no extra mounts listed: {mounts:?}");
    }
}
