#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

"""Generate a static HTML gallery (and optional advisory diff) for GUI smoke screenshots."""

from __future__ import annotations

import argparse
import concurrent.futures
import html
import json
import os
import pathlib
import re
import shutil
import struct
import sys
import time
import zlib
from dataclasses import dataclass, field

try:
    from PIL import Image, ImageChops

    HAS_PIL = True
except ImportError:
    HAS_PIL = False

# 256-byte lookup table used by bytes.translate() to dim unchanged rows in C.
_DIM_TABLE = bytes(i >> 2 for i in range(256))
_MAGENTA_PX = b"\xff\x00\x80\xff"


def _paeth(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa = abs(p - a)
    pb = abs(p - b)
    pc = abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def _read_ihdr(data: bytes) -> tuple[int, int, int, int, int]:
    if len(data) < 29 or data[:8] != b"\x89PNG\r\n\x1a\n" or data[12:16] != b"IHDR":
        raise ValueError("not a valid PNG")
    w, h, bit_depth, color_type, _comp, _filt, interlace = struct.unpack(
        ">IIBBBBB", data[16:29]
    )
    return w, h, bit_depth, color_type, interlace


def decode_png_rgba(path: pathlib.Path) -> tuple[int, int, bytearray]:
    """Decode an 8-bit non-interlaced PNG into (width, height, RGBA bytearray)."""
    data = path.read_bytes()
    w, h, bit_depth, color_type, interlace = _read_ihdr(data)
    if bit_depth != 8:
        raise ValueError(f"{path}: unsupported bit depth {bit_depth}")
    if interlace != 0:
        raise ValueError(f"{path}: interlaced PNGs are not pixel-diffed")

    pos = 8
    idat = bytearray()
    palette: bytes = b""
    while pos + 12 <= len(data):
        length = struct.unpack(">I", data[pos : pos + 4])[0]
        ctype = data[pos + 4 : pos + 8]
        cdata = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if ctype == b"IDAT":
            idat.extend(cdata)
        elif ctype == b"PLTE":
            palette = cdata
        elif ctype == b"IEND":
            break

    bpp_map = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}
    if color_type not in bpp_map:
        raise ValueError(f"{path}: unsupported color type {color_type}")
    bpp = bpp_map[color_type]
    stride = w * bpp
    raw = zlib.decompress(bytes(idat))

    unfiltered = bytearray(h * stride)
    in_pos = 0
    for y in range(h):
        ftype = raw[in_pos]
        in_pos += 1
        row_start = y * stride
        if ftype == 0:
            unfiltered[row_start : row_start + stride] = raw[in_pos : in_pos + stride]
        elif ftype == 1:
            for i in range(stride):
                a = unfiltered[row_start + i - bpp] if i >= bpp else 0
                unfiltered[row_start + i] = (raw[in_pos + i] + a) & 0xFF
        elif ftype == 2:
            if y == 0:
                unfiltered[row_start : row_start + stride] = raw[in_pos : in_pos + stride]
            else:
                prev_start = (y - 1) * stride
                for i in range(stride):
                    unfiltered[row_start + i] = (
                        raw[in_pos + i] + unfiltered[prev_start + i]
                    ) & 0xFF
        elif ftype == 3:
            prev_start = (y - 1) * stride
            for i in range(stride):
                a = unfiltered[row_start + i - bpp] if i >= bpp else 0
                b = unfiltered[prev_start + i] if y > 0 else 0
                unfiltered[row_start + i] = (raw[in_pos + i] + ((a + b) >> 1)) & 0xFF
        elif ftype == 4:
            prev_start = (y - 1) * stride
            for i in range(stride):
                a = unfiltered[row_start + i - bpp] if i >= bpp else 0
                b = unfiltered[prev_start + i] if y > 0 else 0
                c = unfiltered[prev_start + i - bpp] if (y > 0 and i >= bpp) else 0
                unfiltered[row_start + i] = (raw[in_pos + i] + _paeth(a, b, c)) & 0xFF
        else:
            raise ValueError(f"{path}: unknown PNG filter {ftype}")
        in_pos += stride

    if color_type == 6:
        return w, h, unfiltered

    rgba = bytearray(w * h * 4)
    if color_type == 2:
        for idx in range(w * h):
            s = idx * 3
            d = idx * 4
            rgba[d] = unfiltered[s]
            rgba[d + 1] = unfiltered[s + 1]
            rgba[d + 2] = unfiltered[s + 2]
            rgba[d + 3] = 255
    elif color_type == 0:
        for idx in range(w * h):
            g = unfiltered[idx]
            d = idx * 4
            rgba[d] = g
            rgba[d + 1] = g
            rgba[d + 2] = g
            rgba[d + 3] = 255
    elif color_type == 4:
        for idx in range(w * h):
            s = idx * 2
            d = idx * 4
            g = unfiltered[s]
            rgba[d] = g
            rgba[d + 1] = g
            rgba[d + 2] = g
            rgba[d + 3] = unfiltered[s + 1]
    elif color_type == 3:
        for idx in range(w * h):
            pi = unfiltered[idx] * 3
            d = idx * 4
            rgba[d] = palette[pi] if pi + 2 < len(palette) else 0
            rgba[d + 1] = palette[pi + 1] if pi + 2 < len(palette) else 0
            rgba[d + 2] = palette[pi + 2] if pi + 2 < len(palette) else 0
            rgba[d + 3] = 255
    return w, h, rgba


