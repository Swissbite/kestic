---
title: Restore files
description: Browse snapshots, compare versions, search by filename, preview overwrites, restore safely, and delete snapshots.
section: guides
order: 21
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Kestic lets you recover a single accidentally deleted file, an older version of a folder, or an entire backup — without putting your current files at risk.

## Quick recipes: what to click

- **Recover one deleted file:** Open **Restore** → select your backup → use **Search** (or click a snapshot from *before* the file was deleted) → select the file → click **Restore…** → keep the default **Into a new folder** → click **Restore Now** → click **Open Folder**.
- **Recover an older version of a folder:** Open **Restore** → select your backup → pick the date you want → browse to and select the folder → click **Restore…** → restore **Into a new folder** first so you can inspect the files in Dolphin safely before replacing anything.

## Browse, compare, or search snapshots

1. Open **Restore** from the navigation bar (or open a backup and jump to its snapshots).
2. Choose a backup to see its snapshots ordered by date and time.
   - **Browse:** Select a snapshot to explore its folder tree and pick specific files or folders.
   - **Compare:** Select two snapshots and click **Compare** (`restic diff`) to see which files were added, modified, or removed between those two points in time.
   - **Search:** Use **Search** to locate a file by filename or path pattern across snapshots when you are not sure which date still had it.
3. Click **Restore…** once you have selected the files or folders (or the entire snapshot) you want to recover.

## Choose where to restore

Kestic offers two restore targets under **Where to:**:

- **Into a new folder (default and safest):** Kestic creates a fresh folder such as `~/Restored/<BackupName> <YYYY-MM-DD HH-MM>` and restores your files there. **None of your existing files can be overwritten** with this default choice — you can inspect the restored files in Dolphin and copy back only what you need.
- **To the original location (or an existing non-empty folder via Choose…):** Restores files directly into their original paths. If a snapshot came from another computer with a different username, Kestic automatically maps that user's home folder to your current home folder (`$HOME`).
  - For safety, Kestic refuses to restore into any configured Kestic repository, into Kestic's own settings/history folder, or onto network folders (such as `smb://`).

## Preview and overwrite modes

Whenever you restore **To the original location** or choose an existing non-empty folder, Kestic **always** runs a safe **Preview** (`restic restore --dry-run`) before touching a single file.

Choose how Kestic should handle files that already exist under **Existing files:** (default: **Never overwrite**):

| Mode | What happens if a file already exists at the target |
| --- | --- |
| **Never overwrite** (default) | Existing files are kept as they are; only missing files are restored. |
| **If older** | Overwrites an existing file only if the snapshot version is newer. |
| **If changed** | Overwrites an existing file if its content or metadata differs from the snapshot. |
| **Always** | Overwrites every matching existing file with the version from the snapshot. |

The preview shows counts and a filterable **List** of files grouped into **New**, **Overwritten**, **Not overwritten**, and **Unchanged**. If any file would be overwritten, Kestic displays a clear warning, defaults keyboard focus to **Cancel**, and changes the confirm button from **Restore Now** to **Overwrite and Restore**.

## Follow progress and open your restored files

While a restore is running — and once it finishes — Kestic shows both progress and the exact target folder in three places:

1. **Top window restore banner:** Displays live progress, the target folder path, a **Cancel** button while running, and an **Open Folder** button as soon as the restore completes.
2. **KDE Plasma Progress view:** Shows the active restore and target folder in Plasma's notification area (including Plasma's cancel button).
3. **History → Run Details:** The **Result** tab records the target folder, backup, destination, and outcome even while the restore is still in progress.

## Other snapshots (unassigned)

If a destination contains snapshots created outside Kestic (for example with `restic` directly) or snapshots whose backup is no longer configured on this computer, Kestic lists them under **Other snapshots**. You can browse, search, compare, and restore from them freely; Kestic never modifies or retags them unless you explicitly adopt a backup.

## Delete snapshots permanently

Automatic [Retention](./schedule-and-retention.md#retention) normally handles removing old snapshots. If you ever need to remove specific snapshots manually (for example, to remove an accidental huge recording):

1. Open **Restore**, select your backup, and either click **Delete…** in the toolbar to select multiple snapshots or choose **Delete Snapshot…** from a single snapshot's menu.
2. Kestic runs a preview (**Calculating space to be freed…**) showing the exact snapshots that will be removed, the **Estimated space freed**, a clear warning if this would delete **all** remaining snapshots of that backup, and a **Show Command** button.
3. Confirm with **Delete Permanently** (default focus stays on **Cancel**). Kestic executes `restic forget` followed by `restic prune` to erase the selected snapshots and reclaim storage.

Deleting a snapshot never breaks any remaining snapshots — any data chunks still referenced by other snapshots are kept intact.

> **Removing a backup vs. deleting snapshots:** Choosing **Remove from Kestic…** on a backup only removes it from Kestic's configuration — your snapshots stay safe in the repository. **Delete Permanently** in Restore actually erases snapshot data from the repository and cannot be undone.

For advanced command-line restore options (such as mounting a repository with FUSE via `restic mount`), see the [official restic restore documentation](https://restic.readthedocs.io/en/stable/050_restore.html) and [Copy Shell Environment](./new-computer.md#terminal-use-alongside-kestic).
