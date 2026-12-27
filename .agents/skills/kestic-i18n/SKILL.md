---
name: kestic-i18n
description: KI18n workflow, single-owner text architecture, po/de/kestic.po Standard German rules, just po-sync, and i18n/tests/it lints (NFR-06). Load when adding or changing user-visible strings, po/de/kestic.po, or D-Bus/SQLite codes.
---

# Kestic i18n

- **Catalog spelling (`po/de/kestic.po`):** Standard German with `ß`, `„…“`, and `25\u{a0}%` (NBSP) — never Swiss guillemets (`«…»`). `de_CH` and `de_LI` (`ss`, `«…»`, `25%`) are generated at build time by `scripts/po-generate-variants.sh` (`msgfilter`). English prose uses typographic quotes (`‘…’`, `“…”`, `’`), never guillemets or ASCII quotes outside explicit code/path tokens (`i18n/tests/it/copy_style_and_terms.rs`).
- **Sync `po/kestic.pot` and `po/de/kestic.po` immediately:** After any `msgid` add/change/remove, run `just po-sync` (which runs `just pot` and `scripts/po-sync.sh` using `--sort-by-file --add-location=file --no-fuzzy-matching --backup=none` plus `msgattrib --no-obsolete`). Never leave untracked `po/de/kestic.po~` backups or `#~` obsolete entries. Translate all new entries in the same change — 0 untranslated, 0 fuzzy, 0 obsolete `#~` entries, valid placeholders (`msgfmt --check`, checked by `i18n/tests/it/po_catalog_pipeline.rs` and `daemon/tests/it/window_a11y_layout_gui_smoke/window_and_navigation.rs`).
- **Single owner per text** (`docs/spec/dbus-api.md` §Texts and Translations):
  - Shared daemon + GUI texts live in `kestic-i18n` (`i18n/src/messages.rs`, `i18n_noop("…")`, rendered per side via `tr(&Message)`; QML reads via `Texts`).
  - Reused GUI-only texts live in `gui/src/ui_texts.rs` (`GuiText`: Rust `GuiText::Close.text()`, QML `Texts.label("close")` / `Texts.labelArgs("code", [a, b])`).
  - Never repeat a `msgid` across two production files (`i18n/tests/it/ui_text_ownership.rs`).
- **Wire codes & literals:** D-Bus and SQLite store `kestic_i18n::codes` values, never localized prose. Pass string literals (not variables) to `i18n*` / `ki18n` so `xgettext` extracts them.
- **Percentages:** Pass numeric `MessageArg::Percent` and render through `PERCENT_PATTERN` (`i18n/src/messages/tests.rs`).
- **Other i18n lints:** `i18n/tests/it/ui_text_ownership.rs` (no raw visible strings in UI/daemon), `i18n/tests/it/copy_style_and_terms.rs` (short, jargon-free EN/DE; writes `target/smoke-artifacts/texts-en-de.md`).
