---
title: Troubleshooting
description: Guide to every Kestic error message, common real-world issues, local self-diagnosis (Export Diagnostics…), and privacy-first bug reporting.
section: troubleshooting
order: 30
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Each section below matches an error reported by Kestic in notifications, run history, or destination connection tests. Clicking **Help** on an error banner inside Kestic jumps straight to the matching entry here.

<h2 id="wrong_password">Saved password does not match</h2>

**Code:** `wrong_password` (restic exit 12)

**Message:** *Saved password does not match*

**Cause:** The **Saved password** stored in your **Password store** (KWallet / Secret Service) does not unlock this repository — for example because the password was changed on another computer or mistyped earlier.

**What to do:**

- Click **Update Saved Password…** (shown directly on the Overview card, Backup detail, Run detail, or under **Destinations → Security**).
- Enter the current **Backup password** and click **Verify and Save**. Kestic verifies the password against the repository before updating KWallet. *(This updates only the password Kestic remembers; to change the actual password on the backup repository, use **Change Repository Password…** under **Destinations → Security** once unlocked.)*
- **Lost your everyday Backup password?** Do not use **Update Saved Password…** with your recovery passphrase. Instead:
  1. Remove the affected backups (**Remove from Kestic…**) and destination (**Remove Destination…**) from Kestic — your stored snapshots are not touched.
  2. Reconnect the destination with **This is a recovery passphrase** checked (see [Move to a new computer & recovery kit](../guides/new-computer.md#adopt-backups-on-a-new-computer)).
  3. Kestic automatically creates and saves a fresh everyday **Backup password** in KWallet (keeping your recovery kit offline) and lets you bring your backups back with **Take Backups Over**.

<h2 id="repo_missing">Repository is missing</h2>

**Code:** `repo_missing` (restic exit 10)

**Message:** *Repository is missing*

**Cause:** No backup repository was found at the folder, drive, cloud bucket, or server address you configured.

**What to do:**

- Check that the destination path, external drive mount, or server URL is correct and that the expected drive is connected and opened.
- If the destination is intentionally empty and you want to start a fresh repository, open **Destinations → `⋮` → Edit Connection…** (or **Add Destination**) and create a new repository.

<h2 id="locked">Repository is locked</h2>

**Code:** `locked` (restic exit 11)

**Message:** *Repository is locked*

**Cause:** Another `restic` process (on this machine or another computer sharing the repository) holds a lock, or a previous run crashed and left a stale lock behind.

**What to do:**

- If another backup or maintenance run is currently active, wait for it to finish — Kestic automatically retries after **5 minutes**, **15 minutes**, and **60 minutes**.
- If you are sure no other `restic` process is using the repository, click **Release Lock…** on the backup/run error banner or on the destination's stale-lock banner and confirm to remove the stale lock (`restic unlock`).

<h2 id="destination_unreachable">Destination unreachable, DNS failure, or timeout</h2>

**Code:** `destination_unreachable`

**Messages:**

- *Destination unreachable*
- *Destination name not found (DNS)*
- *The server does not respond. Check the address and test again.*

**Cause:** Kestic could not reach your external drive, network share, or server (for example, the drive is unplugged, the internet is down, or the server's web address could not be looked up via DNS).

**What to do:**

- Check your internet connection, local network, or VPN — or verify that your external USB drive is plugged in and opened.
- Double-check the server address, port, or folder path under **Destinations → `⋮` → Edit Connection…** and click **Test Connection**.

<h2 id="source_unavailable">Source unavailable</h2>

**Code:** `source_unavailable`

**Message:** *Source unavailable*

**Cause:** One or more folders in your **Sources** do not currently exist or are on a drive that is not connected or opened yet.

**What to do:**

- Plug in or open the drive containing the source folder, then retry.
- If the folder was intentionally moved or deleted, update the source path in the backup's settings.

<h2 id="auth_failed">Login to the destination failed</h2>

**Code:** `auth_failed`

**Messages:**

- *Login to the destination failed*
- *The server rejected the login with your SSH key. Copy your public key to the server with `ssh-copy-id`, or load the key into the `ssh-agent`. Then test again.*

**Cause:** The storage server or cloud provider rejected your login details (these are separate from your **Backup password**).

**What to do:**

- **REST or S3 destinations:** Check your username, password, or **Access key** and **Secret key** under **Destinations → `⋮` → Edit Connection…**.
- **SFTP destinations:** Copy your public SSH key to the server (`ssh-copy-id user@host`) or load your passphrase-protected key into `ssh-agent` (`ssh-add`), then click **Test Connection**.
- **Generic restic URL destinations:** Verify the secret environment variables configured on the destination.

<h2 id="incomplete_snapshot">Backed up — some files could not be read</h2>

**Code:** `incomplete_snapshot` (restic exit 3)

**Message:** *Backed up – except some files that Kestic could not read.*

**Cause:** `restic` created a valid snapshot of everything else, but could not read one or more files or folders (for example files owned by another account, virtual/mounted folders such as FUSE mounts that Kestic cannot access, or temporary files that vanished while the backup was running).

**What to do:**

- Open the run under **History → Result → Unreadable Files** (or in the **Log** tab) to see the exact paths that could not be read.
- If those files are temporary or unimportant (such as app caches), click **Open Exclude Rules…** on the warning banner — or exclude individual entries permanently right under **History → Result → Unreadable Files** via **Add to Exclude Rules…**.
- If those files are important, fix their read permissions for your user account and run **Back Up Now**.

<h2 id="retention_pending">Retention pending</h2>

**Code:** `retention_pending`

**Message:** *Backed up, retention not applied yet*

**Cause:** Your backup snapshot succeeded, but applying the retention policy (`restic forget`) could not complete (for example because the repository was temporarily locked).

**What to do:**

- No immediate action is required: Kestic automatically retries pending retention during the next backup or maintenance run.
- You can also apply pending retention right away via the amber warning banner's **Apply Retention Now…** on the destination's detail page, via the permanent **Run Maintenance Now…** button in the **Maintenance** section, or via **Backups → `<Backup>` → View full configuration → Run Maintenance Now…** (each opens a confirmation dialog with dry-run preview and **Show Command**).

<h2 id="append_only">Destination only allows appending</h2>

**Code:** `append_only`

**Message:** *The destination only allows appending. Retention cannot remove old snapshots here.*

**Cause:** The destination server is set to allow adding new data only and blocks deleting anything (append-only or immutable mode, often returning an `HTTP 403` permission error when Kestic runs `restic forget`, `restic prune`, or `restic key remove`).

**What to do:**

- Append-only / immutable destinations are not supported in the current version of Kestic; see [Known limitations](../reference/known-limitations.md#append-only-destinations).
- If you want Kestic to manage retention and maintenance on this destination, disable append-only mode on the server (or switch to a standard writable destination).

<h2 id="cancelled">Run cancelled</h2>

**Code:** `cancelled`

**Message:** *Cancelled by user*

**Cause:** You cancelled the run manually, or Kestic cleanly interrupted it because the computer went to sleep or shut down.

**What to do:**

- Start the run again manually with **Back Up Now**, or let Kestic catch up automatically at the next opportunity.

<h2 id="secret_store_locked">Password store is locked</h2>

**Code:** `secret_store_locked`

**Message:** *The password store (KWallet) is locked. Kestic cannot access the destinations.*

**Cause:** Your desktop **Password store** (KDE's KWallet / Secret Service) is locked, so Kestic cannot read your saved **Backup password** or server login details.

**What to do:**

- Click **Unlock…** in the notification or window banner to trigger the Secret Service / KWallet unlock prompt. Kestic resumes automatically once unlocked.

<h2 id="restic_unavailable">restic missing or too old</h2>

**Code:** `restic_unavailable`

**Messages:**

- *restic is unavailable or too old.*
- *restic is too old; Kestic needs at least 0.18.0.*
- *restic not found; at least 0.18.0 required.*

**Cause:** Kestic could not find a `restic` program matching its minimum version (`0.18.0`) at the configured **restic source**.

**What to do:**

- Open **☰ → Configure Kestic…**, click **Change restic Source…**, choose **Managed by Kestic**, and confirm with **Apply** so Kestic downloads and verifies an official restic release automatically.
- Alternatively, install `restic` `0.18.0` or newer through your Linux system, or set a valid custom path to `restic` in **Configure Kestic…**.

<h2 id="host_key_unknown">Unknown SSH server</h2>

**Code:** `host_key_unknown`

**Message:** *Unknown server*

**Cause:** Kestic has not seen this SFTP server's security identity (SSH host key) before — it is not yet saved in your trusted servers list (`~/.ssh/known_hosts` or Kestic's own `known_hosts` file).

**What to do:**

- Click **Trust Server…** in Kestic, verify the displayed SHA-256 **Fingerprint** against your server (for example by running `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` on the server), and confirm **Trust Server**.

<h2 id="host_key_changed">SSH server host key changed</h2>

**Code:** `host_key_changed`

**Message:** *The server identifies itself differently than before*

**Cause:** The SFTP server presented a different SSH host key than previously trusted. This can happen normally after reinstalling a server or replacing its SSH keys, but it can also mean someone is intercepting your connection (a man-in-the-middle attack) or the server address now points to a different machine.

**What to do:**

- **Verify first:** Confirm with your server administrator (or directly on your own server) that the host key legitimately changed and compare the new SHA-256 fingerprint.
- **If the old key is in Kestic's own `known_hosts`:** Open **Destinations → `⋮` → Edit Connection…**, click **Test Connection**, then click **Confirm Key Again…**, verify the new fingerprint, and confirm with **Accept New Key**.
- **If the old key is in `~/.ssh/known_hosts`:** Remove the stale entry in a terminal after verifying the fingerprint:

  ```bash
  ssh-keygen -R <host>
  # Or, if using a non-default SSH port:
  ssh-keygen -R "[<host>]:<port>"
  ```

  Then return to Kestic and click **Test Connection** to trust the new key.

<h2 id="certificate_untrusted">Server certificate not trusted</h2>

**Code:** `certificate_untrusted`

**Message:** *The server's certificate is not trusted. Install the server's certificate authority in the system.*

**Cause:** Your HTTPS `rest-server` uses a self-signed certificate or private certificate authority (CA) that is not trusted by the operating system.

**What to do:**

- Follow [Own server with own certificate](../guides/custom-certificate.md) to install your CA certificate into `/usr/local/share/ca-certificates/` with `sudo update-ca-certificates`, then click **Test Connection**.

<h2 id="path_not_in_snapshot">Path not in snapshot</h2>

**Code:** `path_not_in_snapshot`

**Message:** *The chosen folder does not exist in the snapshot*

**Cause:** The selected file or folder is not present in the snapshot you chose (for example, it was created later or deleted earlier).

**What to do:**

- Pick a different snapshot date, or use **Snapshots → Search** to find which snapshots contain the file.

<h2 id="snapshot_missing">Snapshot no longer exists</h2>

**Code:** `snapshot_missing`

**Message:** *The snapshot no longer exists at the destination*

**Cause:** The snapshot was removed from the repository since the list was loaded (for example by retention `forget`, manual snapshot deletion, or another computer).

**What to do:**

- Refresh the snapshot list in **Snapshots** and choose an available snapshot.

<h2 id="invalid_target">Invalid restore target</h2>

**Code:** `invalid_target`

**Messages:**

- *This folder cannot be used for the restore*
- *Cannot safely restore to `<path>`. Choose 'Into a new folder' instead.*

**Cause:** The selected restore target folder is unsafe or unusable — common reasons include:

- a network share address (such as `smb://` or `sftp://`) instead of a regular local folder or connected drive,
- a path inside a configured Kestic repository,
- Kestic's own configuration or history folder,
- a folder that does not exist or where you do not have permission to save files, or
- an expired or missing **Preview** when restoring into an existing non-empty folder.

**What to do:**

- Choose the default **Into a new folder** target (safest option), or pick a writable local folder and let the **Preview** complete before confirming.

<h2 id="unknown">Unknown error</h2>

**Code:** `unknown`

**Messages:**

- *Unknown error (code N)*
- *Backup command failed*
- *Backed up with warning*

**Cause:** `restic` stopped with an unexpected error that does not match any of the specific problems listed above.

**What to do:**

- Open **History → Log** to read the full restic error output and check **History → Commands** to see the exact command that ran.
- Check [Common real-world issues](#common-real-world-issues) below (disk full, cache full, permissions).
- For deeper diagnosis, open **Destinations → `⋮` → Copy Shell Environment** and inspect the repository with `restic` in a terminal.

## Common real-world issues

### Disk or cache full (`no space left on device`)

- **Destination disk full:** Check available space on your backup drive in Dolphin (or with `df -h`). Open **Destinations → `<Destination>`** and click **Run Maintenance Now…** in the **Maintenance** section (or **Apply Retention Now…** on the amber warning banner / **Run Maintenance Now…** under **Backups → `<Backup>` → View full configuration** if retention is also pending) to preview and run pending retention, **Clean Up** (`restic prune`), and **Verify** (`restic check`) right inside Kestic. You can also adjust the schedule under **Destinations → `<Destination>` → Edit maintenance schedule**, tighten your retention rules, or exclude unneeded large folders via [Exclude rules](../guides/exclude-rules.md).
- **Local cache full (`~/.cache/restic`):** `restic` keeps temporary index files inside `.cache/restic` in your home folder to speed up backups. If your home drive is nearly full, empty your Trash and free disk space — or clean stale restic cache folders (`restic cache --cleanup` via **Copy Shell Environment**).

### Verification (`check`) errors

If a scheduled or manual **Verify (`check`)** run reports errors:

- Do **not** panic and do **not** delete your repository or run destructive repair commands blindly.
- Inspect **History → Log** to see whether the error was a temporary read/network glitch or a damaged backup file (data pack).
- Once the network or drive is stable, wait for the next scheduled **Verify** run (schedule under **Destinations → `<Destination>` → Edit maintenance schedule**) — or run a read-only `restic check` alone via **Copy Shell Environment** *(note that **Run Maintenance Now…** runs **Clean Up** (`prune`) before **Verify** (`check`), so when corruption is suspected, re-run read-only `restic check` first rather than pruning)*. If corruption persists, follow the [official restic troubleshooting & repair guide](https://restic.readthedocs.io/en/stable/077_troubleshooting.html) using **Copy Shell Environment**.

### Background service (`kestic daemon`) not running

Scheduled backups rely on Kestic's background service (`kestic daemon`) running in your Plasma session.

- Check whether the Kestic icon is present in the **System Tray** and that Kestic was not stopped via **Quit Kestic…**.
- Opening the Kestic app starts or reconnects to the background service; you can also start it manually with `kestic daemon` or inspect its logs with:

  ```bash
  journalctl --user -t kestic -n 100
  ```

### External USB drive mounted read-only

If backups to a USB drive fail with `read-only file system` or permission errors:

- Check for a physical write-protect switch on the drive or SD card adapter.
- Drives formatted for Windows (`NTFS` or `exFAT`) that were unplugged without safely ejecting — or used with Windows Fast Startup — are often opened **read-only** by Linux to prevent data damage. Safely eject and check the drive for errors (for example on Windows or in KDE Partition Manager). If the drive is used only for Linux backups, consider reformatting it to Linux's native `ext4` format (after copying off any files you want to keep).

<h3 id="different-drive-connected-usb-uuid-mismatch">Different drive connected (USB UUID mismatch)</h3>

If Kestic reports **`<Destination>`: Different drive connected** (*The connected drive does not match the saved destination. Backups are paused until the original drive is plugged in.*):

- Kestic checks the filesystem UUID of your **External Drive / USB** destination before running any backup so it never writes to a different drive mounted at the same folder.
- Unmount the other drive and plug in the original backup drive — backups resume automatically once the expected UUID is mounted.
- If you intentionally reformatted the drive (an empty folder at the same mount path), open **Destinations → `⋮` → Edit Connection…** to initialize a new repository; if you switched to a different drive or an existing different repository, add it via **Destinations → Add Destination…** instead.

## Diagnosing unexpected behavior

If a backup or restore behaves unexpectedly, you can inspect Kestic's local state by exporting a diagnostic report for yourself — Kestic sends **no** telemetry, usage data, or automatic crash reports:

1. Open the main menu (**☰**) in the top-right corner and choose **Export Diagnostics…**.
2. Wait until Kestic finishes preparing the report, then choose **Save as File…** (default filename `kestic-diagnostics-<YYYY-MM-DD>.txt`, readable only by your user account / `0600` permissions).

**What is included:** Your Kestic and restic versions, your last 50 backup, maintenance, and restore runs and their commands (without secret values), recent background service logs (up to 7 days / 2,000 lines from `kestic daemon`), and your `config.toml` settings file. `config.toml` holds only non-secret settings — however, **local folder paths, usernames, and server hostnames remain visible** in the report so you can trace what happened.

**What is automatically removed (replaced with `***REDACTED***`):** All saved passwords from KWallet / Secret Service, recovery passphrases, server/cloud access keys, login tokens, and passwords inside server URLs.

## Reporting a bug

> **GitHub Issues are public.** Anyone on the internet can read issues and attachments at [https://github.com/Swissbite/kestic/issues](https://github.com/Swissbite/kestic/issues). Do **not** attach a full diagnostic dump by default.

1. Describe what happened, your Kestic version (**☰ → About Kestic**), the exact error message or code, and the steps to reproduce it.
2. If you want to share details from a diagnostic report or run log, **only share reviewed or masked excerpts** relevant to the problem — and replace any local paths, usernames, or server hostnames you do not want to publish.
