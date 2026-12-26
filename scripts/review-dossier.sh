#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause
#
# Generates a short factual review dossier over a git diff (<base>...HEAD):
#   1. Assertion delta per deleted/consolidated/modified test file (and src/ #[cfg(test)]).
#   2. Suppression delta (Rust allow/expect/ignore/cfg_attr, C/C++ diagnostic pragma, _Pragma, NOLINT).
#   3. #[test] count delta per crate (flags any per-crate or total drop).
#   4. restic 0.18.0 cross-check against docs/spec/verhalten/ ACs requiring 0.18.0 + latest.
#
# Usage: scripts/review-dossier.sh [--repo <path>] [--head <ref>] [--json] [<base-or-range>]
# Exit codes: 0 on success (with or without flags), 2 on invalid arguments or refs/git errors.

set -euo pipefail

python3 - "$@" <<'PY'
import collections
import json
import pathlib
import re
import subprocess
import sys

RUST_EXTS = {".rs"}
CPP_EXTS = {".c", ".cc", ".cpp", ".cxx", ".h", ".hh", ".hpp", ".hxx"}

ALL_HELPER_RE = re.compile(
    r"\b(?:restic_versions::all|restic_binaries_all|restic_variants_all)\b"
)
LATEST_HELPER_RE = re.compile(
    r"\b(?:restic_versions::latest|restic_binaries_latest|restic_variants_latest|latest_restic|latest_variant|for_each_variant|for_each_tagged_variant|for_each_variant_with)\b"
)

ASSERT_RE = re.compile(r"\b(?:debug_)?assert(?:_eq|_ne)?!")
EXPECT_RE = re.compile(r"\.expect(?:_err)?\s*\(")
RESTIC_STARTS_RE = re.compile(r"\brestic_starts\b")
KEY_ADD_RE = re.compile(r'"\s*key\s*"\s*,\s*"\s*add\s*"|"key\s+add"')

RUST_SUPP_ATTR_RE = re.compile(
    r"#\s*!?\s*\[\s*(?:(?:allow|expect|ignore)\b[^]]*|cfg_attr\s*\([^]]*\b(?:allow|expect|ignore)\b[^]]*)\]",
    re.DOTALL,
)
CPP_PRAGMA_RE = re.compile(
    r"^[ \t]*#[ \t]*pragma[ \t]+(?:GCC|clang)[ \t]+(?:diagnostic[ \t]+ignored|system_header)\b[^\n]*",
    re.MULTILINE,
)
CPP_UNDERSCORE_PRAGMA_CONTENT_RE = re.compile(
    r"^\s*(?:GCC|clang)\s+(?:diagnostic\s+ignored|system_header)\b",
)
RUST_TEST_ATTR_RE = re.compile(
    r"#\s*\[\s*(?:(?:[A-Za-z_][A-Za-z0-9_]*\s*::\s*)*test|cfg_attr\s*\([^]]*,\s*(?:[A-Za-z_][A-Za-z0-9_]*\s*::\s*)*test\s*(?:\([^)]*\))?\s*\))\s*(?:\([^)]*\))?\s*\]",
    re.DOTALL,
)
CFG_TEST_RE = re.compile(
    r"#\s*\[\s*cfg\s*\(\s*(?:test|all\s*\(\s*test\b[^)]*\))\s*\)\s*\]"
)
FN_DEF_RE = re.compile(r"\b(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*(?:<[^>]*>)?\s*\(")
AC_SPEC_RE = re.compile(r"\*\*(AC-[A-Za-z0-9-]+)\*\*")
DUAL_SPEC_RE = re.compile(
    r"0\.18\.0[^\n]*(?:latest|aktuelle)|(?:latest|aktuelle)[^\n]*0\.18\.0|both\s+restic\s+versions|beide\s+restic[- ]versionen",
    re.IGNORECASE,
)
AC_FUNC_RE = re.compile(r"(?<![a-z0-9])ac_(m\d+_[a-z0-9]+_\d+)(?=_|$)", re.IGNORECASE)
AC_TEXT_RE = re.compile(r"(?<![A-Za-z0-9-])(AC-[A-Za-z0-9]+(?:-[A-Za-z0-9]+)+)(?![A-Za-z0-9-])")


def die(msg: str, code: int = 2) -> None:
    print(f"review-dossier: {msg}", file=sys.stderr)
    sys.exit(code)


def git(repo: str, args: list[str], check: bool = True) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", "-c", "core.quotepath=false", *args],
        cwd=repo,
        text=True,
        encoding="utf-8",
        errors="replace",
        capture_output=True,
        check=check,
    )


def git_bytes(repo: str, args: list[str]) -> bytes:
    proc = subprocess.run(
        ["git", "-c", "core.quotepath=false", *args],
        cwd=repo,
        capture_output=True,
    )
    if proc.returncode != 0:
        err = proc.stderr.decode("utf-8", "replace").strip()
        die(f"git {' '.join(args)} failed (rc={proc.returncode}): {err}")
    return proc.stdout


def _mask(slice_text: str) -> str:
    return "".join("\n" if c == "\n" else " " for c in slice_text)


