---
title: Exclude rules
description: Skip temporary files, caches, large files, or other file systems, and define exceptions.
section: guides
order: 24
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

**Exclude rules** keep your backups fast and lean by skipping files you do not need to recover.

## Built-in options

- **Skip cache directories (`--exclude-caches`):** Skips folders containing a standard `CACHEDIR.TAG` file.
- **Stay on this file system (`--one-file-system`):** Prevents crossing into network mounts, virtual filesystems, or other mounted drives under a source path.
- **Maximum file size (`--exclude-larger-than`):** Skips individual files larger than a chosen threshold.
- **Marker file (`--exclude-if-present`):** Skips any folder containing a specific marker file (for example `.nobackup`).

## Patterns and exceptions

- **Pattern rules:** Add glob patterns (case-sensitive `--exclude` or case-insensitive `--iexclude`) to skip folders such as `Downloads`, `node_modules`, or `target`.
- **Exceptions (`!`):** Prefix a pattern with `!` to include matching files even if a broader rule would exclude them.
- **Preview:** Use the dry-run estimate in the backup editor to verify how many files and bytes your rules cover before running a backup.
