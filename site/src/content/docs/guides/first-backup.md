---
title: Set up your first backup
description: Step-by-step guide to installing restic, creating your first encrypted backup, saving a recovery kit, and verifying it ran.
section: guides
order: 20
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Kestic takes you from a fresh install to your first encrypted backup and recovery kit in one guided flow — no terminal commands required. You only need to choose two things: **where to store your backup** and a **backup password**. Kestic already has safe defaults for everything else.

## Before you start: choose where to store your backup

Think briefly about **where** your backup will live. For most people, an **external USB drive** is the easiest starting point; a home NAS or cloud storage is great if you also want an off-site copy. Backing up only to a folder on the same internal hard drive protects against accidental file deletion, but it will not protect you if that drive fails or the computer is lost.

## 1. Check restic

On first launch, Kestic checks whether **restic 0.18.0 or newer** (the backup engine Kestic uses) is installed on your system. If it is missing or too old, Kestic prompts you to download the official release (**Managed by Kestic**) — click the download action and Kestic fetches it and verifies its cryptographic signature and checksum automatically to ensure it has not been tampered with. You can change the restic source later in **☰ → Configure Kestic…**.

## 2. Choose what to back up

On the Welcome screen, click **Set Up First Backup**.

- By default, Kestic backs up your **home folder** and skips temporary clutter (application caches in `$HOME/.cache`, Downloads, standard cache directories, trash folders, and other mounted drives).
- **Note:** Your **Downloads** folder is skipped by default. If you keep important files there, remove it from the exclude list during setup (or anytime later under **Backup → Exclude Rules**).
- You can pick a different source folder or adjust [Exclude rules](./exclude-rules.md) right in the wizard.
- Before copying anything, Kestic estimates how many files and how much space your first backup will cover so you know what to expect.

## 3. Pick a destination type

Choose where your encrypted backups will be stored — **External Drive / USB** is the easiest choice for getting started, alongside **Folder / Other Disk**, **NAS / Server via SSH**, **REST Server**, **Cloud Storage**, and **Cloud Services via rclone**. See [Destinations](./destinations.md) for concrete setup examples for every type.

## 4. Enter destination details and set a backup password

1. Enter a friendly name and pick your drive, folder, or server details.
2. Enter a strong **Backup password** — this encrypts your backup and is saved securely in KDE's built-in password manager (**KWallet** / Secret Service) so automatic backups can run without asking for a password every time.
   - Passwords must not start or end with spaces or contain control characters (such as tabs or newlines), so the password you remember always matches what `restic` expects if you ever recover manually.
3. Click **Test Connection** to verify that Kestic can reach your destination and set up the encrypted repository.

## 5. Save your recovery kit

Because your everyday **Backup password** is saved inside KWallet on *this* computer, Kestic creates a separate spare key — your **Recovery kit** — right during setup so you can still unlock your backups if this computer is lost or its disk fails.

- **Save to Removable Media…:** Saves the kit onto a separate USB stick, verifies the file by reading it back, and reminds you to safely eject the drive.
- **Save as File…:** Saves the kit file so you can store it in a password manager, copy it to another device, or print it out on paper and keep it in a safe place.
- Confirm that you have stored the recovery kit safely before continuing. See [Move to a new computer & recovery kit](./new-computer.md) for full details.

> **Important:**
>
> - If you lose **both** your **Backup password** and your **Recovery kit**, your backups **cannot be decrypted**.
> - Never store your only recovery kit on this computer or on the same backup drive it unlocks.
> - If you use a remote server or cloud destination, save those login credentials (server password, S3 keys, or SSH key) alongside your recovery kit — they are **not** stored inside the kit file.

## 6. Review defaults and run your first backup

Review the summary step — Kestic pre-configures safe defaults for you:

- **Schedule:** Daily at **12:00** (automatically catches up if your computer was asleep or turned off).
- **Run conditions:** On laptops, automatic backups wait until you are plugged into **AC power** (and connected to a network for remote destinations).
- **Retention:** **Standard** preset — keeps **7 daily, 4 weekly, and 12 monthly** snapshots.
- **Maintenance:** Automatic weekly cleanup and monthly integrity verification on the destination.

You can adjust any of these later under [Schedule and retention](./schedule-and-retention.md). Click **Back Up Now** to start your first encrypted backup.

## What happens after your first backup

- **Follow progress:** Kestic shows progress inside the app and in KDE Plasma's **Progress view** (notification area). The first backup copies all selected files; later backups are much faster because restic only stores what changed.
- **Close the window safely:** Closing the main Kestic window (`×`, `Ctrl+W`, or `Ctrl+Q`) does **not** stop backups. Kestic's **Background service** (`kestic daemon`) keeps running scheduled backups and stays reachable in the **System Tray**. To stop the background service completely, right-click the **System Tray** icon and choose **Quit Kestic…**.
- **Inspect runs and commands:** Open **History** to inspect any completed run — the **Result** tab summarizes transferred data, the **Log** tab shows readable entries with filtering and `Ctrl+F` search, and **Commands** (or **Show Command** in `⋮` menus) shows the exact `restic` command Kestic ran.
- **Automatic updates in KDE Discover:** If you accepted the Kestic repository option when installing Kestic, future updates appear automatically in **KDE Discover** and system updates with no in-app background checks. See [Frequently asked questions](../faq.md#how-do-i-keep-kestic-up-to-date) for details.
