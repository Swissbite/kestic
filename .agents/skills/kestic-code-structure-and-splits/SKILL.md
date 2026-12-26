---
name: kestic-code-structure-and-splits
description: Playbooks for splitting oversized Rust, QML, C++ smoke, and test files near Kestic's 1,500-line and 150-line limits (NFR-12), feature-area layout (ADR-0011, `spec_code_structure.rs`), sub-`QObject` extraction from `gui/src/backend.rs`, `.config/nextest.toml` sharding, and smoke scene splits. Load when adding modules, reorganizing code, or approaching file/function size limits.
---

# Kestic Code Structure & Split Playbooks

## Hard Size & Path Limits (`NFR-12`)

- **1,500 lines per file:** `scripts/check-file-sizes.sh` (`just _static-checks`) and `test-support/tests/it/m6_s35_smoke_hygiene.rs` enforce `<= 1500` lines on **every** `.rs`, `.qml`, and `.cpp` file under `src/` and `tests/` across all 7 workspace crates (`build-stamp`, `core`, `i18n`, `pdeathsig`, `daemon`, `gui`, `test-support`) — **including** `<module>/tests.rs` unit-test files and `*/tests/` integration test files (target corridor 400–1,000 lines for tests; new/renamed test files use domain names instead of `m<N>_` prefixes).
- **150 lines per function:** `clippy::too_many_lines` (`clippy.toml` `too-many-lines-threshold = 150`), checked with `-D warnings` and no `#[allow(...)]` shortcuts.
- **Short paths:** `clippy::absolute_paths` (`clippy.toml` `absolute-paths-max-segments = 3`, exempting `cxx`); import parent modules, types, traits, and enums via `use`.

## Feature-Area Layout (`ADR-0011`, `spec_code_structure.rs`)

- **Rule (`docs/spec/adr/0011-code-nach-fachbereichen.md`, `docs/spec/architecture.md` §Code Structure):** From 3 files upwards in the same Glossary feature area, move them into `<area>/` next to `<area>.rs` (no `mod.rs`; new roots contain only `mod` declarations). Never create catch-all folders (`app`, `misc`, `utils`). Keep visibility minimal: private → `pub(super)` → `pub(crate)` → `pub` only when needed across crates/tests (`#![warn(unreachable_pub)]` in `core/src/lib.rs`).
- **Daemon service root (`core/tests/it/spec_code_structure.rs`):** `daemon/src/service.rs` holds only `mod` declarations and `use` re-exports matching the modules in `daemon/src/service/`.
- **Area-table parity (`core/tests/it/spec_code_structure.rs`):** Enforces exact parity between the area tables in `docs/spec/architecture.md` and disk for `core/src/`, `daemon/src/service/`, and `gui/src/`:
  - forbids `#[path = …]` and `*_tests.rs` files;
  - every QML file must sit directly inside a GUI area folder from the table and `import net.daester.kestic 1.0`;
  - non-area folders next to `<module>.rs` may contain **only** `tests.rs` (plus data files included via `include_bytes!`/`include_str!`), with no subdirectories.
- **Splitting an oversized `<module>/tests.rs`:** Because `spec_code_structure.rs` forbids `#[path]`, `*_tests.rs`, extra `.rs` files, and subdirectories inside `<module>/`, shrink a `<module>/tests.rs` approaching 1,500 lines by either (a) splitting `<module>.rs` into cohesive submodule(s) in the area (each with its own `<submodule>/tests.rs`) or (b) moving public-API tests to `<crate>/tests/it/`.
- **Protected-path note:** Updating the area table in `docs/spec/architecture.md` or registering new files in `gui/build.rs` touches level-3 protected paths (`kestic-milestone-autonomy/SKILL.md` §5), so those PRs require Leitstand/maintainer review instead of self-merge.

## Sub-`QObject` Extraction from `gui/src/backend.rs`

