// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Guided dialog for changing the backup password inside the repository itself (FR-41a),
// distinct from UpdatePasswordDialog which only updates the locally saved password.
Kirigami.Dialog {
    id: dialog
    objectName: "changeRepoPasswordDialog"
    title: i18n("Change Repository Password")
    standardButtons: Kirigami.Dialog.NoButton
    showCloseButton: !dialog.busy
    closePolicy: dialog.busy
        ? Controls.Popup.NoAutoClose
        : (Controls.Popup.CloseOnEscape | Controls.Popup.CloseOnReleaseOutside)
    padding: Kirigami.Units.largeSpacing

    required property var rootWindow
    required property var appBackend
    property string destId: ""
    property string destName: ""
    property bool hasRecoveryKit: false
    property bool busy: false
    property string errorText: ""
    property string partialWarning: ""
    property int pendingRequest: -1

    readonly property string ruleProblem: newPasswordField.text.length > 0
        ? dialog.appBackend.passwordProblem(newPasswordField.text)
        : ""
    readonly property bool passwordsMismatch: confirmPasswordField.text.length > 0
        && confirmPasswordField.text !== newPasswordField.text
    readonly property bool canSubmit: !dialog.busy
        && dialog.partialWarning === ""
        && dialog.destId !== ""
        && newPasswordField.text.length > 0
        && dialog.ruleProblem === ""
        && confirmPasswordField.text === newPasswordField.text

    function clearFields() {
        newPasswordField.text = "";
        confirmPasswordField.text = "";
    }

    function openFor(destinationId, destinationName, hasKit) {
        destId = destinationId;
        destName = destinationName;
        hasRecoveryKit = Boolean(hasKit);
        busy = false;
        errorText = "";
        partialWarning = "";
        clearFields();
        open();
    }

    function submit() {
        if (!canSubmit || pendingRequest !== -1) return;
        busy = true;
        errorText = "";
        partialWarning = "";
        var request = dialog.appBackend.changeRepositoryPassword(dialog.destId, newPasswordField.text);
        pendingRequest = request;
        dialog.rootWindow.afterDaemonCallFor(request, dialog, function(ok, answer) {
            dialog.pendingRequest = -1;
            dialog.busy = false;
            if (ok && answer === "changed") {
                dialog.clearFields();
                dialog.close();
                dialog.rootWindow.showToast(i18n("Repository password changed"));
            } else if (ok && answer === "old_key_kept") {
                dialog.clearFields();
                dialog.partialWarning = i18n("The new password is active and saved, but the old key could not be removed yet. You can remove it under Security.");
            } else {
                dialog.errorText = answer !== "" ? answer : dialog.appBackend.last_action_error;
            }
        });
    }

    onOpened: newPasswordField.forceActiveFocus(Qt.TabFocusReason)
    onRejected: if (!dialog.busy) dialog.clearFields()
    onClosed: dialog.clearFields()
    Component.onDestruction: {
        dialog.rootWindow.forgetPendingCall(dialog.pendingRequest);
        dialog.clearFields();
    }

    customFooterActions: [
        DialogAction {
            objectName: "changeRepoPasswordShowCommandAction"
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            enabled: dialog.destId !== "" && !dialog.busy
            onTriggered: dialog.rootWindow.openShowCommandDialog(
                dialog.appBackend.getCommandText("key_list,key_add,key_remove", "", dialog.destId),
                dialog.destName
            )
        },
        DialogAction {
            objectName: "changeRepoPasswordCancelAction"
            icon.name: dialog.partialWarning !== "" ? "window-close-symbolic" : "dialog-cancel-symbolic"
            text: dialog.partialWarning !== "" ? Texts.label("close") : Texts.label("cancel")
            buttonRole: Controls.DialogButtonBox.RejectRole
            enabled: !dialog.busy
        },
        DialogAction {
            objectName: "changeRepoPasswordSubmitAction"
            icon.name: "dialog-ok-apply-symbolic"
            text: i18n("Change Password")
            visible: dialog.partialWarning === ""
            enabled: dialog.canSubmit
            onTriggered: dialog.submit()
        }
    ]
    footer: DialogFooter { dialog: dialog }

    ColumnLayout {
        implicitWidth: Math.min(Kirigami.Units.gridUnit * 28, Math.max(Kirigami.Units.gridUnit * 20, dialog.rootWindow.width - Kirigami.Units.gridUnit * 4))
        spacing: Kirigami.Units.mediumSpacing

        Controls.Label {
            objectName: "changeRepoPasswordIntro"
            text: i18n("Changes the backup password in ‘%1’ and updates your password store.", dialog.destName)
            textFormat: Text.PlainText
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }

        LiteralMessage {
            objectName: "changeRepoPasswordKitInfo"
            Layout.fillWidth: true
            visible: true
            type: Kirigami.MessageType.Information
            plainText: dialog.hasRecoveryKit
                ? i18n("Your recovery kit stays valid. Other computers using the old password will lose access.")
                : i18n("Other computers using the old password will lose access.")
        }

        LiteralMessage {
            objectName: "changeRepoPasswordError"
            Layout.fillWidth: true
            visible: dialog.errorText !== ""
            type: Kirigami.MessageType.Error
            plainText: dialog.errorText
        }

        LiteralMessage {
            objectName: "changeRepoPasswordPartialWarning"
            Layout.fillWidth: true
            visible: dialog.partialWarning !== ""
            type: Kirigami.MessageType.Warning
            plainText: dialog.partialWarning
        }

        Kirigami.FormLayout {
            Layout.fillWidth: true
            visible: dialog.partialWarning === ""

            Kirigami.PasswordField {
                id: newPasswordField
                objectName: "changeRepoPasswordField"
                Kirigami.FormData.label: i18n("New password*:")
                placeholderText: ""
                Accessible.name: i18n("New backup password")
                enabled: !dialog.busy
                implicitWidth: 0
                Layout.fillWidth: true
                onAccepted: {
                    if (newPasswordField.text.length > 0 && dialog.ruleProblem === "") {
                        confirmPasswordField.forceActiveFocus(Qt.TabFocusReason);
                    }
                }
            }

            FieldError {
                objectName: "changeRepoPasswordRuleError"
                field: newPasswordField
                visible: dialog.ruleProblem !== ""
                text: dialog.ruleProblem
            }

            Kirigami.PasswordField {
                id: confirmPasswordField
                objectName: "changeRepoPasswordConfirmField"
                Kirigami.FormData.label: Texts.label("repeat_password_label")
                placeholderText: ""
                Accessible.name: Texts.label("repeat_backup_password")
                enabled: !dialog.busy
                implicitWidth: 0
                Layout.fillWidth: true
                onAccepted: {
                    if (dialog.canSubmit) dialog.submit();
                }
            }

            FieldError {
                objectName: "changeRepoPasswordConfirmError"
                field: confirmPasswordField
                visible: dialog.passwordsMismatch
                text: Texts.label("passwords_do_not_match")
            }
        }

        RowLayout {
            objectName: "changeRepoPasswordBusyRow"
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            visible: dialog.busy

            Controls.BusyIndicator {
                objectName: "changeRepoPasswordBusyIndicator"
                running: visible
                Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                Accessible.name: changeRepoPasswordBusyLabel.text
            }

            Controls.Label {
                id: changeRepoPasswordBusyLabel
                objectName: "changeRepoPasswordBusyLabel"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: i18n("Changing password…")
                Accessible.name: text
            }
        }
    }
}
