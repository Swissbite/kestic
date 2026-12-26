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
QT_COLOR_HELPER_RE = re.compile(r"\bQt\.(rgba|hsla|lighter|darker)\s*\(")
NAMED_COLOR_RE = re.compile(
    r"""\b(?:color|border\.color|backgroundColor|textColor)\s*:\s*["']([a-zA-Z]+)["']"""
)
FONT_SIZE_RE = re.compile(r"\bfont\.(pixelSize|pointSize)\s*:\s*(.+)")
THEME_FONT_RHS_RE = re.compile(r"^Kirigami\.Theme\.[A-Za-z]+Font\.(pixelSize|pointSize)\b")
DISABLED_TEXT_RE = re.compile(r"\bdisabledTextColor\b")
BUTTON_RE = re.compile(
    r"(?<![A-Za-z0-9_.])(?:[A-Za-z_][A-Za-z0-9_]*\.)*(ToolButton|Button)(?=\s*(?:\{|$))"
)
RAW_TEXT_RE = re.compile(
    r"(?<![A-Za-z0-9_.])(?:[A-Za-z_][A-Za-z0-9_]*\.)*Text(?=\s*(?:\{|$))"
)
LABEL_RE = re.compile(r"(?<![A-Za-z0-9_.])(?:[A-Za-z_][A-Za-z0-9_]*\.)*Label(?=\s*(?:\{|$))")
SELECTABLE_LABEL_RE = re.compile(
    r"(?<![A-Za-z0-9_.])(?:[A-Za-z_][A-Za-z0-9_]*\.)*SelectableLabel(?=\s*(?:\{|$))"
)
HEADING_RE = re.compile(r"(?<![A-Za-z0-9_.])(?:[A-Za-z_][A-Za-z0-9_]*\.)*Heading(?=\s*(?:\{|$))")
LIST_SECTION_RE = re.compile(
    r"(?<![A-Za-z0-9_.])(?:[A-Za-z_][A-Za-z0-9_]*\.)*ListSectionHeader(?=\s*(?:\{|$))"
)
PLACEHOLDER_RE = re.compile(
    r"(?<![A-Za-z0-9_.])(?:[A-Za-z_][A-Za-z0-9_]*\.)*PlaceholderMessage(?=\s*(?:\{|$))"
)
INLINE_MSG_RE = re.compile(
    r"(?<![A-Za-z0-9_.])(?:[A-Za-z_][A-Za-z0-9_]*\.)*InlineMessage(?=\s*(?:\{|$))"
)
PROMPT_DIALOG_RE = re.compile(
    r"(?<![A-Za-z0-9_.])(?:[A-Za-z_][A-Za-z0-9_]*\.)*PromptDialog(?=\s*(?:\{|$))"
)
UNSAVED_DIALOG_RE = re.compile(
    r"(?<![A-Za-z0-9_.])(?:[A-Za-z_][A-Za-z0-9_]*\.)*UnsavedChangesDialog(?=\s*(?:\{|$))"
)
DIALOG_RE = re.compile(
    r"(?<![A-Za-z0-9_.])(?:[A-Za-z_][A-Za-z0-9_]*\.)*Dialog(?=\s*(?:\{|$))"
)
TOOLTIP_BLOCK_RE = re.compile(
    r"(?<![A-Za-z0-9_.])(?:[A-Za-z_][A-Za-z0-9_]*\.)*ToolTip(?=\s*(?:\{|$))"
)
ATTACHED_TOOLTIP_TEXT_RE = re.compile(
    r"(?<![A-Za-z0-9_.])(?:[A-Za-z_][A-Za-z0-9_]*\.)*ToolTip\.text\s*:"
)
DEPTH1_PROP_RE = re.compile(r"^\s*(text|title|subtitle|explanation|textFormat|contentItem)\s*:\s*(.*)$")
HEADER_OR_PROP_RE = re.compile(
    r"^\s*(?:readonly\s+property\b|default\s+property\b|required\s+property\b|"
    r"required\s+[A-Za-z_][A-Za-z0-9_.]*\b|"
    r"async\s+function\b|"
    r"(?:property|signal|function|component)\b(?!\s*\.)|"
    r"[A-Za-z_][A-Za-z0-9_.]*\s+on\s+[A-Za-z_][A-Za-z0-9_.]*\s*\{|"
    r"[A-Za-z_][A-Za-z0-9_.]*\s*:|"
    r"[A-Z][A-Za-z0-9_.]*\s*\{)"
)
PLAIN_TEXT_FORMAT_RE = re.compile(r"^(?:Text|TextEdit)\.PlainText\s*;?\s*$")
STRING_QUOTES = ('"', "'", "`")


