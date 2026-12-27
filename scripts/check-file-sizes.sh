#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Checks the size limit of NFR-12: no `.rs`, `.qml` or `.cpp` file below the `src/` or `tests/`
# directory of a workspace crate has more than 1500 lines. Counts lines identically to Rust's
# `str::lines().count()` (including a final line without a trailing newline). Checks the workspace
# at $1 (default: the workspace of this script). Part of `just _static-checks`.
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
root="${1:-"$here/.."}"
limit=1500

cd -- "$root"
dirs=()
for crate in build-stamp core i18n pdeathsig daemon gui test-support; do
    for sub in src tests; do
        if [ -d "$crate/$sub" ]; then
            dirs+=("$crate/$sub")
        fi
    done
done

oversized=0
if [ "${#dirs[@]}" -gt 0 ]; then
    while IFS= read -r -d '' f; do
        lines=$(awk 'END { print NR }' "$f")
        if [ "$lines" -gt "$limit" ]; then
            echo "ERROR: $f has $lines lines (limit $limit, NFR-12)" >&2
            oversized=1
        fi
    done < <(find "${dirs[@]}" -type f \
        \( -name '*.rs' -o -name '*.qml' -o -name '*.cpp' \) -print0 | sort -z)
fi
exit "$oversized"
