---
title: Core concepts
description: How restic, destinations, repositories, snapshots, keys, the recovery kit, and the background service fit together in Kestic.
section: explanation
order: 10
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Understanding a few core building blocks makes everything in Kestic predictable — whether this is your very first backup app or you have been using `restic` from the terminal for years.

## restic

Kestic does not invent a proprietary backup format. Every backup, restore, verification, and cleanup is performed by **[restic](https://restic.net/)**, a widely used open-source backup engine that encrypts, deduplicates, and verifies your data. Because your backups are standard restic repositories, your data is never locked into Kestic.

Kestic requires restic **0.18.0 or newer**. You can use your Linux distribution's system restic, let Kestic download and verify the official release (**Managed by Kestic**), or point Kestic to a custom binary in **Configure Kestic…**. For deep technical details on how restic works under the hood, see the [official restic documentation](https://restic.readthedocs.io/en/stable/).

## Destination and repository

In Kestic, a **Destination** is the storage location where your backups live — for example an external USB drive, a home NAS over SFTP, a `rest-server`, or cloud storage (such as S3 or Backblaze B2). Inside that destination lives a **repository**: an encrypted storage folder holding your backed-up data and snapshots.

**Where is the best place to store backups?** Never rely only on a folder on the same internal disk as your files — if that disk fails or the computer is stolen, both your files and your backups are gone. A proven guideline is the **3-2-1 backup strategy**: keep **3** copies of your data (the original plus two backups), on **2** different types of storage (for example your internal drive and an external USB drive), with at least **1** copy stored off-site (such as a remote server, cloud storage, or a drive kept in another location).

Multiple backups in Kestic can share one destination. Each backup tags its own snapshots internally so retention and restore views stay cleanly separated while sharing storage efficiency.

## Snapshot

A **snapshot** is a point-in-time copy of your selected **Sources** at the moment a backup run completed.

If you are familiar with traditional "full vs. incremental" backups, restic works better than both: it splits files into small blocks (chunks) and stores each unique block only once (**deduplication**). Every snapshot looks and behaves like a complete backup when you browse or restore it, yet storing hourly, daily, weekly, and monthly snapshots only uses extra space for the data that actually changed. And because chunks are reference-counted rather than chained together, deleting any snapshot — even the oldest one — never breaks newer snapshots.

## Keys, passwords, and the recovery kit

Every restic repository is encrypted before a single byte leaves your computer (see [restic's encryption design](https://restic.readthedocs.io/en/stable/070_encryption.html)). The repository's internal master key is unlocked by one or more **keys**, each protected by its own password:

- **Backup password** (your everyday password): Stored in your desktop **Password store** (KDE's KWallet / Secret Service) so Kestic's background service can run scheduled backups unattended without prompting you every time.
- **Recovery kit** (your spare key): A separate, independent key added to the repository with its own **Recovery passphrase**. You export it as a file — for example onto a USB stick, into a password manager, or printed on paper — and keep it outside this computer.

Think of the **Recovery kit** like a spare house key kept with someone you trust. Your everyday **Backup password** lives inside KWallet on this computer. If your laptop is stolen, damaged, or its disk dies, that saved password disappears with it. With your **Recovery kit**, you can open the repository on a brand-new computer — either through Kestic's [Move to a new computer & recovery kit](../guides/new-computer.md) guide or directly with the `restic` command-line tool.

> **Important: keep your recovery kit and any server/cloud logins safe.**
>
> - If you lose **both** your **Backup password** and your **Recovery kit**, your encrypted data **cannot be decrypted** — not by Kestic, not by restic, and not by your storage provider.
> - **Server and cloud login credentials are not stored in the recovery kit.** *(If you only back up to a USB drive or local folder, you do not have extra login credentials.)* For remote servers or cloud storage, the recovery kit only holds the repository address and the **Recovery passphrase** — keep any S3 access/secret keys, REST login, SSH key, or generic backend credentials safely alongside your recovery kit.

## Metadata snapshots

Alongside each backup, Kestic writes a tiny, secret-free **Metadata snapshot** containing your backup's name, source folders, exclude rules, schedule, and retention policy (never passwords or credentials). When you reconnect your repository on a new computer, Kestic reads those metadata snapshots so you can adopt your backups with a couple of clicks instead of reconfiguring everything by hand.

## Background service

Kestic separates its graphical window from its **Background service** (`kestic daemon`), which starts automatically with your KDE Plasma session. When you close the main Kestic window, scheduled backups, retries, and maintenance continue running in the background, and Kestic remains reachable from the **System Tray**.

*New to backups? You can skip the table below and continue straight to [Set up your first backup](../guides/first-backup.md).*

## Coming from restic?

If you already know `restic`, this table shows where each restic concept and action lives in Kestic:

| restic concept or command | Where it lives in Kestic |
| --- | --- |
| Repository (`-r` / `RESTIC_REPOSITORY`) | **Destinations** (External Drive / USB, Local Folder, SFTP, REST Server, S3-Compatible Storage, or Generic restic URL for B2/Azure/GS/Swift/rclone) |
| `restic backup` + `--tag` | **Backups** — each backup tags its snapshots with `kestic:<backup-id>` (plus a secret-free `kestic-meta:<backup-id>` metadata snapshot) |
| `--exclude`, `--exclude-file`, `--iexclude-file`, `--exclude-caches`, `--exclude-if-present`, `--exclude-larger-than`, `--one-file-system` | Backup → **Exclude Rules** (built-in **Templates** plus **Expert Mode** for full restic pattern syntax, `!` exceptions, and **Test Path…**) |
| `restic forget --keep-*` (`--group-by tags`) | Backup → **Retention** (presets, custom counts and `--keep-within*` spans, interactive preview showing which rule keeps each snapshot) |
| `restic prune` and `restic check` | Destination → **Maintenance** (**Clean Up** and **Verify**, scheduled per destination or triggered manually) |
| `restic unlock` | Error banner → **Release Lock…** (backup/run) or **Unlock…** (destination) when a stale lock blocks a run |
| `restic ls`, `find`, `diff`, `restore` | **Restore** (browse, **Search**, **Compare**, **Restore…** with dry-run **Preview** before any overwrite) |
| `restic forget <id>` + `prune` (manual deletion) | **Restore** → snapshot list → **Delete…** / **Delete Snapshot…** (with space-freed preview before **Delete Permanently**) |
| `restic key add` / `key remove` (rotation) | Destination → **Security** → **Recovery Kit** and **Change Repository Password…** *(rotates safely via staged `key add` + `key remove`)* |
| Exact command line & arguments | **Show Command** (available in `⋮` menus and action dialogs everywhere, even outside Expert Mode) and **History → Commands** |
| `RESTIC_REPOSITORY`, `RESTIC_PASSWORD_COMMAND`, backend env vars | Destination `⋮` → **Copy Shell Environment** (uses `kestic secret get`, never exposes plaintext secrets) |
| Non-Kestic / untagged snapshots | **Restore → Other snapshots** (browsable and restorable; Kestic never modifies or retags them) |

Missing a restic option you rely on? Kestic may not expose a setting for it yet — you can run it anytime via **Copy Shell Environment**, or open a feature request on [GitHub](https://github.com/Swissbite/kestic/issues) if it matters for your workflow.