def strip_comments_and_collect_allows(text: str):
    """Return (code_lines, masked_lines, dict[line_no -> set[rule_id]])."""
    allows: dict[int, set[str]] = {}
    out_chars: list[str] = []
    masked_chars: list[str] = []
    i = 0
    n = len(text)
    line = 1
    in_str: list[str] = []
    tmpl_brace_depth: list[int] = []
    in_block = False
    regex_allowed = True
    paren_is_cond: list[bool] = []
    brace_is_expr: list[bool] = []
    last_ident = ""
    last_was_dot = False
    last_was_stmt_hdr = True
    pending_fn_stack: list[tuple[bool, int]] = []
    label_or_case = False
    case_expr_stack: list[tuple[int, int]] = []
    stmt_ends_on_nl = 0
    ternary_stack: list[int] = [0]

    REGEX_KEYWORDS = frozenset(
        (
            "return",
            "typeof",
            "void",
            "delete",
            "in",
            "case",
            "throw",
            "new",
            "else",
            "do",
            "yield",
            "await",
            "break",
            "continue",
            "debugger",
        )
    )
    COND_KEYWORDS = frozenset(("if", "while", "for", "with", "catch"))
    STMT_HDR_KEYWORDS = frozenset(("else", "try", "finally", "do"))

    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""

        if in_block:
            if ch == "*" and nxt == "/":
                out_chars.extend([" ", " "])
                masked_chars.extend([" ", " "])
                i += 2
                in_block = False
                continue
            if ch == "\n":
                out_chars.append("\n")
                masked_chars.append("\n")
                line += 1
            else:
                out_chars.append(" ")
                masked_chars.append(" ")
            i += 1
            continue

        cur_str = in_str[-1] if in_str and (in_str[-1] != "`" or tmpl_brace_depth[-1] == 0) else None
        if cur_str is not None:
            # Mask nested template backticks/braces (`${"`"}` / `${`}`}`) so flat downstream scanners stay in sync.
            out_chars.append(" " if (ch in "{}`" and len(in_str) > 1) else ch)
            if ch == "\\" and i + 1 < n:
                out_chars.append(nxt)
                if nxt == "\n":
                    masked_chars.extend([" ", "\n"])
                    line += 1
                else:
                    masked_chars.extend([" ", " "])
                i += 2
                continue
            if cur_str == "`" and ch == "$" and nxt == "{":
                out_chars.append("{")
                masked_chars.extend([" ", "{"])
                tmpl_brace_depth[-1] = 1
                brace_is_expr.append(False)
                ternary_stack.append(0)
                regex_allowed = True
                last_was_stmt_hdr = False
                last_ident = ""
                last_was_dot = False
                i += 2
                continue
            masked_chars.append("\n" if ch == "\n" else " ")
            if ch == cur_str:
                in_str.pop()
                if cur_str == "`":
                    tmpl_brace_depth.pop()
                regex_allowed = False
                last_was_stmt_hdr = False
                last_ident = ""
                last_was_dot = False
            elif ch == "\n":
                line += 1
                if cur_str != "`":
                    in_str.pop()
                    regex_allowed = False
                    last_was_stmt_hdr = False
            i += 1
            continue

        if ch == "/" and nxt == "*":
            out_chars.extend([" ", " "])
            masked_chars.extend([" ", " "])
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
            masked_chars.extend([" "] * (end - i))
            i = end
            continue

        if ch == "/" and nxt not in ("/", "*") and regex_allowed:
            out_chars.append("/")
            masked_chars.append("/")
            i += 1
            in_cc = False
            while i < n and text[i] != "\n":
                rc = text[i]
                if rc == "\\" and i + 1 < n and text[i + 1] != "\n":
                    out_chars.extend([" ", " "])
                    masked_chars.extend([" ", " "])
                    i += 2
                    continue
                if rc == "[" and not in_cc:
                    in_cc = True
                elif rc == "]" and in_cc:
                    in_cc = False
                elif rc == "/" and not in_cc:
                    out_chars.append("/")
                    masked_chars.append("/")
                    i += 1
                    break
                out_chars.append(" ")
                masked_chars.append(" ")
                i += 1
            regex_allowed = False
            last_ident = ""
            last_was_dot = False
            continue

        in_tmpl_expr = bool(tmpl_brace_depth and tmpl_brace_depth[-1] > 0)
        if in_tmpl_expr:
            if ch == "{":
                tmpl_brace_depth[-1] += 1
            elif ch == "}":
                tmpl_brace_depth[-1] -= 1

        if ch in STRING_QUOTES:
            in_str.append(ch)
            if ch == "`":
                tmpl_brace_depth.append(0)
            masked_chars.append(" ")
            out_chars.append(" " if in_tmpl_expr and ch == "`" else ch)
            i += 1
            continue

        if ch.isalpha() or ch in ("_", "$"):
            j = i + 1
            while j < n and (text[j].isalnum() or text[j] in ("_", "$")):
                j += 1
            ident = text[i:j]
            out_chars.extend(ident)
            masked_chars.extend(ident)
            if not last_was_dot and (
                ident in REGEX_KEYWORDS
                or (ident == "of" and paren_is_cond and paren_is_cond[-1] == "for")
            ):
                regex_allowed = True
            else:
                regex_allowed = False
            if not last_was_dot and ident == "async":
                label_or_case = False
                stmt_ends_on_nl = 0
            elif not last_was_dot and ident in ("function", "class") and text[j:].lstrip()[:1] != ":":
                pending_fn_stack.append((not last_was_stmt_hdr, len(paren_is_cond)))
                last_was_stmt_hdr = True
                label_or_case = False
                stmt_ends_on_nl = 0
            else:
                if not last_was_dot and ident in ("case", "default") and not (brace_is_expr and brace_is_expr[-1]):
                    case_expr_stack.append((len(paren_is_cond), len(brace_is_expr)))
                label_or_case = not last_was_dot and last_was_stmt_hdr
                last_was_stmt_hdr = not last_was_dot and ident in STMT_HDR_KEYWORDS
                if not last_was_dot and ident in ("return", "throw"):
                    stmt_ends_on_nl = 1
                elif not last_was_dot and ident in ("break", "continue"):
                    stmt_ends_on_nl = 2
                elif stmt_ends_on_nl == 2 and not last_was_dot:
                    stmt_ends_on_nl = 1
                else:
                    stmt_ends_on_nl = 0
            last_ident = "" if last_was_dot else ident
            last_was_dot = False
            i = j
            continue

        if ch.isdigit():
            j = i + 1
            while j < n and (text[j].isalnum() or text[j] in "._"):
                j += 1
            num = text[i:j]
            out_chars.extend(num)
            masked_chars.extend(num)
            regex_allowed = False
            stmt_ends_on_nl = 0
            last_ident = ""
            last_was_dot = False
            i = j
            continue

        if ch in (" ", "\t", "\r", "\n"):
            if ch == "\n":
                line += 1
                if stmt_ends_on_nl > 0:
                    regex_allowed = True
                    last_was_stmt_hdr = True
                    stmt_ends_on_nl = 0
                elif not regex_allowed:
                    last_was_stmt_hdr = True
            out_chars.append(ch)
            masked_chars.append(ch)
            i += 1
            continue

        if ch in ("+", "-") and nxt == ch:
            out_chars.extend([ch, ch])
            masked_chars.extend([ch, ch])
            regex_allowed = False
            last_ident = ""
            last_was_dot = False
            i += 2
            continue

        if ch == "=" and nxt == ">":
            out_chars.extend(["=", ">"])
            masked_chars.extend(["=", ">"])
            regex_allowed = True
            last_was_stmt_hdr = True
            last_ident = ""
            last_was_dot = False
            i += 2
            continue

        stmt_ends_on_nl = 0
        if ch == "(":
            cond_kind = "for" if last_ident == "for" else ("cond" if last_ident in COND_KEYWORDS else "")
            paren_is_cond.append(cond_kind)
            ternary_stack.append(0)
            regex_allowed = True
            last_was_stmt_hdr = False
        elif ch == ")":
            cond_kind = paren_is_cond.pop() if paren_is_cond else ""
            is_cond = bool(cond_kind)
            if len(ternary_stack) > 1:
                ternary_stack.pop()
            if pending_fn_stack and len(paren_is_cond) == pending_fn_stack[-1][1]:
                regex_allowed = False
                last_was_stmt_hdr = True
            else:
                regex_allowed = is_cond
                last_was_stmt_hdr = is_cond
        elif ch == "{":
            if pending_fn_stack and len(paren_is_cond) == pending_fn_stack[-1][1]:
                is_expr, _ = pending_fn_stack.pop()
            else:
                is_expr = regex_allowed and not last_was_stmt_hdr
            brace_is_expr.append(is_expr)
            ternary_stack.append(0)
            regex_allowed = True
            last_was_stmt_hdr = not is_expr
        elif ch == "}":
            is_expr = brace_is_expr.pop() if brace_is_expr else False
            if len(ternary_stack) > 1:
                ternary_stack.pop()
            regex_allowed = not is_expr
            last_was_stmt_hdr = not is_expr
        elif ch == ";":
            regex_allowed = True
            last_was_stmt_hdr = True
            stmt_ends_on_nl = 0
            if pending_fn_stack and len(paren_is_cond) == pending_fn_stack[-1][1]:
                pending_fn_stack.pop()
        elif ch == "?":
            if nxt == "?":
                out_chars.extend(["?", "?"])
                masked_chars.extend(["?", "?"])
                regex_allowed = True
                last_was_stmt_hdr = False
                last_ident = ""
                last_was_dot = False
                i += 2
                continue
            if nxt != ".":
                ternary_stack[-1] += 1
            regex_allowed = True
            last_was_stmt_hdr = False
        elif ch == ":":
            regex_allowed = True
            if ternary_stack[-1] > 0:
                ternary_stack[-1] -= 1
                last_was_stmt_hdr = False
            elif case_expr_stack and case_expr_stack[-1] == (len(paren_is_cond), len(brace_is_expr)):
                case_expr_stack.pop()
                last_was_stmt_hdr = True
            else:
                last_was_stmt_hdr = label_or_case
            label_or_case = False
        elif ch == "[":
            ternary_stack.append(0)
            regex_allowed = True
            last_was_stmt_hdr = False
        elif ch in "=,!|&~+-*%^<>":
            regex_allowed = True
            last_was_stmt_hdr = False
        elif ch == "]":
            if len(ternary_stack) > 1:
                ternary_stack.pop()
            regex_allowed = False
            last_was_stmt_hdr = False
        elif ch == "/":
            regex_allowed = True
            last_was_stmt_hdr = False
        else:
            last_was_stmt_hdr = False

        last_was_dot = ch == "."
        last_ident = ""
        out_chars.append(" " if in_tmpl_expr and ch in "{}" else ch)
        masked_chars.append(ch)
        i += 1

    return "".join(out_chars).split("\n"), "".join(masked_chars).split("\n"), allows