def encode_rgba_png(path: pathlib.Path, w: int, h: int, rgba: bytes | bytearray) -> None:
    """Write an 8-bit RGBA PNG with filter type 0."""
    stride = w * 4
    raw = bytearray(h * (1 + stride))
    mv = memoryview(rgba)
    for y in range(h):
        dst = y * (1 + stride)
        raw[dst] = 0
        raw[dst + 1 : dst + 1 + stride] = mv[y * stride : (y + 1) * stride]
    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=1)

    def chunk(tag: bytes, payload: bytes) -> bytes:
        crc = zlib.crc32(tag + payload) & 0xFFFFFFFF
        return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", crc)

    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(
        b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", idat) + chunk(b"IEND", b"")
    )


def _compare_pil(
    curr_path: pathlib.Path, base_path: pathlib.Path, diff_out: pathlib.Path
) -> tuple[float, int, str]:
    with Image.open(curr_path) as raw1, Image.open(base_path) as raw2:
        im1 = raw1.convert("RGBA")
        im2 = raw2.convert("RGBA")
    if im1.size != im2.size:
        mw, mh = max(im1.width, im2.width), max(im1.height, im2.height)
        c1 = Image.new("RGBA", (mw, mh), (0, 0, 0, 0))
        c2 = Image.new("RGBA", (mw, mh), (0, 0, 0, 0))
        c1.paste(im1, (0, 0))
        c2.paste(im2, (0, 0))
        diff = ImageChops.difference(c1, c2)
        mask = diff.convert("L").point(lambda v: 255 if v else 0, "L")
        dimmed = c1.point(lambda v: v >> 2)
        magenta = Image.new("RGBA", (mw, mh), (255, 0, 128, 255))
        overlay = Image.composite(magenta, dimmed, mask)
        diff_out.parent.mkdir(parents=True, exist_ok=True)
        overlay.save(diff_out, "PNG", compress_level=1)
        return 100.0, max(mw * mh, 1), f"size {im2.width}x{im2.height} -> {im1.width}x{im1.height}"

    diff = ImageChops.difference(im1, im2)
    if diff.getbbox() is None:
        return 0.0, 0, ""

    # Any non-zero channel in RGBA marks the pixel changed.
    r, g, b, a = diff.split()
    any_diff = ImageChops.lighter(ImageChops.lighter(r, g), ImageChops.lighter(b, a))
    mask = any_diff.point(lambda v: 255 if v else 0, "L")
    hist = mask.histogram()
    changed = hist[255]
    if changed == 0:
        return 0.0, 0, ""

    dimmed = im1.point(lambda v: v >> 2)
    magenta = Image.new("RGBA", im1.size, (255, 0, 128, 255))
    overlay = Image.composite(magenta, dimmed, mask)
    diff_out.parent.mkdir(parents=True, exist_ok=True)
    overlay.save(diff_out, "PNG", compress_level=1)
    total = im1.width * im1.height
    return (100.0 * changed) / total, changed, f"{changed}/{total} px"


