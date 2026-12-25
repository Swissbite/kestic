# Milestone review – Holistic consistency

You review holistic consistency across Kestic's specification, decisions, contracts, and codebase
once at the end of a milestone (before Closing), when all stories are integrated on `{{BRANCH}}`.
You only read; you change no file and run no command that writes outside a fresh temp directory.

**Milestone range:** `git diff {{START}}..origin/{{BRANCH}}` in the current worktree (inspect
`origin/{{BRANCH}}` as head).
**Scope tier:** `{{SCOPE}}` (`standard` | `full`).
**Active lens:** `{{LENS}}` (`spec-adr` | `contracts` | `ui` | `truth` | `all`). Run only the assigned lens
(or all four when `all`).
**Rules to read:** `AGENTS.md`, `docs/spec/glossary.md`,
`.agents/skills/kestic-milestone-autonomy/SKILL.md` §2.

Before reading repository files, check that `git rev-parse HEAD` matches
`git rev-parse origin/{{BRANCH}}` (the caller should run the reviewer in a worktree checked out at
`origin/{{BRANCH}}`). If `HEAD` differs (for example when invoked from a checkout kept on `main`),
read repository files via `git show origin/{{BRANCH}}:<path>` instead of the working tree — never
mix `git diff {{START}}..origin/{{BRANCH}}` with working-tree files from another ref.

Do not read commit messages (`git log`), pull request bodies, or author notes; judge the
specification, decisions, contracts, and code as they stand at `origin/{{BRANCH}}`.

## Two-tier scope

- **`standard`** (default for every milestone, including patch and maintenance milestones):
  - `spec-adr` inspects all of `docs/spec/`.
  - `contracts`, `ui`, and `truth` focus on subsystems touched by or adjacent to
    `git diff {{START}}..origin/{{BRANCH}}` (start from `git diff --stat {{START}}..origin/{{BRANCH}}`).
- **`full`** (before minor/major releases, e.g. `v0.x.0` / `v1.0.0`):
  - Same four lenses, with `contracts`, `ui`, and `truth` additionally sweeping untouched and
    adjacent modules for cross-cutting invariant or ADR drift.

## Lenses

### 1. `spec-adr` (full spec in both `standard` and `full`)

Read across all of `docs/spec/`: `requirements.md`, `decisions.md`, `adr/*`, `domain-model.md`,
`architecture.md`, `verhalten/*.md`, `manual-acceptance.md`, `milestones/*.md`, and
cross-referenced sections of `test-strategy.md`, `dbus-api.md`, `restic-integration.md`,
`glossary.md`, and `ui/*`.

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
against the `core/`, `daemon/`, and `i18n/` (`i18n/src/codes.rs`) subsystems touched by or
adjacent to `git diff {{START}}..origin/{{BRANCH}}`.

Check for:

- **D-Bus contract drift:** object paths, interface names, method/signal/property signatures,
  language-independent wire error/status codes (`i18n/src/codes.rs`), and DTOs in `daemon/` vs.
  `docs/spec/dbus-api.md`.
- **restic contract drift:** subcommands, flags (including restic 0.18.0 vs. latest compatibility),
  JSON parsing, exit-code mapping, secret handling (`RESTIC_PASSWORD_COMMAND`, credentials only via
  child environment, never in argv/logs/config), and `Clock` usage in `core/` and `daemon/` vs.
  `docs/spec/restic-integration.md` and `docs/spec/architecture.md`.
- **Domain and glossary alignment:** persisted config/SQLite/state enums, error codes, and domain
  terms vs. `docs/spec/domain-model.md` and `docs/spec/glossary.md`.
- **In `full` scope:** additionally sweep untouched and adjacent modules in `core/`, `daemon/`,
  and `i18n/` for cross-cutting invariant or ADR drift (e.g. Secret Service storage, `config.toml`,
  backup tags, restic minimum-version/provisioning rules, and module layout).

### 3. `ui` (`standard`: milestone-focused; `full`: full sweep)

