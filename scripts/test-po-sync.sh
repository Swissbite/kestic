#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Tests `scripts/po-sync.sh` and the `just po-sync` recipe (issue #807).
# Part of `just _static-checks`.
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd -- "$here/.." && pwd)"
sync_script="$here/po-sync.sh"

failures=0
fail() {
    echo "FAIL: $1" >&2
    failures=$((failures + 1))
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

if [ ! -x "$sync_script" ]; then
    fail "$sync_script is missing or not executable"
else
    cat > "$tmp/kestic.pot" <<'POT'
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: GPL-3.0-or-later
#, fuzzy
msgid ""
msgstr ""
"Project-Id-Version: kestic\n"
"MIME-Version: 1.0\n"
"Content-Type: text/plain; charset=UTF-8\n"
"Content-Transfer-Encoding: 8bit\n"

#: gui/src/Z.qml:99
msgid "Backup completed successfully"
msgstr ""

#: gui/src/A.qml:12
msgid "Alpha message"
msgstr ""
POT

    cat > "$tmp/kestic.po" <<'PO'
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: GPL-3.0-or-later
msgid ""
msgstr ""
"Project-Id-Version: kestic\n"
"Language: de\n"
"MIME-Version: 1.0\n"
"Content-Type: text/plain; charset=UTF-8\n"
"Content-Transfer-Encoding: 8bit\n"

#: gui/src/Z.qml:99
msgid "Backup completed successful"
msgstr "Sicherung erfolgreich abgeschlossen"

#: gui/src/A.qml:12
msgid "Alpha message"
msgstr "Alpha-Nachricht"

#: gui/src/Old.qml:5
msgid "Removed string"
msgstr "Entfernte Zeichenkette"
PO

    "$sync_script" "$tmp/kestic.po" "$tmp/kestic.pot"

    if [ -e "$tmp/kestic.po~" ]; then
        fail "po-sync.sh left behind a .po~ backup file"
    fi
    if grep -q '^#~' "$tmp/kestic.po"; then
        fail "po-sync.sh left obsolete #~ entries in .po"
    fi
    if grep -q '^#,.*fuzzy' "$tmp/kestic.po"; then
        fail "po-sync.sh produced a fuzzy entry instead of --no-fuzzy-matching"
    fi
    if ! grep -q 'msgid "Backup completed successfully"' "$tmp/kestic.po"; then
        fail "po-sync.sh did not merge new msgid from .pot"
    fi
    if ! grep -q 'msgstr "Alpha-Nachricht"' "$tmp/kestic.po"; then
        fail "po-sync.sh did not preserve existing translated msgstr"
    fi
    if grep -qE '^#:.*:[0-9]+' "$tmp/kestic.po"; then
        fail "po-sync.sh kept :line numbers instead of --add-location=file"
    fi
    line_a="$(grep -n '^#: gui/src/A\.qml$' "$tmp/kestic.po" | cut -d: -f1)"
    line_z="$(grep -n '^#: gui/src/Z\.qml$' "$tmp/kestic.po" | cut -d: -f1)"
    if [ -z "$line_a" ] || [ -z "$line_z" ] || [ "$line_a" -ge "$line_z" ]; then
        fail "po-sync.sh did not sort entries by file (--sort-by-file)"
    fi
fi

po_sync_recipe="$(sed -n '/^po-sync:/,/^$/p' "$root/justfile")"
if ! grep -qE '^po-sync:.*\bpot\b' <<< "$po_sync_recipe"; then
    fail "justfile po-sync recipe does not depend on pot"
fi
if ! grep -q 'scripts/po-sync.sh po/de/kestic.po po/kestic.pot' <<< "$po_sync_recipe"; then
    fail "justfile po-sync recipe does not invoke scripts/po-sync.sh po/de/kestic.po po/kestic.pot"
fi

if [ "$failures" -ne 0 ]; then
    echo "test-po-sync.sh: $failures failure(s)" >&2
    exit 1
fi
echo "test-po-sync.sh: all checks passed"
