#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Tests clang-tidy.sh on a temp workspace with a small gui/src/: clean code passes and names
# qt_bridge.cpp; a bugprone and a performance finding in qt_bridge.cpp fail and are named, also
# with a .clang-tidy that switches every check off or excludes the header; a finding in
# qt_bridge.h fails, included next to the source (under any path) and through cxx-qt's header
# copy; findings in Qt headers, in headers cxx-qt generates and in the smoke harness pass;
# qt_bridge.cpp missing from the database, a compile error and a crash of clang-tidy fail; a local
# `// NOLINT(<check>)` with a reason passes, other suppressions, system_header and diagnostic
# pragmas and line markers fail; the database is found through Cargo's messages; the `_clippy`
# recipe runs the check. Part of `just _static-checks`.
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
check="$here/clang-tidy.sh"

failures=0
fail() {
    echo "FAIL: $1" >&2
    failures=$((failures + 1))
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
ws="$tmp/ws"
out_dir="$tmp/out_dir"
include="$out_dir/cxxqtbuild/include"
copies="$include/kestic-gui"
qt="$(qmake6 -query QT_INSTALL_HEADERS)"

# A Qt header, whose macros clang-tidy would flag if it analysed Qt.
CLEAN_BRIDGE='#include <QList>
int total(const QList<int>& values) {
    int sum = 0;
    for (int v : values) {
        sum += v;
    }
    return sum;
}'
# bugprone-integer-division: an integer quotient used as a double.
INTEGER_DIVISION='inline double ratio(int done, int all) {
    double share = done / all;
    return share;
}'
# performance-for-range-copy: each string copied although only read.
RANGE_COPY='#include <string>
#include <vector>
std::size_t length(const std::vector<std::string>& values) {
    std::size_t sum = 0;
    for (std::string v : values) {
        sum += v.size();
    }
    return sum;
}'

# A fresh workspace: qt_bridge.cpp including qt_bridge.h, smoke_a.cpp, all clean.
new_workspace() {
    rm -rf "$ws"
    mkdir -p "$ws/gui/src"
    printf '#include "src/qt_bridge.h"\n%s\n' "$CLEAN_BRIDGE" > "$ws/gui/src/qt_bridge.cpp"
    printf '#pragma once\nint bridge_answer();\n' > "$ws/gui/src/qt_bridge.h"
    printf 'int smoke_answer() { return 1; }\n' > "$ws/gui/src/smoke_a.cpp"
}

# Writes the database $1 with an entry for each of the remaining arguments (files of gui/src/).
database() {
    local db="$1"
    shift
    local entries=()
    local file
    for file in "$@"; do
        entries+=("$(jq -n --arg dir "$ws/gui" --arg rel "$file" --arg qt "$qt" --arg inc "$include" \
            --arg copies "$copies" '{directory: $dir, file: ($dir + "/src/" + $rel), arguments: ["c++",
              "-std=c++17", "-fPIC", "-Werror", "-Wall", "-Wextra", "-I", $qt, "-I", ($qt + "/QtCore"),
              "-I", $inc, "-I", $copies, "-c", ("src/" + $rel)]}')")
    done
    printf '%s\n' "${entries[@]}" | jq -s . > "$db"
    # Like cxx-qt, the build includes `src/X.h` from copies of the headers in its OUT_DIR.
    rm -rf "$copies/src"
    mkdir -p "$copies/src"
    cp -r "$ws/gui/src/." "$copies/src/"
}

# Runs the check on the database of qt_bridge.cpp and smoke_a.cpp; output in $tmp/out.
run() {
    database "$tmp/db.json" qt_bridge.cpp smoke_a.cpp
    "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1
}

new_workspace
if ! run; then
    fail "clean code is refused: $(cat "$tmp/out")"
elif ! grep -qF "clang-tidy: gui/src/qt_bridge.cpp without findings" "$tmp/out"; then
    fail "the clean run does not name qt_bridge.cpp: $(cat "$tmp/out")"
fi

new_workspace
printf '%s\n' "$INTEGER_DIVISION" >> "$ws/gui/src/qt_bridge.cpp"
if run; then
    fail "a bugprone-integer-division finding in qt_bridge.cpp passes"
elif ! grep -qE 'gui/src/qt_bridge\.cpp:11:.*\[bugprone-integer-division' "$tmp/out"; then
    fail "the bugprone finding in qt_bridge.cpp is not named: $(cat "$tmp/out")"
fi

new_workspace
printf '%s\n' "$RANGE_COPY" >> "$ws/gui/src/qt_bridge.cpp"
if run; then
    fail "a performance-for-range-copy finding in qt_bridge.cpp passes"
elif ! grep -qE 'gui/src/qt_bridge\.cpp:14:.*\[performance-for-range-copy' "$tmp/out"; then
    fail "the performance finding in qt_bridge.cpp is not named: $(cat "$tmp/out")"
fi

