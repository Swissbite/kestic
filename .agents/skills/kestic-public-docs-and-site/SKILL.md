---
name: kestic-public-docs-and-site
description: Guidelines and build/verification traps for public documentation, the Astro/TypeScript showcase site, the online and offline F1 handbook (`site/src/content/docs/`), `README.md`, `docs/releases/<tag>.md`, screenshot manifests, Voice & Text Culture, and Glossary rules. Load when touching `site/`, `README.md`, `docs/releases/`, or `packaging/screenshots.tsv`.
---

# Kestic Public Docs & Showcase Site

## Single Pipeline (`site/`, Astro + TypeScript)

- `site/` (Astro, TypeScript, pnpm — pinned in `site/package.json` and `site/pnpm-lock.yaml`) is the sole pipeline for both the multilingual showcase site (`/kestic/`, `/kestic/de/`, `/kestic/de-ch/`) and the online + offline `F1` handbook (`/usr/share/doc/kestic/html/` inside `.deb`).
- Never introduce `.js`/`.mjs`/`.cjs` files under `site/src/` and never add a Markdown renderer crate in Rust (`scripts/check-guardrails.sh`, `AGENTS.md` §Single Pipeline).
- **Swiss German (`de-ch`) is build-derived:** `site/src/i18n/de-ch.ts` derives `de-ch` automatically from `de` (`ß → ss`, `„…“` → `«…»`, `%1%`). Never create `site/src/content/docs/de-ch/` or hand-edit `de-ch` prose.

## Online & Offline `F1` Handbook (`site/src/content/docs/`)

- **1:1 EN & DE parity:** Every English page under `site/src/content/docs/` must have a matching German page under `site/src/content/docs/de/` (`core/tests/it/deb_packaging/docs_html.rs`). Update both languages in the same PR whenever user-visible behaviour, UI flows, or error guidance change.
- **SPDX header placement:** `site/src/content/docs/**/*.md` is **not** covered by `.reuse/dep5`. Keep `---` on line 1 for Astro frontmatter and place the SPDX header immediately after the closing `---`:
  ```markdown
  <!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
  <!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->
  ```
- **Links, anchors & troubleshooting invariants:**
  - Use relative `.md` links or `#anchor` references within the same locale (`site/src/integrations/docs-links.ts`).
  - Avoid empty `<a id="…"></a>` anchors (`site/src/integrations/docs-offline.ts`).
  - Keep an H2 `<h2 id="<error_kind>">` heading (not `{#id}`, not H3) for every `ErrorKind::ALL` entry in both `site/src/content/docs/troubleshooting/index.md` and `site/src/content/docs/de/troubleshooting/index.md` (`core/tests/it/deb_packaging/docs_html.rs`).
  - `site/src/integrations/docs-offline.ts` enforces `assertNoBrokenEmphasis` and rejects `<script type="module">` and root-relative URLs with a build error (`assertNoForbiddenMarkup`), so offline templates and Markdown must use `<script is:inline>` and relative links for `file://`.

## Showcase Site, Verification & Screenshots

- **Post-build i18n verification (`site/src/integrations/site-i18n-verify.ts`):** Runs on `just site` and checks EN/DE/DE-CH routes, `<link rel="alternate" hreflang="…">` (`en`, `de`, `de-CH`, `x-default`), root-only language redirect (`site/src/i18n/language-detect.ts` reading `navigator.languages` + `kestic-lang`), full no-JS fallbacks (static switcher links, direct PNG lightbox links), Swiss orthography on `de-ch`, and bidirectional showcase ↔ handbook cross-links.
- **Two distinct screenshot manifests:**
  - **Showcase website (`site/src/screenshots.ts`):** Lists light and dark PNGs per locale (`en`, `de`, `de-ch`) with dimensions and crop boxes. `site/src/integrations/screenshots.ts` copies them from `target/smoke-artifacts/` (or `KESTIC_SCREENSHOTS_DIR`) into gitignored `site/public/screenshots/`; never commit generated screenshots.
  - **AppStream metainfo (`packaging/screenshots.tsv`):** Tab-separated release asset name, GUI smoke PNG filename, and English caption (first row is the default screenshot). `packaging/` is a protected path; adding or editing captions requires running `just po-sync` and translating them in `po/de/kestic.po` (`scripts/extract-pot.sh`, `i18n/tests/it/po_catalog_pipeline.rs`).
- **Build & test commands:**
  - `just site-offline` — runs `pnpm --dir site test` and builds `site/dist-offline/` (`site/astro.offline.config.ts`); works without smoke screenshots.
  - `KESTIC_SCREENSHOTS_ALLOW_MISSING=true just site` — story inner-loop check when full `target/smoke-artifacts/*.png` are not present locally (same mode as `just _site-tests`).
  - `just site` (without `KESTIC_SCREENSHOTS_ALLOW_MISSING`) — required at Milestone Closing once full smoke screenshots are present in `target/smoke-artifacts/`.

## `README.md` & Release Highlights (`docs/releases/<tag>.md`)

- **Milestone closing:** Align English `README.md` with the shipped feature set and add `docs/releases/<tag>.md` following `docs/releases/README.md` (`AGENTS.md` step 7). Never bump version numbers in `Cargo.toml` — versions come only from Git tags created by the maintainer via `.github/workflows/release.yml`.
- **Critical line-1 rule for `docs/releases/<tag>.md`:** `docs/*` is already licensed via `.reuse/dep5` (`CC-BY-SA-4.0`), and `.github/scripts/release-notes.sh` aborts publishing unless **line 1 is `---`**. Never put `<!-- SPDX-… -->` comments before the frontmatter of `docs/releases/<tag>.md`.
- **Release frontmatter:** Only `milestones:` (exact GitHub milestone titles, `  - <title>`) and optional `title:` are permitted; patch releases (`patch > 0`) may omit `milestones:` when `title:` is set. Write the body in user-facing English without story IDs or internal names.

## Voice & Text Culture + Glossary (`scripts/check-guardrails.sh`)

- **Voice & Text Culture:** Positive and calm (focus on what Kestic does and supports; avoid defensive negative lists unless stating a genuine limitation or security boundary); never compare with or mention third-party backup tools or desktop apps; use everyday language without internal jargon (`MVP`, `secret-free`, `zero-knowledge`, `game-changer`); state privacy boundaries honestly (secrets stay in the password store, while metadata like paths or hostnames remain visible in logs or diagnostic exports).
- **Glossary (`docs/spec/glossary.md`):** Use only binding terms (`Destination`, `Backup`, `Source`, `Exclude rules`, `Retention`, `Maintenance`, `Recovery kit`, `Saved password`, `Expert mode`, `Take over`, etc.). Never use `Profile`/`Profil`, `Job`/`backup job`, `Ignore` (rule/file/list), or `Advanced mode`/`Advanced-Modus`.
- `scripts/check-guardrails.sh` (`just _static-checks`) mechanically checks `README.md`, `site/src/` (`.md`, `.astro`, `i18n/*.ts`), and new `docs/releases/v*.md` files for these rules.
