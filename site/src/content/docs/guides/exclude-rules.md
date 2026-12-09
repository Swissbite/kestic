---
title: Exclude rules
description: Default excludes, built-in templates, custom glob patterns, and how ! exceptions work in restic.
section: guides
order: 24
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

**Exclude rules** keep your backups fast, lean, and free of temporary clutter by skipping files you do not need to recover (such as caches, trash, or build outputs).

## Default exclude rules

When you create a new backup, Kestic starts with sensible defaults so you do not have to configure everything from scratch:

- **`$HOME/.cache`** — application and browser caches.
- **Your Downloads folder** (detected from your desktop folders / `XDG_DOWNLOAD_DIR`, typically `$HOME/Downloads`).
- **Cache folders (`--exclude-caches`)** — any folder containing a standard `CACHEDIR.TAG` marker file that apps place inside cache directories.
- **Trash folders** — `$HOME/.local/share/Trash` and `**/.Trash-*`.
- **Only this file system (`--one-file-system`)** — prevents crossing into external drives, network shares, or special system mounts located inside your source folder.
- **Own local repository (automatic)** — if a local destination repository sits inside a backup source, Kestic automatically excludes it last so a backup can never back up itself.

> **Note about Downloads:** Your **Downloads** folder is skipped by default. If you keep important invoices, documents, or photos in Downloads, remove it from **Exclude These Folders** during setup or anytime under **Backup → Exclude Rules**.

You can remove or customize any of the user-configurable defaults at any time under **Backup → Exclude Rules**.

## Folders and built-in templates

Without enabling Expert Mode, **Backup → Exclude Rules** gives you straightforward controls organized into **Exclude These Folders** and **Templates**:

- **Exclude These Folders (`Add Folder…`):** Pick specific folders to skip (paths inside your home folder are stored as `$HOME/...`).
- **Templates:**
  - **Exclude cache folders (with `CACHEDIR.TAG`)** (`--exclude-caches`): skips cache folders marked with `CACHEDIR.TAG`.
  - **Only this file system** (`--one-file-system`): skips other drives and mounts underneath a source folder.
  - **Exclude trash folders:** skips desktop trash directories.
  - **Exclude files larger than** (`--exclude-larger-than`): skips individual files larger than a chosen limit (in `KB`, `MB`, `GB`, or `TB`).
- **Preview…:** estimates how many files and how much space your current (even unsaved) rules cover before running a backup.

## Expert rules and concrete pattern examples

Enabling **Expert Mode** (**Configure Kestic…** or **Enable Expert Mode…**) unlocks the full restic pattern editor inside **Exclude Rules**:

- **Expert Rules (one pattern per line):** supports glob wildcards (`*`, `?`), recursive `**`, `$VAR` expansion, and `!` exceptions (glob patterns, not regular expressions).
- **Ignore upper/lower case (`--iexclude`)** *(passed to restic via `--iexclude-file`)*: makes all folder and pattern exclude rules case-insensitive.
- **Exclude folders with marker file (`--exclude-if-present`):** comma-separated filenames (for example `.nobackup, .restic-exclude`) that cause any folder containing that file to be skipped.
- **Test Path…:** checks a sample path against your folder and pattern rules immediately *(note: **Test Path…** evaluates path patterns only — it does not inspect marker files, `CACHEDIR.TAG`, file size limits, or mount boundaries on disk)*.

**Common pattern examples:**

```text
# Skip build outputs and dependency folders anywhere under the source
**/node_modules
**/target
**/.venv

# Skip temporary files and virtual machine disk images
*.tmp
*.swp
$HOME/VMs/*.qcow2

# Skip everything in a folder, except one specific subfolder
$HOME/Downloads/*
!$HOME/Downloads/Receipts
```

## Important: the `!` negation trap

> **Warning: `!` cannot re-include files inside an already excluded parent folder.**
>
> When `restic` sees a rule that excludes an entire directory, it stops descending into that directory completely. Any later `!` exception pointing inside that directory has **no effect**.

**Does NOT work** (because `$HOME/Downloads` excludes the folder itself, so restic never looks inside):

```text
$HOME/Downloads
!$HOME/Downloads/important.pdf
```

**Works instead** (add `/*` to exclude the *contents* of the folder so restic still checks exceptions inside it — and if `$HOME/Downloads` is still listed under **Exclude These Folders**, remove it there too):

```text
$HOME/Downloads/*
!$HOME/Downloads/important.pdf
```

If you write a shadowed `!` rule in Kestic's **Expert Rules** editor (or if a folder rule in **Exclude These Folders** shadows it), Kestic flags the line live with a warning and offers a one-click fix (for example `Use '$HOME/Downloads/*'`).

For full pattern syntax and edge cases, see the [official restic excluding-files documentation](https://restic.readthedocs.io/en/stable/040_backup.html#excluding-files).
