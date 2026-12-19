# ADR 0010: License and REUSE

- Status: accepted
- Date: 2026-11-15 (updated 2026-11-16)

## Context

The path to becoming an official KDE project should remain open if needed ([KDE Licensing Policy](https://community.kde.org/Policies/Licensing_Policy)), while keeping the license simple for the Rust ecosystem (incl. `Apache-2.0` and `MPL-2.0` crates) without needing a KDE e.V. proxy. The KDE Licensing Policy explicitly permits `GPL-3.0-or-later` for applications for license compatibility.

## Decision

| Files | License |
| --- | --- |
| Source code (Rust, QML) | `GPL-3.0-or-later` |
| Build files (`Cargo.toml`, `build.rs`, `justfile`) | `BSD-2-Clause` (policy names CMake; applying to Cargo is interpretation) |
| Documentation, icons | `CC-BY-SA-4.0` |
| Non-copyrightable files | `CC0-1.0` |

REUSE 3.0 from the start, `reuse lint` in `just verify`.

## Consequences

Cleanly compatible with `Apache-2.0` and `MPL-2.0` dependencies in the Rust ecosystem (unlike `GPL-2.0-only`), future-proof for later GPL versions without a `LicenseRef-KDE-Accepted-GPL` proxy, and simultaneously covered by the KDE Licensing Policy for applications. Path to official KDE project: Incubation → KDE Review; acceptance of Rust/CXX-Qt there is unverified, not needed for a hobby project.
