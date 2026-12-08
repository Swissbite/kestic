---
name: kestic-cxxqt-kirigami
description: Guidelines and verified patterns for Kestic GUI work using Rust, CXX-Qt, cxx-kde-frameworks (KI18n), Kirigami, QML offscreen smoke tests, and keyboard accessibility (NFR-09). Load for GUI stories.
---

# Kestic CXX-Qt & Kirigami Skill

Use this skill whenever implementing or modifying anything in `gui/`, QML files, `QAbstractListModel` bridges, offscreen smoke tests, or keyboard/accessibility checks.

## Stack & Build Rules (ADR-0001)

- **Versions:** See root `Cargo.toml` for current crate versions. `cxx-qt`, `cxx-qt-lib`, `cxx-qt-lib-extras` and `cxx-qt-build` must stay aligned; `cxx-kde-frameworks` tracks its pinned git commit in `Cargo.toml`. `just verify` decides whether a combination works.
- **Linker:** `lld` is required (`scripts/bootstrap.sh`) to avoid `ld.gold` bugs/warnings with Qt6/CXX-Qt.
- **Build registration:** Every new `.qml` file and every Rust module containing `#[cxx_qt::bridge]` must be registered in `gui/build.rs` inside `CxxQtBuilder::new_qml_module(...)` (module URI `net.daester.kestic`).
- **Thin GUI layer:** Keep domain logic, restic calls, config persistence, and scheduling out of `gui/` (`core/` + `daemon/` own logic; `gui/` talks to `daemon` over D-Bus `…Kestic1`).

## CXX-Qt Patterns

- Follow `gui/src/backup/backups_model.rs` for exposing `QAbstractListModel` to QML:
  - `#[qobject] #[base = QAbstractListModel] #[qml_element]` inside `extern "RustQt"`.
  - Override `data`, `roleNames`, and `rowCount` with `#[qinvokable] #[cxx_override]` and explicit `#[cxx_name = "..."]` where camelCase is expected by Qt.
- Initialize `QApplication` (`cxx-qt-lib-extras`) with desktop style (`org.kde.desktop`) and `KLocalizedString::set_application_domain("kestic")` + `setup_localized_context` before loading QML (see `gui/src/main.rs`).

## Kirigami & Qt6 Gotchas

- **Pushing/replacing pages:** Instantiate `Component` pages via `comp.createObject(pageStack, props || {})` before `pageStack.push(...)` / `pageStack.replace(...)` (see `gui/src/window/Main.qml`).
- **`NavigationTabBar` width:** In wide layout, `maximumContentWidth` must fit longer German labels such as `"Wiederherstellen"` on a single line.
- **Window title:** Main window title always stays `"Kestic"` regardless of active subpage; settings window title is `"Kestic einrichten"`.
- **Never replace `contentItem` of a `ToolButton` or `Button`:** With `org.kde.desktop`, Breeze draws icon and text itself, so a custom `contentItem` draws them twice, shifted. Set `text`, `icon.name` and `display` instead; for fully custom content use `AbstractButton` or `ItemDelegate` with its own `background`.
- **Plain text on all data-driven labels:** Always set `textFormat: Text.PlainText` on every `Label`/`Text` displaying user- or data-driven content (paths, hostnames, backup/destination names, snapshot tags, error messages) so `<` / `&` never trigger RichText/HTML injection or broken rendering.
- **`Kirigami.FormLayout` width trap:** Children inside `Kirigami.FormLayout` that grow unboundedly (such as wrapping labels, rows or path fields) can force the form wider than the viewport in narrow mode; wrap or constrain them with `Item { implicitWidth: 0; Layout.fillWidth: true }` (or explicit `Layout.fillWidth: true` with `implicitWidth: 0`) so the form stays within the page width.
- **Wide-Split-View page reuse:** Detail pages in split view can be reused across selections — key all async state and in-flight callbacks by entity ID (ignore stale replies after selection changes) and cancel/clean up in `Component.onDestruction`.
- **QML files by area:** Pages, dialogs and their models live in `gui/src/<area>/` (`docs/spec/architecture.md` §Code-Struktur) and are listed in `gui/build.rs`. Every QML file must `import net.daester.kestic 1.0`: without it, module types resolve only inside the same folder and fail only during smoke tests.
- **No silent QML warnings:** Treat any QML/Qt warning on `stderr` as a test failure.

## Accessibility & Keyboard Navigation (`NFR-09`)

- Every interactive control must be reachable in visual order via `Tab` / `Shift+Tab` and triggerable via `Enter` / `Space` (`Esc` closes dialogs/modals).
- Every interactive element must set a non-empty `Accessible.name` (localized via `i18n(...)`).
- Never encode status solely via color — always pair color with text or icon.
- Follow `docs/spec/ui/` strictly (no invented terms; verify against `docs/spec/glossary.md`).

## Offscreen Smoke Tests & Visual Inspection

- GUI smoke tests live in `daemon/tests/m*_gui_smoke.rs` (plus `core/tests/m1_gui_smoke.rs`) backed by C++ scenes in `gui/src/smoke/*.cpp` and `gui/src/smoke.rs`.
- Run with `QT_QPA_PLATFORM=offscreen`, isolated XDG tempdirs, `LC_ALL` cleared, `LANG=en_US.UTF-8`, and `LANGUAGE=en` / `LANGUAGE=de`. Check both wide and narrow (`26 gridUnit` minimum width) layouts.
- Always inspect generated screenshots in `target/smoke-artifacts/` at full size and zoomed into dense text (breadcrumbs, toolbars, table headers, footers, dialogs). A visible defect blocks the story like a failing test (`kestic-milestone-autonomy`, `prompts/review-ui.md`).
- Smoke scenes, synthetic input (`qt_handleKeyEvent`/`qt_handleMouseEvent`), and `--simulate-status` exist only under Cargo feature `kestic-gui/test-harness` (never enabled in `.deb`; enforced by `core/tests/m0_s05_deb_packaging.rs`).
- Product Qt helpers (clipboard, KI18n substitution, keyboard handling) live in `gui/src/qt_bridge.{rs,cpp,h}`, never in smoke files.
- Smoke scenes never hardcode secrets: Rust tests generate passwords via `strong_password()` and pass them via `KESTIC_SMOKE_REPO_PASSWORD`.
