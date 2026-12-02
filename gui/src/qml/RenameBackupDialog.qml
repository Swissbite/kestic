// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

Kirigami.Dialog {
    id: dialog
    objectName: "renameBackupDialog"
    title: i18n("Rename Backup")
    standardButtons: Kirigami.Dialog.Cancel
    padding: Kirigami.Units.largeSpacing

    required property var rootWindow
    required property var appBackend
    property string backupId: ""
    property string currentName: ""

    function setRenameText(text) {
        renameBackupField.text = text;
    }

    // A rename is on its way; the dialog takes no second one.
    property bool busy: false

    // Renames; the dialog closes once the daemon has answered.
    function rename(name) {
        if (dialog.busy) return;
        dialog.busy = true;
        dialog.rootWindow.afterDaemonCall(dialog.appBackend.renameBackup(dialog.backupId, name), function(ok) {
            dialog.busy = false;
            if (ok) {
                dialog.close();
                dialog.rootWindow.showToast(i18n("Backup renamed"));
            }
        });
    }

    customFooterActions: [
        DialogAction {
            text: i18n("Rename")
            icon.name: "edit-rename-symbolic"
            enabled: !dialog.busy && renameBackupField.text.trim().length > 0 && renameBackupField.text.trim() !== dialog.currentName
            onTriggered: dialog.rename(renameBackupField.text.trim())
        }
    ]
    footer: DialogFooter { dialog: dialog }

    ColumnLayout {
        implicitWidth: Kirigami.Units.gridUnit * 22
        spacing: Kirigami.Units.smallSpacing

        Controls.TextField {
            id: renameBackupField
            Accessible.name: i18n("New backup name")
            Layout.fillWidth: true
            onAccepted: {
                if (text.trim().length > 0 && text.trim() !== dialog.currentName) {
                    dialog.rename(text.trim());
                }
            }
        }
    }
}
