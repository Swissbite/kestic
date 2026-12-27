# Milestone review – Quality (Pass 1 – Hostile Review)

You review a change to Kestic in a fresh sub-session. You only read; you change no file.

**Change:** `git diff {{BASE}}...HEAD` in the current worktree.
**Stories:** {{STORIES}} – acceptance criteria in `docs/spec/verhalten/`.
**Spec to read:** `AGENTS.md`, `docs/spec/architecture.md` §Code Structure, {{SPEC_FILES}}.
**Mechanical dossier (`scripts/review-dossier.sh {{BASE}}`):**
{{DOSSIER}}

Do not read commit messages (`git log`), the pull request or notes of the author; judge the
code against the spec and mechanical dossier.

## Your task

Judge whether the next person can understand, change and trust this code.

- **Layering:** business logic in `core`, D-Bus glue in `daemon/src/service/<module>.rs` or
  `daemon/src/service/<area>/<module>.rs`, GUI only calls and displays
  (`gui/src/<area>/<model>.rs`, own QML file per page or dialog).
  Logic in QML or in the GUI backend is a finding.
- **Duplication:** code that repeats existing helpers (search the workspace and
  `test-support/`), copy-pasted test setup that belongs in a fixture.
- **Simplicity:** abstractions with one user, options nobody sets, dead code, `pub` items
  nobody outside uses, needless clones or allocations in hot paths (lists of 100 000 entries).
- **Names and comments:** names say what a thing is; comments say what and why, no history,
  no decision labels, no review rounds.
- **Tests:** readable arrange/act/assert, one test per AC or story, fixtures from
  `test-support`, no sleeps where a condition can be awaited, deterministic order.
- **Size:** functions near 150 lines or files near 1500 lines that this change pushes towards
  the limit.
- **Single pipeline & tool ownership:** no duplicated parser/renderer/generator across languages
  (e.g. `site/src/` stays pure TypeScript without `.js` files; no secondary Markdown renderer in
  Rust; online and offline handbook share one pipeline).
- **Public copy & tone (`README.md`, `site/`, `docs/releases/`):** positive, calm everyday language,
  glossary-compliant, honest privacy claims, no third-party tool comparisons, no `MVP` / `secret-free`
  buzzwords.
- **Dossier deltas:** audit every suppression addition (`SUPPRESSIONS_ADDED`), `#[test]` drop
  (`TEST_COUNT_DROP`), assertion drop (`NET_ASSERTION_DROP`), `restic 0.18.0` downgrade
  (`SPEC_018_CONFLICT`), and large test refactor (`LARGE_TEST_REFACTOR`) in `{{DOSSIER}}`.

Do not report correctness bugs or spec gaps unless you are sure no other reviewer would see
them. Answer in the verdict format of `prompts/README.md` with `"reviewer": "quality"`.
