---
title: Delete snapshots
description: Permanently delete specific snapshots and free up storage space while keeping remaining backups safe.
section: guides
order: 26
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

In normal use, automatic [Retention](./schedule-and-retention.md#retention) removes older snapshots on its own. Use manual snapshot deletion when you want to erase specific snapshots immediately — for example after accidentally backing up a huge video recording or temporary disk image.

> **Need to stop backing up without erasing stored data?** See [What is the difference between removing a backup and deleting snapshots?](../faq.md#what-is-the-difference-between-removing-a-backup-and-deleting-snapshots).

## Delete specific snapshots in Kestic

1. Open **Snapshots** and select your backup.
2. Choose what to delete:
   - **One snapshot:** Open that snapshot's menu and choose **Delete Snapshot…**.
   - **Multiple snapshots:** Click **Delete…** in the toolbar, select the snapshots you want to remove (on the same destination), and continue.
3. Wait while Kestic runs a preview (**Calculating space to be freed…**). The confirmation dialog shows:
   - the exact snapshot(s) that will be removed,
   - the **Estimated space freed**,
   - a clear warning if this would delete **all** remaining snapshots of that backup, and
   - a **Show Command** button so you can inspect the exact `restic` commands first.
4. Click **Delete Permanently** to confirm (**Cancel** is highlighted by default so you cannot confirm by accident).

Behind the scenes, Kestic removes the selected snapshot(s) (`restic forget`) and cleans up the leftover data (`restic prune`) to free up storage space on your destination.

Deleting a snapshot never breaks any other snapshot — `restic` keeps every data block still needed by remaining snapshots.

## Which snapshots Kestic can delete

By default, Kestic only deletes data snapshots created or taken over by Kestic for a backup configured on **this** computer (tagged `kestic:<backup-id>`), keeping unassigned snapshots, foreign-computer backups, and metadata snapshots (`kestic-meta:*`) untouched.

When you want Kestic to clean up those other snapshots on a destination:

- **Automatic unassigned retention:** Open **Destinations → `<Destination>` → Edit maintenance schedule**, turn on **Automatic retention:** (*Also clean up unassigned snapshots*) under **Unassigned Snapshots**, pick a retention rule, and optionally filter by tag.
- **Guided foreign-snapshot cleanup:** Open the destination's **Clean up foreign snapshots** dialog, select foreign Kestic backups or orphaned metadata snapshots, click **Preview** to review the space freed (`restic forget --dry-run`), and confirm with **Delete Foreign Snapshots**.

To delete a single unassigned or external snapshot manually from a terminal, use [Copy Shell Environment](./new-computer.md#terminal-use-alongside-kestic) and run:

```bash
restic forget <snapshot-id> --prune
```
