#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Unit/integration test for scripts/smoke-gallery.py (AC-M7-509-3).
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
gallery="$repo_root/scripts/smoke-gallery.py"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# Helper: write synthetic RGBA PNGs (including size mismatch and Adam7 interlaced PNG).
python3 - "$tmp" <<'PY'
import json, pathlib, struct, sys, zlib

root = pathlib.Path(sys.argv[1])
base = root / "baseline"
curr = root / "current"
base.mkdir()
curr.mkdir()

def chunk(tag: bytes, data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xffffffff)

def write_png(path: pathlib.Path, w: int, h: int, rgba: tuple[int, int, int, int], first_px=None, interlace=0):
    rows = bytearray()
    px = bytes(rgba)
    for y in range(h):
        rows.append(0)
        for x in range(w):
            rows.extend(first_px if (y == 0 and x == 0 and first_px is not None) else px)
    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, interlace)
    idat = zlib.compress(bytes(rows))
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", idat) + chunk(b"IEND", b""))

# Unchanged
write_png(base / "m1-welcome-wide-en.png", 10, 10, (20, 40, 60, 255))
write_png(curr / "m1-welcome-wide-en.png", 10, 10, (20, 40, 60, 255))
(curr / "m1-welcome-wide-en.json").write_text(json.dumps({
    "screen": "welcome", "theme": "light", "locale": "en", "layout": "wide",
    "viewport": {"width": 10, "height": 10}, "test_name": "t1", "dynamic_regions": []
}))

# Changed pixel (1/100 = 1.00%) + dynamic_regions
write_png(base / "m1-about-dark-wide-de.png", 10, 10, (20, 40, 60, 255))
write_png(curr / "m1-about-dark-wide-de.png", 10, 10, (20, 40, 60, 255), first_px=(255, 0, 0, 255))
(curr / "m1-about-dark-wide-de.json").write_text(json.dumps({
    "screen": "about", "theme": "dark", "locale": "de", "layout": "wide",
    "viewport": {"width": 10, "height": 10}, "test_name": "t2",
    "dynamic_regions": [{"name": "commit_sha"}]
}))

# Changed dimension (10x10 -> 12x12)
write_png(base / "m2-full-config-wide-en-daemon-de.png", 10, 10, (20, 40, 60, 255))
write_png(curr / "m2-full-config-wide-en-daemon-de.png", 12, 12, (20, 40, 60, 255))

# Interlaced PNG (different bytes -> non-blocking fallback, exit 0)
write_png(base / "m2-interlaced-wide-en.png", 4, 4, (10, 10, 10, 255), interlace=1)
write_png(curr / "m2-interlaced-wide-en.png", 4, 4, (20, 20, 20, 255), interlace=1)

# New
write_png(curr / "m3-overview-narrow-en.png", 8, 8, (10, 20, 30, 255))

# Removed
write_png(base / "m0-old-wide-en.png", 8, 8, (10, 20, 30, 255))
PY

# (a) Gallery generation without baseline
python3 "$gallery" "$tmp/current"
test -f "$tmp/current/index.html"
if grep -qiE 'https?://(cdn|unpkg|jsdelivr|fonts\.googleapis)' "$tmp/current/index.html"; then
    echo "FAIL: index.html must have zero external CDN references" >&2
    exit 1
fi
grep -q 'welcome' "$tmp/current/index.html"
grep -q '2×' "$tmp/current/index.html"
grep -q 'dynamic: commit_sha' "$tmp/current/index.html"

# (b), (c) Comparison mode against baseline: non-blocking exit 0, diff overlays, order, HTML
python3 "$gallery" "$tmp/current" --baseline "$tmp/baseline"
test -f "$tmp/current/changed-screenshots.txt"
test -f "$tmp/current/diffs/m1-about-dark-wide-de.diff.png"
test -f "$tmp/current/diffs/m2-full-config-wide-en-daemon-de.diff.png"
head -c 8 "$tmp/current/diffs/m1-about-dark-wide-de.diff.png" | grep -q $'\x89PNG'
head -c 8 "$tmp/current/diffs/m2-full-config-wide-en-daemon-de.diff.png" | grep -q $'\x89PNG'

python3 - "$tmp/current/changed-screenshots.txt" "$tmp/current/index.html" <<'PY'
import pathlib, sys

txt = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8").splitlines()
assert any("CHANGED 1.00% m1-about-dark-wide-de.png" == l for l in txt), txt
assert any("CHANGED 100.00% m2-full-config-wide-en-daemon-de.png" == l for l in txt), txt
assert any("NEW m3-overview-narrow-en.png" == l for l in txt), txt
assert any("REMOVED m0-old-wide-en.png" == l for l in txt), txt
assert not any("m1-welcome-wide-en.png" in l for l in txt), txt
# Verify sort order: CHANGED before NEW before REMOVED
kinds = [l.split()[0] for l in txt]
assert kinds.index("CHANGED") < kinds.index("NEW") < kinds.index("REMOVED"), kinds

html = pathlib.Path(sys.argv[2]).read_text(encoding="utf-8")
for needle in ["Changed: 3", "New: 1", "Removed: 1", "Unchanged: 1", "Before", "After", "Diff", "diffs/m2-full-config-wide-en-daemon-de.diff.png", "dynamic: commit_sha"]:
    assert needle in html, f"missing {needle!r} in index.html"
# Verify screen section order in HTML: changed before new before removed before unchanged
p_changed = html.index('data-status="changed"')
p_new = html.index('data-status="new"')
p_removed = html.index('data-status="removed"')
p_unchanged = html.index('data-status="unchanged"')
assert p_changed < p_new < p_removed < p_unchanged, (p_changed, p_new, p_removed, p_unchanged)
# Verify multi-suffix locale inference on m2-full-config-wide-en-daemon-de.png
assert 'data-locale="en"' in html.split('m2-full-config-wide-en-daemon-de.png')[0].rsplit('<article', 1)[1]
PY

# Verify --timeout-seconds marks remaining changed PNGs cleanly with exit 0
python3 "$gallery" "$tmp/current" --baseline "$tmp/baseline" --timeout-seconds 0.0001
test -f "$tmp/current/changed-screenshots.txt"
test -f "$tmp/current/index.html"
grep -qE 'CHANGED ' "$tmp/current/changed-screenshots.txt"

# Re-running without --baseline cleans stale diffs/ and changed-screenshots.txt
python3 "$gallery" "$tmp/current"
test ! -e "$tmp/current/changed-screenshots.txt"
test ! -e "$tmp/current/diffs"

echo "test-smoke-gallery.sh: OK"
