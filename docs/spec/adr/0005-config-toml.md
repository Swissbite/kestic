# ADR 0005: Configuration as TOML

- Status: accepted
- Date: 2026-11-15

## Context

KDE standard would be KConfig/INI; for Rust, KConfig bindings are not established, TOML + `serde` is natural.

## Decision

`~/.config/kestic/config.toml` with `config_version` + migration, without secrets (NFR-03, F13). Only the daemon writes (F14).

## Consequences

Schema and persistence: [domain-model.md](../domain-model.md).
