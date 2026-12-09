---
title: Schedule and retention
description: Configure automatic backup schedules, run conditions, snapshot retention, and repository maintenance.
section: guides
order: 25
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Kestic's **Background service** (`kestic daemon`) runs your backups automatically according to your schedule and run conditions.

## Schedule

Each backup can run **hourly** (**every N hours**, from 1 to 23), **daily**, on **specific weekdays**, or **every N days** at a chosen time, or **manual only**.

- If your computer was turned off or asleep when a backup was due, Kestic catches up on the missed run as soon as the computer wakes up and the destination is available.
- If a backup misses multiple scheduled slots without a successful run, Kestic marks it as **overdue** in the overview and sends a notification.

## Run conditions

You can restrict automatic runs so they only start when:

- the computer is on **AC power** (not on battery), and/or
- the network connection is **unmetered** (skipping mobile hotspots or metered Wi-Fi).

## Retention (`forget`)

**Retention** controls how many historical snapshots Kestic keeps per backup:

- **Last N snapshots** (`--keep-last`), or
- **Time-based bands:** hourly, daily, weekly, monthly, and yearly counts (`--keep-hourly`, `--keep-daily`, etc.), or
- **Keep within a time span** (for example `--keep-within 30d`).

After each backup, Kestic runs `restic forget` for that backup's snapshots (`kestic:<backup-id>`).

## Maintenance (`prune` and `check`)

**Maintenance runs** keep the repository healthy and reclaim space from forgotten snapshots:

- **Clean up (`prune`):** Removes unreferenced data chunks left behind after `forget`.
- **Verify (`check`):** Verifies repository structure and optionally reads a subset of data packs to detect corruption.

Kestic schedules maintenance automatically per destination, and you can also trigger it manually from **Destinations**.