def strip_rust(text: str, keep_strings: bool) -> str:
    """Strip Rust comments (including nested block comments) and optionally string contents.

    Strictly 1:1 character-length-preserving so offsets and line numbers match `text`.
    """
    out: list[str] = []
    n = len(text)
    i = 0
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        # Line comment
        if ch == "/" and nxt == "/":
            start = i
            i += 2
            while i < n and text[i] != "\n":
                i += 1
            out.append(_mask(text[start:i]))
            continue
        # Nested block comment
        if ch == "/" and nxt == "*":
            start = i
            depth = 1
            i += 2
            while i < n and depth > 0:
                if text[i] == "/" and i + 1 < n and text[i + 1] == "*":
                    depth += 1
                    i += 2
                elif text[i] == "*" and i + 1 < n and text[i + 1] == "/":
                    depth -= 1
                    i += 2
                else:
                    i += 1
            out.append(_mask(text[start:i]))
            continue
        # Raw string literal: r#"..."#, br#"..."#, cr#"..."#
        raw_prefix_len = 0
        if ch == "r":
            raw_prefix_len = 1
        elif ch in ("b", "c") and nxt == "r":
            raw_prefix_len = 2
        if raw_prefix_len > 0:
            prev = text[i - 1] if i > 0 else ""
            if not (prev.isalnum() or prev == "_"):
                j = i + raw_prefix_len
                hashes = 0
                while j < n and text[j] == "#":
                    hashes += 1
                    j += 1
                if j < n and text[j] == '"':
                    end_marker = '"' + ("#" * hashes)
                    start = i
                    i = j + 1
                    end = text.find(end_marker, i)
                    if end == -1:
                        i = n
                    else:
                        i = end + len(end_marker)
                    raw_slice = text[start:i]
                    out.append(raw_slice if keep_strings else _mask(raw_slice))
                    continue
        # Byte/C string prefix
        if ch in ("b", "c") and nxt == '"':
            prev = text[i - 1] if i > 0 else ""
            if not (prev.isalnum() or prev == "_"):
                start = i
                i += 2
                while i < n:
                    if text[i] == "\\":
                        i += 2
                        continue
                    if text[i] == '"':
                        i += 1
                        break
                    i += 1
                s_slice = text[start : min(i, n)]
                out.append(s_slice if keep_strings else _mask(s_slice))
                continue
        # Normal string literal
        if ch == '"':
            start = i
            i += 1
            while i < n:
                if text[i] == "\\":
                    i += 2
                    continue
                if text[i] == '"':
                    i += 1
                    break
                i += 1
            s_slice = text[start : min(i, n)]
            out.append(s_slice if keep_strings else _mask(s_slice))
            continue
        # Char literal vs lifetime ('a, 'static)
        if ch == "'":
            if i + 1 < n and text[i + 1] == "\\":
                # Skip the escaped character (handles '\'' and '\\' properly).
                end = text.find("'", i + 3)
                if end != -1 and end - i <= 12 and "\n" not in text[i:end]:
                    c_slice = text[i : end + 1]
                    out.append(c_slice if keep_strings else _mask(c_slice))
                    i = end + 1
                    continue
            elif i + 2 < n and text[i + 2] == "'":
                c_slice = text[i : i + 3]
                out.append(c_slice if keep_strings else _mask(c_slice))
                i += 3
                continue
            out.append(ch)
            i += 1
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def scan_cpp(text: str) -> tuple[str, list[tuple[int, str]], list[tuple[int, str]]]:
    """Return (code_without_comments_or_strings, nolint_comments, underscore_pragmas)."""
    out: list[str] = []
    nolints: list[tuple[int, str]] = []
    u_pragmas: list[tuple[int, str]] = []
    n = len(text)
    i = 0
    line = 1
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if ch == "/" and nxt == "/":
            start_line = line
            i += 2
            s = i
            while i < n and text[i] != "\n":
                i += 1
            comment = text[s:i]
            if "NOLINT" in comment:
                nolints.append((start_line, "//" + comment))
            out.append(" ")
            continue
        if ch == "/" and nxt == "*":
            start_line = line
            i += 2
            s = i
            while i < n and not (text[i] == "*" and i + 1 < n and text[i + 1] == "/"):
                if text[i] == "\n":
                    out.append("\n")
                    line += 1
                i += 1
            comment = text[s:i]
            if "NOLINT" in comment:
                nolints.append((start_line, "/*" + comment.strip() + "*/"))
            if i < n:
                i += 2
            out.append(" ")
            continue
        # C++ raw string literal: R"delim(...)delim"
        if ch == "R" and nxt == '"':
            prev = text[i - 1] if i > 0 else ""
            if not (prev.isalnum() or prev == "_"):
                paren = text.find("(", i + 2)
                if paren != -1 and paren - (i + 2) <= 16 and "\n" not in text[i + 2 : paren]:
                    delim = text[i + 2 : paren]
                    end_marker = ")" + delim + '"'
                    end = text.find(end_marker, paren + 1)
                    if end != -1:
                        raw_slice = text[i : end + len(end_marker)]
                        line += raw_slice.count("\n")
                        out.append(_mask(raw_slice))
                        i = end + len(end_marker)
                        continue
        # C99/C++11 _Pragma("GCC diagnostic ignored ...")
        if text.startswith("_Pragma", i):
            prev = text[i - 1] if i > 0 else ""
            after_kw = i + 7
            if not (prev.isalnum() or prev == "_") and (after_kw == n or not (text[after_kw].isalnum() or text[after_kw] == "_")):
                m = re.match(r'\s*\(\s*"((?:\\.|[^"\\])*)"\s*\)', text[after_kw:])
                if m:
                    raw_arg = m.group(1)
                    unescaped = raw_arg.replace('\\"', '"').replace("\\\\", "\\")
                    if CPP_UNDERSCORE_PRAGMA_CONTENT_RE.match(unescaped):
                        snippet = re.sub(r"\s+", " ", text[i : after_kw + m.end()]).strip()
                        u_pragmas.append((line, snippet))
                    consumed = text[i : after_kw + m.end()]
                    line += consumed.count("\n")
                    out.append(_mask(consumed))
                    i = after_kw + m.end()
                    continue
        # C++14 digit separator (e.g. 1'000, 0xFF'AA) is not a char literal
        if ch == "'":
            prev = text[i - 1] if i > 0 else ""
            if prev.isalnum() and nxt.isalnum():
                out.append(ch)
                i += 1
                continue
        if ch in ('"', "'"):
            quote = ch
            i += 1
            while i < n:
                if text[i] == "\\":
                    if i + 1 < n and text[i + 1] == "\n":
                        out.append("\n")
                        line += 1
                    i += 2
                    continue
                if text[i] == "\n":
                    out.append("\n")
                    line += 1
                if text[i] == quote:
                    i += 1
                    break
                i += 1
            out.append(" ")
            continue
        if ch == "\n":
            line += 1
        out.append(ch)
        i += 1
    return "".join(out), nolints, u_pragmas


