---
title: Move to a new computer & recovery kit
description: Create and store a recovery kit, change your repository password, take over existing backups on a new computer, or access a repository with restic directly.
section: guides
order: 22
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Your encrypted backups are only useful if you can still open them after your computer breaks, is stolen, or is replaced. That is what the **Recovery kit** is for: an independent spare key stored outside this computer.

> **Important warnings before you start:**
>
> - **Losing both keys means permanent data loss:** If you lose **both** your **Backup password** and your **Recovery kit**, nobody can decrypt your repository.
> - **Server and cloud login credentials are not stored in the recovery kit:** The recovery kit contains the repository location, your **Recovery passphrase**, and recovery instructions — it intentionally does **not** include server or cloud login credentials (such as S3 access/secret keys, REST username/password, SSH private keys, or other custom server login details). *(If you only use a USB drive or local folder, there are no extra login credentials.)* For remote destinations, store those credentials safely alongside your recovery kit so you can reconnect in an emergency.

## Create and save a recovery kit

Kestic creates a recovery kit during first-backup setup, and you can create or renew one anytime later:

1. Open **Destinations**, select your destination, and open **Recovery Kit** under the **Security** section.
2. Kestic generates a long, random **Recovery passphrase**, adds it as an independent key to the repository (`restic key add`), and verifies that the new key unlocks the repository.
3. Save the recovery kit **outside** this computer using one of two options:
   - **Save to Removable Media…:** Kestic detects connected USB sticks and removable drives, saves `kestic-recovery-kit.txt` so only your user account can read it (`0600` permissions), **verifies the saved file by reading it back**, warns you if the chosen drive is inside one of your backup sources, and reminds you to safely eject the drive afterwards.
   - **Save as File…:** Save the kit file into an encrypted password manager, copy it to another trusted device, or print it out and store the paper copy in a secure physical location.

> Never keep your only recovery kit on the same computer, on the same backup drive, or inside the same repository it unlocks.

## Test your recovery kit and set reminders

You can verify at any time that your offline recovery kit is readable and still unlocks your repository — without changing anything on the destination and without saving the passphrase:

1. Open **Destinations → `<Destination>` → Security → Recovery Kit**.
2. Click **Test Recovery Kit…**, enter the **Recovery passphrase** from your stored kit, and click **Test Kit**.
3. Kestic checks that the passphrase unlocks the exact recovery key recorded for this destination and reads the latest snapshot metadata (`--no-lock`), then clears the passphrase from memory immediately. It distinguishes between a matching recovery kit, a different valid repository password (such as your everyday backup password), and a wrong passphrase, and records the **Last tested on `<date>`** timestamp on success.

**Optional periodic test reminder:** Open **☰ → Configure Kestic…** and set **Recovery kit test reminder:** to **Every 6 months** or **Every 12 months** (default: **Off**). When a kit has not been tested within that interval, Kestic displays a calm informational banner on the **Overview** and on the **Recovery Kit** page with **Test Recovery Kit…** and **Later** (which snoozes the reminder for **30 days** without blocking backups).

## Change your repository password

If you want to change your everyday **Backup password** (for example, because you think someone might have seen it or as a routine security precaution):

1. Open **Destinations**, select your destination, and under **Security** click **Change Repository Password…**.
   *(This changes the actual password on the backup destination. If you already changed the password on another computer and just need to tell Kestic the new one, use **Update Saved Password…** right above it under **Security** instead.)*
2. Enter your new **Backup password** and click **Change Password**.
3. Kestic only swaps out the lock on your backup — like changing the lock on a safe without moving anything inside. It takes just a few seconds and does **not** re-encrypt or re-upload your backup data. It works in safe steps so a power cut or network drop cannot lock you out:
   - adds and verifies the new everyday key (`restic key add`),
   - saves the new password in your **Password store** (KWallet / Secret Service) and reads it back to verify, and
   - removes only the old everyday key (`restic key remove`).

**What stays valid and what changes:**

- Your offline **Recovery kit stays valid** — its independent key is never touched.
- **Other computers** that connect to the same repository with the old everyday password will need **Update Saved Password…** (under **Destinations → Security**) after you change it.
- **Pending old-key removal:** If removing the old key fails (for example, due to a temporary disconnect or a server set to block deletions in append-only mode), the new password is already active and Kestic shows a warning banner under **Security** with a **Remove Old Key** button so you can finish cleanup once the issue is resolved.

