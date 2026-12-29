# Accessibility

Kestic aims to be usable for everyone on KDE Plasma 6, following the KDE Human Interface Guidelines.

## Commitment

- **Keyboard navigation:** Every interactive control is reachable in visual order with `Tab` / `Shift+Tab` and activated with `Enter` or `Space`; dialogs and popups close with `Esc` and return focus to the control that opened them.
- **Screen reader support:** Interactive controls expose an `Accessible.name` (and `Accessible.description` where needed), lists and cards include their status as text, and state changes (runs starting, finishing, or failing) are announced via `Accessible.announce`.
- **No color-only status:** Status information is always paired with text or an icon, and all UI colors come from `Kirigami.Theme.*`.

## Supported Environments

- **Desktop:** KDE Plasma 6 (Qt >= 6.10, KDE Frameworks >= 6.24, Kirigami >= 6.24)
- **Themes:** Breeze Light, Breeze Dark, and Breeze High Contrast
- **Screen reader:** Orca (via Qt Accessibility / AT-SPI)
- **Display scaling:** Standard and HiDPI scaling
- **Reference system:** TUXEDO OS (KDE Plasma 6.6, Qt 6.10)

## Verification

- **Automated (`just verify`):**
  - `AC-M6-09-2`: offscreen `Tab` focus-chain traversal and `Enter`/`Space` activation across all application screens.
  - `AC-M6-09-3`: non-empty `Accessible.name` and non-color status representation across all application screens, alongside the `AC-M6-41-*` screen-reader and focus checks.
  - `AC-M6-09-5`: QML source check ensuring only `Kirigami.Theme.*` colors are used.
- **UI review:** offscreen screenshots in Breeze Light and Dark (English and German) are reviewed before milestone completion.
- **Manual acceptance:** tracked in the milestone's closing issue on GitHub (alongside [#105](https://github.com/Swissbite/kestic/issues/105), [#107](https://github.com/Swissbite/kestic/issues/107)) — covers keyboard-only everyday operation, Orca screen reader walkthrough (`AC-M6-41-11`), and Breeze High Contrast / RTL layout (`AC-M6-09-7`).

## Known Limitations

- **Custom keyboard shortcuts:** A shortcut configuration dialog is planned for a future release.
- **Desktop & screen reader verification:** Automated checks run offscreen in Breeze Light/Dark; live Orca, Breeze High Contrast, and RTL checks are verified during manual acceptance ([#105](https://github.com/Swissbite/kestic/issues/105), [#107](https://github.com/Swissbite/kestic/issues/107)).

## Reporting Issues

If you encounter an accessibility barrier, please open an issue on [GitHub Issues](https://github.com/Swissbite/kestic/issues/new) with the **`accessibility`** label and include your Plasma version, theme, and assistive technology (such as Orca).
