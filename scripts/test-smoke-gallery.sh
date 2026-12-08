#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Unit/integration test for scripts/smoke-gallery.py (AC-M7-509-3).
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
gallery="$repo_root/scripts/smoke-gallery.py"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# Helper: write a minimal valid RGBA PNG (width x height) with a single solid color,
# optionally with one modified pixel at (0, 0).
make_pngs() {
    python3 - "$tmp" <<'PY'
import json, pathlib, struct, sys, zlib

root = pathlib.Path(sys.argv[1])
base = root / "baseline"
curr = root / "current"
base.mkdir()
curr.mkdir()

def write_png(path: pathlib.Path, w: int, h: int, rgba: tuple[int, int, int, int], first_px=None):
    rows = bytearray()
    px = bytes(rgba)
    for y in range(h):
        rows.append(0)  # filter None
        for x in range(w):
            if y == 0 and x == 0 and first_px is not None:
                rows.extend(first_px)
            else:
                rows.extend(px)
    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(rows))
    def chunk(tag: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xffffffff)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", idat) + chunk(b"IEND", b""))

# Unchanged
write_png(base / "m1-welcome-wide-en.png", 10, 10, (20, 40, 60, 255))
write_png(curr / "m1-welcome-wide-en.png", 10, 10, (20, 40, 60, 255))
(curr / "m1-welcome-wide-en.json").write_text(json.dumps({
    "screen": "welcome", "theme": "light", "locale": "en", "layout": "wide",
    "viewport": {"width": 10, "height": 10}, "test_name": "t1", "dynamic_regions": []
}))

# Changed (1 out of 100 pixels = 1.0%)
write_png(base / "m1-welcome-dark-wide-de.png", 10, 10, (20, 40, 60, 255))
write_png(curr / "m1-welcome-dark-wide-de.png", 10, 10, (20, 40, 60, 255), first_px=(255, 0, 0, 255))
(curr / "m1-welcome-dark-wide-de.json").write_text(json.dumps({
    "screen": "welcome", "theme": "dark", "locale": "de", "layout": "wide",
    "viewport": {"width": 10, "height": 10}, "test_name": "t2", "dynamic_regions": []
}))

# New
write_png(curr / "m3-overview-narrow-en.png", 8, 8, (10, 20, 30, 255))

# Removed
write_png(base / "m0-old-wide-en.png", 8, 8, (10, 20, 30, 255))
PY
}

make_pngs

# (a) Gallery generation without baseline
python3 "$gallery" "$tmp/current"
test -f "$tmp/current/index.html"
if grep -qiE 'https?://(cdn|unpkg|jsdelivr|fonts\.googleapis)' "$tmp/current/index.html"; then
    echo "FAIL: index.html must have zero external CDN references" >&2
    exit 1
fi
grep -q 'welcome' "$tmp/current/index.html"
grep -q '2×' "$tmp/current/index.html"

# (b), (c) Comparison mode against baseline: non-blocking exit 0, diff overlay, changed-screenshots.txt
python3 "$gallery" "$tmp/current" --baseline "$tmp/baseline"
test -f "$tmp/current/changed-screenshots.txt"
grep -q 'CHANGED 1\.00% m1-welcome-dark-wide-de\.png' "$tmp/current/changed-screenshots.txt"
grep -q 'NEW m3-overview-narrow-en\.png' "$tmp/current/changed-screenshots.txt"
grep -q 'REMOVED m0-old-wide-en\.png' "$tmp/current/changed-screenshots.txt"
if grep -q 'm1-welcome-wide-en\.png' "$tmp/current/changed-screenshots.txt"; then
    echo "FAIL: unchanged screenshot should not be in changed-screenshots.txt" >&2
    exit 1
fi
test -f "$tmp/current/diffs/m1-welcome-dark-wide-de.diff.png"
head -c 8 "$tmp/current/diffs/m1-welcome-dark-wide-de.diff.png" | grep -q $'\x89PNG'

echo "test-smoke-gallery.sh: OK"
