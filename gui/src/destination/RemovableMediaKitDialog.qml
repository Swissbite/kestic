// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Lists mounted removable media from UDisks2 so the user can save the recovery kit directly onto
// a separate drive without navigating a file dialog.
Kirigami.Dialog {
    id: dialog

    required property var appBackend
    property string namePrefix: "kit"

    signal driveChosen(string mountPoint, string driveName)

    objectName: dialog.namePrefix + "RemovableMediaDialog"
    title: i18n("Save to Removable Media")
    standardButtons: Kirigami.Dialog.Cancel
    closePolicy: Controls.Popup.CloseOnEscape | Controls.Popup.CloseOnReleaseOutside
    padding: Kirigami.Units.largeSpacing
    preferredWidth: Kirigami.Units.gridUnit * 24

    property var drives: []
    property string loadError: ""
    property int pendingDrives: 0
    property string selectedMountPoint: ""
    property string selectedDriveName: ""

    function displayNameFor(entry) {
        if (!entry) return "";
        if (entry.label && entry.label !== "") return entry.label;
        var clean = (entry.mount_point || "").replace(/\/+$/, "");
        var parts = clean.split("/");
        return parts.length > 0 ? parts[parts.length - 1] : "";
    }

    function reload() {
        dialog.pendingDrives = dialog.appBackend.removableDrivesJson();
    }

    onOpened: reload()
    onClosed: destroy()

    Connections {
        target: dialog.appBackend
        function onDaemonCallDone(request, ok, result) {
            if (request !== dialog.pendingDrives) return;
            dialog.pendingDrives = 0;
            var reply = {};
            try {
                reply = JSON.parse(result);
            } catch (e) {
                reply = {};
            }
            dialog.drives = reply.drives || [];
            dialog.loadError = reply.error || "";
            if (dialog.drives.length === 1) {
                dialog.selectedMountPoint = dialog.drives[0].mount_point || "";
                dialog.selectedDriveName = dialog.displayNameFor(dialog.drives[0]);
            } else {
                var stillPresent = false;
                for (var i = 0; i < dialog.drives.length; ++i) {
                    if (dialog.drives[i].mount_point === dialog.selectedMountPoint) {
                        stillPresent = true;
                        break;
                    }
                }
                if (!stillPresent) {
                    dialog.selectedMountPoint = "";
                    dialog.selectedDriveName = "";
                }
            }
        }
    }

    customFooterActions: [
        DialogAction {
            id: saveHereAction
            objectName: dialog.namePrefix + "RemovableMediaSaveAction"
            icon.name: "document-save-symbolic"
            text: i18n("Save Here")
            buttonRole: Controls.DialogButtonBox.AcceptRole
            enabled: dialog.selectedMountPoint !== ""
            onTriggered: {
                dialog.driveChosen(dialog.selectedMountPoint, dialog.selectedDriveName);
                dialog.close();
            }
        }
    ]
    footer: DialogFooter { dialog: dialog }

    ColumnLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing

        Controls.Label {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            text: i18n("Choose a mounted removable drive. The kit is written as a private file and verified afterwards.")
        }

        KeyboardList {
            objectName: dialog.namePrefix + "RemovableMediaList"
            Layout.fillWidth: true
            implicitHeight: Math.min(contentHeight, Kirigami.Units.gridUnit * 12)
            visible: dialog.drives.length > 0
            model: dialog.drives

            delegate: TitleSubtitleDelegate {
                id: mediaRow

                required property var modelData
                required property int index

                objectName: dialog.namePrefix + "RemovableMedia_" + index
                width: ListView.view.width
                focusPolicy: Qt.ClickFocus
                text: dialog.displayNameFor(modelData)
                subtitle: modelData.mount_point || ""
                icon.name: "drive-removable-media"
                checkable: true
                checked: dialog.selectedMountPoint === (modelData.mount_point || "")
                highlighted: checked
                Accessible.name: text
                Accessible.description: subtitle
                onClicked: {
                    ListView.view.currentIndex = index;
                    dialog.selectedMountPoint = modelData.mount_point || "";
                    dialog.selectedDriveName = dialog.displayNameFor(modelData);
                    checked = Qt.binding(() => dialog.selectedMountPoint === (mediaRow.modelData.mount_point || ""));
                }

                FocusRing {
                    target: mediaRow
                }
            }
        }

        Kirigami.LoadingPlaceholder {
            objectName: dialog.namePrefix + "RemovableMediaLoading"
            Layout.fillWidth: true
            visible: dialog.drives.length === 0 && dialog.pendingDrives !== 0
            text: Texts.label("loading")
        }

        LiteralMessage {
            objectName: dialog.namePrefix + "RemovableMediaEmpty"
            Layout.fillWidth: true
            type: dialog.loadError !== "" ? Kirigami.MessageType.Error : Kirigami.MessageType.Information
            visible: dialog.drives.length === 0 && dialog.pendingDrives === 0
            plainText: dialog.loadError !== "" ? dialog.loadError : Texts.label("no_removable_drive")
            actions: [
                Kirigami.Action {
                    icon.name: "view-refresh-symbolic"
                    text: Texts.label("check_again")
                    onTriggered: dialog.reload()
                }
            ]
        }

        Controls.Button {
            objectName: dialog.namePrefix + "RemovableMediaRefreshButton"
            visible: dialog.drives.length > 0
            Layout.topMargin: Kirigami.Units.smallSpacing
            icon.name: "view-refresh-symbolic"
            text: Texts.label("check_again")
            Accessible.name: text
            onClicked: dialog.reload()
        }
    }
}
