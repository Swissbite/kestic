---
title: Kestic Handbook
description: User handbook for Kestic — concepts, step-by-step guides, troubleshooting, and frequently asked questions.
section: overview
order: 1
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Kestic is a native KDE Plasma desktop app for encrypted backups powered by [restic](https://restic.net/). You pick what to back up and where to store it; Kestic handles encryption, automatic schedules, keeping the right history (retention), and routine health checks in the background — while letting experienced users inspect or run every restic command directly.

**Where should I start?**

- **New to backups?** Read [Core concepts](./explanation/concepts.md) first, then follow [Set up your first backup](./guides/first-backup.md).
- **Already familiar with backups, new to restic?** Skim [Core concepts](./explanation/concepts.md) (especially how snapshots, passwords, and the recovery kit work), then jump into [Set up your first backup](./guides/first-backup.md), [Destinations](./guides/destinations.md), and [Schedule and retention](./guides/schedule-and-retention.md).
- **Already using restic?** Check the [Coming from restic?](./explanation/concepts.md#coming-from-restic) map in Core concepts to see where each restic concept and setting lives in Kestic.

This handbook is organized into four parts — **Explanation**, **How-to guides**, **Troubleshooting**, and **Reference & FAQ** — matching the navigation menu:

## Explanation

- [Core concepts](./explanation/concepts.md): How restic, destinations, repositories, snapshots, passwords, the recovery kit, and the background service fit together — plus a quick map for experienced restic users.

## How-to guides

- [Set up your first backup](./guides/first-backup.md): Go from installation to your first encrypted backup, recovery kit, and automatic updates.
- [Restore files](./guides/restore-files.md): Browse or search snapshots, compare versions, preview overwrites, and restore files safely.
- [Move to a new computer & recovery kit](./guides/new-computer.md): Save a recovery kit (including to a USB stick), change your backup password, take over your backups on a new computer, or recover directly with `restic`.
- [Destinations](./guides/destinations.md): Step-by-step setup examples for external drives, local folders, home or remote servers (SFTP and REST), and cloud storage (S3 and other restic-supported services).
- [Exclude rules](./guides/exclude-rules.md): What Kestic skips by default, built-in templates, and optional custom patterns (including `!` exceptions) for experienced users.
- [Schedule and retention](./guides/schedule-and-retention.md): Automatic schedules, pausing, when backups should wait (battery or Wi-Fi), how long old snapshots are kept (retention), routine maintenance, and reading run history.
- [Delete snapshots](./guides/delete-snapshots.md): Permanently delete specific snapshots and free up storage space while keeping your remaining backups safe.
- [Own server with own certificate](./guides/custom-certificate.md) *(advanced — self-hosted HTTPS servers only)*: Trust a self-signed or private certificate authority system-wide with `update-ca-certificates`.

## Troubleshooting

- [Troubleshooting](./troubleshooting/index.md): Guide to every Kestic error message, common real-world issues, local self-diagnosis (**Export Diagnostics…**), and privacy-first bug reporting.

## Reference & FAQ

- [Known limitations](./reference/known-limitations.md): Current limitations (including append-only destinations) and how to use extra restic options via the shell environment.
- [Frequently asked questions](./faq.md): Common questions about closing the window, skipped scheduled runs, removing backups vs. deleting snapshots, password storage, telemetry and privacy, updates, and using `restic` in a terminal.
