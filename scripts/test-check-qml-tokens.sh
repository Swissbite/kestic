#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
# SPDX-License-Identifier: BSD-2-Clause

# Tests the UI constitution links and the static QML token linter (check-qml-tokens.sh).
# Part of `just _static-checks`.
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd -- "$here/.." && pwd)"
check="$here/check-qml-tokens.sh"

failures=0
fail() {
    echo "FAIL: $1" >&2
    failures=$((failures + 1))
}

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# AC-M7-508-1 (a): verfassung.md exists and defines V-01..V-08, Kirigami tokens, shared components, objectName policy.
verfassung="$root/docs/spec/ui/verfassung.md"
if [ ! -f "$verfassung" ]; then
    fail "AC-M7-508-1 (a): $verfassung does not exist"
else
    for id in V-01 V-02 V-03 V-04 V-05 V-06 V-07 V-08; do
        if ! grep -qF "$id" "$verfassung"; then
            fail "AC-M7-508-1 (a): $verfassung is missing rule $id"
        fi
    done
    for term in "Kirigami.Theme" "Kirigami.Units" "gui/src/shared/" "objectName"; do
        if ! grep -qF "$term" "$verfassung"; then
            fail "AC-M7-508-1 (a): $verfassung is missing '$term'"
        fi
    done
fi

# AC-M7-508-1 (b): linked from docs/spec/ui/index.md and AGENTS.md.
if ! grep -qF "verfassung.md" "$root/docs/spec/ui/index.md"; then
    fail "AC-M7-508-1 (b): docs/spec/ui/index.md does not link verfassung.md"
fi
if ! grep -qF "docs/spec/ui/verfassung.md" "$root/AGENTS.md"; then
    fail "AC-M7-508-1 (b): AGENTS.md does not link docs/spec/ui/verfassung.md"
fi

# AC-M7-508-2 (a), (b): check-qml-tokens.sh detects forbidden patterns and honors explicit allowlist comments.
if [ ! -x "$check" ]; then
    fail "AC-M7-508-2: $check is missing or not executable"
else
    make_qml() {
        rm -rf "$tmp/ws"
        mkdir -p "$tmp/ws/gui/src/test"
        cat > "$tmp/ws/gui/src/test/Sample.qml"
    }

    expect_pass() {
        local label="$1"
        if ! "$check" "$tmp/ws" > "$tmp/out" 2> "$tmp/err"; then
            fail "$label: expected pass, got failure: $(cat "$tmp/err")"
        fi
    }

    expect_fail() {
        local label="$1" rule="$2"
        if "$check" "$tmp/ws" > "$tmp/out" 2> "$tmp/err"; then
            fail "$label: expected failure ($rule), but passed"
        elif ! grep -qE "gui/src/test/Sample\.qml:[0-9]+:.*$rule" "$tmp/err"; then
            fail "$label: expected file:line and $rule in stderr, got: $(cat "$tmp/err")"
        fi
    }

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
Item {
    // Comments with #ff0000 or color: "red" are ignored.
    Rectangle {
        color: "transparent"
        border.color: Kirigami.Theme.textColor
    }
    Controls.Label {
        font: Kirigami.Theme.defaultFont
        color: Kirigami.Theme.textColor
        textFormat: Text.PlainText
        text: "OK"
    }
}
QML
    expect_pass "AC-M7-508-2 (a): clean QML with Kirigami tokens and transparent"

    make_qml <<'QML'
import QtQuick
Rectangle { color: "#ff0000" }
QML
    expect_fail "AC-M7-508-2 (a): hex color #ff0000" "V-01"

    make_qml <<'QML'
import QtQuick
Rectangle { color: "red" }
QML
    expect_fail "AC-M7-508-2 (a): named color literal" "V-02"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label { font.pixelSize: 14 }
QML
    expect_fail "AC-M7-508-2 (a): hardcoded font.pixelSize" "V-03"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label { font.pointSize: 12 }
QML
    expect_fail "AC-M7-508-2 (a): hardcoded font.pointSize" "V-03"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.ToolButton {
    text: "Click"
    contentItem: Controls.Label { text: "Dup" }
}
QML
    expect_fail "AC-M7-508-2 (a): ToolButton with contentItem" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
Controls.Label { color: Kirigami.Theme.disabledTextColor }
QML
    expect_fail "AC-M7-508-2 (a): disabledTextColor on active label" "V-05"

    make_qml <<'QML'
import QtQuick
Text { text: userText }
QML
    expect_fail "AC-M7-508-2 (a): raw Text without Text.PlainText" "V-06"

    make_qml <<'QML'
import QtQuick
Text {
    textFormat: Text.PlainText
    text: userText
}
QML
    expect_pass "AC-M7-508-2 (a): Text with Text.PlainText"

    # AC-M7-508-2 (b): explicit allowlist comment with reason works; without reason or wrong rule fails.
    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label {
    // qml-token-allow: V-03 Icon glyph sized to Kirigami.Units.iconSizes.small
    font.pixelSize: 14
}
QML
    expect_pass "AC-M7-508-2 (b): explicit allowlist comment with reason"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label {
    // qml-token-allow: V-03
    font.pixelSize: 14
}
QML
    expect_fail "AC-M7-508-2 (b): allowlist comment without reason is rejected" "V-03"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label {
    // qml-token-allow: V-01 Wrong rule
    font.pixelSize: 14
}
QML
    expect_fail "AC-M7-508-2 (b): allowlist comment for different rule does not suppress V-03" "V-03"

    # AC-M7-508-2 (c): real workspace passes without unallowlisted violations.
    if ! "$check" "$root" > "$tmp/out" 2> "$tmp/err"; then
        fail "AC-M7-508-2 (c): check-qml-tokens.sh failed on workspace: $(cat "$tmp/err")"
    fi
fi

# AC-M7-508-3 (a): just _static-checks runs check-qml-tokens.sh and test-check-qml-tokens.sh.
static_checks="$(sed -n '/^_static-checks:/,/^$/p' "$root/justfile")"
if ! grep -qx '    scripts/check-qml-tokens.sh' <<< "$static_checks"; then
    fail "AC-M7-508-3 (a): _static-checks does not run scripts/check-qml-tokens.sh"
fi
if ! grep -qx '    scripts/test-check-qml-tokens.sh' <<< "$static_checks"; then
    fail "AC-M7-508-3 (a): _static-checks does not run scripts/test-check-qml-tokens.sh"
fi

if [ "$failures" -ne 0 ]; then
    echo "test-check-qml-tokens.sh: $failures failure(s)" >&2
    exit 1
fi
echo "test-check-qml-tokens.sh: all checks passed"