def resolve_open_brace(lines: list[str], idx: int, end_col: int) -> tuple[int, int] | None:
    """Locate the `{` opening a QML block on the same line or the next non-blank line."""
    rest = lines[idx][end_col:]
    stripped = rest.lstrip()
    if stripped.startswith("{"):
        return idx, end_col + (len(rest) - len(stripped))
    if stripped != "":
        return None
    for j in range(idx + 1, len(lines)):
        nxt = lines[j].lstrip()
        if nxt == "":
            continue
        if nxt.startswith("{"):
            return j, len(lines[j]) - len(nxt)
        return None
    return None


def brace_delta(segment: str, in_str: str | None = None) -> tuple[int, str | None]:
    """Return (net brace delta outside strings, ending string state)."""
    delta = 0
    i = 0
    n = len(segment)
    while i < n:
        ch = segment[i]
        if in_str is not None:
            if ch == "\\" and i + 1 < n:
                i += 2
                continue
            if ch == in_str:
                in_str = None
            i += 1
            continue
        if ch in STRING_QUOTES:
            in_str = ch
        elif ch == "{":
            delta += 1
        elif ch == "}":
            delta -= 1
        i += 1
    return delta, in_str


def newline_str_state(in_str: str | None, line: str) -> str | None:
    if in_str is None or in_str == "`":
        return in_str
    bs = 0
    for ch in reversed(line):
        if ch == "\\":
            bs += 1
        else:
            break
    return in_str if (bs % 2 == 1) else None


def find_block_end(lines: list[str], start_idx: int, start_col: int) -> tuple[int, int]:
    """Return (0-based end line index, 0-based column of closing `}`) for a brace block."""
    depth = 0
    in_str: str | None = None
    for idx in range(start_idx, len(lines)):
        col_offset = start_col if idx == start_idx else 0
        segment = lines[idx][col_offset:]
        i = 0
        n = len(segment)
        while i < n:
            ch = segment[i]
            if in_str is not None:
                if ch == "\\" and i + 1 < n:
                    i += 2
                    continue
                if ch == in_str:
                    in_str = None
                i += 1
                continue
            if ch in STRING_QUOTES:
                in_str = ch
            elif ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
                if depth == 0:
                    return idx, col_offset + i
            i += 1
        in_str = newline_str_state(in_str, segment)
    return len(lines) - 1, len(lines[-1])


