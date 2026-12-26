# ADR 0001: Tech Stack Rust + CXX-Qt + Kirigami

- Status: **accepted (M0 spike completed)**; exact version pins have been lifted since 2026-11-21 (only lock: typescript `<7`), updates come via Renovate, partly with automerge ([decisions.md](../decisions.md))
- Date: 2026-11-16

## Context

Kestic is a native KDE Plasma desktop app and is implemented agentically. Candidates: C++/Kirigami, Rust/CXX-Qt/Kirigami, Python/PySide6.

| | C++/Kirigami | Rust/CXX-Qt/Kirigami | Python/PySide6 |
| --- | --- | --- | --- |
| KDE look (Kirigami) | ✅ native | ✅ via QML | ⚠️ possible, few examples |
| KF6 libraries | ✅ all | ⚠️ few, rest via D-Bus crates | ❌ hardly |
| Maturity / examples | ✅ high | ⚠️ young | ✅ high (Qt), ❌ (KDE) |
| Agentic implementation | ⚠️ memory bugs only at runtime | ✅ compiler catches a lot; ⚠️ CXX-Qt macros less known | ✅ fast, ⚠️ errors only at runtime |
| Core testable without GUI | ⚠️ with effort | ✅ very good | ✅ good |
| Review by maintainer | ⚠️ | ✅ preferred | – |

## Decision

Rust + CXX-Qt (0.10) + Kirigami (QML). Workspace `core` (pure Rust) / `daemon` / `gui`. In MVP one binary `kestic` with subcommands, the daemon loads Qt; split into `kestic-daemon` without Qt later (E17, FR-52, P3). Details: [architecture.md](../architecture.md), section "Tech Stack".

### Historical Versions (M0 Spike, Superseded)

The following table documents the historical state at the end of M0. Since 2026-11-21, version pins are lifted (only lock: `typescript <7`); current versions are in `Cargo.toml`, `rust-toolchain.toml`, and `scripts/bootstrap.sh`. Renovate bumps them and merges non-critical updates itself after green required checks ([decisions.md](../decisions.md), row "Renovate: Automerge"); `just verify` checks every combination. The CXX-Qt crates and `cxx-kde-frameworks` move together because `cxx-kde-frameworks` requires a specific CXX-Qt version.

| Component / Tool | Version (as of M0) | Source |
| --- | --- | --- |
| Rust toolchain | `1.100.0` (Edition 2024, MSRV 1.100) | `rust-toolchain.toml` |
| CXX-Qt (`cxx-qt`, `cxx-qt-lib`, `cxx-qt-lib-extras`, `cxx-qt-build`) | `=0.10.0` | `Cargo.toml` |
| `cxx` | `1.0` | `Cargo.toml` |
| `cxx-kde-frameworks` (`ki18n`, `kcoreaddons`, `kcrash`, `kiconthemes`, `kconfigwidgets`) | Git commit `5c51af42ad078feb89e4b7e590da9e3eab9e4d6d` (`MPL-2.0`) | `Cargo.toml`, `deny.toml` |
| `zbus` | `6.3.0` | `Cargo.toml` |
| `ksni` | `0.3.7` (`blocking`, `async-io`, `Unlicense`) | `Cargo.toml`, `deny.toml` |
| `notify-rust` | `4.19.0` | `Cargo.toml` |
| `cargo-deny` / `cargo-deb` | `0.20.2` / `3.8.0` | `scripts/bootstrap.sh` |
| Linker (Qt6/CXX-Qt) | `lld` (`qt-build-utils` prefers `lld` over `ld.gold`) | `scripts/bootstrap.sh` |
| Test binaries (PGP + SHA256 verified) | `restic` `0.18.0` & `0.20.0`, `rest-server` `0.14.0`, `rclone` `1.76.0` | `scripts/bootstrap.sh` |

### CXX-Qt Version (0.8.1 vs. 0.10.0, M0-S03, AC-M0-03-1)

Chosen was **`cxx-qt` 0.10.0** (with `cxx-qt-lib`, `cxx-qt-lib-extras`, and `cxx-qt-build` at the same version):

- `cxx-kde-frameworks` (`invent.kde.org/libraries/cxx-kde-frameworks`, needed e.g. for KI18n) itself already requires `cxx-qt = "0.10.0"`; `0.8.1` is incompatible with it.
- The reference system TUXEDO OS 24.04.5 uses Qt 6.10.2 and KDE Frameworks / Kirigami 6.24, which are currently supported by `0.10.0`.
- The older `0.8.1` from the KDE tutorial brings no advantage over `0.10.0` and would block later KF6 integration.

