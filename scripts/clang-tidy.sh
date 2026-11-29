#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Static analysis of gui/src/qt_bridge.cpp, the C++ code shipped in the .deb, with clang-tidy.
#
#   scripts/clang-tidy.sh [--root DIR] DATABASE
#   cargo … --message-format=json-render-diagnostics | scripts/clang-tidy.sh [--root DIR] -
#
# DATABASE is a compile_commands.json with the commands of a build of kestic-gui; with `-`, the
# script reads Cargo's JSON messages from stdin and takes the compile_commands.json in the OUT_DIR
# of kestic-gui's build script, the one scripts/clazy.sh reads. DIR/gui/src/qt_bridge.cpp (DIR: the
# workspace, by default the one of this script) must be in the database. The script runs the
# check groups bugprone-* and performance-*, none of them switched off, on it and on its header
# qt_bridge.h, not on Qt, system or cxx-qt's generated headers, and fails on any finding, on a
# compile error and on a crash of clang-tidy. A finding that is a false positive or forced by a
# Qt or cxx-qt signature is suppressed only where it occurs, with `// NOLINT(<check>) <reason>`
# or `// NOLINTNEXTLINE(<check>) <reason>`.
#
# The run must follow the build it takes the database from: cxx-qt compiles the copies of the
# headers it places in OUT_DIR, made at that build.
set -euo pipefail

CHECKS="-*,bugprone-*,performance-*"

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
if [[ "${1:-}" == "--root" ]]; then
    root="$(cd -- "$2" && pwd)"
    shift 2
fi
if [[ $# -ne 1 ]]; then
    echo "usage: $0 [--root DIR] (DATABASE | -)" >&2
    exit 2
fi
src="$root/gui/src"
source_file="$src/qt_bridge.cpp"

if [[ "$1" == "-" ]]; then
    out_dir="$(jq -r 'select(.reason == "build-script-executed"
        and (.package_id | test("#kestic-gui@"))) | .out_dir')"
    if [[ -z "$out_dir" || "$out_dir" == *$'\n'* ]]; then
        echo "clang-tidy: no single build script run of kestic-gui in Cargo's messages" >&2
        exit 1
    fi
    database="$out_dir/compile_commands.json"
else
    database="$1"
fi
if [[ ! -f "$database" ]]; then
    echo "clang-tidy: no compilation database at $database" >&2
    exit 1
fi

# Every NOLINT comment names its checks without a wildcard and gives a reason; a file-wide or
# block suppression, or a second NOLINT on the line, is refused.
refused=0
for file in "$src/qt_bridge.cpp" "$src/qt_bridge.h"; do
    while IFS= read -r line; do
        number="${line%%:*}"
        text="${line#*:}"
        if [[ "$(grep -o 'NOLINT' <<< "$text" | wc -l)" -ne 1 ]] \
            || ! grep -qE '//[[:space:]]*NOLINT(NEXTLINE)?\([[:alnum:].,-]+\)[[:space:]]+[^[:space:]]' <<< "$text"; then
            echo "gui/src/${file##*/}:$number:$text" >&2
            refused=1
        fi
    done < <(grep -n 'NOLINT' "$file" 2> /dev/null || true)
done
if [[ "$refused" -ne 0 ]]; then
    echo "clang-tidy: suppressed only locally, by check and with a reason:" \
        "// NOLINT(<check>) <reason> or // NOLINTNEXTLINE(<check>) <reason>" >&2
    exit 1
fi

# A system_header pragma or a line marker would make clang-tidy treat the file as a system
# header and skip it; a diagnostic pragma would switch compiler warnings off.
if (cd "$src" && grep -nE '^[[:space:]]*#[[:space:]]*(pragma[[:space:]]+(clang|GCC)[[:space:]]+(system_header|diagnostic)|line\b|[0-9])|_Pragma' \
    qt_bridge.cpp qt_bridge.h) >&2; then
    echo "clang-tidy: no system_header or diagnostic pragma and no line marker" \
        "in qt_bridge.cpp or qt_bridge.h" >&2
    exit 1
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# The database's entry for qt_bridge.cpp; clang-tidy reads it from a folder.
jq --arg f "$source_file" '[.[] | select(.file == $f)]' "$database" > "$tmp/compile_commands.json"
if [[ "$(jq length "$tmp/compile_commands.json")" -eq 0 ]]; then
    echo "clang-tidy: not in the compilation database: gui/src/qt_bridge.cpp" >&2
    exit 1
fi

# Diagnostics in headers count for qt_bridge.h under any path it is included by, also through
# the copy cxx-qt compiles it from (…/include/kestic-gui/src/), but not for the headers cxx-qt
# generates there (qt_bridge.cxx.h …), nor for Qt or system headers, none of which has that name.
# The configuration on the command line keeps .clang-tidy files out.
header_filter='(^|/)qt_bridge\.h$'
status=0
clang-tidy -p "$tmp" --quiet --config="{Checks: '$CHECKS', WarningsAsErrors: '*'}" \
    --header-filter="$header_filter" --extra-arg=-ferror-limit=0 "$source_file" \
    > "$tmp/log" 2>&1 || status=$?

if [[ "$status" -ne 0 ]] || grep -qE '(warning|error):' "$tmp/log"; then
    # gui/src/ as a literal in a sed pattern.
    src_pattern="$(printf '%s' "$src" | sed 's/[][\\.*^$#|+?(){}]/\\&/g')"
    echo "clang-tidy: gui/src/qt_bridge.cpp (exit status $status):" >&2
    # Name every file by its place in the repository: clang-tidy names the source relative to
    # gui/ and the header by cxx-qt's copy.
    sed -E 's#[^ :]*/include/kestic-gui/src/#gui/src/#; s#'"$src_pattern"'/#gui/src/#
        s#^src/#gui/src/#' "$tmp/log" >&2
    exit 1
fi
echo "clang-tidy: gui/src/qt_bridge.cpp without findings"
