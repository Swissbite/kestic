// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Restore area: the hits of a search in the snapshots of one backup, each with its path and the
// date of its snapshot. «Show», a click or Return on a hit opens the hit in the folder list of its
// snapshot; «Restore…» opens the restore dialog for the hit alone. The context menu of a hit
// (Menu key, Shift+F10 or right click) offers both. The daemon searches once; the hits load page
// by page while scrolling.
Kirigami.ScrollablePage {
    id: page
    objectName: "restoreSearchPage"
    title: i18n("Search")

    required property var rootWindow
    required property var appBackend
    property string destinationId: ""
    property string backupId: ""
    property string searchText: ""
    // The folder snapshot `snapshotId` opens in; hit paths are shown relative to it.
    property var startDirOf: function(snapshotId) { return ""; }

    // The list whose selected row gets the focus when the page is shown again.
    readonly property var primaryList: searchListView
    readonly property alias searchModel: snapshotSearchModel

    signal showRequested(var destinationId, var snapshotId, var folder, var path, var isDir, var snapshotText)
    signal restoreRequested(var destinationId, var snapshotId, var selection)

    // The user cancelled the search; a hidden page that comes back does not start it again.
    property bool cancelledByUser: false

    function runSearch(text) {
        cancelledByUser = false;
        filterField.resetFilter();
        searchListView.currentIndex = -1;
        snapshotSearchModel.search(destinationId, backupId, text);
    }

    function showHit(row) {
        var hit = snapshotSearchModel.index(row, 0);
        page.showRequested(page.destinationId,
            snapshotSearchModel.data(hit, 1),
            snapshotSearchModel.data(hit, 3),
            snapshotSearchModel.data(hit, 0),
            snapshotSearchModel.data(hit, 4),
            snapshotSearchModel.data(hit, 2));
    }

    function restoreHit(row) {
        var hit = snapshotSearchModel.index(row, 0);
        page.restoreRequested(page.destinationId, snapshotSearchModel.data(hit, 1),
            [snapshotSearchModel.data(hit, 0)]);
    }

    // Opens the context menu of hit `row`: at the point `x`, `y` of the row (a click), or below
    // the row without a point (the keyboard).
    function openHitMenu(row, x, y) {
        searchListView.currentIndex = row.index;
        hitMenu.row = row.index;
        if (x === undefined) {
            hitMenu.popup(row, 0, row.height);
        } else {
            hitMenu.popup(row, x, y);
        }
    }

    Component.onCompleted: runSearch(searchText)
    Component.onDestruction: snapshotSearchModel.cancel()
    // A page taken off the stack is hidden, not destroyed: stop searching there, too.
    onVisibleChanged: {
        if (!visible) {
            snapshotSearchModel.cancel();
        } else if (snapshotSearchModel.state === "cancelled" && !cancelledByUser) {
            runSearch(snapshotSearchModel.search_text);
        }
    }

    SnapshotSearchModel {
        id: snapshotSearchModel
        objectName: "snapshotSearchModel"
    }

    // The searched text and, once known, the number of hits in one line, next to the filter. The
    // search field is the one above the snapshot list; this page has none of its own. The header
    // is as high as that of the snapshot list beside it.
    header: Controls.ToolBar {
        objectName: "searchResultsHeader"
        visible: snapshotSearchModel.search_text !== ""
        leftPadding: Kirigami.Units.largeSpacing
        rightPadding: Kirigami.Units.largeSpacing
        contentItem: RowLayout {
            spacing: Kirigami.Units.mediumSpacing

            Controls.Label {
                objectName: "searchCountLabel"
                Layout.fillWidth: true
                // The number of hits once there are some, until then the searched text alone.
                text: snapshotSearchModel.state === "done" && snapshotSearchModel.total > 0
                    ? snapshotSearchModel.count_text
                    : i18n("Search for ‘%1’", snapshotSearchModel.search_text)
                textFormat: Text.PlainText
                elide: Text.ElideRight
                maximumLineCount: 1
                font.bold: true
                opacity: 0.8
            }
            FilterField {
                id: filterField
                objectName: "searchFilterField"
                filterName: i18n("Filter results")
                Layout.preferredWidth: Math.min(Kirigami.Units.gridUnit * 12, page.width / 2)
                visible: !snapshotSearchModel.too_large
                enabled: snapshotSearchModel.state === "done" && snapshotSearchModel.total > 0
                onFilterRequested: function(text) { snapshotSearchModel.setFilter(text); }
            }
            Controls.ToolButton {
                objectName: "restoreSearchShowCommandButton"
                icon.name: "utilities-terminal-symbolic"
                text: Texts.label("show_command")
                display: Controls.AbstractButton.IconOnly
                Controls.ToolTip.visible: hovered
                Controls.ToolTip.text: Texts.label("show_command")
                Accessible.name: text
                enabled: page.destinationId !== ""
                onClicked: rootWindow.openShowCommandDialog(
                    appBackend.getCommandText("find", "", page.destinationId),
                    page.title
                )
            }
        }
    }

    // How to find a file that is gone: it is still in the snapshots made before it was deleted.
    footer: Controls.Label {
        objectName: "searchDeletedFileHint"
        visible: snapshotSearchModel.search_text !== ""
        leftPadding: Kirigami.Units.largeSpacing
        rightPadding: Kirigami.Units.largeSpacing
        topPadding: Kirigami.Units.smallSpacing
        bottomPadding: Kirigami.Units.smallSpacing
        text: i18n("To find a deleted file, search for part of its name or for its folder. The newest snapshot comes first: its hit is the last version that was backed up.")
        wrapMode: Text.Wrap
        opacity: 0.75
    }

    KeyboardList {
        id: searchListView
        objectName: "searchListView"
        model: snapshotSearchModel
        keyNavigationEnabled: true
        reuseItems: true

        onActiveFocusChanged: {
            if (activeFocus && count > 0 && currentIndex < 0) {
                currentIndex = 0;
            }
        }

        QueryStatus {
            queryModel: snapshotSearchModel
            namePrefix: "search"
            busyText: i18n("Searching…")
            cancelledText: i18n("Search cancelled")
            onCancelRequested: {
                page.cancelledByUser = true;
                snapshotSearchModel.cancel();
            }
            onRetryRequested: page.runSearch(snapshotSearchModel.search_text)
        }

        // Like a PlaceholderMessage, but the search text in it is shown literally, never as
        // rich text.
        ColumnLayout {
            objectName: "searchNoHitsMessage"
            readonly property string text: snapshotSearchModel.total === 0
                ? snapshotSearchModel.no_hits_text : Texts.label("no_entries_match_filter")
            anchors.centerIn: parent
            width: parent.width - Kirigami.Units.largeSpacing * 4
            visible: snapshotSearchModel.state === "done" && !snapshotSearchModel.too_large
                && searchListView.count === 0
            spacing: Kirigami.Units.largeSpacing

            Kirigami.Icon {
                Layout.alignment: Qt.AlignHCenter
                Layout.preferredWidth: Kirigami.Units.iconSizes.huge
                Layout.preferredHeight: Kirigami.Units.iconSizes.huge
                source: "edit-find"
                opacity: 0.5
            }
            Kirigami.Heading {
                Layout.fillWidth: true
                level: 2
                text: parent.text
                textFormat: Text.PlainText
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
                opacity: 0.5
            }
        }

        delegate: Controls.ItemDelegate {
            id: hitRow
            objectName: "searchHitRow"
            required property int index
            required property string path
            required property string snapshotId
            required property string iconName
            readonly property string shownPath: snapshotSearchModel.sourcePath(page.startDirOf(snapshotId), path)
            required property string subtitle

            width: ListView.view.width
            focusPolicy: Qt.ClickFocus
            highlighted: ListView.isCurrentItem
            readonly property bool shownSelected: highlighted || down
            Accessible.name: shownPath
            Accessible.description: subtitle

            // Return activates the focused row like a click (Main.qml).
            onClicked: {
                ListView.view.currentIndex = index;
                page.showHit(index);
            }

            Keys.onPressed: function(event) {
                if (event.key === Qt.Key_Menu
                        || (event.key === Qt.Key_F10 && (event.modifiers & Qt.ShiftModifier))) {
                    page.openHitMenu(hitRow);
                    event.accepted = true;
                }
            }

            // The menu opens on the press of the right button, at the pointer, like KDE's
            // context menus.
            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.RightButton
                onPressed: function(mouse) {
                    page.openHitMenu(hitRow, mouse.x, mouse.y);
                }
            }

            FocusRing {
                target: hitRow
            }

            contentItem: RowLayout {
                spacing: Kirigami.Units.mediumSpacing

                Kirigami.Icon {
                    source: hitRow.iconName
                    selected: hitRow.shownSelected
                    Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                    Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 2
                    // Paths from the snapshot are shown literally, never as rich text.
                    Controls.Label {
                        Layout.fillWidth: true
                        objectName: "searchHitPathLabel"
                        text: hitRow.shownPath
                        textFormat: Text.PlainText
                        elide: Text.ElideMiddle
                        color: hitRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                    }
                    Controls.Label {
                        Layout.fillWidth: true
                        text: hitRow.subtitle
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        opacity: hitRow.shownSelected ? 1.0 : 0.75
                        color: hitRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                    }
                }
                Controls.Button {
                    objectName: "searchShowButton"
                    text: i18n("Show")
                    icon.name: "go-next-symbolic"
                    focusPolicy: Qt.NoFocus
                    Accessible.name: i18n("Show %1", hitRow.shownPath)
                    onClicked: page.showHit(hitRow.index)
                }
                Controls.Button {
                    objectName: "searchRestoreButton"
                    text: Texts.label("restore_ellipsis")
                    icon.name: "document-revert-symbolic"
                    focusPolicy: Qt.NoFocus
                    Accessible.name: i18n("Restore %1…", hitRow.shownPath)
                    Accessible.description: hitRow.subtitle
                    onClicked: page.restoreHit(hitRow.index)
                }
            }
        }
    }

    Controls.Menu {
        id: hitMenu
        objectName: "searchHitContextMenu"

        property int row: -1

        Controls.MenuItem {
            objectName: "searchShowMenuItem"
            icon.name: "go-next-symbolic"
            text: i18n("Show")
            onTriggered: page.showHit(hitMenu.row)
        }
        Controls.MenuItem {
            objectName: "searchRestoreMenuItem"
            icon.name: "document-revert-symbolic"
            text: Texts.label("restore_ellipsis")
            onTriggered: page.restoreHit(hitMenu.row)
        }

        onClosed: {
            var item = searchListView.itemAtIndex(searchListView.currentIndex);
            if (item) item.forceActiveFocus(Qt.TabFocusReason);
        }
    }
}
