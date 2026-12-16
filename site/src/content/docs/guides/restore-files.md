---
title: Restore files
description: Browse snapshots, compare versions, search by filename, preview overwrites, and restore files safely.
section: guides
order: 21
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Kestic lets you recover a single accidentally deleted file, an older version of a folder, or an entire backup — without putting your current files at risk.

## Quick recipes: what to click

- **Recover one deleted file:** Open **Snapshots** → select your backup → use **Search** (or click a snapshot from *before* the file was deleted) → select the file → click **Restore…** → keep the default **Into a new folder** → click **Restore Now** → click **Open Folder**.
- **Recover an older version of a folder:** Open **Snapshots** → select your backup → pick the date you want → browse to and select the folder → click **Restore…** → restore **Into a new folder** first so you can inspect the files in Dolphin safely before replacing anything.

## Browse, compare, or search snapshots

1. Open **Snapshots** from the navigation bar (or open a backup and jump to its snapshots).
2. Choose a backup to see its snapshots ordered by date and time.
   - **Browse:** Select a snapshot to look through its folders and pick specific files or folders.
   - **Compare:** Select two snapshots and click **Compare** (`restic diff`) to see which files were added, modified, or removed between those two points in time.
   - **Search:** Use **Search** to find a file by name or folder path (for example `*.pdf`) across snapshots when you are not sure which date still had it.
3. Click **Restore…** once you have selected the files or folders (or the entire snapshot) you want to recover.

## Choose where to restore

Kestic offers two restore targets under **Where to:**:

- **Into a new folder (default and safest):** Kestic creates a fresh `Restored` folder inside your home folder (for example `~/Restored/<BackupName> <YYYY-MM-DD HH-MM>`) and restores your files there. **None of your existing files can be overwritten** with this default choice — you can inspect the restored files in Dolphin and copy back only what you need.
- **To the original location (or an existing non-empty folder via Choose…):** Puts files directly back where they originally lived. If a snapshot came from another computer with a different username, Kestic automatically adjusts paths from the old user's home folder to your current home folder.
  - For safety, Kestic refuses to restore into any configured Kestic repository, into Kestic's own settings/history folder, or directly onto network shares (such as `smb://` Windows/NAS folders).

## Preview and overwrite modes

Whenever you restore **To the original location** or choose an existing non-empty folder, Kestic **always** runs a safe **Preview** (a test run via `restic restore --dry-run`) before touching a single file.

Choose how Kestic should handle files that already exist under **Existing files:** (default: **Never overwrite**):

| Mode | What happens if a file already exists at the target |
| --- | --- |
| **Never overwrite** (default) | Existing files are kept as they are; only missing files are restored. |
| **If older** | Overwrites an existing file only if the snapshot version is newer. |
| **If changed** | Overwrites an existing file if its content or file details (such as modification date or permissions) differ from the snapshot. |
| **Always** | Overwrites every matching existing file with the version from the snapshot. |

The preview shows counts and a filterable **List** of files grouped into **New**, **Overwritten**, **Not overwritten**, and **Unchanged**. If any file would be overwritten, Kestic shows a clear warning, highlights **Cancel** by default (so pressing Enter by mistake will not overwrite anything), and changes the confirm button from **Restore Now** to **Overwrite and Restore**.

## Follow progress and open your restored files

While a restore is running — and once it finishes — Kestic shows both progress and the exact target folder in three places:

1. **Top window restore banner:** Displays live progress, the target folder path, a **Cancel** button while running, and an **Open Folder** button as soon as the restore completes.
2. **KDE Plasma Progress view:** Shows the active restore and target folder in Plasma's notification area (including Plasma's cancel button).
3. **History → Run Details:** The **Result** tab records the target folder, backup, destination, and outcome even while the restore is still in progress.

## Mount a snapshot as a folder (Dolphin)

When you want to inspect or copy files directly in **Dolphin** without restoring an entire folder first, you can mount a snapshot's destination read-only via `restic mount` (requires `fuse3`):

1. Open **Snapshots**, pick a snapshot (or open a snapshot to browse it), and choose **Mount as Folder…** from the snapshot menu or browse toolbar.
2. Once mounted, click **Open Folder** in the mount banner or **Open in Folder** in the snapshot toolbar or menu to open the snapshot folder read-only in Dolphin.
3. Click **Unmount** in the mount banner or System Tray when you are done. If Dolphin or a terminal still has a file or folder open inside the mount, Kestic asks whether to **Force Unmount**.

## Other snapshots (unassigned)

If a destination contains snapshots created outside Kestic (for example with `restic` directly) or snapshots whose backup is no longer configured on this computer, Kestic lists them under **Other snapshots**. You can browse, mount, search, compare, and restore from them freely; Kestic keeps them read-only unless you explicitly enable unassigned retention or use guided cleanup.

For advanced command-line options, see the [official restic restore documentation](https://restic.readthedocs.io/en/stable/050_restore.html) and [Copy Shell Environment](./new-computer.md#terminal-use-alongside-kestic).
