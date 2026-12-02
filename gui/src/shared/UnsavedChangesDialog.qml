// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// «Save changes?» prompt with explicitly localized
// [Save] / [Discard] / [Cancel] buttons, independent of Qt's own catalogs.
Kirigami.PromptDialog {
    id: dialog
    title: Texts.label("save_changes_question")
    standardButtons: Kirigami.Dialog.NoButton
    // «Discard» loses the changes: «Cancel» takes the focus.
    readonly property bool cancelTakesFocus: true
    readonly property var cancelAction: unsavedCancelAction

    signal saveRequested()
    signal discardRequested()
    signal cancelRequested()

    customFooterActions: [
        DialogAction {
            objectName: "unsavedSaveAction"
            icon.name: "document-save-symbolic"
            text: Texts.label("save")
            onTriggered: {
                dialog.close();
                dialog.saveRequested();
            }
        },
        DialogAction {
            objectName: "unsavedDiscardAction"
            icon.name: "edit-delete-symbolic"
            text: i18n("Discard")
            buttonRole: Controls.DialogButtonBox.DestructiveRole
            onTriggered: {
                dialog.close();
                dialog.discardRequested();
            }
        },
        DialogAction {
            id: unsavedCancelAction
            objectName: "unsavedCancelAction"
            icon.name: "dialog-cancel-symbolic"
            text: Texts.label("cancel")
            buttonRole: Controls.DialogButtonBox.RejectRole
        }
    ]
    footer: DialogFooter { dialog: dialog }

    onRejected: dialog.cancelRequested()
}
