---
title: Core concepts
description: How restic, destinations, repositories, snapshots, keys, and the recovery kit fit together in Kestic.
section: explanation
order: 10
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Understanding five building blocks makes everything in Kestic predictable — both in the graphical app and when using the shell environment directly.

## restic

Kestic does not invent its own archive format. Every backup, restore, check, and clean up is executed by **restic**, an open-source backup program that encrypts, deduplicates, and verifies your data. Kestic requires restic **0.18.0 or newer**. You can use your distribution's system restic, let Kestic download and verify the official release (**Managed by Kestic**), or point Kestic to a custom binary in **Configure Kestic…**.

## Destination and repository

In Kestic, a **Destination** is where your backups are stored — for example an external USB drive, an SFTP server, a rest-server, or an S3 bucket. Inside that destination lives a **repository**: an encrypted, deduplicated collection of data chunks and snapshots.

Multiple backups can share one destination. Each backup identifies its own snapshots with a `kestic:<backup-id>` tag.

## Snapshot

A **snapshot** is the state of your selected **Sources** at the moment a backup run completed. Because restic deduplicates data at the chunk level, storing hourly, daily, and monthly snapshots only consumes space for changed data, while every snapshot behaves like a complete copy when you browse or restore it.

## Keys and passwords

Every restic repository is encrypted with a master key, unlocked by one or more **keys** (each protected by a password):

- **Backup password** (saved in your desktop **Password store**, i.e. Secret Service / KWallet): used by the Kestic background service for unattended runs.
- **Recovery kit**: an additional independent key added to the repository, exported as a file you keep in a safe place outside this computer.

## Recovery kit

If your computer is lost or its disk fails, you no longer have the **Saved password** in KWallet. With the **Recovery kit** (and your destination address/credentials), you can open the repository on any machine — either through Kestic's [New computer guide](../guides/new-computer.md) or directly with `restic` on the command line.

Alongside every backup, Kestic also writes a small secret-free **Metadata snapshot** (`kestic-meta:<backup-id>`) so a new computer can automatically rediscover your backup name, sources, exclude rules, schedule, and retention policy.
