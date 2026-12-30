# Milestone lifecycle: setup, sync, reports and Definition of Done

Companion to [SKILL.md](SKILL.md). Load when setting up a milestone, syncing `main` → `next-release`, running a halt or closing issue, or checking the milestone Definition of Done.

## 1. Milestone setup, issues and branches

- **GitHub milestone:** Thematic title (e.g. `Snapshots & UX polish`, no `M<n>` or version prefix) with one issue per story, plus a mandatory **Milestone review** issue (runs before Closing, blocked by all story issues and blocking Closing), a **Closing** issue, and an optional **Halt** issue when write-path stories are present. Issues are in English.
- **Spec link, never a copy:** Each story issue links the relevant behaviour and acceptance criteria in `docs/spec/verhalten/` as a checklist; `docs/spec/` remains the single source of truth.
- **Order and parallelism:** Issue number sets default priority; dependencies are GitHub «blocked by» links. Multiple agent pods may work in parallel on independent lanes/issues (see [SKILL.md](SKILL.md) §4). The watcher (`.devcontainer/kestic-agent-watch.sh`) starts the lowest-numbered open issue with no open blocker and no `needs-maintainer` label on its lane.
- **Maintainer-reviewed stories:** Risky write-path stories (writing/overwriting user data, trust/credentials, restic binaries, repository keys or destructive snapshot changes) are identified at kickoff and tagged with the label `maintainer-review` (plus the milestone review's clean-up PR).
- **Integration branch** `next-release` (neutral, no version number), created from `main`; never rebased or force-pushed. `main` keeps hard branch protection (PR, `verify`, no direct push by the agent's App).
- **Story branch** `agent/issue-<issue>` from current `origin/next-release`; one PR into `next-release` titled like the issue. Milestone issues without code need no branch, no `just verify` and no PR.
- **Never** merge or push into `main`; never touch real repositories or user data.

## 2. Sync `main` → `next-release`

Renovate and other sessions work on `main`; their changes reach `next-release` only through a sync created outside the agent container (the agent's token cannot push workflow changes):

- Fast-forward while `next-release` has no commits of its own; afterwards a merge commit on branch `leitstand/next-release-sync-<yyyymmdd>`, never a rebase or force-push.
- Bundle syncs: after weekly Renovate merges, whenever a story needs a change from `main`, and before closing.
- An agent needing a change from `main` says so on its issue with `needs-maintainer`.

## 3. Records and reports to the maintainer

The milestone, its issues (state, labels, comments) and the pull requests are the record. Dates are absolute; never put secrets or real user paths into issues, comments or pull requests.

| Moment | How |
| --- | --- |
| **Kickoff** | The maintainer approves the issues, `SKILL.md` / `prompts/` and spec changes, creates `next-release` from `main`, marks write-path stories with `maintainer-review`, and removes `needs-maintainer` from the opening stories. |
| **Questions** | Story issues labelled `needs-maintainer`. |
| **Halt** | Issue «Halt …» runs before the first write-path story: auditor report (`prompts/auditor.md`), level-2 list and write-path design posted as comments, then `needs-maintainer`. The first write-path story starts labelled `needs-maintainer`; approval removes that label and closes the halt issue (meanwhile other independent stories continue). |
| **Milestone review** | Mandatory before Closing once all story issues are integrated on `next-release`: always run `scripts/review-dossier.sh origin/main..origin/next-release` (and `<start>..origin/next-release`) followed by the **full 2-cycle 4-stage pipeline** (`prompts/README.md`: Pass 1 Hostile Review with `prompts/review-milestone-consistency.md` as 4 parallel read-only lenses `spec-adr`, `contracts`, `ui`, `truth` — `standard` on every milestone, `full` before minor/major releases — plus `prompts/review-milestone-quality.md`, `review-correctness-spec.md`, `review-break-it.md`, and `prompts/review-ui.md`; Pass 2 Challenger 1 + Blind-Spot Map; Pass 3 Targeted Re-Review with executable proofs in a disposable `/tmp` worktree; Pass 4 Challenger 2 + Closing-PR draft fact-check on `origin/main..origin/next-release`). Triage findings: bundle `must-fix` items into one `maintainer-review` clean-up PR before release (keeping Closing blocked until merged), and log `should-fix` / `note` items as follow-up issues for a later milestone. Refreshing `.agents/skills/` and `prompts/` from milestone learnings runs *after* milestone-review clean-ups are merged (never before clean-ups land). |
| **Closing** | Issue «Closing …»: complete Maintainer Acceptance Checklist (below) and open `- [ ]` manual acceptance test cards in the Closing issue (per `docs/spec/test-strategy.md` §Manual Acceptance, checked off only by the maintainer) and closing PR `gh pr create --base main --head next-release` linking the Closing issue, with auditor report, write-path diff for line-by-line review, level-2 and level-3 log, test deltas, and release highlights (`docs/releases/<tag>.md`), then `needs-maintainer`. The maintainer merges it as a merge commit. |

### Closing Issue Acceptance Checklist (before every PR into `main`)

Before opening or handing off any Closing Draft PR to `main`, the milestone's Closing issue holds this complete, concrete checklist as the shared dialogue and sign-off basis (split across the issue body and first comment if it approaches `LEITSTAND_THREAD`'s per-item truncation limit; agents tick only `[x]` items they prepared, never maintainer items):

1. **Prepared by agents (`[x]`):** release notes (`docs/releases/<tag>.md`), `README.md`, `site/` release entries, EN/DE handbook alignment PRs, milestone review & clean-up PR, and the link to the Draft Closing PR (`next-release` → `main`).
2. **Public copy & release highlights (`[ ]`):** direct links to `docs/releases/<tag>.md`, the compact closing-docs PR diff, and any story handbook diffs to review wording, tone, and scope accuracy.
3. **User-visible UI & German copy (`[ ]`):** concise bullet per user-visible change plus a direct pointer to `po/de/kestic.po` in the Closing PR diff.
4. **Protected paths (`[ ]`):** direct links to every PR or commit touching `docs/spec/`, `AGENTS.md`, `.agents/`, `.github/`, or build/packaging files.
5. **Manual acceptance test cards (`[ ]`):** open 5-part test cards per `docs/spec/test-strategy.md` §Manual Acceptance (checked off only by the maintainer; never ticked by agents).
6. **Follow-ups, CI, merge & release (`[ ]`):** non-blocking follow-up issues and open product questions, green CI on the Draft Closing PR, Ready-for-review + merge commit into `main`, close the Closing issue, and tag `<tag>` to run the release workflow (`Cargo.toml` stays `0.0.0`).

## 4. Definition of Done of a milestone

- All stories done: non-manual ACs green as automated tests in `just verify`; manual ACs tracked as open `- [ ]` test cards in the Closing issue (per `docs/spec/test-strategy.md` §Manual Acceptance), checked off only by the maintainer and linked in the Closing PR.
- Exit criteria of the milestone met (`docs/spec/verhalten/`).
- Milestone review (mandatory before Closing): `scripts/review-dossier.sh origin/main..origin/next-release` plus the full 2-cycle 4-stage pipeline (`prompts/README.md`: Pass 1 with `prompts/review-milestone-consistency.md` as 4 parallel read-only lenses `spec-adr`, `contracts`, `ui`, `truth` — `standard` on every milestone, `full` before minor/major releases — `prompts/review-milestone-quality.md`, story review prompts, and `prompts/review-ui.md` over all smoke screenshots; Pass 2 Challenger 1 + Blind-Spot Map; Pass 3 Targeted Re-Review with disposable `/tmp` worktree proofs; Pass 4 Challenger 2 + Closing-PR draft fact-check on `origin/main..origin/next-release`); `must-fix` findings fixed in one `maintainer-review` clean-up PR and `should-fix` / `note` items logged as follow-up issues; skills/prompts refresh runs *after* milestone-review clean-ups are merged.
- English `README.md` updated to match the milestone (`AGENTS.md` step 7).
- Release highlights added at `docs/releases/<tag>.md` following `docs/releases/README.md` (`AGENTS.md` step 7; never bump versions in `Cargo.toml` — versions come from Git tags).
- Handbook `site/src/content/docs/` (both English and German under `site/src/content/docs/de/`; never edit `de-ch` manually) aligned with all milestone features, error codes, and UI workflows (`just site-offline` green, including `assertNoBrokenEmphasis` and `core/tests/it/deb_packaging/docs_html.rs`).
- Showcase site `site/`: «Everyday backups» and «Status» sections updated (glossary terms), smoke screenshots in `site/src/screenshots.ts` (and `packaging/screenshots.tsv` when AppStream captures change); `just site` (with real smoke artifacts, without `KESTIC_SCREENSHOTS_ALLOW_MISSING`) and `just site-offline` green.
- Closing PR `next-release` → `main` reviewed and merged by the maintainer.
