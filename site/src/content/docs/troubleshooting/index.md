---
title: Troubleshooting
description: Causes and solutions for every Kestic error message and restic exit code.
section: troubleshooting
order: 30
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Each section below corresponds to an error code reported by Kestic in notifications, run history, or destination connection tests.

<a id="wrong_password"></a>
## Saved password does not match (`wrong_password`, Exit 12)

**Message:** *Saved password does not match.*

The **Saved password** in your password store does not unlock the repository.

- Click **Update saved password…** and enter the current **Backup password** (or your **Recovery kit** password).
- If you still need to run immediately using a known password, use **Back up now anyway** from the overflow menu.

<a id="repo_missing"></a>
## Repository is missing (`repo_missing`, Exit 10)

**Message:** *Repository is missing.*

No restic repository exists at the configured destination path or URL.

- Check that the destination path, drive, or server URL is correct and mounted.
- If the destination is intentionally empty and you want to start fresh, open **Edit connection** and initialize a new repository.

<a id="locked"></a>
## Repository is locked (`locked`, Exit 11)

**Message:** *Repository is locked.*

Another restic process holds a lock on the repository, or a previous run exited unexpectedly and left a stale lock behind.

- If another machine or backup is currently running, wait for it to finish; Kestic retries automatically.
- If no other backup is running, click **Unlock repository…** to remove the stale lock.

<a id="destination_unreachable"></a>
## Destination unreachable, DNS failure, or timeout (`destination_unreachable`)

**Messages:**
- *Destination unreachable.*
- *Destination name not found (DNS).*
- *The server does not respond. Check the address and test again.*

Kestic could not reach the destination server or drive.

- Check your network connection, VPN, or whether the external drive is plugged in and mounted.
- Verify the hostname, port, and path in **Destinations**, then click **Test connection**.

<a id="source_unavailable"></a>
## Source unavailable (`source_unavailable`)

One or more configured **Sources** are not mounted or no longer exist on disk.

- Plug in or mount the drive containing the source folder, or update your source list in the backup settings.

<a id="auth_failed"></a>
## Login to the destination failed (`auth_failed`)

**Messages:**
- *Login to the destination failed.*
- *The server rejected the login with your SSH key. Copy your public key to the server with `ssh-copy-id`, or load the key into the `ssh-agent`. Then test again.*

The destination server rejected the credentials.

- For **REST** or **S3** destinations: verify the username, password, or access keys in **Destinations**.
- For **SFTP** destinations: install your public SSH key on the server with `ssh-copy-id` or load your key into `ssh-agent`, then run **Test connection**.

<a id="incomplete_snapshot"></a>
## Backed up — some files could not be read (`incomplete_snapshot`, Exit 3)

**Message:** *Backed up – except some files that Kestic could not read.*

restic completed the snapshot, but skipped one or more files due to permission errors or missing paths.

- Inspect the run log to see which paths could not be read.
- If those files are transient or unimportant (for example sockets or cache files), click **Add to exclude rules…** to exclude them permanently.

<a id="retention_pending"></a>
## Retention pending (`retention_pending`)

The backup snapshot succeeded, but applying the retention policy (`restic forget`) could not complete (for example because the repository was temporarily locked).

- Kestic retries pending retention on the next backup or maintenance run.

<a id="append_only"></a>
## Destination only allows appending (`append_only`)

**Message:** *The destination only allows appending. Retention cannot remove old snapshots here.*

The server rejected `restic forget` or `restic prune` (typically with HTTP 403). Append-only / immutable destinations are not supported in the MVP; see [Known limitations](../reference/known-limitations.md#append-only-destinations).

<a id="cancelled"></a>
## Run cancelled (`cancelled`)

The run was cancelled by you, or interrupted because the system went to sleep or shut down.

- Start the backup again manually or wait for the next scheduled run; Kestic catches up missed runs automatically.

<a id="secret_store_locked"></a>
## Password store is locked (`secret_store_locked`)

**Message:** *The password store (KWallet) is locked. Kestic cannot access the destinations.*

Your desktop **Password store** (Secret Service / KWallet) is locked, so Kestic cannot read the saved repository password or backend credentials.

- Click **Unlock…** in the notification or window to trigger the Secret Service unlock prompt. Kestic continues automatically once unlocked.

<a id="restic_unavailable"></a>
## restic missing or too old (`restic_unavailable`)

**Messages:**
- *restic is too old; Kestic needs at least 0.18.0.*
- *restic not found; at least 0.18.0 required.*

- Open **Configure Kestic…** and switch **restic source** to **Managed by Kestic** (or install restic 0.18.0+ / point to a valid custom path).

<a id="host_key_unknown"></a>
## Unknown SSH server (`host_key_unknown`)

**Message:** *Unknown server.*

The SFTP server's SSH host key is not yet in any `known_hosts` file.

- Verify the displayed fingerprint against your server's actual host key, then confirm it in Kestic via **Test connection**.

<a id="host_key_changed"></a>
## SSH server host key changed (`host_key_changed`)

**Message:** *The server identifies itself differently than before.*

The SFTP server presented a different SSH host key than previously recorded. This can indicate a server reinstall or a man-in-the-middle attack.

- Confirm with your server administrator whether the key legitimately changed.
- If the old entry lives in Kestic's own `known_hosts` file, you can confirm the new key in Kestic; if it lives in `~/.ssh/known_hosts`, update that file manually after verifying the fingerprint.

<a id="certificate_untrusted"></a>
## Server certificate not trusted (`certificate_untrusted`)

**Message:** *The server’s certificate is not trusted. Install the server’s certificate authority in the system.*

The HTTPS `rest-server` uses a self-signed certificate or a private certificate authority (CA) that is not in your system's trust store.

- Follow [Own server with own certificate](../guides/custom-certificate.md) to install your CA certificate with `update-ca-certificates`, then test the connection again.

<a id="path_not_in_snapshot"></a>
## Path not in snapshot (`path_not_in_snapshot`)

The selected file or folder does not exist in the chosen snapshot.

- Pick another snapshot where the file existed, or search across snapshots in **Restore → Search**.

<a id="snapshot_missing"></a>
## Snapshot no longer exists (`snapshot_missing`)

**Message:** *The snapshot no longer exists at the destination.*

The snapshot was removed from the repository (for example by retention `forget` or another machine).

- Refresh the snapshot list and select an available snapshot.

<a id="invalid_target"></a>
## Invalid restore target (`invalid_target`)

The chosen restore target folder is missing, points to a problematic location, or requires a fresh **Preview** before writing.

- Choose the default **New folder** target, or run **Preview** again for an existing folder.

<a id="unknown"></a>
## Unknown error (`unknown`)

**Message:** *Unknown error (code N)* (or a fatal JSON `exit_error` reported by restic).

restic exited with an unrecognised exit code or error message.

- Open the run log in **History** to inspect the raw restic output.
- You can also open **Shell environment** on the destination and run `restic` commands directly for further diagnosis.

## Reporting a bug

When reporting an issue, attach a diagnostic export so maintainers have your configuration, recent runs, and background service logs without secrets:

1. Open the main menu (**☰**) in the top-right corner and choose **Export Diagnostics…**.
2. Wait until Kestic finishes preparing the report, then choose **Save as File…** (default filename `kestic-diagnostics-<YYYY-MM-DD>.txt`).
3. Review the file if desired and attach it to your bug report. Passwords, recovery passphrases, and backend access keys are automatically removed.
