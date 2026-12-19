# ADR 0004: One Secret Store: Secret Service

- Status: accepted
- Date: 2026-11-15

## Context

Repo passwords and backend credentials must never be stored in plaintext in config (FR-08).

## Decision

One store: Secret Service API (`org.freedesktop.secrets`) → on Plasma KWallet, on GNOME GNOME Keyring. Existing secrets are migrated into Secret Service; other password managers are not integrated. Passing to restic per NFR-02 (`RESTIC_PASSWORD_COMMAND` → `kestic secret get`).

## Consequences

Threat model and Flatpak questions: [architecture.md](../architecture.md), sections "Secrets" and "Threat Model".
