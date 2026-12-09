// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// The recovery kit as the user keeps it: the kit text (address, passphrase, access hint) in a
// fixed-width font, saving it as a file, and the required confirmation that it is stored
// safely. The passphrase has no copy button: the clipboard would keep it.
ColumnLayout {
    id: sheet
    objectName: namePrefix + "KitSheet"

    required property var appBackend
    // The text of the kit, the same that a saved file holds.
    property string kitText: ""
    property string namePrefix: "kit"
    // The source of a backup that is being set up together with the destination: saving the kit
    // file inside it triggers the same warning as saved backup sources.
    property string chosenSource: ""
    property alias stored: storedCheck.checked
    // The confirmation check box, for the focus after a page shows the kit.
    readonly property Item storedCheckItem: storedCheck

    spacing: Kirigami.Units.largeSpacing

    // The last result of «Save as File…» or «Save to Removable Media…»: error text, inside-source
    // warning, drive success message (with unmount advice), or plain save.
    property string saveError: ""
    property string saveWarning: ""
    property string saveSuccessMessage: ""
    property bool saved: false

    // A new passphrase or address makes another kit: a file saved before holds the old one.
    onKitTextChanged: {
        saveError = "";
        saveWarning = "";
        saveSuccessMessage = "";
        saved = false;
    }

    function applySaveReply(res) {
        if (res && res.status === "saved") {
            saveError = "";
            saveWarning = "";
            saveSuccessMessage = res.message || "";
            saved = true;
        } else if (res && res.status === "saved_in_source") {
            saveError = "";
            saveWarning = res.message || "";
            saveSuccessMessage = "";
            saved = true;
        } else {
            saveError = (res && res.message) ? res.message : "";
            saveWarning = "";
            saveSuccessMessage = "";
            saved = false;
        }
    }

    // Writes the kit to `url` (a `file://` URL from the save dialog).
    function saveTo(url) {
        var res;
        try {
            res = JSON.parse(appBackend.saveRecoveryKitFile(url, kitText, chosenSource));
        } catch (e) {
            res = { status: "error", message: String(e) };
        }
        applySaveReply(res);
    }

    // Writes the kit to `mountPoint` on a removable drive and verifies read-back.
    function saveToDrive(mountPoint, driveName) {
        var res;
        try {
            res = JSON.parse(appBackend.saveRecoveryKitToDrive(mountPoint, driveName, kitText, chosenSource));
        } catch (e) {
            res = { status: "error", message: String(e) };
        }
        applySaveReply(res);
    }

    Controls.Label {
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        text: i18n("Without this computer, or if the password is lost, only the kit gets you to your data.")
    }

    Controls.Frame {
        Layout.fillWidth: true

        Controls.Label {
            objectName: sheet.namePrefix + "KitText"
            width: parent.width
            text: sheet.kitText
            textFormat: Text.PlainText
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
            font: Kirigami.Theme.fixedWidthFont
            Accessible.name: i18n("Recovery kit")
            Accessible.description: text
        }
    }

    Flow {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing

        Controls.Button {
            objectName: sheet.namePrefix + "SaveFileButton"
            text: Texts.label("save_as_file")
            icon.name: "document-save-as-symbolic"
            enabled: sheet.kitText !== ""
            Accessible.name: text
            onClicked: saveDialogComponent.createObject(sheet).open()
        }

        Controls.Button {
            objectName: sheet.namePrefix + "SaveMediaButton"
            text: i18n("Save to Removable Media…")
            icon.name: "drive-removable-media-symbolic"
            enabled: sheet.kitText !== ""
            Accessible.name: text
            onClicked: removableMediaDialogComponent.createObject(sheet).open()
        }
    }

    LiteralMessage {
        objectName: sheet.namePrefix + "SaveMessage"
        Layout.fillWidth: true
        visible: sheet.saveError !== "" || sheet.saveWarning !== "" || sheet.saved
        type: sheet.saveError !== ""
            ? Kirigami.MessageType.Error
            : (sheet.saveWarning !== "" ? Kirigami.MessageType.Warning : Kirigami.MessageType.Positive)
        plainText: sheet.saveError !== ""
            ? sheet.saveError
            : (sheet.saveWarning !== ""
                ? sheet.saveWarning
                : (sheet.saveSuccessMessage !== "" ? sheet.saveSuccessMessage : i18n("Recovery kit saved.")))
    }

    Controls.CheckBox {
        id: storedCheck
        objectName: sheet.namePrefix + "StoredCheck"
        Layout.fillWidth: true
        text: i18n("Recovery kit stored safely")
        Accessible.name: text
    }

    Component {
        id: saveDialogComponent

        FileDialog {
            objectName: sheet.namePrefix + "SaveDialog"
            title: i18n("Save Recovery Kit")
            fileMode: FileDialog.SaveFile
            // An existing file is refused when saving, never replaced.
            options: FileDialog.DontConfirmOverwrite
            defaultSuffix: "txt"
            nameFilters: [Texts.label("text_files_filter")]
            onAccepted: {
                sheet.saveTo(selectedFile.toString());
                destroy();
            }
            onRejected: destroy()
        }
    }

    Component {
        id: removableMediaDialogComponent

        RemovableMediaKitDialog {
            appBackend: sheet.appBackend
            namePrefix: sheet.namePrefix
            onDriveChosen: function(mountPoint, driveName) {
                sheet.saveToDrive(mountPoint, driveName);
            }
        }
    }
}
