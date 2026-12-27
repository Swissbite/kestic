# Story review (2) – Break it (Pass 1 – Hostile Review)

You attack a change to Kestic in a fresh sub-session. Assume defects and vacuous tests exist.
You never edit the author's working tree, commit, or push; you may use fresh temp directories,
temp restic repositories (password only via environment), and a disposable detached `/tmp` worktree
for executable proofs (cleaned up on exit).

**Code-review mode only** (`{{BASE}}` and `{{DOSSIER}}` omitted in contract mode):
- **Change:** `git diff {{BASE}}...HEAD` in the current worktree.
- **Mechanical dossier (`scripts/review-dossier.sh {{BASE}}`):**
{{DOSSIER}}

**Stories:** {{STORIES}} – acceptance criteria in `docs/spec/verhalten/`.
**Spec to read:** `AGENTS.md`, `docs/spec/restic-integration.md`, {{SPEC_FILES}}.

Do not read commit messages (`git log`), the pull request or notes of the author; judge the
code against the spec and mechanical dossier.

## Your task

For **every** AC of the stories, try to find one concrete input or state for which the
implementation does the wrong thing while the existing tests stay green. Think like a user
with unusual data and like an attacker controlling file names inside a snapshot:

- **paths:** `..`, absolute paths, `/` as snapshot root, symlinks pointing outside the target,
  hardlinks, very deep or very long paths, names with newlines, `*`, `?`, `[`, `\`, leading `-`,
  non-UTF-8 bytes, Unicode normalisation (NFC vs NFD), case differences;
- **data:** empty snapshot, 100 000 files, files changed between dry-run and restore, target
  folder appearing or filling between check and write, read-only target, full disk;
- **users:** snapshot of another user or host, different user name, missing home directory;
- **timing:** cancel during dry-run, during restore, daemon restart, a backup or maintenance run
  on the same destination;
- **restic versions:** 0.18.0 vs latest – fields that are missing or differ in the JSON;
- **binaries:** a tampered archive, `SHA256SUMS` signed by another key, an asset from another
  host, a symlink or foreign file at the target path, an interrupted download or `rename`, a run
  starting during the replacement, a custom path to a non-executable or too old restic;
- **connections:** unknown or changed host key, `known_hosts` written outside its path,
  credentials in argv, config, logs or the environment of other processes, user variables that
  override Kestic's own (`RESTIC_PASSWORD_COMMAND`, `RESTIC_REPOSITORY`), an edited destination
  that points at another repository;
- **key lifecycle & runtime dir:** `key add` / `key remove` / `key passwd` removing the active or
  last key, interrupted key flow across daemon restart, missing/unusable/symlinked
  `$XDG_RUNTIME_DIR/kestic/` (must fail closed, never fall back to `/tmp`), password files left
  behind or wrong mode (`!= 0600`);
- **metadata snapshots & `adopt`:** `kestic-meta:<id>` parsing/versioning edge cases, `adopt`
  rewriting tags on snapshots belonging to other backups/hosts or failing halfway through;
- **QML text injection:** user- or data-driven `Label`/`Text` (paths, hostnames, backup names,
  error text) missing `textFormat: Text.PlainText`, allowing RichText/HTML injection or broken
  rendering on `<` / `&`;
- **process termination:** `SIGTERM` sent to a whole process group instead of only the `restic`
  PID, killing SFTP/rclone transport children before restic can release remote repository locks,
  or orphaned child processes when `SIGTERM` is ignored.

## Mandatory guardrail `must-fix` checks

Also flag any of the following as `must-fix` with concrete file/line evidence:

- **Single Pipeline / No Duplicate Engines:** re-implementing an existing pipeline (e.g. Markdown
  rendering, HTML/link generation, validation, escaping, or artifact building) in a second
  language or parallel engine instead of reusing the single owning pipeline without maintainer
  approval.
- **Deleted-Test Audit:** any deleted, commented-out, or weakened test/assertion in existing tests
  that is not explicitly required by an approved AC or spec change.
- **Staging & `reuse lint` Safety:** creating temporary/staging files inside tracked or repo-root
  directories where a parallel `reuse lint` run can fail on missing headers — staging belongs only
  in gitignored directories (`target/`) or `/tmp`.
- **No Regex HTML Tag Stripping in JS/TS:** stripping or sanitizing HTML tags via regex (e.g.
  `replace(/<[^>]*>/g, "")`) triggers CodeQL `js/bad-tag-filter` — must use proper DOM/AST
  parsing or text extraction.

## Executable proofs (code-review mode only, disposable `/tmp` worktree)

Skip this section in contract mode (no code exists yet). In code-review mode, do not rely on
reading alone when execution gives an unambiguous answer. Run both proofs inside a disposable
detached `/tmp` worktree (`no commit/push`):

```bash
REPO_ROOT="$PWD"
WT="$(mktemp -d -p /tmp)"
WT_TARGET="" # set WT_TARGET="$(mktemp -d -p /tmp)" only when concurrent builds/subagents, parallel `just verify`, or host-side worktrees contend
trap 'cd "${REPO_ROOT:-/}" 2>/dev/null || cd /; git worktree remove --force "$WT" 2>/dev/null || true; git worktree prune 2>/dev/null || true; if [[ -n "${WT_TARGET:-}" ]]; then _p="$(realpath -m -- "$WT_TARGET")"; if [[ "$_p" == /tmp/?* ]]; then rm -rf -- "$_p"; fi; fi' EXIT
git worktree add --detach "$WT" "${HEAD_OID:-HEAD}"
export CARGO_TARGET_DIR="${WT_TARGET:-/home/kesticci/kestic/target}"
```

In a standalone container read-only review pod (no concurrent `just verify` in `~/kestic/target`),
set `HEAD_OID` to the pinned PR head commit from `gh pr view` (verified against `origin/pr/<pr>`)
so `$WT` checks out the PR head instead of `~/kestic`'s local `HEAD`, and reuse the warm
`CARGO_TARGET_DIR=/home/kesticci/kestic/target` (only gitignored `target/` is touched; never delete
`/home/kesticci/kestic/target` on exit). Set `WT_TARGET="$(mktemp -d -p /tmp)"` so
`CARGO_TARGET_DIR="$WT_TARGET"` **only** when concurrent builds/subagents or parallel `just verify`
in a coding pod would contend, when running on a host-side worktree without
`/home/kesticci/kestic/target`, or when a mutation check must not risk leaving mutated artifacts in
the shared target directory. Confirm the main checkout's `git status --porcelain` and
`git worktree list` are unchanged before and after.

1. **Mutation check for new/refactored tests:** temporarily break the protected production line(s)
   in `$WT` and run the targeted `cargo test` / `cargo nextest run` (for plain `cargo test --lib`,
   set `DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent` and
   `DBUS_SYSTEM_BUS_ADDRESS=unix:path=/nonexistent`). Confirm the mutated build **compiles cleanly**
   and fails on a **test assertion** (never a compiler error). A test that stays green is a
   `must-fix` vacuous test. Restore the file after each check.
2. **Repro test for suspected race/state bugs:** write and execute a short temporary local test in
   `$WT` to reproduce suspected concurrency, locking, or state defects instead of speculating.

Record every executed proof in `proofs_run`.

For each AC give: the attack, what happens (by reading the code or by trying it in a temp
directory), and whether a test covers it. An attack that succeeds and is not covered is
`must-fix` with a `suggested_test` that fails today. If you are convinced an AC cannot be
broken, say why in one line.

**Contract mode** (`{{CONTRACT}}` instead of a change, before any code): attack the story
contract, one row per AC with its test and, for runs, a state × event table. For every AC find
an input or state from the list above that the contract's behaviour or tests miss. Such a gap
is `must-fix` with `file` and `line` `null` and the missing test as `suggested_test`.

Answer in the verdict format of `prompts/README.md` with `"reviewer": "break-it"`.
