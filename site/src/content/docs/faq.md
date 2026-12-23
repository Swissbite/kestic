---
title: Frequently asked questions
description: Answers to common questions about Kestic, closing the window, skipped schedules, removing backups vs. deleting snapshots, passwords, telemetry and network privacy, updates, and restic CLI access.
section: faq
order: 50
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

## What happens when I close the Kestic window?

Your backups keep running. Closing the main Kestic window (`×`, `Ctrl+W`, or `Ctrl+Q`) only closes the window itself; Kestic's **Background service** (`kestic daemon`) keeps running scheduled backups, retries, and maintenance in the background and stays reachable from the **System Tray** (near your clock) — left-click the **System Tray** icon to show or hide the main window anytime. To completely stop the background service, right-click the **System Tray** icon and choose **Quit Kestic…**.

## Why didn't my scheduled backup run?

Check the Overview card in Kestic — it always explains why a due backup is waiting. Common reasons are:

- Your laptop was running on **battery** while **Only on AC power** is enabled (the default).
- Your external USB drive was not plugged in (or not opened/mounted yet in Dolphin). While an external USB drive is disconnected, Kestic stays calm (**Drive not plugged in**) and never marks the backup **overdue**; for scheduled backups (not **Manual only**), it sends a gentle unplugged reminder after **14 days** by default (at most once every **7 days**; customizable from `1` to `365` days under **Backup → Schedule → Monitoring → Unplugged drive:**).
- A network destination had no internet connection, was on a metered connection, or was not on an allowed Wi-Fi network.
- Schedules were **paused**, or the computer was asleep / turned off at the scheduled time.

As soon as conditions are met again, Kestic catches up automatically — or you can click **Back Up Now** (and **Run Anyway** if a run condition is blocking it).

## What is the difference between removing a backup and deleting snapshots?

- **Remove from Kestic…** (or **Remove Destination…**) only removes Kestic's local entry and automatic schedule on this computer. It **never** deletes any files or snapshots stored on your backup drive, server, or cloud destination.
- **Delete… / Delete Snapshot… → Delete Permanently** in **Snapshots** permanently deletes the selected snapshot version(s) from the repository (`restic forget` + `restic prune`) after showing a preview of affected snapshots and estimated space freed, and cannot be undone. See [Delete snapshots](./guides/delete-snapshots.md) for details.

## Do exclude rule changes remove files from existing snapshots?

No. Changing **Exclude Rules** only affects **future backups** — existing snapshots in your repository remain unchanged. Newly excluded files disappear once older snapshots age out through your [retention policy](./guides/schedule-and-retention.md), or if you delete specific snapshots under **Snapshots** (see [Delete snapshots](./guides/delete-snapshots.md)).

If you want to strip newly excluded paths from existing snapshots immediately, open **Destinations → `⋮` → Copy Shell Environment** and run `restic rewrite` in a terminal with `--tag kestic:<backup-id>` (or specific snapshot IDs) and `--exclude` or `--exclude-file` (pattern excludes only; preview with `--dry-run` first, then run `--forget` followed by `restic prune` to reclaim disk space).

## Does Kestic store my passwords in plain text?

No. Your **Backup password** and any server or cloud login details (such as REST passwords, S3 keys, or custom server secrets) are stored only in your desktop **Password store** (KDE's KWallet / Secret Service). They are never written to Kestic's settings files (`config.toml`), run logs, commands, or diagnostic reports.

## Can I use restic directly from the command line?

Yes — in two ways:

- **Alongside Kestic:** Open **Destinations → `⋮` → Copy Shell Environment** and paste into a fresh terminal. Kestic prepares an `unset -v` line plus `export RESTIC_REPOSITORY=…`, `export RESTIC_PASSWORD_COMMAND='kestic secret get <id>'`, and backend variables so your password is never pasted in plain text. You can also run `kestic --help` or `man kestic` to see Kestic's command-line options.
- **Without Kestic (emergency recovery):** Install plain `restic` on any machine and unlock your repository directly with the **Recovery passphrase** from your offline [Recovery kit](./guides/new-computer.md#emergency-access-without-kestic).

## Can multiple backups share one destination?

Yes. Each backup labels its snapshots internally (`kestic:<backup-id>`), so retention (`forget`) and restore views keep each backup's history separate — while identical files across backups are still stored only once (deduplication) to save space.

## Why does Kestic require restic 0.18.0 or newer?

Kestic depends on reliable error reporting and machine-readable status output added up to restic 0.18.0 (specifically structured JSON output such as `exit_error`, `check --json`, `tag --json`, and updated exit codes). If your Linux system comes with an older restic package, open **☰ → Configure Kestic…**, click **Change restic Source…**, choose **Managed by Kestic**, and confirm with **Apply** so Kestic downloads and verifies an official restic release automatically.

## Does Kestic collect telemetry or send data online?

No. Kestic collects **no** telemetry, usage analytics, or automatic crash reports.

Kestic only opens network connections when you explicitly configure or trigger them:

- **Your configured destinations:** Backups, restores, snapshot queries, connection tests, and maintenance talk directly to the remote destinations you configured (if any).
- **GitHub (only on explicit action):** Kestic contacts GitHub only if you explicitly download or update a **Managed by Kestic** `restic` release, or if you open the online handbook fallback when the offline handbook is not installed.
- **Software updates:** Kestic never checks for app updates on its own. Package updates come solely through your normal Linux `apt` updates or **KDE Discover** if you enabled Kestic's signed APT repository during `.deb` installation.

## How do I keep Kestic up to date?

When you install Kestic's `.deb` package, the installer offers to enable Kestic's official signed software update source (APT repository at `https://swissbite.github.io/kestic/apt`). Once enabled, new Kestic updates appear automatically in **KDE Discover** and your normal system updates (`apt upgrade`) — Kestic itself never phones home or collects usage data. You can turn this update source on or off anytime by running `sudo dpkg-reconfigure kestic` in a terminal.

## Missing a restic option I rely on?

Kestic focuses on keeping common workflows clean while leaving the full `restic` CLI accessible. You can run any extra `restic` command or flag anytime via **Copy Shell Environment**, or open a feature request on [GitHub Issues](https://github.com/Swissbite/kestic/issues) if it matters for your workflow.