def extract_depth1_props(
    lines: list[str],
    start_idx: int,
    start_col: int,
    end_idx: int,
    end_col: int,
    masked_lines: list[str] | None = None,
) -> list[tuple[str, int, str]]:
    """Extract (prop_name, 1-based line_no, rhs_text) at brace depth 1 of a QML block."""
    scan_lines = masked_lines if masked_lines is not None else lines
    props: list[tuple[str, int, str]] = []
    depth = 0
    in_str: str | None = None
    cur_name: str | None = None
    cur_line = 0
    cur_parts: list[str] = []
    cur_paren = 0
    cur_bracket = 0
    cur_brace = 0
    cur_in_str: str | None = None

    def update_expr_balance(text: str) -> None:
        nonlocal cur_paren, cur_bracket, cur_brace, cur_in_str
        i = 0
        while i < len(text):
            ch = text[i]
            if cur_in_str is not None:
                if ch == "\\" and i + 1 < len(text):
                    i += 2
                    continue
                if ch == cur_in_str:
                    cur_in_str = None
                i += 1
                continue
            if ch in STRING_QUOTES:
                cur_in_str = ch
            elif ch == "(":
                cur_paren += 1
            elif ch == ")":
                cur_paren -= 1
            elif ch == "[":
                cur_bracket += 1
            elif ch == "]":
                cur_bracket -= 1
            elif ch == "{":
                cur_brace += 1
            elif ch == "}":
                cur_brace -= 1
            i += 1
        cur_in_str = newline_str_state(cur_in_str, text)

    def flush() -> None:
        nonlocal cur_name, cur_parts, cur_paren, cur_bracket, cur_brace, cur_in_str
        if cur_name is not None:
            props.append((cur_name, cur_line, "\n".join(cur_parts).strip()))
            cur_name = None
            cur_parts = []
            cur_paren = 0
            cur_bracket = 0
            cur_brace = 0
            cur_in_str = None

    def split_depth1_spans(segment: str) -> list[tuple[int, int]]:
        spans: list[tuple[int, int]] = []
        seg_start = 0
        s_q: str | None = None
        p_d = 0
        b_d = 0
        c_d = 0
        i = 0
        while i < len(segment):
            ch = segment[i]
            if s_q is not None:
                if ch == "\\" and i + 1 < len(segment):
                    i += 2
                    continue
                if ch == s_q:
                    s_q = None
                i += 1
                continue
            if ch in STRING_QUOTES:
                s_q = ch
            elif ch == "(":
                p_d += 1
            elif ch == ")":
                p_d -= 1
            elif ch == "[":
                b_d += 1
            elif ch == "]":
                b_d -= 1
            elif ch == "{":
                c_d += 1
            elif ch == "}":
                c_d -= 1
                if p_d <= 0 and b_d <= 0 and c_d == 0:
                    spans.append((seg_start, i + 1))
                    seg_start = i + 1
            elif ch == ";" and p_d <= 0 and b_d <= 0 and c_d <= 0:
                spans.append((seg_start, i))
                seg_start = i + 1
            i += 1
        if seg_start < len(segment):
            spans.append((seg_start, len(segment)))
        return spans

    def process_parts(scan_seg: str, orig_seg: str, line_no: int, flush_last_if_closed: bool) -> None:
        nonlocal cur_name, cur_line, cur_parts, cur_paren, cur_bracket, cur_brace, cur_in_str
        spans = split_depth1_spans(scan_seg)
        for p_idx, (s_off, e_off) in enumerate(spans):
            part = orig_seg[s_off:e_off].strip()
            scan_part = scan_seg[s_off:e_off].strip()
            if not part:
                continue
            m = DEPTH1_PROP_RE.match(part)
            if m:
                cur_name = m.group(1)
                cur_line = line_no
                rhs = m.group(2)
                m_scan = DEPTH1_PROP_RE.match(scan_part)
                rhs_scan = m_scan.group(2) if m_scan else ""
                cur_parts = [rhs]
                cur_paren = 0
                cur_bracket = 0
                cur_brace = 0
                cur_in_str = None
                update_expr_balance(rhs_scan)
                is_last = p_idx == len(spans) - 1
                expr_open = (
                    cur_in_str is not None
                    or cur_paren > 0
                    or cur_bracket > 0
                    or cur_brace > 0
                )
                if not is_last or (flush_last_if_closed and not expr_open):
                    flush()

    def find_top_level_break(segment: str) -> tuple[int, bool] | None:
        p, br, bc, q = cur_paren, cur_bracket, cur_brace, cur_in_str
        i = 0
        while i < len(segment):
            ch = segment[i]
            if q is not None:
                if ch == "\\" and i + 1 < len(segment):
                    i += 2
                    continue
                if ch == q:
                    q = None
                i += 1
                continue
            if ch in STRING_QUOTES:
                q = ch
            elif ch == "(":
                p += 1
            elif ch == ")":
                p -= 1
            elif ch == "[":
                br += 1
            elif ch == "]":
                br -= 1
            elif ch == "{":
                bc += 1
            elif ch == "}":
                was_open = bc > 0
                bc -= 1
                if was_open and p <= 0 and br <= 0 and bc == 0:
                    return i, True
            elif ch == ";" and p <= 0 and br <= 0 and bc <= 0:
                return i, False
            i += 1
        return None

    for idx in range(start_idx, end_idx + 1):
        if idx == start_idx:
            # Advance past the opening `{` itself, slicing up to the block's exact closing `}` when single-line.
            depth = 1
            inline_scan = (
                scan_lines[idx][start_col + 1 : end_col]
                if idx == end_idx
                else scan_lines[idx][start_col + 1 :]
            )
            inline_orig = (
                lines[idx][start_col + 1 : end_col]
                if idx == end_idx
                else lines[idx][start_col + 1 :]
            )
            process_parts(inline_scan, inline_orig, idx + 1, idx == end_idx)
            d_inline, in_str = brace_delta(inline_scan, in_str)
            depth += d_inline
            in_str = newline_str_state(in_str, inline_scan)
            continue

        raw_seg = scan_lines[idx][:end_col] if idx == end_idx else scan_lines[idx]
        orig_seg = lines[idx][:end_col] if idx == end_idx else lines[idx]
        stripped = raw_seg.strip()
        if cur_name is not None:
            expr_open = (
                cur_in_str is not None
                or cur_paren > 0
                or cur_bracket > 0
                or cur_brace > 0
            )
            cur_rhs = "\n".join(cur_parts).strip()
            rhs_incomplete = cur_rhs == "" or cur_rhs.endswith(("?", ":", "+", "&&", "||"))
            is_allman_block = (
                re.match(r"^[A-Z][A-Za-z0-9_.]*$", stripped) is not None
                and resolve_open_brace(scan_lines, idx, len(raw_seg)) is not None
            )
            if in_str is None and not expr_open and not rhs_incomplete and (
                depth == 1
                and (stripped.startswith("}") or HEADER_OR_PROP_RE.match(raw_seg) or is_allman_block)
            ):
                flush()
            else:
                brk = find_top_level_break(raw_seg)
                if brk is not None:
                    brk_idx, include_char = brk
                    split_end = brk_idx + 1 if include_char else brk_idx
                    head_seg = orig_seg[:split_end]
                    tail_scan = raw_seg[brk_idx + 1 :]
                    tail_orig = orig_seg[brk_idx + 1 :]
                    cur_parts.append(head_seg)
                    flush()
                    d_head, in_str = brace_delta(raw_seg[: brk_idx + 1], in_str)
                    depth += d_head
                    in_str = newline_str_state(in_str, raw_seg[: brk_idx + 1])
                    if in_str is None and depth == 1 and tail_scan.strip():
                        process_parts(tail_scan, tail_orig, idx + 1, idx == end_idx)
                    d_tail, in_str = brace_delta(tail_scan, in_str)
                    depth += d_tail
                    in_str = newline_str_state(in_str, tail_scan)
                    continue
                cur_parts.append(orig_seg)
                update_expr_balance(raw_seg)
                d_line, in_str = brace_delta(raw_seg, in_str)
                depth += d_line
                in_str = newline_str_state(in_str, raw_seg)
                continue

        if in_str is None and depth > 1:
            scan_d = depth
            scan_q = in_str
            split_at = None
            i = 0
            while i < len(raw_seg):
                ch = raw_seg[i]
                if scan_q is not None:
                    if ch == "\\" and i + 1 < len(raw_seg):
                        i += 2
                        continue
                    if ch == scan_q:
                        scan_q = None
                    i += 1
                    continue
                if ch in STRING_QUOTES:
                    scan_q = ch
                elif ch == "{":
                    scan_d += 1
                elif ch == "}":
                    prev_d = scan_d
                    scan_d -= 1
                    if prev_d == 2 and scan_d == 1 and raw_seg[i + 1 :].strip():
                        split_at = i
                        break
                elif ch == ";" and scan_d == 1:
                    split_at = i
                    break
                i += 1
            if split_at is not None:
                d_head, in_str = brace_delta(raw_seg[: split_at + 1], in_str)
                depth += d_head
                in_str = newline_str_state(in_str, raw_seg[: split_at + 1])
                tail_scan = raw_seg[split_at + 1 :]
                tail_orig = orig_seg[split_at + 1 :]
                if in_str is None and depth == 1 and tail_scan.strip():
                    process_parts(tail_scan, tail_orig, idx + 1, idx == end_idx)
                d_tail, in_str = brace_delta(tail_scan, in_str)
                depth += d_tail
                in_str = newline_str_state(in_str, tail_scan)
                continue

        if in_str is None and depth == 1:
            spans = split_depth1_spans(raw_seg)
            first_match = next(
                (k for k, (s_off, e_off) in enumerate(spans) if raw_seg[s_off:e_off].strip() and DEPTH1_PROP_RE.match(raw_seg[s_off:e_off].strip())),
                None,
            )
            if first_match is not None:
                for p_idx, (s_off, e_off) in enumerate(spans[first_match:], start=first_match):
                    part = orig_seg[s_off:e_off].strip()
                    scan_part = raw_seg[s_off:e_off].strip()
                    if not part:
                        continue
                    m = DEPTH1_PROP_RE.match(part)
                    if m:
                        cur_name = m.group(1)
                        cur_line = idx + 1
                        rhs = m.group(2)
                        m_scan = DEPTH1_PROP_RE.match(scan_part)
                        rhs_scan = m_scan.group(2) if m_scan else ""
                        cur_parts = [rhs]
                        cur_paren = cur_bracket = cur_brace = 0
                        cur_in_str = None
                        update_expr_balance(rhs_scan)
                        is_last = p_idx == len(spans) - 1
                        expr_open = (
                            cur_in_str is not None
                            or cur_paren > 0
                            or cur_bracket > 0
                            or cur_brace > 0
                        )
                        if not is_last or (idx == end_idx and not expr_open):
                            flush()
                d_line, in_str = brace_delta(raw_seg, in_str)
                depth += d_line
                in_str = newline_str_state(in_str, raw_seg)
                continue

        d_line, in_str = brace_delta(raw_seg, in_str)
        depth += d_line
        in_str = newline_str_state(in_str, raw_seg)

    flush()
    return props


