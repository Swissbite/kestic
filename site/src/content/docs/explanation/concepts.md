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

Kestic does not lock your files into a custom, proprietary backup format. Every backup, restore, check, and cleanup is performed by **[restic](https://restic.net/)**, a widely used open-source backup engine that encrypts your files, avoids storing duplicate copies, and checks your data for errors. Because your backups are standard restic repositories, your data is never locked into Kestic.

Kestic requires restic **0.18.0 or newer**. You can use the restic already installed on your system, let Kestic download and verify the official release (**Managed by Kestic**), or choose a custom restic program path in **Configure Kestic…**. For deep technical details on how restic works under the hood, see the [official restic documentation](https://restic.readthedocs.io/en/stable/).

## Destination and repository

In Kestic, a **Destination** is the storage location where your backups live — for example an external USB drive, a home storage server (NAS) or remote server (over SSH/SFTP or `rest-server`), or cloud storage (such as Amazon S3 or Backblaze B2). Inside that destination lives a **repository**: an encrypted storage folder holding your backed-up data and snapshots.

**Where is the best place to store backups?** Never rely only on a folder on the same internal disk as your files — if that disk fails or the computer is stolen, both your files and your backups are gone. A proven guideline is the **3-2-1 backup strategy**: keep **3** copies of your data (the original plus two backups), on **2** different types of storage (for example your internal drive and an external USB drive), with at least **1** copy stored off-site (such as a remote server, cloud storage, or a drive kept in another location).

Multiple backups in Kestic can share one destination. Each backup labels its own snapshots behind the scenes so your retention rules and restore lists stay cleanly separated, while identical files across backups still share space savings.

## Snapshot

A **snapshot** is a point-in-time copy of your selected **Sources** at the moment a backup run completed.

If you are familiar with traditional "full vs. incremental" backups, restic works better than both: it splits files into small blocks (chunks) and stores each unique block only once (**deduplication**). Every snapshot looks and behaves like a complete backup when you browse or restore it, yet storing hourly, daily, weekly, and monthly snapshots only uses extra space for the data that actually changed. And because restic tracks which snapshots still need each block (rather than chaining backups one after another), deleting any snapshot — even the oldest one — never breaks newer snapshots.

## Keys, passwords, and the recovery kit

Every restic repository is encrypted — scrambled so nobody can read your files without your password — before a single byte leaves your computer (see [restic's encryption design](https://restic.readthedocs.io/en/stable/070_encryption.html)). The repository's internal master key is unlocked by one or more **keys**, each protected by its own password:

- **Backup password** (your everyday password): Saved in your desktop **Password store** (KDE's built-in password manager, KWallet / Secret Service) so Kestic's background service can run scheduled backups automatically without asking for your password every time.
- **Recovery kit** (your spare key): A separate, independent key added to the repository with its own **Recovery passphrase**. You export it as a file — for example onto a USB stick, into a password manager, or printed on paper — and keep it outside this computer.

Think of the **Recovery kit** like a spare house key kept with someone you trust. Your everyday **Backup password** lives inside KWallet on this computer. If your laptop is stolen, damaged, or its disk dies, that saved password disappears with it. With your **Recovery kit**, you can open the repository on a brand-new computer — either through Kestic's [Move to a new computer & recovery kit](../guides/new-computer.md) guide or directly with the `restic` command-line tool. You can verify anytime that your stored kit still unlocks your backups via **Test Recovery Kit…** (non-destructive, without storing the passphrase) and optionally enable a **6- or 12-month** reminder in **Configure Kestic…** (snoozable for **30 days** via **Later**).

> **Important: keep your recovery kit and any server/cloud logins safe.**
>
> - If you lose **both** your **Backup password** and your **Recovery kit**, your encrypted data **cannot be decrypted** — not by Kestic, not by restic, and not by your storage provider.
> - **Server and cloud login credentials are not stored in the recovery kit.** *(If you only back up to a USB drive or local folder, you do not have extra login credentials.)* For remote servers or cloud storage, the recovery kit only holds the repository address and the **Recovery passphrase** — keep any S3 access/secret keys, REST login, SSH key, or other server login details safely alongside your recovery kit.

## Metadata snapshots

Alongside each backup, Kestic saves a tiny settings snapshot (**Metadata snapshot**) containing your backup's name, source folders, exclude rules, schedule, and retention settings — with no passwords or login details inside. When you reconnect your repository on a new computer, Kestic reads those metadata snapshots so you can take over your backups in a couple of clicks instead of setting everything up again by hand.

## Background service

Kestic separates its main window from its **Background service** (called `kestic daemon` behind the scenes), which starts automatically whenever you log into KDE Plasma. When you close the Kestic window, scheduled backups, retries, and maintenance keep running quietly in the background, and you can reopen Kestic anytime from its small icon in the **System Tray** (near your clock).

*New to backups? You can skip the table below and continue straight to [Set up your first backup](../guides/first-backup.md).*

## Coming from restic?

If you already know `restic`, this table shows where each restic concept and action lives in Kestic:

| restic concept or command | Where it lives in Kestic |
| --- | --- |
| Repository (`-r` / `RESTIC_REPOSITORY`) | **Destinations** (External Drive / USB, Local Folder, SFTP, REST Server, S3-Compatible Storage, or Generic restic URL for B2/Azure/GS/Swift/rclone) |
| `restic backup` + `--tag` | **Backups** — each backup tags its snapshots with `kestic:<backup-id>` (plus a `kestic-meta:<backup-id>` metadata snapshot containing no passwords or credentials) |
| `--exclude`, `--exclude-file`, `--iexclude-file`, `--exclude-caches`, `--exclude-if-present`, `--exclude-larger-than`, `--one-file-system` | Backup → **Exclude Rules** (built-in **Templates** plus **Expert Mode** for full restic pattern syntax, `!` exceptions, and **Test Path**) |
| `restic forget --keep-*` (`--group-by tags`) | Backup → **Retention** (presets, custom counts and `--keep-within*` spans, interactive preview showing which rule keeps each snapshot; if retention is pending after a lock, apply it right away via the amber warning banner's **Apply Retention Now…** on the destination, the permanent **Run Maintenance Now…** button, or **Backups → `<Backup>` → View full configuration → Run Maintenance Now…**) |
| `restic prune` and `restic check` | **Destinations → `<Destination>` → Edit maintenance schedule** (**Clean Up** and **Verify** scheduled per destination) and **Run Maintenance Now…** (permanent button opening a confirmation dialog with dry-run preview and **Show Command** to run pending retention, `prune`, and `check` immediately) |
| `restic unlock` | Error banner or destination stale-lock banner → **Release Lock…** (asks for confirmation before unlocking) when a stale lock blocks a run |
| `restic ls`, `find`, `diff`, `restore`, `mount` | **Snapshots** (browse, **Mount as Folder…**, **Search**, **Compare…**, **Restore Selection…** / **Restore All…** / **Restore…** with dry-run **Preview** before any overwrite) |
| `restic forget <id>` + `prune` (manual deletion) | **Snapshots** → snapshot list → **Delete…** / **Delete Snapshot…** (with space-freed preview before **Delete Permanently**; see [Delete snapshots](../guides/delete-snapshots.md)) |
| `restic key add` / `key remove` (rotation & kit check) | Destination → **Security** → **Recovery Kit** (**Test Recovery Kit…**, **Renew Kit…**) and **Change Repository Password…** *(rotates safely via staged `key add` + `key remove`)* |
| Exact command line & arguments | **Show Command** (available in `⋮` menus and action dialogs everywhere, even outside Expert Mode) and **History → Commands** |
| `RESTIC_REPOSITORY`, `RESTIC_PASSWORD_COMMAND`, backend env vars | Destination `⋮` → **Copy Shell Environment** (uses `kestic secret get`, never exposes plaintext secrets) |
| Non-Kestic / untagged snapshots | **Snapshots → Other snapshots** (browsable, mountable, and restorable; kept read-only unless you opt in to unassigned retention or guided cleanup) |

Missing a restic option you rely on? Kestic may not expose a setting for it yet — you can run it anytime via **Copy Shell Environment**, or open a feature request on [GitHub](https://github.com/Swissbite/kestic/issues) if it matters for your workflow.
