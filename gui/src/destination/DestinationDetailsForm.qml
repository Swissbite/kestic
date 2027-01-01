// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Name, location, repository mode, credentials and connection test of a destination.
// Used by both wizards (new destination) and by the edit page (`editing: true`).
ColumnLayout {
    id: form

    required property var draft
    // Prefix of the object names (`<prefix>NameField`, `<prefix>LocationField`, …).
    required property string namePrefix
    // Edit page: no required-field stars, empty passwords keep the saved ones.
    property bool editing: false
    // Only «Add Destination» in connect mode supports connecting with a recovery passphrase.
    property bool allowRecoveryPassphrase: false
    // Whether the user typed in the name field or tried to go on with Return.
    property bool nameTouched: false
    property bool triedToAdvance: false
    // Order of the repository modes in the combo box.
    property var setupModes: ["init", "connect"]

    readonly property var appBackend: draft.appBackend
    readonly property var hostWindow: Controls.ApplicationWindow.window

    // Edit page: the edited connection leads to another repository and is to become a
    // destination of its own.
    signal addAsNewRequested()
    // Edit page: open Update Saved Password… without discarding unsaved draft changes.
    signal updateSavedPasswordRequested()

    spacing: Kirigami.Units.mediumSpacing

    // The service of a generic destination, from the scheme of its repository URL.
    function serviceLabel() {
        return Texts.label(form.draft.service_label_code);
    }

    // The field of the first error the form shows, in the order of the form; null without one.
    function firstRefusedField(item) {
        if (!item || !item.visible) return null;
        if (item instanceof FieldError) {
            return item.field && item.field.visible && item.field.enabled && item.text.length > 0 ? item.field : null;
        }
        for (var i = 0; i < item.children.length; ++i) {
            var found = form.firstRefusedField(item.children[i]);
            if (found) return found;
        }
        return null;
    }

    // Return in a field of a form with errors takes the focus to the first refused field, and
    // «Next» or «Save» stays locked until the form is valid.
    function focusFirstRefusedField() {
        form.triedToAdvance = true;
        var field = form.firstRefusedField(form);
        if (!field) return false;
        field.forceActiveFocus(Qt.TabFocusReason);
        return true;
    }
    Keys.onReturnPressed: function(event) { event.accepted = form.focusFirstRefusedField(); }

    // The name field of the variable that `core` refuses on its own, else the first name field;
    // without a variable the button that adds one. `count` and `error` only make bindings follow.
    function refusedEnvNameField(count, error) {
        if (error === "") return null;
        var checks = form.draft.envChecks();
        for (var i = 0; i < count; ++i) {
            if (i >= checks.length) continue;
            var alone = JSON.parse(GuiHelpers.genericFieldsErrors("", JSON.stringify([checks[i]])));
            var row = envRepeater.itemAt(i);
            if (alone.env !== "" && row) return row.nameField;
        }
        var first = count > 0 ? envRepeater.itemAt(0) : null;
        return first ? first.nameField : envAddButton;
    }

    // The value field of the first secret variable without a value. `count` and `valid` only
    // make bindings follow.
    function emptySecretValueField(count, valid) {
        if (valid) return null;
        for (var i = 0; i < count; ++i) {
            var row = envRepeater.itemAt(i);
            if (row && row.secret && row.value === "") return row.valueField;
        }
        return null;
    }
    Keys.onEnterPressed: function(event) { event.accepted = form.focusFirstRefusedField(); }

    function locationEdited() {
        form.draft.connectionVerified = false;
    }

    // Opens a new folder dialog at the path in the field, else in the home folder. A dialog
    // that was open once keeps its folder and ignores a new `currentFolder`, so each click
    // gets a dialog of its own.
    function chooseFolder() {
        folderDialogComponent.createObject(form, {
            currentFolder: GuiHelpers.folderDialogStart(form.draft.location)
        }).open();
    }

    Component {
        id: folderDialogComponent

        FolderDialog {
            objectName: form.namePrefix + "FolderDialog"
            title: i18n("Choose Repository Folder")
            onAccepted: {
                var reply = {};
                try {
                    reply = JSON.parse(GuiHelpers.localFolderFromUrl(selectedFolder.toString()));
                } catch (e) {
                    reply = {};
                }
                if (reply.error) {
                    form.draft.showError(reply.error);
                } else if (reply.path) {
                    form.draft.location = reply.path;
                    form.locationEdited();
                }
                destroy();
            }
            onRejected: destroy()
        }
    }

    Kirigami.PromptDialog {
        id: hostKeyDialog
        objectName: form.namePrefix + "HostKeyDialog"
        title: i18n("Trust This Server?")
        standardButtons: Kirigami.Dialog.Cancel
        customFooterActions: [
            DialogAction {
                objectName: form.namePrefix + "TrustHostKeyAction"
                icon.name: "security-high-symbolic"
                text: i18n("Trust Server")
                onTriggered: {
                    hostKeyDialog.close();
                    form.draft.trustHostKey();
                }
            }
        ]
        footer: DialogFooter { dialog: hostKeyDialog }

        ColumnLayout {
            objectName: form.namePrefix + "HostKeyContent"
            implicitWidth: Kirigami.Units.gridUnit * 24
            // A gap between the title and the text.
            Layout.topMargin: Kirigami.Units.largeSpacing
            spacing: Kirigami.Units.mediumSpacing

            Kirigami.FormLayout {
                Layout.fillWidth: true

                Item {
                    Kirigami.FormData.label: Texts.label("server_label")
                    implicitWidth: 0
                    implicitHeight: hkServerLbl.implicitHeight
                    Layout.fillWidth: true
                    Controls.Label {
                        id: hkServerLbl
                        objectName: form.namePrefix + "HostKeyServer"
                        width: parent.width
                        text: form.draft.hostKey ? form.draft.hostKey.host + (form.draft.hostKey.port === 22 ? "" : ":" + form.draft.hostKey.port) : ""
                        textFormat: Text.PlainText
                        wrapMode: Text.WrapAnywhere
                    }
                }

                Item {
                    Kirigami.FormData.label: i18n("Key type:")
                    implicitWidth: 0
                    implicitHeight: hkTypeLbl.implicitHeight
                    Layout.fillWidth: true
                    Controls.Label {
                        id: hkTypeLbl
                        objectName: form.namePrefix + "HostKeyType"
                        width: parent.width
                        text: form.draft.hostKey ? form.draft.hostKey.key_type : ""
                        textFormat: Text.PlainText
                        wrapMode: Text.WrapAnywhere
                    }
                }

                TabNavTextArea {
                    id: fingerprintArea
                    objectName: form.namePrefix + "HostKeyFingerprint"
                    Kirigami.FormData.label: i18n("Fingerprint:")
                    readOnly: true
                    text: form.draft.hostKey ? form.draft.hostKey.fingerprint_sha256 : ""
                    font: Kirigami.Theme.fixedWidthFont
                    textFormat: TextEdit.PlainText
                    wrapMode: TextEdit.WrapAnywhere
                    Accessible.name: i18n("Fingerprint:") + " " + text
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 18

                    FocusRing {
                        target: fingerprintArea
                        z: 0
                    }
                }
            }

            Controls.Label {
                text: i18n("Compare the fingerprint with the server’s. Kestic then remembers the server.")
                wrapMode: Text.Wrap
                Layout.fillWidth: true
            }

            Controls.Label {
                objectName: form.namePrefix + "HostKeyWhere"
                text: Texts.label("host_key_where")
                wrapMode: Text.Wrap
                Layout.fillWidth: true
            }
        }
    }

    HostKeyReplaceDialog {
        id: hostKeyReplaceDialog
        draft: form.draft
        namePrefix: form.namePrefix
    }

    Connections {
        target: form.draft
        function onHostKeyOffered() {
            hostKeyDialog.open();
        }
    }

    Kirigami.Heading {
        visible: !form.editing
        level: 2
        textFormat: Text.PlainText
        text: form.draft.kindIsS3
            ? i18n("Which S3-compatible storage should be used?")
            : form.draft.kindIsSftp ? i18n("Which SSH server should be used?")
            : form.draft.asksRcloneRemote ? i18n("Which rclone remote should be used?")
            : form.draft.kindIsGeneric ? i18n("Where on %1 is the repository?", form.serviceLabel())
            : form.draft.kindIsRest ? i18n("Where is the REST server located?") : i18n("Where should the local repository be stored?")
    }

    // Destination type «External Drive / USB»: the mounted removable drives; choosing one puts
    // its mount point into the path.
    ColumnLayout {
        id: drivePicker

        // `RemovableDriveDto`s from `removableDrivesJson()`.
        property var drives: []
        property string loadError: ""

        // The request for the drives the picker waits for.
        property int pendingDrives: 0

        Connections {
            target: form.appBackend
            function onDaemonCallDone(request, ok, result) {
                if (request !== drivePicker.pendingDrives) return;
                drivePicker.pendingDrives = 0;
                var reply = {};
                try {
                    reply = JSON.parse(result);
                } catch (e) {
                    reply = {};
                }
                drivePicker.drives = reply.drives || [];
                drivePicker.loadError = reply.error || "";
            }
        }

        // Asks the daemon for the mounted drives; they show once it has answered.
        function reload() {
            drivePicker.pendingDrives = form.appBackend.removableDrivesJson();
        }

        objectName: form.namePrefix + "DrivePicker"
        visible: !form.editing && form.draft.typeCard === "drive"
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing
        onVisibleChanged: if (visible) reload()

        Kirigami.ListSectionHeader {
            Layout.fillWidth: true
            text: i18n("Removable Drives")
        }

        // One Tab stop: the arrow keys move between the drives, Space chooses one.
        KeyboardList {
            objectName: form.namePrefix + "DriveList"
            Layout.fillWidth: true
            implicitHeight: contentHeight
            interactive: false
            model: drivePicker.drives

            delegate: TitleSubtitleDelegate {
                id: driveRow

                required property var modelData
                required property int index

                objectName: form.namePrefix + "Drive_" + index
                width: ListView.view.width
                focusPolicy: Qt.ClickFocus
                // A filesystem without label is named after its mount point.
                text: modelData.label !== "" ? modelData.label : modelData.mount_point.split("/").pop()
                subtitle: modelData.mount_point
                icon.name: "drive-removable-media"
                checkable: true
                checked: form.draft.location.trim() === modelData.mount_point
                highlighted: checked
                Accessible.name: text
                Accessible.description: subtitle
                onClicked: {
                    ListView.view.currentIndex = index;
                    form.draft.driveLabel = modelData.label || "";
                    form.draft.location = modelData.mount_point;
                    form.locationEdited();
                    // A click or Space on the chosen drive unchecks the row, but the drive
                    // stays chosen: the row follows the path again.
                    checked = Qt.binding(() => form.draft.location.trim() === driveRow.modelData.mount_point);
                }

                FocusRing {
                    target: driveRow
                }
            }
        }

        Kirigami.LoadingPlaceholder {
            objectName: form.namePrefix + "DrivesLoading"
            Layout.fillWidth: true
            visible: drivePicker.drives.length === 0 && drivePicker.pendingDrives !== 0
            text: Texts.label("loading")
        }

        LiteralMessage {
            objectName: form.namePrefix + "NoDriveMessage"
            Layout.fillWidth: true
            type: drivePicker.loadError !== "" ? Kirigami.MessageType.Error : Kirigami.MessageType.Information
            // Only once the daemon has answered: until then nobody knows whether a drive is there.
            visible: drivePicker.drives.length === 0 && drivePicker.pendingDrives === 0
            plainText: drivePicker.loadError !== "" ? drivePicker.loadError : Texts.label("no_removable_drive")
            actions: [
                Kirigami.Action {
                    icon.name: "view-refresh-symbolic"
                    text: Texts.label("check_again")
                    onTriggered: drivePicker.reload()
                }
            ]
        }

        // Below the drive rows; without drives the message above carries the same action.
        Controls.Button {
            objectName: form.namePrefix + "DrivesCheckAgainButton"
            visible: drivePicker.drives.length > 0
            // Starts where the background of a drive row starts, with a gap below the rows.
            Layout.leftMargin: Kirigami.Units.mediumSpacing
            Layout.topMargin: Kirigami.Units.smallSpacing
            icon.name: "view-refresh-symbolic"
            text: Texts.label("check_again")
            Accessible.name: text
            onClicked: drivePicker.reload()
        }
    }

    Kirigami.FormLayout {
        id: detailsForm

        // The labels start at the left edge like the messages; Kirigami's FormLayout centres
        // its internal GridLayout (`children[0]`), so anchor it to the left edge instead.
        Layout.fillWidth: true
        Binding {
            when: form.editing
            target: detailsForm
            property: "wideMode"
            value: false
        }
        Component.onCompleted: {
            if (children.length > 0) {
                children[0].anchors.horizontalCenter = undefined;
                children[0].anchors.left = detailsForm.left;
            }
        }

        Item {
            visible: !form.editing && !form.draft.kindIsLocal
            Kirigami.FormData.label: Texts.label("what_you_need")
            implicitWidth: 0
            implicitHeight: whatYouNeedLbl.implicitHeight
            Layout.fillWidth: true

            Controls.Label {
                id: whatYouNeedLbl
                objectName: form.namePrefix + "WhatYouNeed"
                width: parent.width
                text: (form.draft.kindIsSftp ? Texts.label("need_sftp")
                    : form.draft.asksRcloneRemote ? Texts.label("need_rclone")
                    : Texts.label("need_provider")) + " " + Texts.label("see_manual")
                wrapMode: Text.WordWrap
            }
        }

        Controls.TextField {
            id: nameField
            objectName: form.namePrefix + "NameField"
            Kirigami.FormData.label: form.editing ? Texts.label("name_label") : Texts.label("required_name_label")
            text: form.draft.name
            placeholderText: form.editing ? "" : ((form.draft.kindIsS3 || form.draft.kindIsGeneric) ? i18n("Cloud Backup") : (form.draft.kindIsRest || form.draft.kindIsSftp) ? i18n("NAS") : i18n("Local Backup"))
            onTextChanged: form.draft.name = text
            onTextEdited: form.nameTouched = true
            Accessible.name: i18n("Destination name")
        }

        // An empty name is only refused once the user typed in the field or tried to go on.
        FieldError {
            objectName: form.namePrefix + "NameError"
            field: nameField
            visible: !form.draft.nameValid && (form.nameTouched || form.triedToAdvance)
            text: i18n("Name is required.")
        }

        RowLayout {
            visible: !form.draft.kindIsS3 && !form.draft.kindIsGeneric && !form.draft.kindIsSftp
            Kirigami.FormData.label: form.draft.kindIsRest
                ? (form.editing ? i18n("Address:") : i18n("Address*:"))
                : (form.editing ? i18n("Path:") : i18n("Path*:"))
            Layout.fillWidth: true

            Controls.TextField {
                id: locationField
                objectName: form.namePrefix + "LocationField"
                text: form.draft.location
                onTextChanged: {
                    form.draft.location = text;
                    form.locationEdited();
                }
                placeholderText: form.draft.kindIsRest ? "https://backup.example.org:8000/" : "/mnt/backups"
                Accessible.name: form.draft.kindIsRest ? i18n("REST server address") : i18n("Repository path")
                Layout.fillWidth: true
            }

            Controls.Button {
                visible: !form.draft.kindIsRest
                text: Texts.label("choose")
                objectName: form.namePrefix + "ChooseFolderButton"
                Accessible.name: i18n("Choose repository folder")
                onClicked: form.chooseFolder()
            }
        }

        FieldError {
            objectName: form.namePrefix + "LocationError"
            field: locationField
            visible: !form.draft.kindIsS3 && !form.draft.kindIsGeneric && !form.draft.kindIsSftp
                && !form.draft.locationValid
            text: !form.draft.kindIsRest ? i18n("Path is required.")
                : form.draft.restUrlError !== "" ? form.draft.restUrlError
                : i18n("Enter a valid http:// or https:// address.")
        }

        Item {
            visible: form.draft.kindIsRest && /^http:\/\//i.test(form.draft.location.trim())
            implicitWidth: 0
            implicitHeight: restHttpHintLbl.implicitHeight
            Layout.fillWidth: true

            Controls.Label {
                id: restHttpHintLbl
                objectName: form.namePrefix + "RestHttpHint"
                width: parent.width
                text: i18n("Unencrypted connection")
                font: Kirigami.Theme.smallFont
                color: Kirigami.Theme.neutralTextColor
                wrapMode: Text.WordWrap
            }
        }

        // SFTP: server, port, user and path; the login uses an SSH key or the ssh-agent.
        Controls.TextField {
            id: hostField
            objectName: form.namePrefix + "HostField"
            visible: form.draft.kindIsSftp
            Kirigami.FormData.label: form.editing ? i18n("Host:") : i18n("Host*:")
            text: form.draft.host
            placeholderText: "192.168.1.10"
            onTextChanged: {
                form.draft.host = text;
                form.locationEdited();
            }
            Accessible.name: i18n("SSH server")
            Layout.fillWidth: true
        }

        FieldError {
            objectName: form.namePrefix + "HostError"
            field: hostField
            visible: form.draft.kindIsSftp && !form.draft.hostValid
            text: i18n("Enter a host name or an IP address.")
        }

        Controls.TextField {
            id: portField
            objectName: form.namePrefix + "PortField"
            visible: form.draft.kindIsSftp
            Kirigami.FormData.label: i18n("Port:")
            text: form.draft.port
            inputMethodHints: Qt.ImhDigitsOnly
            onTextChanged: {
                form.draft.port = text;
                form.locationEdited();
            }
            Accessible.name: i18n("SSH port")
        }

        FieldError {
            objectName: form.namePrefix + "PortError"
            field: portField
            visible: form.draft.kindIsSftp && !form.draft.portValid
            text: i18n("Enter a port from 1 to 65535.")
        }

        Controls.TextField {
            id: sftpUserField
            objectName: form.namePrefix + "SftpUserField"
            visible: form.draft.kindIsSftp
            Kirigami.FormData.label: form.editing ? i18n("User:") : i18n("User*:")
            text: form.draft.username
            onTextChanged: {
                form.draft.username = text;
                form.locationEdited();
            }
            Accessible.name: i18n("SSH user")
            Layout.fillWidth: true
        }

        FieldError {
            objectName: form.namePrefix + "SftpUserError"
            field: sftpUserField
            visible: form.draft.kindIsSftp && !form.draft.sftpUserValid
            text: i18n("Enter the user name on the server: only letters, digits, ‘.’, ‘_’ and ‘-’.")
        }

        Controls.TextField {
            id: sftpPathField
            objectName: form.namePrefix + "SftpPathField"
            visible: form.draft.kindIsSftp
            Kirigami.FormData.label: form.editing ? i18n("Path:") : i18n("Path*:")
            text: form.draft.sftpPath
            placeholderText: "/srv/backup"
            onTextChanged: {
                form.draft.sftpPath = text;
                form.locationEdited();
            }
            Accessible.name: i18n("Repository path on the server")
            Layout.fillWidth: true
        }

        FieldError {
            objectName: form.namePrefix + "SftpPathError"
            field: sftpPathField
            visible: form.draft.kindIsSftp && !form.draft.sftpPathValid
            text: form.draft.sftpPathError !== "" ? form.draft.sftpPathError
                : i18n("Enter an absolute path or one relative to the home folder, not starting with ‘~’.")
            Layout.preferredWidth: Kirigami.Units.gridUnit * 24
        }

        Item {
            visible: form.draft.kindIsSftp
            Kirigami.FormData.label: i18n("Login:")
            Kirigami.FormData.labelAlignment: Qt.AlignTop
            implicitWidth: 0
            implicitHeight: sshKeyHintLbl.implicitHeight
            Layout.fillWidth: true

            Controls.Label {
                id: sshKeyHintLbl
                objectName: form.namePrefix + "SshKeyHint"
                width: parent.width
                text: i18n("With your SSH key or the ssh-agent. Copy your public key to the server first, for example with ssh-copy-id.")
                wrapMode: Text.Wrap
            }
        }

        // Generic form: the repository URL, or for the rclone card only the remote after `rclone:`.
        Controls.TextField {
            id: urlField
            objectName: form.namePrefix + "UrlField"
            visible: form.draft.kindIsGeneric
            Kirigami.FormData.label: form.draft.asksRcloneRemote
                ? (form.editing ? i18n("rclone remote:") : i18n("rclone remote*:"))
                : (form.editing ? i18n("Repository URL:") : i18n("Repository URL*:"))
            text: form.draft.asksRcloneRemote ? form.draft.location.replace(/^rclone:/, "") : form.draft.location
            placeholderText: form.draft.asksRcloneRemote ? "myremote:backups/laptop" : "b2:bucket-name:backups/laptop"
            onTextChanged: {
                var url = form.draft.asksRcloneRemote ? "rclone:" + text.replace(/^rclone:/, "") : text;
                if (url !== form.draft.location) {
                    form.draft.location = url;
                    form.locationEdited();
                }
            }
            Accessible.name: form.draft.asksRcloneRemote ? i18n("rclone remote") : i18n("Repository URL")
            Layout.fillWidth: true
        }

        FieldError {
            objectName: form.namePrefix + "GenericError"
            field: urlField
            visible: form.draft.kindIsGeneric && form.draft.genericErrors.url !== ""
            text: form.draft.genericErrors.url
            Layout.preferredWidth: Kirigami.Units.gridUnit * 24
        }

        Kirigami.Separator {
            visible: form.draft.kindIsGeneric
            Kirigami.FormData.isSection: true
            Kirigami.FormData.label: i18n("Environment Variables")
        }

        Item {
            visible: form.draft.kindIsGeneric
            implicitWidth: 0
            implicitHeight: envHintLbl.implicitHeight
            Layout.fillWidth: true

            Controls.Label {
                id: envHintLbl
                objectName: form.namePrefix + "EnvHint"
                width: parent.width
                text: i18n("Settings the storage service reads, for example its account ID and key. Secret values are kept only in the password store.")
                wrapMode: Text.Wrap
            }
        }

        // The rows in one layout: the form layout keeps one item while rows come and go.
        ColumnLayout {
            visible: form.draft.kindIsGeneric && form.draft.envModel.count > 0
            Layout.fillWidth: true

            spacing: Kirigami.Units.smallSpacing

            // Sizes of the switch and the button of a row, so the stand-ins below take the
            // width of the real ones and no height.
            Controls.Switch {
                id: switchProbe
                visible: false
                text: i18n("Secret")
            }

            Controls.ToolButton {
                id: removeProbe
                visible: false
                icon.name: "list-remove-symbolic"
                display: Controls.AbstractButton.IconOnly
            }

            // Column labels over their fields.
            RowLayout {
                Layout.fillWidth: true
                Controls.Label {
                    text: Texts.label("name")
                    font: Kirigami.Theme.smallFont
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 6
                    Layout.fillWidth: true
                }

                Controls.Label {
                    text: i18n("Value")
                    font: Kirigami.Theme.smallFont
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 6
                    Layout.fillWidth: true
                }

                Item {
                    implicitWidth: switchProbe.implicitWidth
                    implicitHeight: 0
                }

                Item {
                    implicitWidth: removeProbe.implicitWidth
                    implicitHeight: 0
                }
            }

            // Not a list: form rows of the environment variables
            Repeater {
                id: envRepeater
                model: form.draft.envModel

                delegate: RowLayout {
                    id: envRow

                    required property int index
                    required property string name
                    required property bool secret
                    required property string value

                    objectName: form.namePrefix + "EnvRow_" + index
                    readonly property Item nameField: envNameInput
                    readonly property Item valueField: envValueInput
                    Layout.fillWidth: true

                    Controls.TextField {
                        id: envNameInput
                        objectName: form.namePrefix + "EnvName_" + envRow.index
                        text: envRow.name
                        placeholderText: i18n("NAME")
                        Accessible.name: i18n("Variable name")
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 6
                        Layout.fillWidth: true
                        onTextChanged: if (text !== envRow.name) form.draft.editEnvVar(envRow.index, "name", text)
                    }

                    Kirigami.PasswordField {
                        id: envValueInput
                        objectName: form.namePrefix + "EnvValue_" + envRow.index
                        // Shown on request; a value that is no secret is always shown.
                        property bool revealed: false
                        text: envRow.value
                        showPassword: !envRow.secret || revealed
                        rightActions: envRow.secret ? [envRevealAction] : []
                        placeholderText: form.editing && envRow.secret ? i18n("Leave empty to keep the saved value") : i18n("Value")
                        Accessible.name: i18n("Variable value")
                        Accessible.description: placeholderText
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 6
                        Layout.fillWidth: true
                        onTextChanged: if (text !== envRow.value) form.draft.editEnvVar(envRow.index, "value", text)

                        Kirigami.Action {
                            id: envRevealAction
                            icon.name: envValueInput.revealed ? "password-show-off-symbolic" : "password-show-on-symbolic"
                            text: envValueInput.revealed ? i18n("Hide Value") : i18n("Show Value")
                            onTriggered: envValueInput.revealed = !envValueInput.revealed
                        }
                    }

                    Controls.Switch {
                        objectName: form.namePrefix + "EnvSecret_" + envRow.index
                        text: i18n("Secret")
                        checked: envRow.secret
                        Accessible.name: i18n("Secret: keep the value only in the password store")
                        onToggled: form.draft.editEnvVar(envRow.index, "secret", checked)
                    }

                    Controls.ToolButton {
                        objectName: form.namePrefix + "EnvRemove_" + envRow.index
                        icon.name: "list-remove-symbolic"
                        text: i18n("Remove Variable")
                        display: Controls.AbstractButton.IconOnly
                        Accessible.name: text
                        onClicked: form.draft.removeEnvVar(envRow.index)
                        WrappedToolTip {
                            visible: parent.hovered
                            text: parent.text
                        }
                    }
                }
            }
        }

        FieldError {
            objectName: form.namePrefix + "EnvError"
            field: form.refusedEnvNameField(envRepeater.count, text)
            visible: form.draft.kindIsGeneric && form.draft.genericErrors.env !== ""
            text: form.draft.genericErrors.env
            Layout.preferredWidth: Kirigami.Units.gridUnit * 24
        }

        Controls.Button {
            id: envAddButton
            objectName: form.namePrefix + "EnvAdd"
            visible: form.draft.kindIsGeneric
            icon.name: "list-add-symbolic"
            text: i18n("Add Variable")
            Accessible.name: text
            onClicked: form.draft.addEnvVar()
        }

        FieldError {
            objectName: form.namePrefix + "EnvSecretsError"
            field: form.emptySecretValueField(envRepeater.count, form.draft.keysValid)
            visible: form.draft.kindIsGeneric && !form.draft.keysValid
            text: i18n("Enter a value for every secret variable.")
        }

        Controls.TextField {
            id: endpointField
            objectName: form.namePrefix + "EndpointField"
            visible: form.draft.kindIsS3
            Kirigami.FormData.label: form.editing ? i18n("Endpoint:") : i18n("Endpoint*:")
            text: form.draft.endpoint
            placeholderText: "https://s3.example.com"
            onTextChanged: {
                form.draft.endpoint = text;
                form.locationEdited();
            }
            Accessible.name: i18n("S3 endpoint")
            Layout.fillWidth: true
        }

        FieldError {
            objectName: form.namePrefix + "EndpointError"
            field: endpointField
            visible: form.draft.kindIsS3 && !form.draft.endpointValid
            text: i18n("Enter the address with http:// or https://, without a path.")
        }

        Controls.TextField {
            id: bucketField
            objectName: form.namePrefix + "BucketField"
            visible: form.draft.kindIsS3
            Kirigami.FormData.label: form.editing ? i18n("Bucket:") : i18n("Bucket*:")
            text: form.draft.bucket
            onTextChanged: {
                form.draft.bucket = text;
                form.locationEdited();
            }
            Accessible.name: i18n("S3 bucket")
            Layout.fillWidth: true
        }

        FieldError {
            objectName: form.namePrefix + "BucketError"
            field: bucketField
            visible: form.draft.kindIsS3 && !form.draft.bucketValid
            text: i18n("Use 3 to 63 lowercase letters, digits, dots or hyphens.")
        }

        Controls.TextField {
            id: s3PathField
            objectName: form.namePrefix + "S3PathField"
            visible: form.draft.kindIsS3
            Kirigami.FormData.label: i18n("Path:")
            text: form.draft.s3Path
            onTextChanged: {
                form.draft.s3Path = text;
                form.locationEdited();
            }
            Accessible.name: i18n("Path in the bucket")
            Layout.fillWidth: true
        }

        FieldError {
            objectName: form.namePrefix + "S3PathError"
            field: s3PathField
            visible: form.draft.kindIsS3 && !form.draft.s3PathValid
            text: i18n("Use no spaces, quotes, #, ? or %, and no empty, . or .. parts.")
        }

        Controls.TextField {
            id: regionField
            objectName: form.namePrefix + "RegionField"
            visible: form.draft.kindIsS3
            Kirigami.FormData.label: i18n("Region:")
            text: form.draft.region
            onTextChanged: {
                form.draft.region = text;
                form.locationEdited();
            }
            Accessible.name: i18n("S3 region")
            Layout.fillWidth: true
        }

        FieldError {
            objectName: form.namePrefix + "RegionError"
            field: regionField
            visible: form.draft.kindIsS3 && !form.draft.regionValid
            text: i18n("Use no spaces in the region.")
        }

        Controls.TextField {
            id: accessKeyField
            objectName: form.namePrefix + "AccessKeyField"
            visible: form.draft.kindIsS3
            Kirigami.FormData.label: form.editing ? i18n("Access key:") : i18n("Access key*:")
            placeholderText: form.editing ? i18n("Leave empty to keep the saved key") : ""
            text: form.draft.accessKeyId
            onTextChanged: {
                form.draft.accessKeyId = text;
                form.locationEdited();
            }
            Accessible.name: i18n("S3 access key")
            Layout.fillWidth: true
        }

        Kirigami.PasswordField {
            id: secretKeyField
            objectName: form.namePrefix + "SecretKeyField"
            visible: form.draft.kindIsS3
            Kirigami.FormData.label: form.editing ? i18n("Secret key:") : i18n("Secret key*:")
            placeholderText: form.editing ? i18n("Leave empty to keep the saved key") : ""
            text: form.draft.secretAccessKey
            onTextChanged: {
                form.draft.secretAccessKey = text;
                form.locationEdited();
            }
            Accessible.name: i18n("S3 secret key")
            Layout.fillWidth: true
        }

        FieldError {
            objectName: form.namePrefix + "KeysError"
            field: accessKeyField
            visible: form.draft.kindIsS3 && !form.draft.keysValid
            text: i18n("Enter the access key and the secret key.")
        }

        // Ends the variables section of the generic form, so the repository rows stand apart.
        Kirigami.Separator {
            visible: form.draft.kindIsGeneric
            Kirigami.FormData.isSection: true
        }

        Controls.ComboBox {
            objectName: form.namePrefix + "SetupModeCombo"
            visible: form.appBackend.expert_mode && !form.draft.forcedConnectMode
            Kirigami.FormData.label: i18n("Repository:")
            implicitWidth: 0
            Layout.fillWidth: true
            model: form.setupModes.map(mode => mode === "init" ? i18n("Create new repository") : i18n("Connect existing repository"))
            currentIndex: Math.max(0, form.setupModes.indexOf(form.draft.setupMode))
            Accessible.name: i18n("Repository setup mode")
            onActivated: {
                form.draft.setupMode = form.setupModes[currentIndex];
                if (form.editing && form.draft.setupMode === "connect") {
                    form.draft.repoPassword = "";
                    form.draft.repoPasswordConfirm = "";
                }
                form.locationEdited();
            }
        }

        Controls.TextField {
            visible: form.draft.kindIsRest
            Kirigami.FormData.label: Texts.label("username_label")
            implicitWidth: 0
            Layout.fillWidth: true
            text: form.draft.username
            onTextChanged: {
                form.draft.username = text;
                form.locationEdited();
            }
            Accessible.name: i18n("REST username")
        }

        Kirigami.PasswordField {
            visible: form.draft.kindIsRest
            Kirigami.FormData.label: i18n("Server password:")
            implicitWidth: 0
            Layout.fillWidth: true
            placeholderText: form.editing ? i18n("Leave empty to keep the saved password") : ""
            text: form.draft.restPassword
            onTextChanged: {
                form.draft.restPassword = text;
                form.locationEdited();
            }
            Accessible.name: i18n("REST server password")
        }

        Kirigami.PasswordField {
            id: repoPasswordField
            objectName: form.namePrefix + "RepoPasswordField"
            visible: (form.editing && form.draft.setupMode === "init") || (!form.editing && form.draft.setupMode === "connect")
            Kirigami.FormData.label: form.editing ? i18n("Backup password:") : Texts.label("required_backup_password_label")
            implicitWidth: 0
            Layout.fillWidth: true
            placeholderText: form.editing ? i18n("Leave empty to keep the saved password") : ""
            text: form.draft.repoPassword
            onTextChanged: {
                if (visible && form.draft.repoPassword !== text) {
                    form.draft.repoPassword = text;
                    form.locationEdited();
                }
            }
            Accessible.name: Texts.label("backup_password")
        }

        FieldError {
            objectName: form.namePrefix + "RepoPasswordRuleError"
            field: repoPasswordField
            visible: repoPasswordField.visible && text.length > 0
            text: form.draft.repoPasswordProblem
        }

        Controls.Button {
            objectName: form.namePrefix + "UpdatePasswordButton"
            visible: form.editing && form.draft.setupMode === "connect"
            Kirigami.FormData.label: i18n("Backup password:")
            icon.name: "dialog-password-symbolic"
            text: GuiHelpers.recoveryActionLabel("update_stored_password")
            Accessible.name: form.editing && form.draft.name.trim() !== ""
                ? text + " – " + form.draft.name.trim()
                : text
            enabled: form.draft.destinationId !== "" && !form.draft.testing && form.appBackend.blocking_kind === ""
            onClicked: form.updateSavedPasswordRequested()
        }

        Controls.CheckBox {
            id: recoveryPassphraseCheck
            objectName: form.namePrefix + "RecoveryPassphraseCheck"
            visible: !form.editing && form.draft.setupMode === "connect" && form.allowRecoveryPassphrase
            checked: form.draft.asRecoveryPassphrase
            onToggled: form.draft.asRecoveryPassphrase = checked
            text: i18n("This is a recovery passphrase")
            Accessible.name: text
        }

        Controls.Button {
            objectName: form.namePrefix + "TestButton"
            icon.name: "network-connect-symbolic"
            text: i18n("Test Connection")
            enabled: form.draft.detailsValid && form.draft.repoPasswordAccepted && !form.draft.testing && form.appBackend.blocking_kind === ""
            Accessible.name: text
            onClicked: form.draft.runConnectionTest()
        }

        Item {
            visible: form.appBackend.blocking_kind !== ""
            implicitWidth: 0
            implicitHeight: testDisabledReasonLbl.implicitHeight
            Layout.fillWidth: true

            Controls.Label {
                id: testDisabledReasonLbl
                objectName: form.namePrefix + "TestDisabledReason"
                width: parent.width
                text: form.appBackend.onboarding_restic_message !== ""
                    ? form.appBackend.onboarding_restic_message
                    : form.appBackend.blocking_message
                textFormat: Text.PlainText
                opacity: 0.75
                wrapMode: Text.WordWrap
            }
        }
    }

    // Right below «Test Connection»: the result belongs to the button.
    // The connection test is on its way; its result replaces this line.
    Kirigami.InlineMessage {
        objectName: form.namePrefix + "TestingMessage"
        Layout.fillWidth: true
        type: Kirigami.MessageType.Information
        visible: form.draft.testing
        text: i18n("Testing the connection…")
    }

    LiteralMessage {
        objectName: form.namePrefix + "FeedbackBanner"
        Layout.fillWidth: true
        // An unknown server is a question, not an error; a changed host key stays an error.
        type: form.draft.testFeedbackOk ? Kirigami.MessageType.Positive
            : form.draft.hostKeyCurrent && !form.draft.hostKeyReplaces ? Kirigami.MessageType.Information
            : Kirigami.MessageType.Error
        visible: form.draft.testFeedback !== ""
        plainText: form.draft.testFeedback
        breakSentences: !form.draft.testFeedbackOk
            && (form.appBackend.connection_test_error_kind === "auth_failed"
                || form.appBackend.connection_test_error_kind === "wrong_password"
                || form.appBackend.connection_test_error_kind === "secret_store_locked")
        // «Reachable» has its fixed icon; the other results keep the icon of their type.
        icon.name: form.draft.testFeedbackOk ? "network-connect" : ""
        actions: [
            Kirigami.Action {
                objectName: form.namePrefix + "ShowHostKeyAction"
                icon.name: "security-high-symbolic"
                text: i18n("Trust Server…")
                visible: !form.draft.testFeedbackOk && form.draft.hostKeyCurrent && !form.draft.hostKeyReplaces
                onTriggered: hostKeyDialog.open()
            },
            Kirigami.Action {
                objectName: form.namePrefix + "ConfirmHostKeyAgainAction"
                icon.name: "security-medium-symbolic"
                text: i18n("Confirm Key Again…")
                visible: !form.draft.testFeedbackOk && form.draft.hostKeyReplaces
                onTriggered: hostKeyReplaceDialog.open()
            },
            Kirigami.Action {
                objectName: form.namePrefix + "SwitchToInitAction"
                icon.name: "folder-new-symbolic"
                text: i18n("Create New Repository")
                visible: form.editing && !form.draft.testFeedbackOk && form.draft.setupMode === "connect"
                    && form.appBackend.connection_test_error_kind === "repository_missing"
                onTriggered: {
                    form.draft.setupMode = "init";
                    form.locationEdited();
                    form.draft.runConnectionTest();
                }
            },
            Kirigami.Action {
                objectName: form.namePrefix + "CheckKeysAction"
                icon.name: "dialog-password-symbolic"
                text: i18n("Check Keys")
                visible: form.draft.kindIsS3 && !form.draft.testFeedbackOk
                    && form.appBackend.connection_test_error_kind === "auth_failed"
                onTriggered: {
                    secretKeyField.forceActiveFocus();
                    secretKeyField.selectAll();
                }
            },
            Kirigami.Action {
                objectName: form.namePrefix + "UnlockSecretStoreAction"
                icon.name: "dialog-password-symbolic"
                text: Texts.label("unlock_ellipsis")
                visible: !form.draft.testFeedbackOk
                    && form.appBackend.connection_test_error_kind === "secret_store_locked"
                onTriggered: form.appBackend.unlockSecretStore()
            },
            Kirigami.Action {
                objectName: form.namePrefix + "HelpAction"
                icon.name: "help-contents-symbolic"
                text: Texts.label("help")
                visible: !form.draft.testFeedbackOk
                    && GuiHelpers.connectionTestHasHelp(form.appBackend.connection_test_error_kind)
                onTriggered: {
                    var fallbackUrl = GuiHelpers.openHelpForConnectionTest(form.appBackend.connection_test_error_kind);
                    if (fallbackUrl !== "" && form.hostWindow && typeof form.hostWindow.openHandbookUrlDialog === "function") {
                        form.hostWindow.openHandbookUrlDialog(fallbackUrl);
                    }
                }
            }
        ]
    }

    // Below the message rather than inside it: next to the message the long label leaves the text
    // no room.
    Controls.Button {
        objectName: form.namePrefix + "AddAsNewButton"
        icon.name: "list-add-symbolic"
        text: i18n("Add as New Destination…")
        visible: form.editing && form.draft.testFeedback !== "" && !form.draft.testFeedbackOk
            && form.appBackend.connection_test_error_kind === "other_repository"
        Accessible.name: text
        onClicked: form.addAsNewRequested()
    }

    LiteralMessage {
        objectName: form.namePrefix + "NoteBanner"
        Layout.fillWidth: true
        type: Kirigami.MessageType.Warning
        visible: form.draft.connectionVerified && form.draft.testNote !== ""
        plainText: form.draft.testNote
    }

    Controls.CheckBox {
        objectName: form.namePrefix + "NoteConfirmCheck"
        visible: form.draft.connectionVerified && form.draft.testNote !== ""
        text: i18n("Use this folder anyway")
        checked: form.draft.testNoteConfirmed
        Accessible.name: text
        onToggled: form.draft.testNoteConfirmed = checked
    }
}
