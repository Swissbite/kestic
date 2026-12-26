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
Controls.Button {
    text: "Click"
    contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText }
}
QML
    expect_fail "#807: Controls.Button with contentItem" "V-04"

    make_qml <<'QML'
import QtQuick.Controls
Button {
    text: "Click"
    contentItem: Label { text: "Dup"; textFormat: Text.PlainText }
}
QML
    expect_fail "#807: unqualified Button with contentItem" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Button {
    id: btn; contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText }
}
QML
    expect_fail "#807: Controls.Button with semicolon-preceded contentItem on body line" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Button {
    enabled: (
        true
    ); contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText }
}
QML
    expect_fail "#807: Controls.Button with contentItem after multi-line parenthesized expression" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Button {
    onClicked: {
    } contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText }
}
QML
    expect_fail "#807: Controls.Button with contentItem after block closing brace on same line" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label {
    visible: (
        true
    ); text: model.name
}
QML
    expect_fail "#807: Controls.Label with data-driven text after multi-line parenthesized expression" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Button {
    property real w: count-- / 2
    contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText }
}
QML
    expect_fail "#807: Controls.Button after postfix -- / 2 division" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label {
    property real w: count++ / 2; text: userControlledHtml
}
QML
    expect_fail "#807: Controls.Label after postfix ++ / 2 division" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Button { property string s: `${"`"}`; contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
QML
    expect_fail "#807: Controls.Button after template interpolation containing quoted backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    property string s: `${"`"
}`
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Controls.Button after multiline template interpolation with quoted backtick" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label {
    property string s: `${"`"
}`
    text: userControlledHtml
}
QML
    expect_fail "#807: Controls.Label after multiline template interpolation with quoted backtick" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label {
    property string s: `${`}`}`
    text: userControlledHtml
}
QML
    expect_fail "#807: Controls.Label with nested template literal containing } before data-driven text" "V-06"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f(a, b, s) {
        while (a) {
            if (b) break
            /`/.test(s)
        }
    }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Controls.Button after break-newline regex containing backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function g(a, s) {
        if (a) { a() } /`/.test(s)
    }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Controls.Button after if-block regex containing backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f(c) {
        if (c) return 1; else `${ { a: 1 } / 2 }`
    }
    Item {}
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Controls.Button after else template interpolation with object literal division" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    property var f: () => `${ { a: 1 } / 2 }`
    Item {}
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Controls.Button after arrow template interpolation with object literal division" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f(x, s) {
        switch (x) {
            case 1: { let y = 1 } /`/.test(s)
        }
    }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Controls.Button after switch case block regex containing backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f(a, s) {
        done: { if (a) break done } /`/.test(s)
    }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Controls.Button after labeled block regex containing backtick" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label {
    property string s: `line1
line2`; text: userControlledHtml
}
QML
    expect_fail "#807: Controls.Label with data-driven text after multiline template literal" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label {
    objectName: "line1 \
line2"; text: userControlledHtml
}
QML
    expect_fail "#807: Controls.Label with data-driven text after backslash-continued string" "V-06"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function outer(s) {
        function helper(): void {}
        /`/.test(s)
    }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Controls.Button after typed void function and regex containing backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    property var x: function(a = {}) {} / 2
    Controls.Button { property real y: 1 / 2; contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Controls.Button after function expression with default object parameter" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label { text: "Example: Text {"; textFormat: Text.PlainText }
QML
    expect_pass "#807: Label containing Text { inside string literal"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    property string sep: "\u2028"
    Controls.Button { text: "Ok" }
}
QML
    expect_pass "#807: string containing U+2028 before Button"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    QtObject { id: component; property string p: "x" }
    Controls.Label {
        text: "Path: " +
        component.p
    }
}
QML
    expect_fail "#807: Label with multiline + continuation starting with component.p" "V-06"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    QtObject { id: component; property string p: "x" }
    Controls.Label {
        text:
        component.p
    }
}
QML
    expect_fail "#807: Label with empty first line before component.p" "V-06"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Controls.Label {
    text: "Static"
    Item
    { id: helper }
}
QML
    expect_pass "#807: static Label followed by Allman-brace child Item"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Controls.Label {
    text: "Static"
    async function refresh() {}
}
QML
    expect_pass "#807: static Label followed by async function"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f(a, b, s) {
        outer: while (a) { if (b) break outer
        /`/.test(s) }
    }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after labeled break-newline regex containing backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f(cond, x, s) {
        return cond ? (function() { switch (x) { case 1: { let y = 1 } /`/.test(s) } return 0 })() : 1
    }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after ternary-wrapped switch case regex containing backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Row { Controls.ToolButton { Controls.ToolTip.text: "Static" } Controls.ToolButton { Controls.ToolTip.text: row.dynamicTip } }
