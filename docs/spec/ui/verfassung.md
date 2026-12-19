# GUI-Verfassung (UI Constitution)

Verbindliche Kurzreferenz für alle QML-Änderungen unter `gui/src/` (QML-Modul `net.daester.kestic`). Ergänzt [index.md](index.md) und [stil-und-texte.md](stil-und-texte.md) (§11–§13). Verstösse gegen `V-01` bis `V-08` sind objektive `must-fix`-Kriterien in Reviews; `V-01` bis `V-06` prüft zusätzlich `scripts/check-qml-tokens.sh` in `just _static-checks`.

## 1. Erlaubte Tokens und gemeinsame Bausteine

- **Farben (`Kirigami.Theme`):** `textColor`, `backgroundColor`, `highlightColor`, `highlightedTextColor`, `neutralTextColor` / `neutralBackgroundColor`, `negativeTextColor` / `negativeBackgroundColor`, `positiveTextColor`, `activeTextColor`, `linkColor`, `visitedLinkColor` (Details: [stil-und-texte.md](stil-und-texte.md) §11.1).
- **Abstände, Grössen, Animation (`Kirigami.Units`):** `smallSpacing`, `mediumSpacing`, `largeSpacing`, `gridUnit`, `iconSizes.small` / `smallMedium` / `medium`, `shortDuration` / `longDuration` (§11.2).
- **Schriften (`Kirigami.Theme`):** System-Schrift (`defaultFont`), `smallFont`, `fixedWidthFont` (Pfade, Befehle, Logs, Regeln, Passphrasen), Überschriften über `Kirigami.Heading`.
- **Gemeinsame Bausteine (`gui/src/shared/`):** Vor neuen Hilfskomponenten zuerst prüfen, ob ein Baustein existiert:
  `ActionScrollablePage`, `DaemonAnswer`, `DialogAction`, `DialogFooter`, `EditorPage`, `ExcludeFolderPickerDialog`, `FieldError`, `FilterField`, `FocusRing`, `KeyboardList`, `KindChips`, `LiteralMessage`, `PageActionsBar`, `QueryStatus`, `ReturnActivator`, `RowChevron`, `RowIcon`, `ShowCommandDialog`, `TabNavTextArea`, `TitleSubtitleDelegate`, `UnsavedChangesDialog`, `UnsavedTabSwitchDialog`, `WrappedToolTip`.

## 2. Verbindliche Regeln (`V-01` bis `V-08`)

| ID | Regel | Verboten / Pflicht | Geprüft durch |
| --- | --- | --- | --- |
| **V-01** | Keine Hex-Farben | Keine `#rgb`, `#rrggbb`, `#aarrggbb` in QML; nur `Kirigami.Theme`-Tokens | `check-qml-tokens.sh`, UI-Review |
| **V-02** | Keine benannten Farbliterale | Keine Farbnamen wie `"red"`, `"blue"`; nur `"transparent"` ist zulässig | `check-qml-tokens.sh`, UI-Review |
| **V-03** | Keine festen Schriftgrössen | Keine Zahlenwerte für `font.pixelSize` / `font.pointSize`; `Kirigami.Theme.*Font` und `Kirigami.Heading` nutzen | `check-qml-tokens.sh`, UI-Review |
| **V-04** | Kein `contentItem` auf `ToolButton`/`Button` | Breeze (`org.kde.desktop`) zeichnet Icon + Text doppelt; `text`, `icon.name` und `display` setzen (oder `AbstractButton`/`ItemDelegate` nutzen) | `check-qml-tokens.sh`, UI-Review |
| **V-05** | Kein `disabledTextColor` auf aktiven Labels | Sekundärtext nutzt Standard-Textfarbe mit `opacity: 0.75` (`0.7`–`0.8`), nicht `disabledTextColor` (Kontrast + Semantik) | `check-qml-tokens.sh`, UI-Review |
| **V-06** | Kein ungeschützter `Text` / HTML-Injection | Kein rohes `Text { … }` ohne `textFormat: Text.PlainText`; datengetriebene `Label` immer mit `textFormat: Text.PlainText` | `check-qml-tokens.sh`, UI-Review |
| **V-07** | Nur `Kirigami.Units`-Abstände & `FormLayout` | Abstände über `Kirigami.Units.*`; Kinder in `Kirigami.FormLayout` mit `implicitWidth: 0; Layout.fillWidth: true` begrenzen | UI-Review |
| **V-08** | Eingefrorene `objectName`-Verträge | Bestehende `objectName`-Attribute sind Verträge für GUI-Smoke-Tests (`gui/src/smoke/`, `daemon/tests/it/m*_gui_smoke.rs`); nie umbenennen oder entfernen, ohne betroffene Smoke-Tests im selben PR anzupassen | Smoke-Tests, UI-Review |

## 3. Ausnahmen (Allowlist)

Wo eine Breeze- oder Kirigami-Eigenheit ausnahmsweise gegen `V-01`–`V-06` verstossen muss, steht direkt über oder auf der betroffenen Zeile ein expliziter Kommentar mit Regel-ID und Begründung:

```qml
// qml-token-allow: V-03 Text-Glyphe statt Icon, skaliert auf Kirigami.Units.iconSizes.small
font.pixelSize: Kirigami.Units.iconSizes.small * 1.5
```

Kommentare ohne Regel-ID oder ohne Begründung werden von `scripts/check-qml-tokens.sh` abgewiesen.