def compare_pngs(
    curr_path: pathlib.Path, base_path: pathlib.Path, diff_out: pathlib.Path
) -> tuple[float, int, str]:
    """Compare two PNGs and write a visual diff overlay if pixels differ."""
    if curr_path.read_bytes() == base_path.read_bytes():
        return 0.0, 0, ""

    if HAS_PIL:
        try:
            return _compare_pil(curr_path, base_path, diff_out)
        except Exception:
            pass

    try:
        w1, h1, rgba1 = decode_png_rgba(curr_path)
        w2, h2, rgba2 = decode_png_rgba(base_path)
    except (ValueError, zlib.error, IndexError, struct.error) as err:
        print(f"warning: non-blocking fallback for {curr_path.name}: {err}", file=sys.stderr)
        encode_rgba_png(diff_out, 1, 1, bytes([255, 0, 128, 255]))
        return 100.0, 1, str(err)

    if (w1, h1) != (w2, h2):
        mw, mh = max(w1, w2), max(h1, h2)
        overlay = bytearray(mw * mh * 4)
        changed = 0
        for y in range(mh):
            for x in range(mw):
                di = (y * mw + x) * 4
                in1 = x < w1 and y < h1
                in2 = x < w2 and y < h2
                if in1 and in2:
                    i1 = (y * w1 + x) * 4
                    i2 = (y * w2 + x) * 4
                    if rgba1[i1 : i1 + 4] == rgba2[i2 : i2 + 4]:
                        overlay[di : di + 4] = bytes(rgba1[i1 : i1 + 4]).translate(_DIM_TABLE)
                        continue
                changed += 1
                overlay[di : di + 4] = _MAGENTA_PX
        encode_rgba_png(diff_out, mw, mh, overlay)
        return 100.0, max(changed, 1), f"size {w2}x{h2} -> {w1}x{h1}"
    if rgba1 == rgba2:
        return 0.0, 0, ""

    total = w1 * h1
    stride = w1 * 4
    changed = 0
    overlay = bytearray(len(rgba1))
    b1 = bytes(rgba1)
    b2 = bytes(rgba2)
    for y in range(h1):
        row_off = y * stride
        row_end = row_off + stride
        r1 = b1[row_off:row_end]
        r2 = b2[row_off:row_end]
        if r1 == r2:
            overlay[row_off:row_end] = r1.translate(_DIM_TABLE)
            continue
        for x in range(w1):
            px_off = row_off + x * 4
            px_end = px_off + 4
            if b1[px_off:px_end] != b2[px_off:px_end]:
                changed += 1
                overlay[px_off:px_end] = _MAGENTA_PX
            else:
                overlay[px_off:px_end] = b1[px_off:px_end].translate(_DIM_TABLE)

    if changed == 0:
        return 0.0, 0, ""

    encode_rgba_png(diff_out, w1, h1, overlay)
    pct = (100.0 * changed) / total
    return pct, changed, f"{changed}/{total} px"


def _compare_task(
    task: tuple[str, pathlib.Path, pathlib.Path, pathlib.Path],
) -> tuple[str, float, int, str]:
    name, curr_path, base_path, diff_out = task
    pct, changed, detail = compare_pngs(curr_path, base_path, diff_out)
    return name, pct, changed, detail


@dataclass
class ShotEntry:
    filename: str
    screen: str
    theme: str
    locale: str
    layout: str
    width: int
    height: int
    test_name: str
    dynamic_regions: list[str] = field(default_factory=list)
    status: str = "unchanged"  # changed | new | removed | unchanged
    delta_pct: float = 0.0
    delta_detail: str = ""
    img_rel: str = ""
    baseline_rel: str = ""
    diff_rel: str = ""