# The checks and the header filter come from the script, not from a .clang-tidy file next to the
# sources, in the workspace or next to cxx-qt's header copies.
WEAKENING_CONFIG="Checks: '-*'
HeaderFilterRegex: 'none'
ExcludeHeaderFilterRegex: '.*'
WarningsAsErrors: ''"
new_workspace
printf '%s\n' "$INTEGER_DIVISION" >> "$ws/gui/src/qt_bridge.cpp"
printf '%s\n' "$WEAKENING_CONFIG" > "$ws/gui/src/.clang-tidy"
cp "$ws/gui/src/.clang-tidy" "$ws/.clang-tidy"
if run; then
    fail "a .clang-tidy file switches the checks off"
fi
new_workspace
printf '#pragma once\n%s\n' "$INTEGER_DIVISION" > "$ws/gui/src/qt_bridge.h"
printf '%s\n' "$WEAKENING_CONFIG" > "$ws/gui/src/.clang-tidy"
cp "$ws/gui/src/.clang-tidy" "$ws/.clang-tidy"
database "$tmp/db.json" qt_bridge.cpp smoke_a.cpp
cp "$ws/gui/src/.clang-tidy" "$copies/.clang-tidy"
if "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "a .clang-tidy file excludes qt_bridge.h"
fi

new_workspace
printf '#pragma once\n%s\n' "$INTEGER_DIVISION" > "$ws/gui/src/qt_bridge.h"
if run; then
    fail "a finding in qt_bridge.h, included through cxx-qt's copy, passes"
elif ! grep -qE 'gui/src/qt_bridge\.h:3:.*\[bugprone-integer-division' "$tmp/out"; then
    fail "the finding in qt_bridge.h through the copy is not named: $(cat "$tmp/out")"
fi

new_workspace
printf '#pragma once\n%s\n' "$INTEGER_DIVISION" > "$ws/gui/src/qt_bridge.h"
printf '#include "qt_bridge.h"\n%s\n' "$CLEAN_BRIDGE" > "$ws/gui/src/qt_bridge.cpp"
if run; then
    fail "a finding in qt_bridge.h, included next to the source, passes"
elif ! grep -qE 'gui/src/qt_bridge\.h:3:.*\[bugprone-integer-division' "$tmp/out"; then
    fail "the finding in qt_bridge.h next to the source is not named: $(cat "$tmp/out")"
fi

for form in '"./qt_bridge.h"' '"../src/qt_bridge.h"' '"src/./qt_bridge.h"'; do
    new_workspace
    printf '#pragma once\n%s\n' "$INTEGER_DIVISION" > "$ws/gui/src/qt_bridge.h"
    printf '#include %s\n%s\n' "$form" "$CLEAN_BRIDGE" > "$ws/gui/src/qt_bridge.cpp"
    if run; then
        fail "a finding in qt_bridge.h, included as $form, passes"
    elif ! grep -qE 'qt_bridge\.h:3:.*\[bugprone-integer-division' "$tmp/out"; then
        fail "the finding in qt_bridge.h included as $form is not named: $(cat "$tmp/out")"
    fi
done

# Headers cxx-qt generates (its bridge headers next to the copies, rust/cxx.h) are not analysed.
new_workspace
printf '#include "src/qt_bridge.cxxqt.h"\n#include "rust/cxx.h"\n%s\n' "$CLEAN_BRIDGE" \
    > "$ws/gui/src/qt_bridge.cpp"
database "$tmp/db.json" qt_bridge.cpp smoke_a.cpp
printf '#pragma once\n%s\n' "$INTEGER_DIVISION" > "$copies/src/qt_bridge.cxxqt.h"
mkdir -p "$include/rust"
printf '#pragma once\n%s\n' "${INTEGER_DIVISION/ratio/cxx_ratio}" > "$include/rust/cxx.h"
if ! "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "a finding in a header cxx-qt generates is reported: $(cat "$tmp/out")"
fi

new_workspace
printf '%s\n' "$INTEGER_DIVISION" > "$ws/gui/src/smoke_a.cpp"
if ! run; then
    fail "a finding in the smoke harness is reported: $(cat "$tmp/out")"
fi

new_workspace
database "$tmp/db.json" smoke_a.cpp
if "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "a database without qt_bridge.cpp passes"
elif ! grep -qF "not in the compilation database: gui/src/qt_bridge.cpp" "$tmp/out"; then
    fail "the missing qt_bridge.cpp is not named: $(cat "$tmp/out")"
fi

new_workspace
printf 'int broken( {\n' >> "$ws/gui/src/qt_bridge.cpp"
if run; then
    fail "a compile error in qt_bridge.cpp passes"
fi