### Secret Service and Test Backend (M0-S08, AC-M0-08-1)

- **Production client:** Direct implementation of the `org.freedesktop.secrets` interface (`SecretServiceStore` in `daemon/src/secrets.rs` behind `core::secrets::SecretStore`) via `zbus = "6.3.0"` (`plain` session). Rationale: `secret-service` 5.2.0 from initial research does not exist on crates.io (`5.1.0` and `keyring 4.2.0` pull in `zbus 5` with the `unmaintained` advisories `RUSTSEC-2026-0370/0371/0372`), and `secret-service 6.0.0-rc.1` is a pre-release. The direct `zbus 6` client needs no extra crates and detects locked collections (`LockedOrPromptRequired`).
- **Fixed test backend for automated integration tests (AC-M0-08-1):** **Headless `gnome-keyring-daemon` in isolated `dbus-run-session`** (`--foreground --replace --unlock --components=secrets --control-directory <tempdir>` with empty password on `stdin` and sanitized host environment variables). Rationale: it tests the real D-Bus client `SecretServiceStore` including `OpenSession`, `CreateItem`, `SearchItems`, `GetSecrets`, and `Delete` end-to-end in `just verify` (~0.10 s, without interactive dialog and without accessing KWallet). For pure unit tests in `core`, `InMemorySecretStore` and `FileSecretStore` are also available behind the same `SecretStore` trait.

### i18n and String Lint Tool (M0-S09, NFR-06, E12)

- **Runtime mechanism:** **KI18n** via `cxx-kde-frameworks` (Git dependency on a commit, `allow-git` + `MPL-2.0` clarification in `deny.toml`; `libkf6iconthemes-dev`, `libkf6configwidgets-dev`, `libkf6kcmutils-dev` in `scripts/bootstrap.sh`). Both Rust (`cxx_kde_frameworks::ki18n::i18n` after `KLocalizedString::set_application_domain("kestic")`) and QML (`setup_localized_context` before `engine.load(...)`) pull translations from the same `.mo` file (`usr/share/locale/de/LC_MESSAGES/kestic.mo`, generated at build time in `gui/build.rs` via `msgfmt --check`). No fallback to `gettext-rs` + `qsTr` needed.
- **Fixed string lint tool (NFR-06):** **GNU gettext (`xgettext` + `msgcmp` + `msgattrib` + `msgfmt --check`)**, executed in `i18n/tests/it/po_catalog_pipeline.rs` (part of `just verify`): `xgettext --from-code=UTF-8 --keyword=i18n:1` extracts with `--language=C` from Rust and `--language=JavaScript` from QML into a temporary `.pot` file; `msgcmp po/de/kestic.po <.pot>`, `msgattrib --untranslated`, `msgattrib --only-fuzzy`, and `msgfmt --check` enforce 100% translated, error-free catalogs (extended in `i18n/tests/it/ui_text_ownership.rs` with checks for unwrapped UI strings in QML/Rust).

## Consequences

- **System integration & D-Bus connection lifetime:** `notify-rust 4.19.0`, `ksni 0.3.7`, and `zbus 6.3.0` work reliably under Plasma 6.6.6. **Important:** Handles for stateful Plasma/Portal sessions (`JobViewHandle` on `org.kde.JobViewServerV2`, `PortalInhibitGuard` on `org.freedesktop.portal.Inhibit`) must keep their `zbus::Connection` alive permanently, because both `kuiserver` and `xdg-desktop-portal` treat closing the sender connection as a crash/exit.
- **Notifications:** `kestic.notifyrc` without `KNotifications` does not allow effective per-event filtering in Plasma 6.6.6 (appears separately under *System Services*, while `desktop-entry` lands under *Applications*). Kestic's own notification toggles planned in F3 / §9.6 are therefore mandatory.
- **Temporary advisory exception (`ksni`):** `ksni 0.3.7` (`Unlicense`) transitively pulls in `zbus 5` with three `unmaintained` notices (`RUSTSEC-2026-0370/0371/0372`); until `ksni` moves to `zbus 6`, these remain documented as ignored in `deny.toml`.
- **Kirigami 6.24 / Qt 6.10.2:** Instantiate pushed `Component` pages via `comp.createObject(pageStack, props)`; for `NavigationTabBar` in wide layout, account for `maximumContentWidth` per tab so longer German labels ("Wiederherstellen") remain single-line.