def is_test_file(path: str) -> bool:
    parts = pathlib.PurePosixPath(path).parts
    if "tests" in parts:
        return True
    name = parts[-1] if parts else ""
    if "src" in parts and (
        name == "tests.rs" or name.endswith("_tests.rs") or name.startswith("test_") or name.endswith("_test.rs")
    ):
        return True
    return False


def crate_of(path: str) -> str:
    parts = pathlib.PurePosixPath(path).parts
    return parts[0] if parts else "root"


def extract_brace_block(code: str, start_pos: int) -> tuple[int, int] | None:
    """From start_pos, find the next top-level '{' and return (brace_start, end_index).

    Ignores ';' inside parentheses or brackets so parameter array types like `[u8; 4]`
    do not abort function scanning.
    """
    n = len(code)
    i = start_pos
    paren_depth = 0
    bracket_depth = 0
    brace = -1
    while i < n:
        c = code[i]
        if c == "(":
            paren_depth += 1
        elif c == ")":
            paren_depth = max(0, paren_depth - 1)
        elif c == "[":
            bracket_depth += 1
        elif c == "]":
            bracket_depth = max(0, bracket_depth - 1)
        elif c == ";" and paren_depth == 0 and bracket_depth == 0:
            return None
        elif c == "{" and paren_depth == 0 and bracket_depth == 0:
            brace = i
            break
        i += 1
    if brace == -1:
        return None
    depth = 0
    i = brace
    while i < n:
        if code[i] == "{":
            depth += 1
        elif code[i] == "}":
            depth -= 1
            if depth == 0:
                return brace, i + 1
        i += 1
    return brace, n


def extract_cfg_test_spans(no_str_code: str) -> list[tuple[int, int]]:
    spans: list[tuple[int, int]] = []
    pos = 0
    for m in CFG_TEST_RE.finditer(no_str_code):
        if m.start() < pos:
            continue
        blk = extract_brace_block(no_str_code, m.end())
        if blk is not None:
            start, end_idx = blk
            spans.append((start, end_idx))
            pos = end_idx
    return spans


def slice_spans(code: str, spans: list[tuple[int, int]]) -> str:
    return "\n".join(code[s:e] for s, e in spans)


def count_assertions(code_no_strings: str, code_with_strings: str) -> dict[str, int]:
    return {
        "assert": len(ASSERT_RE.findall(code_no_strings)),
        "expect": len(EXPECT_RE.findall(code_no_strings)),
        "restic_starts": len(RESTIC_STARTS_RE.findall(code_no_strings)),
        "key_add": len(KEY_ADD_RE.findall(code_with_strings)),
    }


def total_assertions(counts: dict[str, int]) -> int:
    return sum(counts.values())


def extract_suppressions(path: str, text: str) -> list[tuple[int, str]]:
    ext = pathlib.PurePosixPath(path).suffix
    hits: list[tuple[int, str]] = []
    if ext in RUST_EXTS:
        stripped = strip_rust(text, keep_strings=False)
        for m in RUST_SUPP_ATTR_RE.finditer(stripped):
            line = stripped.count("\n", 0, m.start()) + 1
            snippet = re.sub(r"\s+", " ", m.group(0)).strip()
            hits.append((line, snippet))
    elif ext in CPP_EXTS:
        stripped, nolints, u_pragmas = scan_cpp(text)
        for m in CPP_PRAGMA_RE.finditer(stripped):
            line = stripped.count("\n", 0, m.start()) + 1
            snippet = re.sub(r"\s+", " ", m.group(0)).strip()
            hits.append((line, snippet))
        for line, comment in nolints:
            hits.append((line, re.sub(r"\s+", " ", comment).strip()))
        for line, pragma in u_pragmas:
            hits.append((line, pragma))
    hits.sort(key=lambda x: (x[0], x[1]))
    return hits


