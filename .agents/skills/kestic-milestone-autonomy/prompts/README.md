# Review and audit prompts

Used by `kestic-milestone-autonomy` and `leitstand` (story reviews, high-risk reviews, milestone
review, auditor). Do not edit them during a milestone; changes are level 3.

| Prompt | When |
| --- | --- |
| `review-correctness-spec.md` | Pass 1 – Hostile Review (correctness, spec, rules, dossier audit) on every story PR |
| `review-break-it.md` | Pass 1 – Hostile Review (adversarial break-it + executable proofs in disposable `/tmp` worktree); in contract mode before the code of a `maintainer-review` story |
| `review-challenger.md` | Pass 2 (`challenger-1` + Blind-Spot Map) on every story PR; Pass 4 (`challenger-2` + PR-text fact-check) on high-risk PRs and milestone end-gate |
| `review-re-review.md` | Pass 3 – Targeted Re-Review (Blind-Spot Map + concurrency/locking races, deleted assertions, mutation checks) on high-risk PRs and milestone end-gate |
| `review-ui.md` | every story PR that changes what a screen shows; once over all smoke screenshots in the milestone review |
| `review-copy-tone.md` | every story PR touching `po/`, `site/`, `README.md`, `docs/releases/`, or visible UI strings (for small UI fixes, may be combined with `review-ui.md` in one pass) |
| `review-milestone-quality.md` | once, over the whole milestone diff (with mechanical dossier) |
| `review-milestone-consistency.md` | once at milestone end before closing — `standard` on every milestone, `full` before minor/major releases; run as 4 parallel read-only lenses (`spec-adr`, `contracts`, `ui`, `truth`) with mechanical dossier |
| `auditor.md` | at the halt and at the closing (uses mechanical dossier as ground truth) |

## Mechanical dossier pre-step

Before launching **Pass 1** of any review, generate the factual dossier:

```bash
scripts/review-dossier.sh {{BASE}}
```

Pass its full output as `{{DOSSIER}}`. Never ask an LLM to guess assertion deltas, new
suppressions, `#[test]` deltas, `deleted_test_lines`, or `restic 0.18.0` downgrades from memory.

In a read-only review pod whose checkout may remain on an older branch, resolve
`scripts/review-dossier.sh` and `.agents/skills/kestic-milestone-autonomy/prompts/*.md` from
`origin/{{BASE}}` without mutating the main checkout (fetch
`+refs/heads/{{BASE}}:refs/remotes/origin/{{BASE}}`, pin `BASE_OID`, extract
`scripts/review-dossier.sh` from `origin/{{BASE}}` (via `$BASE_OID`) to a `/tmp` temp file
cleaned up in `trap` after verifying it is non-empty, and run it with `--repo "$WT"` against
`"$BASE_OID...$HEAD_OID"`; read prompts via
`git show "$BASE_OID:.agents/skills/kestic-milestone-autonomy/prompts/<file>.md"`). If
required tooling is missing on `origin/{{BASE}}`, fail closed and report it rather than falling
back to the PR head or a stale local checkout.

## Event-driven 4-stage pipeline (single model family)

Each pass runs in a **fresh sub-session** (subagent / workflow task, never `/schedule` polling) so
later passes cannot inherit confirmation bias from earlier passes. Strict role separation, the
mechanical dossier, and executable proofs replace requiring a second model family.

1. **Pass 1 – Hostile Review** (fresh sub-session, **no PR text / commit messages**):
   runs `review-correctness-spec.md` and `review-break-it.md` (plus `review-ui.md` /
   `review-copy-tone.md` when applicable) from `{{DOSSIER}}`, the issue goal, spec files, and pure
   `git diff {{BASE}}...HEAD`, assuming bugs and gaps exist.
2. **Pass 2 – Challenger 1 + Blind-Spot Map** (`review-challenger.md` with `{{PASS}}` = `2`, fresh
   sub-session): verifies each Pass 1 finding against the repository, drops false positives with
   concrete disproof evidence, and emits an explicit **Blind-Spot Map** of un- or under-inspected
   areas.