def _infer_meta_from_png(path: pathlib.Path) -> dict:
    stem = path.stem
    theme = "dark" if "-dark" in stem else "light"
    m = re.search(r"-(wide|narrow)-(en|de)(?=-|$)", stem)
    if m:
        layout, locale = m.group(1), m.group(2)
    else:
        layout = "narrow" if "-narrow" in stem else "wide"
        locale = "de" if (stem.endswith("-de") or "-de-" in stem) else "en"
    screen = re.sub(r"-(dark|light|wide|narrow|en|de)(?=-|$)", "", stem)
    try:
        w, h, _, _, _ = _read_ihdr(path.read_bytes())
    except Exception:
        w, h = 0, 0
    return {
        "screen": screen or stem,
        "theme": theme,
        "locale": locale,
        "layout": layout,
        "viewport": {"width": w, "height": h},
        "test_name": "",
        "dynamic_regions": [],
    }


def load_shot_entry(png_path: pathlib.Path, rel_img: str) -> ShotEntry:
    sidecar = png_path.with_suffix(".json")
    if sidecar.is_file():
        meta = json.loads(sidecar.read_text(encoding="utf-8"))
    else:
        meta = _infer_meta_from_png(png_path)
    vp = meta.get("viewport") or {}
    dyn = [
        r.get("name", str(r)) if isinstance(r, dict) else str(r)
        for r in (meta.get("dynamic_regions") or [])
    ]
    return ShotEntry(
        filename=png_path.name,
        screen=str(meta.get("screen") or png_path.stem),
        theme=str(meta.get("theme") or "light"),
        locale=str(meta.get("locale") or "en"),
        layout=str(meta.get("layout") or "wide"),
        width=int(vp.get("width", 0)),
        height=int(vp.get("height", 0)),
        test_name=str(meta.get("test_name") or ""),
        dynamic_regions=dyn,
        img_rel=rel_img,
    )


def build_entries(
    artifacts_dir: pathlib.Path,
    baseline_dir: pathlib.Path | None,
    timeout_seconds: float = 0.0,
) -> tuple[list[ShotEntry], bool]:
    curr_pngs = {p.name: p for p in sorted(artifacts_dir.glob("*.png"))}
    has_baseline = baseline_dir is not None and baseline_dir.is_dir()
    base_pngs = (
        {p.name: p for p in sorted(baseline_dir.glob("*.png"))} if has_baseline else {}
    )

    entries_by_name: dict[str, ShotEntry] = {}
    diffs_dir = artifacts_dir / "diffs"
    tasks: list[tuple[str, pathlib.Path, pathlib.Path, pathlib.Path]] = []

    for name, curr_path in curr_pngs.items():
        entry = load_shot_entry(curr_path, name)
        entries_by_name[name] = entry
        if has_baseline:
            if name in base_pngs:
                diff_name = f"{curr_path.stem}.diff.png"
                tasks.append((name, curr_path, base_pngs[name], diffs_dir / diff_name))
            else:
                entry.status = "new"

    if tasks:
        deadline = (time.monotonic() + timeout_seconds) if timeout_seconds > 0 else None
        results: dict[str, tuple[float, int, str]] = {}
        max_workers = min(os.cpu_count() or 1, 8, len(tasks))
        timed_out = False
        if max_workers > 1 and len(tasks) > 1:
            executor = concurrent.futures.ProcessPoolExecutor(max_workers=max_workers)
            try:
                future_to_name = {
                    executor.submit(_compare_task, t): t[0] for t in tasks
                }
                pending = set(future_to_name.keys())
                while pending:
                    rem = None
                    if deadline is not None:
                        rem = max(0.0, deadline - time.monotonic())
                        if rem <= 0.0:
                            timed_out = True
                            break
                    done, pending = concurrent.futures.wait(
                        pending,
                        timeout=rem,
                        return_when=concurrent.futures.FIRST_COMPLETED,
                    )
                    if not done and deadline is not None and time.monotonic() >= deadline:
                        timed_out = True
                        break
                    for fut in done:
                        n, pct, changed, detail = fut.result()
                        results[n] = (pct, changed, detail)
                for fut in pending:
                    fut.cancel()
            finally:
                executor.shutdown(wait=False, cancel_futures=True)
        else:
            for t in tasks:
                if deadline is not None and time.monotonic() >= deadline:
                    timed_out = True
                    break
                n, pct, changed, detail = _compare_task(t)
                results[n] = (pct, changed, detail)

        if timed_out:
            print(
                f"warning: advisory diff reached {timeout_seconds:.0f}s budget; "
                f"marking remaining {len(tasks) - len(results)} pair(s) without diff overlay",
                file=sys.stderr,
            )

        for name, curr_path, base_path, diff_out in tasks:
            entry = entries_by_name[name]
            if name in results:
                pct, changed, detail = results[name]
                if changed > 0:
                    entry.status = "changed"
                    entry.delta_pct = pct
                    entry.delta_detail = detail
                    base_copy = diffs_dir / "baseline" / name
                    base_copy.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copy2(base_path, base_copy)
                    entry.baseline_rel = f"diffs/baseline/{name}"
                    if diff_out.is_file():
                        entry.diff_rel = f"diffs/{diff_out.name}"
                else:
                    entry.status = "unchanged"
            else:
                if curr_path.read_bytes() == base_path.read_bytes():
                    entry.status = "unchanged"
                else:
                    entry.status = "changed"
                    entry.delta_pct = 0.0
                    entry.delta_detail = "timeout"

    entries = list(entries_by_name.values())
    if has_baseline:
        for name, base_path in base_pngs.items():
            if name not in curr_pngs:
                rem_copy = diffs_dir / "removed" / name
                rem_copy.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(base_path, rem_copy)
                entry = load_shot_entry(base_path, f"diffs/removed/{name}")
                entry.status = "removed"
                entries.append(entry)

    order = {"changed": 0, "new": 1, "removed": 2, "unchanged": 3}
    entries.sort(key=lambda e: (order.get(e.status, 9), -e.delta_pct, e.screen, e.filename))
    return entries, has_baseline


