// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Restore area, left column: «Which backup?» with the number of snapshots per backup, and below
// «Other snapshots»: unassigned and orphaned snapshots and backups not configured here.
Kirigami.ScrollablePage {
    id: page
    objectName: "restorePage"
    title: Texts.label("snapshots")

    required property var rootWindow
    required property var appBackend
    required property var restoreBackupsModel
    required property var restoreGroupsModel

    property string selectedBackupId: ""
    // The further group shown next to the list (`unassigned`, `orphaned`, `described`).
    property string selectedGroup: ""
    property string selectedGroupTitle: ""
    property int groupCount: 0
    property bool autoLoadOverviewOnOpen: true
    property bool restoreFocusToBackupsOnGroupsEmpty: false
    property bool restoreFocusToRefreshAfterLoad: false

    // The list whose selected row gets the focus when the page is shown again.
    readonly property var primaryList: restoreBackupsListView

    // The page holds lists only: no padding, and the background of a list view.
    padding: 0
    Kirigami.Theme.colorSet: Kirigami.Theme.View
    Kirigami.Theme.inherit: false

    function syncModels() {
        restoreBackupsModel.sync();
        restoreGroupsModel.sync();
    }

    Component.onCompleted: {
        syncModels();
        if (autoLoadOverviewOnOpen) {
            appBackend.loadRestoreOverview();
        }
    }

    Connections {
        target: appBackend
        function onRestoreOverviewUpdated() {
            page.syncModels();
            if (!appBackend.restore_overview_loading) {
                if (page.groupCount > 0) {
                    page.restoreFocusToBackupsOnGroupsEmpty = false;
                }
                if (page.restoreFocusToRefreshAfterLoad) {
                    page.restoreFocusToRefreshAfterLoad = false;
                    if (restoreBackupsListView.count === 0) {
                        var btn = rootWindow.findActionButton(page, restoreRefreshAction);
                        if (btn && btn.visible && btn.enabled) {
                            btn.forceActiveFocus(Qt.TabFocusReason);
                        }
                    }
                }
            }
        }
        function onModelsUpdated() { page.syncModels(); }
    }

    header: Kirigami.InlineViewHeader {
        objectName: "restoreBackupsHeader"
        width: parent.width
        // As high as with its «Refresh» button, also while the button is hidden.
        implicitHeight: Math.max(implicitContentHeight, refreshButtonSize.implicitHeight) + topPadding + bottomPadding
        text: i18n("Which backup?")

        Controls.ToolButton {
            id: refreshButtonSize
            visible: false
            icon.name: "view-refresh-symbolic"
            text: Texts.label("refresh")
        }
        actions: [
            Kirigami.Action {
                id: restoreRefreshAction
                objectName: "restoreRefreshAction"
                icon.name: "view-refresh-symbolic"
                text: Texts.label("refresh")
                // A page beside this one (the snapshot list) refreshes both; one «Refresh» is
                // shown in the window. Keep «Refresh» visible beside the empty placeholder.
                visible: rootWindow.pageStack.lastItem === page
                    || (rootWindow.pageStack.lastItem !== null
                        && rootWindow.pageStack.lastItem.objectName === "restorePlaceholderPage")
                enabled: !appBackend.restore_overview_loading
                onTriggered: {
                    if (rootWindow.activeFocusItem !== null
                            && rootWindow.isItemInsidePage(rootWindow.activeFocusItem, "restorePage")) {
                        if (restoreBackupsListView.count > 0) {
                            restoreBackupsListView.forceActiveFocus(Qt.TabFocusReason);
                        } else {
                            page.restoreFocusToRefreshAfterLoad = true;
                        }
                    }
                    appBackend.loadRestoreOverview();
                }
            }
        ]
    }

    // The backups, then the further groups: one column, so Tab reaches the rows in the order
    // they are shown.
    ColumnLayout {
        width: parent.width
        spacing: 0

        KeyboardList {
            id: restoreBackupsListView
            objectName: "restoreBackupsListView"
            Layout.fillWidth: true
            Layout.preferredHeight: contentHeight
            interactive: false
            model: restoreBackupsModel
            spacing: Kirigami.Units.smallSpacing
            keyNavigationEnabled: true

            onActiveFocusChanged: {
                if (activeFocus && count > 0 && currentIndex < 0) {
                    currentIndex = Math.max(0, restoreBackupsModel.rowOf(page.selectedBackupId));
                }
            }

            delegate: Controls.ItemDelegate {
                id: row
                objectName: "restoreBackupListItem"
                required property int index
                required property string backupId
                required property string name
                required property string subtitle

                width: ListView.view.width
                focusPolicy: Qt.ClickFocus
                highlighted: page.selectedBackupId === backupId
                readonly property bool shownSelected: highlighted || down
                Accessible.name: name
                Accessible.description: subtitle

                onClicked: {
                    page.restoreFocusToBackupsOnGroupsEmpty = false;
                    ListView.view.currentIndex = index;
                    page.selectedBackupId = backupId;
                    page.selectedGroup = "";
                    page.selectedGroupTitle = "";
                    row.forceActiveFocus(Qt.TabFocusReason);
                    rootWindow.openRestoreSnapshots(backupId);
                }

                FocusRing {
                    target: row
                }

                contentItem: RowLayout {
                    spacing: Kirigami.Units.mediumSpacing

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 2

                        Kirigami.Heading {
                            objectName: "restoreBackupTitle"
                            level: 4
                            text: row.name
                            textFormat: Text.PlainText
                            font.weight: row.highlighted ? Font.Bold : Font.Normal
                            color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                            elide: Text.ElideRight
                            Layout.fillWidth: true
                        }

                        Controls.Label {
                            objectName: "restoreBackupSubtitle"
                            text: row.subtitle
                            textFormat: Text.PlainText
                            color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                            opacity: row.shownSelected ? 1.0 : 0.8
                            wrapMode: Text.Wrap
                            Layout.fillWidth: true
                        }
                    }

                    RowChevron {
                        objectName: "restoreBackupChevron"
                        onSelection: row.shownSelected
                    }
                }
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            visible: groupRepeater.count > 0

            Kirigami.ListSectionHeader {
                objectName: "restoreGroupsHeader"
                Layout.fillWidth: true
                Layout.topMargin: Kirigami.Units.largeSpacing
                text: i18n("Other snapshots")
            }

            KeyboardList {
                id: groupRepeater
                objectName: "restoreGroupsListView"
                Layout.fillWidth: true
                implicitHeight: contentHeight
                interactive: false
                model: page.restoreGroupsModel
                onCountChanged: {
                    page.groupCount = count;
                    if (count === 0 && page.restoreFocusToBackupsOnGroupsEmpty) {
                        page.restoreFocusToBackupsOnGroupsEmpty = false;
                        if (rootWindow.activeFocusItem === null
                                || rootWindow.isItemInsidePage(rootWindow.activeFocusItem, "restorePage")) {
                            restoreBackupsListView.forceActiveFocus(Qt.TabFocusReason);
                        }
                    }
                }

                delegate: Controls.ItemDelegate {
                    id: groupRow
                    objectName: "restoreGroupListItem"
                    required property int index
                    required property string group
                    required property string name
                    required property string subtitle
                    required property string explanation
                    required property string iconName

                    width: ListView.view.width
                    focusPolicy: Qt.ClickFocus
                    highlighted: page.selectedGroup === group
                    readonly property bool shownSelected: highlighted || down
                    Accessible.name: name
                    Accessible.description: explanation !== "" ? (subtitle + ". " + explanation) : subtitle

                    onClicked: {
                        if (group === "check_overview") {
                            page.restoreFocusToBackupsOnGroupsEmpty = groupRepeater.activeFocus
                                || rootWindow.isItemInsidePage(rootWindow.activeFocusItem, "restorePage");
                            appBackend.loadRestoreOverview();
                            return;
                        }
                        page.restoreFocusToBackupsOnGroupsEmpty = false;
                        ListView.view.currentIndex = index;
                        page.selectedBackupId = "";
                        page.selectedGroup = group;
                        page.selectedGroupTitle = name;
                        restoreBackupsListView.currentIndex = -1;
                        groupRow.forceActiveFocus(Qt.TabFocusReason);
                        rootWindow.openRestoreGroup(group, name);
                    }

                    FocusRing {
                        target: groupRow
                    }

                    // The kind of group shows as an icon before the subtitle, so the names line
                    // up with those of the backups above.
                    contentItem: RowLayout {
                        spacing: Kirigami.Units.mediumSpacing

                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 2

                            Kirigami.Heading {
                                objectName: "restoreGroupTitle"
                                level: 4
                                text: groupRow.name
                                textFormat: Text.PlainText
                                font.weight: groupRow.highlighted ? Font.Bold : Font.Normal
                                color: groupRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                                elide: Text.ElideRight
                                Layout.fillWidth: true
                            }

                            RowLayout {
                                Layout.fillWidth: true
                                spacing: Kirigami.Units.smallSpacing

                                RowIcon {
                                    objectName: "restoreGroupIcon"
                                    Layout.alignment: Qt.AlignTop
                                    source: groupRow.iconName
                                    onSelection: groupRow.shownSelected
                                }
                                ColumnLayout {
                                    Layout.fillWidth: true
                                    spacing: 0

                                    Controls.Label {
                                        objectName: "restoreGroupSubtitle"
                                        text: groupRow.subtitle
                                        textFormat: Text.PlainText
                                        color: groupRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                                        opacity: groupRow.shownSelected ? 1.0 : 0.8
                                        wrapMode: Text.Wrap
                                        Layout.fillWidth: true
                                    }
                                    Controls.Label {
                                        objectName: "restoreGroupExplanation"
                                        text: groupRow.explanation
                                        textFormat: Text.PlainText
                                        visible: groupRow.explanation !== ""
                                        color: groupRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                                        opacity: groupRow.shownSelected ? 1.0 : 0.7
                                        font: Kirigami.Theme.smallFont
                                        wrapMode: Text.Wrap
                                        Layout.fillWidth: true
                                    }
                                }
                            }
                        }

                        RowChevron {
                            objectName: "restoreGroupChevron"
                            visible: groupRow.group !== "check_overview"
                            onSelection: groupRow.shownSelected
                        }
                    }
                }
            }
        }

        Kirigami.PlaceholderMessage {
            Layout.fillWidth: true
            Layout.margins: Kirigami.Units.largeSpacing * 2
            Layout.topMargin: Kirigami.Units.gridUnit * 2
            visible: restoreBackupsListView.count === 0 && page.groupCount === 0
            icon.name: "document-revert"
            text: Texts.label("no_backups")
        }
    }
}
