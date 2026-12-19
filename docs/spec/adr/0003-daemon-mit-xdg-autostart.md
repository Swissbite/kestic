# ADR 0003: Execution: Background Service via XDG Autostart Instead of systemd Timer

- Status: accepted
- Date: 2026-11-15

## Context

Backups should run on schedule, visible to the user (NFR-11), with run conditions and signals (power, network, suspend).

| | Autostart daemon with tray (chosen) | systemd timer + one-shot process |
| --- | --- | --- |
| Visibility for user | ✅ Tray entry always registered; in panel during run, pause, or problem, otherwise in expanded area | ❌ Backups run invisibly in the background |
| Runs when user quits Kestic | ❌ no, with warning (NFR-11) | ✅ yes |
| Notifications | ✅ with actions ("Details", "Retry") | ⚠️ process exits after run, actions barely usable |
| Live progress | ✅ in tray | ⚠️ only when GUI is open and polls the process |
| Run conditions, retry on power/network change | ✅ directly via D-Bus signal | ⚠️ only via periodic wakeup |
| Catch-up after suspend | custom-built (logind signal) | ✅ built-in: calendar timers catch up after wake-up (systemd.timer) |
| Condition not met | App decides, `pending` | ❌ start skipped by `Condition…=` is silently lost (systemd.unit) |
| Flatpak | ✅ same (Background portal) | ❌ no host systemd → second mechanism needed |
| Idle resources | one process (MVP with Qt, later without, E17) | none |

## Decision

The daemon starts via XDG autostart with the session (`/etc/xdg/autostart/<app-id>.daemon.desktop`, `Exec=kestic daemon --autostart`, `TryExec=/usr/bin/kestic`; E11, P34), and is the sole executor and state owner with its own scheduler. No systemd timers.

## Consequences

Details: [architecture.md](../architecture.md), sections "Components and Execution" and "Scheduling, Run Conditions, and Error Handling". Catch-up after suspend and run conditions are custom-built (M3).
