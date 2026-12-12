#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Static check for GitHub Actions workflows: any job with `container:` uses `/bin/sh` (often dash)
# unless `shell: bash` is set on the step or via `defaults.run.shell`. Flags `run:` scripts in
# container jobs that rely on Bash-only syntax or builtins without `shell: bash`.
# Checks the workspace at $1 (default: repository root). Part of `just _static-checks`.
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
root="${1:-"$here/../.."}"

python3 - "$root" <<'PY'
import pathlib
import re
import sys

root = pathlib.Path(sys.argv[1]).resolve()
wf_dir = root / ".github" / "workflows"
if not wf_dir.is_dir():
    sys.exit(0)

BASH_PATTERNS: list[tuple[str, re.Pattern[str]]] = [
    ("shopt", re.compile(r"(?:^|[\s;|&(])shopt\b")),
    ("pipefail", re.compile(r"(?:^|[\s;|&(])set\b[^\n]*pipefail\b")),
    ("bash array assignment", re.compile(r"(?:^|[\s;|&(])[A-Za-z_][A-Za-z0-9_]*\+?=\(")),
    ("bash array expansion", re.compile(r"\$\{#?[A-Za-z_][A-Za-z0-9_]*\[[^\]]+\]\}")),
    ("declare/local -a/-A", re.compile(r"(?:^|[\s;|&(])(?:declare|typeset|local)\s+-[a-zA-Z]*[aA]\b")),
    ("mapfile/readarray", re.compile(r"(?:^|[\s;|&(])(?:mapfile|readarray)\b")),
    ("read -a", re.compile(r"(?:^|[\s;|&(])read\b[^\n]*\s-[a-zA-Z]*a\b")),
    ("[[ ... ]]", re.compile(r"(?:^|[\s;|&(!])\[\[(?=\s)")),
    ("process substitution", re.compile(r"(?:<|>)\(")),
    ("here-string <<<", re.compile(r"<<<")),
    ("source builtin", re.compile(r"(?:^|[\s;|&])source\s+")),
    ("function keyword", re.compile(r"(?:^|[\s;|&])function\s+[A-Za-z_][A-Za-z0-9_]*")),
    ("indirect expansion", re.compile(r"\$\{![A-Za-z_]")),
]

GHA_EXPR_RE = re.compile(r"\$\{\{.*?\}\}")
BLOCK_SCALAR_RE = re.compile(r"^[|>](?:[+-]?[0-9]*|[0-9]*[+-]?)$")


def clean_yaml_scalar(val: str) -> str:
    val = val.strip()
    if "#" in val and not (val.startswith("'") or val.startswith('"')):
        val = val.split("#", 1)[0].strip()
    if len(val) >= 2 and ((val[0] == "'" and val[-1] == "'") or (val[0] == '"' and val[-1] == '"')):
        val = val[1:-1]
    return val.strip()


def find_bash_feature(script_lines: list[tuple[int, str]]) -> tuple[int, str] | None:
    for lineno, raw in script_lines:
        stripped = GHA_EXPR_RE.sub("EXPR", raw)
        s = stripped.lstrip()
        if not s or s.startswith("#"):
            continue
        for label, pat in BASH_PATTERNS:
            if pat.search(stripped):
                return lineno, label
    return None


