// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

Kirigami.ScrollablePage {
    id: page
    objectName: "backupsListPage"
    title: Texts.label("backups")

    required property var rootWindow
    required property var appBackend
    required property var backupsModel

    property string selectedBackupId: ""

    // The list whose selected row gets the focus when the page is shown again.
    readonly property var primaryList: backupsListView

    // Opens the context menu of backup `row` (the entries of ⋮ in its detail): at the point `x`,
    // `y` of the row (a click), or at the row without a point (the keyboard).
    function openRowMenu(row, x, y) {
        backupsListView.currentIndex = row.index;
        rowMenu.backupId = row.backupId;
        rowMenu.backup = rootWindow.findBackupData(row.backupId);
        if (x === undefined) {
            // At the row as drawn: the style insets its background in the delegate.
            rootWindow.popupMenuAt(rowMenu, row.background ? row.background : row);
        } else {
            rowMenu.popup(row, x, y);
        }
    }

    // The entries of ⋮ in the detail of the backup.
    Controls.Menu {
        id: rowMenu
        objectName: "backupRowMenu"

        property string backupId: ""
        property var backup: null
        readonly property bool reachable: appBackend.daemon_usable

        Controls.MenuItem {
            objectName: "backupRowBackUpAnywayItem"
            text: Texts.label("back_up_now_anyway")
            visible: rowMenu.backup !== null && !rowMenu.backup.isRunning && rowMenu.backup.hasError
                && rowMenu.backup.errorAction === "update_stored_password"
            height: visible ? implicitHeight : 0
            enabled: rowMenu.backup !== null && rowMenu.backup.available && appBackend.blocking_kind === ""
            onTriggered: appBackend.startBackup(rowMenu.backupId)
        }
        Controls.MenuItem {
            objectName: "backupRowPreviewItem"
            text: Texts.label("preview_what_would_be_backed_up")
            enabled: rowMenu.reachable
            onTriggered: {
                rootWindow.openBackupDetailById(rowMenu.backupId);
                rootWindow.openBackupDryRunPreviewPage(rowMenu.backupId, "");
            }
        }
        Controls.MenuItem {
            objectName: "backupRowRenameItem"
            text: Texts.label("rename_ellipsis")
            enabled: rowMenu.reachable && rowMenu.backup !== null
            onTriggered: rootWindow.openRenameBackupDialog(rowMenu.backupId, rowMenu.backup.name)
        }
        Controls.MenuItem {
            objectName: "backupRowShowCommandItem"
            text: Texts.label("show_command")
            enabled: rowMenu.backup !== null
            onTriggered: rootWindow.openShowCommandDialog(
                appBackend.getBackupTransparentCommand(rowMenu.backupId), rowMenu.backup.name)
        }
        Controls.MenuItem {
            objectName: "backupRowRemoveItem"
            text: Texts.label("remove_from_kestic_ellipsis")
            enabled: rowMenu.reachable && rowMenu.backup !== null
            onTriggered: rootWindow.openRemoveBackupDialog(rowMenu.backupId, rowMenu.backup.name)
        }
    }

    header: Kirigami.InlineViewHeader {
        objectName: "backupsListHeader"
        width: parent.width
        text: i18np("%1 Backup", "%1 Backups", backupsListView.count)
        actions: [
            Kirigami.Action {
                id: newBackupHeaderAction
                objectName: "newBackupHeaderAction"
                icon.name: "list-add-symbolic"
                text: i18n("New Backup…")
                enabled: appBackend.daemon_usable
                onTriggered: rootWindow.openNewBackupWizard()
            }
        ]
    }

    KeyboardList {
        id: backupsListView
        objectName: "backupsListView"
        model: backupsModel
        spacing: Kirigami.Units.smallSpacing
        keyNavigationEnabled: true

        onActiveFocusChanged: {
            if (activeFocus && count > 0) {
                if (currentIndex < 0) {
                    currentIndex = Math.max(0, backupsModel.rowOf(page.selectedBackupId));
                }
            }
        }

        Kirigami.PlaceholderMessage {
            objectName: "backupsEmptyPlaceholder"
            anchors.centerIn: parent
            width: parent.width - Kirigami.Units.largeSpacing * 4
            // Nothing is known before the first state arrived.
            visible: backupsListView.count === 0 && !appBackend.state_loading
            icon.name: "folder-sync"
            text: Texts.label("no_backups")
            explanation: i18n("Create a backup to define what folder to back up and where to store it.")
            helpfulAction: Kirigami.Action {
                id: backupsEmptyAddAction
                objectName: "backupsEmptyAddAction"
                icon.name: "list-add-symbolic"
                text: i18n("New Backup…")
                enabled: appBackend.daemon_usable
                onTriggered: rootWindow.openNewBackupWizard()
            }
        }

        delegate: Controls.ItemDelegate {
            id: row
            objectName: "backupListItem"
            required property int index
            required property string backupId
            required property string name
            required property string sourceKind
            required property string statusText
            required property string statusIcon
            required property string statusColorKind
            required property string nextScheduledAtText
            required property string nextScheduledAtTooltip
            required property string statusTooltip
            required property bool isRunning
            required property bool metaPending
            // Keyboard focus opens one tooltip: the next backup's, else the status line's.
            readonly property bool focusShowsNext: !isRunning && nextScheduledAtText !== ""
                && nextScheduledAtTooltip !== ""

            width: ListView.view.width
            focusPolicy: Qt.ClickFocus
            highlighted: page.selectedBackupId === backupId
            readonly property bool shownSelected: highlighted || down
            Accessible.name: name
            Accessible.description: row.metaPending
                ? Texts.labelArgs("two_parts", [statusText, Texts.label("metadata_pending")])
                : statusText
            Accessible.selectable: true
            Accessible.selected: highlighted

            onClicked: {
                ListView.view.currentIndex = index;
                page.selectedBackupId = backupId;
                row.forceActiveFocus(Qt.TabFocusReason);
                rootWindow.openBackupDetailById(backupId);
            }

            Keys.onPressed: function(event) {
                if (event.key === Qt.Key_Menu
                        || (event.key === Qt.Key_F10 && (event.modifiers & Qt.ShiftModifier))) {
                    page.openRowMenu(row);
                    event.accepted = true;
                }
            }

            // The menu opens on the press of the right button, at the pointer.
            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.RightButton
                onPressed: function(mouse) {
                    page.openRowMenu(row, mouse.x, mouse.y);
                }
            }

            FocusRing {
                target: row
            }

            contentItem: RowLayout {
                spacing: Kirigami.Units.mediumSpacing

                RowIcon {
                    iconSize: Kirigami.Units.iconSizes.medium
                    source: row.sourceKind === "drive" ? "drive-harddisk" : "folder"
                    objectName: "backupRowSourceIcon"
                    onSelection: row.shownSelected
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing / 2

                    Kirigami.Heading {
                        objectName: "backupRowTitle"
                        level: 4
                        text: row.name
                        textFormat: Text.PlainText
                        font.weight: row.highlighted ? Font.Bold : Font.Normal
                        color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }

                    Controls.Label {
                        text: row.statusText
                        textFormat: Text.PlainText
                        color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        opacity: row.shownSelected ? 1.0 : 0.8
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                        HoverHandler {
                            id: rowStatusHover
                        }
                        WrappedToolTip {
                            text: row.statusTooltip
                            visible: {
                                var hovered = rowStatusHover.hovered;
                                var focused = row.visualFocus && !row.focusShowsNext;
                                return (hovered || focused) && row.statusTooltip !== "";
                            }
                            delay: Kirigami.Units.toolTipDelay
                        }
                    }

                    Controls.Label {
                        objectName: "backupRowNextScheduledLabel"
                        visible: !row.isRunning && row.nextScheduledAtText !== ""
                        textFormat: Text.PlainText
                        text: row.nextScheduledAtText
                        color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        opacity: row.shownSelected ? 1.0 : 0.7
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                        HoverHandler {
                            id: rowNextHover
                        }
                        WrappedToolTip {
                            text: row.nextScheduledAtTooltip
                            visible: {
                                var hovered = rowNextHover.hovered;
                                var focused = row.visualFocus;
                                return (hovered || focused) && row.focusShowsNext
                                    && row.nextScheduledAtTooltip !== "";
                            }
                            delay: Kirigami.Units.toolTipDelay
                        }
                    }

                    Controls.Label {
                        objectName: "backupRowMetaPendingLabel"
                        visible: row.metaPending
                        text: Texts.label("metadata_pending")
                        color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        opacity: row.shownSelected ? 1.0 : 0.75
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }
                }

                Kirigami.Icon {
                    source: row.statusIcon
                    color: row.shownSelected
                        ? Kirigami.Theme.highlightedTextColor
                        : rootWindow.iconColorFor(row.statusColorKind, page.Kirigami.Theme)
                    selected: row.shownSelected
                    Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                    Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                }
            }
        }
    }
}
