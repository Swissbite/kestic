// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

Kirigami.ScrollablePage {
    id: page
    objectName: "destinationsListPage"
    title: Texts.label("destinations")

    required property var rootWindow
    required property var appBackend
    required property var destinationsModel

    property string selectedDestinationId: ""

    // The list whose selected row gets the focus when the page is shown again.
    readonly property var primaryList: destinationsListView

    header: Kirigami.InlineViewHeader {
        objectName: "destinationsListHeader"
        width: parent.width
        text: i18np("%1 Destination", "%1 Destinations", destinationsListView.count)
        actions: [
            Kirigami.Action {
                id: addDestinationHeaderAction
                objectName: "addDestinationHeaderAction"
                icon.name: "list-add-symbolic"
                text: i18n("Add Destination…")
                enabled: appBackend.blocking_kind === ""
                onTriggered: rootWindow.openAddDestinationWizard()
            }
        ]
    }

    KeyboardList {
        id: destinationsListView
        objectName: "destinationsListView"
        model: destinationsModel
        spacing: Kirigami.Units.smallSpacing
        keyNavigationEnabled: true

        onActiveFocusChanged: {
            if (activeFocus && count > 0 && currentIndex < 0) {
                currentIndex = Math.max(0, destinationsModel.rowOf(page.selectedDestinationId));
            }
        }

        Kirigami.PlaceholderMessage {
            objectName: "destinationsEmptyPlaceholder"
            anchors.centerIn: parent
            // The list of destination types stays a readable block in a wide window.
            width: Math.min(parent.width - Kirigami.Units.largeSpacing * 4, Kirigami.Units.gridUnit * 30)
            // Nothing is known before the first state arrived.
            visible: destinationsListView.count === 0 && !appBackend.state_loading
            icon.name: "network-server"
            text: i18n("No destinations yet")
            explanation: i18n("Store encrypted backups on an external drive or USB stick, or in a folder on another disk. You can also use a NAS or server via SSH, a REST server, cloud storage, or cloud services via rclone.")
            helpfulAction: Kirigami.Action {
                id: destinationsEmptyAddAction
                objectName: "destinationsEmptyAddAction"
                icon.name: "list-add-symbolic"
                text: i18n("Add Destination…")
                enabled: appBackend.blocking_kind === ""
                onTriggered: rootWindow.openAddDestinationWizard()
            }
        }

        delegate: Controls.ItemDelegate {
            id: row
            objectName: "destinationListItem"
            required property int index
            required property string destinationId
            required property string name
            required property string kindName
            required property bool isRemovable
            required property int backupCount
            required property string statusText
            required property string statusIcon
            required property string statusColorKind
            required property bool hasProblem

            width: ListView.view.width
            focusPolicy: Qt.ClickFocus
            highlighted: page.selectedDestinationId === destinationId
            readonly property bool shownSelected: highlighted || down
            Accessible.name: name
            Accessible.description: statusText
            Accessible.selectable: true
            Accessible.selected: highlighted

            onClicked: {
                ListView.view.currentIndex = index;
                page.selectedDestinationId = destinationId;
                row.forceActiveFocus(Qt.TabFocusReason);
                rootWindow.openDestinationDetailById(destinationId);
            }

            FocusRing {
                target: row
            }

            contentItem: RowLayout {
                spacing: Kirigami.Units.mediumSpacing

                RowIcon {
                    iconSize: Kirigami.Units.iconSizes.medium
                    source: (row.kindName === "rest" || row.kindName === "sftp") ? "network-server" : (row.kindName === "s3" || row.kindName === "generic") ? "folder-cloud" : row.isRemovable ? "drive-removable-media" : "folder"
                    objectName: "destinationRowIcon"
                    onSelection: row.shownSelected
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing / 2

                    Kirigami.Heading {
                        level: 4
                        text: row.name
                        textFormat: Text.PlainText
                        color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }

                    Controls.Label {
                        text: i18np("%2 · %1 backup", "%2 · %1 backups", row.backupCount, row.statusText)
                        textFormat: Text.PlainText
                        color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        opacity: row.shownSelected ? 1.0 : 0.8
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }
                }

                Kirigami.Icon {
                    source: row.hasProblem ? "emblem-important-symbolic" : row.statusIcon
                    color: row.shownSelected
                        ? Kirigami.Theme.highlightedTextColor
                        : rootWindow.iconColorFor(row.hasProblem ? "negative" : row.statusColorKind, page.Kirigami.Theme)
                    selected: row.shownSelected
                    Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                    Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                }
            }
        }
    }
}
