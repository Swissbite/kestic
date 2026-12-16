#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Stages all `po/<lang>/kestic.po` catalogs into `<stage_dir>/<lang>.po` + `<stage_dir>/LINGUAS`,
# generating Swiss/Liechtenstein German (`de_CH` and `de_LI`) from `po/de/kestic.po` via msgfilter
# (`ß` -> `ss`, `„…“` -> `«…»`, and percent pattern `%1%`) unless manually overridden under `po/`.
# Usage: scripts/po-generate-variants.sh <po_dir> <stage_dir>
set -euo pipefail

po_dir="${1:?usage: $0 <po_dir> <stage_dir>}"
stage_dir="${2:?usage: $0 <po_dir> <stage_dir>}"

rm -rf "$stage_dir"
mkdir -p "$stage_dir"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

langs=()
while IFS= read -r po_file; do
    lang="$(basename -- "$(dirname -- "$po_file")")"
    cp "$po_file" "$stage_dir/$lang.po"
    langs+=("$lang")
done < <(find "$po_dir" -mindepth 2 -maxdepth 2 -type f -name 'kestic.po' | LC_ALL=C sort)

if [ -f "$po_dir/de/kestic.po" ]; then
    LC_ALL=C.UTF-8 msgfilter --keep-header -i "$po_dir/de/kestic.po" \
        sed -e 's/ß/ss/g' -e 's/„/«/g' -e 's/“/»/g' > "$tmp/de_ch_filtered.po"

    generate_variant() {
        local variant="$1" team="$2"
        if [ -f "$po_dir/$variant/kestic.po" ]; then
            return
        fi
        cat > "$tmp/override-$variant.po" <<EOF
msgid ""
msgstr ""
"Project-Id-Version: kestic 0.1.0\n"
"Report-Msgid-Bugs-To: https://github.com/Swissbite/kestic/issues\n"
"POT-Creation-Date: 2026-01-01 00:00+0000\n"
"PO-Revision-Date: 2026-01-01 00:00+0000\n"
"Last-Translator: Kestic build\n"
"Language-Team: $team\n"
"Language: $variant\n"
"MIME-Version: 1.0\n"
"Content-Type: text/plain; charset=UTF-8\n"
"Content-Transfer-Encoding: 8bit\n"
"Plural-Forms: nplurals=2; plural=(n != 1);\n"

msgid "%1%"
msgstr "%1%"
EOF
        msgcat --use-first "$tmp/override-$variant.po" "$tmp/de_ch_filtered.po" \
            -o "$stage_dir/$variant.po"
        langs+=("$variant")
    }

    generate_variant "de_CH" "German (Switzerland)"
    generate_variant "de_LI" "German (Liechtenstein)"
fi

printf '%s\n' "${langs[@]}" | LC_ALL=C sort -u > "$stage_dir/LINGUAS"