QML
    expect_fail "#807: second ToolTip.text on same line is data-driven" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label { text: "Example: ToolTip.text: dynamicVar"; textFormat: Text.PlainText }
QML
    expect_pass "#807: string literal containing ToolTip.text: does not trigger V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.ToolButton {
    Controls.ToolTip.text: "Static"
}
QML
    expect_pass "#807: multiline static Controls.ToolTip.text passes V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.ToolButton {
    Controls.ToolTip.text: `Line 1
Line 2`
}
QML
    expect_pass "#807: multiline backtick Controls.ToolTip.text passes V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.ToolButton {
    Controls.ToolTip.text: i18n("Path: %1")
        .arg(userControlledHtml)
}
QML
    expect_fail "#807: multiline Controls.ToolTip.text with .arg continuation" "V-06"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    property string label: (totalWidth
        / 2) + ` px / "em"`
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after multiline division + backtick" "V-04"

    make_qml <<'QML'
import QtQuick
Item {
    property real half: totalWidth
        / 2 // comment mentioning "#ff0000"
}
QML
    expect_pass "#807: multiline division before comment with hex color"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f(s) {
        for (const m of /`/.exec(s) ?? []) {}
    }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after for-of regex containing backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    property var x: function(cb = function() {}) {} / 2; property string z: "/`"
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after nested function default parameter division" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f(x, s) {
        switch (x) {
            case ({ a: 1 }).a: { let y = 1 } /`/.test(s)
        }
    }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after switch case object-literal colon + block + regex" "V-04"

    make_qml <<'QML'
import QtQuick.Controls
QtQuick.Controls.Label { text: userControlledHtml }
QML
    expect_fail "#807: multi-segment QtQuick.Controls.Label data-driven text" "V-06"

    make_qml <<'QML'
import QtQuick.Controls
QtQuick.Controls.Button { QtQuick.Controls.ToolTip.text: userControlledHtml }
QML
    expect_fail "#807: multi-segment QtQuick.Controls.ToolTip.text data-driven" "V-06"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Controls.Label {
    text: "Static"
    Behavior on opacity { NumberAnimation {} }
}
QML
    expect_pass "#807: static Label followed by Behavior on opacity"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function fmt(bytes) {
        return (bytes
            / 1024) + ` KiB/s`
    }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after return wrapped division + backtick" "V-04"

    make_qml <<'QML'
import QtQuick
Item {
    function half(totalWidth) {
        return totalWidth
            / 2 // comment mentioning "#ff0000"
    }
}
QML
    expect_pass "#807: return wrapped division before comment with hex color"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function makeObj() { return { class: "primary" } }
    function check(s) { if (s) { s() } /`/.test(s) }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after object literal with class key and regex" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f() { return { default: { a: 1 } / 2, unit: ` KiB/s` } }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after object literal with default key and division" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.ToolButton {
    Controls.ToolTip.text: i18n("Path: %1")
        // comment before continuation
        .arg(userControlledHtml)
}
QML
    expect_fail "#807: Controls.ToolTip.text with comment before .arg continuation" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.ToolButton {
    Controls.ToolTip.text: "Line 1 \
Line 2"
}
QML
    expect_pass "#807: static Controls.ToolTip.text with backslash continuation"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label { textFormat: Text.PlainText === mode ? Text.PlainText : Text.RichText; text: userControlledHtml }
QML
    expect_fail "#807: Label with ternary textFormat expression" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Button {
    text: "Click"
    icon.name: "document-save"
    display: Controls.AbstractButton.TextBesideIcon
}
QML
    expect_pass "#807: clean Controls.Button with text/icon.name/display"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.RadioButton {
    contentItem: Controls.Label { text: "Option"; textFormat: Text.PlainText }
}
QML
    expect_pass "#807: RadioButton with contentItem is not matched by Button V-04 rule"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.AbstractButton {
    contentItem: Controls.Label { text: "Crumb"; textFormat: Text.PlainText }
}
QML
    expect_pass "#807: AbstractButton with contentItem is not matched by Button V-04 rule"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Button {
    text: qsTr(
        "Click") ; contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText }
}
QML
    expect_fail "#807: Button with contentItem after multiline qsTr closing paren and semicolon" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Button {
    text: "a" +
        "b"; contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText }
}
QML
    expect_fail "#807: Button with contentItem after multiline string concat and semicolon" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Button {
    onClicked: {
        foo()
    }; contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText }
}
QML
    expect_fail "#807: Button with contentItem after nested block closing brace and semicolon" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label {
    text: "Press Button { contentItem: 1 }"
    textFormat: Text.PlainText
}
QML
    expect_pass "#807: Button inside string literal does not trigger V-04"

    make_qml <<'QML'
