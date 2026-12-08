---
title: Destinations
description: Supported backup destination types in Kestic — local folders, USB drives, REST, SFTP, S3, and generic URLs.
section: guides
order: 23
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

A **Destination** holds a restic repository. Kestic supports six destination types and checks availability before starting scheduled runs.

## Supported destination types

- **Local folder:** Any path on a local disk. If a destination folder lies inside one of your backup sources, Kestic excludes the repository automatically so it never backs up itself.
- **USB / Removable drive:** Identified by filesystem UUID (and mount point). Kestic detects when the drive is plugged in and waits until it is mounted before running scheduled backups.
- **REST server (`rest:`):** Connects to a `rest-server` over HTTP or HTTPS. If your server uses a private TLS certificate, see [Own server with own certificate](./custom-certificate.md).
- **SFTP (`sftp:`):** Connects over SSH. Kestic verifies the server's SSH host key against `known_hosts` and guides you before trusting an unknown host key or when a host key changes.
- **S3 (`s3:`):** Connects to Amazon S3 or S3-compatible object storage using your destination-specific access key and secret key.
- **Generic restic URL:** For advanced backends supported by restic (for example `b2:`, `azure:`, `gs:`, or `rclone:`) with explicit per-destination environment variables. Kestic clears inherited backend credentials from your shell environment so backups never accidentally write to an unintended account.

## Append-only destinations

Destinations configured to allow appending only (immutable / append-only repositories) are **not supported** in the MVP. See [Known limitations](../reference/known-limitations.md#append-only-destinations) for details.
