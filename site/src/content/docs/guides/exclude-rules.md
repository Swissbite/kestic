---
title: Exclude rules
description: Default excluded folders, built-in templates, optional wildcard (glob) patterns, and how ! exceptions work in restic.
section: guides
order: 24
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

**Exclude rules** keep your backups fast, lean, and free of temporary clutter by skipping files you do not need to recover (such as caches, trash, or build outputs).

## Default exclude rules

When you create a new backup, Kestic starts with sensible defaults so you do not have to configure everything from scratch:

- **Application caches (`$HOME/.cache`)** — temporary files stored by apps and web browsers inside your home folder (`$HOME` stands for your home folder).
- **Your Downloads folder** (detected automatically from your desktop settings, usually `Downloads` in your home folder).
- **Cache folders (`--exclude-caches`)** — any folder that apps mark as a temporary cache (with a standard `CACHEDIR.TAG` file).
- **Trash folders** — your desktop Trash and hidden trash folders on drives (`$HOME/.local/share/Trash` and `**/.Trash-*`).
- **Only this file system (`--one-file-system`)** — stops a backup from crossing into other drives, network shares, or virtual system folders connected inside your source folder.
- **Own local repository (automatic)** — if a local destination repository sits inside a backup source, Kestic automatically excludes it last so a backup can never back up itself.

> **Note about Downloads:** Your **Downloads** folder is skipped by default. If you keep important invoices, documents, or photos in Downloads, remove it from **Exclude These Folders** during setup or anytime under **Backup → Exclude Rules**.

You can remove or customize any of the user-configurable defaults at any time under **Backup → Exclude Rules**.

## Folders and built-in templates

Without enabling Expert Mode, **Backup → Exclude Rules** gives you straightforward controls organized into **Exclude These Folders** and **Templates**:

- **Exclude These Folders (`Add Folder…`):** Browse your backup source to select one or more folders to skip, filter by name, or show hidden folders; already excluded folders (and parent folders with excluded subfolders shown as partially checked) are marked in the list (paths inside your home folder are stored as `$HOME/...`).
- **Templates:**
  - **Exclude cache folders (with `CACHEDIR.TAG`)** (`--exclude-caches`): skips cache folders marked with `CACHEDIR.TAG`.
  - **Only this file system** (`--one-file-system`): skips other drives and mounts underneath a source folder.
  - **Exclude trash folders:** skips desktop trash directories.
  - **Exclude files larger than** (`--exclude-larger-than`): skips individual files larger than a chosen limit (in `KB`, `MB`, `GB`, or `TB`).
- **Preview…:** estimates how many files and how much space your current (even unsaved) rules cover — and lists mounted file systems under your source that will be skipped — before running a backup.

**Exclude These Folders**, **Templates**, and **Expert Rules** are **combined** (they work together, not either/or) — turning on **Expert Mode** adds custom pattern rules on top without replacing any excluded folders or templates you already turned on.

## How Kestic combines and orders exclude rules

*Only using **Exclude These Folders** and **Templates**? You can skip the rest of this page — Kestic handles the rule order automatically. The sections below explain how rules interact if you add custom patterns in **Expert Mode**.*

When Kestic runs `restic backup`, it writes one `--exclude-file` (or `--iexclude-file` when **Ignore upper/lower case** is enabled) in this exact order:

1. **Exclude These Folders** (in the order listed),
2. **Exclude trash folders** (when enabled under **Templates**),
3. **Expert Rules** (top to bottom, exactly as written), and
4. **Automatic own-repository protection** (always last, so a `!` rule can never re-include your own local repository).

Because **Exclude These Folders** comes before **Expert Rules** and excludes entire directories, `restic` never opens or looks inside a folder listed there — a `!` exception in **Expert Rules** cannot re-include a subfolder or file inside it. To exclude most of a folder while keeping one subfolder or file inside it, remove the folder from **Exclude These Folders** and write `folder/*` followed by `!folder/keep` in **Expert Rules** instead.

The other template and expert toggles are passed as separate `restic` flags (`--exclude-caches`, `--one-file-system`, `--exclude-larger-than`, `--exclude-if-present`). They act independently of the exclude file and **cannot be undone by `!` exceptions**.

## Expert rules and concrete pattern examples

Enabling **Expert Mode** (**Configure Kestic…** or **Enable Expert Mode…**) unlocks the full restic pattern editor inside **Exclude Rules** (combined with any folders and templates you already set above):

- **Expert Rules (one pattern per line):** supports filename wildcards (`*` for any text, `?` for one character, `**` for any subfolder depth), environment variables like `$HOME`, and `!` exceptions (standard wildcard/glob patterns, not regular expressions).
- **Ignore upper/lower case (`--iexclude`)** *(passed to restic via `--iexclude-file`)*: makes all folder and pattern exclude rules case-insensitive.
- **Exclude folders with marker file (`--exclude-if-present`):** comma-separated filenames (for example `.nobackup, .restic-exclude`) that cause any folder containing that file to be skipped.
- **Test Path…:** checks a sample path against your folder and pattern rules immediately *(note: **Test Path…** checks path patterns only — it does not look on disk for marker files, `CACHEDIR.TAG`, file sizes, or whether a folder is on another drive)*.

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

### Important: the `!` negation trap

> **Warning: `!` cannot re-include files inside an already excluded parent folder.**
>
> When `restic` sees a rule that excludes an entire directory (whether in **Exclude These Folders** or in **Expert Rules**), it stops descending into that directory completely. Any later `!` exception pointing inside that directory has **no effect**.

**Does NOT work** (because `$HOME/Downloads` excludes the folder itself, so restic never looks inside):

```text
$HOME/Downloads
!$HOME/Downloads/important.pdf
```

**Works instead** (remove `$HOME/Downloads` from **Exclude These Folders**, then use `/*` in **Expert Rules** to exclude the *contents* of the folder so restic still checks exceptions inside it):

```text
$HOME/Downloads/*
!$HOME/Downloads/important.pdf
```

If you write a `!` exception that is blocked by an earlier rule (either in **Expert Rules** or in **Exclude These Folders**), Kestic highlights the line right away with a warning. When the blocking rule is in **Expert Rules**, Kestic offers a one-click fix (for example `Use '$HOME/Downloads/*'`); when the folder is listed in **Exclude These Folders**, remove it there and add `folder/*` above your `!` rule in **Expert Rules**.

For full pattern syntax and edge cases, see the [official restic excluding-files documentation](https://restic.readthedocs.io/en/stable/040_backup.html#excluding-files).
