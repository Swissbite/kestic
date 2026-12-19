# ADR 0002: Packaging: Native First, Flatpak in Phase 2

- Status: accepted
- Date: 2026-11-15

## Context

Development is simpler natively (no sandbox), distribution via Flatpak is simpler (one package for all distros). Flatpak has no access to host systemd and has its own rules for secrets.

## Decision

MVP as `.deb` for TUXEDO OS (reference) and Debian/Ubuntu-based systems with the same or newer KDE/Qt base (NFR-01). Flatpak in Phase 2. Browsing via `restic ls --json` instead of FUSE (`restic mount`), command display packaging-dependent (FR-34).

## Consequences

Dependencies and compatible systems: [architecture.md](../architecture.md), sections "Packaging" and "Native Packages". Other package formats (rpm, AUR) not in MVP.
