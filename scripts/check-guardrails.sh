#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Mechanical guardrail lints for public copy and single-pipeline tool ownership:
#   1. Public texts (README.md, site/src/content/**/*.md, .astro templates, site/src/i18n/*.ts,
#      and new docs/releases/v*.md notes) must not contain forbidden glossary terms, third-party
#      backup tool comparisons, or internal jargon/anti-patterns (`MVP`, `secret-free`, ...).
#   2. Single pipeline / tool ownership: no `.js`/`.mjs`/`.cjs` files under site/src/ (pure TS),
#      and no Markdown renderer crates in Rust workspace Cargo.toml files.
# Checks the workspace at $1 (default: repository root). Part of `just _static-checks`.
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
root="${1:-"$here/.."}"

python3 - "$root" <<'PY'
import pathlib
import re
import sys

root = pathlib.Path(sys.argv[1]).resolve()
failures: list[str] = []

HISTORICAL_RELEASES = {"v0.4.0.md", "v0.5.0.md", "v0.5.1.md", "v0.6.0.md"}

COPY_RULES: list[tuple[str, re.Pattern[str]]] = [
    (
        "forbidden glossary term",
        re.compile(
            r"\b(?:profile|profiles|profil|advanced[- ]mode|advanced[- ]modus|backup[- ]?job|job|jobs|ignore[- ]?(?:file|files|list|rule|rules|pattern|patterns|datei|liste|regel|regeln))\b",
            re.IGNORECASE,
        ),
    ),
    (
        "third-party comparison/tool name",
        re.compile(
            r"\b(?:Déjà\s+Dup|Deja\s+Dup|Vorta|Backrest|Pika\s+Backup|BorgBackup|Borgmatic|Kopia|Duplicati|Duplicity|Timeshift|Restic\s+Browser|Back\s+In\s+Time|BackInTime)\b",
        ),
    ),
    (
        "internal jargon / anti-pattern",
        re.compile(
            r"\b(?:MVP|secret-free|zero-knowledge|game-changer)\b",
            re.IGNORECASE,
        ),
    ),
]

MARKDOWN_CRATES = ("pulldown-cmark", "comrak", "markdown", "cmark-gfm", "markdown-it")

FENCE_RE = re.compile(r"^\s*(```|~~~)")
INLINE_CODE_RE = re.compile(r"`[^`]*`")
HTML_COMMENT_RE = re.compile(r"<!--.*?-->", re.DOTALL)
URL_RE = re.compile(r"https?://\S+")


def strip_astro_frontmatter(text: str) -> list[tuple[int, str]]:
    lines = text.splitlines()
    if lines and lines[0].strip() == "---":
        for idx in range(1, len(lines)):
            if lines[idx].strip() == "---":
                return [(i + 1, lines[i]) for i in range(idx + 1, len(lines))]
    return [(i + 1, line) for i, line in enumerate(lines)]


def strip_md_frontmatter(text: str) -> list[tuple[int, str]]:
    lines = text.splitlines()
    if lines and lines[0].strip() == "---":
        for idx in range(1, len(lines)):
            if lines[idx].strip() == "---":
                # Keep `title:` / `description:` lines checked; skip YAML delimiters/keys like slugs.
                kept: list[tuple[int, str]] = []
                for i in range(1, idx):
                    if lines[i].lstrip().startswith(("title:", "description:")):
                        kept.append((i + 1, lines[i]))
                kept.extend((i + 1, lines[i]) for i in range(idx + 1, len(lines)))
                return kept
    return [(i + 1, line) for i, line in enumerate(lines)]


def check_public_copy(path: pathlib.Path) -> None:
    rel = path.relative_to(root).as_posix()
    raw = HTML_COMMENT_RE.sub("", path.read_text(encoding="utf-8"))
    if path.suffix == ".astro":
        numbered = strip_astro_frontmatter(raw)
    elif path.suffix == ".md":
        numbered = strip_md_frontmatter(raw)
    elif path.suffix == ".ts":
        numbered = [
            (i + 1, line)
            for i, line in enumerate(raw.splitlines())
            if not line.lstrip().startswith(("//", "import "))
        ]
    else:
        numbered = list(enumerate(raw.splitlines(), start=1))

    in_fence = False
    for lineno, line in numbered:
        if path.suffix in (".md", ".astro") and FENCE_RE.match(line):
            in_fence = not in_fence
            continue
        if in_fence:
            continue
        no_inline = INLINE_CODE_RE.sub(" ", line) if path.suffix == ".md" else line
        cleaned = URL_RE.sub(" ", no_inline)
        for label, pat in COPY_RULES:
            m = pat.search(cleaned)
            if m:
                failures.append(f"{rel}:{lineno}: {label} '{m.group(0)}' in public copy")


