#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Tests clazy.sh on a temp workspace with a small gui/src/ against the system's Qt headers: clean
# code passes; a finding of a default check in a source, one in a header of gui/src/ (also through
# cxx-qt's header copies and in subfolders) and one of a manual check in qt_bridge.cpp fail and are
# named; qt_bridge.cpp or another source missing from the database fails; a local
# `// clazy:exclude=` with a reason passes, a file-wide skip or one without a reason fails; the
# database is found through Cargo's messages; the `_clippy` recipe runs the check. Part of
# `just _static-checks`.
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
check="$here/clazy.sh"

failures=0
fail() {
    echo "FAIL: $1" >&2
    failures=$((failures + 1))
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
ws="$tmp/ws"
copies="$tmp/out_dir/cxxqtbuild/include/kestic-gui"
qt="$(qmake6 -query QT_INSTALL_HEADERS)"

CLEAN_LOOP='#include <QList>
int total(const QList<int>& values) {
    int sum = 0;
    for (int v : values) {
        sum += v;
    }
    return sum;
}'
# range-loop-detach (level1): a range-for over a temporary QList.
DETACHING_LOOP='#include <QList>
QList<int> values();
int total() {
    int sum = 0;
    for (int v : values()) {
        sum += v;
    }
    return sum;
}'
# old-style-connect (manual check): SIGNAL/SLOT strings.
OLD_CONNECT='#include <QObject>
void wire(QObject* a, QObject* b) {
    QObject::connect(a, SIGNAL(destroyed()), b, SLOT(deleteLater()));
}'

# A fresh workspace: qt_bridge.cpp, smoke_a.cpp including smoke_a.h, all clean.
new_workspace() {
    rm -rf "$ws"
    mkdir -p "$ws/gui/src"
    printf '%s\n' "$CLEAN_LOOP" > "$ws/gui/src/qt_bridge.cpp"
    printf '#pragma once\n%s\n' "${CLEAN_LOOP/total/total_in_header}" > "$ws/gui/src/smoke_a.h"
    printf '#include "src/smoke_a.h"\n' > "$ws/gui/src/smoke_a.cpp"
}

# Writes the database $1 with an entry for each of the remaining arguments (files of gui/src/).
database() {
    local out="$1"
    shift
    local entries=()
    local file
    for file in "$@"; do
        entries+=("$(jq -n --arg dir "$ws/gui" --arg rel "$file" --arg qt "$qt" --arg copies "$copies" \
            '{directory: $dir, file: ($dir + "/src/" + $rel), arguments: ["c++", "-std=c++17", "-fPIC",
              "-Werror", "-I", $qt, "-I", ($qt + "/QtCore"), "-I", $copies, "-c", ("src/" + $rel)]}')")
    done
    printf '%s\n' "${entries[@]}" | jq -s . > "$out"
    # Like cxx-qt, the build includes `src/X.h` from copies of the headers in its OUT_DIR.
    rm -rf "$copies"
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
fi

new_workspace
printf '%s\n' "$DETACHING_LOOP" > "$ws/gui/src/smoke_a.cpp"
if run; then
    fail "a range-loop-detach finding in smoke_a.cpp passes"
elif ! grep -qE 'gui/src/smoke_a\.cpp:5:.*clazy-range-loop-detach' "$tmp/out"; then
    fail "a finding in smoke_a.cpp is not named: $(cat "$tmp/out")"
fi

new_workspace
printf '#pragma once\n%s\n' "$DETACHING_LOOP" > "$ws/gui/src/smoke_a.h"
if run; then
    fail "a finding in the header smoke_a.h passes"
elif ! grep -qE 'gui/src/smoke_a\.h:6:.*clazy-range-loop-detach' "$tmp/out"; then
    fail "a finding in smoke_a.h is not named: $(cat "$tmp/out")"
fi

# A header included next to its source resolves in gui/src/ itself, not through the copies.
new_workspace
printf '#pragma once\n%s\n' "$DETACHING_LOOP" > "$ws/gui/src/smoke_b.h"
printf '#include "smoke_b.h"\n' > "$ws/gui/src/qt_bridge.cpp"
if run; then
    fail "a finding in the header smoke_b.h, included from gui/src/, passes"
elif ! grep -qE 'gui/src/smoke_b\.h:6:.*clazy-range-loop-detach' "$tmp/out"; then
    fail "a finding in smoke_b.h is not named: $(cat "$tmp/out")"
fi

new_workspace
printf '%s\n' "$OLD_CONNECT" > "$ws/gui/src/qt_bridge.cpp"
if run; then
    fail "an old-style-connect finding in qt_bridge.cpp passes"
elif ! grep -qE 'gui/src/qt_bridge\.cpp:3:.*clazy-old-style-connect' "$tmp/out"; then
    fail "a finding in qt_bridge.cpp is not named: $(cat "$tmp/out")"
fi

new_workspace
printf '%s\n' "${DETACHING_LOOP/for (int v : values()) \{/for (int v : values()) \{ \/\/ clazy:exclude=range-loop-detach test}" \
    > "$ws/gui/src/smoke_a.cpp"
if ! run; then
    fail "a finding excluded with clazy:exclude is refused: $(cat "$tmp/out")"
fi

new_workspace
database "$tmp/db.json" smoke_a.cpp
if "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "a database without qt_bridge.cpp passes"
elif ! grep -qF "not in the compilation database: gui/src/qt_bridge.cpp" "$tmp/out"; then
    fail "the missing qt_bridge.cpp is not named: $(cat "$tmp/out")"
fi

new_workspace
printf '%s\n' "$DETACHING_LOOP" > "$ws/gui/src/smoke_b.cpp"
if run; then
    fail "a .cpp of gui/src/ that is not in the database passes"
elif ! grep -qF "not in the compilation database: gui/src/smoke_b.cpp" "$tmp/out"; then
    fail "the missing smoke_b.cpp is not named: $(cat "$tmp/out")"
fi

# Sources and headers in subfolders and with other extensions count as well.
new_workspace
mkdir "$ws/gui/src/sub"
printf '%s\n' "$DETACHING_LOOP" > "$ws/gui/src/sub/extra.cc"
database "$tmp/db.json" qt_bridge.cpp smoke_a.cpp sub/extra.cc
if "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "a finding in gui/src/sub/extra.cc passes"
elif ! grep -qE 'gui/src/sub/extra\.cc:5:.*clazy-range-loop-detach' "$tmp/out"; then
    fail "a finding in gui/src/sub/extra.cc is not named: $(cat "$tmp/out")"
fi
if run; then
    fail "gui/src/sub/extra.cc missing from the database passes"
elif ! grep -qF "not in the compilation database: gui/src/sub/extra.cc" "$tmp/out"; then
    fail "the missing gui/src/sub/extra.cc is not named: $(cat "$tmp/out")"
fi

new_workspace
mkdir "$ws/gui/src/sub"
printf '#pragma once\n%s\n' "$DETACHING_LOOP" > "$ws/gui/src/sub/b.hpp"
printf '#include "src/sub/b.hpp"\n' > "$ws/gui/src/qt_bridge.cpp"
if run; then
    fail "a finding in the header gui/src/sub/b.hpp passes"
elif ! grep -qE 'gui/src/sub/b\.hpp:6:.*clazy-range-loop-detach' "$tmp/out"; then
    fail "a finding in gui/src/sub/b.hpp is not named: $(cat "$tmp/out")"
fi

# Exclusions stay local and carry a reason.
for comment in '// clazy:skip' '// clazy:excludeall=range-loop-detach because' \
    '// clazy:exclude=range-loop-detach' '/* clazy:exclude=range-loop-detach */'; do
    new_workspace
    printf '%s\n%s\n' "$comment" "$CLEAN_LOOP" > "$ws/gui/src/smoke_a.cpp"
    if run; then
        fail "the comment «$comment» passes"
    elif ! grep -qF "excluded only locally and with a reason" "$tmp/out"; then
        fail "the comment «$comment» is not refused with its rule: $(cat "$tmp/out")"
    fi
done

# `just verify` runs the check on the database of clippy's test-harness build, and a failing
# clippy still fails the recipe.
recipe="$(just --justfile "$here/../justfile" --show _clippy)"
for part in 'set -euo pipefail' \
    '--features kestic-gui/test-harness --message-format=json-render-diagnostics -- -D warnings' \
    '} > "$messages"' 'scripts/clazy.sh - < "$messages"'; do
    if ! grep -qF -- "$part" <<< "$recipe"; then
        fail "the _clippy recipe lacks «$part»"
    fi
done

# Cargo's messages name the OUT_DIR of kestic-gui's build script, which holds the database.
new_workspace
printf '%s\n' "$DETACHING_LOOP" > "$ws/gui/src/smoke_a.cpp"
mkdir -p "$tmp/out_dir"
database "$tmp/out_dir/compile_commands.json" qt_bridge.cpp smoke_a.cpp
messages="$(jq -nc --arg out "$tmp/out_dir" '{reason: "build-script-executed",
    package_id: "path+file:///ws/gui#kestic-gui@0.0.0", out_dir: $out}')"
