---
name: kestic-packaging
description: Debian .deb packaging invariants via cargo-deb, package metadata, AppStream, manpage, systemd shutdown drop-in, build-path stripping, and test-feature exclusion (NFR-01, P34). Load when touching packaging/ or Cargo.toml deb metadata.
---

# Kestic `.deb` Packaging Skill

Use this skill whenever modifying `packaging/`, `[package.metadata.deb]` in `gui/Cargo.toml`, manpages, AppStream metadata, systemd units, or `just deb`.

## Building the `.deb` (`NFR-01`, `P34`)

- **Always build via `just deb`** (part of `just verify`), never plain `cargo deb`.
- `just deb` strips build-machine paths (`--remap-path-prefix`, `-ffile-prefix-map`); a plain `cargo deb` leaks `/home/...` paths into `/usr/bin/kestic`, which fails `core/tests/m0_s05_deb_packaging.rs`.

## Verified Package Metadata & Contents (`gui/Cargo.toml`)

Whenever `gui/Cargo.toml` or `packaging/` changes, verify with `dpkg-deb -I`, `dpkg-deb -c`, and `core/tests/m0_s05_deb_packaging.rs`:

- **`Depends`:** `$auto`, `gpgv`, `libqt6core6t64 (>= 6.10)`, `libqt6qml6 (>= 6.10)`, `qml6-module-org-kde-kirigami (>= 6.24)`, `qml6-module-org-kde-kirigamiaddons-datetime (>= 1.11)`, `qml6-module-org-kde-kirigamiaddons-tableview (>= 1.11)` — never pin an exact Qt patch version.
- **`Recommends`:** `restic (>= 0.18.0)`.
- **`Suggests`:** `rclone, openssh-client`.
- **Autostart & systemd shutdown window:**
  - `/etc/xdg/autostart/net.daester.Kestic.daemon.desktop` installed as a Debian conffile with `Exec=kestic daemon --autostart` and `TryExec=/usr/bin/kestic` (inert after `apt remove`, removed by `apt purge`).
  - `/usr/lib/systemd/user/app-net.daester.Kestic.daemon@autostart.service.d/shutdown.conf` sets `KillMode=mixed` and `TimeoutStopSec=15s` so session logout sends `SIGTERM` only to the daemon, keeping `ssh`/`rclone` alive while restic cleans up remote locks.
- **Desktop, AppStream, Manpage, Locale & Icons:**
  - `/usr/share/applications/net.daester.Kestic.desktop` (checked with `desktop-file-validate`),
  - `/usr/share/metainfo/net.daester.Kestic.metainfo.xml` (checked with `appstreamcli`),
  - `/usr/share/man/man1/kestic.1.gz`,
  - `/usr/share/knotifications6/kestic.notifyrc`,
  - `/usr/share/locale/de/LC_MESSAGES/kestic.mo`,
  - `/usr/share/icons/hicolor/scalable/apps/kestic.svg` and `status/kestic-symbolic.svg`.

## Test-Feature Safety & REUSE

- **Never ship test features:** Both `kestic-gui/test-harness` (smoke scenes, Qt Test symbols, `--simulate-status`) and `kestic-core/test-trust-anchor` (release download mock override) must **never** be enabled in `.deb` builds. `core/tests/m0_s05_deb_packaging.rs` enforces this on the packaged binary.
- **REUSE compliance:** Every new or moved packaging file must carry valid SPDX headers (or a `.reuse/dep5` rule) and pass `reuse lint`.
