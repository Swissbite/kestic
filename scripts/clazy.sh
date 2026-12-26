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
# in the OUT_DIR of kestic-gui's build script. Every C and C++ source below DIR/gui/src/ (DIR: the
# workspace, by default the one of this script) must be in the database, the shipped qt_bridge.cpp
# as well as the smoke harness. The script analyses them and the headers below gui/src/ and fails
# on any finding, on a compile error and on a crash of clazy. A finding that is a false positive or forced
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

# A file-wide skip, or an exclusion without a reason after its checks, is refused.
if grep -rnE 'clazy:(skip|excludeall)|clazy:exclude=[[:alnum:],-]*[[:space:]]*(\*/)?[[:space:]]*$' \
    "$src" >&2; then
    echo "clazy: excluded only locally and with a reason: // clazy:exclude=<check> <reason>" >&2
    exit 1
fi

# The database's entries for the files below gui/src/; clazy reads them from a folder.
jq --arg src "$src/" '[.[] | select(.file | startswith($src))]' "$database" \
    > "$tmp/compile_commands.json"

# Every C and C++ source below gui/src/, by its path relative to gui/src/.
sources=()
missing=()
while IFS= read -r -d '' file; do
    if jq -e --arg f "$src/$file" 'any(.[]; .file == $f)' "$tmp/compile_commands.json" > /dev/null; then
        sources+=("$file")
    else
        missing+=("gui/src/$file")
    fi
done < <(cd "$src" && find . -type f \( -name '*.cpp' -o -name '*.cc' -o -name '*.cxx' -o -name '*.c' \) \
    -printf '%P\0' | sort -z)
if [[ ${#missing[@]} -gt 0 ]]; then
    echo "clazy: not in the compilation database: ${missing[*]}" >&2
    exit 1
fi
if [[ ${#sources[@]} -eq 0 ]]; then
    echo "clazy: no C++ sources below gui/src/" >&2
    exit 1
fi

# Every C and C++ header below gui/src/, by its path relative to gui/src/.
mapfile -d '' headers < <(cd "$src" && find . -type f \( -name '*.h' -o -name '*.hpp' -o -name '*.hh' \
    -o -name '*.hxx' \) -printf '%P\0' | sort -z)

if [[ -d "$src/smoke" ]]; then
    mapfile -d '' smoke_links < <(cd "$src" && find smoke -type l -printf 'smoke/%P\0' | sort -z)
    if [[ ${#smoke_links[@]} -gt 0 ]]; then
        echo "clazy: symlinks are not allowed under gui/src/smoke/: ${smoke_links[*]}" >&2
        exit 1
    fi
fi

manifest="$src/smoke/manifest.txt"
if [[ -f "$manifest" ]]; then
    mapfile -t manifest_entries < <(sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//' "$manifest" | grep -vE '^(#|$)')
    dup_entry="$(printf '%s\n' "${manifest_entries[@]}" | sort | uniq -d | head -n 1)"
    if [[ -n "$dup_entry" ]]; then
        echo "clazy: duplicate entry in gui/src/smoke/manifest.txt: $dup_entry" >&2
        exit 1
    fi
    for entry in "${manifest_entries[@]}"; do
        if [[ ! "$entry" =~ ^src/smoke/([A-Za-z0-9_-]+\.)+(cpp|h)$ ]]; then
            echo "clazy: invalid path or extension in gui/src/smoke/manifest.txt: $entry (expected src/smoke/<file>.cpp or src/smoke/<file>.h)" >&2
            exit 1
        fi
    done
    mapfile -t manifest_cpps < <(printf '%s\n' "${manifest_entries[@]}" | grep -E '\.cpp$' | sed 's|^src/||' || true)
    mapfile -t manifest_hs < <(printf '%s\n' "${manifest_entries[@]}" | grep -E '\.h$' | sed 's|^src/||' || true)
    for m in "${manifest_cpps[@]}"; do
        if ! printf '%s\n' "${sources[@]}" | grep -qxF "$m"; then
            echo "clazy: gui/src/$m in manifest.txt is missing from the compilation database" >&2
            exit 1
        fi
    done
    for h in "${manifest_hs[@]}"; do
        if [[ ! -f "$src/$h" || -L "$src/$h" ]]; then
            echo "clazy: gui/src/$h in manifest.txt does not exist on disk" >&2
            exit 1
        fi
    done
    for s in "${sources[@]}"; do
        if [[ "$s" == smoke/* ]] && ! printf '%s\n' "${manifest_cpps[@]}" | grep -qxF "$s"; then
            echo "clazy: gui/src/$s is missing from gui/src/smoke/manifest.txt" >&2
            exit 1
        fi
    done
    for h_disk in "${headers[@]}"; do
        if [[ "$h_disk" == smoke/* ]] && ! printf '%s\n' "${manifest_hs[@]}" | grep -qxF "$h_disk"; then
            echo "clazy: gui/src/$h_disk is missing from gui/src/smoke/manifest.txt" >&2
            exit 1
        fi
    done
else
    for f in "${sources[@]}" "${headers[@]}"; do
        if [[ "$f" == smoke/* ]]; then
            echo "clazy: gui/src/$f exists but gui/src/smoke/manifest.txt is missing" >&2
            exit 1
        fi
    done
fi

# Diagnostics in headers count for the headers below gui/src/, also through the copies cxx-qt
# compiles them from (…/include/kestic-gui/src/), but not for the code cxx-qt generates there.
header_filter='^$'
if [[ ${#headers[@]} -gt 0 ]]; then
    escaped="$(printf '%s\n' "${headers[@]}" | sed 's/[][\\.*^$|+?(){}]/\\&/g' | paste -sd '|')"
    header_filter="(^|/gui/|/include/kestic-gui/)src/($escaped)\$"
fi

# One log and exit status per source, named by its path with `/` as `__`.
mkdir "$tmp/results"
export CHECKS tmp header_filter src
printf '%s\0' "${sources[@]}" | xargs -0 -P "$(nproc)" -I{} bash -c '
    name="${1//\//__}"
    if clazy-standalone -p "$tmp" --checks="$CHECKS" --header-filter="$header_filter" \
        --extra-arg=-ferror-limit=0 "$src/$1" > "$tmp/results/$name.log" 2>&1; then
        echo 0 > "$tmp/results/$name.status"
    else
        echo $? > "$tmp/results/$name.status"
    fi
' _ {}

# gui/src/ as a literal in a sed pattern.
src_pattern="$(printf '%s' "$src" | sed 's/[][\\.*^$#|+?(){}]/\\&/g')"
failed=0
for file in "${sources[@]}"; do
    name="${file//\//__}"
    status="$(cat "$tmp/results/$name.status")"
    log="$tmp/results/$name.log"
    if [[ "$status" != 0 ]] || grep -qE '(warning|error):' "$log"; then
        failed=1
        echo "clazy: gui/src/$file (exit status $status):" >&2
        # Name every file by its place in the repository: clazy names the sources relative to
        # gui/ and the headers by cxx-qt's copy.
        sed -E 's#[^ :]*/include/kestic-gui/src/#gui/src/#; s#'"$src_pattern"'/#gui/src/#
            s#^src/#gui/src/#; s#(from |processing )src/#\1gui/src/#' "$log" >&2
    fi
done
if [[ "$failed" -ne 0 ]]; then
    exit 1
fi
echo "clazy: ${#sources[@]} files below gui/src/ without findings"
