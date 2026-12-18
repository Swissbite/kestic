#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Tests the per-language PR path gating of CodeQL (codeql-scope.sh) against
# example file lists, git diffs, and fail-closed defaults. Part of `just _static-checks`.
set -euo pipefail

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

# 9. Real git diff tests (renames and fail-closed on git error).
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
mkdir -p "$repo/core/src" "$repo/docs"
printf 'pub fn a() {}\n' > "$repo/core/src/a.rs"
in_repo git add core/src/a.rs
in_repo git commit -q -m rust
base="$(in_repo git rev-parse HEAD)"
in_repo git mv core/src/a.rs docs/a.md
in_repo git commit -q -m rename

expected_all="$(printf 'actions=true\nc-cpp=true\njavascript-typescript=true\nrust=true')"
expected_rust="$(printf 'actions=false\nc-cpp=false\njavascript-typescript=false\nrust=true')"

actual_rename="$(in_repo codeql_scope_main outputs pull_request "$base" HEAD 2> /dev/null)"
check "$expected_rust" "$actual_rename" "renaming .rs into docs/ still enables rust"

# Fail closed when git diff fails (e.g. missing parent commit / invalid ref).
actual_bad_ref="$(in_repo codeql_scope_main outputs pull_request nonexistent-ref HEAD 2> /dev/null)"
check "$expected_all" "$actual_bad_ref" "git diff error fails closed to all true"

# Non-git directory also fails closed.
actual_nongit="$( (cd "$tmp" && unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE && \
    codeql_scope_main outputs pull_request HEAD^1 HEAD) 2> /dev/null )"
check "$expected_all" "$actual_nongit" "non-git directory fails closed to all true"

if [ "$failures" -ne 0 ]; then
    echo "test-codeql-scope.sh: $failures failure(s)" >&2
    exit 1
fi
echo "test-codeql-scope.sh: all checks passed"