messages+=$'\n{"reason":"build-finished","success":true}'
if printf '%s\n' "$messages" | "$check" --root "$ws" - > "$tmp/out" 2>&1; then
    fail "the database from Cargo's messages is not checked"
elif ! grep -qF "gui/src/smoke_a.cpp:5:" "$tmp/out"; then
    fail "the finding from Cargo's database is not named: $(cat "$tmp/out")"
fi
if printf '{"reason":"build-finished","success":true}\n' | "$check" --root "$ws" - > "$tmp/out" 2>&1; then
    fail "Cargo's messages without kestic-gui's build script pass"
elif ! grep -qF "clazy: no single build script run of kestic-gui in Cargo's messages" "$tmp/out"; then
    fail "missing build script is not named: $(cat "$tmp/out")"
fi

# Smoke manifest.txt checks: comment/whitespace handling, missing-from-manifest, missing-from-db.
new_workspace
mkdir -p "$ws/gui/src/smoke"
printf '%s\n' "$CLEAN_LOOP" > "$ws/gui/src/smoke/smoke_x.cpp"
database "$tmp/db.json" qt_bridge.cpp smoke_a.cpp smoke/smoke_x.cpp
if "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "smoke/*.cpp without manifest.txt passes"
elif ! grep -qF "clazy: gui/src/smoke/smoke_x.cpp exists but gui/src/smoke/manifest.txt is missing" "$tmp/out"; then
    fail "missing manifest.txt for smoke/*.cpp is not named: $(cat "$tmp/out")"
fi
printf '# src/smoke/removed.cpp\n  src/smoke/smoke_x.cpp  \n' > "$ws/gui/src/smoke/manifest.txt"
if ! "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "valid manifest.txt with comment and whitespace fails: $(cat "$tmp/out")"
fi
printf '#pragma once\n' > "$ws/gui/src/smoke/smoke_unlisted.h"
if "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "unlisted gui/src/smoke/smoke_unlisted.h passes"
elif ! grep -qF "gui/src/smoke/smoke_unlisted.h is missing from gui/src/smoke/manifest.txt" "$tmp/out"; then
    fail "missing header smoke_unlisted.h is not named: $(cat "$tmp/out")"
fi
printf 'src/smoke/smoke_unlisted.h\n' >> "$ws/gui/src/smoke/manifest.txt"
if ! "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "listed gui/src/smoke/smoke_unlisted.h fails: $(cat "$tmp/out")"
fi
printf '#pragma once\n' > "$ws/gui/src/smoke/extra.hpp"
if "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "unlisted gui/src/smoke/extra.hpp passes"
elif ! grep -qF "gui/src/smoke/extra.hpp is missing from gui/src/smoke/manifest.txt" "$tmp/out"; then
    fail "missing header extra.hpp is not named: $(cat "$tmp/out")"
fi
rm "$ws/gui/src/smoke/extra.hpp"
printf 'src/smoke/missing.h\n' >> "$ws/gui/src/smoke/manifest.txt"
if "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "manifest.txt header missing on disk passes"
elif ! grep -qF "gui/src/smoke/missing.h in manifest.txt does not exist on disk" "$tmp/out"; then
    fail "missing-on-disk header missing.h is not named: $(cat "$tmp/out")"
fi
printf 'src/smoke/smoke_x.cpp\nsmoke/smoke_unlisted.h\n' > "$ws/gui/src/smoke/manifest.txt"
if "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "manifest.txt entry without src/smoke/ prefix passes"
elif ! grep -qF "invalid path or extension in gui/src/smoke/manifest.txt" "$tmp/out"; then
    fail "missing src/smoke/ prefix not rejected by path check: $(cat "$tmp/out")"
fi
printf 'src/smoke/smoke_x.cpp\nsrc/smoke/smoke_unlisted.h\nsrc/smoke/../smoke_a.h\n' > "$ws/gui/src/smoke/manifest.txt"
if "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "manifest.txt path-traversal entry passes"
elif ! grep -qF "invalid path or extension in gui/src/smoke/manifest.txt" "$tmp/out"; then
    fail "path-traversal entry not rejected by path check: $(cat "$tmp/out")"
fi
printf 'src/smoke/smoke_x.cpp\nsrc/smoke/smoke_unlisted.h\nsrc/smoke/./smoke_unlisted.h\n' > "$ws/gui/src/smoke/manifest.txt"
if "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "manifest.txt non-canonical ./ entry passes"
elif ! grep -qF "invalid path or extension in gui/src/smoke/manifest.txt" "$tmp/out"; then
    fail "non-canonical ./ entry not rejected by path check: $(cat "$tmp/out")"
fi
printf '#pragma once\n' > "$ws/gui/src/smoke/.hidden.h"
printf 'src/smoke/smoke_x.cpp\nsrc/smoke/smoke_unlisted.h\nsrc/smoke/.hidden.h\n' > "$ws/gui/src/smoke/manifest.txt"
if "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "manifest.txt dotfile entry passes"
elif ! grep -qF "invalid path or extension in gui/src/smoke/manifest.txt" "$tmp/out"; then
    fail "dotfile entry not rejected by path check: $(cat "$tmp/out")"
fi
rm "$ws/gui/src/smoke/.hidden.h"
ln -s ../smoke_a.h "$ws/gui/src/smoke/link.h"
printf 'src/smoke/smoke_x.cpp\nsrc/smoke/smoke_unlisted.h\n' > "$ws/gui/src/smoke/manifest.txt"
if "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "unlisted symlink gui/src/smoke/link.h passes"
elif ! grep -qF "clazy: symlinks are not allowed under gui/src/smoke/" "$tmp/out"; then
    fail "unlisted symlink is not rejected by symlink check: $(cat "$tmp/out")"
fi
printf 'src/smoke/smoke_x.cpp\nsrc/smoke/smoke_unlisted.h\nsrc/smoke/link.h\n' > "$ws/gui/src/smoke/manifest.txt"
if "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "listed symlink gui/src/smoke/link.h passes"
elif ! grep -qF "clazy: symlinks are not allowed under gui/src/smoke/" "$tmp/out"; then
    fail "listed symlink is not rejected by symlink check: $(cat "$tmp/out")"
fi
rm "$ws/gui/src/smoke/link.h"
printf 'src/smoke/smoke_x.cpp\nsrc/smoke/smoke_unlisted.h\nsrc/smoke/smoke_missing.cpp\n' > "$ws/gui/src/smoke/manifest.txt"
if "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "manifest.txt entry missing from compilation database passes"
elif ! grep -qF "clazy: gui/src/smoke/smoke_missing.cpp in manifest.txt is missing from the compilation database" "$tmp/out"; then
    fail "missing-from-db entry smoke_missing.cpp is not named: $(cat "$tmp/out")"
fi
printf '# duplicate and unknown extension\nsrc/smoke/smoke_unlisted.h\nsrc/smoke/smoke_x.cpp\nsrc/smoke/smoke_x.cpp\n' > "$ws/gui/src/smoke/manifest.txt"
if "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "duplicate entry in manifest.txt passes"
elif ! grep -qF "clazy: duplicate entry in gui/src/smoke/manifest.txt: src/smoke/smoke_x.cpp" "$tmp/out"; then
    fail "duplicate entry smoke_x.cpp is not named: $(cat "$tmp/out")"
fi
printf 'src/smoke/smoke_x.cpp\nsrc/smoke/smoke_unlisted.h\nsrc/smoke/bogus.cc\n' > "$ws/gui/src/smoke/manifest.txt"
if "$check" --root "$ws" "$tmp/db.json" > "$tmp/out" 2>&1; then
    fail "unknown extension in manifest.txt passes"
elif ! grep -qF "clazy: invalid path or extension in gui/src/smoke/manifest.txt: src/smoke/bogus.cc" "$tmp/out"; then
    fail "unknown extension bogus.cc is not rejected by path check: $(cat "$tmp/out")"
fi

# Header-only smoke directory without manifest.txt must fail (including .hpp).
new_workspace
mkdir -p "$ws/gui/src/smoke"
printf '#pragma once\n' > "$ws/gui/src/smoke/only.h"
if run; then
    fail "smoke/*.h without manifest.txt passes"
elif ! grep -qF "clazy: gui/src/smoke/only.h exists but gui/src/smoke/manifest.txt is missing" "$tmp/out"; then
    fail "missing manifest.txt for smoke/*.h is not named: $(cat "$tmp/out")"
fi
new_workspace
mkdir -p "$ws/gui/src/smoke"
printf '#pragma once\n' > "$ws/gui/src/smoke/only.hpp"
if run; then
    fail "smoke/*.hpp without manifest.txt passes"
elif ! grep -qF "clazy: gui/src/smoke/only.hpp exists but gui/src/smoke/manifest.txt is missing" "$tmp/out"; then
    fail "missing manifest.txt for smoke/*.hpp is not named: $(cat "$tmp/out")"
fi

# Workspace with zero header files passes cleanly under set -euo pipefail.
new_workspace
rm -f "$ws/gui/src/smoke_a.h"
printf '%s\n' "$CLEAN_LOOP" > "$ws/gui/src/smoke_a.cpp"
if ! run; then
    fail "workspace with zero header files fails: $(cat "$tmp/out")"
fi

if [[ "$failures" -ne 0 ]]; then
    echo "$failures check(s) of clazy.sh failed" >&2
    exit 1
fi
echo "clazy.sh: all checks passed"