def parse_spec_018_acs(repo: str, head_sha: str) -> set[str]:
    proc = git(repo, ["ls-tree", "-r", "--name-only", head_sha, "docs/spec/verhalten/"], check=False)
    if proc.returncode != 0:
        return set()
    md_paths = [p for p in proc.stdout.splitlines() if p.endswith(".md")]
    blobs = read_blobs(repo, [f"{head_sha}:{p}" for p in md_paths])
    acs: set[str] = set()
    for path in md_paths:
        content = blobs.get(f"{head_sha}:{path}", "")
        for line in content.splitlines():
            m = AC_SPEC_RE.search(line)
            if m and DUAL_SPEC_RE.search(line):
                acs.add(m.group(1).upper())
    return acs


def extract_ac_ids(name: str, context: str) -> set[str]:
    ids: set[str] = set()
    for m in AC_FUNC_RE.finditer(name):
        ids.add("AC-" + m.group(1).upper().replace("_", "-"))
    for m in AC_TEXT_RE.finditer(context):
        ids.add(m.group(1).upper())
    return ids


def parse_rust_functions(raw_text: str, no_str_code: str) -> tuple[list[dict[str, object]], set[str]]:
    """Parse Rust functions (preserving duplicates by occurrence index) and file-local `all` wrappers."""
    raw_lines = raw_text.splitlines()
    raw_funcs: list[dict[str, object]] = []
    occ: collections.Counter[str] = collections.Counter()
    local_all_wrappers: set[str] = set()

    for m in FN_DEF_RE.finditer(no_str_code):
        fname = m.group(1)
        blk = extract_brace_block(no_str_code, m.end())
        if blk is None:
            continue
        start, end_idx = blk
        body = no_str_code[start:end_idx]
        line_no = no_str_code.count("\n", 0, m.start()) + 1
        doc_start = max(0, line_no - 7)
        doc_text = "\n".join(raw_lines[doc_start : line_no - 1])
        all_hits = ALL_HELPER_RE.findall(body)
        if all_hits and not fname.startswith("ac_"):
            local_all_wrappers.add(fname)
        raw_funcs.append(
            {
                "name": fname,
                "occurrence": occ[fname],
                "line": line_no,
                "body": body,
                "all": all_hits,
                "latest": LATEST_HELPER_RE.findall(body),
                "acs": extract_ac_ids(fname, doc_text + "\n" + body),
            }
        )
        occ[fname] += 1

    # Second pass: count calls to file-local wrappers that invoke `*_all`.
    if local_all_wrappers:
        wrap_re = re.compile(r"\b(" + "|".join(re.escape(w) for w in sorted(local_all_wrappers)) + r")\s*\(")
        for fn in raw_funcs:
            calls = wrap_re.findall(fn["body"])  # type: ignore[arg-type]
            if calls:
                extra = [c for c in calls if c != fn["name"]]
                if extra:
                    fn["all"] = list(fn["all"]) + extra  # type: ignore[arg-type]

    for fn in raw_funcs:
        fn.pop("body", None)
    return raw_funcs, local_all_wrappers


def resolve_refs(repo: str, head_arg: str, range_arg: str | None) -> tuple[str, str, str, str]:
    if head_arg.startswith("-"):
        die(f"invalid head ref: {head_arg!r}")
    if range_arg is not None and range_arg.startswith("-"):
        die(f"invalid base/range ref: {range_arg!r}")

    def rev_parse(ref: str) -> str:
        p = git(repo, ["rev-parse", "--verify", f"{ref}^{{commit}}"], check=False)
        if p.returncode != 0:
            die(f"cannot resolve git commit ref: {ref!r}")
        return p.stdout.strip()

    if range_arg is None:
        for candidate in ("origin/next-release", "origin/main", "HEAD~1"):
            if git(repo, ["rev-parse", "--verify", f"{candidate}^{{commit}}"], check=False).returncode == 0:
                range_arg = candidate
                break
        if range_arg is None:
            die("could not determine default base ref; pass <base>")

    if "..." in range_arg:
        b, h = range_arg.split("...", 1)
        if b.startswith("-") or h.startswith("-"):
            die(f"invalid range ref: {range_arg!r}")
        base_sha = rev_parse(b)
        head_sha = rev_parse(h or head_arg)
        mb = git(repo, ["merge-base", base_sha, head_sha], check=False)
        cmp_base = mb.stdout.strip() if mb.returncode == 0 and mb.stdout.strip() else base_sha
        return range_arg, base_sha, head_sha, cmp_base
    if ".." in range_arg:
        b, h = range_arg.split("..", 1)
        if b.startswith("-") or h.startswith("-"):
            die(f"invalid range ref: {range_arg!r}")
        base_sha = rev_parse(b)
        head_sha = rev_parse(h or head_arg)
        return range_arg, base_sha, head_sha, base_sha

    base_sha = rev_parse(range_arg)
    head_sha = rev_parse(head_arg)
    mb = git(repo, ["merge-base", base_sha, head_sha], check=False)
    cmp_base = mb.stdout.strip() if mb.returncode == 0 and mb.stdout.strip() else base_sha
    return f"{range_arg}...{head_arg}", base_sha, head_sha, cmp_base


