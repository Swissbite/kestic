# Kestic

A KDE Plasma desktop app for easy backups with [restic](https://restic.net). Pick what and where. Kestic does the rest and shows you the restic command behind every run. The name combines KDE and restic.

**Status:** Milestone M7 (`v0.7.0`, updates, help and care) feature-complete on `m7`, pending manual acceptance on TUXEDO OS / KDE Plasma 6.6; latest stable MVP release is `v0.6.0`. See [v0.7.0 release highlights](docs/releases/v0.7.0.md) and [v0.6.0 release highlights](docs/releases/v0.6.0.md).

## Features

- **Guided setup:** Five-step onboarding with ready defaults (home folder, daily schedule, standard retention, common excludes) and a dry-run size estimate before writing anything.
- **Destinations & restic:** Local folders, external drives, SFTP (with explicit host-key trust), REST, S3, Backblaze B2, Azure, Google Cloud, Swift, and rclone remotes. Uses system `restic >= 0.18.0` or downloads and PGP/SHA-256-verifies a Kestic-managed release.
- **Background automation:** Hourly (`1`–`23` hours), daily, weekly, and monthly schedules with catch-up after sleep or shutdown, AC power / network / Wi-Fi conditions, retries, overdue alerts, per-destination maintenance (clean up & verify), System Tray, and clean sleep / Plasma logout (`SIGTERM`) lock release.
- **Restore, keys & care:** Browse, search, compare, and safely delete snapshots (with preview); restore into a new folder by default (with the target folder shown in Plasma notifications, the restore banner, and run details) or to the original location only after an overwrite preview. Offline ≥128-bit recovery kits (saveable directly to removable media with read-back verification), in-app repository password rotation, and metadata snapshots let you reconnect on a new computer, adopt your backups, and restore your files.
- **Help, updates & diagnostics:** Built-in offline and online handbook (**F1** anywhere, plus contextual troubleshooting links on error messages), redacted diagnostic bundle export, signed APT repository with DEP-11 metadata for KDE Discover updates, «Show Command» for every restic action, «Copy Shell Environment» for terminal use without exposing secrets (stored in KWallet / Secret Service), readable run logs, `kestic --help` & `man kestic`, full keyboard navigation, and Orca screen-reader support.

## Links

- **Website & Handbook:** [swissbite.github.io/kestic](https://swissbite.github.io/kestic/) ([Handbook](https://swissbite.github.io/kestic/docs/)), built from [site/](site/) with screenshots rendered by the GUI test suite.
- **Release highlights:** [docs/releases/v0.7.0.md](docs/releases/v0.7.0.md) · [docs/releases/v0.6.0.md](docs/releases/v0.6.0.md)
- **Accessibility statement:** [ACCESSIBILITY.md](ACCESSIBILITY.md)
- **Specification (German):** [docs/spec/](docs/spec/) — start at [backlog.md](docs/spec/backlog.md) and [requirements.md](docs/spec/requirements.md). Internal working specifications under `docs/spec/` are maintained exclusively in German.
- **UI specification (German):** [docs/spec/ui/index.md](docs/spec/ui/index.md)
- **Agent & contributor guide:** [AGENTS.md](AGENTS.md)

## Tech Stack

- **Core, daemon & GUI bridge:** Rust (`edition = "2024"`, MSRV `1.100`), CXX-Qt `0.10.0`, `cxx-kde-frameworks` (KI18n), `zbus 6.3.0`, SQLite (`rusqlite`)
- **UI:** Kirigami (`>= 6.24`), Qt 6 (`6.10` on reference system TUXEDO OS / Plasma `6.6`)
- **Backup engine:** `restic >= 0.18.0`, from the system or downloaded and checked by Kestic

## Building & Testing

1. Install system dependencies, Rust toolchain, `cargo-deny`, `cargo-deb`, and isolated test binaries (`restic` `0.18.0` + latest, `rest-server`, `rclone`) via:

   ```bash
   ./scripts/bootstrap.sh
   ```

2. Run the full verification suite (`fmt`, `clippy -D warnings`, `clazy` on the C++ code, `clang-tidy` on the shipped `qt_bridge.cpp`, `.deb` packaging, QML offscreen smoke tests, unit & dual-version integration tests, `cargo deny check`, `reuse lint`):

   ```bash
   just verify
   ```

3. Build only the Debian package:

   ```bash
   just deb
   ```

   The resulting `.deb` package is written under `target/debian/`.

## Known limitations

- **Append-only / immutable destinations:** Destinations that only allow appending (append-only, immutable) are not supported in the MVP, because retention and maintenance run `restic forget` and `prune`.
- **Background service crash:** After a crash of the Kestic service (not a normal stop), a running `restic` process finishes on its own; Kestic does not stop it ([#140](https://github.com/Swissbite/kestic/issues/140), planned after M6).

## Acknowledgements

Kestic does not back up anything by itself: every backup, check and restore is done by [restic](https://restic.net), which Kestic runs and shows you the command for. Thanks to the restic authors and contributors for a backup tool that is fast, secure and well documented.

Kestic is an independent project, not affiliated with or endorsed by KDE e.V. or the restic project. KDE is a registered trademark of KDE e.V. The name «restic» refers to that project and belongs to its authors.

## License

`GPL-3.0-or-later` (REUSE 3.0 compliant; build/CI scripts use `BSD-2-Clause` and docs/specs use `CC-BY-SA-4.0`, see [LICENSES/](LICENSES/) and [.reuse/dep5](.reuse/dep5)).
