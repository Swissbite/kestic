# ADR 0009: Tray Visibility (K1 = B)

- Status: accepted
- Date: 2026-11-15

## Context

The KDE HIG treats a tray icon as an exception; NFR-11 requires that Kestic hides nothing.

## Decision

Tray entry always registered as long as the daemon runs; SNI status per overall state: `NeedsAttention` on blocking state, error, overdue; `Active` on warning, run, pause; otherwise `Passive` (expanded area, verified on Plasma 6.6.6 in [architecture.md](../architecture.md)). Table: [ui/tray-und-benachrichtigungen.md](../ui/tray-und-benachrichtigungen.md) §10.1.

## Consequences

Deliberate deviation from the HIG in favor of NFR-11.
