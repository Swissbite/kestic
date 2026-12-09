---
title: Schedule and retention
description: Automatic backup schedules (hourly to multi-day), run conditions, pausing, retention rules, repository maintenance, and run logs.
section: guides
order: 25
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Kestic's **Background service** (`kestic daemon`) starts with your KDE Plasma session and runs scheduled backups, retries, and repository maintenance automatically — even when the main Kestic window is closed. *Kestic's defaults already work well for most people; you only need these settings if you want to customize them.*

## Schedule

Every new backup defaults to **Daily at `12:00`**. Under **Backup → Schedule**, you can choose:

- **Every n hours (`1`–`23` hours):** Runs at regular hourly intervals (`1` to `23` hours), aligned cleanly to fixed UTC intervals so daylight-saving clock changes never skip or double-run a backup.
- **Daily:** Runs once per day at your chosen local time.
- **On specific weekdays:** Runs on selected days of the week at your chosen time.
- **Every n days (`2`–`365` days):** Runs every N days at your chosen time.
- **Manual only:** Never starts automatically; you trigger runs with **Back Up Now**.

### Sleep, shutdown, retries, and overdue alerts

- **Sleep and shutdown catch-up:** If your laptop goes to sleep or Plasma shuts down during a backup, Kestic cleanly signals `restic` to stop and release its repository lock. When your computer wakes up or starts again, Kestic catches up missed scheduled slots with **at most one catch-up run** (covering the latest missed slot) once your destination and run conditions are ready.
- **Automatic retries (backoff):** If a scheduled run hits a temporary failure (such as a locked repository or offline server), Kestic retries automatically after **5 minutes**, **15 minutes**, and **60 minutes** before waiting for the next regular scheduled slot.
- **Overdue threshold:** If a backup misses **2 scheduled slots** in a row without a successful run (the default threshold, configurable globally in **Configure Kestic…** or overridden per backup), Kestic marks it **overdue** on the Overview and sends a persistent Plasma notification.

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

**How retention works in plain English:** Without retention, backups would accumulate snapshots forever. With **Retention**, Kestic keeps dense snapshots of recent days (when you are most likely to notice a mistake) and thinner snapshots further back in time (so you can still recover a file from months ago). Because `restic` stores each changed block only once (deduplication), keeping the **Standard** preset (`7 daily + 4 weekly + 12 monthly = up to 23 snapshots`) does **not** take 23× the disk space — only the changes are stored.

**When retention runs:** Kestic runs `restic forget` automatically **right after each successful backup**, removing expired snapshots from the snapshot list immediately (if temporarily blocked by a repository lock, Kestic marks retention pending and retries on the next run). Actual storage space on disk is reclaimed later by scheduled **Clean Up (`restic prune`)** under Maintenance below.

Choose a preset or customize your rules under **Backup → Retention**:

| Preset | Kept snapshots |
| --- | --- |
| **Standard** *(default)* | **7 daily, 4 weekly, 12 monthly** |
| **Economical** | **7 daily, 4 weekly** |
| **Long** | **7 daily, 4 weekly, 12 monthly, unlimited yearly** |
| **Custom** | Any combination of counts (last / hourly / daily / weekly / monthly / yearly, numeric or `unlimited`) and calendar time spans (`--keep-within*`, such as `30d`) |

### How combined rules interact

- **Any matching rule keeps a snapshot:** When multiple retention rules are active, a snapshot is kept as long as **at least one** rule matches it. For example, with **Standard** (7 daily, 4 weekly, 12 monthly), Kestic keeps the newest snapshot from each of the last 7 days that had a backup, plus the newest from each of the last 4 weeks, plus the newest from each of the last 12 months.
- **Counts vs. calendar spans:** Count rules (`7 daily`, `4 weekly`, etc.) count **periods that actually have a backup** — if your laptop is turned off for two weeks on vacation, your older snapshots are **not** wiped out. Time-span rules (for example keeping everything within `30d`) count calendar time backwards from your newest snapshot.
- **Built-in safety protections:**
  - Kestic always requires at least one active keep rule (and never passes `--unsafe-allow-remove-all`), so your newest snapshot is always protected.
  - Retention groups snapshots per backup by tag (`kestic:<backup-id>`, `--group-by tags`, so changing computer names or paths after adopting a backup does not split retention) and explicitly protects **Metadata snapshots** (`kestic-meta:*`, see [Core concepts](../explanation/concepts.md#metadata-snapshots)) and any snapshot shared by multiple backups.
  - Before saving changes, Kestic shows an interactive preview explaining **which rule keeps each snapshot**.

For full details on restic's retention algorithm, see the [official restic forgetting-snapshots documentation](https://restic.readthedocs.io/en/stable/060_forget.html).

## Maintenance

Removing old snapshots with `forget` updates the snapshot list, while **Maintenance runs** reclaim freed storage space and check repository integrity on each destination:

- **Clean Up (`restic prune`):** Default **weekly on Sunday at `12:00`**. Permanently deletes leftover data blocks that are no longer needed by any remaining snapshot, freeing up space on your drive or server.
- **Verify (`restic check`):** Default **monthly on the first Sunday at `12:00`**. Verifies repository structure, snapshots, and indexes for corruption. Scheduled Verify runs plain `restic check` (without `--read-data`), so it avoids downloading your backup data — keeping cloud bandwidth/egress low. If you ever want a full or sampled data-pack read check (`restic check --read-data` or `--read-data-subset`), you can run it via [Copy Shell Environment](./new-computer.md#terminal-use-alongside-kestic).

**Shared destinations and locks:** Unlike backup runs (which use shared locks so multiple computers can back up safely to the same repository), `restic prune` requires an **exclusive lock** that temporarily blocks other machines. When you connect a destination that already holds snapshots from another computer, Kestic automatically switches scheduled maintenance to **Manual only** so computers do not interrupt each other. Scheduled maintenance runs only on AC power and unmetered networks; you can adjust schedules or run **Clean Up** and **Verify** manually anytime under **Destinations**.

For deeper repository maintenance details, see the [official restic working-with-repositories guide](https://restic.readthedocs.io/en/stable/045_working_with_repos.html).

## Reading run history, logs, and commands

Open **History** to review every backup, maintenance, and restore run:

- **Result:** Summarizes status, duration, files and bytes processed (or snapshots removed and space freed during maintenance), plus recovery actions and **Help** links if an error occurred.
- **Log:** Displays structured, human-readable log entries (summarizing raw restic JSON output) with severity filters (**All**, warnings, errors), in-log search (`Ctrl+F`), and **Copy Log**.
- **Commands:** Shows the exact `restic` commands and environment variable names (never secret values) executed during that run. You can also preview commands before running them via **Show Command** in action dialogs and `⋮` menus anywhere in Kestic.
