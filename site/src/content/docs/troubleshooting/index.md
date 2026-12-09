---
title: Troubleshooting
description: Quick-jump guide to every Kestic error message, common real-world issues, and exporting redacted diagnostics for bug reports.
section: troubleshooting
order: 30
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Each section below matches an error reported by Kestic in notifications, run history, or destination connection tests. Clicking **Help** on an error banner inside Kestic jumps straight to the matching entry here.

## Quick jump

- **Passwords & keys:** [Saved password does not match](#wrong_password) · [Password store is locked](#secret_store_locked)
- **Destination & network:** [Repository is missing](#repo_missing) · [Repository is locked](#locked) · [Destination unreachable](#destination_unreachable) · [Login to the destination failed](#auth_failed) · [Unknown SSH server](#host_key_unknown) · [SSH server host key changed](#host_key_changed) · [Server certificate not trusted](#certificate_untrusted) · [Destination only allows appending](#append_only)
- **Files, snapshots & restore:** [Source unavailable](#source_unavailable) · [Backed up — some files could not be read](#incomplete_snapshot) · [Path not in snapshot](#path_not_in_snapshot) · [Snapshot no longer exists](#snapshot_missing) · [Invalid restore target](#invalid_target)
- **Runs, restic & general:** [Retention pending](#retention_pending) · [Run cancelled](#cancelled) · [restic missing or too old](#restic_unavailable) · [Unknown error](#unknown)
- **More help:** [Common real-world issues](#common-real-world-issues) · [Reporting a bug](#reporting-a-bug)

<h2 id="wrong_password">Saved password does not match</h2>

**Code:** `wrong_password` (restic exit 12)

**Message:** *Saved password does not match*

**Cause:** The **Saved password** stored in KWallet / Secret Service does not unlock this repository — for example because the password was rotated from another computer or mistyped earlier.

**What to do:**

- Click **Update Saved Password…** (shown directly on the Overview card, Backup detail, Run detail, or Destination detail / `⋮` menu).
- Enter the current **Backup password** and click **Verify and Save**. Kestic verifies the password against the repository before updating KWallet. *(This updates only Kestic's saved password; to rotate the password stored inside the repository, use **Change Repository Password…** under **Destinations → Security** once unlocked.)*
- If you lost your everyday **Backup password**, do not leave your recovery passphrase as the saved password — instead, remove the affected backups (**Remove from Kestic…**) and destination (**Remove Destination…**) from Kestic's configuration (your snapshots stay untouched), then reconnect the destination with **This is a recovery passphrase** checked (see [Move to a new computer & recovery kit](../guides/new-computer.md#adopt-backups-on-a-new-computer)). Kestic automatically generates and saves a fresh everyday **Backup password** in KWallet while keeping your recovery kit offline, and lets you take your backups back over via **Take Backups Over**.

<h2 id="repo_missing">Repository is missing</h2>

**Code:** `repo_missing` (restic exit 10)

**Message:** *Repository is missing*

**Cause:** No restic repository exists at the configured destination path, bucket, or URL.

**What to do:**

- Check that the destination path, external drive mount, or server URL is correct and that the expected drive is mounted.
- If the destination is intentionally empty and you want to start a fresh repository, open **Destinations → `⋮` → Edit Connection…** (or **Add Destination**) and initialize a new repository.

<h2 id="locked">Repository is locked</h2>

**Code:** `locked` (restic exit 11)

**Message:** *Repository is locked*

**Cause:** Another `restic` process (on this machine or another computer sharing the repository) holds a lock, or a previous run crashed and left a stale lock behind.

**What to do:**

- If another backup or maintenance run is currently active, wait for it to finish; Kestic retries automatically with backoff (`+5m`, `+15m`, `+60m`).
- If you are sure no other `restic` process is using the repository, click **Release Lock…** on the backup/run error banner (or **Unlock…** on the destination's stale-lock banner) to remove the stale lock (`restic unlock`).

<h2 id="destination_unreachable">Destination unreachable, DNS failure, or timeout</h2>

**Code:** `destination_unreachable`

**Messages:**

- *Destination unreachable*
- *Destination name not found (DNS)*
- *The server does not respond. Check the address and test again.*

**Cause:** Kestic could not reach the destination server, network share, or external drive.

**What to do:**

- Check your internet connection, local network, or VPN — or verify that your external USB drive is plugged in and mounted.
- Verify the hostname, port, endpoint, or path under **Destinations → `⋮` → Edit Connection…** and click **Test Connection**.

<h2 id="source_unavailable">Source unavailable</h2>

**Code:** `source_unavailable`

**Message:** *Source unavailable*

**Cause:** One or more configured **Sources** do not currently exist on disk or live on an unmounted drive.

**What to do:**

- Plug in or mount the drive containing the source folder, then retry.
- If the folder was intentionally moved or deleted, update the source path in the backup's settings.

<h2 id="auth_failed">Login to the destination failed</h2>

**Code:** `auth_failed`

**Messages:**

- *Login to the destination failed*
- *The server rejected the login with your SSH key. Copy your public key to the server with `ssh-copy-id`, or load the key into the `ssh-agent`. Then test again.*

**Cause:** The storage server or cloud provider rejected the backend credentials (separate from the repository encryption password).

**What to do:**

- **REST or S3 destinations:** Check your username, password, or **Access key** and **Secret key** under **Destinations → `⋮` → Edit Connection…**.
- **SFTP destinations:** Copy your public SSH key to the server (`ssh-copy-id user@host`) or load your passphrase-protected key into `ssh-agent` (`ssh-add`), then click **Test Connection**.
- **Generic restic URL destinations:** Verify the secret environment variables configured on the destination.

<h2 id="incomplete_snapshot">Backed up — some files could not be read</h2>

**Code:** `incomplete_snapshot` (restic exit 3)

**Message:** *Backed up – except some files that Kestic could not read.*

**Cause:** `restic` created a valid snapshot of everything else, but could not read one or more paths (for example because of restrictive file permissions, inaccessible FUSE mounts, or temporary files that disappeared mid-run).

**What to do:**

- Open the run in **History → Log** to see the exact paths that could not be read.
- If those files are temporary or unimportant (such as app caches), click **Add to Exclude Rules…** to exclude them permanently.
- If those files are important, fix their read permissions for your user account and run **Back Up Now**.

<h2 id="retention_pending">Retention pending</h2>

**Code:** `retention_pending`

**Message:** *Backed up, retention not applied yet*

**Cause:** Your backup snapshot succeeded, but applying the retention policy (`restic forget`) could not complete (for example because the repository was temporarily locked).

**What to do:**

- No immediate action is required: Kestic automatically retries pending retention during the next backup or maintenance run.
- You can also trigger maintenance manually from **Destinations**.

<h2 id="append_only">Destination only allows appending</h2>

**Code:** `append_only`

**Message:** *The destination only allows appending. Retention cannot remove old snapshots here.*

**Cause:** The destination server rejected deletion commands (`restic forget`, `restic prune`, or `restic key remove`), typically with HTTP 403, because it is configured in append-only or immutable mode.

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

**Cause:** Your desktop **Password store** (Secret Service / KWallet) is locked, so Kestic cannot read the saved **Backup password** or backend credentials.

**What to do:**

- Click **Unlock…** in the notification or window banner to trigger the Secret Service / KWallet unlock prompt. Kestic resumes automatically once unlocked.

<h2 id="restic_unavailable">restic missing or too old</h2>

**Code:** `restic_unavailable`

**Messages:**

- *restic is unavailable or too old.*
- *restic is too old; Kestic needs at least 0.18.0.*
- *restic not found; at least 0.18.0 required.*

**Cause:** No `restic` binary meeting Kestic's minimum version (`0.18.0`) was found at the configured **restic source**.

**What to do:**

- Open **☰ → Configure Kestic…** and switch **restic source** to **Managed by Kestic** so Kestic downloads and verifies an official restic release automatically.
- Alternatively, install `restic` `0.18.0` or newer via your distribution, or set a valid custom binary path in **Configure Kestic…**.

<h2 id="host_key_unknown">Unknown SSH server</h2>

**Code:** `host_key_unknown`

**Message:** *Unknown server*

**Cause:** This SFTP server's SSH host key is not yet recorded in `~/.ssh/known_hosts` or Kestic's own `known_hosts` file.

**What to do:**

- Click **Trust Server…** in Kestic, verify the displayed SHA-256 **Fingerprint** against your server (for example by running `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` on the server), and confirm **Trust Server**.

<h2 id="host_key_changed">SSH server host key changed</h2>

**Code:** `host_key_changed`

**Message:** *The server identifies itself differently than before*

**Cause:** The SFTP server presented a different SSH host key than previously trusted. This happens legitimately after a server reinstall or SSH key rotation, but can also indicate a man-in-the-middle attack or a misrouted IP address.

**What to do:**

- **Verify first:** Confirm with your server administrator (or directly on your own server) that the host key legitimately changed and compare the new SHA-256 fingerprint.
- **If the old key is in Kestic's own `known_hosts`:** Click **Confirm Key Again…** on the destination error banner and confirm the new fingerprint explicitly.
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

- Pick a different snapshot date, or use **Restore → Search** to find which snapshots contain the file.

<h2 id="snapshot_missing">Snapshot no longer exists</h2>

**Code:** `snapshot_missing`

**Message:** *The snapshot no longer exists at the destination*

**Cause:** The snapshot was removed from the repository since the list was loaded (for example by retention `forget`, manual snapshot deletion, or another computer).

**What to do:**

- Refresh the snapshot list in **Restore** and choose an available snapshot.

<h2 id="invalid_target">Invalid restore target</h2>

**Code:** `invalid_target`

**Messages:**

- *This folder cannot be used for the restore*
- *Cannot safely restore to `<path>`. Choose 'Into a new folder' instead.*

**Cause:** The selected restore target folder is unsafe or unusable — common reasons include:

- a network folder URL (such as `smb://` or `sftp://`) instead of a local mounted path,
- a path inside a configured Kestic repository,
- Kestic's own configuration or history folder,
- a missing or unwritable directory, or
- an expired or missing **Preview** when restoring into an existing non-empty folder.

**What to do:**

- Choose the default **Into a new folder** target (safest option), or pick a writable local folder and let the **Preview** complete before confirming.

<h2 id="unknown">Unknown error</h2>

**Code:** `unknown`

**Messages:**

- *Unknown error (code N)*
- *Backup command failed*
- *Backed up with warning*

**Cause:** `restic` exited with an unrecognized exit code or a fatal error message not covered by a dedicated category.

**What to do:**

- Open **History → Log** to read the full restic error output and check **History → Commands** to see the exact command that ran.
- Check [Common real-world issues](#common-real-world-issues) below (disk full, cache full, permissions).
- For deeper diagnosis, open **Destinations → `⋮` → Copy Shell Environment** and inspect the repository with `restic` in a terminal.

## Common real-world issues

### Disk or cache full (`no space left on device`)

- **Destination disk full:** Check available space on your backup drive in Dolphin (or with `df -h`). Run **Destinations → Maintenance → Clean Up (`prune`)** to free space from forgotten snapshots, tighten your retention rules, or exclude unneeded large folders via [Exclude rules](../guides/exclude-rules.md).
- **Local cache full (`~/.cache/restic`):** `restic` caches repository index metadata under `~/.cache/restic`. If your home drive is nearly full, empty your Trash and free disk space — or clean stale restic cache folders (`restic cache --cleanup` via **Copy Shell Environment**).

### Verification (`check`) errors

If a scheduled or manual **Verify (`check`)** run reports errors:

- Do **not** panic and do **not** delete your repository or run destructive repair commands blindly.
- Inspect **History → Log** to see whether the error was a temporary read/network glitch or a damaged data pack.
- Re-run **Verify** once the network or drive is stable. If corruption persists, follow the [official restic troubleshooting & repair guide](https://restic.readthedocs.io/en/stable/077_troubleshooting.html) using **Copy Shell Environment**.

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
- `NTFS` or `exFAT` drives that were unplugged without safely ejecting (or shared with Windows Fast Startup) are often mounted **read-only** by Linux to prevent corruption. Safely unmount and run a file system check, or consider reformatting a dedicated backup drive to `ext4` (after copying off any files you need).

## Reporting a bug

When reporting an issue on [GitHub Issues](https://github.com/Swissbite/kestic/issues), attach a redacted diagnostic export so maintainers have your setup context without any secrets:

1. Open the main menu (**☰**) in the top-right corner and choose **Export Diagnostics…**.
2. Wait until Kestic finishes preparing the report, then choose **Save as File…** (default filename `kestic-diagnostics-<YYYY-MM-DD>.txt`, saved with private `0600` permissions).
3. Review the plain-text file if you wish, and attach it to your report at [https://github.com/Swissbite/kestic/issues](https://github.com/Swissbite/kestic/issues).

**What is included:** Kestic GUI and background service versions/commits, your restic source/version/path, the last 50 runs with status/exit codes/recorded commands (environment variable names only), up to 7 days / 2,000 lines of `kestic daemon` user journal logs, and `config.toml` without secrets.

**What is automatically redacted (`***REDACTED***`):** All saved passwords from KWallet / Secret Service, recovery passphrases, backend access/secret keys, auth tokens, and URL passwords.