def strip_outer_parens(expr: str) -> str:
    expr = expr.strip().rstrip(";").strip()
    while expr.startswith("(") and expr.endswith(")"):
        depth = 0
        s_state: str | None = None
        wraps_all = True
        i = 0
        while i < len(expr):
            ch = expr[i]
            if s_state is not None:
                if ch == "\\" and i + 1 < len(expr):
                    i += 2
                    continue
                if ch == s_state:
                    s_state = None
                i += 1
                continue
            if ch in STRING_QUOTES:
                s_state = ch
            elif ch == "(":
                depth += 1
            elif ch == ")":
                depth -= 1
                if depth == 0 and i < len(expr) - 1:
                    wraps_all = False
                    break
            i += 1
        if wraps_all:
            expr = expr[1:-1].strip()
        else:
            break
    return expr


def split_top_level(expr: str, sep: str) -> list[str]:
    parts: list[str] = []
    start = 0
    paren = bracket = brace = 0
    s_state: str | None = None
    i = 0
    while i < len(expr):
        ch = expr[i]
        if s_state is not None:
            if ch == "\\" and i + 1 < len(expr):
                i += 2
                continue
            if ch == s_state:
                s_state = None
            i += 1
            continue
        if ch in STRING_QUOTES:
            s_state = ch
        elif ch == "(":
            paren += 1
        elif ch == ")":
            paren -= 1
        elif ch == "[":
            bracket += 1
        elif ch == "]":
            bracket -= 1
        elif ch == "{":
            brace += 1
        elif ch == "}":
            brace -= 1
        elif paren == 0 and bracket == 0 and brace == 0 and ch == sep:
            parts.append(expr[start:i].strip())
            start = i + 1
        i += 1
    parts.append(expr[start:].strip())
    return parts


