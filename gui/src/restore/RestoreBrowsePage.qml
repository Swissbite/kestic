// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Restore area: browsing one snapshot as a folder list with a path row (no tree). Return opens
// a folder, Space marks an entry for restore; the path row leads back to every folder above.
// The daemon lists each folder once; the list loads page by page while scrolling.
Kirigami.ScrollablePage {
    id: page
    objectName: "restoreBrowsePage"
    title: snapshotTitle

    required property var rootWindow
    required property var appBackend
    property string destinationId: ""
    property string snapshotId: ""
    property string startDir: "/"
    // Date and time of the snapshot, shown in the breadcrumb.
    property string snapshotTitle: ""
    // Size and host of the snapshot, and its tags (expert mode), for the header.
    property string snapshotSummary: ""
    property string snapshotTags: ""
    // An entry of `startDir` to show selected once it is listed (a search hit).
    property string focusPath: ""
    // Whether `focusPath` is a folder.
    property bool focusIsDir: false
    // The folder a restore of the whole snapshot runs from: the common folder of its paths.
    property string topDir: ""
    readonly property bool destinationMounted: {
        var mounts = rootWindow.parseJsonOr(appBackend.active_mounts_json, []);
        for (var i = 0; i < mounts.length; ++i) {
            if (mounts[i].destination_id === page.destinationId) {
                return true;
            }
        }
        return false;
    }

    // The list whose selected row gets the focus when the page is shown again.
    readonly property var primaryList: browseListView
    readonly property alias browseModel: snapshotBrowseModel
    // Side padding of a row (that of the desktop style's list rows), also used by the headings.
    readonly property int rowPadding: Kirigami.Units.mediumSpacing + Kirigami.Units.smallSpacing
    // Space between the size and the date column on top of the row spacing, so the two do not
    // read as one phrase.
    readonly property int columnGap: Kirigami.Units.largeSpacing
    // The size and date columns are as wide as their longest text, so the name keeps the rest
    // of a narrow pane.
    readonly property int sizeColumnWidth: Math.ceil(Math.max(sizeMetrics.advanceWidth, sizeHeadingMetrics.advanceWidth))
    readonly property int modifiedColumnWidth: Math.ceil(Math.max(dateMetrics.advanceWidth, modifiedHeadingMetrics.advanceWidth))

    TextMetrics {
        id: sizeMetrics
        font: Kirigami.Theme.defaultFont
        text: snapshotBrowseModel.sizeSample()
    }
    TextMetrics {
        id: dateMetrics
        font: Kirigami.Theme.defaultFont
        text: "0000-00-00"
    }
    TextMetrics {
        id: sizeHeadingMetrics
        font.family: Kirigami.Theme.defaultFont.family
        font.pointSize: Kirigami.Theme.defaultFont.pointSize
        font.bold: true
        text: Texts.label("size")
    }
    TextMetrics {
        id: modifiedHeadingMetrics
        font.family: Kirigami.Theme.defaultFont.family
        font.pointSize: Kirigami.Theme.defaultFont.pointSize
        font.bold: true
        text: i18n("Modified")
    }

    signal restoreRequested(var destinationId, var snapshotId, var selection)

    // Lists `dir`; the filter starts empty in every folder, the selection stays.
    function openDir(dir) {
        filterField.resetFilter();
        page.appliedFilter = "";
        page.settingRow = true;
        browseListView.currentIndex = -1;
        page.settingRow = false;
        snapshotBrowseModel.open(destinationId, snapshotId, dir);
    }

    // The filter the list shows; opening a folder clears it.
    property string appliedFilter: ""

    // The page sets the current row itself; a key that moves it (or a click on a row) means the
    // user moved on, so the hit is no longer looked for.
    property bool settingRow: false
    Connections {
        target: browseListView
        function onCurrentIndexChanged() {
            if (browseListView.userMove && !page.settingRow) page.dropFocusPath();
        }
    }

    // Opens the folder `dir` the user chose; the search hit is no longer looked for.
    function goToDir(dir) {
        page.dropFocusPath();
        openDir(dir);
    }

    // Stops looking for the search hit (the user moved on).
    function dropFocusPath() {
        page.focusPath = "";
        page.focusPages = 0;
    }

    // Opens the folder at `row`, or marks the file there.
    function activateRow(row) {
        var path = snapshotBrowseModel.data(snapshotBrowseModel.index(row, 0), 0);
        var isDir = snapshotBrowseModel.data(snapshotBrowseModel.index(row, 0), 2);
        if (isDir) {
            goToDir(path);
        } else {
            snapshotBrowseModel.toggleSelected(row);
        }
    }

    // Opened from a search hit that is a folder above `topDir`: `topDir` is listed first, to
    // learn whether the snapshot's tree holds it as a folder.
    property bool probingTop: false

    Component.onCompleted: {
        var top = topDir;
        if (focusPath !== "") {
            // A search hit tells whether the snapshot's tree holds `topDir`, unless it is a folder
            // above it.
            top = snapshotBrowseModel.topDirSeenFrom(topDir, focusPath, focusIsDir);
            probingTop = top === "" && topDir !== "";
            if (probingTop) top = topDir;
        }
        snapshotBrowseModel.top_dir = top;
        openDir(probingTop ? topDir : startDir);
    }

    // A snapshot whose backed-up folder is not in its tree (made with a relative path or of a
    // single file) opens at the top instead.
    Connections {
        target: snapshotBrowseModel
        function onStateChanged() {
            if (page.probingTop) {
                var state = snapshotBrowseModel.state;
                if ((state === "done" || state === "error") && snapshotBrowseModel.dir === page.topDir) {
                    page.probingTop = false;
                    if (state === "done" && !snapshotBrowseModel.dir_exists) snapshotBrowseModel.top_dir = "/";
                    page.openDir(page.startDir);
                }
                return;
            }
            if (snapshotBrowseModel.state !== "done" || snapshotBrowseModel.dir !== page.startDir) {
                return;
            }
            if (!snapshotBrowseModel.dir_exists && page.startDir !== "/") {
                // A restore of the whole snapshot then runs from the top of its tree, too.
                if (snapshotBrowseModel.top_dir === page.startDir) snapshotBrowseModel.top_dir = "/";
                page.openDir("/");
            } else if (page.focusPath !== "") {
                page.focusPages = 0;
                page.focusOnPath();
            }
        }
        // A page asked for to find the entry to focus has arrived; the list takes in the new rows
        // first, so the row it is told to show is the hit.
        function onRowsInserted() {
            if (page.focusPath !== "" && page.focusPages > 0) Qt.callLater(page.focusOnPath);
        }
    }

    // Further pages the page loads at most to find the entry to focus.
    readonly property int maxFocusPages: 10
    property int focusPages: 0

    // Makes the entry at `focusPath` the current row once it is loaded, loading further pages
    // (at most `maxFocusPages`) until it is; gives up when the folder does not list it.
    function focusOnPath() {
        if (page.focusPath === "" || snapshotBrowseModel.dir !== page.startDir) return;
        var row = snapshotBrowseModel.rowOfPath(page.focusPath);
        if (row < 0) {
            var root = snapshotBrowseModel.index(-1, 0);
            if (page.focusPages < page.maxFocusPages && snapshotBrowseModel.canFetchMore(root)) {
                page.focusPages += 1;
                snapshotBrowseModel.fetchMore(root);
                return;
            }
            page.focusPath = "";
            return;
        }
        page.focusPath = "";
        page.settingRow = true;
        browseListView.currentIndex = row;
        page.settingRow = false;
        browseListView.positionViewAtIndex(row, ListView.Center);
    }
    Component.onDestruction: snapshotBrowseModel.cancel()
    // A page taken off the stack is hidden, not destroyed: stop listing there, too.
    onVisibleChanged: {
        if (!visible) {
            snapshotBrowseModel.cancel();
        } else if (snapshotBrowseModel.state === "cancelled") {
            openDir(snapshotBrowseModel.dir);
        }
    }

    SnapshotBrowseModel {
        id: snapshotBrowseModel
        objectName: "snapshotBrowseModel"
    }

    actions: [
        Kirigami.Action {
            objectName: "restoreSelectionAction"
            icon.name: "document-revert-symbolic"
            // With every entry of the top folder selected, the whole snapshot is restored.
            text: snapshotBrowseModel.whole_snapshot ? i18n("Restore All…") : i18n("Restore Selection…")
            enabled: snapshotBrowseModel.selection_count > 0
            tooltip: enabled ? "" : i18n("Select files or folders first")
            onTriggered: page.restoreRequested(page.destinationId, page.snapshotId,
                snapshotBrowseModel.restoreSelection())
        },
        Kirigami.Action {
            objectName: "restoreBrowseMountAction"
            icon.name: "folder-open-symbolic"
            text: page.destinationMounted
                ? Texts.label("open_in_folder")
                : Texts.label("mount_as_folder")
            displayHint: page.destinationMounted
                ? Kirigami.DisplayHint.NoPreference
                : Kirigami.DisplayHint.AlwaysHide
            visible: rootWindow.pageStack.lastItem === page
            enabled: !appBackend.mount_busy && page.destinationId !== "" && appBackend.daemon_usable
            onTriggered: appBackend.mountDestination(page.destinationId, page.snapshotId)
        },
        Kirigami.Action {
            objectName: "restoreBrowseShowCommandAction"
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            visible: rootWindow.pageStack.lastItem === page
            enabled: page.destinationId !== ""
            onTriggered: rootWindow.openShowCommandDialog(
                appBackend.getCommandText("ls", "", page.destinationId),
                page.snapshotTitle
            )
        }
    ]

    // Selects every entry of the folder shown; a text field keeps Ctrl+A for its text.
    Shortcut {
        sequences: [StandardKey.SelectAll]
        enabled: page.visible
        onActivated: snapshotBrowseModel.selectAll()
    }

    // The page shows its actions in its own bars (PageActionsBar.qml), not in Kirigami's.
    globalToolBarStyle: Kirigami.ApplicationHeaderStyle.None

    header: ColumnLayout {
        spacing: 0

        PageActionsBar {
            Layout.fillWidth: true
            ownerPage: page
            narrow: page.rootWindow.narrowMode
        }

        Controls.ToolBar {
            Layout.fillWidth: true
            leftPadding: Kirigami.Units.largeSpacing
            rightPadding: Kirigami.Units.largeSpacing
            topPadding: page.rootWindow.narrowMode ? Kirigami.Units.smallSpacing : Kirigami.Units.mediumSpacing
            bottomPadding: page.rootWindow.narrowMode ? Kirigami.Units.smallSpacing : Kirigami.Units.mediumSpacing
            contentItem: ColumnLayout {
                spacing: page.rootWindow.narrowMode ? 0 : Kirigami.Units.smallSpacing

                Controls.Label {
                    objectName: "browseSnapshotHeader"
                    Layout.fillWidth: true
                    visible: text !== ""
                    maximumLineCount: 1
                    elide: Text.ElideRight
                    textFormat: Text.PlainText
                    text: page.snapshotTitle === "" ? page.snapshotSummary
                        : page.snapshotSummary === "" ? page.snapshotTitle
                        : Texts.labelArgs("two_parts", [page.snapshotTitle, page.snapshotSummary])
                }

                Controls.Label {
                    objectName: "browseSnapshotExpertHeader"
                    Layout.fillWidth: true
                    visible: page.appBackend.expert_mode
                    maximumLineCount: 1
                    elide: Text.ElideMiddle
                    opacity: 0.75
                    textFormat: Text.PlainText
                    text: page.snapshotTags === ""
                        ? i18n("ID %1", page.snapshotId)
                        : i18n("ID %1 · Tags %2", page.snapshotId, page.snapshotTags)
                }

                // One line, like Dolphin's location bar: a path longer than the page scrolls
                // sideways and shows its end, the open folder, so the list keeps its height.
                Flickable {
                    id: pathFlick
                    objectName: "browsePathFlick"
                    Layout.fillWidth: true
                    Layout.preferredHeight: pathRow.implicitHeight
                    contentWidth: pathRow.implicitWidth
                    contentHeight: pathRow.implicitHeight
                    flickableDirection: Flickable.HorizontalFlick
                    boundsBehavior: Flickable.StopAtBounds
                    clip: true

                    // Scrolls to the open folder and starts the row with a whole folder (its «›»
                    // first) rather than a cut one. The space this leaves after the open folder
                    // becomes a right margin, so the position stays within the bounds and the
                    // Flickable does not pull it back into a folder name.
                    function showEnd() {
                        rightMargin = 0;
                        const end = Math.max(0, contentWidth - width);
                        let x = end;
                        if (end > 0) {
                            for (let i = 0; i < pathRow.children.length; ++i) {
                                const crumb = pathRow.children[i];
                                if (crumb.width > 0 && crumb.x >= end) {
                                    x = crumb.x;
                                    break;
                                }
                            }
                        }
                        rightMargin = x - end;
                        contentX = x;
                    }
                    function ensureVisible(item) {
                        const x = item.mapToItem(pathRow, 0, 0).x;
                        if (x < contentX) {
                            contentX = x;
                        } else if (x + item.width > contentX + width) {
                            contentX = Math.min(Math.max(0, contentWidth + rightMargin - width),
                                x + item.width - width);
                        }
                    }
                    onContentWidthChanged: showEnd()
                    onWidthChanged: showEnd()

                    Row {
                        id: pathRow
                        objectName: "browsePathRow"
                        spacing: Kirigami.Units.smallSpacing

                        // Not a list: the path row, a row of buttons.
                        Repeater {
                            model: snapshotBrowseModel.segmentPaths(snapshotBrowseModel.dir)
                            delegate: Row {
                                id: crumb
                                required property int index
                                required property string modelData
                                readonly property string crumbName:
                                    snapshotBrowseModel.segmentNames(snapshotBrowseModel.dir)[index]
                                readonly property bool isCurrent: modelData === snapshotBrowseModel.dir
                                spacing: Kirigami.Units.smallSpacing

                                Controls.Label {
                                    visible: crumb.index > 0
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: "›"
                                    opacity: 0.7
                                }
                                Controls.ToolButton {
                                    id: crumbButton
                                    objectName: "browsePathButton_" + crumb.index
                                    readonly property string path: crumb.modelData
                                    readonly property string label: crumb.index === 0 ? i18n("Top folder") : crumb.crumbName
                                    // The button's own text and icon stay empty: the desktop style paints
                                    // them in its background, beneath the content item below, so every
                                    // folder would be drawn twice. The content item draws the folder.
                                    padding: page.rootWindow.narrowMode ? 0 : Kirigami.Units.smallSpacing
                                    leftPadding: Kirigami.Units.smallSpacing
                                    rightPadding: Kirigami.Units.smallSpacing
                                    checkable: false
                                    font.bold: crumb.isCurrent
                                    activeFocusOnTab: true
                                    Accessible.name: label
                                    WrappedToolTip {
                                        visible: {
                                            var hovered = crumbButton.hovered;
                                            var focused = crumbButton.visualFocus;
                                            return crumb.index === 0 && (hovered || focused);
                                        }
                                        text: crumbButton.label
                                    }
                                    // Folder names from the snapshot are shown literally, never as rich text.
                                    // qml-token-allow: V-04 Own text/icon left empty so Breeze does not double-draw; Label uses Text.PlainText
                                    contentItem: RowLayout {
                                        spacing: 0
                                        Kirigami.Icon {
                                            visible: crumb.index === 0
                                            source: "drive-harddisk-root-symbolic"
                                            Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                                            Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                                        }
                                        Controls.Label {
                                            visible: crumb.index > 0
                                            Layout.fillWidth: true
                                            // As tall as the top folder icon, so all folders share one line.
                                            Layout.minimumHeight: Kirigami.Units.iconSizes.smallMedium
                                            horizontalAlignment: Text.AlignHCenter
                                            verticalAlignment: Text.AlignVCenter
                                            text: crumbButton.label
                                            textFormat: Text.PlainText
                                            maximumLineCount: 1
                                            elide: Text.ElideRight
                                            font: crumbButton.font
                                        }
                                    }
                                    onClicked: {
                                        if (!crumb.isCurrent) page.goToDir(crumb.modelData);
                                    }
                                    onActiveFocusChanged: if (activeFocus) pathFlick.ensureVisible(crumb)
                                    FocusRing { target: crumbButton }
                                }
                            }
                        }
                    }
                }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.mediumSpacing

                    FilterField {
                        id: filterField
                        objectName: "browseFilterField"
                        filterName: i18n("Filter files")
                        Layout.fillWidth: true
                        onFilterRequested: function(text) {
                            // A new filter: the hit is no longer looked for.
                            if (text !== page.appliedFilter) page.dropFocusPath();
                            page.appliedFilter = text;
                            snapshotBrowseModel.setFilter(text);
                        }
                    }
                    Controls.Label {
                        objectName: "browseCountLabel"
                        visible: snapshotBrowseModel.state === "done" && snapshotBrowseModel.dir_exists
                        textFormat: Text.PlainText
                        text: snapshotBrowseModel.count_text
                        opacity: 0.8
                    }
                }
            }
        }
    }

    footer: ColumnLayout {
        spacing: 0

        Controls.ToolBar {
            Layout.fillWidth: true
            visible: snapshotBrowseModel.selection_count > 0
            leftPadding: Kirigami.Units.largeSpacing
            rightPadding: Kirigami.Units.largeSpacing
            topPadding: page.rootWindow.narrowMode ? Kirigami.Units.smallSpacing : Kirigami.Units.mediumSpacing
            bottomPadding: page.rootWindow.narrowMode ? Kirigami.Units.smallSpacing : Kirigami.Units.mediumSpacing
            contentItem: RowLayout {
                spacing: Kirigami.Units.mediumSpacing
                Controls.Label {
                    objectName: "browseSelectionLabel"
                    Layout.fillWidth: true
                    text: snapshotBrowseModel.selection_text
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                }
                Controls.Button {
                    objectName: "showSelectionButton"
                    text: i18n("Show Selection")
                    onClicked: selectionDialog.open()
                }
                Controls.Button {
                    objectName: "clearSelectionButton"
                    text: Texts.label("clear_selection")
                    onClicked: snapshotBrowseModel.clearSelection()
                }
            }
        }

        PageActionsBar {
            Layout.fillWidth: true
            ownerPage: page
            narrow: page.rootWindow.narrowMode
            atBottom: true
        }
    }

    KeyboardList {
        id: browseListView
        objectName: "browseListView"
        model: snapshotBrowseModel
        keyNavigationEnabled: true
        reuseItems: true

        onActiveFocusChanged: {
            if (activeFocus && count > 0 && currentIndex < 0) {
                currentIndex = 0;
            }
        }

        // The column headings with the paddings and column widths of the rows below; they stay
        // above the rows while the list scrolls.
        headerPositioning: ListView.OverlayHeader
        header: Rectangle {
            width: ListView.view.width
            implicitHeight: headingRow.implicitHeight
            z: 2
            Kirigami.Theme.colorSet: Kirigami.Theme.View
            Kirigami.Theme.inherit: false
            color: Kirigami.Theme.backgroundColor

            // Takes the clicks on the headings, so none reaches a row scrolled beneath them.
            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.AllButtons
            }

            RowLayout {
                id: headingRow
                anchors.fill: parent
                anchors.leftMargin: page.rowPadding
                anchors.rightMargin: page.rowPadding
                spacing: Kirigami.Units.mediumSpacing
                // Selects or clears every entry of the folder shown, also those not loaded yet. Not a
                // Tab stop of its own: Ctrl+A selects all from the keyboard.
                Controls.CheckBox {
                    id: selectAllCheck
                    objectName: "browseSelectAllCheck"
                    topPadding: page.rootWindow.narrowMode ? 0 : Kirigami.Units.smallSpacing
                    bottomPadding: page.rootWindow.narrowMode ? 0 : Kirigami.Units.smallSpacing
                    tristate: true
                    focusPolicy: Qt.NoFocus
                    enabled: snapshotBrowseModel.state === "done" && !snapshotBrowseModel.too_large
                        && browseListView.count > 0
                    checkState: snapshotBrowseModel.header_check_state
                    Accessible.name: i18n("Select All")
                    Controls.ToolTip.visible: hovered || visualFocus
                    Controls.ToolTip.text: i18n("Select All")
                    onClicked: {
                        snapshotBrowseModel.toggleAll();
                        checkState = Qt.binding(function() { return snapshotBrowseModel.header_check_state; });
                    }
                }
                Item {
                    Layout.preferredWidth: Kirigami.Units.iconSizes.small
                }
                Controls.Label {
                    objectName: "browseNameHeading"
                    Layout.fillWidth: true
                    text: Texts.label("name")
                    font.bold: true
                }
                Controls.Label {
                    Layout.preferredWidth: page.sizeColumnWidth
                    horizontalAlignment: Text.AlignRight
                    text: Texts.label("size")
                    font.bold: true
                }
                Controls.Label {
                    Layout.preferredWidth: page.modifiedColumnWidth
                    Layout.leftMargin: page.columnGap
                    text: i18n("Modified")
                    font.bold: true
                }
            }
        }

        QueryStatus {
            queryModel: snapshotBrowseModel
            namePrefix: "browse"
            onRetryRequested: page.openDir(snapshotBrowseModel.dir)
        }

        Kirigami.PlaceholderMessage {
            objectName: "browseEmptyMessage"
            anchors.centerIn: parent
            width: parent.width - Kirigami.Units.largeSpacing * 4
            visible: snapshotBrowseModel.state === "done" && !snapshotBrowseModel.too_large
                && browseListView.count === 0
            icon.name: "folder"
            text: !snapshotBrowseModel.dir_exists ? i18n("This folder is not in the snapshot.")
                : filterField.text !== "" ? Texts.label("no_entries_match_filter")
                : i18n("This folder is empty in the snapshot.")
        }

        delegate: Controls.ItemDelegate {
            id: entryRow
            objectName: "browseEntryRow"
            required property int index
            required property string path
            required property string name
            required property bool isDir
            required property string iconName
            required property string sizeText
            required property string modifiedText
            required property bool selected

            width: ListView.view.width
            leftPadding: page.rowPadding
            rightPadding: page.rowPadding
            topPadding: page.rootWindow.narrowMode ? 0 : Kirigami.Units.smallSpacing
            bottomPadding: page.rootWindow.narrowMode ? 0 : Kirigami.Units.smallSpacing
            focusPolicy: Qt.ClickFocus
            highlighted: ListView.isCurrentItem
            readonly property bool shownSelected: highlighted || down
            Accessible.name: name
            Accessible.description: selected ? i18n("Marked for restore") : ""

            onClicked: {
                page.dropFocusPath();
                ListView.view.currentIndex = index;
                page.activateRow(index);
            }

            Keys.onPressed: function(event) {
                if (event.key === Qt.Key_Space) {
                    snapshotBrowseModel.toggleSelected(entryRow.index);
                    event.accepted = true;
                } else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                    if (entryRow.isDir) page.goToDir(entryRow.path);
                    event.accepted = true;
                }
            }

            FocusRing {
                target: entryRow
            }

            contentItem: RowLayout {
                spacing: Kirigami.Units.mediumSpacing

                Controls.CheckBox {
                    objectName: "browseEntryCheck"
                    checked: entryRow.selected
                    focusPolicy: Qt.NoFocus
                    Accessible.name: i18n("Mark %1 for restore", entryRow.name)
                    onToggled: snapshotBrowseModel.toggleSelected(entryRow.index)
                }
                Kirigami.Icon {
                    source: entryRow.iconName
                    selected: entryRow.shownSelected
                    Layout.preferredWidth: Kirigami.Units.iconSizes.small
                    Layout.preferredHeight: Kirigami.Units.iconSizes.small
                }
                Controls.Label {
                    objectName: "browseEntryName"
                    Layout.fillWidth: true
                    text: entryRow.name
                    textFormat: Text.PlainText
                    maximumLineCount: 1
                    elide: Text.ElideMiddle
                    color: entryRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                }
                Controls.Label {
                    Layout.preferredWidth: page.sizeColumnWidth
                    horizontalAlignment: Text.AlignRight
                    textFormat: Text.PlainText
                    text: entryRow.sizeText
                    color: entryRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                }
                Controls.Label {
                    Layout.preferredWidth: page.modifiedColumnWidth
                    Layout.leftMargin: page.columnGap
                    textFormat: Text.PlainText
                    text: entryRow.modifiedText
                    color: entryRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                }
            }
        }
    }

    Kirigami.Dialog {
        id: selectionDialog
        objectName: "selectionDialog"
        title: i18n("Selection")
        standardButtons: Kirigami.Dialog.Close
        preferredWidth: Kirigami.Units.gridUnit * 28

        // One row per chosen path; the arrow keys move the current row.
        KeyboardList {
            objectName: "selectionListView"
            implicitHeight: Math.min(contentHeight, Kirigami.Units.gridUnit * 16)
            clip: true
            model: selectionDialog.visible ? snapshotBrowseModel.selectedPaths() : []
            delegate: Controls.ItemDelegate {
                id: selectedRow
                required property string modelData
                width: ListView.view.width
                focusPolicy: Qt.ClickFocus
                highlighted: ListView.isCurrentItem
                readonly property bool shownSelected: highlighted || down
                Accessible.name: modelData

                FocusRing {
                    target: selectedRow
                }

                contentItem: Controls.Label {
                    text: selectedRow.modelData
                    textFormat: Text.PlainText
                    elide: Text.ElideMiddle
                    color: selectedRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                }
            }
        }
    }
}
