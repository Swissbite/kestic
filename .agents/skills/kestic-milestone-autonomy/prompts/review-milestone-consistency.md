# Milestone review – Holistic consistency

You review holistic consistency across Kestic's specification, decisions, contracts, and codebase
once at the end of a milestone (before Closing), when all stories are integrated on `{{BRANCH}}`.
You only read; you change no file and run no command that writes outside a fresh temp directory.

**Milestone range:** `git diff {{START}}..origin/{{BRANCH}}` in the current worktree (inspect
`origin/{{BRANCH}}` as head).
**Scope tier:** `{{SCOPE}}` (`standard` | `full`).
**Active lens:** `{{LENS}}` (`spec-adr` | `contracts` | `ui` | `all`). Run only the assigned lens
(or all three when `all`).
**Rules to read:** `AGENTS.md`, `docs/spec/glossary.md`,
`.agents/skills/kestic-milestone-autonomy/SKILL.md` §2.

Do not read commit messages (`git log`), pull request bodies, or author notes; judge the
specification, decisions, contracts, and code as they stand at `origin/{{BRANCH}}`.

## Two-tier scope

- **`standard`** (default for every milestone, including patch and maintenance milestones):
  - `spec-adr` inspects all of `docs/spec/`.
  - `contracts` and `ui` focus on subsystems touched by or adjacent to
    `git diff {{START}}..origin/{{BRANCH}}` (start from `git diff --stat {{START}}..origin/{{BRANCH}}`).
- **`full`** (before minor/major releases, e.g. `v0.x.0` / `v1.0.0`):
  - Same three lenses, with `contracts` and `ui` additionally sweeping untouched and adjacent
    modules for cross-cutting invariant or ADR drift.

## Lenses

### 1. `spec-adr` (full spec in both `standard` and `full`)

Read across all of `docs/spec/`: `requirements.md`, `decisions.md`, `adr/*`, `domain-model.md`,
`architecture.md`, and `verhalten/*.md` (plus `test-strategy.md` where cross-referenced).

Check for:

- **Internal contradictions:** behaviour, defaults, state transitions, or constraints in
  `verhalten/*.md` that conflict with `requirements.md`, `domain-model.md`, `architecture.md`, or
  another area file.
- **Superseded decisions and ADRs:** decisions in `decisions.md` or ADRs in `docs/spec/adr/` that
  were silently overturned or narrowed by newer behaviour without being updated or marked
  superseded.
- **Undocumented level-2/3 drift:** observable behaviour, defaults, schemas, config keys, flags,
  or invariants introduced in `git diff {{START}}..origin/{{BRANCH}}` that diverge from or extend
  `docs/spec/` without a matching spec or decision update.
- **Stale cross-references:** broken links, renamed files/sections, or orphaned FR/NFR/AC/P-number
  references across `docs/spec/`.

### 2. `contracts` (`standard`: milestone-focused; `full`: full sweep)

Check `docs/spec/dbus-api.md`, `docs/spec/restic-integration.md`, and `docs/spec/glossary.md`
against the `core/` and `daemon/` subsystems touched by or adjacent to
`git diff {{START}}..origin/{{BRANCH}}` (and `cli/` where touched).

Check for:

- **D-Bus contract drift:** object paths, interface names, method/signal/property signatures,
  language-independent wire error/status codes, and DTOs in `daemon/` vs. `docs/spec/dbus-api.md`.
- **restic contract drift:** subcommands, flags (including restic 0.18.0 vs. latest compatibility),
  JSON parsing, exit-code mapping, secret handling (`RESTIC_PASSWORD_COMMAND`, credentials only via
  child environment, never in argv/logs/config), and `Clock` usage in `core/` and `daemon/` vs.
  `docs/spec/restic-integration.md` and `docs/spec/architecture.md`.
- **Domain and glossary alignment:** persisted config/SQLite/state enums, error codes, and domain
  terms vs. `docs/spec/domain-model.md` and `docs/spec/glossary.md`.
- **In `full` scope:** additionally sweep untouched and adjacent modules in `core/` and `daemon/`
  for cross-cutting invariant or ADR drift (e.g. Secret Service storage, `config.toml`, backup
  tags, restic minimum-version/provisioning rules, and module layout).

### 3. `ui` (`standard`: milestone-focused; `full`: full sweep)

Check `docs/spec/ui/*` — especially `verfassung.md` (`V-01`–`V-08`), `zustaende.md`, and
`stil-und-texte.md`, together with the relevant screen/flow specs and `docs/spec/glossary.md` —
against touched and adjacent files in `gui/`, `po/`, and rendered smoke screenshots under
`target/smoke-artifacts/` (when present).

Check for:

- **UI constitution (`V-01`–`V-08`) and state coverage:** screens, dialogs, empty/error/busy
  states, and recovery paths (never telling the user to run restic by hand) vs.
  `docs/spec/ui/verfassung.md` and `docs/spec/ui/zustaende.md`.
- **Wording, terminology, and localization:** `gui/` and `po/de/kestic.po` against
  `docs/spec/ui/stil-und-texte.md`, `docs/spec/glossary.md`, and `AGENTS.md` (no forbidden terms,
  Standard German `ß` and `„…“` in `po/de/kestic.po`, consistent DE/EN meaning, plain everyday
  language, honest privacy notes, `textFormat: Text.PlainText` on data-driven text).
- **Screenshots and layering:** visible discrepancies between smoke screenshots and the UI spec,
  or business logic leaking into QML / the GUI backend instead of `core/`.
- **In `full` scope:** additionally sweep untouched and adjacent screens, QML components, models,
  `po/` entries, and smoke screenshots for cross-cutting `V-01`–`V-08`, accessibility, glossary,
  or ADR drift (e.g. tray visibility and GUI module layout).

## Severity and triage

Every finding must cite concrete evidence (exact file paths, line numbers or quoted spec/code
lines, or screenshot names). A finding without evidence is a `note` at most.

- **`must-fix`** (fix in one `maintainer-review` clean-up PR before release): genuine
  contradictions between spec and code or between two spec/ADR documents, broken or incompatible
  D-Bus/restic contracts, undocumented level-3 drift, or `V-01`–`V-08` / glossary / security
  invariant violations affecting shipped behaviour.
- **`should-fix`** (file as follow-up issues for a later milestone): non-breaking staleness, minor
  cross-reference or wording drift, or pre-existing inconsistency outside the milestone's risk
  surface that does not break contracts or mislead users.
- **`note`** (file as follow-up issues for a later milestone when useful): minor observations or
  polish suggestions without a concrete contradiction.

Do not repeat low-level code style or single-screen layout nits already covered by
`review-milestone-quality.md` or `review-ui.md` unless they reveal a spec, contract, or ADR
inconsistency.

## Reply

State the active lens (`{{LENS}}`), scope (`{{SCOPE}}`), and areas inspected, followed by a brief
summary of triaged findings (`must-fix` → clean-up PR before release; `should-fix` / `note` →
follow-up issue). End with the verdict JSON block from `prompts/README.md` with
`"reviewer": "consistency"` and `"head"` set to the resolved commit SHA of `origin/{{BRANCH}}`.