def split_ternary(expr: str) -> tuple[str, str] | None:
    paren = bracket = brace = 0
    q_depth = 0
    q_pos = -1
    s_state: str | None = None
    i = 0
    while i < len(expr):
        ch = expr[i]
        if s_state is not None:
            if ch == "\\" and i + 1 < len(expr):
                i += 2
                continue
            if ch == s_state:
                s_state = None
            i += 1
            continue
        if ch in STRING_QUOTES:
            s_state = ch
        elif ch == "(":
            paren += 1
        elif ch == ")":
            paren -= 1
        elif ch == "[":
            bracket += 1
        elif ch == "]":
            bracket -= 1
        elif ch == "{":
            brace += 1
        elif ch == "}":
            brace -= 1
        elif paren == 0 and bracket == 0 and brace == 0:
            if ch == "?" and expr[i : i + 2] != "?.":
                if q_depth == 0:
                    q_pos = i
                q_depth += 1
            elif ch == ":" and q_depth > 0:
                q_depth -= 1
                if q_depth == 0:
                    return expr[q_pos + 1 : i].strip(), expr[i + 1 :].strip()
        i += 1
    return None


def is_string_literal(expr: str) -> bool:
    if len(expr) < 2 or expr[0] not in STRING_QUOTES or expr[-1] != expr[0]:
        return False
    quote = expr[0]
    if quote == "`" and "${" in expr:
        return False
    i = 1
    while i < len(expr) - 1:
        if expr[i] == "\\":
            i += 2
            continue
        if expr[i] == quote:
            return False
        i += 1
    return i == len(expr) - 1


def parse_call(expr: str) -> tuple[str, list[str]] | None:
    m = re.match(r"^([A-Za-z_][A-Za-z0-9_.]*)\s*\((.*)\)$", expr, re.DOTALL)
    if not m:
        return None
    name, inside = m.group(1), m.group(2)
    # Verify the opening `(` matches the final `)`.
    depth = 1
    s_state: str | None = None
    i = 0
    while i < len(inside):
        ch = inside[i]
        if s_state is not None:
            if ch == "\\" and i + 1 < len(inside):
                i += 2
                continue
            if ch == s_state:
                s_state = None
            i += 1
            continue
        if ch in STRING_QUOTES:
            s_state = ch
        elif ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
            if depth == 0:
                return None
        i += 1
    args = [a for a in split_top_level(inside, ",") if a != ""]
    return name, args


def is_static_qml_expr(expr: str) -> bool:
    expr = strip_outer_parens(expr)
    if not expr:
        return True
    tern = split_ternary(expr)
    if tern is not None:
        return is_static_qml_expr(tern[0]) and is_static_qml_expr(tern[1])
    plus_parts = split_top_level(expr, "+")
    if len(plus_parts) > 1:
        return all(is_static_qml_expr(p) for p in plus_parts)
    if is_string_literal(expr):
        return True
    call = parse_call(expr)
    if call is not None:
        name, args = call
        if name == "i18n" and len(args) == 1 and is_string_literal(args[0]):
            return True
        if name == "i18nc" and len(args) == 2 and all(is_string_literal(a) for a in args):
            return True
        if name == "Texts.label" and len(args) == 1 and is_string_literal(args[0]):
            return True
        if name == "Texts.labelArgs" and len(args) == 2 and is_string_literal(args[0]):
            arr = args[1].strip()
            if arr.startswith("[") and arr.endswith("]"):
                inner = arr[1:-1].strip()
                items = [x for x in split_top_level(inner, ",") if x != ""]
                return all(is_static_qml_expr(x) for x in items)
    return False


