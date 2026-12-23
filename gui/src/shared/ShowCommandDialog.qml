// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

Kirigami.Dialog {
    id: dialog
    objectName: "showCommandDialog"
    title: i18n("Command")
    standardButtons: Kirigami.Dialog.Close
    padding: Kirigami.Units.largeSpacing
    preferredWidth: Math.min(Kirigami.Units.gridUnit * 40, dialog.rootWindow.width - Kirigami.Units.gridUnit * 4)
    // Centred by its content height: positioning the popup may adjust `height`, which the
    // default binding of `y` reads.
    y: parent ? Math.max(0, Math.round((parent.height - implicitHeight) / 2)) : 0

    required property var rootWindow
    required property var appBackend
    property string cmdText: ""
    property string cmdTitle: ""
    property string textAreaObjectName: "showCommandTextArea"

    customFooterActions: [
        DialogAction {
            objectName: "showCommandCopyAction"
            icon.name: "edit-copy-symbolic"
            text: Texts.label("copy")
            onTriggered: {
                dialog.appBackend.copyToClipboard(dialog.cmdText);
                dialog.rootWindow.showToast(Texts.label("command_copied"));
            }
        }
    ]
    footer: DialogFooter { dialog: dialog }

    function wrapCommandByArguments(text, maxWidth) {
        if (!text || maxWidth <= 0) return text;
        var rawLines = JSON.parse(dialog.appBackend.commandLinesForWrap(text));
        var outLines = [];
        for (var r = 0; r < rawLines.length; ++r) {
            var line = rawLines[r];
            if (line.isComment) {
                outLines.push(line.raw);
                continue;
            }
            var tokens = line.tokens;
            if (tokens.length === 0) {
                outLines.push("");
                continue;
            }
            var cur = tokens[0];
            for (var t = 1; t < tokens.length; ++t) {
                var candidate = cur + " " + tokens[t];
                // Reserve width for the trailing ` \` when more arguments follow on this command.
                cmdMetrics.text = (t < tokens.length - 1) ? (candidate + " \\") : candidate;
                if (cmdMetrics.advanceWidth <= maxWidth) {
                    cur = candidate;
                } else {
                    outLines.push(cur + " \\");
                    cur = tokens[t];
                }
            }
            outLines.push(cur);
        }
        return outLines.join("\n");
    }

    TextMetrics {
        id: cmdMetrics
        font: Kirigami.Theme.fixedWidthFont
    }

    function updateWrappedText() {
        var avail = Math.max(0, commandScroll.availableWidth - commandTextArea.leftPadding - commandTextArea.rightPadding - Kirigami.Units.smallSpacing);
        commandTextArea.deselect();
        commandTextArea.text = wrapCommandByArguments(dialog.cmdText, avail);
    }

    onCmdTextChanged: updateWrappedText()
    onOpened: updateWrappedText()

    ColumnLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing

        Controls.Label {
            objectName: "showCommandContextLabel"
            visible: dialog.cmdTitle !== ""
            text: dialog.cmdTitle
            textFormat: Text.PlainText
            font.bold: true
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }

        Controls.Label {
            text: i18n("restic command (without passwords):")
            opacity: 0.8
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }

        // A fixed height keeps the dialog height independent of the length of the text; the
        // text scrolls inside. Arguments stay unbroken on a single line.
        Controls.ScrollView {
            id: commandScroll
            objectName: "showCommandScrollView"
            Layout.fillWidth: true
            Layout.preferredWidth: 0
            Layout.preferredHeight: Kirigami.Units.gridUnit * 10
            onAvailableWidthChanged: dialog.updateWrappedText()

            TabNavTextArea {
                id: commandTextArea
                objectName: dialog.textAreaObjectName
                readOnly: true
                font: Kirigami.Theme.fixedWidthFont
                wrapMode: TextEdit.NoWrap
                Component.onCompleted: dialog.updateWrappedText()

                FocusRing {
                    target: commandTextArea
                    z: 0
                }
            }
        }
    }
}
