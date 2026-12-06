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
    title: dialog.cmdTitle !== "" ? i18n("Command · %1", dialog.cmdTitle) : i18n("Command")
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
            icon.name: "edit-copy-symbolic"
            text: Texts.label("copy")
            onTriggered: {
                dialog.appBackend.copyToClipboard(dialog.cmdText);
                dialog.rootWindow.showToast(Texts.label("command_copied"));
            }
        }
    ]
    footer: DialogFooter { dialog: dialog }

    ColumnLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing

        Controls.Label {
            text: i18n("restic command (without passwords):")
            opacity: 0.8
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }

        // A fixed height keeps the dialog height independent of the length of the text; the
        // text scrolls inside.
        Controls.ScrollView {
            Layout.fillWidth: true
            Layout.preferredHeight: Kirigami.Units.gridUnit * 10

            TabNavTextArea {
                id: commandTextArea
                objectName: dialog.textAreaObjectName
                readOnly: true
                font: Kirigami.Theme.fixedWidthFont
                text: dialog.cmdText
                wrapMode: TextEdit.Wrap

                FocusRing {
                    target: commandTextArea
                    z: 0
                }
            }
        }
    }
}
