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
- **Static QML token linter (`scripts/check-qml-tokens.sh`, `V-01`..`V-06`):** Runs in `just _static-checks` against `docs/spec/ui/verfassung.md` — forbids raw hex colors (`V-01`), named colors other than `"transparent"` (`V-02`), fixed `font.pixelSize`/`pointSize` (`V-03`), `ToolButton` custom `contentItem` (`V-04`), `disabledTextColor` (`V-05`), and unprotected text (`V-06`: raw `Text`, data-driven `Label` without `Text.PlainText`, `SelectableLabel` without `TextEdit.PlainText`, `Heading`, `ListSectionHeader` without plain-text `contentItem`, `InlineMessage`, `PlaceholderMessage` `text`/`explanation`, `PromptDialog` / `UnsavedChangesDialog` `title`/`subtitle`). Rare exceptions require `// qml-token-allow: V-0<1-6> <reason>` on the same or immediately preceding line.
- **Never replace `contentItem` of a `ToolButton` or `Button` (`V-04`):** With `org.kde.desktop`, Breeze draws icon and text itself, so a custom `contentItem` draws them twice, shifted. Set `text`, `icon.name`, and `display`; for custom content use `AbstractButton` or `ItemDelegate`.
- **Shared safe components (`gui/src/shared/`):**
  - **`LiteralMessage` (`gui/src/shared/LiteralMessage.qml`):** Always use instead of `Kirigami.InlineMessage` for data-driven messages; bind `plainText:` (never `text:`) so `<`/`&` are HTML-escaped and internal wrapping switches to `TextEdit.Wrap` for long unbroken paths/codes. Set `breakSentences: true` on multi-sentence banners with actions to prevent beside/below action layout oscillation.
  - **`WrappedToolTip` (`gui/src/shared/WrappedToolTip.qml`):** Plain-text wrapping tooltip based on `QtQuick.Templates.ToolTip` so Breeze's AutoText `Label` is never instantiated behind `contentItem`.
  - **`KeyboardList` (`gui/src/shared/KeyboardList.qml`):** Mandatory single-Tab-stop `ListView` wrapper (enforced by `core/tests/it/guardrails/qml_lints.rs` — never declare a plain `ListView` or Tab-stop `Repeater` rows; rows use `focusPolicy: Qt.ClickFocus` and arrow/Home/End/Page keys handle selection and paged `fetchMore`).
- **Plain text on data-driven labels (`V-06`):** Set `textFormat: Text.PlainText` (or `TextEdit.PlainText` on `SelectableLabel`) on every label showing user- or data-driven content (paths, hostnames, backup/destination names, tags, error messages) so `<` / `&` never trigger RichText/HTML rendering.
- **QML-arity trap with `QMetaObject::invokeMethod`:** Qt matches QML `function f(a, b)` signatures by exact argument count — omitting trailing optional parameters silently returns `false` without calling the function. Always pass the exact declared arity, padding unused QML arguments with `Q_ARG(QVariant, QVariant())` (e.g. `openAddDestinationWizard`, `saveForGuard`), and assert the `invokeMethod` return value in smoke checks.
- **`Controls.Label.implicitWidth` is read-only in Qt 6.8/6.10:** Never assign `implicitWidth: 0` directly on a `Controls.Label`. Inside `Kirigami.FormLayout` (or layouts where wide children can overflow in narrow mode), wrap the label or row in `Item { implicitWidth: 0; Layout.fillWidth: true }`.
- **`Kirigami.CardsLayout` narrow-mode:** Set `maximumColumns: rootWindow.narrowMode ? 1 : 2`, `minimumColumnWidth: Kirigami.Units.gridUnit * 16`, `uniformCellWidths: true`, and `Layout.fillWidth: true` (`gui/src/overview/OverviewPage.qml`).
- **Wide-Split-View page reuse:** Key async state and callbacks by entity ID (ignore stale replies after selection changes) and clean up in `Component.onDestruction`.

## Accessibility (`NFR-09`)

- Every interactive control must be reachable via `Tab` / `Shift+Tab`, triggerable via `Enter` / `Space` (`Esc` closes dialogs), and expose a localized `Accessible.name`.
- Never encode status solely via color — pair color with text or an icon.

## Offscreen Smoke Tests

