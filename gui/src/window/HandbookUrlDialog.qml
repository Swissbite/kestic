// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

Kirigami.Dialog {
    id: dialog
    objectName: "handbookUrlDialog"
    title: Texts.label("handbook")
    standardButtons: Kirigami.Dialog.Close
    padding: Kirigami.Units.largeSpacing
    preferredWidth: Math.min(Kirigami.Units.gridUnit * 40, dialog.rootWindow.width - Kirigami.Units.gridUnit * 4)
    y: parent ? Math.max(0, Math.round((parent.height - implicitHeight) / 2)) : 0

    required property var rootWindow
    required property var appBackend
    property string urlText: ""
    property string textAreaObjectName: "handbookUrlTextArea"
    property string copyActionObjectName: "handbookUrlCopyAction"

    customFooterActions: [
        DialogAction {
            objectName: dialog.copyActionObjectName
            icon.name: "edit-copy-symbolic"
            text: Texts.label("copy")
            onTriggered: {
                dialog.appBackend.copyToClipboard(dialog.urlText);
                dialog.rootWindow.showToast(Texts.label("address_copied"));
            }
        }
    ]
    footer: DialogFooter { dialog: dialog }

    ColumnLayout {
        spacing: Kirigami.Units.mediumSpacing
        width: parent.width

        Controls.Label {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            text: i18n("No browser could be opened. Copy this address to open it in a browser:")
        }

        TabNavTextArea {
            id: urlArea
            objectName: dialog.textAreaObjectName
            readOnly: true
            font: Kirigami.Theme.fixedWidthFont
            text: dialog.urlText
            wrapMode: TextEdit.Wrap
            Layout.fillWidth: true
            Accessible.name: Texts.label("handbook")

            FocusRing {
                target: urlArea
            }
        }
    }
}
