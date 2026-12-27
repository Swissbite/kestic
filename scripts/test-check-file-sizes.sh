#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Tests check-file-sizes.sh on a temp workspace: a `.rs`, `.qml` or `.cpp` file below a crate's
# `src/` or `tests/` with 1500 lines passes, one with 1501 lines (including without a trailing
# newline) fails and is named, missing `tests/` directories pass, and files outside `src/`/`tests/`
# pass. Part of `just _static-checks`.
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
check="$here/check-file-sizes.sh"

failures=0
fail() {
    echo "FAIL: $1" >&2
    failures=$((failures + 1))
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# A fresh workspace with the source directories the check walks.
new_workspace() {
    rm -rf "$tmp/ws"
    for d in build-stamp core i18n pdeathsig daemon gui test-support; do
        mkdir -p "$tmp/ws/$d/src"
    done
}

# Writes $2 lines to the file $1 of the workspace.
lines() {
    mkdir -p "$(dirname -- "$tmp/ws/$1")"
    seq "$2" > "$tmp/ws/$1"
}

# Writes $2 lines to the file $1 without a trailing newline on the final line.
lines_no_trailing_nl() {
    mkdir -p "$(dirname -- "$tmp/ws/$1")"
    local count="$2"
    if [ "$count" -gt 1 ]; then
        seq $((count - 1)) > "$tmp/ws/$1"
    else
        : > "$tmp/ws/$1"
    fi
    printf '%s' "$count" >> "$tmp/ws/$1"
}

# Missing `tests/` directories (e.g. gui/tests, pdeathsig/tests) pass cleanly.
new_workspace
if ! "$check" "$tmp/ws" 2> "$tmp/err"; then
    fail "workspace without tests/ dirs is refused: $(cat "$tmp/err")"
fi

for ext in rs qml cpp; do
    file="gui/src/sub/big.$ext"

    new_workspace
    lines "$file" 1500
    if ! "$check" "$tmp/ws" 2> "$tmp/err"; then
        fail ".$ext with 1500 lines is refused: $(cat "$tmp/err")"
    fi

    new_workspace
    lines "$file" 1501
    if "$check" "$tmp/ws" 2> "$tmp/err"; then
        fail ".$ext with 1501 lines passes"
    elif ! grep -qF "$file has 1501 lines" "$tmp/err"; then
        fail ".$ext with 1501 lines is not named: $(cat "$tmp/err")"
    fi
done

# All 7 workspace crates enforce the limit under `tests/` as well.
for spec in \
    build-stamp/tests/it/big.rs \
    core/tests/it/big.rs \
    i18n/tests/it/big.rs \
    pdeathsig/tests/it/big.rs \
    daemon/tests/it/big.rs \
    gui/tests/big.cpp \
    test-support/tests/it/big.rs; do
    new_workspace
    lines "$spec" 1500
    if ! "$check" "$tmp/ws" 2> "$tmp/err"; then
        fail "$spec with 1500 lines is refused: $(cat "$tmp/err")"
    fi

    new_workspace
    lines "$spec" 1501
    if "$check" "$tmp/ws" 2> "$tmp/err"; then
        fail "$spec with 1501 lines passes"
    elif ! grep -qF "$spec has 1501 lines" "$tmp/err"; then
        fail "$spec with 1501 lines is not named: $(cat "$tmp/err")"
    fi
done

# A 1501-line file without a trailing newline must still fail and be named.
new_workspace
lines_no_trailing_nl "core/tests/it/no_nl.rs" 1501
if "$check" "$tmp/ws" 2> "$tmp/err"; then
    fail "1501 lines without trailing newline passes"
elif ! grep -qF "core/tests/it/no_nl.rs has 1501 lines" "$tmp/err"; then
    fail "1501 lines without trailing newline is not named: $(cat "$tmp/err")"
fi

# Files outside `src/` and `tests/` do not count.
new_workspace
lines "gui/examples/big.cpp" 1501
if ! "$check" "$tmp/ws" 2> "$tmp/err"; then
    fail "a long file outside src/ and tests/ is refused: $(cat "$tmp/err")"
fi

if [ "$failures" -ne 0 ]; then
    echo "$failures check(s) failed" >&2
    exit 1
fi
echo "check-file-sizes.sh: all checks passed"
