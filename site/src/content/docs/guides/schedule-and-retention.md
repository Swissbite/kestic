---
title: Schedule and retention
description: Automatic backup schedules (hourly, daily, multi-day, or on USB drive connect), run conditions, pausing, retention rules, repository maintenance, and run logs.
section: guides
order: 25
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Kestic's **Background service** (`kestic daemon`) starts with your KDE Plasma session and runs scheduled backups, retries, and repository maintenance automatically — even when the main Kestic window is closed. *Kestic's defaults already work well for most people; you only need these settings if you want to customize them.*

## Schedule

Every new backup defaults to **Daily at `12:00`**. Under **Backup → Schedule**, you can choose:

- **Every n hours (`1`–`23` hours):** Runs every 1 to 23 hours on a steady clock schedule (using universal time / UTC internally), so daylight-saving clock changes never skip or double-run a backup.
- **Daily:** Runs once per day at your chosen local time.
- **On specific weekdays:** Runs on selected days of the week at your chosen time.
- **Every n days (`2`–`365` days):** Runs every N days at your chosen time.
- **When drive is connected** *(shown for external USB drives)*: Automatically starts a backup whenever you plug in and mount the drive, as long as the configured **Minimum interval** (`1`–`720` hours, default `24` hours) has elapsed since the last successful backup.
- **Manual only:** Never starts automatically; you trigger runs with **Back Up Now**.

### Sleep, shutdown, retries, and overdue alerts

- **Sleep and shutdown catch-up:** If your laptop goes to sleep or shuts down during a backup, Kestic asks `restic` to stop cleanly and unlock the repository so your next backup will not get stuck. When your computer wakes up or starts again, Kestic catches up with **just one backup run** (instead of running multiple missed backups back-to-back) as soon as your destination and run conditions are ready.
- **Automatic retries:** If a scheduled run hits a temporary problem (such as a busy repository or an offline server), Kestic waits a little longer each time and retries automatically after **5 minutes**, **15 minutes**, and **60 minutes** before waiting for the next scheduled time.
- **Overdue alerts:** For local folders and network destinations, if a backup misses **2 scheduled times** in a row without succeeding, Kestic marks it **overdue** on the Overview and shows a desktop notification that stays visible until you dismiss it. You can change how many missed backups trigger this alert in **Configure Kestic…** (or set a different number for an individual backup).
- **Calm offline status for external USB drives:** An unplugged external USB drive is **never** marked **overdue** — Kestic calmly shows **Drive not plugged in** instead. For any scheduled backup (not **Manual only**) on an external USB drive, a gentle unplugged reminder is active by default after **14 days** without connection (shown calmly as **Drive not plugged in for N days** plus a reminder notification sent at most once every **7 days** while unplugged). Under **Backup → Schedule → Monitoring → Unplugged drive:**, you can check **Use custom reminder threshold (default: 14 days)** to adjust the threshold between `1` and `365` days.

## Run conditions and pausing

Under **Backup → Run Conditions**, you can tell automatic runs when to wait:

- **Only on AC power** (enabled by default so scheduled backups do not drain your laptop battery).
- **Network conditions** *(shown only for network destinations; automatically omitted for local folders and USB drives)*:
  - **Only with network connection** (enabled by default for network destinations),
  - **Skip on metered connections** (such as mobile hotspots), and
  - **Allowed Wi-Fi networks** (run only when connected to specific trusted Wi-Fi names / SSIDs).

If you click **Back Up Now** manually while a run condition is not met, Kestic explains which condition is blocking the run and offers **Run Anyway** to override run conditions for that single manual run.

**Pausing schedules:**

- **One backup:** Open the backup and click **Pause ▾** (`1 Hour`, `3 Hours`, `Until Tomorrow`, or `Until I Resume`).
- **All backups:** Click **Pause Schedules** on the Overview or right-click Kestic's **System Tray** icon. Manual backups remain available while schedules are paused.

## Retention

**How retention works in plain English:** Without retention, backups would accumulate snapshots forever. With **Retention**, Kestic keeps frequent snapshots from recent days (when you are most likely to notice a mistake) and fewer, spaced-out snapshots further back in time (so you can still recover a file from months ago). Because `restic` stores each changed block only once (deduplication), keeping the **Standard** preset (`7 daily + 4 weekly + 12 monthly = up to 23 snapshots`) does **not** take 23× the disk space — only the changes are stored.

**When retention runs:** Kestic runs `restic forget` automatically **right after each successful backup**, removing older snapshots that are no longer needed from the list right away (if the repository is temporarily locked, Kestic marks retention pending and retries on the next run). The freed disk space is actually cleared out later during scheduled **Clean Up (`restic prune`)** (see Maintenance below).

Choose a preset or customize your rules under **Backup → Retention**:

| Preset | Kept snapshots |
| --- | --- |
| **Standard** *(default)* | **7 daily, 4 weekly, 12 monthly** |
| **Economical** | **7 daily, 4 weekly** |
| **Long** | **7 daily, 4 weekly, 12 monthly, unlimited yearly** |
| **Custom** | Any combination of counts (last / hourly / daily / weekly / monthly / yearly — a specific number or `unlimited`) and calendar time spans (such as keeping everything from the last `30d` / 30 days, via `--keep-within*`) |

