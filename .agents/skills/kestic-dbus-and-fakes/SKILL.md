---
name: kestic-dbus-and-fakes
description: Patterns and pitfalls for zbus, daemon lifecycle, Tray (ksni), Notifications, Secret Service, Plasma JobView, Portal Inhibit, language-independent wire codes, and D-Bus system fakes (UPower, NetworkManager, logind, UDisks2). Load when touching daemon/, D-Bus interfaces, Tray/Notifications, Secret Service, or system fakes.
---

# Kestic D-Bus, Daemon & System Fakes

## `zbus` Async & Connection Lifetime

- Use `zbus` v6 async APIs (never `zbus 5` or `zbus::blocking`). Bridge from sync code via `zbus::block_on(...)` with `zbus::Connection`, `zbus::Proxy`, `Variant`, and `OwnedVariant` / `OwnedValue` (`daemon/src/secrets.rs`).
- **Connection lifetime invariant:** Stateful session-bound D-Bus handles **must** own and retain their `zbus::Connection` for the entire operation lifetime:
  - `daemon/src/job_view.rs` (`JobViewHandle` on `org.kde.JobViewServerV2` → `org.kde.JobViewV3`),
  - `daemon/src/inhibit.rs` (`PortalInhibitGuard` on `org.freedesktop.portal.Inhibit`),
  - `systemd-logind` sleep delay inhibitor (keep both the connection and returned FD open until `PrepareForSleep(true)` cleanup finishes).
  Dropping the `zbus::Connection` early makes Plasma `kuiserver` / `xdg-desktop-portal` treat the client as crashed and abort/release the handle immediately.

## Daemon Lifecycle, Autostart & Wire Codes

- **Single instance & sole writer:** Claim `net.daester.Kestic` with interface `…Kestic1` (`docs/spec/dbus-api.md`). Only `daemon` writes `config.toml` and SQLite state; GUI submits changes over D-Bus. Update `docs/spec/dbus-api.md` when methods or signals change.
- **Language-independent codes:** D-Bus payloads and SQLite columns carry `kestic_i18n::codes` values, never localized prose.
- **Autostart & shutdown window:**
  - `--autostart` exits `0` immediately without claiming the bus name or showing a tray icon when `config.toml` does not exist; without `--autostart` the daemon stays alive for initial setup.
  - Packaged systemd user drop-in `shutdown.conf` (`KillMode=mixed`, `TimeoutStopSec=15s`) sends `SIGTERM` only to the daemon on logout so `ssh`/`rclone` stay alive while restic releases remote locks.

## Tray & Notifications

- Tray uses `ksni` (`daemon/src/tray.rs`) with `icon_name = "kestic-symbolic"`, `IconThemePath`, SNI `Status` (`Passive`, `Active`, `NeedsAttention`), and overlay icons per `docs/spec/ui/tray-und-benachrichtigungen.md`.
- Notifications use `notify-rust` with `desktop-entry` hint `"net.daester.Kestic"`. Because `kestic.notifyrc` without `KNotifications` does **not** filter `notify-rust` popups per event in Plasma, Kestic's own per-event toggles must gate every notification before calling `notify-rust`.

## Secret Service & System Fake Harness

- For headless Secret Service tests (`SecretServiceStore`), use `kestic_test_support::keyring::HeadlessKeyring` (via `run_isolated_test`, `common::isolated_secret_store()`, and `SmokeFixture`). Neither the daemon nor `kestic secret get` has a secret-file override.
- **System service fakes (`daemon/tests/it/common/fakes.rs`):** Test `daemon/` on an isolated bus against fakes for **UPower** (`OnBattery`), **NetworkManager** (connectivity, `Metered`, SSID), **systemd-logind** (`Inhibit` FD + `PrepareForSleep`), **UDisks2** (removable mounts), **Notifications**, **JobViewServerV2**, and **Portal Inhibit**. Exercise **delay, burst, and error modes**, not only happy paths.
- **Deterministic busy-state testing (`test-support/src/delayed_daemon.rs`):** Wrap the daemon with `DelayedDaemon::start` / `start_with` / `start_gated` + `DelayedDaemon::hold_until_removed(&hold_file, cap)` to hold individual D-Bus calls in flight without blocking unrelated calls or using flaky sleeps.
