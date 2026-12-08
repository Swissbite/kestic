---
title: Known limitations
description: Current limitations in the Kestic MVP, including append-only destinations.
section: reference
order: 40
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

<a id="append-only-destinations"></a>
## Append-only and immutable destinations

Destinations configured in **append-only** (immutable) mode are **not supported** in the MVP.

Because Kestic's retention and maintenance workflows automatically run `restic forget` and `restic prune` to remove old snapshots and reclaim space, an append-only server rejects those deletions (typically with HTTP 403) and reports a warning or failure (`append_only`).

## Per-destination CA and client certificates

HTTP/REST destinations use the operating system's certificate trust store. Per-destination CA certificate and client certificate fields are planned for a future release; see [Own server with own certificate](../guides/custom-certificate.md).

## Printing the recovery kit

Kestic displays the recovery kit and exports it as a file. Direct printing from the app is planned for a future release.