<h2 id="adopt-backups-on-a-new-computer">Take over backups on a new computer</h2>

When you move to a new computer or reinstall your system:

1. Install Kestic on the new computer.
2. On the Welcome screen, click **Connect Existing Backup…**. *(Already have another backup in Kestic? Open **Destinations → Add Destination…**, enter your destination details, and click **Test Connection** so Kestic detects the existing repository automatically. In **Expert Mode**, you can also choose **Connect existing repository** directly.)*
3. Select your USB drive or folder — or, for a remote server or cloud destination, enter its address and login details (such as your REST login, S3 keys, or SSH key).
4. Unlock the repository:
   - **With your Recovery kit:** Paste the **Recovery passphrase** from the kit and check **This is a recovery passphrase**.
     - Normally (on any drive or server that allows changes), Kestic automatically creates a **brand-new everyday Backup password**, adds it to the repository, and saves *that* password in your **Password store** (KWallet / Secret Service). Your **Recovery passphrase** is never left saved on the computer, and your **Recovery kit** stays active as your spare key.
     - If Kestic finds an older everyday password from your previous computer, it offers **Remove Old Backup Password?** so you can disable the old computer's access (for example if it was lost or stolen) — or keep it if you still use the old computer.
     - If the destination does not allow changes (for example, a read-only drive or a server that blocks modifications), Kestic connects in **read-only mode** so you can still browse and restore your files.
   - **With your existing Backup password:** Enter your current **Backup password** directly (leave **This is a recovery passphrase** unchecked) to save it into your **Password store** (KWallet / Secret Service).
5. Once connected, open **Destinations**, select your destination, and under **More** click **Take backups over from this destination** (or follow the prompt shown on the Overview).
6. Kestic reads the **Metadata snapshots** (`kestic-meta:<backup-id>`, containing only your backup settings — no passwords or credentials) in the repository and lists the backups it found. Select the ones you want and click **Take Over Selected** → **Take Over**.

**Different username or home folder on the new computer:** If your username or home folder path changed on the new computer (for example from `/home/alice` to `/home/alicia`), Kestic automatically updates your backup source folders and exclude rules inside your home folder to match the new path. Paths outside your home folder are left unchanged so you can review them.

You can now restore files immediately or continue scheduled backups seamlessly on the new computer.

## Terminal use alongside Kestic

*Optional — you never need a terminal for everyday Kestic use.*

If you have Kestic installed and want to run `restic` commands directly in a terminal (for example `restic stats`, `restic mount`, or a custom `restic` flag):

1. Open **Destinations**, select your destination, open the `⋮` menu, and choose **Copy Shell Environment**.
2. Open a fresh terminal window and paste the copied lines.

Kestic copies an `unset -v` line (clearing any conflicting variables from your shell) followed by `export RESTIC_REPOSITORY=…`, `export RESTIC_PASSWORD_COMMAND='kestic secret get <id>'`, and any backend variables. Your password is fetched on demand from KWallet / Secret Service through `kestic secret get` and is never pasted in plain text. Because this uses `kestic secret get`, **Copy Shell Environment requires Kestic on the machine**.

## Emergency access without Kestic

If Kestic is **not installed** (for example on a rescue USB stick, a server, macOS, or Windows), you can open your repository anytime with plain `restic` and your **Recovery kit**:

1. Install [restic](https://restic.net/) (`0.18.0` or newer recommended).
2. Set any server or cloud credentials your storage requires (for example `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY` for S3, or your SSH key for SFTP).
3. List snapshots using the repository URL printed in your recovery kit and enter your **Recovery passphrase** when prompted:

```bash
restic -r <repository-url> snapshots
```

4. Pick a **data snapshot ID** tagged `kestic:<backup-id>` — **skip** the small metadata snapshots tagged `kestic-meta:<backup-id>` (those contain only Kestic's backup configuration, not your files) — and restore it:

```bash
restic -r <repository-url> restore <snapshot-id> --target ./restored-files
# Or restore the newest snapshot for a specific Kestic backup tag:
restic -r <repository-url> restore latest --tag kestic:<backup-id> --target ./restored-files
```

For full command-line recovery details, see the [official restic restore documentation](https://restic.readthedocs.io/en/stable/050_restore.html).
