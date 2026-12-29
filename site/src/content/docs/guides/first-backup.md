---
title: Set up your first backup
description: Step-by-step guide to installing restic, creating your first encrypted backup, saving a recovery kit, and verifying it ran.
section: guides
order: 20
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Kestic takes you from a fresh install to your first encrypted backup and recovery kit in one guided flow — no terminal commands required. Across five short steps, you only really need to decide two things: **where to store your backup** and a **backup password** — Kestic prepares safe defaults for everything else.

## Before you start

- **Decide where to store your backup:** For most people, an **external USB drive** is the easiest starting point; a home network drive (NAS) or cloud storage is great if you also want an off-site copy. Backing up only to a folder on the same internal hard drive protects against accidental file deletion, but it will not protect you if that drive fails or the computer is lost.
- **Check restic (automatic on first launch):** When Kestic opens, it checks whether **restic 0.18.0 or newer** (the backup engine Kestic uses) is installed on your system. If it is missing or too old, a banner appears right on the Welcome screen offering to download the official release (**Managed by Kestic**) — click **Download restic** and Kestic downloads it and automatically verifies its digital signature and checksum to make sure the file is genuine and untouched. You can change the restic source later in **☰ → Configure Kestic…**.

When you are ready, click **Set Up First Backup…** on the Welcome screen to start the 5-step setup wizard.

## 1. Choose what to back up

- By default, Kestic backs up your **home folder** and skips temporary clutter (app caches in your home folder's `.cache`, **Downloads**, standard cache folders, trash folders, and other connected drives).
- Click **Choose Other Folder…** if you want to back up a different folder instead.
- **Note about Downloads:** Your **Downloads** folder is skipped by default. If you keep important files there, you can change the excluded folders on Step 5 (or anytime later under **Backup → Exclude Rules**).

## 2. Pick a destination type

Choose where your encrypted backups will be stored — **External Drive / USB** is the easiest choice for getting started, alongside **Folder / Other Disk**, **NAS / Server via SSH**, **REST Server**, **Cloud Storage**, and **Cloud Services via rclone**. See [Destinations](./destinations.md) for step-by-step setup examples for every type.

## 3. Enter destination details and test the connection

1. Enter a friendly name and pick your drive, folder, or server details (plus any server or cloud login credentials if you chose a remote destination).
2. Click **Test Connection** (or **Next**) so Kestic can verify that it can reach your destination.

## 4. Set a backup password and save your recovery kit

1. Enter and confirm a strong **Backup password**. This encrypts your backup and is saved securely in KDE's built-in password manager (**KWallet** / Secret Service) so automatic backups can run without asking for a password every time.
   - Passwords cannot start or end with a space or include hidden characters (such as tabs or line breaks), so the password you remember always matches what `restic` expects if you ever recover manually.
2. Save your **Recovery kit** right on the same step. Because your everyday **Backup password** lives inside KWallet on *this* computer, Kestic creates a separate spare key — your **Recovery kit** — so you can still unlock your backups if this computer is lost or its disk fails:
   - **Save to Removable Media…:** Saves the kit onto a separate USB stick, verifies the file by reading it back, and reminds you to safely eject the drive.
   - **Save as File…:** Saves the kit file so you can store it in a password manager, copy it to another device, or print it out on paper and keep it in a safe place.
3. Confirm that you have stored the recovery kit safely before clicking **Next**. See [Move to a new computer & recovery kit](./new-computer.md) for full details.

> **Important:**
>
> - If you lose **both** your **Backup password** and your **Recovery kit**, your backups **cannot be decrypted**.
> - Never store your only recovery kit on this computer or on the same backup drive it unlocks.
> - If you use a remote server or cloud destination, save those login credentials (server password, S3 keys, or SSH key) alongside your recovery kit — they are **not** stored inside the kit file.

## 5. Review defaults and run your first backup

Review the **Summary** step before copying anything:

- **Estimated size:** Kestic calculates how many files and how much space your first backup will cover so you know what to expect.
- **Not backed up (`Change…`):** Review the skipped folders (including **Downloads**) and adjust [Exclude rules](./exclude-rules.md) right here if needed.
- **Pre-configured safe defaults:**
  - **Schedule:** Daily at **12:00** (automatically catches up if your computer was asleep or turned off).
  - **Run conditions:** On laptops, automatic backups wait until you are plugged into **AC power** (and connected to a network for remote destinations).
  - **Retention:** **Standard** preset — keeps **7 daily, 4 weekly, and 12 monthly** snapshots.
  - **Maintenance:** Automatic weekly cleanup (**Clean Up**) and monthly health check (**Verify**) on the destination.

You can adjust any of these later under [Schedule and retention](./schedule-and-retention.md). Click **Back Up Now** to create the repository and start your first encrypted backup right away (or **Save, Back Up Later** to save the setup without starting immediately).

## What happens after your first backup

- **Follow progress and live errors:** Kestic shows progress inside the app, in the **System Tray**, and in KDE Plasma's **Progress view** (notification area). If `restic` cannot read individual files while a backup is running, a live error count (`· 1 error` / `· N errors`) appears right alongside the progress so you spot problems immediately without waiting for the run to end. The first backup copies all selected files; later backups are much faster because restic only stores what changed.
- **Honest overall & tray status:** The **Overview** headline and **System Tray** reflect both backup health and destination health. Even when all backups are up to date or set to **Manual only**, destination problems such as a rejected saved password, a stale lock, or a failed maintenance or integrity check are reported as a warning count (for example, *1 destination has a problem*) so you notice them right away.
- **Safely remove an external USB drive:** While a backup is running on an external USB drive, Kestic protects the drive against accidental ejection. As soon as all runs on the drive finish, a desktop notification lets you know you can unplug it and offers **Safely Remove** directly — or click **Safely Remove** on the Overview card, Backup detail page, or Destination detail page (which cleanly unmounts the partition, locks any LUKS encryption, and powers off or ejects the drive when no other partitions remain mounted).
- **Close the window safely:** Closing the main Kestic window (`×`, `Ctrl+W`, or `Ctrl+Q`) does **not** stop backups. Kestic's **Background service** (`kestic daemon`) keeps running scheduled backups and stays available from its icon in the **System Tray** (near your clock) — left-click the icon to show or hide the window. To stop the background service completely, right-click the **System Tray** icon and choose **Quit Kestic…**.
- **Inspect runs and commands:** Open **History** to inspect any run (with filters for backup, **Issues**, and **Maintenance**) — the **Result** tab shows how many files and how much data were backed up, the **Log** tab shows readable entries with filtering and `Ctrl+F` search, and **Commands** (or **Show Command** in `⋮` menus) shows the exact `restic` command Kestic ran. Press `Ctrl+R` or `F5` anytime to refresh the active view.
- **Automatic updates in KDE Discover:** If you enabled Kestic's software update source during installation, future updates appear automatically in **KDE Discover** and your normal system updates (Kestic does not check for updates on its own in the background). See [Frequently asked questions](../faq.md#how-do-i-keep-kestic-up-to-date) for details.
