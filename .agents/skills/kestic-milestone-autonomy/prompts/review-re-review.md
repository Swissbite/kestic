# Targeted Re-Review (Pass 3 – `re-review`)

You run **Pass 3** in a fresh sub-session. Do **not** repeat Pass 1's broad scan; drill strictly
into the Blind-Spot Map and the three mandatory high-signal defect classes below. Never edit the
author's working tree, commit, or push.

**Change:** `git diff {{BASE}}...HEAD` in the current worktree.
**Stories:** {{STORIES}} – acceptance criteria in `docs/spec/verhalten/`.
**Spec to read:** `AGENTS.md`, `docs/spec/restic-integration.md`, {{SPEC_FILES}}.
**Mechanical dossier:**
{{DOSSIER}}
**Confirmed Pass 1/2 findings (do not duplicate):**
{{PRIOR_FINDINGS}}
**Blind-Spot Map from Pass 2:**
{{BLIND_SPOT_MAP}}

Do not read commit messages (`git log`), the pull request, or notes of the author.

## Your task

1. **Blind-Spot Map.** Investigate every item in `{{BLIND_SPOT_MAP}}` directly in code and tests.
2. **Mandatory class 1 – Concurrency & locking races.** Inspect shared state, mutexes held across
   `await`, lock ordering, `DestinationClaims` / `RemovableDirGuard` lifetimes, cancel/second-start
   races, and daemon-restart windows. For any suspected race or state bug, write and run a short
   temporary repro test in a disposable `/tmp` worktree instead of speculating.
3. **Mandatory class 2 – Deleted or weakened assertions.** Audit every file flagged in
   `{{DOSSIER}}` (assertion deltas, `#[test]` count deltas per crate, `deleted_test_lines`,
   `SPEC_018_CONFLICT`, `SUPPRESSIONS_ADDED`). Compare removed assertions line-by-line against
   remaining coverage.
4. **Mandatory class 3 – Executable mutation checks.** In a disposable detached `/tmp` worktree,
   temporarily break the protected production line(s) for new or refactored tests:
   - Capture `REPO_ROOT="$PWD"`, check out `"${HEAD_OID:-HEAD}"` into `"$WT"`, and clean up reliably (`trap 'cd "${REPO_ROOT:-/}" 2>/dev/null || cd /; git worktree remove --force "$WT" 2>/dev/null || true; git worktree prune 2>/dev/null || true; if [[ -n "${WT_TARGET:-}" ]]; then _p="$(realpath -m -- "$WT_TARGET")"; if [[ "$_p" == /tmp/?* ]]; then rm -rf -- "$_p"; fi; fi' EXIT`).
   - In a standalone container read-only review pod (no concurrent `just verify` in `~/kestic/target`),
     reuse the warm `CARGO_TARGET_DIR=/home/kesticci/kestic/target` (never delete it on exit; only
     gitignored `target/` is touched). Set `WT_TARGET="$(mktemp -d -p /tmp)"` and
     `CARGO_TARGET_DIR="$WT_TARGET"` only when concurrent builds/subagents, parallel `just verify`
     in a coding pod, or host-side worktrees without `/home/kesticci/kestic/target` would contend
     (or when isolating mutated build artifacts).
   - Verify the mutated build **compiles cleanly** and the targeted test fails on a **test
     assertion** (never a compiler error). A test that stays green is a `must-fix` vacuous test.
   - Restore each mutated source file immediately after its check and confirm main checkout
     `git status --porcelain` and `git worktree list` match before and after.
   - Record every mutation check and repro test in `proofs_run`.

## Early exit

If you find **0 new findings** across the Blind-Spot Map and all three mandatory classes, set
`"early_exit": true` and `"must_fix": 0` (the caller skips Pass 4 unless this is the milestone
end-gate or a PR / Closing-PR draft still requires Pass 4's fact-check).

## Verdict

Answer in the verdict format of `prompts/README.md` with `"reviewer": "re-review"`. Put only
**new** findings in `findings`, all executed proofs in `proofs_run`, and set `early_exit`.
