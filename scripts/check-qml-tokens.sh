#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Static QML token linter for gui/src/**/*.qml (V-01..V-06 in docs/spec/ui/verfassung.md).
# Checks the workspace at $1 (default: the workspace of this script). Part of `just _static-checks`.
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
root="${1:-"$here/.."}"

python3 - "$root" <<'PY'
import pathlib
import re
import sys

root = pathlib.Path(sys.argv[1]).resolve()
gui_src = root / "gui" / "src"
if not gui_src.is_dir():
    sys.exit(0)

ALLOW_RE = re.compile(r"//\s*qml-token-allow:\s*(V-0[1-6])\s+(\S.*)")
HEX_COLOR_RE = re.compile(r"""["']#[0-9a-fA-F]{3,8}\b["']""")
NAMED_COLOR_RE = re.compile(
    r"""\b(?:color|border\.color|backgroundColor|textColor)\s*:\s*["']([a-zA-Z]+)["']"""
)
FONT_SIZE_RE = re.compile(r"\bfont\.(pixelSize|pointSize)\s*:\s*(.+)")
THEME_FONT_RHS_RE = re.compile(r"^Kirigami\.Theme\.[A-Za-z]+Font\.(pixelSize|pointSize)\b")
DISABLED_TEXT_RE = re.compile(r"\bdisabledTextColor\b")
TOOLBUTTON_RE = re.compile(r"\b(?:[A-Za-z_][A-Za-z0-9_]*\.)?ToolButton\s*\{")
RAW_TEXT_RE = re.compile(r"(?<![A-Za-z0-9_.])Text\s*\{")


def strip_comments_and_collect_allows(text: str):
    """Return (code_lines_preserving_newlines, dict[line_no -> set[rule_id]])."""
    allows: dict[int, set[str]] = {}
    out_chars: list[str] = []
    i = 0
    n = len(text)
    line = 1
    in_str: str | None = None
    in_block = False

    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""

        if in_block:
            if ch == "*" and nxt == "/":
                out_chars.append("  ")
                i += 2
                in_block = False
                continue
            if ch == "\n":
                out_chars.append("\n")
                line += 1
            else:
                out_chars.append(" ")
            i += 1
            continue

        if in_str is not None:
            out_chars.append(ch)
            if ch == "\\" and i + 1 < n:
                out_chars.append(nxt)
                if nxt == "\n":
                    line += 1
                i += 2
                continue
            if ch == in_str:
                in_str = None
            elif ch == "\n":
                line += 1
                in_str = None
            i += 1
            continue

        if ch == "/" and nxt == "*":
            out_chars.append("  ")
            i += 2
            in_block = True
            continue

        if ch == "/" and nxt == "/":
            end = text.find("\n", i)
            if end == -1:
                end = n
            comment = text[i:end]
            m = ALLOW_RE.search(comment)
            if m:
                rule_id = m.group(1)
                allows.setdefault(line, set()).add(rule_id)
                allows.setdefault(line + 1, set()).add(rule_id)
            out_chars.extend([" "] * (end - i))
            i = end
            continue

        if ch in ('"', "'"):
            in_str = ch
        elif ch == "\n":
            line += 1
        out_chars.append(ch)
        i += 1

    return "".join(out_chars).splitlines(), allows


def find_block_end(lines: list[str], start_idx: int, start_col: int) -> int:
    """Return 0-based end line index of the brace block starting at (start_idx, start_col)."""
    depth = 0
    for idx in range(start_idx, len(lines)):
        segment = lines[idx][start_col:] if idx == start_idx else lines[idx]
        for ch in segment:
            if ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
                if depth == 0:
                    return idx
    return len(lines) - 1


def is_allowed(allows: dict[int, set[str]], line_no: int, rule_id: str) -> bool:
    return rule_id in allows.get(line_no, ())


violations: list[str] = []

for qml_path in sorted(gui_src.rglob("*.qml")):
    rel = qml_path.relative_to(root).as_posix()
    raw = qml_path.read_text(encoding="utf-8")
    lines, allows = strip_comments_and_collect_allows(raw)

    for idx, line_text in enumerate(lines):
        line_no = idx + 1

        if HEX_COLOR_RE.search(line_text) and not is_allowed(allows, line_no, "V-01"):
            violations.append(f"{rel}:{line_no}: V-01 raw hex color; use Kirigami.Theme")

        m_named = NAMED_COLOR_RE.search(line_text)
        if (
            m_named
            and m_named.group(1).lower() != "transparent"
            and not is_allowed(allows, line_no, "V-02")
        ):
            violations.append(
                f"{rel}:{line_no}: V-02 named color literal '{m_named.group(1)}'; use Kirigami.Theme"
            )

        m_font = FONT_SIZE_RE.search(line_text)
        if m_font and not THEME_FONT_RHS_RE.match(m_font.group(2).strip()):
            if not is_allowed(allows, line_no, "V-03"):
                violations.append(
                    f"{rel}:{line_no}: V-03 fixed font.{m_font.group(1)}; use Kirigami.Theme.*Font or Kirigami.Heading"
                )

        if DISABLED_TEXT_RE.search(line_text) and not is_allowed(allows, line_no, "V-05"):
            violations.append(
                f"{rel}:{line_no}: V-05 disabledTextColor; use default text color with opacity or explicit allowlist"
            )

        m_tb = TOOLBUTTON_RE.search(line_text)
        if m_tb:
            end_idx = find_block_end(lines, idx, m_tb.end() - 1)
            for b_idx in range(idx, end_idx + 1):
                if re.search(r"\bcontentItem\s*:", lines[b_idx]):
                    # Only flag if this contentItem is at the ToolButton's own brace depth (1).
                    depth = 0
                    for c_idx in range(idx, b_idx + 1):
                        seg = lines[c_idx][m_tb.end() - 1:] if c_idx == idx else lines[c_idx]
                        if c_idx == b_idx:
                            col = lines[b_idx].find("contentItem")
                            seg = seg[: col - (m_tb.end() - 1 if c_idx == idx else 0)]
                        depth += seg.count("{") - seg.count("}")
                    if depth == 1 and not is_allowed(allows, b_idx + 1, "V-04"):
                        violations.append(
                            f"{rel}:{b_idx + 1}: V-04 ToolButton with custom contentItem; use text/icon.name/display"
                        )

        m_txt = RAW_TEXT_RE.search(line_text)
        if m_txt:
            end_idx = find_block_end(lines, idx, m_txt.end() - 1)
            block_text = "\n".join(lines[idx : end_idx + 1])
            if not re.search(r"\btextFormat\s*:\s*Text\.PlainText\b", block_text):
                if not is_allowed(allows, line_no, "V-06"):
                    violations.append(
                        f"{rel}:{line_no}: V-06 raw Text without textFormat: Text.PlainText"
                    )

if violations:
    for v in violations:
        print(v, file=sys.stderr)
    sys.exit(1)
PY
