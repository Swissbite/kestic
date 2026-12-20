// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

Kirigami.Dialog {
    id: dialog
    objectName: "quitConfirmDialog"
    // Quitting cancels a running backup: «Cancel» takes the focus.
    readonly property bool cancelTakesFocus: true
    title: i18n("Quit Kestic?")
    y: parent ? Math.round((parent.height - height) / 2) : 0
    standardButtons: Kirigami.Dialog.Cancel
    padding: Kirigami.Units.largeSpacing

    required property var appBackend

    customFooterActions: [
        DialogAction {
            id: confirmQuitAction
            objectName: "confirmQuitAction"
            icon.name: "application-exit-symbolic"
            text: i18n("Quit Kestic")
            onTriggered: {
                dialog.appBackend.confirmQuit();
                dialog.close();
                Qt.quit();
            }
        }
    ]
    footer: DialogFooter { dialog: dialog }

    ColumnLayout {
        implicitWidth: Kirigami.Units.gridUnit * 24
        Controls.Label {
            objectName: "quitConfirmMessageLabel"
            text: dialog.appBackend.quit_has_running_run
                ? i18n("Scheduled backups will not run again until Kestic is started. The running backup ‘%1’ will be cancelled.", dialog.appBackend.quit_running_backup_name)
                : i18n("Scheduled backups will not run again until Kestic is started.")
            textFormat: Text.PlainText
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }
    }
}