def get_name_status(repo: str, cmp_base: str, head_sha: str) -> list[tuple[str, str]]:
    raw = git_bytes(repo, ["diff", "--no-renames", "--name-status", "-z", cmp_base, head_sha])
    if not raw:
        return []
    toks = [t.decode("utf-8", "replace") for t in raw.split(b"\0") if t]
    items: list[tuple[str, str]] = []
    i = 0
    while i + 1 < len(toks):
        items.append((toks[i][0], toks[i + 1]))
        i += 2
    return items


def get_numstat(repo: str, cmp_base: str, head_sha: str) -> dict[str, tuple[int, int]]:
    raw = git_bytes(repo, ["diff", "--no-renames", "--numstat", "-z", cmp_base, head_sha])
    if not raw:
        return {}
    stats: dict[str, tuple[int, int]] = {}
    for entry in raw.split(b"\0"):
        if not entry:
            continue
        parts = entry.split(b"\t", 2)
        if len(parts) != 3:
            continue
        add_s, del_s, path_b = parts
        added = int(add_s) if add_s.isdigit() else 0
        deleted = int(del_s) if del_s.isdigit() else 0
        stats[path_b.decode("utf-8", "replace")] = (added, deleted)
    return stats


def read_blobs(repo: str, specs: list[str]) -> dict[str, str]:
    """Batch-read git objects (`<rev>:<path>`) via a single `git cat-file --batch` process."""
    if not specs:
        return {}
    unique = list(dict.fromkeys(specs))
    proc = subprocess.run(
        ["git", "-c", "core.quotepath=false", "cat-file", "--batch"],
        cwd=repo,
        input=("".join(f"{s}\n" for s in unique)).encode("utf-8"),
        capture_output=True,
    )
    if proc.returncode != 0:
        err = proc.stderr.decode("utf-8", "replace").strip()
        die(f"git cat-file --batch failed (rc={proc.returncode}): {err}")
    data = proc.stdout
    out: dict[str, str] = {}
    pos = 0
    for spec in unique:
        nl = data.find(b"\n", pos)
        if nl == -1:
            die(f"truncated git cat-file --batch output reading {spec!r}")
        header = data[pos:nl].decode("utf-8", "replace")
        pos = nl + 1
        parts = header.split()
        if len(parts) >= 3 and parts[1] == "blob" and parts[2].isdigit():
            size = int(parts[2])
            if pos + size > len(data):
                die(f"truncated blob payload reading {spec!r}")
            out[spec] = data[pos : pos + size].decode("utf-8", "replace")
            pos += size + 1
        elif len(parts) >= 2 and parts[1] == "missing":
            out[spec] = ""
        else:
            die(f"unexpected git cat-file --batch header for {spec!r}: {header!r}")
    return out


def parse_args(argv: list[str]) -> tuple[str, str, bool, str | None]:
    repo = "."
    head_arg = "HEAD"
    as_json = False
    range_arg: str | None = None
    i = 0
    end_opts = False
    while i < len(argv):
        arg = argv[i]
        if end_opts:
            if range_arg is not None:
                die(f"unexpected extra argument: {arg!r}")
            range_arg = arg
            i += 1
            continue
        if arg == "--":
            end_opts = True
            i += 1
            continue
        if arg == "--json":
            as_json = True
            i += 1
            continue
        if arg == "--repo":
            if i + 1 >= len(argv):
                die("missing value for --repo")
            repo = argv[i + 1]
            i += 2
            continue
        if arg == "--head":
            if i + 1 >= len(argv):
                die("missing value for --head")
            head_arg = argv[i + 1]
            i += 2
            continue
        if arg.startswith("-"):
            die(f"unknown option or option-like ref: {arg!r}")
        if range_arg is not None:
            die(f"unexpected extra argument: {arg!r}")
        range_arg = arg
        i += 1
    return repo, head_arg, as_json, range_arg


