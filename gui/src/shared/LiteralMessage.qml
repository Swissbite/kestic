// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// An inline message whose text is always shown literally. The label of Kirigami.InlineMessage
// shows rich text, so `plainText` is escaped and marked as rich text: a name from a snapshot or
// the disk in the message never turns into markup.
// qml-token-allow: V-06 LiteralMessage escapes plainText into safe HTML markup
Kirigami.InlineMessage {
    property string plainText: ""
    // Keep multi-sentence error banners with actions multi-line so Kirigami.InlineMessage does
    // not oscillate between beside-text and below-text action placement.
    property bool breakSentences: false

    function markup(raw) {
        var escaped = raw.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
            .replace(/\n/g, "<br>");
        if (breakSentences && raw.indexOf("\n") < 0) {
            escaped = escaped.replace(/\. /g, ".<br>");
        }
        return "<span>" + escaped + "</span>";
    }

    text: markup(plainText)

    // Kirigami.InlineMessage's internal SelectableLabel defaults to Text.WordWrap, which overflows
    // on long unbroken tokens (paths, exclude patterns, error codes); switch it to TextEdit.Wrap.
    Component.onCompleted: {
        if (!contentItem) return;
        for (var i = 0; i < contentItem.children.length; ++i) {
            var child = contentItem.children[i];
            if (child && child.wrapMode !== undefined && child.selectedText !== undefined) {
                child.wrapMode = TextEdit.Wrap;
            }
        }
    }
}