def extract_attached_rhs(
    lines: list[str],
    start_idx: int,
    initial_rhs: str,
    masked_lines: list[str] | None = None,
    scan_initial: str | None = None,
) -> str:
    """Collect a single- or multi-line RHS expression for an attached property like ToolTip.text."""
    scan_lines = masked_lines if masked_lines is not None else lines
    parts: list[str] = []
    paren = bracket = brace = 0
    s_state: str | None = None

    def find_end_col(scan_seg: str, orig_seg: str) -> tuple[int, bool]:
        nonlocal paren, bracket, brace, s_state
        i = 0
        while i < len(scan_seg):
            ch_o = orig_seg[i]
            if s_state is not None:
                if ch_o == "\\" and i + 1 < len(orig_seg):
                    i += 2
                    continue
                if ch_o == s_state:
                    s_state = None
                i += 1
                continue
            if ch_o in STRING_QUOTES:
                s_state = ch_o
                i += 1
                continue
            ch = scan_seg[i]
            if ch == "(":
                paren += 1
            elif ch == ")":
                paren -= 1
            elif ch == "[":
                bracket += 1
            elif ch == "]":
                bracket -= 1
            elif ch == "{":
                brace += 1
            elif ch == "}":
                if brace == 0 and paren == 0 and bracket == 0:
                    return i, True
                brace -= 1
            elif ch == ";" and paren == 0 and bracket == 0 and brace == 0:
                return i, True
            i += 1
        s_state = newline_str_state(s_state, orig_seg)
        return len(scan_seg), False

    end_col, ended = find_end_col(scan_initial if scan_initial is not None else initial_rhs, initial_rhs)
    parts.append(initial_rhs[:end_col])
    if ended:
        return "\n".join(parts).strip()
    idx = start_idx + 1
    while idx < len(lines):
        cur_text = "\n".join(parts).strip()
        expr_open = s_state is not None or paren > 0 or bracket > 0 or brace > 0
        needs_cont = (
            cur_text == ""
            or expr_open
            or cur_text.endswith(("?", ":", "+", "&&", "||"))
        )
        nxt = lines[idx]
        nxt_scan = scan_lines[idx]
        nxt_scan_stripped = nxt_scan.strip()
        if not nxt.strip():
            if needs_cont:
                idx += 1
                continue
            peek = idx + 1
            while peek < len(lines) and not lines[peek].strip():
                peek += 1
            if peek < len(lines) and scan_lines[peek].strip().startswith(("?", ":", "+", "&&", "||", ".")):
                idx = peek
                continue
            break
        if not needs_cont:
            if nxt_scan_stripped.startswith("}") or HEADER_OR_PROP_RE.match(nxt_scan):
                break
            if not nxt_scan_stripped.startswith(("?", ":", "+", "&&", "||", ".")):
                break
        if cur_text != "" and not expr_open and not cur_text.endswith(("?", ":", "+", "&&", "||")) and (
            nxt_scan_stripped.startswith("}") or HEADER_OR_PROP_RE.match(nxt_scan)
        ):
            break
        end_col, ended = find_end_col(nxt_scan, nxt)
        parts.append(nxt[:end_col])
        if ended:
            break
        idx += 1
    return "\n".join(parts).strip()


def is_allowed(allows: dict[int, set[str]], line_no: int, rule_id: str) -> bool:
    return rule_id in allows.get(line_no, ())


def is_allowed_any(allows: dict[int, set[str]], lines: tuple[int, ...], rule_id: str) -> bool:
    return any(is_allowed(allows, ln, rule_id) for ln in lines)


violations: list[str] = []

