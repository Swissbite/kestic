#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Merges a gettext template (.pot) into a translation catalog (.po) deterministically
# without fuzzy matching, backup files, or obsolete entries.
set -euo pipefail

po_file="${1:?usage: $0 <po_file> <pot_file>}"
pot_file="${2:?usage: $0 <po_file> <pot_file>}"

msgmerge --quiet --update --backup=none --sort-by-file --add-location=file --no-fuzzy-matching \
    -- "$po_file" "$pot_file"
msgattrib --no-obsolete -o "$po_file" -- "$po_file"
