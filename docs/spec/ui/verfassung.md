# GUI Constitution (UI Constitution)

Binding quick reference for all QML changes under `gui/src/` (QML module `net.daester.kestic`). Complements [index.md](index.md) and [stil-und-texte.md](stil-und-texte.md) (§11–§13). Violations of `V-01` through `V-08` are objective `must-fix` criteria in reviews; `V-01` through `V-06` are additionally checked by `scripts/check-qml-tokens.sh` in `just _static-checks`.

## 1. Allowed Tokens and Shared Components

- **Colors (`Kirigami.Theme`):** `textColor`, `backgroundColor`, `highlightColor`, `highlightedTextColor`, `neutralTextColor` / `neutralBackgroundColor`, `negativeTextColor` / `negativeBackgroundColor`, `positiveTextColor`, `activeTextColor`, `linkColor`, `visitedLinkColor` (details: [stil-und-texte.md](stil-und-texte.md) §11.1).
- **Spacing, sizes, animation (`Kirigami.Units`):** `smallSpacing`, `mediumSpacing`, `largeSpacing`, `gridUnit`, `iconSizes.small` / `smallMedium` / `medium`, `shortDuration` / `longDuration` (§11.2).
- **Fonts (`Kirigami.Theme`):** system font (`defaultFont`), `smallFont`, `fixedWidthFont` (paths, commands, logs, rules, passphrases), headings via `Kirigami.Heading`.
- **Shared components (`gui/src/shared/`):** Before creating new helper components, check whether a shared component already exists:
  `ActionScrollablePage`, `DaemonAnswer`, `DialogAction`, `DialogFooter`, `EditorPage`, `ExcludeFolderPickerDialog`, `FieldError`, `FilterField`, `FocusRing`, `KeyboardList`, `KindChips`, `LiteralMessage`, `PageActionsBar`, `QueryStatus`, `ReturnActivator`, `RowChevron`, `RowIcon`, `ShowCommandDialog`, `TabNavTextArea`, `TitleSubtitleDelegate`, `UnsavedChangesDialog`, `UnsavedTabSwitchDialog`, `WrappedToolTip`.

## 2. Binding Rules (`V-01` to `V-08`)

| ID | Rule | Forbidden / Required | Checked by |
| --- | --- | --- | --- |
| **V-01** | No hex colors | No `#rgb`, `#rrggbb`, `#aarrggbb` in QML; only `Kirigami.Theme` tokens | `check-qml-tokens.sh`, UI review |
| **V-02** | No named color literals | No color names such as `"red"`, `"blue"`; only `"transparent"` is allowed | `check-qml-tokens.sh`, UI review |
| **V-03** | No fixed font sizes | No numeric values for `font.pixelSize` / `font.pointSize`; use `Kirigami.Theme.*Font` and `Kirigami.Heading` | `check-qml-tokens.sh`, UI review |
| **V-04** | No `contentItem` on `ToolButton`/`Button` | Breeze (`org.kde.desktop`) draws icon + text twice; set `text`, `icon.name`, and `display` (or use `AbstractButton`/`ItemDelegate`) | `check-qml-tokens.sh`, UI review |
| **V-05** | No `disabledTextColor` on active labels | Secondary text uses standard text color with `opacity: 0.75` (`0.7`–`0.8`), not `disabledTextColor` (contrast + semantics) | `check-qml-tokens.sh`, UI review |
| **V-06** | No unprotected `Text` / HTML injection | No raw `Text { … }` without `textFormat: Text.PlainText`; data-driven `Label` always with `textFormat: Text.PlainText` | `check-qml-tokens.sh`, UI review |
| **V-07** | Only `Kirigami.Units` spacing & `FormLayout` | Spacing via `Kirigami.Units.*`; constrain children in `Kirigami.FormLayout` with `implicitWidth: 0; Layout.fillWidth: true` | UI review |
| **V-08** | Frozen `objectName` contracts | Existing `objectName` attributes are contracts for GUI smoke tests (`gui/src/smoke/`, `daemon/tests/it/*_gui_smoke.rs` and `*_gui_smoke/*.rs`); never rename or remove without updating affected smoke tests in the same PR | Smoke tests, UI review |

## 3. Exceptions (Allowlist)

Where a Breeze or Kirigami quirk exceptionally requires violating `V-01`–`V-06`, place an explicit comment with the rule ID and reason directly above or on the affected line:

```qml
// qml-token-allow: V-03 Text glyph instead of icon, scaled to Kirigami.Units.iconSizes.small
font.pixelSize: Kirigami.Units.iconSizes.small * 1.5
```

Comments without a rule ID or without a reason are rejected by `scripts/check-qml-tokens.sh`.
