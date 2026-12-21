# ADR 0008: restic Minimum Version 0.18.0 and Provisioning

- Status: accepted
- Date: 2026-11-15

## Context

From 0.18.0 onward, fatal errors arrive as JSON, `check --json`; exit codes 10–12 since 0.17.x. Ubuntu 24.04 and derivatives ship 0.16.4 ([restic-integration.md](../restic-integration.md)).

## Decision

Minimum version 0.18.0 (NFR-05). System restic preferred (in `.deb` as `Recommends`), otherwise Kestic downloads the official binary verified (FR-33); switching back to system restic anytime.

## Consequences

Download with `SHA256SUMS` + PGP signature and hardcoded fingerprint; release check at most weekly, can be turned off (FR-51, post-MVP).
