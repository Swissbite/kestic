# Kestic

A native KDE Plasma desktop app for encrypted backups with [restic](https://restic.net). Pick what to back up and where — Kestic runs schedules in the background, previews overwrites before restoring, and shows you the restic command behind every run. The name combines KDE and restic.

[Website](https://swissbite.github.io/kestic/) · [Handbook](https://swissbite.github.io/kestic/docs/) · [Releases](https://github.com/Swissbite/kestic/releases) · [v0.10.3 Release Highlights](docs/releases/v0.10.3.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://swissbite.github.io/kestic/screenshots/m6-overview-reasons-dark-wide-en.png" />
  <source media="(prefers-color-scheme: light)" srcset="https://swissbite.github.io/kestic/screenshots/m6-overview-reasons-wide-en.png" />
  <img alt="Kestic overview with a recovery kit notice banner and three backup cards: Photos overdue with source unavailable, Laptop waiting for AC power, and Home backed up just now." src="https://swissbite.github.io/kestic/screenshots/m6-overview-reasons-wide-en.png" />
</picture>

<table>
  <tr>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="https://swissbite.github.io/kestic/screenshots/m6-timeline-example-dark-wide-en.png" />
        <source media="(prefers-color-scheme: light)" srcset="https://swissbite.github.io/kestic/screenshots/m6-timeline-example-wide-en.png" />
        <img alt="Retention settings with the Standard preset of 7 daily, 4 weekly, and 12 monthly snapshots, a color-coded three-lane timeline with a hover callout listing the keeping rules for a snapshot, and a Preview button." src="https://swissbite.github.io/kestic/screenshots/m6-timeline-example-wide-en.png" />
      </picture>
      <br />
      <sub>Retention timeline: see which rule keeps each snapshot, with details on hover.</sub>
    </td>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="https://swissbite.github.io/kestic/screenshots/m4-restore-dialog-dark-wide-en-overwrite.png" />
        <source media="(prefers-color-scheme: light)" srcset="https://swissbite.github.io/kestic/screenshots/m4-restore-dialog-wide-en-overwrite.png" />
        <img alt="Restore dialog set to the original location with overwrite mode Always, warning that existing files will be overwritten and listing the affected file before confirming." src="https://swissbite.github.io/kestic/screenshots/m4-restore-dialog-wide-en-overwrite.png" />
      </picture>
      <br />
      <sub>Restore preview warns before overwriting existing files.</sub>
    </td>
  </tr>
</table>

## Install & Supported Platforms

- **Prebuilt package (`amd64` `.deb`):** Download the latest release from [GitHub Releases](https://github.com/Swissbite/kestic/releases). Built and tested on **TUXEDO OS 24.04** (requires **Qt ≥ 6.10** and **KDE Frameworks ≥ 6.24**). Installing the `.deb` optionally configures Kestic's signed APT repository (`https://swissbite.github.io/kestic/apt`) so **KDE Discover** and `apt` deliver future updates automatically.
- **Other Linux distributions:** Systems with **Qt 6.10+** and **KDE Frameworks 6.24+** can build Kestic from source (see [Building & Testing](#building--testing)). Packaging requests for additional distributions or formats are welcome on [GitHub Issues](https://github.com/Swissbite/kestic/issues).
- **Backup engine:** Uses system `restic >= 0.18.0`, or downloads and PGP/SHA-256-verifies an official restic release directly during setup.

## Features

- **Guided setup:** Five-step onboarding with ready defaults (home folder, daily schedule, standard retention, common excludes), a dry-run size estimate before writing anything, and live **Exclude Rules** checks with quick fixes, plain-folder import from **Expert Rules**, and cleanup of missing excluded folders.
- **Destinations & restic:** Local folders, external USB drives (with safe-removal protection and **Safely Remove** unmount/eject), SFTP (with explicit host-key trust), REST, S3, Backblaze B2, Azure, Google Cloud, Swift, and rclone remotes. Uses system `restic >= 0.18.0` or downloads and PGP/SHA-256-verifies a Kestic-managed release.
- **Background automation:** Hourly (`1`–`23` hours), daily, weekday, weekly, custom-day, and **When drive is connected** (USB plug-in with minimum interval and unplugged reminder) schedules with catch-up after sleep or shutdown, calm **Drive not plugged in** status, AC power / network / Wi-Fi conditions, retries, overdue alerts, live error counts during active runs, per-destination maintenance (scheduled or on-demand via **Run Maintenance Now…**), System Tray, and graceful sleep / Plasma logout lock release.
- **Snapshots, keys & care:** Browse, search, compare, mount read-only as a folder in Dolphin (`restic mount` over FUSE), and safely delete snapshots (with preview and optional cleanup for unassigned or foreign snapshots), or jump straight to recent snapshots and the latest run from a backup's detail page; restore into a new folder by default (preserving a single selected folder's name, with the target folder shown in Plasma notifications, the restore banner, and run details) or to the original location only after an overwrite preview. Offline ≥128-bit recovery kits (saveable directly to removable media with read-back verification, verifiable anytime via **Test Recovery Kit…** with optional periodic reminders), in-app repository password rotation, and metadata snapshots let you reconnect on a new computer, adopt your backups, and restore your files.
- **Help, updates & diagnostics:** Built-in offline and online handbook in English, German, and Swiss German (**F1** anywhere, plus contextual troubleshooting links on error messages), localized `man kestic` manual pages (English and German), redacted diagnostic bundle export, signed APT repository with DEP-11 metadata for KDE Discover updates, «Show Command» for every restic action, «Copy Shell Environment» for terminal use without exposing secrets (stored in KWallet / Secret Service), readable run logs, `kestic --help`, full keyboard navigation, and Orca screen-reader support.
- **Languages & locale formatting:** English and German desktop interface (standard German `de` plus build-time Swiss `de_CH` and Liechtenstein `de_LI` variants), localized desktop launcher, notification settings, and AppStream metadata, locale-aware numbers and sizes in maintenance previews and dry runs, and a single-file translation workflow from `po/kestic.pot` (see [CONTRIBUTING.md](CONTRIBUTING.md)).

## Project status and security

Kestic is a young project (`v0.10.3`, Clear prompts & honest status), developed with spec-driven, AI-assisted coding workflows and verified automatically on every change via `just verify`: dual-version integration tests against both `restic 0.18.0` and the latest restic release, offscreen QML smoke tests (light and dark themes, English and German), `cargo clippy -D warnings`, `clazy` and `clang-tidy` on the C++ bridge, `cargo deny check`, and `reuse lint`.

### Security and threat model

- **Keyring-backed credentials:** Repository passwords and backend credentials stay in KWallet (or any `org.freedesktop.secrets` keyring) and are supplied to `restic` on demand via `RESTIC_PASSWORD_COMMAND` (`kestic secret get`) or child-process environment variables.
- **Zero plaintext secrets in config, logs, or arguments:** Passwords and tokens are never written to configuration files, command-line arguments (`argv`), run logs, copied shell environments, or redacted diagnostic bundles; temporary password files (used during destination tests, dry runs, and key operations) are created with `0600` permissions inside `0700` directories under `$XDG_RUNTIME_DIR` and removed immediately afterwards (with leftover cleanup on daemon startup).
- **Offline ≥128-bit recovery kit:** Initializing a new repository creates an independent ≥128-bit recovery passphrase for offline storage (exported with `0600` permissions or saved to removable media with read-back verification) that Kestic does not store in the keyring; only when connecting an existing read-only repository via its recovery passphrase is that passphrase stored in the keyring so restores work.
- **Verified SFTP host keys:** SFTP checks host keys strictly against Kestic's own `known_hosts` file alongside `~/.ssh/known_hosts` and `/etc/ssh/ssh_known_hosts` without ever modifying the latter two; unknown servers require explicit SHA-256 fingerprint confirmation before saving to Kestic's file, runs refuse changed keys, and entries stored only in Kestic's file can be replaced only after explicit fingerprint comparison in Test Connection.
- **Staged key rotation:** Changing a repository password or renewing a recovery kit adds the new key, proves it with `restic snapshots`, saves it to the password store (or confirms offline storage), and checks key IDs before removing an old key — always leaving at least one proven working key intact.
- **Graceful shutdown on sleep, logout, and unexpected exit:** On system sleep (`systemd-logind` `PrepareForSleep` delay inhibitor) and Plasma logout (`SIGTERM`, up to a 10 s shared shutdown deadline), Kestic sends `SIGTERM` to active `restic` runs so child processes stop and attempt to release repository locks before exiting; if the background service terminates unexpectedly, active `restic` children also receive `SIGTERM` to stop and attempt lock release (if a run exits before finishing lock release, any remaining stale local lock can be unlocked in Kestic once the process has exited).
- **No telemetry or phone-home:** Kestic collects no telemetry, usage analytics, or automatic crash reports; network connections go only to your configured destinations, plus GitHub on explicit restic release downloads or online handbook fallback (app updates are delivered solely via `apt` / KDE Discover).

For attacker assumptions, trust boundaries (including the boundary of processes running as the same user or root), and full risk analysis, see the complete threat model in [docs/spec/architecture.md#threat-model-f18](docs/spec/architecture.md#threat-model-f18).

## Links

- **Website & Handbook:** [swissbite.github.io/kestic](https://swissbite.github.io/kestic/) ([Handbook](https://swissbite.github.io/kestic/docs/)), available in English, German, and Swiss German and built from [site/](site/) with localized screenshots rendered by the GUI test suite.
- **Releases & highlights:** [GitHub Releases](https://github.com/Swissbite/kestic/releases) · [docs/releases/v0.10.3.md](docs/releases/v0.10.3.md) · [docs/releases/v0.10.2.md](docs/releases/v0.10.2.md) · [docs/releases/v0.10.1.md](docs/releases/v0.10.1.md) · [docs/releases/v0.10.0.md](docs/releases/v0.10.0.md) · [docs/releases/v0.9.2.md](docs/releases/v0.9.2.md) · [docs/releases/v0.9.1.md](docs/releases/v0.9.1.md) · [docs/releases/v0.9.0.md](docs/releases/v0.9.0.md) · [docs/releases/v0.8.0.md](docs/releases/v0.8.0.md) · [docs/releases/v0.7.1.md](docs/releases/v0.7.1.md) · [docs/releases/v0.7.0.md](docs/releases/v0.7.0.md) · [docs/releases/v0.6.0.md](docs/releases/v0.6.0.md)
- **Accessibility statement:** [ACCESSIBILITY.md](ACCESSIBILITY.md)
- **Contributing & translating:** [CONTRIBUTING.md](CONTRIBUTING.md) (including the single-file pull request workflow from `po/kestic.pot`)
- **Specification:** [docs/spec/](docs/spec/) — start at [verhalten/index.md](docs/spec/verhalten/index.md) and [requirements.md](docs/spec/requirements.md).
- **UI specification:** [docs/spec/ui/index.md](docs/spec/ui/index.md)
- **Agent & contributor guide:** [AGENTS.md](AGENTS.md)

## Tech Stack

- **Core, daemon & GUI bridge:** Rust (`edition = "2024"`, MSRV `1.101`), CXX-Qt `0.10.0`, `cxx-kde-frameworks` (KI18n), `zbus 6.12.0`, SQLite (`rusqlite`)
- **UI:** Kirigami (`>= 6.24`), Qt 6 (`>= 6.10`, tested on TUXEDO OS 24.04 / Plasma `6.6`)
- **Backup engine:** `restic >= 0.18.0`, from the system or downloaded and checked by Kestic

## Building & Testing

1. Install system dependencies, Rust toolchain, `cargo-deny`, `cargo-deb`, and isolated test binaries (`restic` `0.18.0` + latest, `rest-server`, `rclone`) via:

   ```bash
   ./scripts/bootstrap.sh
   ```

   On non-Debian/Ubuntu distributions, install the Qt 6.10+, KDE Frameworks 6.24+, and Kirigami development packages from your distribution, then run `KESTIC_BOOTSTRAP_SKIP_APT=1 ./scripts/bootstrap.sh` for the Rust toolchain and test binaries (and build the binary with `cargo build --release`).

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

- **Append-only / immutable destinations:** Destinations that only allow appending (append-only, immutable) are not supported in `v0.10.3`, because retention and maintenance run `restic forget` and `prune`.

## Acknowledgements

Kestic does not back up anything by itself: every backup, check and restore is done by [restic](https://restic.net), which Kestic runs and shows you the command for. Thanks to the restic authors and contributors for a backup tool that is fast, secure and well documented.

Kestic is an independent project, not affiliated with or endorsed by KDE e.V. or the restic project. KDE is a registered trademark of KDE e.V. The name «restic» refers to that project and belongs to its authors.

## License

`GPL-3.0-or-later` (REUSE 3.0 compliant; build/CI scripts use `BSD-2-Clause` and docs/specs use `CC-BY-SA-4.0`, see [LICENSES/](LICENSES/) and [.reuse/dep5](.reuse/dep5)).
