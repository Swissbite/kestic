---
title: Destinations
description: Supported backup destination types in Kestic with concrete examples — USB drives, local folders, SFTP, REST, S3, and Generic restic URLs.
section: guides
order: 23
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

A **Destination** holds a restic repository. Kestic supports six destination categories, validates addresses and credentials before saving, and checks availability before starting scheduled runs.

> **Which destination should I pick?**
>
> - **Easiest start:** **External Drive / USB** — plug in a dedicated USB drive and keep it separate from your laptop when not backing up.
> - **Second internal disk:** **Folder / Other Disk** — convenient, but remember that keeping your *only* backup on the same internal disk as your files will not protect you if that disk fails or the computer is stolen.
> - **Off-site / remote backups:** **NAS / Server via SSH (SFTP)**, **REST Server**, **S3-Compatible Storage**, or **Generic restic URL** (Backblaze B2, Azure, Google Cloud, Swift, or `rclone`).

## Supported destination types

### External Drive / USB

Best starting choice for most desktop and laptop users.

1. Plug in your USB drive (if KDE Plasma asks whether to mount/open it, mount it first).
2. In Kestic, choose **External Drive / USB** and select your drive from the list.
3. Choose a folder on the drive (or accept the proposed path), set your **Backup password**, and click **Test Connection**.

Kestic recognizes the drive itself (by its unique file system ID / UUID), so it finds the right drive even if its mount folder changes.

