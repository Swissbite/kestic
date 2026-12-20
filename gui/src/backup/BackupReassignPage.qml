// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

ActionScrollablePage {
    id: page
    objectName: "backupReassignPage"
    title: Texts.label("destination")

    required property var appBackend
    required property var destinationsModel
    required property string backupId

    property var backupData: rootWindow.findBackupData(backupId)
    property string selectedDestId: ""
    property string selectedDestName: ""

    // The switch is on its way; the dialog takes no second one.
    property bool switching: false
    readonly property bool canSwitch: selectedDestId !== "" && backupData !== null && selectedDestId !== backupData.destinationId

    function handleEscape() {
        if (confirmReassignDialog.opened || confirmReassignDialog.visible) {
            confirmReassignDialog.close();
            return true;
        }
        return false;
    }

    actions: [
        Kirigami.Action {
            id: switchDestinationAction
            objectName: "switchDestinationAction"
            icon.name: "document-swap-symbolic"
            text: i18n("Switch Destination…")
            enabled: page.canSwitch && appBackend.blocking_kind !== "daemon_unreachable"
            onTriggered: confirmReassignDialog.open()
        },
        Kirigami.Action {
            id: closeReassignAction
            objectName: "closeReassignAction"
            icon.name: "window-close-symbolic"
            text: Texts.label("close")
            onTriggered: rootWindow.popSubPage()
        }
    ]

    Kirigami.PromptDialog {
        id: confirmReassignDialog
        objectName: "confirmReassignDialog"
        maximumWidth: Math.min(Kirigami.Units.gridUnit * 28, page.rootWindow.width - Kirigami.Units.largeSpacing * 4)
        title: i18n("Switch Destination?")
        standardButtons: Kirigami.Dialog.Cancel
        customFooterActions: [
            DialogAction {
                text: i18n("Switch Destination")
                icon.name: "document-swap-symbolic"
                enabled: !page.switching
                onTriggered: {
                    page.switching = true;
                    var req = appBackend.reassignBackup(backupId, page.selectedDestId);
                    page.reassignRequest = req;
                    rootWindow.afterDaemonCallFor(req, page, function(ok) {
                        page.reassignRequest = -1;
                        page.switching = false;
                        if (ok) {
                            confirmReassignDialog.close();
                            rootWindow.showToast(i18n("Destination updated"));
                            if (rootWindow.pageStack.currentItem === page) rootWindow.popSubPage();
                        }
                    });
                }
            }
        ]
        footer: DialogFooter { dialog: confirmReassignDialog }

        Controls.Label {
            objectName: "confirmReassignQuestionLabel"
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing
            visible: page.backupData !== null
            textFormat: Text.PlainText
            font.bold: true
            wrapMode: Text.Wrap
            text: page.backupData
                ? i18n("Back up ‘%1’ to ‘%2’?", page.backupData.name, page.selectedDestName)
                : ""
        }

        Kirigami.SelectableLabel {
            objectName: "confirmReassignDetailLabel"
            Layout.fillWidth: true
            Layout.bottomMargin: Kirigami.Units.largeSpacing
            visible: page.backupData !== null
            textFormat: TextEdit.PlainText
            wrapMode: TextEdit.Wrap
            text: page.backupData
                ? i18n("On ‘%1’ the snapshots start fresh, so the next backup reads all files again. The old snapshots stay on ‘%2’, and you can still restore them there.", page.selectedDestName, page.backupData.destinationName)
                : ""
        }
    }

    property int reassignRequest: -1
    Component.onDestruction: rootWindow.forgetPendingCall(reassignRequest)

    ColumnLayout {
        width: parent.width
        spacing: Kirigami.Units.largeSpacing

        Kirigami.Heading {
            level: 3
            Layout.topMargin: Kirigami.Units.largeSpacing
            text: i18n("Current Destination")
        }

        Controls.ItemDelegate {
            id: currentDestRow
            Layout.fillWidth: true
            enabled: false
            readonly property bool shownSelected: highlighted || down
            contentItem: RowLayout {
                spacing: Kirigami.Units.mediumSpacing
                Kirigami.Icon {
                    source: "network-server-symbolic"
                    selected: currentDestRow.shownSelected
                    Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                    Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                }
                Controls.Label {
                    objectName: "reassignCurrentDestLabel"
                    text: page.backupData ? page.backupData.destinationName : ""
                    textFormat: Text.PlainText
                    color: currentDestRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                    wrapMode: Text.Wrap
                    Layout.fillWidth: true
                }
            }
        }

        Kirigami.Heading {
            level: 3
            Layout.topMargin: Kirigami.Units.largeSpacing
            text: i18n("Choose Another Destination")
        }

        KeyboardList {
            objectName: "reassignDestinationsList"
            Layout.fillWidth: true
            Layout.preferredHeight: Math.max(contentHeight, Kirigami.Units.gridUnit * 8)
            model: destinationsModel
            currentIndex: -1
            spacing: Kirigami.Units.smallSpacing
            activeFocusOnTab: count > 1
            keyNavigationEnabled: true

            // Every destination except the backup's current one can be chosen.
            function selectable(i) {
                return !page.backupData
                    || destinationsModel.idAt(i) !== page.backupData.destinationId;
            }

            function firstSelectableIndex() {
                for (var i = 0; i < count; ++i) {
                    if (selectable(i)) {
                        return i;
                    }
                }
                return -1;
            }

            onActiveFocusChanged: {
                if (activeFocus && count > 0) {
                    if (currentIndex < 0 || (currentItem && currentItem.isCurrent)) {
                        var idx = firstSelectableIndex();
                        if (idx >= 0) {
                            currentIndex = idx;
                        }
                    }
                }
            }

            Keys.onUpPressed: function(event) {
                for (var i = currentIndex - 1; i >= 0; --i) {
                    if (selectable(i)) {
                        currentIndex = i;
                        event.accepted = true;
                        return;
                    }
                }
                event.accepted = false;
            }

            Keys.onDownPressed: function(event) {
                for (var i = currentIndex + 1; i < count; ++i) {
                    if (selectable(i)) {
                        currentIndex = i;
                        event.accepted = true;
                        return;
                    }
                }
                event.accepted = false;
            }

            delegate: Controls.ItemDelegate {
                id: row
                focusPolicy: Qt.ClickFocus
                objectName: "reassignDestItem"
                required property int index
                required property string destinationId
                required property string name
                required property string kindLabel
                required property string statusText
                required property string statusIcon
                required property string statusColorKind
                required property bool readOnly

                readonly property bool isCurrent: backupData !== null && destinationId === backupData.destinationId
                readonly property bool shownSelected: highlighted || down
                visible: !isCurrent
                enabled: !readOnly
                opacity: enabled ? 1.0 : 0.6
                height: visible ? implicitHeight : 0
                width: ListView.view.width
                highlighted: page.selectedDestId === destinationId
                Accessible.name: name

                onClicked: {
                    ListView.view.currentIndex = index;
                    page.selectedDestId = destinationId;
                    page.selectedDestName = name;
                }

                FocusRing {
                    target: row
                }

                contentItem: RowLayout {
                    spacing: Kirigami.Units.mediumSpacing
                    Kirigami.Icon {
                        source: row.statusIcon
                        color: row.shownSelected
                            ? Kirigami.Theme.highlightedTextColor
                            : rootWindow.iconColorFor(row.statusColorKind, page.Kirigami.Theme)
                        selected: row.shownSelected
                        Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                        Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: Kirigami.Units.smallSpacing / 2
                        Controls.Label {
                            text: row.name
                            textFormat: Text.PlainText
                            font.bold: true
                            color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                            Layout.fillWidth: true
                        }
                        Controls.Label {
                            text: row.kindLabel + " · " + row.statusText
                            textFormat: Text.PlainText
                            opacity: row.shownSelected ? 1.0 : 0.75
                            color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                            Layout.fillWidth: true
                        }
                    }
                }
            }
        }

        Controls.Button {
            text: Texts.label("add_new_destination_ellipsis")
            icon.name: "list-add-symbolic"
            enabled: appBackend.blocking_kind === ""
            Accessible.name: Texts.label("add_new_destination")
            onClicked: rootWindow.openAddDestinationWizard()
        }
    }
}
