---
name: kestic-dbus-and-fakes
description: Patterns and pitfalls for zbus, daemon lifecycle, Tray (ksni), Notifications, Secret Service, Plasma JobView, Portal Inhibit, language-independent wire codes, and D-Bus system fakes (UPower, NetworkManager, logind, UDisks2).
---

# Kestic D-Bus, Daemon & System Fakes Skill

Use this skill for all `daemon/` stories, D-Bus API work (`docs/spec/dbus-api.md`), Secret Service integration, Tray/Notifications, and D-Bus fake test harnesses. See workspace `Cargo.toml` for current crate versions (`zbus`, `ksni`, `notify-rust`).

## `zbus` Async & Connection Lifetime Rules

- Kestic uses `zbus` v6 async APIs (never `zbus 5` or `zbus::blocking`). Bridge from sync code via `zbus::block_on(...)` with `zbus::Connection`, `zbus::Proxy`, `Variant`, and `OwnedVariant` / `OwnedValue` (see `daemon/src/secrets.rs`).
- **Connection lifetime invariant:** Stateful session-bound D-Bus handles **must** own and retain their `zbus::Connection` for the entire operation lifetime:
  - `daemon/src/job_view.rs` (`JobViewHandle` on `org.kde.JobViewServerV2` → `org.kde.JobViewV3`),
  - `daemon/src/inhibit.rs` (`PortalInhibitGuard` on `org.freedesktop.portal.Inhibit`),
  - `systemd-logind` sleep delay inhibitor (keep both the connection and returned FD open until `PrepareForSleep(true)` cleanup finishes).
  Dropping the `zbus::Connection` early makes Plasma `kuiserver` / `xdg-desktop-portal` treat the client as crashed and abort/release the handle immediately.

## Daemon Lifecycle, Autostart & Wire Codes

- **Single instance & sole writer:** Claim D-Bus name `net.daester.Kestic` with versioned interface `…Kestic1` (`docs/spec/dbus-api.md`). Only `daemon` writes `config.toml` and SQLite state (`F14`); GUI submits changes over D-Bus and never mutates config directly. Update `docs/spec/dbus-api.md` whenever methods or signals change.
- **Language-independent codes:** D-Bus payloads and SQLite columns carry `kestic_i18n::codes` codes (status, pending reasons, error codes, run kinds), never localized prose — each consumer translates locally.
- **Autostart & logout shutdown window:**
  - `--autostart` exits `0` immediately without claiming the bus name or showing a tray icon when `config.toml` does not exist; without `--autostart` the daemon stays alive for initial setup.
  - Packaged systemd user drop-in `shutdown.conf` (`KillMode=mixed`, `TimeoutStopSec=15s`) ensures session logout sends `SIGTERM` only to the daemon, giving it time to stop `restic` cleanly while `ssh`/`rclone` stay alive to release remote locks.

## Tray & Notifications

- Tray uses `ksni` (`daemon/src/tray.rs`) with `icon_name = "kestic-symbolic"`, `IconThemePath`, SNI `Status` (`Passive`, `Active`, `NeedsAttention`), and overlay icons per `docs/spec/ui/tray-und-benachrichtigungen.md`.
- Notifications use `notify-rust` with `desktop-entry` hint `"net.daester.Kestic"`. Because `kestic.notifyrc` without `KNotifications` does **not** filter `notify-rust` popups per event in Plasma, Kestic's own per-event toggles (`F3`) must gate every notification before calling `notify-rust`.

## Isolated D-Bus, Secret Service & Fake Harness

- Never touch the developer's live session bus or real KWallet. Run D-Bus tests on an isolated `dbus-run-session` / private bus with `DBUS_SESSION_BUS_ADDRESS` pointing strictly to the test bus.
- For headless Secret Service tests (`SecretServiceStore`), always use `kestic_test_support::keyring::HeadlessKeyring` (provided by `run_isolated_test`, `common::isolated_secret_store()`, and `SmokeFixture`). Neither the daemon nor `kestic secret get` has a secret-file override.
- **System service fakes (`daemon/tests/common/fakes.rs`):** Abstract desktop services behind `core/` traits and test `daemon/` on the isolated bus against fakes for **UPower** (`OnBattery`), **NetworkManager** (connectivity, `Metered`, SSID), **systemd-logind** (`Inhibit` FD + `PrepareForSleep`), **UDisks2** (removable mounts), **Notifications**, **JobViewServerV2**, and **Portal Inhibit**. Exercise **delay, burst, and error modes** in fakes rather than only happy paths.
- **Deterministic busy-state testing (`test-support/src/delayed_daemon.rs`):** Wrap the real daemon with `DelayedDaemon::start` / `start_with` / `start_gated` + `DelayedDaemon::hold_until_removed(&hold_file, cap)` (file-backed hold gate) to hold individual D-Bus calls in flight without blocking unrelated calls or using flaky sleeps.
