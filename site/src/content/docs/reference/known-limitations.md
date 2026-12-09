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

## Background service crash

During a normal stop, system sleep, or Plasma logout (`SIGTERM`), Kestic cleanly terminates active `restic` runs so repository locks are released. After an unexpected crash of the background service itself, an already-running `restic` child process finishes on its own rather than being killed externally.