# 1. Public copy targets
public_files: list[pathlib.Path] = []
readme = root / "README.md"
if readme.is_file():
    public_files.append(readme)

site_src = root / "site" / "src"
if site_src.is_dir():
    for sub in ("content", "pages", "components", "layouts"):
        d = site_src / sub
        if d.is_dir():
            public_files.extend(sorted(d.rglob("*.md")))
            public_files.extend(sorted(d.rglob("*.astro")))
    i18n_dir = site_src / "i18n"
    if i18n_dir.is_dir():
        for ts_file in sorted(i18n_dir.glob("*.ts")):
            if not ts_file.name.endswith(".test.ts"):
                public_files.append(ts_file)

releases_dir = root / "docs" / "releases"
if releases_dir.is_dir():
    for p in sorted(releases_dir.glob("v*.md")):
        if p.name not in HISTORICAL_RELEASES:
            public_files.append(p)

for p in public_files:
    check_public_copy(p)

# 2a. Tool ownership: no .js/.mjs/.cjs under site/src/
if site_src.is_dir():
    for ext in ("*.js", "*.mjs", "*.cjs"):
        for js_file in sorted(site_src.rglob(ext)):
            rel = js_file.relative_to(root).as_posix()
            failures.append(f"{rel}: JavaScript file under site/src/; use TypeScript (.ts) instead")

# 2b. Single pipeline: no duplicate Markdown renderer crates in Rust Cargo.toml files
cargo_files: list[pathlib.Path] = []
if (root / "Cargo.toml").is_file():
    cargo_files.append(root / "Cargo.toml")
for p in sorted(root.glob("*/Cargo.toml")):
    cargo_files.append(p)

crate_alt = "|".join(re.escape(c) for c in MARKDOWN_CRATES)
dep_re = re.compile(
    rf"(?:^\s*(?:{crate_alt})(?:\.workspace)?\s*=|^\s*\[(?:[\w-]+\.)*dependencies\.(?:{crate_alt})\]|\bpackage\s*=\s*[\"'](?:{crate_alt})[\"'])",
    re.MULTILINE,
)
for cargo in cargo_files:
    text = cargo.read_text(encoding="utf-8")
    for m in dep_re.finditer(text):
        lineno = text[: m.start()].count("\n") + 1
        rel = cargo.relative_to(root).as_posix()
        failures.append(
            f"{rel}:{lineno}: Markdown renderer crate violates single-pipeline rule (use site/ Astro pipeline): {m.group(0).strip()}"
        )

# 3. No clippy-lint weakening flags in justfile, .cargo/, .github/, or .devcontainer/
def has_weakening_flag(text: str) -> str | None:
    lines = text.splitlines()
    tokens: list[tuple[int, str]] = []
    for idx, line in enumerate(lines):
        normalised = re.sub(r"[\"'()\[\],\\]", " ", line)
        for tok in normalised.split():
            tokens.append((idx, tok))
    def lowered(lint: str) -> bool:
        return lint.startswith("clippy") or lint == "warnings"
    for i, (idx, tok) in enumerate(tokens):
        if tok.startswith("--cap-lints"):
            return lines[idx].strip()
        if tok in ("-A", "--allow", "-W", "--warn") and i + 1 < len(tokens) and lowered(tokens[i + 1][1]):
            return lines[idx].strip()
        for prefix in ("-A", "--allow=", "-W", "--warn="):
            if tok.startswith(prefix) and lowered(tok[len(prefix):]):
                return lines[idx].strip()
    return None

ci_files: list[pathlib.Path] = []
if (root / "justfile").is_file():
    ci_files.append(root / "justfile")
for ci_dir in (".cargo", ".github", ".devcontainer"):
    d = root / ci_dir
    if d.is_dir():
        ci_files.extend(p for p in sorted(d.rglob("*")) if not p.is_symlink() and p.is_file())
for path in ci_files:
    try:
        text = path.read_text(encoding="utf-8")
    except UnicodeDecodeError:
        continue
    hit = has_weakening_flag(text)
    if hit:
        rel = path.relative_to(root).as_posix()
        failures.append(f"{rel}: weakens clippy/rust lints: {hit}")

if failures:
    for err in failures:
        print(err, file=sys.stderr)
    sys.exit(1)
PY