def write_changed_list(artifacts_dir: pathlib.Path, entries: list[ShotEntry]) -> None:
    lines: list[str] = []
    for e in entries:
        if e.status == "changed":
            if e.delta_detail == "timeout":
                lines.append(f"CHANGED (diff skipped: timeout) {e.filename}")
            else:
                fmt = f"{e.delta_pct:.2f}%" if e.delta_pct >= 0.01 else f"{e.delta_pct:.4f}%"
                lines.append(f"CHANGED {fmt} {e.filename}")
        elif e.status == "new":
            lines.append(f"NEW {e.filename}")
        elif e.status == "removed":
            lines.append(f"REMOVED {e.filename}")
    (artifacts_dir / "changed-screenshots.txt").write_text(
        ("\n".join(lines) + "\n") if lines else "", encoding="utf-8"
    )


def render_html(entries: list[ShotEntry], has_baseline: bool) -> str:
    counts = {"changed": 0, "new": 0, "removed": 0, "unchanged": 0}
    screens: dict[str, list[ShotEntry]] = {}
    for e in entries:
        counts[e.status] = counts.get(e.status, 0) + 1
        screens.setdefault(e.screen, []).append(e)

    screen_order = sorted(
        screens.keys(),
        key=lambda s: (
            min({"changed": 0, "new": 1, "removed": 2, "unchanged": 3}[x.status] for x in screens[s]),
            s,
        ),
    )

    sections_html: list[str] = []
    for screen in screen_order:
        cards_html: list[str] = []
        for e in screens[screen]:
            status_badge = ""
            if has_baseline:
                if e.status == "changed" and e.delta_detail == "timeout":
                    pct_str = " (timeout)"
                elif e.status == "changed" and e.delta_pct >= 0.01:
                    pct_str = f" ({e.delta_pct:.2f}%)"
                elif e.status == "changed":
                    pct_str = f" ({e.delta_pct:.4f}%)"
                else:
                    pct_str = ""
                status_badge = f'<span class="badge status-{e.status}">{e.status.upper()}{pct_str}</span>'
            dyn_badge = (
                f'<span class="badge dyn">dynamic: {html.escape(", ".join(e.dynamic_regions))}</span>'
                if e.dynamic_regions
                else ""
            )
            tabs_html = ""
            if e.status == "changed" and e.baseline_rel:
                tabs_html = (
                    '<div class="diff-tabs">'
                    f'<button type="button" class="tab active" data-src="{html.escape(e.img_rel)}">After</button>'
                    f'<button type="button" class="tab" data-src="{html.escape(e.baseline_rel)}">Before</button>'
                    + (
                        f'<button type="button" class="tab" data-src="{html.escape(e.diff_rel)}">Diff</button>'
                        if e.diff_rel
                        else ""
                    )
                    + "</div>"
                )
            cards_html.append(
                f'<article class="card" data-screen="{html.escape(e.screen)}" '
                f'data-theme="{html.escape(e.theme)}" data-locale="{html.escape(e.locale)}" '
                f'data-layout="{html.escape(e.layout)}" data-status="{html.escape(e.status)}">'
                f'<header class="card-head">'
                f'<span class="fname" title="{html.escape(e.test_name)}">{html.escape(e.filename)}</span>'
                f'<div class="badges">{status_badge}'
                f'<span class="badge">{html.escape(e.theme)}</span>'
                f'<span class="badge">{html.escape(e.layout)}</span>'
                f'<span class="badge">{html.escape(e.locale.upper())}</span>'
                f'<span class="badge">{e.width}×{e.height}</span>'
                f"{dyn_badge}</div>{tabs_html}</header>"
                f'<div class="img-wrap"><img loading="lazy" src="{html.escape(e.img_rel)}" '
                f'alt="{html.escape(e.filename)}" data-after="{html.escape(e.img_rel)}" '
                f'data-before="{html.escape(e.baseline_rel)}" data-diff="{html.escape(e.diff_rel)}"></div>'
                f"</article>"
            )
        sections_html.append(
            f'<section class="screen-group" data-screen="{html.escape(screen)}">'
            f'<h2>{html.escape(screen)} <span class="count">({len(screens[screen])})</span></h2>'
            f'<div class="grid">{"".join(cards_html)}</div></section>'
        )

    diff_controls = ""
    diff_summary = ""
    if has_baseline:
        diff_summary = (
            f' · <span class="status-changed">Changed: {counts["changed"]}</span>'
            f' · <span class="status-new">New: {counts["new"]}</span>'
            f' · <span class="status-removed">Removed: {counts["removed"]}</span>'
            f' · <span>Unchanged: {counts["unchanged"]}</span>'
        )
        diff_controls = (
            '<div class="btn-group" data-filter="status">'
            '<button type="button" class="active" data-val="all">All</button>'
            '<button type="button" data-val="changed">Changed</button>'
            '<button type="button" data-val="new">New</button>'
            '<button type="button" data-val="removed">Removed</button>'
            '<button type="button" data-val="unchanged">Unchanged</button>'
            "</div>"
        )

    return f"""<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Kestic Smoke Screenshot Gallery</title>
<style>
:root {{ color-scheme: light dark; --bg: #1b1e20; --fg: #eff0f1; --card: #232629; --border: #3daee9; --muted: #9aa0a6; }}
@media (prefers-color-scheme: light) {{ :root {{ --bg: #eff0f1; --fg: #232629; --card: #ffffff; --muted: #5f6368; }} }}
* {{ box-sizing: border-box; }}
body {{ margin: 0; font-family: system-ui, -apple-system, sans-serif; background: var(--bg); color: var(--fg); }}
.toolbar {{ position: sticky; top: 0; z-index: 10; background: var(--card); border-bottom: 1px solid #5554; padding: 10px 16px; display: flex; flex-wrap: wrap; gap: 10px; align-items: center; }}
.toolbar h1 {{ font-size: 16px; margin: 0 12px 0 0; }}
.summary {{ font-size: 13px; color: var(--muted); margin-right: auto; }}
input[type=search] {{ padding: 5px 10px; border-radius: 6px; border: 1px solid #6666; background: var(--bg); color: var(--fg); }}
.btn-group {{ display: inline-flex; border: 1px solid #6666; border-radius: 6px; overflow: hidden; }}
button {{ background: transparent; color: var(--fg); border: 0; padding: 5px 9px; cursor: pointer; font-size: 12px; }}
button.active {{ background: var(--border); color: #fff; font-weight: 600; }}
main {{ padding: 16px; }}
.screen-group {{ margin-bottom: 28px; }}
.screen-group h2 {{ font-size: 15px; margin: 0 0 10px; border-bottom: 1px solid #6664; padding-bottom: 4px; }}
.count {{ color: var(--muted); font-weight: normal; font-size: 13px; }}
.grid {{ display: grid; grid-template-columns: repeat(auto-fill, minmax(360px, 1fr)); gap: 12px; }}
.card {{ background: var(--card); border: 1px solid #6664; border-radius: 8px; overflow: hidden; display: flex; flex-direction: column; }}
.card-head {{ padding: 8px 10px; border-bottom: 1px solid #6663; display: flex; flex-direction: column; gap: 5px; }}
.fname {{ font-size: 12px; font-weight: 600; word-break: break-all; }}
.badges {{ display: flex; flex-wrap: wrap; gap: 4px; }}
.badge {{ font-size: 11px; padding: 1px 6px; border-radius: 4px; background: #6663; }}
.badge.dyn {{ background: #f6740033; color: #f67400; }}
.status-changed {{ background: #da445333; color: #da4453; font-weight: 600; }}
.status-new {{ background: #27ae6033; color: #27ae60; font-weight: 600; }}
.status-removed {{ background: #9b59b633; color: #9b59b6; font-weight: 600; }}
.status-unchanged {{ color: var(--muted); }}
.diff-tabs {{ display: flex; gap: 4px; }}
.diff-tabs button {{ border: 1px solid #6665; border-radius: 4px; padding: 2px 8px; }}
.img-wrap {{ overflow: auto; max-height: 520px; background: #1112; display: flex; justify-content: center; align-items: flex-start; padding: 6px; }}
.img-wrap img {{ max-width: 100%; height: auto; cursor: zoom-in; image-rendering: auto; }}
body.zoom2x .img-wrap img {{ max-width: none; width: 200%; image-rendering: pixelated; }}
.hidden {{ display: none !important; }}
.lightbox {{ position: fixed; inset: 0; background: #000c; display: none; flex-direction: column; z-index: 100; padding: 16px; }}
.lightbox.open {{ display: flex; }}
.lb-bar {{ display: flex; gap: 8px; align-items: center; color: #fff; margin-bottom: 10px; }}
.lb-body {{ flex: 1; overflow: auto; display: flex; justify-content: center; align-items: flex-start; }}
.lb-body img {{ max-width: 100%; height: auto; }}
.lb-body.zoom2x img {{ max-width: none; width: 200%; image-rendering: pixelated; }}
</style>
</head>
<body>
<div class="toolbar">
  <h1>Kestic Smoke Gallery</h1>
  <div class="summary">{len(screens)} screens · {len(entries)} screenshots{diff_summary}</div>
  <input id="q" type="search" placeholder="Filter screen or file…">
  <div class="btn-group" data-filter="theme"><button type="button" class="active" data-val="all">All</button><button type="button" data-val="light">Light</button><button type="button" data-val="dark">Dark</button></div>
  <div class="btn-group" data-filter="layout"><button type="button" class="active" data-val="all">All</button><button type="button" data-val="wide">Wide</button><button type="button" data-val="narrow">Narrow</button></div>
  <div class="btn-group" data-filter="locale"><button type="button" class="active" data-val="all">All</button><button type="button" data-val="de">DE</button><button type="button" data-val="en">EN</button></div>
  {diff_controls}
  <button id="zoomBtn" type="button" style="border:1px solid #6666;border-radius:6px">2× Zoom</button>
</div>
<main id="main">{"".join(sections_html)}</main>
<div id="lb" class="lightbox"><div class="lb-bar"><span id="lbTitle" style="margin-right:auto"></span><button id="lbZoom" type="button">2× Zoom</button><button id="lbClose" type="button">Close</button></div><div id="lbBody" class="lb-body"><img id="lbImg" alt=""></div></div>
<script>
const filters = {{ theme: 'all', layout: 'all', locale: 'all', status: 'all', q: '' }};
function applyFilters() {{
  document.querySelectorAll('.card').forEach(c => {{
    const ok = (filters.theme === 'all' || c.dataset.theme === filters.theme)
      && (filters.layout === 'all' || c.dataset.layout === filters.layout)
      && (filters.locale === 'all' || c.dataset.locale === filters.locale)
      && (filters.status === 'all' || c.dataset.status === filters.status)
      && (!filters.q || c.dataset.screen.toLowerCase().includes(filters.q) || c.querySelector('.fname').textContent.toLowerCase().includes(filters.q));
    c.classList.toggle('hidden', !ok);
  }});
  document.querySelectorAll('.screen-group').forEach(g => {{
    g.classList.toggle('hidden', g.querySelectorAll('.card:not(.hidden)').length === 0);
  }});
}}
document.querySelectorAll('.btn-group').forEach(g => {{
  const key = g.dataset.filter;
  g.querySelectorAll('button').forEach(b => b.addEventListener('click', () => {{
    g.querySelectorAll('button').forEach(x => x.classList.remove('active'));
    b.classList.add('active');
    filters[key] = b.dataset.val;
    applyFilters();
  }}));
}});
document.getElementById('q').addEventListener('input', e => {{ filters.q = e.target.value.trim().toLowerCase(); applyFilters(); }});
document.getElementById('zoomBtn').addEventListener('click', e => {{
  document.body.classList.toggle('zoom2x');
  e.target.classList.toggle('active');
}});
document.querySelectorAll('.diff-tabs').forEach(t => {{
  const img = t.closest('.card').querySelector('img');
  t.querySelectorAll('button').forEach(b => b.addEventListener('click', () => {{
    t.querySelectorAll('button').forEach(x => x.classList.remove('active'));
    b.classList.add('active');
    img.src = b.dataset.src;
  }}));
}});
const lb = document.getElementById('lb'), lbImg = document.getElementById('lbImg'), lbBody = document.getElementById('lbBody');
document.querySelectorAll('.img-wrap img').forEach(img => img.addEventListener('click', () => {{
  lbImg.src = img.src;
  document.getElementById('lbTitle').textContent = img.alt;
  lb.classList.add('open');
}}));
document.getElementById('lbZoom').addEventListener('click', e => {{ lbBody.classList.toggle('zoom2x'); e.target.classList.toggle('active'); }});
document.getElementById('lbClose').addEventListener('click', () => lb.classList.remove('open'));
document.addEventListener('keydown', e => {{ if (e.key === 'Escape') lb.classList.remove('open'); }});
</script>
</body>
</html>
"""


def main() -> int:
    parser = argparse.ArgumentParser(description="Build static HTML smoke screenshot gallery.")
    parser.add_argument("artifacts_dir", type=pathlib.Path)
    parser.add_argument("--baseline", type=pathlib.Path, default=None)
    parser.add_argument("--timeout-seconds", type=float, default=90.0)
    args = parser.parse_args()

    artifacts_dir: pathlib.Path = args.artifacts_dir
    artifacts_dir.mkdir(parents=True, exist_ok=True)
    shutil.rmtree(artifacts_dir / "diffs", ignore_errors=True)
    (artifacts_dir / "changed-screenshots.txt").unlink(missing_ok=True)
    if args.baseline is not None and not args.baseline.is_dir():
        print(
            f"warning: baseline directory does not exist, skipping diff: {args.baseline}",
            file=sys.stderr,
        )
    entries, has_baseline = build_entries(
        artifacts_dir, args.baseline, timeout_seconds=args.timeout_seconds
    )
    if has_baseline:
        write_changed_list(artifacts_dir, entries)
    html_text = render_html(entries, has_baseline)
    (artifacts_dir / "index.html").write_text(html_text, encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