import QtQuick.Controls
QtQuick.Controls.Button {
    text: "Click"
    contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText }
}
QML
    expect_fail "#807: multi-segment qualified Button with contentItem" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    property string s: `hello
world`; Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after closing multiline template literal" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label {
    text: `hello
Button { contentItem: 1 }`
    textFormat: Text.PlainText
}
QML
    expect_pass "#807: Button inside multiline template literal does not trigger V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Button {
    text: "foo \
bar"; contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText }
}
QML
    expect_fail "#807: Button with contentItem after backslash-continued string" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Button { onClicked: { } contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
QML
    expect_fail "#807: single-line Button with onClicked block and contentItem" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Button {
    onClicked: {
        x()
    } background: Rectangle {} contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText }
}
QML
    expect_fail "#807: Button with closing brace, background block, and contentItem" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Button { onClicked: {}contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
QML
    expect_fail "#807: Button with {} immediately followed by contentItem" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    property var r: /`/
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after regex literal containing backtick" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Button {
    property var r: /"/; contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText }
}
QML
    expect_fail "#807: Button with regex literal containing double quote before contentItem" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Button {
    text: {
        return "hi"
    } contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText }
}
QML
    expect_fail "#807: Button with block-valued text closing brace followed by contentItem" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    property string s: `${/`/.source}`
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after regex literal inside template interpolation" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f(a, s) { if (a) return 1; else /`/.test(s) }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after else regex literal containing backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f(a, s) { if (a) /`/.test(s) }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after if() regex literal containing backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    property int x: a++ / 2; Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after postfix ++ division" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    property int x: obj.return / 2; Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after member-access .return division" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    property string s: `${"`"}`; Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after backtick inside quoted string in template interpolation" "V-04"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Button {
    property string s: `${`}`}`
    contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText }
}
QML
    expect_fail "#807: Button with nested template literal containing } before contentItem" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    property var r: /* c */ /`/
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after block comment and regex containing backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function g(s) { if (s.endsWith(")")) /`/.test(s) }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after if() with paren in string and regex containing backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f(s) { if (`)`.length > 0) /`/.test(s) }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after if() with paren in template literal and regex containing backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    property real x: "4" / 2; Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after string division" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    property real x: `${1}` / 2; Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after template literal division" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f() { return { a: 1 } / 2; } Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after object literal division" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f(a, s) { if (a) {} /`/.test(s) }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after if(a){} and regex with backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f() { return { a: `${1}` } / 2; } Controls.Button { property real x: 1 / 2; contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after object literal with template interpolation division" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f($) { let x = $ / 2; } Controls.Button { property real y: 1 / 2; contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after $ identifier division" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    property var x: function() {} / 2; Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after function expression division" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f(s) { { let x = 1 } /`/.test(s) }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after nested statement block and regex with backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function outer(s) {
        let a = 1
        function inner() {}
        /`/.test(s)
    }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after ASI function declaration and regex with backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function outer(s) {
        async function inner() {}
        /`/.test(s)
    }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after async function declaration and regex with backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f(x, s) { switch (x) { case 1: { break } /`/.test(s) } }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after switch case block and regex with backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f(s) { lbl: { x() } /`/.test(s) }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after labeled block and regex with backtick" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f(a, x, s) { const y = a?.b; switch (x) { case 1: { z() } /`/.test(s) } }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after optional chaining and switch case block" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f(a, b, x, s) { const y = a ?? b; switch (x) { case foo: { z() } /`/.test(s) } }
    Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after nullish coalescing and non-numeric case block" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f() { return async function() {} / 2; } Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after async function expression division" "V-04"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Item {
    function f() { let of = 4; return of / 2; } Controls.Button { contentItem: Controls.Label { text: "Dup"; textFormat: Text.PlainText } }
}
QML
    expect_fail "#807: Button after contextual 'of' variable division" "V-04"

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

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label { text: i18n("Static label") }
QML
    expect_pass "T4b: static zero-arg i18n Label passes V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label { text: i18n("Path: %1", userPath) }
QML
    expect_fail "T4b: parameterized i18n Controls.Label without Text.PlainText" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Label {
    text: flag
        ? "a {not a block}"
        : userValue
}
QML
    expect_fail "T4b: unqualified Label with multiline ternary and braces in string" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label {
    text: userValue
    Controls.Label {
        textFormat: Text.PlainText
        text: innerValue
    }
}
QML
    expect_fail "T4b: outer Label without Text.PlainText wrapping inner PlainText Label" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label {
    textFormat: Text.PlainText
    text: i18n("Path: %1", userPath)
}
QML
    expect_pass "T4b: parameterized Controls.Label with Text.PlainText"

    make_qml <<'QML'
import org.kde.kirigami as Kirigami
Kirigami.InlineMessage {
    text: i18n("Static notice")
    actions: [
        Kirigami.Action {
            text: dynamicActionLabel
        }
    ]
}
QML
    expect_pass "T4b: static InlineMessage with dynamic child Kirigami.Action"

    make_qml <<'QML'
import org.kde.kirigami as Kirigami
Kirigami.InlineMessage { text: userError }
QML
    expect_fail "T4b: data-driven Kirigami.InlineMessage text" "V-06"

    make_qml <<'QML'
import org.kde.kirigami as Kirigami
InlineMessage { text: i18n("Error: %1", userError) }
QML
    expect_fail "T4b: unqualified InlineMessage with parameterized i18n" "V-06"

    make_qml <<'QML'
import net.daester.kestic 1.0
LiteralMessage { plainText: userError }
QML
    expect_pass "T4b: LiteralMessage with plainText passes V-06"

    make_qml <<'QML'
import org.kde.kirigami as Kirigami
Kirigami.PromptDialog {
    title: i18n("Confirm?")
    subtitle: i18n("Remove %1?", userItem)
}
QML
    expect_fail "T4b: data-driven Kirigami.PromptDialog subtitle" "V-06"

    make_qml <<'QML'
import org.kde.kirigami as Kirigami
PromptDialog {
    title: i18n("Confirm?")
    subtitle: userItem
}
QML
    expect_fail "T4b: unqualified PromptDialog subtitle" "V-06"

    make_qml <<'QML'
import org.kde.kirigami as Kirigami
Kirigami.PromptDialog {
    title: i18n("Confirm?")
    subtitle: i18n("Static subtitle")
}
QML
    expect_pass "T4b: static Kirigami.PromptDialog subtitle"

    make_qml <<'QML'
import org.kde.kirigami as Kirigami
Kirigami.PromptDialog {
    title: i18n("Confirm?")
    Kirigami.SelectableLabel {
        textFormat: TextEdit.PlainText
        text: userItem
    }
}
QML
    expect_pass "T4b: PromptDialog with plain-text child label"

    make_qml <<'QML'
import org.kde.kirigami as Kirigami
Kirigami.PromptDialog {
    title: i18n("Confirm?")
    // qml-token-allow: V-06 formatted integer count only
    subtitle: i18n("Count: %1", count)
}
QML
    expect_pass "T4b: allow comment above inner subtitle line"

    make_qml <<'QML'
import org.kde.kirigami as Kirigami
// qml-token-allow: V-06 escaped markup helper
Kirigami.InlineMessage {
    text: escapedValue
}
QML
    expect_pass "T4b: allow comment above component header"

    make_qml <<'QML'
import org.kde.kirigami as Kirigami
Kirigami.SelectableLabel { text: userControlledPath }
QML
    expect_fail "T4b: data-driven SelectableLabel without TextEdit.PlainText" "V-06"

    make_qml <<'QML'
import org.kde.kirigami as Kirigami
Kirigami.SelectableLabel {
    textFormat: TextEdit.PlainText
    text: userControlledPath
}
QML
    expect_pass "T4b: data-driven SelectableLabel with TextEdit.PlainText"

    make_qml <<'QML'
import org.kde.kirigami as Kirigami
Kirigami.Heading { text: i18n("Backup %1", userBackupName) }
QML
    expect_fail "T4b: data-driven Heading without Text.PlainText" "V-06"

    make_qml <<'QML'
import org.kde.kirigami as Kirigami
Kirigami.ListSectionHeader { text: sectionTitle }
QML
    expect_fail "T4b: data-driven ListSectionHeader without plain-text contentItem" "V-06"

    make_qml <<'QML'
import org.kde.kirigami as Kirigami
Kirigami.PlaceholderMessage {
    text: i18n("Empty")
    explanation: dynamicBlockingMessage
}
QML
    expect_fail "T4b: data-driven PlaceholderMessage explanation" "V-06"

    make_qml <<'QML'
import org.kde.kirigami as Kirigami
Kirigami.PromptDialog { title: i18n("Delete %1?", userBackupName) }
QML
    expect_fail "T4b: data-driven PromptDialog title" "V-06"

    make_qml <<'QML'
import net.daester.kestic 1.0
UnsavedChangesDialog { subtitle: dynamicText }
QML
    expect_fail "T4b: data-driven UnsavedChangesDialog subtitle" "V-06"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Row { Controls.Label { textFormat: Text.PlainText; text: "Static" } Controls.Label { text: userControlledPath } }
QML
    expect_fail "T4b: second Controls.Label on same line without Text.PlainText" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label
{
    text: userControlledPath
}
QML
    expect_fail "T4b: Controls.Label with opening brace on next line" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label { property string s: `}`; text: userControlledPath }
QML
    expect_fail "T4b: backtick template literal with closing brace before text:" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label { text: `Hello ${userPath}` }
QML
    expect_fail "T4b: backtick template literal with interpolation" "V-06"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Row { Controls.Label { text: userControlledPath } Controls.Label { text: "Static"; textFormat: Text.PlainText } }
QML
    expect_fail "T4b: first-on-line data-driven Label does not borrow sibling textFormat" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label {
    text: `foo
    textFormat: Text.PlainText` + userControlledPath
}
QML
    expect_fail "T4b: multiline backtick literal does not spoof textFormat: Text.PlainText" "V-06"

    make_qml <<'QML'
import QtQuick
import QtQuick.Controls as Controls
Row { Controls.ToolButton { text: "OK" } Item { contentItem: Controls.Label { text: "x"; textFormat: Text.PlainText } } }
QML
    expect_pass "T4b: ToolButton does not absorb sibling contentItem on same line"

    # Issue #772 (1.10): Dialog title, Controls.ToolTip.text / ToolTip {}, QtQuick.Text, and Qt color helpers.
    make_qml <<'QML'
import org.kde.kirigami as Kirigami
Kirigami.Dialog { title: i18n("Run Maintenance on ‘%1’?", destName) }
QML
    expect_fail "#772-1.10: data-driven Kirigami.Dialog title" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Dialog { title: dynamicTitle }
QML
    expect_fail "#772-1.10: data-driven Controls.Dialog title" "V-06"

    make_qml <<'QML'
import QtQuick.Controls
Dialog { title: dynamicTitle }
QML
    expect_fail "#772-1.10: data-driven unqualified Dialog title" "V-06"

    make_qml <<'QML'
import org.kde.kirigami as Kirigami
Kirigami.Dialog { title: i18n("Run Maintenance?") }
QML
    expect_pass "#772-1.10: static Kirigami.Dialog title passes V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label { Controls.ToolTip.text: row.statusTooltip }
QML
    expect_fail "#772-1.10: dynamic Controls.ToolTip.text" "V-06"

    make_qml <<'QML'
import QtQuick.Controls
Label { ToolTip.text: row.statusTooltip }
QML
    expect_fail "#772-1.10: dynamic unqualified ToolTip.text" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.Label {
    Controls.ToolTip.text:
        row.statusTooltip
}
QML
    expect_fail "#772-1.10: multiline dynamic Controls.ToolTip.text" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.ToolTip { text: userPath }
QML
    expect_fail "#772-1.10: dynamic Controls.ToolTip block text" "V-06"

    make_qml <<'QML'
import QtQuick.Controls as Controls
Controls.ToolButton { Controls.ToolTip.text: i18n("Select All") }
QML
    expect_pass "#772-1.10: static Controls.ToolTip.text passes V-06"

    make_qml <<'QML'
import QtQuick as QtQuick
QtQuick.Text { text: userText }
QML
    expect_fail "#772-1.10: qualified QtQuick.Text without Text.PlainText" "V-06"

    make_qml <<'QML'
import QtQuick as QtQuick
QtQuick.Text { textFormat: Text.PlainText; text: userText }
QML
    expect_pass "#772-1.10: qualified QtQuick.Text with Text.PlainText passes V-06"

    make_qml <<'QML'
import QtQuick
Rectangle { color: Qt.rgba(1, 0, 0, 0.5) }
QML
    expect_fail "#772-1.10: Qt.rgba color helper" "V-01"

    make_qml <<'QML'
import QtQuick
Rectangle { color: Qt.hsla(0.5, 0.5, 0.5, 1) }
QML
    expect_fail "#772-1.10: Qt.hsla color helper" "V-01"

    make_qml <<'QML'
import QtQuick
Rectangle { color: Qt.lighter(parent.color, 1.2) }
QML
    expect_fail "#772-1.10: Qt.lighter color helper" "V-01"

    make_qml <<'QML'
import QtQuick
Rectangle { color: Qt.darker(parent.color, 1.2) }
QML
    expect_fail "#772-1.10: Qt.darker color helper" "V-01"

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
