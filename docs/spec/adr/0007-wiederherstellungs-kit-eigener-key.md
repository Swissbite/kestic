# ADR 0007: Recovery Kit as a Dedicated restic Key

- Status: accepted
- Date: 2026-11-15

## Context

A repo can have multiple keys, all protecting the same master key, which never changes ([restic-integration.md](../restic-integration.md)). Without a saved password, a backup is worthless after device loss.

## Decision

When creating or connecting a destination, Kestic creates an additional recovery key (`key add`), independent of the everyday password and revocable; the passphrase is not stored (FR-35).

## Consequences

Changing the password leaves the kit valid; "Renew kit" = new key, old one removed. After moving to a repo with different keys, a new kit is needed (P42).