def scan_workflow(path: pathlib.Path) -> list[str]:
    lines = path.read_text(encoding="utf-8").splitlines()
    rel = path.relative_to(root).as_posix()
    errors: list[str] = []

    workflow_shell = ""
    in_jobs = False
    section = ""
    in_wf_defaults_run = False

    job_name = ""
    job_has_container = False
    job_shell = ""
    in_job_defaults = False
    in_job_defaults_run = False
    in_steps = False
    steps_indent = -1

    step_active = False
    step_name = ""
    step_shell = ""
    step_run_start = 0
    step_run_lines: list[tuple[int, str]] = []
    step_indent = -1

    scalar_mode = ""  # "", "block", "plain"
    scalar_key_indent = -1
    scalar_content_indent = -1

    def flush_step() -> None:
        nonlocal step_active, step_name, step_shell, step_run_start, step_run_lines
        nonlocal scalar_mode, scalar_key_indent, scalar_content_indent
        if not step_active:
            return
        resolved = step_shell or job_shell or workflow_shell
        if job_has_container and step_run_lines and resolved != "bash":
            hit = find_bash_feature(step_run_lines)
            if hit is not None:
                lineno, label = hit
                who = step_name or f"line {step_run_start}"
                shell_desc = resolved or "default (/bin/sh)"
                errors.append(
                    f"{rel}:{lineno}: container job '{job_name}' step ({who}) uses Bash feature '{label}' with shell {shell_desc}; set `shell: bash`"
                )
        step_active = False
        step_name = ""
        step_shell = ""
        step_run_start = 0
        step_run_lines = []
        scalar_mode = ""
        scalar_key_indent = -1
        scalar_content_indent = -1

    def reset_job() -> None:
        nonlocal job_name, job_has_container, job_shell, in_job_defaults, in_job_defaults_run
        nonlocal in_steps, steps_indent, step_indent
        flush_step()
        job_name = ""
        job_has_container = False
        job_shell = ""
        in_job_defaults = False
        in_job_defaults_run = False
        in_steps = False
        steps_indent = -1
        step_indent = -1

    for idx, raw in enumerate(lines, start=1):
        stripped = raw.strip()
        indent = len(raw) - len(raw.lstrip(" "))

        if scalar_mode:
            if not stripped:
                if scalar_mode == "block":
                    step_run_lines.append((idx, ""))
                continue
            if indent > scalar_key_indent:
                if scalar_content_indent < 0:
                    scalar_content_indent = indent
                if indent >= scalar_content_indent:
                    step_run_lines.append((idx, raw[scalar_content_indent:]))
                    continue
            scalar_mode = ""
            scalar_key_indent = -1
            scalar_content_indent = -1

        if not stripped or stripped.startswith("#"):
            continue

        if indent == 0:
            reset_job()
            in_jobs = False
            in_wf_defaults_run = False
            key = stripped.split(":", 1)[0].strip()
            section = key
            if key == "jobs":
                in_jobs = True
            continue

        if not in_jobs:
            if section == "defaults":
                if indent == 2 and stripped.startswith("run:"):
                    in_wf_defaults_run = True
                elif indent <= 2:
                    in_wf_defaults_run = False
                elif in_wf_defaults_run and stripped.startswith("shell:"):
                    workflow_shell = clean_yaml_scalar(stripped.split(":", 1)[1])
            continue

        # Inside `jobs:`
        if indent == 2 and ":" in stripped and not stripped.startswith("-"):
            reset_job()
            job_name = stripped.split(":", 1)[0].strip()
            continue

        if not job_name:
            continue

        if in_steps:
            is_dash = stripped.startswith("- ") or stripped == "-"
            if indent < steps_indent or (indent == steps_indent and not is_dash):
                flush_step()
                in_steps = False
                steps_indent = -1
                step_indent = -1
            else:
                if is_dash and (step_indent < 0 or indent <= step_indent):
                    flush_step()
                    step_active = True
                    step_indent = indent
                    after_dash = stripped[1:].strip()
                    if not after_dash:
                        continue
                    stripped = after_dash
                    indent = indent + 2

                if not step_active:
                    continue

                if stripped.startswith("name:"):
                    step_name = clean_yaml_scalar(stripped.split(":", 1)[1])
                elif stripped.startswith("shell:"):
                    step_shell = clean_yaml_scalar(stripped.split(":", 1)[1])
                elif stripped.startswith("run:"):
                    rhs = stripped.split(":", 1)[1].strip()
                    step_run_start = idx
                    if BLOCK_SCALAR_RE.match(rhs):
                        scalar_mode = "block"
                        scalar_key_indent = indent
                        scalar_content_indent = -1
                    elif not rhs:
                        scalar_mode = "plain"
                        scalar_key_indent = indent
                        scalar_content_indent = -1
                    else:
                        step_run_lines.append((idx, clean_yaml_scalar(rhs)))
                continue

        if indent == 4:
            if stripped.startswith("steps:"):
                in_steps = True
                steps_indent = indent
                step_indent = -1
                in_job_defaults = False
                in_job_defaults_run = False
            elif stripped.startswith("container:"):
                job_has_container = True
                in_job_defaults = False
                in_job_defaults_run = False
            elif stripped.startswith("defaults:"):
                in_job_defaults = True
                in_job_defaults_run = False
            else:
                in_job_defaults = False
                in_job_defaults_run = False
            continue

        if in_job_defaults:
            if indent == 6 and stripped.startswith("run:"):
                in_job_defaults_run = True
            elif indent <= 6:
                in_job_defaults_run = False
            elif in_job_defaults_run and indent >= 8 and stripped.startswith("shell:"):
                job_shell = clean_yaml_scalar(stripped.split(":", 1)[1])

    flush_step()
    return errors


all_errors: list[str] = []
for wf in sorted(list(wf_dir.glob("*.yml")) + list(wf_dir.glob("*.yaml"))):
    all_errors.extend(scan_workflow(wf))

if all_errors:
    for err in all_errors:
        print(err, file=sys.stderr)
    sys.exit(1)
PY
