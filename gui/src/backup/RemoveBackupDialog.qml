// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

Kirigami.Dialog {
    id: dialog
    objectName: "removeBackupDialog"
    // The prompt removes or discards something: «Cancel» takes the focus.
    readonly property bool cancelTakesFocus: true
    title: i18n("Remove Backup?")
    standardButtons: Kirigami.Dialog.Cancel
    padding: Kirigami.Units.largeSpacing

    required property var rootWindow
    required property var appBackend
    property string backupId: ""
    property string backupName: ""
    // The removal is on its way; the dialog takes no second one.
    property bool busy: false

    customFooterActions: [
        DialogAction {
            id: confirmRemoveBackupAction
            objectName: "confirmRemoveBackupAction"
            icon.name: "list-remove-symbolic"
            text: Texts.label("remove")
            enabled: !dialog.busy
            onTriggered: {
                dialog.busy = true;
                dialog.rootWindow.afterDaemonCall(dialog.appBackend.removeBackup(dialog.backupId), function(ok) {
                    dialog.busy = false;
                    if (ok) {
                        dialog.close();
                        dialog.rootWindow.showToast(i18n("Backup removed from Kestic"));
                        dialog.rootWindow.switchTab(1);
                    }
                });
            }
        }
    ]
    footer: DialogFooter { dialog: dialog }

    ColumnLayout {
        implicitWidth: Kirigami.Units.gridUnit * 22
        spacing: Kirigami.Units.smallSpacing

        Controls.Label {
            objectName: "removeBackupNameLabel"
            visible: dialog.backupName !== ""
            text: Texts.labelArgs("remove_from_kestic_question", [dialog.backupName])
            textFormat: Text.PlainText
            font.bold: true
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }

        Controls.Label {
            text: i18n("Snapshots stay on the destination.")
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }
    }
}
