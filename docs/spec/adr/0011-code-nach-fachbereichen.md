# ADR 0011: Code by Feature Areas, D-Bus as the Sole Stable Interface

- Status: accepted
- Date: 2026-12-02

## Context

`core/src`, `daemon/src/service`, and `gui/src` lay flat: 69, 27, and 38 Rust files on one level, plus 67 QML files in `gui/src/qml/`. In Rust, modules are also visibility boundaries; flat means almost everything sees everything and no area has its own interface. Long paths like `crate::destination::generic::missing_credentials(…)` turn every move into many changes without added value.

AC-M4-00-1 (c) required during the M4 split that the public API of `core` remain unchanged. Its test pinned the 19 top-level modules of that time. Thus names like `history`, `scheduler`, and `backup_progress` stayed at the top even where the glossary defines an area (Run = `Run`, Schedule = `Schedule`).

## Decision

- Code is organized by feature areas: from three files upwards, a folder `<area>/` next to the root `<area>.rs`, without `mod.rs`. Area names come from the [Glossary](../glossary.md) and are identical across `core`, daemon, and GUI. In the GUI, QML files, models, and texts of a page sit together in their area's folder.
- Visibility draws the boundary of an area: private, `pub(super)`, `pub(crate)`, `pub` only for other crates and tests.
- Paths: `use` instead of long paths; checked with `clippy::absolute_paths` across the workspace.
- The sole stable external interface is the D-Bus interface per [dbus-api.md](../dbus-api.md). The API of `core` is an internal workspace interface: it may change with every refactor; `daemon` and `gui` update in the same pull request.

The detailed rules and area tables live in [architecture.md](../architecture.md) §Code Structure.

## Consequences

- AC-M4-00-1 (c) is superseded in the part "the public API of `core` remains unchanged"; the part about the D-Bus interface continues to apply and is verified by AC-M6-67-2 (a).
- Modules that were only at the top because of AC-M4-00-1 (c) moved into their area (M6-S68).
- Any break between `core`, `daemon`, and `gui` is caught at compile time; a change to the D-Bus interface requires a change to `dbus-api.md` and otherwise fails in tests.
- New modules need an area or stay flat as singletons. An area has a clear boundary; catch-all folders whose name says nothing about the contents (`app`, `misc`, `utils`) do not exist. The daemon area `state` is bounded like this: the state the daemon holds, caches, and publishes via `StatusChanged` and the tray.
