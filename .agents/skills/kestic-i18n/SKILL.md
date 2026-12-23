---
name: kestic-i18n
description: KI18n workflow, single-owner text architecture, po/de/kestic.po Standard German rules, just pot sync, and i18n/tests/it lints (NFR-06). Load when adding or changing user-visible strings, po/de/kestic.po, or D-Bus/SQLite codes.
---

# Kestic i18n

- **Catalog spelling (`po/de/kestic.po`):** Standard German with `ß`, `„…“`, and `25\u{a0}%` (NBSP) — never Swiss guillemets (`«…»`). `de_CH` and `de_LI` (`ss`, `«…»`, `25%`) are generated at build time by `scripts/po-generate-variants.sh` (`msgfilter`). English prose uses typographic quotes (`‘…’`, `“…”`, `’`), never guillemets or ASCII quotes outside explicit code/path tokens (`i18n/tests/it/m6_s30_typographic_quotes.rs`).
- **Sync `po/kestic.pot` and `po/de/kestic.po` immediately:** After any `msgid` add/change/remove, run `just pot` and merge into `po/de/kestic.po` using deterministic flags matching `scripts/extract-pot.sh` (`--sort-by-file --add-location=file --no-fuzzy-matching`), suppressing `.po~` backups and stripping `#~` obsolete entries:
  ```bash
  msgmerge --quiet --update --backup=none --sort-by-file --add-location=file --no-fuzzy-matching \
      po/de/kestic.po po/kestic.pot && msgattrib --no-obsolete -o po/de/kestic.po po/de/kestic.po
  ```
  Never omit `--backup=none` (it leaves untracked `po/de/kestic.po~` files) or `msgattrib --no-obsolete` (obsolete `#~` entries fail `m1_s16_i18n`). Translate all new entries in the same change — 0 untranslated, 0 fuzzy, 0 obsolete `#~` entries, valid placeholders (`msgfmt --check`, checked by `i18n/tests/it/m1_s16_i18n.rs` and `daemon/tests/it/m1_s16_i18n.rs`).
- **Single owner per text** (`docs/spec/dbus-api.md` §Texts and Translations):
  - Shared daemon + GUI texts live in `kestic-i18n` (`i18n/src/messages.rs`, `i18n_noop("…")`, rendered per side via `tr(&Message)`; QML reads via `Texts`).
  - Reused GUI-only texts live in `gui/src/ui_texts.rs` (`GuiText`: Rust `GuiText::Close.text()`, QML `Texts.label("close")` / `Texts.labelArgs("code", [a, b])`).
  - Never repeat a `msgid` across two production files (`i18n/tests/it/text_ownership.rs`).
- **Wire codes & literals:** D-Bus and SQLite store `kestic_i18n::codes` values, never localized prose. Pass string literals (not variables) to `i18n*` / `ki18n` so `xgettext` extracts them.
- **Percentages:** Pass numeric `MessageArg::Percent` and render through `PERCENT_PATTERN` (`i18n/tests/it/percent.rs`).
- **Other i18n lints:** `i18n/tests/it/no_raw_ui_texts.rs` (no raw visible strings in UI/daemon), `i18n/tests/it/simple_language.rs` (short, jargon-free EN/DE; writes `target/smoke-artifacts/texts-en-de.md`).
