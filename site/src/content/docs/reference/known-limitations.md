---
title: Known limitations
description: Current limitations in Kestic, including append-only destinations, plus how to use extra restic options via the shell environment.
section: reference
order: 40
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Kestic focuses on making everyday backups, restores, and key care safe and straightforward while keeping the full power of `restic` one click away. A few deliberate boundaries apply in the current version of Kestic:

> Missing a restic option you rely on? Kestic may not expose a setting for it yet — you can run it anytime via **Copy Shell Environment** on your destination, or open a feature request on [GitHub](https://github.com/Swissbite/kestic/issues) if it matters for your workflow.

<h2 id="append-only-destinations">Append-only and immutable destinations</h2>

Destinations configured in **append-only** (immutable) mode — servers that allow adding new backups but forbid deleting old ones — are **not supported** in the current version of Kestic.

Because Kestic's retention and maintenance workflows automatically run `restic forget` and `restic prune` to remove old snapshots and reclaim space, an append-only server rejects those deletions (typically with HTTP 403) and reports `append_only`. Key rotation (`Change Repository Password…`) also cannot remove an old everyday key on an append-only server. If you connect an existing append-only repository with a recovery kit, Kestic falls back to read-only access so you can still restore files.

## Per-destination CA and client certificates

HTTPS `rest-server` destinations use your operating system's certificate trust store. Per-destination CA certificate and client certificate fields are not yet exposed in Kestic; install private CAs system-wide by following [Own server with own certificate](../guides/custom-certificate.md).

## Printing the recovery kit

Kestic displays your recovery kit on screen and exports it directly to a file (**Save as File…**) or to a removable USB drive with read-back verification (**Save to Removable Media…**). Direct printing from inside Kestic is planned for a future release — in the meantime, open the saved file and print it from your editor or file manager.

## Unexpected background service exit

When the background service stops normally or exits unexpectedly, Kestic sends a termination signal (`SIGTERM`) to active `restic` runs so child processes stop, attempt to release repository locks, and close idle mounts. A `restic` process that is hung on a system resource, ignores the termination signal, or holds a busy mount in another application cannot be stopped this way; in that case, close the application using the mount and wait for (or stop) the lingering `restic` process before unlocking any remaining stale local lock in Kestic (Kestic refuses to unlock while a local lock-holding process is still running).
