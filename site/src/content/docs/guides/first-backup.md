---
title: Set up your first backup
description: Step-by-step guide to creating a destination, configuring your first backup, and verifying it ran.
section: guides
order: 20
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Kestic guides you from installation to your first encrypted backup in five steps.

## 1. Check restic

On first launch, Kestic checks whether **restic 0.18.0 or newer** is installed on your system. If it is missing or older, Kestic offers to download the official release (**Managed by Kestic**) into `~/.local/share/kestic/` and verifies its PGP signature (`gpgv`) and SHA-256 checksum automatically.

## 2. Create a destination

Choose where your encrypted repository should live. See [Destinations](./destinations.md) for all supported types (local folder, USB drive, REST server, SFTP, S3, or generic restic URL).

1. Enter the destination details and click **Test connection**.
2. Choose **Create new repository** (or connect an existing one).
3. Enter a strong **Backup password** and store it in your desktop **Password store** (KWallet / Secret Service).

## 3. Pick sources and exclude rules

By default, Kestic selects your home folder and applies sensible [Exclude rules](./exclude-rules.md) (such as caches, trash, Downloads, and other file systems). You can add or remove source folders at any time.

Before writing data, Kestic estimates the number of files and total size so you know what to expect.

## 4. Set schedule and retention

By default, Kestic runs daily at 12:00 and keeps 7 daily, 4 weekly, and 12 monthly snapshots. See [Schedule and retention](./schedule-and-retention.md) to adjust timing, run conditions (AC power, unmetered network), or retention rules.

## 5. Run and create a recovery kit

Click **Back up now** (or wait for the next scheduled run). Progress is shown in Kestic and in KDE Plasma's **Progress view**. Once the first backup finishes, create a [Recovery kit](./new-computer.md) and store it separately from this computer.
