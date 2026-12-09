// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import net.daester.kestic 1.0

// Window-level modal dialogs owned by `Main.qml`.
Item {
    id: host
    visible: false

    required property var rootWindow
    required property var appBackend

    readonly property alias showCommandDialog: showCommandDialog
    readonly property alias handbookUrlDialog: handbookUrlDialog
    readonly property alias updatePasswordDialog: updatePasswordDialog
    readonly property alias changeRepoPasswordDialog: changeRepoPasswordDialog
    readonly property alias renameBackupDialog: renameBackupDialog
    readonly property alias removeBackupDialog: removeBackupDialog
    readonly property alias removeDestinationDialog: removeDestinationDialog
    readonly property alias quitConfirmDialog: quitConfirmDialog
    readonly property alias conditionOverrideDialog: conditionOverrideDialog
    readonly property alias unsavedTabSwitchDialog: unsavedTabSwitchDialog
    readonly property alias diagnosticExportDialog: diagnosticExportDialog

    ShowCommandDialog {
        id: showCommandDialog
        rootWindow: host.rootWindow
        appBackend: host.appBackend
        cmdText: host.rootWindow.cmdDialogText
        cmdTitle: host.rootWindow.cmdDialogTitle
    }

    HandbookUrlDialog {
        id: handbookUrlDialog
        rootWindow: host.rootWindow
        appBackend: host.appBackend
        urlText: host.rootWindow.handbookUrlText
    }

    UpdatePasswordDialog {
        id: updatePasswordDialog
        rootWindow: host.rootWindow
        appBackend: host.appBackend
        destId: host.rootWindow.pwdDialogDestId
        destName: host.rootWindow.pwdDialogDestName
    }

    ChangeRepoPasswordDialog {
        id: changeRepoPasswordDialog
        rootWindow: host.rootWindow
        appBackend: host.appBackend
    }

    RenameBackupDialog {
        id: renameBackupDialog
        rootWindow: host.rootWindow
        appBackend: host.appBackend
        backupId: host.rootWindow.renameBackupId
        currentName: host.rootWindow.renameBackupCurrentName
    }

    RemoveBackupDialog {
        id: removeBackupDialog
        rootWindow: host.rootWindow
        appBackend: host.appBackend
        backupId: host.rootWindow.removeBackupId
        backupName: host.rootWindow.removeBackupName
    }

    RemoveDestinationDialog {
        id: removeDestinationDialog
        rootWindow: host.rootWindow
        appBackend: host.appBackend
        destId: host.rootWindow.removeDestId
        destName: host.rootWindow.removeDestName
    }

    QuitConfirmDialog {
        id: quitConfirmDialog
        appBackend: host.appBackend
    }

    ConditionOverrideDialog {
        id: conditionOverrideDialog
        appBackend: host.appBackend
    }

    UnsavedTabSwitchDialog {
        id: unsavedTabSwitchDialog
        rootWindow: host.rootWindow
        appBackend: host.appBackend
    }

    DiagnosticExportDialog {
        id: diagnosticExportDialog
        rootWindow: host.rootWindow
        appBackend: host.appBackend
    }
}
