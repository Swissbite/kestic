---
title: Frequently asked questions
description: Answers to common questions about Kestic, closing the window, skipped schedules, removing backups vs. deleting snapshots, passwords, updates, and restic CLI access.
section: faq
order: 50
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

## What happens when I close the Kestic window?

Your backups keep running. Closing the main Kestic window (`×`, `Ctrl+W`, or `Ctrl+Q`) only closes the graphical interface; Kestic's **Background service** (`kestic daemon`) continues running scheduled backups, retries, and maintenance in your KDE Plasma session and stays accessible from the **System Tray**. To completely stop the background service, right-click the **System Tray** icon and choose **Quit Kestic…**.

## Why didn't my scheduled backup run?

Check the Overview card in Kestic — it always explains why a due backup is waiting. Common reasons are:

- Your laptop was running on **battery** while **Only on AC power** is enabled (the default).
- Your external USB drive was not plugged in or mounted.
- A network destination had no internet connection, was on a metered connection, or was not on an allowed Wi-Fi network.
- Schedules were **paused**, or the computer was asleep / turned off at the scheduled time.

As soon as conditions are met again, Kestic catches up automatically — or you can click **Back Up Now** (and **Run Anyway** if a run condition is blocking it).

## What is the difference between removing a backup and deleting snapshots?

- **Remove from Kestic…** (or **Remove Destination…**) only removes the entry from Kestic's configuration on this computer. Your snapshots and encrypted data in the repository stay completely untouched.
- **Delete… / Delete Snapshot… → Delete Permanently** in **Restore** permanently removes the selected snapshots from the repository (`restic forget` + `restic prune`) after showing you a preview of affected snapshots and estimated space freed.

## Does Kestic store my passwords in plain text?

No. Your **Backup password** and backend credentials (REST password, S3 access/secret keys, secret environment variables) are stored exclusively in your desktop **Password store** (Secret Service / KWallet). They are never written to Kestic's TOML configuration files, run logs, command-line arguments, or diagnostic exports.

## Can I use restic directly from the command line?

Yes — in two ways:

- **Alongside Kestic:** Open **Destinations → `⋮` → Copy Shell Environment** and paste into a fresh terminal. Kestic prepares an `unset -v` line plus `export RESTIC_REPOSITORY=…`, `export RESTIC_PASSWORD_COMMAND='kestic secret get <id>'`, and backend variables without exposing plaintext secrets. You can also run `kestic --help` or `man kestic` for Kestic's CLI options.
- **Without Kestic (emergency recovery):** Install plain `restic` on any machine and unlock your repository directly with the **Recovery passphrase** from your offline [Recovery kit](./guides/new-computer.md#emergency-access-without-kestic).

## Can multiple backups share one destination?

Yes. Each backup tags its snapshots with `kestic:<backup-id>`, so retention (`forget`) and restore views keep each backup's snapshots separate while sharing deduplication inside the same repository.

## Why does Kestic require restic 0.18.0 or newer?

Kestic relies on structured JSON output (`exit_error`, `check --json`, `tag --json`) and exit-code semantics introduced up to restic 0.18.0. If your Linux distribution ships an older restic package, open **☰ → Configure Kestic…** and choose **Managed by Kestic** so Kestic downloads and verifies an official restic release automatically.

## How do I keep Kestic up to date?

When installing Kestic's `.deb` package, the installer offers to enable Kestic's official signed APT repository (`https://swissbite.github.io/kestic/apt`) with package metadata for KDE Discover. Once enabled, new Kestic releases appear automatically in **KDE Discover** and `apt upgrade`, with zero in-app call-home or telemetry. You can enable or disable this source anytime with `sudo dpkg-reconfigure kestic`.

## Missing a restic option I rely on?

Kestic focuses on keeping common workflows clean while leaving the full `restic` CLI accessible. You can run any extra `restic` command or flag anytime via **Copy Shell Environment**, or open a feature request on [GitHub Issues](https://github.com/Swissbite/kestic/issues) if it matters for your workflow.
