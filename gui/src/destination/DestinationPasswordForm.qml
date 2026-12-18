// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Wizard step: password of a new repository.
ColumnLayout {
    id: form

    required property var draft
    // Prefix of the object names (`<prefix>PasswordField`, `<prefix>PasswordConfirmField`).
    required property string namePrefix
    // Shows the error of the last save attempt above the fields.
    property bool showErrors: false

    spacing: Kirigami.Units.mediumSpacing

    // Return in a field while the passwords differ takes the focus to the repeated password.
    function focusRefusedField() {
        if (!confirmError.visible) return false;
        confirmField.forceActiveFocus(Qt.TabFocusReason);
        return true;
    }
    Keys.onReturnPressed: function(event) { event.accepted = form.focusRefusedField(); }
    Keys.onEnterPressed: function(event) { event.accepted = form.focusRefusedField(); }

    Kirigami.Heading {
        level: 2
        text: i18n("Backup Password")
    }

    Controls.Label {
        text: i18n("Your backups are encrypted with this password. Kestic stores it securely in your password store.")
        wrapMode: Text.WordWrap
        Layout.fillWidth: true
    }

    Controls.Label {
        objectName: form.namePrefix + "PasswordWarningLabel"
        text: i18n("Without this password the backups cannot be opened again – not even by Kestic.")
        wrapMode: Text.WordWrap
        Layout.fillWidth: true
    }

    LiteralMessage {
        Layout.fillWidth: true
        type: Kirigami.MessageType.Error
        visible: form.showErrors && form.draft.testFeedback !== "" && !form.draft.testFeedbackOk
        plainText: form.draft.testFeedback
        breakSentences: true
    }

    Kirigami.FormLayout {
        Layout.fillWidth: true

        Kirigami.PasswordField {
            id: passwordField
            objectName: form.namePrefix + "PasswordField"
            Kirigami.FormData.label: Texts.label("required_backup_password_label")
            // The label says what to enter; Kirigami's own placeholder is not translated here.
            placeholderText: ""
            text: form.draft.repoPassword
            onTextChanged: form.draft.repoPassword = text
            Accessible.name: Texts.label("backup_password")
        }

        FieldError {
            objectName: form.namePrefix + "PasswordRuleError"
            field: passwordField
            visible: text.length > 0
            text: form.draft.repoPasswordProblem
        }

        Kirigami.PasswordField {
            id: confirmField
            objectName: form.namePrefix + "PasswordConfirmField"
            visible: form.draft.setupMode === "init"
            Kirigami.FormData.label: Texts.label("repeat_password_label")
            placeholderText: ""
            text: form.draft.repoPasswordConfirm
            onTextChanged: form.draft.repoPasswordConfirm = text
            Accessible.name: Texts.label("repeat_backup_password")
        }

        FieldError {
            id: confirmError
            objectName: form.namePrefix + "PasswordConfirmError"
            field: confirmField
            visible: form.draft.setupMode === "init" && form.draft.repoPasswordConfirm.length > 0 && form.draft.repoPassword !== form.draft.repoPasswordConfirm
            text: Texts.label("passwords_do_not_match")
        }
    }
}