- Smoke tests live in `daemon/tests/it/*_gui_smoke.rs` backed by C++ scenes in `gui/src/smoke/*.cpp` and `gui/src/smoke.rs`.
- **Smoke hygiene (`test-support/tests/it/m6_s35_smoke_hygiene.rs`):** Smoke checks across all `gui/src/smoke/smoke_*.{cpp,h}` (`CHECK*`, `SMOKE_CHECK*`, `wait_then`, `poll_backup_run`, `smoke_fail`) identify failure locations via `(__FILE__, __LINE__)` macros — do not invent manual numeric error codes or compute codes with runtime arithmetic (`base + i`), and keep any remaining numeric codes globally unique. Use condition waits (`wait_until`/`wait_then`) instead of sleeps (`wait_ms` only with a `// quiet window:` comment), use shared `CHECK*`/`SMOKE_CHECK*` macros (never `M3_CHECK`/`M4_CHECK`), and dispatch scenarios through `NamedScenario` tables (never `if (scen == …)` chains).
- Run with `QT_QPA_PLATFORM=offscreen`, isolated XDG tempdirs, `LC_ALL` cleared, `LANG=en_US.UTF-8`, and `LANGUAGE=en` / `LANGUAGE=de` in both wide and narrow (`26 gridUnit` min width) layouts.
- Visually inspect generated PNGs under `target/smoke-artifacts/` at full size and zoomed into dense text (breadcrumbs, toolbars, table headers, footers, dialogs).
- Smoke scenes, synthetic input (via `QTest` only, never private Qt headers or `qt_handle*Event`), and `--simulate-status` stay behind Cargo feature `kestic-gui/test-harness` (enforced by `core/tests/it/deb_packaging/binary_hardening.rs` and `core/tests/it/guardrails/rust_hygiene.rs`).
- Product Qt helpers live in `gui/src/qt_bridge.{rs,cpp,h}`, never in smoke files. Never hardcode passwords in smoke scenes; generate via `strong_password()` and pass via `KESTIC_SMOKE_REPO_PASSWORD`.

## Programmatic UI & Layout-Invariant Testing

- **Reusable checker (`gui/src/smoke/smoke_layout_invariants.{h,cpp}`):** Include `"src/smoke/smoke_layout_invariants.h"` and call `assert_window_layout_invariants(window, opts, code)` (preferred: auto-scopes to the topmost open dialog or currently active page(s)) or `assert_page_layout_invariants(window, root, viewport, opts, code)` (for a specific page/dialog subtree). Populate `LayoutInvariantOptions { screen_name, layout_mode, lang, … }`; failures print `[screen | mode | lang] rule: item='…' — measured vs. viewport`.
- **`active_page_viewport` scoping:** `active_page_viewport(page)` resolves a page's horizontal viewport (`flickable` for `ScrollablePage`, else `contentItem` or `page`). Prefer `assert_window_layout_invariants` (which checks `flickable->contentItem` against `active_page_viewport(page)` and checks `page->header`/`footer` separately against `page`); passing `root = page` with `viewport = active_page_viewport(page)` directly measures full-width headers/footers against the inner flickable's vertical scrollbar clearance and produces false positives.
- **Required widths & languages:** Sweep every new or changed screen in both `en` and `de` across three widths: **narrow** (`minWidth` = `26 gridUnit`, `~432–468 px`), **breakpoint edge** (`~34.5 gridUnit`, just below `narrowMode`'s `35 gridUnit` threshold), and **wide** (`1180×740`). The multi-screen regression sweep lives in `gui/src/smoke/smoke_m8_layout_sweep.cpp` (`daemon/tests/it/window_a11y_layout_gui_smoke/layout_and_rendering.rs`).
- **`V-07` & narrow/DE traps:** Inside `Kirigami.FormLayout`, unbound `RowLayout` / `GridLayout` children and German labels/buttons (`"Anderen Ordner wählen…"`, `"Aufbewahrung:"`) easily push forms past `minWidth`. Bound composite rows with `implicitWidth: 0; Layout.fillWidth: true`, set `Layout.minimumWidth: 0` on growing `TextField`s, stack field + long button via `GridLayout { columns: rootWindow.narrowMode ? 1 : 2 }`, set `wideMode: !rootWindow.narrowMode` where narrow forms must stay single-column, and use `wrapMode: Text.Wrap` on long prose/paths.
- **False-positive rules:**
  - *Settling:* Always settle before measuring (`settle_for_layout` runs `finish_incubation`, waits for `!pages_moving`, performs polish/`grabWindow()` passes, and waits for geometry stability so async `Kirigami.FormLayout` relayouts converge).
  - *Active-page scoping:* Scope checks to the active dialog's `contentItem` or active page(s) in `PageRow`/`ColumnView`; skip inactive `ColumnView` pages, closed popups/drawers (`opacity <= 0.01`, zero size), and clipped-out ancestors.
  - *Scrollable subtrees:* Horizontally scrollable containers (`QQuickScrollView` or horizontal `Flickable` with `contentWidth > width`, e.g. command/log/excludes text areas) are checked for their outer box only; their scrolling children are exempted from horizontal bounds. Vertical `Flickable`s check `[0, flick->width()]` and visible vertical scrollbar clearance when `contentHeight > height`.
  - *Intentional elide:* Only opt out genuinely unbounded dynamic text (long file paths, snapshot IDs, single-line `NavRow` summaries, combo `displayText`, spec-mandated single-line headers) via `LayoutInvariantOptions::allow_elide_objects` (prefer semantic `objectName`s on the specific label) or dynamic property `smokeAllowElide: true` — never blanket-exempt a whole screen.