for qml_path in sorted(gui_src.rglob("*.qml")):
    rel = qml_path.relative_to(root).as_posix()
    raw = qml_path.read_text(encoding="utf-8")
    lines, masked_lines, allows = strip_comments_and_collect_allows(raw)

    for idx, line_text in enumerate(lines):
        line_no = idx + 1

        if HEX_COLOR_RE.search(line_text) and not is_allowed(allows, line_no, "V-01"):
            violations.append(f"{rel}:{line_no}: V-01 raw hex color; use Kirigami.Theme")

        m_qtc = QT_COLOR_HELPER_RE.search(line_text)
        if m_qtc and not is_allowed(allows, line_no, "V-01"):
            violations.append(
                f"{rel}:{line_no}: V-01 raw Qt.{m_qtc.group(1)}(); use Kirigami.Theme or Kirigami.ColorUtils"
            )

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

        for m_btn in BUTTON_RE.finditer(masked_lines[idx]):
            pos = resolve_open_brace(masked_lines, idx, m_btn.end())
            if pos is None:
                continue
            kind = m_btn.group(1)
            open_idx, open_col = pos
            end_idx, end_col = find_block_end(masked_lines, open_idx, open_col)
            props = extract_depth1_props(lines, open_idx, open_col, end_idx, end_col, masked_lines=masked_lines)
            for p_name, p_ln, _ in props:
                if p_name == "contentItem" and not is_allowed(allows, p_ln, "V-04"):
                    violations.append(
                        f"{rel}:{p_ln}: V-04 {kind} with custom contentItem; use text/icon.name/display"
                    )

        for m_txt in RAW_TEXT_RE.finditer(masked_lines[idx]):
            pos = resolve_open_brace(masked_lines, idx, m_txt.end())
            if pos is None:
                continue
            open_idx, open_col = pos
            end_idx, end_col = find_block_end(masked_lines, open_idx, open_col)
            props = extract_depth1_props(lines, open_idx, open_col, end_idx, end_col, masked_lines=masked_lines)
            has_plain = any(
                p_name == "textFormat" and PLAIN_TEXT_FORMAT_RE.match(p_rhs)
                for p_name, _, p_rhs in props
            )
            text_lines = tuple(p_ln for p_name, p_ln, _ in props if p_name == "text")
            if not has_plain and not is_allowed_any(allows, (line_no, open_idx + 1) + text_lines, "V-06"):
                violations.append(
                    f"{rel}:{line_no}: V-06 raw Text without textFormat: Text.PlainText"
                )

        for label_re, label_kind, expected_fmt in (
            (LABEL_RE, "Label", "Text.PlainText"),
            (SELECTABLE_LABEL_RE, "SelectableLabel", "TextEdit.PlainText"),
            (HEADING_RE, "Heading", "Text.PlainText"),
        ):
            for m_lbl in label_re.finditer(masked_lines[idx]):
                pos = resolve_open_brace(masked_lines, idx, m_lbl.end())
                if pos is None:
                    continue
                open_idx, open_col = pos
                end_idx, end_col = find_block_end(masked_lines, open_idx, open_col)
                props = extract_depth1_props(lines, open_idx, open_col, end_idx, end_col, masked_lines=masked_lines)
                has_plain = any(
                    p_name == "textFormat" and PLAIN_TEXT_FORMAT_RE.match(p_rhs)
                    for p_name, _, p_rhs in props
                )
                if not has_plain:
                    for p_name, p_ln, p_rhs in props:
                        if p_name == "text" and not is_static_qml_expr(p_rhs):
                            if not is_allowed_any(allows, (line_no, open_idx + 1, p_ln), "V-06"):
                                violations.append(
                                    f"{rel}:{p_ln}: V-06 data-driven {label_kind} without textFormat: {expected_fmt}"
                                )

        for m_lsh in LIST_SECTION_RE.finditer(masked_lines[idx]):
            pos = resolve_open_brace(masked_lines, idx, m_lsh.end())
            if pos is None:
                continue
            open_idx, open_col = pos
            end_idx, end_col = find_block_end(masked_lines, open_idx, open_col)
            props = extract_depth1_props(lines, open_idx, open_col, end_idx, end_col, masked_lines=masked_lines)
            ci_props = [p_rhs for p_name, _, p_rhs in props if p_name == "contentItem"]
            has_plain_ci = any(
                re.search(r"\btextFormat\s*:\s*(?:Text|TextEdit)\.PlainText\b", rhs)
                for rhs in ci_props
            )
            if not has_plain_ci:
                for p_name, p_ln, p_rhs in props:
                    if p_name == "text" and not is_static_qml_expr(p_rhs):
                        if not is_allowed_any(allows, (line_no, open_idx + 1, p_ln), "V-06"):
                            violations.append(
                                f"{rel}:{p_ln}: V-06 data-driven ListSectionHeader text without plain-text contentItem"
                            )

        for m_im in INLINE_MSG_RE.finditer(masked_lines[idx]):
            pos = resolve_open_brace(masked_lines, idx, m_im.end())
            if pos is None:
                continue
            open_idx, open_col = pos
            end_idx, end_col = find_block_end(masked_lines, open_idx, open_col)
            props = extract_depth1_props(lines, open_idx, open_col, end_idx, end_col, masked_lines=masked_lines)
            for p_name, p_ln, p_rhs in props:
                if p_name == "text" and not is_static_qml_expr(p_rhs):
                    if not is_allowed_any(allows, (line_no, open_idx + 1, p_ln), "V-06"):
                        violations.append(
                            f"{rel}:{p_ln}: V-06 data-driven InlineMessage text; use LiteralMessage with plainText"
                        )

        for m_pm in PLACEHOLDER_RE.finditer(masked_lines[idx]):
            pos = resolve_open_brace(masked_lines, idx, m_pm.end())
            if pos is None:
                continue
            open_idx, open_col = pos
            end_idx, end_col = find_block_end(masked_lines, open_idx, open_col)
            props = extract_depth1_props(lines, open_idx, open_col, end_idx, end_col, masked_lines=masked_lines)
            for p_name, p_ln, p_rhs in props:
                if p_name in ("text", "explanation") and not is_static_qml_expr(p_rhs):
                    if not is_allowed_any(allows, (line_no, open_idx + 1, p_ln), "V-06"):
                        violations.append(
                            f"{rel}:{p_ln}: V-06 data-driven PlaceholderMessage {p_name}; use plain-text child label"
                        )

        for dlg_re, dlg_kind in (
            (PROMPT_DIALOG_RE, "PromptDialog"),
            (UNSAVED_DIALOG_RE, "UnsavedChangesDialog"),
        ):
            for m_pd in dlg_re.finditer(masked_lines[idx]):
                pos = resolve_open_brace(masked_lines, idx, m_pd.end())
                if pos is None:
                    continue
                open_idx, open_col = pos
                end_idx, end_col = find_block_end(masked_lines, open_idx, open_col)
                props = extract_depth1_props(lines, open_idx, open_col, end_idx, end_col, masked_lines=masked_lines)
                for p_name, p_ln, p_rhs in props:
                    if p_name in ("title", "subtitle") and not is_static_qml_expr(p_rhs):
                        if not is_allowed_any(allows, (line_no, open_idx + 1, p_ln), "V-06"):
                            violations.append(
                                f"{rel}:{p_ln}: V-06 data-driven {dlg_kind} {p_name}; use plain-text child label"
                            )

        for m_dlg in DIALOG_RE.finditer(masked_lines[idx]):
            pos = resolve_open_brace(masked_lines, idx, m_dlg.end())
            if pos is None:
                continue
            open_idx, open_col = pos
            end_idx, end_col = find_block_end(masked_lines, open_idx, open_col)
            props = extract_depth1_props(lines, open_idx, open_col, end_idx, end_col, masked_lines=masked_lines)
            for p_name, p_ln, p_rhs in props:
                if p_name == "title" and not is_static_qml_expr(p_rhs):
                    if not is_allowed_any(allows, (line_no, open_idx + 1, p_ln), "V-06"):
                        violations.append(
                            f"{rel}:{p_ln}: V-06 data-driven Dialog title; use static title and plain-text body label"
                        )

        for m_tt in TOOLTIP_BLOCK_RE.finditer(masked_lines[idx]):
            pos = resolve_open_brace(masked_lines, idx, m_tt.end())
            if pos is None:
                continue
            open_idx, open_col = pos
            end_idx, end_col = find_block_end(masked_lines, open_idx, open_col)
            props = extract_depth1_props(lines, open_idx, open_col, end_idx, end_col, masked_lines=masked_lines)
            for p_name, p_ln, p_rhs in props:
                if p_name == "text" and not is_static_qml_expr(p_rhs):
                    if not is_allowed_any(allows, (line_no, open_idx + 1, p_ln), "V-06"):
                        violations.append(
                            f"{rel}:{p_ln}: V-06 data-driven ToolTip text; use WrappedToolTip"
                        )

        for m_att_tt in ATTACHED_TOOLTIP_TEXT_RE.finditer(masked_lines[idx]):
            rhs = extract_attached_rhs(
                lines,
                idx,
                lines[idx][m_att_tt.end() :],
                masked_lines=masked_lines,
                scan_initial=masked_lines[idx][m_att_tt.end() :],
            )
            if (not rhs or not is_static_qml_expr(rhs)) and not is_allowed(allows, line_no, "V-06"):
                violations.append(
                    f"{rel}:{line_no}: V-06 data-driven Controls.ToolTip.text; use WrappedToolTip"
                )

if violations:
    for v in violations:
        print(v, file=sys.stderr)
    sys.exit(1)
PY