- `gui/src/backend.rs` (`KesticApp`, ~974 lines after extracting helper invokables into the `GuiHelpers` singleton in `gui/src/gui_helpers.rs`) delegates method bodies to `gui/src/backend/<module>.rs`, leaving mostly `#[cxx_qt::bridge]` properties, signals, and `#[qinvokable]` signatures in `backend.rs`.
- When moving cohesive state/actions out of `KesticApp` into a dedicated sub-`QObject`:
  1. **Flat bridge placement (`cxx-qt-build` 0.10 / `QTBUG-93443`):** Keep every `#[cxx_qt::bridge]` file directly under `gui/src/` (never in a subfolder) and register `.file("src/<bridge>.rs")` in `gui/build.rs` inside `CxxQtBuilder::new_qml_module(...)` — either as a dedicated flat bridge file (like `gui/src/build_info.rs`) or inside `gui/src/models.rs` (like `DestinationDraftState`).
  2. **`*Model` naming rule (`core/tests/it/spec_code_structure.rs`):** Every `type <Name>` ending in `Model` inside `gui/src/models.rs` must have its `pub struct <Name>Rust` and all `impl` blocks in `gui/src/<area>/<snake_case>.rs`. For non-list-model sub-`QObject` bridges placed in `gui/src/models.rs`, name them `*State` (not `*Model`, e.g. `DestinationDraftState` in `gui/src/destination/destination_input.rs`) or use a separate flat `gui/src/<bridge>.rs`.
  3. Place backing Rust structs/helpers in their feature area (`gui/src/<area>/`), update `docs/spec/architecture.md` if adding a new area module, and expose the `QObject` to QML via `#[qml_element]` or `#[qml_singleton]` (`import net.daester.kestic 1.0`).

## Smoke Scene Splits (`gui/src/smoke/`)

- Split growing C++ smoke scenes into domain-named files `gui/src/smoke/smoke_<area>_<topic>.cpp` (each `<= 1500` lines; shared helpers in domain-scoped `smoke_*_util.h` / `smoke_common.h`).
- Register every new `.cpp` and `.h` in `gui/src/smoke/manifest.txt` (read by `gui/build.rs` and `scripts/clazy.sh` so `rerun-if-changed`, test-harness compilation, and clazy cover them).
- Wire dispatch via `NamedScenario` tables (never `if (scen == …)` chains) and identify smoke check failures via `(__FILE__, __LINE__)` macros rather than manual integer error-code ranges or runtime arithmetic (`test-support/tests/it/m6_s35_smoke_hygiene.rs`).

## `.config/nextest.toml` Sharding & Concurrency Groups

- **`gui-smoke` (`max-threads = 4`, `priority = 50`):** Every `daemon/tests/it/*_gui_smoke.rs` and `*_gui_smoke/*.rs` module matches `test(/_gui_smoke::/)` automatically; add non-`_gui_smoke` tests that spawn the GUI binary explicitly to the `gui-smoke` override.
- **`heavy-integration` (`max-threads = 4`):** All other `daemon/tests/it/` modules join `heavy-integration` automatically unless excluded. New heavy `core/tests/it/` integration modules ending in `_restic` join `heavy-integration` automatically via `test(/_restic::/)`; add any other heavy `core/tests/it/` modules (spawning `restic` or local test servers) as `test(/^<module>::/)` in the `heavy-integration` filter in `.config/nextest.toml`.
- **Long-running & timing-sensitive tests:** Add modules with the slowest integration tests to the `priority = 50` override so they start first on their shard instead of straggling at the end; timing-sensitive main-thread gap tests (`dbus_responsiveness_gui_smoke::ac_m6_33_1_(window|edits|queries)`) use `threads-required = "num-cpus"` and `priority = 100`.
- Adding new `test(/^<module>::/)` filters to `heavy-integration` or `gui-smoke` in `.config/nextest.toml` is explicitly permitted without level-3 review (`kestic-milestone-autonomy/SKILL.md` §5); other `.config/nextest.toml` edits (such as standalone `priority = 50` or `threads-required` overrides) remain level-3 protected paths.
