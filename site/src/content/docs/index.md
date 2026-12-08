---
title: Kestic Handbook
description: User handbook for Kestic — concepts, step-by-step guides, troubleshooting, and FAQ.
section: overview
order: 1
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Kestic is a native KDE Plasma desktop app for encrypted backups powered by [restic](https://restic.net/). This handbook is organised into four parts so you can find what you need quickly:

## Explanation

- [Core concepts](./explanation/concepts.md): What restic, a repository, a snapshot, a backup password, and the recovery kit are.

## How-to guides

- [Set up your first backup](./guides/first-backup.md): Create a destination, pick sources, and run your first encrypted backup.
- [Restore files](./guides/restore-files.md): Compare snapshots, browse or search files, preview changes, and restore safely.
- [Move to a new computer & recovery kit](./guides/new-computer.md): Create and store a recovery kit and adopt existing backups on a new machine.
- [Destinations](./guides/destinations.md): Local folders, removable drives, REST servers, SFTP, S3, and custom restic URLs.
- [Exclude rules](./guides/exclude-rules.md): Skip caches, trash, large files, or other file systems, and add exceptions.
- [Schedule and retention](./guides/schedule-and-retention.md): Automatic runs, run conditions, retention rules, and maintenance.
- [Own server with own certificate](./guides/custom-certificate.md): Install a private certificate authority system-wide with `update-ca-certificates`.

## Troubleshooting & Reference

- [Troubleshooting](./troubleshooting/index.md): Error messages, causes, and how to resolve them.
- [Known limitations](./reference/known-limitations.md): Current MVP limits, including append-only destinations.
- [FAQ](./faq.md): Frequently asked questions.
