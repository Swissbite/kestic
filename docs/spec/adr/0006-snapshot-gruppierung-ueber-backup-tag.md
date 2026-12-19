# ADR 0006: Snapshot Grouping via the Backup Tag

- Status: accepted
- Date: 2026-11-15

## Context

restic groups by `host,paths` by default; a hostname change causes full re-reading and separate retention groups ([restic-integration.md](../restic-integration.md)).

## Decision

Every backup carries the immutable tag `kestic:<backup-id>`; `backup` and `forget` run with `--group-by tags` (FR-28). Metadata snapshots carry `kestic-meta:<backup-id>` (FR-49).

## Consequences

The hostname is irrelevant to the logic. Foreign snapshots without a Kestic tag appear as "Unassigned" (FR-36).