### How combined rules interact

- **Any matching rule keeps a snapshot:** When multiple retention rules are active, a snapshot is kept as long as **at least one** rule matches it. For example, with **Standard** (7 daily, 4 weekly, 12 monthly), Kestic keeps the newest snapshot from each of the last 7 days that had a backup, plus the newest from each of the last 4 weeks, plus the newest from each of the last 12 months.
- **Counts vs. calendar spans:** Count rules (`7 daily`, `4 weekly`, etc.) count **periods that actually have a backup** — if your laptop is turned off for two weeks on vacation, your older snapshots are **not** wiped out. Time-span rules (for example keeping everything within `30d`) count calendar time backwards from your newest snapshot.
- **Built-in safety protections:**
  - Kestic always requires at least one active keep rule (and never passes `--unsafe-allow-remove-all`), so your newest snapshot is always protected.
  - Kestic applies retention separately to each backup (using its `kestic:<backup-id>` tag via `--group-by tags`, so renaming your computer or taking over a backup on a new machine never splits your history). It also never deletes **Metadata snapshots** (`kestic-meta:*`, see [Core concepts](../explanation/concepts.md#metadata-snapshots)) or any snapshot shared by another backup.
  - Before saving changes, Kestic shows an interactive preview explaining **which rule keeps each snapshot**. If that preview cannot run (for example because the destination is unreachable) and Kestic does not know that the backup has no snapshots, Kestic asks whether you want to **Try Again**, **Cancel**, or **Save Anyway** before saving.

For full details on restic's retention algorithm, see the [official restic forgetting-snapshots documentation](https://restic.readthedocs.io/en/stable/060_forget.html).

If you ever need to remove specific snapshots manually (`forget` + `prune`) outside automatic retention, see [Delete snapshots](./delete-snapshots.md).

## Maintenance

Removing old snapshots updates the snapshot list, while **Maintenance runs** actually free up disk space and check your backup files for errors on each destination:

- **Clean Up (`restic prune`):** Default **weekly on Sunday at `12:00`**. Permanently deletes leftover data blocks that are no longer needed by any remaining snapshot, freeing up space on your drive or server.
- **Verify (`restic check`):** Default **monthly on the first Sunday at `12:00`**. Checks your backup's structure and file catalog to make sure nothing is damaged. To avoid downloading gigabytes of data (which can incur cloud download fees), scheduled **Verify** checks the backup catalog without re-downloading every file (plain `restic check`, without `--read-data`). *(Experienced users who want a full or sampled check of the raw backup data can run `restic check --read-data` or `--read-data-subset` via [Copy Shell Environment](./new-computer.md#terminal-use-alongside-kestic).)*

**Running maintenance immediately:** You do not need a terminal to run **Clean Up** (`restic prune`) and **Verify** (`restic check`) on demand. Open **Destinations → `<Destination>`** and click **Run Maintenance Now…** in the **Maintenance** section (or, if retention is pending after a locked run, click **Apply Retention Now…** on the amber warning banner, or **Run Maintenance Now…** under **Backups → `<Backup>` → View full configuration**). Kestic opens a confirmation dialog that runs a dry-run preview first (showing data blocks to remove/keep and estimated space to free), lets you inspect the exact commands via **Show Command**, and then applies any pending retention rules, cleans up unused data (`prune`), and verifies the repository (`check`) once you confirm **Run Maintenance**.

**If multiple computers share one destination:** Several computers can back up to the same destination at the same time, but **Clean Up** (`restic prune`) needs exclusive access and temporarily blocks other computers from backing up. Because of this, whenever you connect a destination that already has snapshots from another computer, Kestic automatically sets scheduled maintenance to **Manual only** so your computers do not interrupt each other. Scheduled maintenance runs only on AC power and unmetered networks; you can adjust schedules anytime under **Destinations → `<Destination>` → Edit maintenance schedule**.

For deeper repository maintenance details, see the [official restic working-with-repositories guide](https://restic.readthedocs.io/en/stable/045_working_with_repos.html).

## Reading run history, logs, and commands

Open **History** to review every backup, maintenance, and restore run (filter by backup, **Issues**, **Maintenance**, or search text; press `Ctrl+R` or `F5` anywhere in Kestic to refresh the active view):

- **Result:** Shows whether the run succeeded, how long it took, and how many files and how much data were processed (or snapshots removed and space freed during maintenance), plus recovery actions and **Help** links if an error occurred.
- **Log:** Shows easy-to-read log entries with filters (**All**, warnings, errors), search (`Ctrl+F`), automatic scrolling for active runs (pausing when you scroll up), and **Copy Log**.
- **Commands:** Shows the exact `restic` commands and environment variable names (never secret values) executed during that run. You can also preview commands before running them via **Show Command** in action dialogs and `⋮` menus anywhere in Kestic.