- **Automatic plug-in backups:** Under **Backup → Schedule**, you can choose **When drive is connected** with a configurable **Minimum interval** (`1`–`720` hours, default `24` hours) so a backup starts automatically whenever you plug in and mount the drive. Other schedules also wait quietly until the drive is connected.
- **Calm offline status & unplugged reminder:** While your USB drive is unplugged, Kestic calmly shows **Drive not plugged in** and never marks the backup **overdue**. For any scheduled backup (other than **Manual only**), a gentle reminder appears by default after **14 days** without connection (**Drive not plugged in for N days**, plus a reminder notification at most once every **7 days**). You can customize this threshold (`1`–`365` days) under **Backup → Schedule → Monitoring → Unplugged drive:**.
- **Ejection protection & Safely Remove:** While any backup, restore, or maintenance run is active on a USB drive, Kestic keeps the drive busy so it cannot be accidentally ejected mid-run. After a backup finishes cleanly and no queued or due follow-up work remains on the drive, Kestic sends a desktop notification (**Backup on “`<Drive or Destination>`” finished** — *You can safely remove the drive now.*, using the drive's label or destination name) with a **Safely Remove** action. You can also click **Safely Remove** directly on the Overview card (after a successful backup), on the Backup detail page, or on the Destination detail page. Kestic cleanly unmounts the partition (never forcing an unmount if another app is still using files), locks any LUKS encrypted container, and powers off or ejects the physical drive once no other partitions on it remain mounted.
- **Wrong-drive protection (UUID mismatch):** Because Kestic identifies the drive by its unique filesystem UUID, plugging a *different* drive into the same mount folder triggers a **Different drive connected** notice and pauses backups to that destination until the original drive is plugged in (see [Troubleshooting](../troubleshooting/index.md#different-drive-connected-usb-uuid-mismatch)).
- **Store-bought USB drives:** Drives formatted with `exFAT` or `NTFS` usually work out of the box on KDE Plasma as long as they are mounted writable for your user.
- **Dedicated Linux backup drives:** `ext4`, `btrfs`, or `xfs` are the most reliable file systems for long-term backups. Avoid `FAT32` (it cannot store files larger than 4 GB). If a new drive comes formatted as `FAT32` and is dedicated to Linux backups, you can reformat it to `ext4` using KDE Partition Manager *(warning: formatting erases all existing files on the drive)*.

### Folder / Other Disk (Local Folder)

Stores the repository at any path on a locally mounted disk — for example a second internal SSD or a permanently mounted data partition.

- **Example Path:** `/mnt/backup-disk/kestic-repo`
- **Self-exclusion safety:** If a local destination folder lies inside one of your backup sources, Kestic excludes that repository folder automatically so a backup can never back up itself.

### NAS / Server via SSH (SFTP)

Connects to a NAS, home server, or storage box over SSH using restic's `sftp:` backend.

- **Example fields:**
  - **Host:** `nas.local` (or `backup.example.com` or an IP address)
  - **Port:** `22` (default)
  - **User:** `backup`
  - **Path:** `/srv/backups/laptop`
  - *(Resulting restic URL: `sftp://backup@nas.local:22//srv/backups/laptop`)*
- **SSH authentication:** Kestic uses your SSH key or running `ssh-agent` (no interactive SSH passwords). Copy your public key to the server first:

  ```bash
  ssh-copy-id backup@nas.local
  ```

  If your private key has a passphrase, load it into `ssh-agent` (`ssh-add`) or your KDE Plasma SSH agent setup so unattended runs can connect.
- **Host-key trust:** On first connection to a new server, Kestic displays the server's SHA-256 **Fingerprint** and asks you to verify it via **Trust Server…**, storing trusted keys in Kestic's own `known_hosts` file. If a server's key ever changes later, Kestic blocks the connection until you investigate and confirm it.

### REST Server

Connects to a [restic `rest-server`](https://github.com/restic/rest-server) over HTTPS (recommended) or HTTP (only on a trusted private network).

- **Example URL:** `https://backup.example.com:8000/alice/`
  *(Enter a plain `https://…` or `http://…` URL without `rest:` or inline `user:pass@` — Kestic prepends `rest:` automatically and passes credentials securely via `RESTIC_REST_USERNAME` and `RESTIC_REST_PASSWORD`.)*
- **Authentication:** Optional username and password (stored in KWallet / Secret Service).
- **Self-signed or private CA certificates:** If your `rest-server` uses an internal certificate authority, follow [Own server with own certificate](./custom-certificate.md).

### S3-Compatible Storage

Connects to Amazon S3 or any S3-compatible provider (such as MinIO, Hetzner Object Storage, Wasabi, Cloudflare R2, or Scaleway).

- **Example fields:**
  - **Endpoint:** `https://s3.eu-central-1.amazonaws.com` (or `https://minio.local:9000`)
  - **Bucket:** `my-kestic-backups` (3–63 lowercase letters, digits, dots, or hyphens)
  - **Path (optional):** `laptop` (subfolder prefix inside the bucket)
  - **Region (optional):** `eu-central-1` (passed as `AWS_DEFAULT_REGION`)
  - **Access key** & **Secret key:** Stored securely in KWallet / Secret Service.
  - *(Resulting restic URL: `s3:https://s3.eu-central-1.amazonaws.com/my-kestic-backups/laptop`)*

### Generic restic URL (Backblaze B2, Azure, Google Cloud, Swift, and rclone)

Under **Cloud Storage** (**Backblaze B2**, **Azure**, **Google Cloud**, **Swift**) and **Cloud Services via rclone** (**rclone**), Kestic uses restic's **Generic restic URL** form with explicit per-destination environment variables:

| Backend | Example input in Kestic | Typical environment variables |
| --- | --- | --- |
| **Backblaze B2** | `b2:my-bucket:laptop` | `B2_ACCOUNT_ID`, `B2_ACCOUNT_KEY` (secret) |
| **Azure Blob Storage** | `azure:backups:/laptop` | `AZURE_ACCOUNT_NAME`, `AZURE_ACCOUNT_KEY` (secret) or `AZURE_ACCOUNT_SAS` (secret) |
| **Google Cloud Storage** | `gs:my-bucket:/laptop` | `GOOGLE_PROJECT_ID`, `GOOGLE_APPLICATION_CREDENTIALS` |
| **OpenStack Swift** | `swift:backups:/laptop` | `OS_AUTH_URL`, `OS_USERNAME`, `OS_PASSWORD` (secret), … |
| **rclone** | `gdrive:Backups/laptop` *(Kestic adds `rclone:` automatically)* | Requires `rclone` installed on your system and a remote configured via `rclone config` |

Mark credential variables as **secret** so Kestic keeps their values only in KWallet / Secret Service and never writes them to `config.toml`. Before running restic, Kestic clears inherited backend credentials from your shell environment so backups never accidentally write to a different cloud account.

For all backend-specific variables and URL formats, see the [official restic repository preparation guide](https://restic.readthedocs.io/en/stable/030_preparing_a_new_repo.html).

## Connecting an existing non-Kestic repository

Already have a restic repository created from the command line or another tool? You can connect it safely in Kestic:

1. On the Welcome screen, click **Connect Existing Backup…** — or open **Destinations → Add Destination…**, choose the matching destination type, enter the destination details, and click **Test Connection** (Kestic automatically detects the existing repository and asks for its password; in **Expert Mode** you can also pick **Connect existing repository** explicitly).
2. Enter the repository's password and click **Test Connection** to verify access.
3. Existing snapshots without Kestic tags appear under **Snapshots → Other snapshots**, where you can browse, mount, compare, and restore them. Kestic keeps them read-only unless you opt in to unassigned retention or use guided cleanup, and new Kestic backups you add to the same destination use their own `kestic:<backup-id>` tags (see [Core concepts](../explanation/concepts.md#coming-from-restic)).

## Editing or removing a destination

- **Edit Connection…** (`⋮` menu on a destination): Update the host, path, credentials, or name if your server moved or credentials changed. When connecting an existing repository, you can also open **Update Saved Password…** directly from **Edit Connection…** (as well as under **Destinations → Security**) to update the password saved on this computer without changing the repository's own password. Kestic checks the repository ID and refuses to silently switch an existing destination to a *different* repository — use **Add as New Destination…** if you want to connect a separate repository.
- **Remove Destination…** (`⋮` menu): Removes the destination from Kestic's configuration **without deleting any files or snapshots on the storage**. You must remove any backups linked to that destination from Kestic first.

## Append-only destinations

Destinations configured in append-only (immutable) mode are **not supported** in the current version of Kestic because retention and maintenance run `restic forget` and `restic prune`. See [Known limitations](../reference/known-limitations.md#append-only-destinations) for details.
