---
title: Kestic Handbook
description: User handbook for Kestic — concepts, step-by-step guides, troubleshooting, and frequently asked questions.
section: overview
order: 1
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Kestic is a native KDE Plasma desktop app for encrypted backups powered by [restic](https://restic.net/). You pick what to back up and where to store it; Kestic handles encryption, schedules, retention, and verification in the background while keeping every restic command transparent and accessible.

**Where should I start?**

- **New to backups?** Read [Core concepts](./explanation/concepts.md) first, then follow [Set up your first backup](./guides/first-backup.md).
- **Already familiar with backups, new to restic?** Skim [Core concepts](./explanation/concepts.md) (especially how restic snapshots, tags, and keys work), then jump into [Set up your first backup](./guides/first-backup.md), [Destinations](./guides/destinations.md), and [Schedule and retention](./guides/schedule-and-retention.md).
- **Already using restic?** Check the [Coming from restic?](./explanation/concepts.md#coming-from-restic) map in Core concepts to see where each restic concept and setting lives in Kestic.

This handbook is organized into four parts — **Explanation**, **How-to guides**, **Troubleshooting**, and **Reference & FAQ** — matching the navigation menu:

## Explanation

- [Core concepts](./explanation/concepts.md): How restic, destinations, repositories, snapshots, passwords, the recovery kit, and the background service fit together — plus a quick map for experienced restic users.

## How-to guides

- [Set up your first backup](./guides/first-backup.md): Go from installation to your first encrypted backup, recovery kit, and automatic updates.
- [Restore files](./guides/restore-files.md): Browse or search snapshots, compare versions, preview overwrites, restore safely, and delete snapshots when needed.
- [Move to a new computer & recovery kit](./guides/new-computer.md): Save a recovery kit (including to a USB stick), rotate your repository password, adopt backups on a new computer, or recover directly with `restic`.
- [Destinations](./guides/destinations.md): Concrete setup examples for external drives, local folders, SFTP, REST servers, S3, and Generic restic URLs.
- [Exclude rules](./guides/exclude-rules.md): Default excludes, built-in templates, custom patterns, and how `!` exceptions work in restic.
- [Schedule and retention](./guides/schedule-and-retention.md): Hourly to multi-day schedules, run conditions, pausing, retention rules, repository maintenance, and reading run logs.
- [Own server with own certificate](./guides/custom-certificate.md) *(advanced — self-hosted HTTPS servers only)*: Trust a self-signed or private certificate authority system-wide with `update-ca-certificates`.

## Troubleshooting

- [Troubleshooting](./troubleshooting/index.md): Quick-jump index of every Kestic error message, common real-world issues, and how to export redacted diagnostics for bug reports.

## Reference & FAQ

- [Known limitations](./reference/known-limitations.md): Current limitations (including append-only destinations) and how to use extra restic options via the shell environment.
- [Frequently asked questions](./faq.md): Common questions about closing the window, skipped scheduled runs, removing backups vs. deleting snapshots, password storage, updates, and restic CLI access.
