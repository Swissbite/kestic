---
title: Restore files
description: Browse snapshots, compare versions, search by filename, preview changes, and restore safely.
section: guides
order: 21
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Kestic lets you inspect any snapshot and restore individual files, folders, or an entire backup without risking accidental overwrites.

## Browse or search snapshots

1. Open **Restore** from the navigation bar (or select a backup and open its snapshots).
2. Pick the snapshot you want by date and time.
   - To see what changed between two points in time, select two snapshots and click **Compare**.
   - To find a file across snapshots, use **Search** by filename or path pattern.
3. Select the files or folders you want to recover and click **Restore…**.

## Choose a target folder

- **New folder (default):** Kestic creates a fresh folder (for example `~/Restored/<name>-<timestamp>`) and restores into it. Your existing files remain untouched.
- **Original location or non-empty folder:** Because restoring into an existing folder can overwrite files, Kestic always runs a **Preview** (`restore --dry-run`) first.

## Preview before overwriting

When restoring into an existing folder, Kestic shows a summary of:

- **New** files that will be created,
- **Overwritten** files that differ from the snapshot,
- **Unchanged** files, and
- files that would **not be overwritten** depending on your chosen overwrite mode.

Review the preview carefully before confirming **Restore**.

## Unassigned snapshots

If a repository contains snapshots created outside Kestic or without a matching backup in your configuration, Kestic lists them under **Unassigned** so you can still browse and restore them.