# clang-tidy ending without a diagnostic but with a failure status, as on a crash.
new_workspace
mkdir -p "$tmp/bin"
printf '#!/bin/sh\nexit 139\n' > "$tmp/bin/clang-tidy"
chmod +x "$tmp/bin/clang-tidy"
database "$tmp/db.json" qt_bridge.cpp smoke_a.cpp
if PATH="$tmp/bin:$PATH" "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "a crash of clang-tidy passes"
elif ! grep -qF "exit status 139" "$tmp/out"; then
    fail "the crash of clang-tidy is not named: $(cat "$tmp/out")"
fi

# A suppression names its check and gives a reason, on the line or the line before.
new_workspace
printf '%s\n' "${INTEGER_DIVISION/all;/all; \/\/ NOLINT(bugprone-integer-division) test}" \
    >> "$ws/gui/src/qt_bridge.cpp"
if ! run; then
    fail "a finding suppressed with NOLINT(<check>) and a reason is refused: $(cat "$tmp/out")"
fi
new_workspace
printf '%s\n' "${INTEGER_DIVISION/    double share/    \/\/ NOLINTNEXTLINE(bugprone-integer-division) test
    double share}" >> "$ws/gui/src/qt_bridge.h"
if ! run; then
    fail "a finding suppressed with NOLINTNEXTLINE(<check>) and a reason is refused: $(cat "$tmp/out")"
fi

for comment in '// NOLINT' '// NOLINT because' '// NOLINTNEXTLINE' '// NOLINT(bugprone-integer-division)' \
    '/* NOLINT(bugprone-integer-division) */' '// NOLINT(bugprone-*) test' '// NOLINT(*) test' \
    '// NOLINTBEGIN(bugprone-integer-division) test' '// NOLINTEND(bugprone-integer-division) test' \
    '// NOLINT(bugprone-integer-division) test NOLINT' '// NOLINTNEXTLINE(bugprone-integer-division) a NOLINTEND'; do
    for file in qt_bridge.cpp qt_bridge.h; do
        new_workspace
        printf '%s\n' "$comment" >> "$ws/gui/src/$file"
        if run; then
            fail "the comment «$comment» in $file passes"
        elif ! grep -qF "suppressed only locally, by check and with a reason" "$tmp/out"; then
            fail "the comment «$comment» in $file is not refused with its rule: $(cat "$tmp/out")"
        fi
    done
done

# Nothing makes clang-tidy treat the files as system headers or switches compiler warnings off.
for directive in '#pragma clang system_header' '#  pragma GCC system_header' \
    '#pragma clang diagnostic ignored "-Wall"' '#pragma GCC diagnostic ignored "-Wextra"' \
    '# 3 "src/qt_bridge.cpp" 3' '#line 3 "src/qt_bridge.cpp"' '_Pragma("clang system_header")'; do
    for file in qt_bridge.cpp qt_bridge.h; do
        new_workspace
        printf '%s\n' "$directive" >> "$ws/gui/src/$file"
        if run; then
            fail "the directive «$directive» in $file passes"
        elif ! grep -qF "no system_header or diagnostic pragma and no line marker" "$tmp/out"; then
            fail "the directive «$directive» in $file is not refused with its rule: $(cat "$tmp/out")"
        fi
    done
done

# `just verify` runs the check on the database of clippy's test-harness build, after clazy.
recipe="$(just --justfile "$here/../justfile" --show _clippy)"
for part in 'set -euo pipefail' \
    '--features kestic-gui/test-harness --message-format=json-render-diagnostics -- -D warnings' \
    '} > "$messages"' 'scripts/clazy.sh - < "$messages"' 'scripts/clang-tidy.sh - < "$messages"'; do
    if ! grep -qF -- "$part" <<< "$recipe"; then
        fail "the _clippy recipe lacks «$part»"
    fi
done

# Cargo's messages name the OUT_DIR of kestic-gui's build script, which holds the database.
new_workspace
printf '%s\n' "$INTEGER_DIVISION" >> "$ws/gui/src/qt_bridge.cpp"
database "$out_dir/compile_commands.json" qt_bridge.cpp smoke_a.cpp
messages="$(jq -nc --arg out "$out_dir" '{reason: "build-script-executed",
    package_id: "path+file:///ws/gui#kestic-gui@0.0.0", out_dir: $out}')"
messages+=$'\n{"reason":"build-finished","success":true}'
if printf '%s\n' "$messages" | "$check" --root "$ws" - > "$tmp/out" 2>&1; then
    fail "the database from Cargo's messages is not checked"
elif ! grep -qF "gui/src/qt_bridge.cpp:11:" "$tmp/out"; then
    fail "the finding from Cargo's database is not named: $(cat "$tmp/out")"
fi
if printf '{"reason":"build-finished","success":true}\n' | "$check" --root "$ws" - > "$tmp/out" 2>&1; then
    fail "Cargo's messages without kestic-gui's build script pass"
fi

if [[ "$failures" -ne 0 ]]; then
    echo "$failures check(s) of clang-tidy.sh failed" >&2
    exit 1
fi
echo "clang-tidy.sh: all checks passed"
