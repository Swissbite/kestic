---
title: Move to a new computer & recovery kit
description: Create a recovery kit, keep it safe, and adopt your existing backups on a new machine.
section: guides
order: 22
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

A **Recovery kit** is an independent restic key added to your repository so you can always recover your data even if your computer is lost or your password store is gone.

## Create a recovery kit

1. Open **Destinations**, select your destination, and open **Recovery kit**.
2. Kestic adds a dedicated key to the repository, verifies it with `restic snapshots`, and exports a recovery kit file containing:
   - the repository location,
   - the recovery key password, and
   - instructions for opening the repository.
3. Save the recovery kit in a safe place **outside** this computer (for example, a password manager, an encrypted USB stick, or a printed copy in a secure location).

> Never store your only recovery kit inside the same computer or the same repository it unlocks.

## Adopt backups on a new computer

1. Install Kestic on the new computer and open **Destinations → Add destination** (or **New computer / Adopt backups** in onboarding).
2. Choose **Connect existing repository**, enter the destination details, and unlock it with your **Backup password** or **Recovery kit**.
3. Kestic reads the **Metadata snapshots** (`kestic-meta:<backup-id>`) stored in the repository and shows the backups found there.
4. Select the backups you want to adopt. Kestic restores their configuration (sources, exclude rules, schedule, retention) and links them to your new machine so you can restore files or continue backing up right away.

If you ever need to access your repository without Kestic, you can also open **Shell environment** on the destination to copy `RESTIC_REPOSITORY`, `RESTIC_PASSWORD_COMMAND`, and backend variables for use with `restic` in a terminal.
