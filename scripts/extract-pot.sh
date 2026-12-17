#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Extracts all translatable strings from production Rust, QML, AppStream metainfo, desktop
# entries, notification config, and screenshot captions into a deterministic UTF-8 `.pot` file.
# Usage: scripts/extract-pot.sh <workspace_root> <out_pot>
set -euo pipefail

root="${1:?usage: $0 <workspace_root> <out_pot>}"
out_pot="${2:?usage: $0 <workspace_root> <out_pot>}"
root="$(cd -- "$root" && pwd)"
out_dir="$(cd -- "$(dirname -- "$out_pot")" && pwd)"
out_pot="$out_dir/$(basename -- "$out_pot")"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

(
    cd -- "$root"

    mapfile -t rust_files < <(
        find daemon/src gui/src i18n/src -type f -name '*.rs' \
            ! -name 'tests.rs' ! -name '*_tests.rs' \
            | LC_ALL=C sort
    )
    mapfile -t qml_files < <(
        find gui/src -type f -name '*.qml' | LC_ALL=C sort
    )

    if ! xgettext --from-code=UTF-8 --language=C \
        --keyword=i18n:1 --keyword=i18n_noop:1 \
        --keyword=i18np_noop:1,2 --keyword=i18np:1,2 \
        --add-location=file --sort-by-file \
        -o "$tmp/raw.pot" -- "${rust_files[@]}" 2>"$tmp/xgettext-rust.err"; then
        cat "$tmp/xgettext-rust.err" >&2
        exit 1
    fi

    if ! xgettext --from-code=UTF-8 --language=JavaScript \
        --keyword=i18n:1 --keyword=i18np:1,2 \
        --add-location=file --sort-by-file -j \
        -o "$tmp/raw.pot" -- "${qml_files[@]}" 2>"$tmp/xgettext-qml.err"; then
        cat "$tmp/xgettext-qml.err" >&2
        exit 1
    fi
    if [ -s "$tmp/xgettext-qml.err" ]; then
        cat "$tmp/xgettext-qml.err" >&2
        exit 1
    fi

    xgettext --from-code=UTF-8 \
        --add-location=file --sort-by-file -j \
        -o "$tmp/raw.pot" packaging/net.daester.Kestic.metainfo.xml

    xgettext --from-code=UTF-8 --language=Desktop \
        --add-location=file --sort-by-file -j \
        -o "$tmp/raw.pot" \
        packaging/net.daester.Kestic.desktop \
        packaging/net.daester.Kestic.daemon.desktop \
        packaging/kestic.notifyrc

    python3 - "$root/packaging/screenshots.tsv" "$tmp/shots.pot" <<'PY'
import pathlib, sys

tsv = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
out = [
    'msgid ""',
    'msgstr ""',
    '"MIME-Version: 1.0\\n"',
    '"Content-Type: text/plain; charset=UTF-8\\n"',
    '"Content-Transfer-Encoding: 8bit\\n"',
    "",
]
for line in tsv.splitlines():
    if not line or line.startswith("#"):
        continue
    parts = line.split("\t")
    if len(parts) >= 3 and parts[2]:
        escaped = parts[2].replace("\\", "\\\\").replace('"', '\\"')
        out.append("#: packaging/screenshots.tsv")
        out.append(f'msgid "{escaped}"')
        out.append('msgstr ""')
        out.append("")
pathlib.Path(sys.argv[2]).write_text("\n".join(out), encoding="utf-8")
PY

    msgcat --use-first --sort-by-file "$tmp/raw.pot" "$tmp/shots.pot" -o "$tmp/merged.pot"
)

python3 - "$tmp/merged.pot" "$out_pot" <<'PY'
import os, pathlib, sys

merged = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
lines = merged.splitlines()
# Drop the generated header block (up to the first blank line after `msgid ""`).
body_start = 0
for idx, line in enumerate(lines):
    if line == "":
        body_start = idx + 1
        break

header = """# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: GPL-3.0-or-later
#, fuzzy
msgid ""
msgstr ""
"Project-Id-Version: kestic\\n"
"Report-Msgid-Bugs-To: https://github.com/Swissbite/kestic/issues\\n"
"POT-Creation-Date: 2026-01-01 00:00+0000\\n"
"PO-Revision-Date: YEAR-MO-DA HO:MI+ZONE\\n"
"Last-Translator: FULL NAME <EMAIL@ADDRESS>\\n"
"Language-Team: LANGUAGE <LL@li.org>\\n"
"Language: \\n"
"MIME-Version: 1.0\\n"
"Content-Type: text/plain; charset=UTF-8\\n"
"Content-Transfer-Encoding: 8bit\\n"
"Plural-Forms: nplurals=INTEGER; plural=EXPRESSION;\\n"
"""

body = "\n".join(lines[body_start:]).rstrip() + "\n"
out_path = pathlib.Path(sys.argv[2])
tmp_out = out_path.with_name(f".{out_path.name}.tmp.{os.getpid()}")
try:
    tmp_out.write_text(header + "\n" + body, encoding="utf-8")
    tmp_out.replace(out_path)
finally:
    tmp_out.unlink(missing_ok=True)
PY
