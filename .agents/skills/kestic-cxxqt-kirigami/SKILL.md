---
name: kestic-cxxqt-kirigami
description: Guidelines and verified traps for Kestic GUI work using Rust, CXX-Qt, cxx-kde-frameworks (KI18n), Kirigami, QML/C++ offscreen smoke tests, clazy, and keyboard accessibility (NFR-09). Load when touching gui/, QML, C++ Qt bridges or smoke scenes, QAbstractListModel, offscreen smoke tests, or keyboard accessibility.
---

# Kestic CXX-Qt & Kirigami

## Stack & Registration (ADR-0001)

- **Versions & linker:** Keep `cxx-qt`, `cxx-qt-lib`, `cxx-qt-lib-extras`, and `cxx-qt-build` aligned in root `Cargo.toml`; `cxx-kde-frameworks` tracks its pinned git commit. `lld` is required (`scripts/bootstrap.sh`).
- **Build registration:** Register every new `.qml` file and every Rust module with `#[cxx_qt::bridge]` in `gui/build.rs` inside `CxxQtBuilder::new_qml_module(...)` (URI `net.daester.kestic`).
- **QML imports:** Every QML file must `import net.daester.kestic 1.0`, or module types fail to resolve outside the same folder during smoke tests.

## CXX-Qt & C++ Patterns

- Expose `QAbstractListModel` subclasses following `gui/src/backup/backups_model.rs`: `#[qobject] #[base = QAbstractListModel] #[qml_element]` in `extern "RustQt"`, overriding `data`, `roleNames`, and `rowCount` with `#[qinvokable] #[cxx_override]` and camelCase `#[cxx_name = "..."]`.
- Initialize `QApplication` (`cxx-qt-lib-extras`) with desktop style (`org.kde.desktop`), `KLocalizedString::set_application_domain("kestic")`, and `setup_localized_context` before loading QML (`gui/src/main.rs`).
- **`clazy` range-loop detaches (`gui/src/` C++):** `just _clippy` runs `scripts/clazy.sh` (`level0,level1`, `detaching-member`, `container-inside-loop`, etc.) over all C++ files under `gui/src/`. Wrap non-const Qt containers in `std::as_const(...)` in range-based `for` loops to avoid detaches, and avoid constructing Qt containers inside loops.

## Kirigami & Qt6 Gotchas

- **Pushing/replacing pages:** Instantiate `Component` pages via `comp.createObject(pageStack, props || {})` before `pageStack.push(...)` / `pageStack.replace(...)` (`gui/src/window/MainRouter.qml`).
- **`NavigationTabBar` width:** In wide layout, `maximumContentWidth` must fit German tab labels such as `"Snapshots"` on a single line.
- **Window title:** Main window title stays `"Kestic"` regardless of subpage; settings window title is `"Kestic einrichten"`.
- **Never replace `contentItem` of a `ToolButton` or `Button`:** With `org.kde.desktop`, Breeze draws icon and text itself, so a custom `contentItem` draws them twice, shifted. Set `text`, `icon.name`, and `display`; for custom content use `AbstractButton` or `ItemDelegate`.
- **Plain text on data-driven labels:** Set `textFormat: Text.PlainText` on every `Label`/`Text` showing user- or data-driven content (paths, hostnames, backup/destination names, tags, error messages) so `<` / `&` never trigger RichText/HTML rendering.
- **`Controls.Label.implicitWidth` is read-only in Qt 6.8/6.10:** Never assign `implicitWidth: 0` directly on a `Controls.Label`. Inside `Kirigami.FormLayout` (or layouts where wide children can overflow in narrow mode), wrap the label or row in `Item { implicitWidth: 0; Layout.fillWidth: true }`.
- **`Kirigami.CardsLayout` narrow-mode:** Set `maximumColumns: rootWindow.narrowMode ? 1 : 2`, `minimumColumnWidth: Kirigami.Units.gridUnit * 16`, `uniformCellWidths: true`, and `Layout.fillWidth: true` (`gui/src/overview/OverviewPage.qml`).
- **Wide-Split-View page reuse:** Key async state and callbacks by entity ID (ignore stale replies after selection changes) and clean up in `Component.onDestruction`.

## Accessibility (`NFR-09`)

- Every interactive control must be reachable via `Tab` / `Shift+Tab`, triggerable via `Enter` / `Space` (`Esc` closes dialogs), and expose a localized `Accessible.name`.
- Never encode status solely via color — pair color with text or an icon.

## Offscreen Smoke Tests

- Smoke tests live in `daemon/tests/it/m*_gui_smoke.rs` backed by C++ scenes in `gui/src/smoke/*.cpp` and `gui/src/smoke.rs`.
- Run with `QT_QPA_PLATFORM=offscreen`, isolated XDG tempdirs, `LC_ALL` cleared, `LANG=en_US.UTF-8`, and `LANGUAGE=en` / `LANGUAGE=de` in both wide and narrow (`26 gridUnit` min width) layouts.
- Visually inspect generated PNGs under `target/smoke-artifacts/` at full size and zoomed into dense text (breadcrumbs, toolbars, table headers, footers, dialogs).
- Smoke scenes, synthetic input (`qt_handleKeyEvent`/`qt_handleMouseEvent`), and `--simulate-status` stay behind Cargo feature `kestic-gui/test-harness` (enforced by `core/tests/it/m0_s05_deb_packaging.rs`).
- Product Qt helpers live in `gui/src/qt_bridge.{rs,cpp,h}`, never in smoke files. Never hardcode passwords in smoke scenes; generate via `strong_password()` and pass via `KESTIC_SMOKE_REPO_PASSWORD`.
