#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Which CodeQL language jobs (.github/workflows/codeql.yml) a run needs.
# Pull requests into non-main branches (e.g. next-release) enable only the
# languages whose files changed. Pull requests targeting `main` (BASE_REF=main),
# every other event (push, schedule, workflow_dispatch), and any empty diff or
# unexpected error fail closed by enabling all four languages — main's Code
# Scanning ruleset requires results for every language configured on main.
#
#   codeql-scope.sh outputs <event> [<base> <head>]
#       Lines `<lang>=true|false` for $GITHUB_OUTPUT. For a pull request the
#       changed files come from `git diff <base> <head>` (default HEAD^1 HEAD,
#       matching actions/checkout with fetch-depth: 2).
#
# Sourced by test-codeql-scope.sh, which tests the functions below.

set -euo pipefail

readonly CODEQL_LANGUAGES="actions c-cpp javascript-typescript rust"

codeql_all_true() {
    local lang
    for lang in $CODEQL_LANGUAGES; do
        echo "$lang=true"
    done
}

# Print `<lang>=true|false` lines for event $1. Changed files are read one per
# line from stdin when $1 is `pull_request`. Empty input or any non-PR event
# enables all four languages.
codeql_scope() {
    local event="$1" file any=false
    local actions=false c_cpp=false js_ts=false rust=false

    if [ "$event" != pull_request ] || [ "${BASE_REF:-}" = main ]; then
        codeql_all_true
        return
    fi

    while IFS= read -r file || [ -n "$file" ]; do
        [ -n "$file" ] || continue
        any=true
        case "$file" in
            \"* | .github/workflows/codeql.yml | .github/scripts/codeql-scope.sh)
                actions=true
                c_cpp=true
                js_ts=true
                rust=true
                ;;
            .github/workflows/* | .github/actions/*)
                actions=true
                ;;
            gui/src/*.cpp | gui/src/*.h)
                c_cpp=true
                ;;
            site/*)
                js_ts=true
                ;;
            *.rs | Cargo.toml | */Cargo.toml | Cargo.lock | rust-toolchain.toml)
                rust=true
                ;;
        esac
    done

    if [ "$any" = false ]; then
        codeql_all_true
        return
    fi

    echo "actions=$actions"
    echo "c-cpp=$c_cpp"
    echo "javascript-typescript=$js_ts"
    echo "rust=$rust"
}

# Files changed between $1 and $2, one per line. Renames count as deletion + addition.
codeql_changed_files() {
    git -c core.quotepath=false diff --name-only --no-renames "$1" "$2" --
}

codeql_scope_main() {
    local command="${1:-}" files="" out
    case "$command" in
        outputs)
            local event="${2:-}"
            if [ "$event" = pull_request ] && [ "${BASE_REF:-}" != main ]; then
                if ! files="$(codeql_changed_files "${3:-HEAD^1}" "${4:-HEAD}")"; then
                    echo "Warning: git diff failed for $event; enabling all CodeQL languages" >&2
                    codeql_all_true
                    return 0
                fi
            fi
            echo "CodeQL scope for ${event:-<empty>} (base=${BASE_REF:-<unset>}); changed files:" >&2
            printf '%s\n' "${files:-(not compared)}" >&2
            if out="$(codeql_scope "$event" <<< "$files")"; then
                printf '%s\n' "$out"
            else
                echo "Warning: codeql_scope failed; enabling all CodeQL languages" >&2
                codeql_all_true
            fi
            ;;
        *)
            echo "usage: $0 outputs <event> [<base> <head>]" >&2
            return 2
            ;;
    esac
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
    codeql_scope_main "$@"
fi
