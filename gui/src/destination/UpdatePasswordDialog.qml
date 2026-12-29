// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

Kirigami.Dialog {
    id: dialog
    objectName: "updatePasswordDialog"
    title: i18n("Update Saved Password")
    standardButtons: Kirigami.Dialog.NoButton
    showCloseButton: dialog.pendingRequest === 0
    closePolicy: dialog.pendingRequest !== 0
        ? Controls.Popup.NoAutoClose
        : (Controls.Popup.CloseOnEscape | Controls.Popup.CloseOnReleaseOutside)
    padding: Kirigami.Units.largeSpacing

    required property var rootWindow
    required property var appBackend
    property string destId: ""
    property string destName: ""
    property string errorText: ""
    property bool mismatchHint: false

    property var destData: null
    readonly property bool passwordRejected: dialog.mismatchHint
        || (dialog.destData !== null && !!dialog.destData.passwordRejected)

    function refreshDestData() {
        dialog.destData = dialog.destId !== ""
            ? dialog.rootWindow.findDestinationData(dialog.destId)
            : null;
    }

    onDestIdChanged: refreshDestData()

    Connections {
        target: dialog.appBackend
        function onModelsUpdated() {
            dialog.refreshDestData();
        }
    }

    function clearPasswordField() {
        updatePasswordField.text = "";
    }

    function prepareToOpen() {
        if (pendingRequest !== 0) {
            dialog.rootWindow.forgetPendingCall(pendingRequest);
            pendingRequest = 0;
        }
        clearPasswordField();
        errorText = "";
        mismatchHint = false;
        refreshDestData();
    }

    // The request the dialog waits for; it closes once the daemon accepted the password.
    property int pendingRequest: 0

    function save(password) {
        if (dialog.pendingRequest !== 0) return;
        dialog.errorText = "";
        var request = dialog.appBackend.updateDestinationPassword(dialog.destId, password);
        dialog.pendingRequest = request;
        dialog.rootWindow.afterDaemonCallFor(request, dialog, function(ok, answer) {
            if (dialog.pendingRequest !== request) return;
            dialog.pendingRequest = 0;
            if (ok) {
                dialog.clearPasswordField();
                dialog.rootWindow.savedPasswordUpdated(dialog.destId);
                dialog.close();
            } else {
                dialog.errorText = answer;
            }
        });
    }

    onOpened: updatePasswordField.forceActiveFocus(Qt.TabFocusReason)
    onRejected: if (dialog.pendingRequest === 0) {
        dialog.clearPasswordField();
        dialog.errorText = "";
        dialog.mismatchHint = false;
    }
    onClosed: {
        dialog.clearPasswordField();
        dialog.errorText = "";
        dialog.mismatchHint = false;
    }
    Component.onDestruction: {
        dialog.rootWindow.forgetPendingCall(dialog.pendingRequest);
        dialog.clearPasswordField();
    }

    customFooterActions: [
        DialogAction {
            objectName: "updatePasswordShowCommandAction"
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            enabled: dialog.destId !== "" && dialog.pendingRequest === 0
            onTriggered: dialog.rootWindow.openShowCommandDialog(
                dialog.appBackend.getCommandText("cat_config", "", dialog.destId),
                dialog.destName
            )
        },
        DialogAction {
            objectName: "updatePasswordCancelAction"
            icon.name: "dialog-cancel-symbolic"
            text: Texts.label("cancel")
            buttonRole: Controls.DialogButtonBox.RejectRole
            enabled: dialog.pendingRequest === 0
        },
        DialogAction {
            objectName: "updatePasswordSaveAction"
            icon.name: "dialog-ok-apply-symbolic"
            text: i18n("Verify and Save")
            enabled: updatePasswordField.text.length > 0 && dialog.pendingRequest === 0
            onTriggered: dialog.save(updatePasswordField.text)
        }
    ]
    footer: DialogFooter { dialog: dialog }

    ColumnLayout {
        implicitWidth: Math.min(Kirigami.Units.gridUnit * 24, Math.max(Kirigami.Units.gridUnit * 18, dialog.rootWindow.width - Kirigami.Units.gridUnit * 4))
        spacing: Kirigami.Units.smallSpacing

        Controls.Label {
            objectName: "updatePasswordExplanation"
            text: dialog.passwordRejected
                ? i18n("The saved password for ‘%1’ does not match. Here you only change the saved password, not the password of the destination.", dialog.destName)
                : i18n("Updates the password Kestic has saved for ‘%1’, for example if it was changed on another computer. The password of the destination itself is not changed by this.", dialog.destName)
            textFormat: Text.PlainText
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }

        Kirigami.PasswordField {
            id: updatePasswordField
            objectName: "updatePasswordField"
            placeholderText: Texts.label("backup_password")
            Accessible.name: Texts.label("backup_password")
            enabled: dialog.pendingRequest === 0
            Layout.fillWidth: true
            onAccepted: {
                if (text.length > 0 && dialog.pendingRequest === 0) dialog.save(text);
            }
        }

        FieldError {
            objectName: "updatePasswordError"
            field: updatePasswordField
            visible: dialog.errorText !== ""
            text: dialog.errorText
        }
    }
}