def render_markdown(dossier: dict[str, object]) -> str:
    lines: list[str] = []
    flags: list[str] = dossier["flags"]  # type: ignore[assignment]
    lines.append("# Review Dossier")
    lines.append("")
    lines.append(f"- **Range:** `{dossier['range']}` (merge-base `{dossier['merge_base'][:12]}`, head `{dossier['head'][:12]}`)")
    lines.append(f"- **Files changed:** {dossier['files_changed']}")
    lines.append(f"- **Deleted test lines:** {dossier['deleted_test_lines']}")
    lines.append(f"- **Flags:** {', '.join(flags) if flags else 'none'}")
    lines.append("")

    ad = dossier["assertion_delta"]  # type: ignore[assignment]
    lines.append("## 1. Assertion Delta")
    lines.append(f"Net total: **{ad['net_total']:+d}** (`before`: {ad['before_total']}, `after`: {ad['after_total']})")
    if ad["files"]:
        lines.append("")
        lines.append("| Status | File | assert | expect | restic_starts | key add | Net |")
        lines.append("| --- | --- | --- | --- | --- | --- | --- |")
        for f in ad["files"]:
            b, a = f["before"], f["after"]
            lines.append(
                f"| `{f['status']}` | `{f['path']}` | {b['assert']}->{a['assert']} | "
                f"{b['expect']}->{a['expect']} | {b['restic_starts']}->{a['restic_starts']} | "
                f"{b['key_add']}->{a['key_add']} | {f['net_total']:+d} |"
            )
    lines.append("")

    sup = dossier["suppressions"]  # type: ignore[assignment]
    lines.append("## 2. Suppression Delta")
    lines.append(f"Added: **{sup['added']}**, removed: {sup['removed']}, net: {sup['net']:+d}")
    for s in sup["added_sites"]:
        lines.append(f"- `{s['file']}:{s['line']}`: `{s['snippet']}`")
    lines.append("")

    tc = dossier["test_counts"]  # type: ignore[assignment]
    lines.append("## 3. `#[test]` Count Delta per Crate")
    lines.append(f"Total: {tc['total']['before']} -> {tc['total']['after']} (**{tc['total']['net']:+d}**)")
    if tc["crates"]:
        lines.append("")
        lines.append("| Crate | Before | After | Net |")
        lines.append("| --- | --- | --- | --- |")
        for crate, c in sorted(tc["crates"].items()):
            lines.append(f"| `{crate}` | {c['before']} | {c['after']} | {c['net']:+d} |")
    lines.append("")

    r018 = dossier["restic_018_check"]  # type: ignore[assignment]
    lines.append("## 4. `restic 0.18.0` Cross-Check")
    lines.append(f"Spec ACs requiring `0.18.0` + `latest`: {r018['spec_acs_count']}")
    if r018["downgrades"]:
        for dg in r018["downgrades"]:
            acs_s = ", ".join(dg["spec_acs"]) if dg["spec_acs"] else "none matched in spec"
            lines.append(
                f"- `{dg['file']}:{dg['line']}` (`{dg['function']}`, {dg['kind']}): "
                f"from `{', '.join(dg['from_helpers'])}` -> `{', '.join(dg['to_helpers'])}` | spec ACs: {acs_s}"
            )
    else:
        lines.append("No `all` -> `latest` downgrade sites detected.")
    return "\n".join(lines) + "\n"


def detect_018_downgrades(
    spec_018_acs: set[str],
    before_funcs: dict[str, list[dict[str, object]]],
    after_funcs: dict[str, list[dict[str, object]]],
    file_texts: dict[str, tuple[str, str]],
    before_file_helpers: dict[str, tuple[int, int]],
    after_file_helpers: dict[str, tuple[int, int]],
) -> list[dict[str, object]]:
    downgrades: list[dict[str, object]] = []
    files_with_fn_downgrade: set[str] = set()

    # Pass A: same-file match by (path, name, occurrence).
    unmatched_before: list[tuple[str, dict[str, object]]] = []
    matched_after_keys: set[tuple[str, str, int]] = set()
    after_index: dict[tuple[str, str, int], dict[str, object]] = {}
    for path, fns in after_funcs.items():
        for fn in fns:
            after_index[(path, str(fn["name"]), int(fn["occurrence"]))] = fn  # type: ignore[arg-type]

    for path, fns in sorted(before_funcs.items()):
        for old_fn in fns:
            old_all = sorted(set(old_fn["all"]))  # type: ignore[arg-type]
            if not old_all:
                continue
            key = (path, str(old_fn["name"]), int(old_fn["occurrence"]))  # type: ignore[arg-type]
            new_fn = after_index.get(key)
            if new_fn is not None:
                matched_after_keys.add(key)
                if new_fn["all"]:
                    continue
                new_latest = sorted(set(new_fn["latest"]))  # type: ignore[arg-type]
                if new_latest:
                    candidate_acs = set(old_fn["acs"]) | set(new_fn["acs"])  # type: ignore[arg-type]
                    downgrades.append(
                        {
                            "file": path,
                            "line": new_fn["line"],
                            "function": old_fn["name"],
                            "kind": "in-file",
                            "from_helpers": old_all,
                            "to_helpers": new_latest,
                            "spec_acs": sorted(candidate_acs & spec_018_acs),
                        }
                    )
                    files_with_fn_downgrade.add(path)
                else:
                    unmatched_before.append((path, old_fn))
            else:
                unmatched_before.append((path, old_fn))

    # Build pool of unmatched `after` functions across all files keyed by name.
    unmatched_after_by_name: dict[str, list[tuple[str, dict[str, object]]]] = collections.defaultdict(list)
    for path, fns in sorted(after_funcs.items()):
        for fn in fns:
            key = (path, str(fn["name"]), int(fn["occurrence"]))  # type: ignore[arg-type]
            if key not in matched_after_keys:
                unmatched_after_by_name[str(fn["name"])].append((path, fn))

    # Pass B: cross-file moves and deleted-or-renamed `all`-version tests.
    for old_path, old_fn in unmatched_before:
        fname = str(old_fn["name"])
        old_all = sorted(set(old_fn["all"]))  # type: ignore[arg-type]
        candidates = unmatched_after_by_name.get(fname, [])
        # Prefer a candidate that still has `all` (lossless cross-file move).
        kept_idx = next((i for i, (_, cf) in enumerate(candidates) if cf["all"]), None)
        if kept_idx is not None:
            candidates.pop(kept_idx)
            continue
        # Next prefer a candidate that moved to `latest` (cross-file downgrade).
        lat_idx = next((i for i, (_, cf) in enumerate(candidates) if cf["latest"]), None)
        if lat_idx is not None:
            new_path, new_fn = candidates.pop(lat_idx)
            candidate_acs = set(old_fn["acs"]) | set(new_fn["acs"])  # type: ignore[arg-type]
            downgrades.append(
                {
                    "file": new_path,
                    "line": new_fn["line"],
                    "function": fname,
                    "kind": "cross-file" if new_path != old_path else "in-file",
                    "from_helpers": old_all,
                    "to_helpers": sorted(set(new_fn["latest"])),  # type: ignore[arg-type]
                    "spec_acs": sorted(candidate_acs & spec_018_acs),
                }
            )
            files_with_fn_downgrade.add(old_path)
            files_with_fn_downgrade.add(new_path)
            continue
        # Only report deleted-or-renamed if the file lost `all` calls (not a rename preserving `all`).
        b_all, _ = before_file_helpers.get(old_path, (0, 0))
        a_all, a_lat = after_file_helpers.get(old_path, (0, 0))
        if old_path not in after_file_helpers or a_all < b_all:
            # If the file itself kept `latest` calls after a rename, Pass C handles it if not skipped.
            if old_path in after_file_helpers and a_lat > 0 and old_fn["acs"] == set():
                continue
            downgrades.append(
                {
                    "file": old_path,
                    "line": old_fn["line"],
                    "function": fname,
                    "kind": "deleted-or-renamed",
                    "from_helpers": old_all,
                    "to_helpers": ["<removed>"],
                    "spec_acs": sorted(set(old_fn["acs"]) & spec_018_acs),  # type: ignore[arg-type]
                }
            )
            files_with_fn_downgrade.add(old_path)

    # Pass C: per-file fallback for renamed tests where file dropped `all` and gained `latest`.
    for path, (b_all, _b_lat) in sorted(before_file_helpers.items()):
        if path in files_with_fn_downgrade:
            continue
        a_all, a_lat = after_file_helpers.get(path, (0, 0))
        if b_all > a_all and a_lat > 0:
            old_t, new_t = file_texts.get(path, ("", ""))
            matched_acs = sorted(extract_ac_ids("", old_t + "\n" + new_t) & spec_018_acs)
            downgrades.append(
                {
                    "file": path,
                    "line": 1,
                    "function": "<file-level>",
                    "kind": "in-file",
                    "from_helpers": ["all"],
                    "to_helpers": ["latest"],
                    "spec_acs": matched_acs,
                }
            )
    return downgrades


