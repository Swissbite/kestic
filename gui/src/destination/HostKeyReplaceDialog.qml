// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Shows the stored and the new host key of an SFTP server whose key changed and replaces the
// stored one in Kestic's known_hosts once the user confirms.
Kirigami.PromptDialog {
    id: dialog

    required property var draft
    required property string namePrefix

    // Accepting a changed key can let an attacker in: «Cancel» takes the focus, Return does not
    // confirm.
    readonly property bool cancelTakesFocus: true

    objectName: namePrefix + "HostKeyReplaceDialog"
    title: i18n("Accept the Server’s New Key?")
    standardButtons: Kirigami.Dialog.Cancel
    customFooterActions: [
        DialogAction {
            objectName: dialog.namePrefix + "ReplaceHostKeyAction"
            icon.name: "security-medium-symbolic"
            text: i18n("Accept New Key")
            onTriggered: {
                dialog.close();
                dialog.draft.replaceHostKey();
            }
        }
    ]
    footer: DialogFooter { dialog: dialog }

    readonly property var key: dialog.draft.hostKey

    ColumnLayout {
        objectName: dialog.namePrefix + "HostKeyReplaceContent"
        implicitWidth: Math.min(Kirigami.Units.gridUnit * 26,
            Math.max(Kirigami.Units.gridUnit * 18,
                dialog.Controls.Overlay.overlay
                    ? dialog.Controls.Overlay.overlay.width - Kirigami.Units.largeSpacing * 4
                    : Kirigami.Units.gridUnit * 26))
        // A gap between the title and the text.
        Layout.topMargin: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.mediumSpacing

        Kirigami.InlineMessage {
            objectName: dialog.namePrefix + "HostKeyReplaceWarning"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Warning
            visible: true
            text: i18n("Only confirm if you know why the key changed. Otherwise ask the operator of the server.")
        }

        Kirigami.FormLayout {
            Layout.fillWidth: true

            Item {
                Kirigami.FormData.label: Texts.label("server_label")
                implicitWidth: 0
                implicitHeight: hkReplaceServerLbl.implicitHeight
                Layout.fillWidth: true
                Controls.Label {
                    id: hkReplaceServerLbl
                    objectName: dialog.namePrefix + "HostKeyReplaceServer"
                    width: parent.width
                    text: dialog.key ? dialog.key.host + (dialog.key.port === 22 ? "" : ":" + dialog.key.port) : ""
                    textFormat: Text.PlainText
                    wrapMode: Text.WrapAnywhere
                }
            }

            Item {
                Kirigami.FormData.label: i18n("Stored key:")
                implicitWidth: 0
                implicitHeight: hkReplaceOldTypeLbl.implicitHeight
                Layout.fillWidth: true
                Controls.Label {
                    id: hkReplaceOldTypeLbl
                    objectName: dialog.namePrefix + "HostKeyReplaceOldType"
                    width: parent.width
                    text: dialog.key && dialog.key.old_key_type !== undefined ? dialog.key.old_key_type : ""
                    textFormat: Text.PlainText
                    wrapMode: Text.WrapAnywhere
                }
            }

            TabNavTextArea {
                id: oldFingerprint
                objectName: dialog.namePrefix + "HostKeyReplaceOldFingerprint"
                Kirigami.FormData.label: i18n("Stored fingerprint:")
                readOnly: true
                text: dialog.key && dialog.key.old_fingerprint_sha256 !== undefined ? dialog.key.old_fingerprint_sha256 : ""
                font: Kirigami.Theme.fixedWidthFont
                textFormat: TextEdit.PlainText
                wrapMode: TextEdit.WrapAnywhere
                Accessible.name: i18n("Stored fingerprint:") + " " + text
                Layout.fillWidth: true
                Layout.preferredWidth: Kirigami.Units.gridUnit * 18

                FocusRing {
                    target: oldFingerprint
                    z: 0
                }
            }

            Item {
                Kirigami.FormData.label: i18n("New key:")
                implicitWidth: 0
                implicitHeight: hkReplaceNewTypeLbl.implicitHeight
                Layout.fillWidth: true
                Controls.Label {
                    id: hkReplaceNewTypeLbl
                    objectName: dialog.namePrefix + "HostKeyReplaceNewType"
                    width: parent.width
                    text: dialog.key ? dialog.key.key_type : ""
                    textFormat: Text.PlainText
                    wrapMode: Text.WrapAnywhere
                }
            }

            TabNavTextArea {
                id: newFingerprint
                objectName: dialog.namePrefix + "HostKeyReplaceNewFingerprint"
                Kirigami.FormData.label: i18n("New fingerprint:")
                readOnly: true
                text: dialog.key ? dialog.key.fingerprint_sha256 : ""
                font: Kirigami.Theme.fixedWidthFont
                textFormat: TextEdit.PlainText
                wrapMode: TextEdit.WrapAnywhere
                Accessible.name: i18n("New fingerprint:") + " " + text
                Layout.fillWidth: true
                Layout.preferredWidth: Kirigami.Units.gridUnit * 18

                FocusRing {
                    target: newFingerprint
                    z: 0
                }
            }
        }

        Controls.Label {
            text: i18n("Kestic replaces only the stored key of this server, and only in its own known_hosts file.")
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }

        Controls.Label {
            objectName: dialog.namePrefix + "HostKeyReplaceWhere"
            text: Texts.label("host_key_where")
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
    }
}
