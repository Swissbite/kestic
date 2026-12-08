---
name: kestic-i18n
description: KI18n workflow, single-owner text architecture, po/de/kestic.po catalog rules, and automated i18n/language/typography lints (NFR-06). Load when adding or changing user-visible strings or D-Bus/SQLite codes.
---

# Kestic i18n Skill

Use this skill whenever adding or changing user-visible text in Rust or QML, editing `po/de/kestic.po`, or passing status/error codes across D-Bus or SQLite.

## Language & Catalog Rules (KI18n + GNU gettext, `NFR-06`)

- **Language convention:** Spec documents (`docs/spec/`) use German (Swiss orthography, `ss` instead of `ß`). Code, identifiers, and `i18n(...)` source `msgid`s are **English**; German translations live in `po/de/kestic.po`.
- **Single owner per text** (`docs/spec/dbus-api.md` §Texte und Übersetzungen):
  - Texts needed by **both** daemon and GUI live in `kestic-i18n` (`i18n/src/messages.rs`, marked with `i18n_noop("…")`, rendered per side via `tr(&Message)`; QML reads shared labels from the `Texts` singleton).
  - GUI-only texts used in multiple places live once in `gui/src/ui_texts.rs` (`GuiText`: Rust `GuiText::Close.text()`, QML `Texts.label("close")` / `Texts.labelArgs("code", [a, b])`); repeated form blocks become one QML component.
  - **No `msgid` may appear in two production files.** `i18n/tests/text_ownership.rs` fails on duplicates, unknown `Texts` codes, or unused `GuiText` variants.
- **Language-independent wire codes:** Daemon ↔ GUI D-Bus payloads and SQLite records carry `kestic_i18n::codes` enum/string codes, never localized prose; each consumer renders the user's locale locally.
- **Extractable literals:** Always pass string literals to `i18n(...)` / `i18nc(...)` / `i18np(...)` (never opaque variables) so `xgettext` extracts every entry cleanly.
- **Immediate catalog sync:** Update `po/de/kestic.po` in the same change as any `msgid` edit — 0 untranslated entries, 0 fuzzy entries, valid format placeholders (`msgfmt --check`, checked by `core/tests/m1_s16_i18n.rs`).
- **Locale env var gotcha:** `glibc`/`gettext` ignores `LANGUAGE` when `LANG=C.UTF-8` is set. In tests checking `LANGUAGE=de` vs `LANGUAGE=en`, set `LANG=en_US.UTF-8` and clear `LC_ALL` and `LC_MESSAGES`.

## Automated i18n Lints (`i18n/tests/`)

Every user-visible string change must keep these lint suites green:

- **No raw UI texts (`i18n/tests/no_raw_ui_texts.rs`):** Every visible string in QML, tray, notifications, and window titles must flow through `i18n*`, `Texts.label*`, or `recoveryActionLabel` — no raw sentences in production UI/daemon code.
- **Simple language (`i18n/tests/simple_language.rs`):** Checks both English `msgid`s and German `msgstr`s for short sentences and absence of technical jargon (outside explicit spec/expert allowlists). Generates the side-by-side catalog review list at `target/smoke-artifacts/texts-en-de.md`.
- **Typographic quotes (`i18n/tests/m6_s30_typographic_quotes.rs`):** English prose uses typographic quotes and apostrophes (`‘…’`, `“…”`, `’`), never guillemets or ASCII `"` / `'` outside explicit code/path tokens; German prose uses Swiss guillemets (`«…»`).
- **Locale-aware percentages (`i18n/tests/percent.rs`):** Carry percentages as numeric `MessageArg::Percent` and render through the catalog's `PERCENT_PATTERN` (`"%1%"`), producing `25 %` (NBSP) in German and `25%` in English.
