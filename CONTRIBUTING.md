# Contributing to Kestic

Thank you for helping improve Kestic. For build setup, architecture notes, and coding conventions, see [AGENTS.md](AGENTS.md) and [README.md](README.md).

## Translating Kestic

Adding a new language requires only a single file pull request with `po/<lang>/kestic.po`:

1. Copy the template `po/kestic.pot` to `po/<lang>/kestic.po` (for example `po/fr/kestic.po`).
2. Add the SPDX header at the top of the file:

   ```po
   # SPDX-FileCopyrightText: <Year> <Your Name> <your@email>
   # SPDX-License-Identifier: GPL-3.0-or-later
   ```

3. Fill in the catalog header (`Language`, `Language-Team`, `Last-Translator`, `PO-Revision-Date`, and `Plural-Forms` for your language) and keep `charset=UTF-8`.
4. Translate all entries so the catalog is **100% translated with 0 fuzzy entries**, keeping placeholders such as `%1` and `%2` intact.
   - Use short, clear sentences in everyday language.
   - The `%1%` entry controls percentage formatting in your language (for example `%1%`, or `%1 %` with a literal UTF-8 non-breaking space `U+00A0` between `%1` and `%`, as in `po/de/kestic.po`).
   - Regional variants `de_CH` and `de_LI` are generated automatically at build time from `po/de/kestic.po`.
   - Follow the terminology in [docs/spec/glossary.md](docs/spec/glossary.md) and use typographic quotation marks for your language (verified by `cargo nextest run -p kestic-i18n`).
5. Verify your catalog locally (optional, also checked automatically in CI):

   ```bash
   cargo nextest run -p kestic-i18n
   reuse lint
   ```

6. Open a pull request containing just `po/<lang>/kestic.po`. The build compiles every `po/<lang>/kestic.po` automatically and installs it into the `.deb` package, desktop entries, notification configuration, and AppStream metadata.

### Updating `po/kestic.pot` after string changes

When a code change adds, edits, or removes translatable strings, refresh `po/kestic.pot` and update `po/<lang>/kestic.po` in the same pull request:

```bash
just pot
```