def main() -> None:
    repo, head_arg, as_json, range_arg = parse_args(sys.argv[1:])
    if not pathlib.Path(repo).is_dir():
        die(f"repo directory does not exist: {repo!r}")

    range_label, base_sha, head_sha, cmp_base = resolve_refs(repo, head_arg, range_arg)
    changes = get_name_status(repo, cmp_base, head_sha)
    numstat = get_numstat(repo, cmp_base, head_sha)

    deleted_test_lines = 0
    assertion_files: list[dict[str, object]] = []
    before_assert_total = 0
    after_assert_total = 0

    sup_added = 0
    sup_removed = 0
    sup_added_sites: list[dict[str, object]] = []

    crate_tests: dict[str, dict[str, int]] = collections.defaultdict(lambda: {"before": 0, "after": 0, "net": 0})

    before_funcs: dict[str, list[dict[str, object]]] = {}
    after_funcs: dict[str, list[dict[str, object]]] = {}
    file_texts: dict[str, tuple[str, str]] = {}
    before_file_helpers: dict[str, tuple[int, int]] = {}
    after_file_helpers: dict[str, tuple[int, int]] = {}

    blob_specs: list[str] = []
    for status, path in changes:
        ext = pathlib.PurePosixPath(path).suffix
        if ext in RUST_EXTS or ext in CPP_EXTS:
            if status != "A":
                blob_specs.append(f"{cmp_base}:{path}")
            if status != "D":
                blob_specs.append(f"{head_sha}:{path}")
    blobs = read_blobs(repo, blob_specs)

    for status, path in changes:
        ext = pathlib.PurePosixPath(path).suffix
        test_file = is_test_file(path)
        if test_file and path in numstat:
            deleted_test_lines += numstat[path][1]

        old_text = blobs.get(f"{cmp_base}:{path}", "") if status != "A" else ""
        new_text = blobs.get(f"{head_sha}:{path}", "") if status != "D" else ""

        # Check 2: Suppressions (Rust + C/C++)
        if ext in RUST_EXTS or ext in CPP_EXTS:
            old_sup = extract_suppressions(path, old_text) if old_text else []
            new_sup = extract_suppressions(path, new_text) if new_text else []
            old_ctr = collections.Counter(s for _, s in old_sup)
            new_ctr = collections.Counter(s for _, s in new_sup)
            added_ctr = new_ctr - old_ctr
            removed_ctr = old_ctr - new_ctr
            sup_added += sum(added_ctr.values())
            sup_removed += sum(removed_ctr.values())
            remaining_to_report = added_ctr.copy()
            new_sites: list[dict[str, object]] = []
            # Iterate in reverse so duplicate added suppressions report the later line.
            for line, snippet in reversed(new_sup):
                if remaining_to_report[snippet] > 0:
                    new_sites.append({"file": path, "line": line, "snippet": snippet})
                    remaining_to_report[snippet] -= 1
            new_sites.sort(key=lambda x: (int(x["line"]), str(x["snippet"])))  # type: ignore[arg-type]
            sup_added_sites.extend(new_sites)

        if ext not in RUST_EXTS:
            continue

        # Check 1: Assertion delta (test files or src files containing #[cfg(test)])
        old_no_str = strip_rust(old_text, keep_strings=False) if old_text else ""
        new_no_str = strip_rust(new_text, keep_strings=False) if new_text else ""
        if test_file:
            old_scope_no = old_no_str
            new_scope_no = new_no_str
            old_scope_str = strip_rust(old_text, keep_strings=True) if old_text else ""
            new_scope_str = strip_rust(new_text, keep_strings=True) if new_text else ""
            relevant = True
        else:
            old_spans = extract_cfg_test_spans(old_no_str) if old_no_str else []
            new_spans = extract_cfg_test_spans(new_no_str) if new_no_str else []
            old_scope_no = slice_spans(old_no_str, old_spans) if old_spans else ""
            new_scope_no = slice_spans(new_no_str, new_spans) if new_spans else ""
            old_with_str = strip_rust(old_text, keep_strings=True) if old_spans else ""
            new_with_str = strip_rust(new_text, keep_strings=True) if new_spans else ""
            old_scope_str = slice_spans(old_with_str, old_spans) if old_spans else ""
            new_scope_str = slice_spans(new_with_str, new_spans) if new_spans else ""
            relevant = bool(old_spans or new_spans)

        if relevant:
            b_cnt = count_assertions(old_scope_no, old_scope_str)
            a_cnt = count_assertions(new_scope_no, new_scope_str)
            b_tot = total_assertions(b_cnt)
            a_tot = total_assertions(a_cnt)
            before_assert_total += b_tot
            after_assert_total += a_tot
            if status == "D" or b_cnt != a_cnt:
                assertion_files.append(
                    {
                        "path": path,
                        "status": status,
                        "before": b_cnt,
                        "after": a_cnt,
                        "net_total": a_tot - b_tot,
                    }
                )

        # Check 3: #[test] count delta per crate
        old_t = len(RUST_TEST_ATTR_RE.findall(old_no_str)) if old_no_str else 0
        new_t = len(RUST_TEST_ATTR_RE.findall(new_no_str)) if new_no_str else 0
        if old_t != 0 or new_t != 0:
            cr = crate_of(path)
            crate_tests[cr]["before"] += old_t
            crate_tests[cr]["after"] += new_t
            crate_tests[cr]["net"] = crate_tests[cr]["after"] - crate_tests[cr]["before"]

        # Check 4: Collect restic 0.18.0 helper info across all changed .rs files (incl. src/ #[cfg(test)])
        if old_text or new_text:
            file_texts[path] = (old_text, new_text)
            if old_text:
                fns, wrappers = parse_rust_functions(old_text, old_no_str)
                before_funcs[path] = fns
                extra_all = sum(len(fn["all"]) for fn in fns) if wrappers else len(ALL_HELPER_RE.findall(old_no_str))
                before_file_helpers[path] = (extra_all, len(LATEST_HELPER_RE.findall(old_no_str)))
            if new_text:
                fns, wrappers = parse_rust_functions(new_text, new_no_str)
                after_funcs[path] = fns
                extra_all = sum(len(fn["all"]) for fn in fns) if wrappers else len(ALL_HELPER_RE.findall(new_no_str))
                after_file_helpers[path] = (extra_all, len(LATEST_HELPER_RE.findall(new_no_str)))

    spec_018_acs = parse_spec_018_acs(repo, head_sha)
    downgrades = detect_018_downgrades(
        spec_018_acs,
        before_funcs,
        after_funcs,
        file_texts,
        before_file_helpers,
        after_file_helpers,
    )

    total_test_before = sum(c["before"] for c in crate_tests.values())
    total_test_after = sum(c["after"] for c in crate_tests.values())
    total_test_net = total_test_after - total_test_before

    flags: list[str] = []
    if after_assert_total - before_assert_total < 0:
        flags.append("NET_ASSERTION_DROP")
    if sup_added > 0:
        flags.append("SUPPRESSIONS_ADDED")
    if total_test_net < 0 or any(c["net"] < 0 for c in crate_tests.values()):
        flags.append("TEST_COUNT_DROP")
    if any(bool(dg["spec_acs"]) for dg in downgrades):
        flags.append("SPEC_018_CONFLICT")
    if deleted_test_lines > 500:
        flags.append("LARGE_TEST_REFACTOR")

    dossier: dict[str, object] = {
        "range": range_label,
        "base": base_sha,
        "merge_base": cmp_base,
        "head": head_sha,
        "files_changed": len(changes),
        "deleted_test_lines": deleted_test_lines,
        "flags": flags,
        "assertion_delta": {
            "before_total": before_assert_total,
            "after_total": after_assert_total,
            "net_total": after_assert_total - before_assert_total,
            "files": assertion_files,
        },
        "suppressions": {
            "added": sup_added,
            "removed": sup_removed,
            "net": sup_added - sup_removed,
            "added_sites": sup_added_sites,
        },
        "test_counts": {
            "total": {
                "before": total_test_before,
                "after": total_test_after,
                "net": total_test_net,
            },
            "crates": dict(crate_tests),
        },
        "restic_018_check": {
            "spec_acs_count": len(spec_018_acs),
            "downgrades": downgrades,
        },
    }

    if as_json:
        print(json.dumps(dossier, indent=2))
    else:
        print(render_markdown(dossier), end="")


if __name__ == "__main__":
    main()
PY