3. **Pass 3 – Targeted Re-Review** (`review-re-review.md`, fresh sub-session): does **not** repeat
   Pass 1; drills into `{{BLIND_SPOT_MAP}}` plus 3 mandatory classes (concurrency/locking races,
   deleted/weakened assertions, and executable mutation checks of new/refactored tests in a
   disposable `/tmp` worktree). **Early exit:** stops after Pass 3 if 0 new findings (except at the
   milestone end-gate or when a PR / Closing-PR draft still requires Pass 4's fact-check).
4. **Pass 4 – Challenger 2 + PR-Text Fact-Check** (`review-challenger.md` with `{{PASS}}` = `4`,
   fresh sub-session): verifies new findings from Pass 3 **and** checks `{{PR_DRAFT}}` sentence by
   sentence against `{{DOSSIER}}` and hard repository facts (counts, percentages, `"0 ..."` claims).

### Risk-tiered cadence

- **Normal stories (coding pod):** mechanical dossier + 1 cycle (Pass 1 → Pass 2) + mandatory
  mutation check on new/refactored tests in a disposable `/tmp` worktree.
- **High-risk stories (`maintainer-review` touching production write/locking/security code,
  complex C++ smoke / test-framework refactors such as new Tab/layout/harness logic, `> 500`
  deleted test lines or cumulative milestone deltas with `> 500` deleted test lines, or dossier
  flags `NET_ASSERTION_DROP`, `TEST_COUNT_DROP`, `SPEC_018_CONFLICT`, `SUPPRESSIONS_ADDED`):**
  full 2 cycles (Pass 1 → Pass 2 → Pass 3 → Pass 4) + executable mutation/repro proofs + PR-text
  fact-check.
- **Post-`CHANGES REQUIRED` verification (after a prior 4-stage review):** on a new commit
  addressing `must-fix` findings, re-run `scripts/review-dossier.sh` on both
  `origin/{{BASE}}...<new-head>` and `<old-head>..<new-head>`. Fall back to full 4-stage review on
  non-fast-forward/force-push, unrelated files (excluding merge commits from `origin/{{BASE}}`),
  or new dossier flags (and run `review-ui.md` / `review-copy-tone.md` if screens or copy changed).
  Otherwise Leitstand allows up to **3 automatic targeted fix-and-verify rounds** (1 targeted
  verification cycle per fix commit instead of repeating all 4 full passes on unchanged code):
  - Pass 1: targeted diff/fix check + executable proofs on the fixed items (blind to PR text and
    commit messages);
  - Pass 2: Challenger + PR-text fact-check (invoke `review-challenger.md` with `{{PASS}}` = `4`
    passing the Pass 1 targeted-diff findings as `{{PRIOR_FINDINGS}}`, since Pass 2 mode excludes
    `{{PR_DRAFT}}`).
  Stop early, add `needs-maintainer` with a summary comment, and escalate to the human maintainer
  if (a) the same `must-fix` persists unresolved across two consecutive rounds (non-convergence),
  or (b) any `must-fix` remains after the 3rd automatic round (hard cap; reset only by explicit
  maintainer direction). Invalidate any in-flight review verdict if a new head commit arrives
  mid-review.
- **Milestone end-gate (`Milestone review`, before Closing Draft PR to `main`):** always full 2
  cycles (Pass 1 → Pass 2 → Pass 3 → Pass 4) over `origin/main..origin/next-release` (and
  `{{START}}..origin/{{BRANCH}}`), including Closing-PR draft fact-check.

Executable proofs in a standalone container read-only review pod (no concurrent `just verify` in
`~/kestic/target`) reuse the warm `CARGO_TARGET_DIR=/home/kesticci/kestic/target` (never deleted on
exit). Allocate a separate disposable `$WT_TARGET` under `/tmp` only when concurrent
builds/subagents, parallel `just verify` in a coding pod, mutation checks that risk leaving dirty
artifacts, or host-side isolated review worktrees without `/home/kesticci/kestic/target` would
contend.

## Placeholders

Fill in only the placeholders required by the prompt:

- `{{BASE}}`, `{{STORIES}}`, `{{SPEC_FILES}}`, `{{DOSSIER}}` — story and quality reviews.
- `{{SCREENSHOTS}}` — PNG paths for `review-ui.md`.
- `{{CONTRACT}}` — story contract text for `review-break-it.md` in contract mode (no `{{BASE}}`,
  answers with `"head": null`).
- `{{PASS}}` (`2` | `4`), `{{STORIES}}`, `{{SPEC_FILES}}`, `{{PRIOR_FINDINGS}}`, `{{PR_DRAFT}}`
  (Pass 4 only) — `review-challenger.md`.
- `{{BLIND_SPOT_MAP}}`, `{{PRIOR_FINDINGS}}` — `review-re-review.md`.
- `{{MILESTONE}}`, `{{BRANCH}}`, `{{START}}`, `{{GH_MILESTONE}}` — `auditor.md`.
- `{{START}}`, `{{BRANCH}}`, `{{SCOPE}}` (`standard` | `full`), `{{LENS}}` (`spec-adr` |
  `contracts` | `ui` | `truth` | `all`), `{{DOSSIER}}` — `review-milestone-consistency.md`.

Never pass pull request bodies, commit messages, or author summaries to Pass 1, Pass 2, or Pass 3.
Only Pass 4 receives `{{PR_DRAFT}}` for sentence-by-sentence fact-checking.

## Verdict format

The reply ends with exactly one fenced JSON block (`|` separates alternatives; `ac` and `line`
may be `null`):

```json
{
  "reviewer": "correctness-spec | break-it | ui | copy-tone | quality | consistency | challenger-1 | re-review | challenger-2",
  "head": "<head commit>",
  "findings": [
    {
      "severity": "must-fix | should-fix | note",
      "file": "core/src/restore.rs",
      "line": 42,
      "ac": "AC-M4-05-6",
      "claim": "one sentence: what is wrong",
      "evidence": "quoted code, a command and its output, or the spec line",
      "suggested_test": "a test that fails today, or null"
    }
  ],
  "dropped_findings": [],
  "blind_spots": [],
  "proofs_run": [],
  "pr_fact_check": [],
  "early_exit": false,
  "must_fix": 0
}
```

Optional stage-specific arrays default to `[]` (and `early_exit` defaults to `false`) when not
applicable:
- `proofs_run`: executable mutation checks and repro tests run in a disposable `/tmp` worktree
  (target, mutation/repro, compile result, assertion outcome).
- `dropped_findings`: Pass 2 / Pass 4 findings rejected with concrete disproof evidence.
- `blind_spots`: Pass 2 Blind-Spot Map entries handed to Pass 3.
- `pr_fact_check`: Pass 4 sentence-by-sentence checks of `{{PR_DRAFT}}` against hard facts.
- `early_exit`: set `true` by Pass 3 when it finds 0 new findings and Pass 4 is not required.

`must-fix`: a bug, an AC or rule violation, a security or data-loss risk, a test that would pass
with the feature removed, or a false factual claim in `{{PR_DRAFT}}`. `should-fix`: clear, low-risk
improvement. `note`: everything else. A finding without evidence is a `note` at most.
