#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Tests the per-language PR path gating of CodeQL (codeql-scope.sh) against
# example file lists, git diffs, and fail-closed defaults. Part of `just _static-checks`.
set -euo pipefail
unset BASE_REF

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=codeql-scope.sh
source "$here/codeql-scope.sh"

failures=0
check() {
    local expected="$1" actual="$2" what="$3"
    if [ "$expected" != "$actual" ]; then
        echo "FAIL: $what: expected '$expected', got '$actual'" >&2
        failures=$((failures + 1))
    fi
}

# Format expected outputs: `check_outputs <actions> <c-cpp> <js-ts> <rust> <event> <files> <what>`
check_outputs() {
    local exp_actions="$1" exp_ccpp="$2" exp_js="$3" exp_rust="$4"
    local event="$5" files="$6" what="$7"
    local expected actual
    expected="$(printf 'actions=%s\nc-cpp=%s\njavascript-typescript=%s\nrust=%s' \
        "$exp_actions" "$exp_ccpp" "$exp_js" "$exp_rust")"
    actual="$(codeql_scope "$event" <<< "$files")"
    check "$expected" "$actual" "$what"
}

# 1. Pure docs / skills / po/ PR skips all 4 CodeQL language jobs.
docs_only=(
    "README.md"
    "docs/spec/verhalten/index.md"
    ".agents/skills/kestic-milestone-autonomy/SKILL.md"
    "po/de/kestic.po"
    "docs/releases/v0.9.0.md
po/de/kestic.po
.devcontainer/README.md"
)
for files in "${docs_only[@]}"; do
    check_outputs false false false false pull_request "$files" \
        "docs/skills/po PR skips all 4 languages (${files//$'\n'/, })"
done

# 2. site/-only or workflow-only PR skips rust and c-cpp.
check_outputs false false true false pull_request "site/src/pages/index.astro" \
    "site/-only PR enables only javascript-typescript"
check_outputs false false true false pull_request "site/package.json
README.md" \
    "site/ + docs PR enables only javascript-typescript"
check_outputs true false false false pull_request ".github/workflows/verify.yml" \
    "workflow-only PR enables only actions"
check_outputs true false false false pull_request ".github/actions/setup/action.yml" \
    "github actions PR enables only actions"

# 3. Pure Rust PR runs only rust.
rust_only=(
    "core/src/lib.rs"
    "core/tests/it/main.rs"
    "daemon/src/main.rs
gui/src/lib.rs"
    "Cargo.toml"
    "core/Cargo.toml"
    "Cargo.lock"
    "rust-toolchain.toml"
)
for files in "${rust_only[@]}"; do
    check_outputs false false false true pull_request "$files" \
        "pure Rust PR enables only rust (${files//$'\n'/, })"
done

# 4. C++ changes under gui/src/**/*.{cpp,h} enable c-cpp (and not outside gui/src/).
check_outputs false true false false pull_request "gui/src/qt_bridge.cpp" \
    "gui/src cpp enables c-cpp"
check_outputs false true false false pull_request "gui/src/nested/helper.h" \
    "nested gui/src header enables c-cpp"
check_outputs false false false false pull_request "packaging/helper.cpp" \
    "cpp outside gui/src does not enable c-cpp"

# 5. Multi-language PR enables the union of touched languages.
check_outputs true true true true pull_request ".github/workflows/verify.yml
gui/src/qt_bridge.cpp
site/src/screenshots.ts
core/src/lib.rs" \
    "multi-language PR enables all touched languages"
check_outputs false true false true pull_request "gui/src/qt_bridge.cpp
gui/src/lib.rs" \
    "Rust + C++ PR enables c-cpp and rust only"

# 6. Changes to codeql.yml or codeql-scope.sh enable all 4 languages.
check_outputs true true true true pull_request ".github/workflows/codeql.yml" \
    "codeql.yml change enables all 4 languages"
check_outputs true true true true pull_request ".github/scripts/codeql-scope.sh" \
    "codeql-scope.sh change enables all 4 languages"

# 7. Non-PR events always enable all 4 languages, even with docs-only or empty input.
for event in push schedule workflow_dispatch ""; do
    check_outputs true true true true "$event" "README.md" \
        "event '${event:-<empty>}' enables all 4 languages"
    check_outputs true true true true "$event" "" \
        "event '${event:-<empty>}' with empty diff enables all 4 languages"
done

# 8. Empty diff on pull_request fails closed (enables all 4 languages).
check_outputs true true true true pull_request "" \
    "empty diff on pull_request fails closed"

# 9. Piped input without trailing newline still processes the last line.
expected_rust="$(printf 'actions=false\nc-cpp=false\njavascript-typescript=false\nrust=true')"
actual_no_nl="$(printf 'README.md\ncore/src/lib.rs' | codeql_scope pull_request)"
check "$expected_rust" "$actual_no_nl" "piped input without trailing newline enables rust"

# 10. Direct CLI execution (unknown subcommand exits 2; push event enables all 4).
expected_all="$(printf 'actions=true\nc-cpp=true\njavascript-typescript=true\nrust=true')"
if "$here/codeql-scope.sh" badcmd > /dev/null 2>&1; then
    check 2 0 "direct CLI badcmd exit code"
fi
actual_cli_push="$("$here/codeql-scope.sh" outputs push 2> /dev/null)"
check "$expected_all" "$actual_cli_push" "direct CLI outputs push enables all 4 languages"

