---
title: Frequently asked questions
description: Answers to common questions about Kestic, restic, passwords, and shell access.
section: faq
order: 50
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

## Can I use restic directly from the command line?

Yes. Every destination has a **Shell environment** action that prints the `export` lines (`RESTIC_REPOSITORY`, `RESTIC_PASSWORD_COMMAND` using `kestic secret get`, and backend variables) and `unset` lines for a clean terminal session. You can also run `kestic --help` or `man kestic` for CLI reference.

## What happens if I delete a backup in Kestic?

Removing a backup from Kestic's configuration (**Remove**) only removes it from Kestic; your snapshots in the repository remain untouched. Destructive operations that permanently erase data in the repository are clearly separated in the **Danger Zone** (**Delete**).

## Does Kestic store my passwords in plain text?

No. Your **Backup password** and backend credentials are stored in your desktop **Password store** (Secret Service / KWallet) and never written to Kestic's TOML configuration files, logs, or command-line arguments.

## Can multiple backups share one destination?

Yes. Each backup tags its snapshots with `kestic:<backup-id>`, so retention (`forget`) and restore views keep each backup's snapshots separate while sharing deduplication inside the same repository.

## Why does Kestic require restic 0.18.0 or newer?

Kestic relies on structured JSON output (`exit_error`, `check --json`, `tag --json`) and exit codes introduced up to restic 0.18.0. If your Linux distribution ships an older restic package, select **Managed by Kestic** in **Configure Kestic…** so Kestic downloads and verifies an official restic release automatically.