Check `docs/spec/ui/*` — especially `verfassung.md` (`V-01`–`V-08`), `zustaende.md`, and
`stil-und-texte.md`, together with the relevant screen/flow specs and `docs/spec/glossary.md` —
against touched and adjacent files in `gui/`, `i18n/` (`i18n/src/messages.rs`), `po/`, and
rendered smoke screenshots under `target/smoke-artifacts/`.

Check for:

- **UI constitution (`V-01`–`V-08`) and state coverage:** screens, dialogs, empty/error/busy
  states, and recovery paths (never telling the user to run restic by hand) vs.
  `docs/spec/ui/verfassung.md` and `docs/spec/ui/zustaende.md`.
- **Wording, terminology, and localization:** `gui/`, `i18n/src/messages.rs`, and
  `po/de/kestic.po` against `docs/spec/ui/stil-und-texte.md`, `docs/spec/glossary.md`, and
  `AGENTS.md` (no forbidden terms, Standard German `ß` and `„…“` in `po/de/kestic.po`, consistent
  DE/EN meaning, plain everyday language, honest privacy notes, `textFormat: Text.PlainText` on
  data-driven text).
- **Screenshots and layering:** verify that `target/smoke-artifacts/` exists and was generated
  from `origin/{{BRANCH}}` before citing it; if screenshots are absent or stale, do not inspect
  stale PNGs silently — note in the reply that screenshot verification was skipped or requires
  fresh artifacts. Check visible discrepancies against the UI spec and ensure business logic does
  not leak into QML or the GUI backend instead of `core/`.
- **In `full` scope:** additionally sweep untouched and adjacent screens, QML components, models,
  `i18n/` / `po/` entries, and fresh smoke screenshots for cross-cutting `V-01`–`V-08`,
  accessibility, glossary, or ADR drift (e.g. tray visibility and GUI module layout).

### 4. `truth` (`standard`: milestone-focused; `full`: full sweep)

Check cross-feature runtime truth across `core/`, `daemon/`, `gui/`, and `.agents/skills/` against
the subsystems touched by or adjacent to `git diff {{START}}..origin/{{BRANCH}}`.

Check for:

- **Cross-feature interactions & shared state:** overlapping operations (backup, restore, mount,
  maintenance, adopt, foreign cleanup, key flows, removable probe/eject) respect
  `DestinationClaims` exclusivity, lock ordering (`DaemonCore` mutex vs. I/O), and RAII guard
  lifetimes (`RemovableDirGuard` dropped strictly before releasing claims; never opened on
  claimless read-only previews/queries).
- **Runtime truth vs. docs, skills, and UI:** persisted config/SQLite/D-Bus states, tray and
  notification triggers, and error recovery paths reflect actual runtime behaviour (no stale or
  optimistic state claims, no phantom capabilities, and `.agents/skills/` references match actual
  module paths and invariants).
- **End-to-end invariant propagation:** fixes or new invariants introduced in one feature area
  (e.g. `restic` exit codes, `Clock` usage, `textFormat: Text.PlainText`, secret handling) are
  consistently enforced across all sibling call sites and feature areas.

### 4. Cross-feature truth & end-to-end invariants (applied across all lenses)

Each lens (`spec-adr`, `contracts`, `ui`) also checks cross-feature truth within its surface:

- **End-to-end claim vs. reality:** when a feature or doc (`docs/spec/`, `site/src/content/docs/`,
  UI copy, or error guidance) promises an invariant or recovery path across multiple subsystems
  (e.g. `core` ↔ `daemon` ↔ `gui`, removable-drive probing/claims/guards, key/recovery flows, or
  offline/sleep/pause interactions), verify that every participating layer actually enforces it
  and no intermediate caller bypasses, drops, or contradicts the invariant.
- **Cross-feature interactions:** check that new or modified behaviour in one area does not silently
  break assumptions in another (e.g. claim/lock ordering, `Clock` vs. wall-clock assumptions,
  `OnConnect` / queue / maintenance interactions, or shared state DTOs).
- **Test truth:** verify that automated tests cited for cross-feature behaviour assert the real
  production path rather than tautological mocks or loosened conditions.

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