# 11. Real git diff tests (renames, default HEAD^1 HEAD, umlauts, quoted names, fail-closed).
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
repo="$tmp/repo"
mkdir -p "$repo" "$tmp/home"
in_repo() {
    (cd "$repo" && unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE && \
        HOME="$tmp/home" XDG_CONFIG_HOME="$tmp/home/.config" GIT_CONFIG_GLOBAL=/dev/null \
        GIT_CONFIG_NOSYSTEM=1 GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid \
        GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid "$@")
}
in_repo git init -q
in_repo git commit -q --allow-empty -m base
mkdir -p "$repo/core/src" "$repo/docs" "$repo/gui/src" "$repo/site" "$repo/.github/workflows"
printf 'pub fn a() {}\n' > "$repo/core/src/a.rs"
in_repo git add core/src/a.rs
in_repo git commit -q -m rust
base="$(in_repo git rev-parse HEAD)"
in_repo git mv core/src/a.rs docs/a.md
in_repo git commit -q -m rename

actual_rename="$(in_repo codeql_scope_main outputs pull_request "$base" HEAD 2> /dev/null)"
check "$expected_rust" "$actual_rename" "renaming .rs into docs/ still enables rust"

# Pure-docs commit using default HEAD^1 HEAD skips all 4 languages.
printf 'docs\n' > "$repo/docs/guide.md"
in_repo git add docs/guide.md
in_repo git commit -q -m docs
expected_none="$(printf 'actions=false\nc-cpp=false\njavascript-typescript=false\nrust=false')"
actual_docs_default="$(in_repo codeql_scope_main outputs pull_request 2> /dev/null)"
check "$expected_none" "$actual_docs_default" "pure-docs commit with default HEAD^1 HEAD skips all 4"

# Non-ASCII filenames keep their language mapping.
printf 'pub fn u() {}\n' > "$repo/core/src/übersicht.rs"
in_repo git add core/src/übersicht.rs
in_repo git commit -q -m umlaut-rust
check "$expected_rust" "$(in_repo codeql_scope_main outputs pull_request 2> /dev/null)" \
    "non-ASCII .rs path enables rust only"

# Git-quoted filenames (e.g. containing a tab) fail closed to all 4 languages.
printf 'pub fn q() {}\n' > "$repo/core/src/$(printf 'a\tb.rs')"
in_repo git add "core/src/$(printf 'a\tb.rs')"
in_repo git commit -q -m quoted-tab
check "$expected_all" "$(in_repo codeql_scope_main outputs pull_request 2> /dev/null)" \
    "git-quoted filename with tab fails closed to all 4"

# Fail closed when git diff fails (e.g. missing parent commit / invalid ref).
actual_bad_ref="$(in_repo codeql_scope_main outputs pull_request nonexistent-ref HEAD 2> /dev/null)"
check "$expected_all" "$actual_bad_ref" "git diff error fails closed to all true"

# Non-git directory also fails closed.
actual_nongit="$( (cd "$tmp" && unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE && \
    codeql_scope_main outputs pull_request HEAD^1 HEAD) 2> /dev/null )"
check "$expected_all" "$actual_nongit" "non-git directory fails closed to all true"

# Mid-output failure in codeql_scope does not emit duplicate keys.
actual_mid_fail="$( (
    codeql_scope() { echo "actions=false"; return 1; }
    codeql_scope_main outputs push
) 2> /dev/null )"
check "$expected_all" "$actual_mid_fail" "mid-output failure emits clean all-true without duplicates"

# 12. PRs targeting main (BASE_REF=main) always enable all 4 languages so Code Scanning
# rulesets on main never block as neutral ("configurations not found"); non-main bases
# keep path-scoped skipping.
actual_main_site="$(BASE_REF=main codeql_scope pull_request <<< $'site/package.json\nsite/pnpm-lock.yaml')"
check "$expected_all" "$actual_main_site" "PR targeting main with site-only diff enables all 4 languages"
actual_main_docs="$(BASE_REF=main codeql_scope pull_request <<< 'README.md')"
check "$expected_all" "$actual_main_docs" "PR targeting main with docs-only diff enables all 4 languages"
expected_js="$(printf 'actions=false\nc-cpp=false\njavascript-typescript=true\nrust=false')"
actual_next_site="$(BASE_REF=next-release codeql_scope pull_request <<< $'site/package.json\nsite/pnpm-lock.yaml')"
check "$expected_js" "$actual_next_site" "PR targeting next-release with site-only diff keeps path scoping"
printf '{"name":"site"}\n' > "$repo/site/package.json"
in_repo git add site/package.json
in_repo git commit -q -m site-only
actual_next_cli="$(in_repo env BASE_REF=next-release "$here/codeql-scope.sh" outputs pull_request 2> /dev/null)"
check "$expected_js" "$actual_next_cli" "direct CLI outputs pull_request with BASE_REF=next-release scopes site-only commit"
actual_main_cli="$(in_repo env BASE_REF=main "$here/codeql-scope.sh" outputs pull_request 2> /dev/null)"
check "$expected_all" "$actual_main_cli" "direct CLI outputs pull_request with BASE_REF=main enables all 4 languages"

if [ "$failures" -ne 0 ]; then
    echo "test-codeql-scope.sh: $failures failure(s)" >&2
    exit 1
fi
echo "test-codeql-scope.sh: all checks passed"
