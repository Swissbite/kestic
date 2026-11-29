#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Static analysis of the C++ code below gui/src/ with clazy (KDE's Qt-specific Clang analyser).
#
#   scripts/clazy.sh [--root DIR] DATABASE
#   cargo … --message-format=json-render-diagnostics | scripts/clazy.sh [--root DIR] -
#
# DATABASE is a compile_commands.json with the commands of a test-harness build of kestic-gui;
# with `-`, the script reads Cargo's JSON messages from stdin and takes the compile_commands.json
# in the OUT_DIR of kestic-gui's build script. Every `.cpp` directly below DIR/gui/src/ (DIR: the
# workspace, by default the one of this script) must be in the database, the shipped qt_bridge.cpp
# as well as the smoke harness. The script analyses them and their own headers and fails on any
# finding, on a compile error and on a crash of clazy. A finding that is a false positive or forced
# by a Qt or cxx-qt signature is excluded only where it occurs, with
# `// clazy:exclude=<check>` and a one-line reason.
#
# The run must follow the build it takes the database from: cxx-qt compiles the copies of the
# headers it places in OUT_DIR, made at that build.
set -euo pipefail

# The default levels and the manual checks that matter for Qt and KDE code.
CHECKS="level0,level1"
CHECKS+=",old-style-connect,qt-keywords,detaching-member,container-inside-loop"
CHECKS+=",function-args-by-ref,function-args-by-value,unneeded-cast,isempty-vs-count"
CHECKS+=",qstring-varargs,signal-with-return-value,qproperty-type-mismatch,use-chrono-in-qtimer"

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

if [[ "$1" == "-" ]]; then
    out_dir="$(jq -r 'select(.reason == "build-script-executed"
        and (.package_id | test("#kestic-gui@"))) | .out_dir')"
    if [[ -z "$out_dir" || "$out_dir" == *$'\n'* ]]; then
        echo "clazy: no single build script run of kestic-gui in Cargo's messages" >&2
        exit 1
    fi
    database="$out_dir/compile_commands.json"
else
    database="$1"
fi
if [[ ! -f "$database" ]]; then
    echo "clazy: no compilation database at $database" >&2
    exit 1
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# The database's entries for the files directly below gui/src/; clazy reads them from a folder.
jq --arg src "$src/" '[.[] | select((.file | startswith($src))
    and (.file | ltrimstr($src) | test("^[^/]+\\.cpp$")))]' "$database" > "$tmp/compile_commands.json"

sources=()
missing=()
for file in "$src"/*.cpp; do
    if jq -e --arg f "$file" 'any(.[]; .file == $f)' "$tmp/compile_commands.json" > /dev/null; then
        sources+=("$file")
    else
        missing+=("gui/src/${file##*/}")
    fi
done
if [[ ${#missing[@]} -gt 0 ]]; then
    echo "clazy: not in the compilation database: ${missing[*]}" >&2
    exit 1
fi

# Diagnostics in headers count for the headers of gui/src/, also through the copies cxx-qt
# compiles them from (…/include/kestic-gui/src/), but not for the code cxx-qt generates there.
header_filter='^$'
headers=("$src"/*.h)
if [[ -e "${headers[0]}" ]]; then
    names=("${headers[@]##*/}")
    names=("${names[@]%.h}")
    header_filter="(^|/gui/|/include/kestic-gui/)src/($(IFS='|'; echo "${names[*]}"))\\.h\$"
fi

mkdir "$tmp/results"
export CHECKS tmp header_filter
printf '%s\0' "${sources[@]}" | xargs -0 -P "$(nproc)" -I{} bash -c '
    name="$(basename -- "$1")"
    if clazy-standalone -p "$tmp" --checks="$CHECKS" --header-filter="$header_filter" \
        --extra-arg=-ferror-limit=0 "$1" > "$tmp/results/$name.log" 2>&1; then
        echo 0 > "$tmp/results/$name.status"
    else
        echo $? > "$tmp/results/$name.status"
    fi
' _ {}

# gui/src/ as a literal in a sed pattern.
src_pattern="$(printf '%s' "$src" | sed 's/[][\\.*^$#|+?(){}]/\\&/g')"
failed=0
for file in "${sources[@]}"; do
    name="${file##*/}"
    status="$(cat "$tmp/results/$name.status")"
    log="$tmp/results/$name.log"
    if [[ "$status" != 0 ]] || grep -qE '(warning|error):' "$log"; then
        failed=1
        echo "clazy: gui/src/$name (exit status $status):" >&2
        # Name every file by its place in the repository: clazy names the sources relative to gui/ and
        # the headers by cxx-qt's copy.
        sed -E 's#[^ :]*/include/kestic-gui/src/#gui/src/#; s#'"$src_pattern"'/#gui/src/#
            s#^src/#gui/src/#; s#(from |processing )src/#\1gui/src/#' "$log" >&2
    fi
done
if [[ "$failed" -ne 0 ]]; then
    exit 1
fi
echo "clazy: ${#sources[@]} files below gui/src/ without findings"
