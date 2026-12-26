// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Restore area, right column: the snapshots of one backup, newest first, grouped by day, or
// those of one further group (unassigned, orphaned, not configured here) per destination.
// Return opens a snapshot for browsing; the context menu (Menu key, Shift+F10 or right click)
// also compares it with the previous one or restores it. The search field (Ctrl+F) above the
// list searches all snapshots of the backup. «Compare…» turns the list into a choice of exactly
// two snapshots (Return or Space marks one) whose differences «Show Differences» opens.
Kirigami.ScrollablePage {
    id: page
    objectName: "restoreSnapshotsPage"
    title: backupName

    required property var rootWindow
    required property var appBackend
    required property var restoreSnapshotsModel
    required property string backupId
    // Bumped on `modelsUpdated` so `backupData` and destination checks re-evaluate without
    // breaking the QML binding on `backupId`.
    property int backupModelRevision: 0
    // The backup's current state; «Back Up Now» and «Delete…» need it for availability and flags.
    readonly property var backupData: backupModelRevision >= 0 ? rootWindow.findBackupData(backupId) : null

    // Why «Back Up Now» is not offered: Kirigami hides the button of a disabled placeholder action,
    // so the placeholder says the reason instead.
    function backUpNowReason() {
        if (backupData === null) return "";
        if (backupData.isRunning) return backupData.statusText;
        if (!backupData.available) return backupData.availabilityReason;
        return appBackend.blocking_kind !== "" ? appBackend.blocking_message : "";
    }
    property string backupName: ""
    // The further group listed instead of a backup; empty for a backup.
    property string group: ""
    // Why destinations of the group could not be listed.
    property string groupError: ""

    readonly property string mountDestinationId: {
        if (page.backupData !== null && page.backupData.destinationId !== "") {
            return page.backupData.destinationId;
        }
        if (page.group.indexOf("described:") === 0) {
            return page.group.split(":")[1] || "";
        }
        return "";
    }

    function isDestinationMounted(destId, mountsJson) {
        if (destId === "") return false;
        var mounts = rootWindow.parseJsonOr(mountsJson, []);
        for (var i = 0; i < mounts.length; ++i) {
            if (mounts[i].destination_id === destId) {
                return true;
            }
        }
        return false;
    }

    readonly property bool loading: group === ""
        ? appBackend.restore_snapshots_loading : appBackend.restore_overview_loading
    readonly property string errorText: group === "" ? appBackend.restore_snapshots_error : groupError

    // The list whose selected row gets the focus when the page is shown again.
    readonly property var primaryList: restoreSnapshotsListView
    // The field that Ctrl+F focuses (WindowShortcuts.qml).
    readonly property Item findField: searchField

    signal browseRequested(var destinationId, var snapshotId)
    signal compareRequested(var destinationId, var fromSnapshotId, var toSnapshotId)
    signal restoreRequested(var destinationId, var snapshotId)
    signal searchRequested(var backupId, var text)

    // The list chooses two snapshots to compare instead of opening one.
    property bool compareMode: false
    // The snapshots chosen to compare, in the order they were chosen.
    property var compareIds: []
    // The destination of the chosen snapshots; both must be on the same one.
    property string compareDestinationId: ""

    // The list chooses one or more snapshots to delete (on the same destination).
    property bool deleteMode: false
    property var deleteIds: []
    property string deleteDestinationId: ""
    property string pendingDeleteRunId: ""

    readonly property bool isActiveColumn: rootWindow.pageStack.lastItem === page
    onIsActiveColumnChanged: {
        if (!isActiveColumn) {
            endCompare();
            endDeleteMode();
        }
    }

    function ensureActiveColumn(skipFocusRestore) {
        while (rootWindow.pageStack.lastItem !== page && rootWindow.pageStack.depth > 1) {
            var prevDepth = rootWindow.pageStack.depth;
            if (skipFocusRestore) {
                rootWindow.popSubPageWithoutFocusRestore();
            } else {
                rootWindow.popSubPage();
            }
            if (rootWindow.pageStack.depth >= prevDepth) break;
        }
    }

    function destinationCanDelete(destId) {
        if (!destId || page.group !== "") return false;
        var dest = rootWindow.findDestinationData(destId);
        return dest !== null && !dest.readOnly && !dest.busy;
    }

    function handleEscape() {
        if (page.deleteMode) {
            page.endDeleteMode();
            return true;
        }
        if (page.compareMode) {
            page.endCompare();
            return true;
        }
        return false;
    }

    function destinationNameOf(destId) {
        var dest = rootWindow.findDestinationData(destId);
        return dest ? dest.name : "";
    }

    function syncRows() {
        restoreSnapshotsModel.sync();
        groupError = restoreSnapshotsModel.groupError();
    }

    function reload() {
        endCompare();
        endDeleteMode();
        restoreSnapshotsListView.currentIndex = -1;
        restoreSnapshotsModel.setGroup(group);
        if (group === "") {
            appBackend.loadRestoreSnapshots(backupId);
        } else {
            syncRows();
        }
    }

    // Lists the snapshots of backup `newBackupId`, or of the further group `newGroup`, under
    // the title `title`.
    function showSource(newBackupId, newGroup, title) {
        backupName = title;
        group = newGroup;
        backupId = newBackupId;
        searchField.text = "";
        reload();
    }

    function startCompare() {
        ensureActiveColumn();
        endDeleteMode();
        compareIds = [];
        compareDestinationId = "";
        compareMode = true;
        restoreSnapshotsListView.forceActiveFocus(Qt.TabFocusReason);
    }

    function endCompare() {
        compareMode = false;
        compareIds = [];
        compareDestinationId = "";
    }

    function startDeleteMode() {
        ensureActiveColumn();
        endCompare();
        deleteIds = [];
        deleteDestinationId = "";
        deleteMode = true;
        restoreSnapshotsListView.forceActiveFocus(Qt.TabFocusReason);
    }

    function endDeleteMode() {
        deleteMode = false;
        deleteIds = [];
        deleteDestinationId = "";
    }

    function canChooseDelete(row) {
        return destinationCanDelete(row.destinationId)
            && (deleteDestinationId === "" || deleteDestinationId === row.destinationId);
    }

    function toggleDelete(row) {
        if (deleteIds.indexOf(row.snapshotId) >= 0) {
            var rest = deleteIds.filter(function(id) { return id !== row.snapshotId; });
            deleteIds = rest;
            if (rest.length === 0) deleteDestinationId = "";
        } else if (canChooseDelete(row)) {
            deleteIds = deleteIds.concat([row.snapshotId]);
            deleteDestinationId = row.destinationId;
        }
    }

    function openDeleteDialog(destId, ids) {
        if (!ids || ids.length === 0) return;
        deleteSnapshotsDialog.openForSnapshots(destId, destinationNameOf(destId), ids);
    }

    // Whether the snapshot in `row` can be chosen next to those chosen already.
    function canChoose(row) {
        return compareIds.length < 2
            && (compareDestinationId === "" || compareDestinationId === row.destinationId);
    }

    // Chooses the snapshot in `row` to compare, or takes it back.
    function toggleCompare(row) {
        if (compareIds.indexOf(row.snapshotId) >= 0) {
            var rest = compareIds.filter(function(id) { return id !== row.snapshotId; });
            compareIds = rest;
            if (rest.length === 0) compareDestinationId = "";
        } else if (canChoose(row)) {
            compareIds = compareIds.concat([row.snapshotId]);
            compareDestinationId = row.destinationId;
        }
    }

    // Compares the two chosen snapshots, from the older to the newer (the list is newest
    // first).
    function showDifferences() {
        if (compareIds.length !== 2) return;
        var a = restoreSnapshotsModel.rowOf(compareIds[0]);
        var b = restoreSnapshotsModel.rowOf(compareIds[1]);
        var older = a > b ? compareIds[0] : compareIds[1];
        var newer = a > b ? compareIds[1] : compareIds[0];
        var destinationId = compareDestinationId;
        endCompare();
        page.compareRequested(destinationId, older, newer);
    }

    // Opens the context menu of snapshot `row`: at the point `x`, `y` of the row (a click), or
    // below the row without a point (the keyboard).
    function openSnapshotMenu(row, x, y) {
        restoreSnapshotsListView.currentIndex = row.index;
        snapshotMenu.destinationId = row.destinationId;
        snapshotMenu.snapshotId = row.snapshotId;
        snapshotMenu.previousSnapshotId = row.previousSnapshotId;
        if (x === undefined) {
            snapshotMenu.popup(row, 0, row.height);
        } else {
            snapshotMenu.popup(row, x, y);
        }
    }

    Component.onCompleted: reload()

    Connections {
        target: appBackend
        function onRestoreSnapshotsUpdated() {
            if (page.group === "") restoreSnapshotsModel.sync();
        }
        function onRestoreOverviewUpdated() {
            if (page.group !== "") page.syncRows();
        }
        function onModelsUpdated() {
            page.backupModelRevision += 1;
            if (page.pendingDeleteRunId !== "" && GuiHelpers.isRunFinished(page.pendingDeleteRunId)) {
                page.pendingDeleteRunId = "";
                page.reload();
                appBackend.loadRestoreOverview();
            }
        }
    }

    function refresh() {
        if (loading) {
            return;
        }
        // The list of backups beside it refreshes too: this is the only «Refresh» then.
        if (group === "") {
            reload();
            appBackend.loadRestoreOverview();
        } else {
            endCompare();
            appBackend.loadRestoreOverview();
        }
    }

    actions: [
        Kirigami.Action {
            objectName: "restoreCompareAction"
            icon.name: "vcs-diff-symbolic"
            text: i18n("Compare…")
            visible: page.isActiveColumn
            enabled: !page.compareMode && !page.deleteMode && !restoreSnapshotsListView.stale
                && appBackend.daemon_usable
                && restoreSnapshotsListView.count >= 2
            onTriggered: page.startCompare()
        },
        Kirigami.Action {
            objectName: "restoreDeleteSnapshotsAction"
            icon.name: "edit-delete-symbolic"
            text: i18n("Delete…")
            visible: page.isActiveColumn && page.group === ""
            enabled: page.group === "" && !page.compareMode && !page.deleteMode
                && !restoreSnapshotsListView.stale
                && appBackend.daemon_usable
                && restoreSnapshotsListView.count >= 1
                && page.backupModelRevision >= 0
                && page.backupData !== null
                && page.destinationCanDelete(page.backupData.destinationId)
            onTriggered: page.startDeleteMode()
        },
        Kirigami.Action {
            objectName: "restoreSnapshotsRefreshAction"
            icon.name: "view-refresh-symbolic"
            text: Texts.label("refresh")
            enabled: !page.loading
            onTriggered: page.refresh()
        },
        Kirigami.Action {
            objectName: "restoreMountAction"
            icon.name: "folder-open-symbolic"
            text: page.isDestinationMounted(page.mountDestinationId, appBackend.active_mounts_json)
                ? Texts.label("open_in_folder")
                : Texts.label("mount_as_folder")
            displayHint: Kirigami.DisplayHint.AlwaysHide
            visible: page.isActiveColumn
            enabled: !appBackend.mount_busy && page.mountDestinationId !== ""
                && !restoreSnapshotsListView.stale && appBackend.daemon_usable
            onTriggered: {
                if (page.mountDestinationId !== "") {
                    appBackend.mountDestination(page.mountDestinationId, "");
                }
            }
        },
        Kirigami.Action {
            objectName: "restoreSnapshotsShowCommandAction"
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            displayHint: Kirigami.DisplayHint.AlwaysHide
            visible: page.isActiveColumn
            enabled: page.backupId !== "" || page.group !== ""
            onTriggered: {
                var described = page.group === "described" || page.group.indexOf("described:") === 0;
                var destId = page.group.indexOf("described:") === 0 ? (page.group.split(":")[1] || "") : "";
                rootWindow.openShowCommandDialog(
                    appBackend.getCommandText(
                        described ? "snapshots,dump" : "snapshots",
                        page.backupId,
                        destId
                    ),
                    page.backupName
                );
            }
        }
    ]

    // The page shows its actions in its own bars (PageActionsBar.qml), not in Kirigami's.
    globalToolBarStyle: Kirigami.ApplicationHeaderStyle.None

    // The search field stays in the page's header while the snapshots scroll below it, with the
    // page's actions beside it in the wide window; the header is as high as that of the search
    // results beside it.
    header: PageActionsBar {
        objectName: "snapshotSearchHeader"
        ownerPage: page
        narrow: page.rootWindow.narrowMode
        leadingShown: page.group === ""

        Kirigami.SearchField {
            id: searchField
            objectName: "snapshotSearchField"
            Layout.fillWidth: true
            Layout.minimumWidth: Kirigami.Units.gridUnit * 12
            Layout.preferredWidth: Kirigami.Units.gridUnit * 12
            placeholderText: Texts.label("search_file_or_folder")
            Accessible.name: Texts.label("search_file_or_folder")
            Accessible.description: i18n("Search in the snapshots of this backup")
            // Ctrl+F reaches it through the window (WindowShortcuts.qml); the filter fields of
            // the restore area have none. Searching runs restic over every snapshot, so it
            // starts on Return only.
            focusSequences: []
            autoAccept: false
            WrappedToolTip {
                focusRevision: searchField.text.length === 0 ? 1 : 0
                text: rootWindow.findShortcutText
                visible: {
                    var hovered = searchField.hovered;
                    var focused = searchField.activeFocus;
                    return searchField.text.length === 0 && (hovered || focused)
                        && rootWindow.findShortcutText !== "";
                }
            }
            onAccepted: {
                if (appBackend.daemon_usable && text.trim() !== "") {
                    page.endCompare();
                    page.endDeleteMode();
                    page.searchRequested(page.backupId, text);
                }
            }
        }
    }

    footer: ColumnLayout {
        spacing: 0

        Controls.ToolBar {
            Layout.fillWidth: true
            visible: page.compareMode
            contentItem: RowLayout {
                spacing: Kirigami.Units.mediumSpacing
                Controls.Label {
                    objectName: "compareChosenLabel"
                    Layout.fillWidth: true
                    textFormat: Text.PlainText
                    text: i18n("%1 of 2 chosen", page.compareIds.length)
                    elide: Text.ElideRight
                }
                Controls.Button {
                    objectName: "showDifferencesButton"
                    icon.name: "vcs-diff-symbolic"
                    text: i18n("Show Differences")
                    enabled: page.compareIds.length === 2
                    onClicked: page.showDifferences()
                }
                Controls.Button {
                    objectName: "cancelCompareButton"
                    text: Texts.label("cancel")
                    onClicked: page.endCompare()
                }
            }
        }

        Controls.ToolBar {
            objectName: "deleteModeToolBar"
            Layout.fillWidth: true
            visible: page.deleteMode
            contentItem: RowLayout {
                spacing: Kirigami.Units.mediumSpacing
                Controls.Label {
                    objectName: "deleteChosenLabel"
                    Layout.fillWidth: true
                    textFormat: Text.PlainText
                    text: i18np("1 snapshot chosen", "%1 snapshots chosen", page.deleteIds.length)
                    elide: Text.ElideRight
                }
                Controls.Button {
                    objectName: "deleteSelectedSnapshotsButton"
                    icon.name: "edit-delete-symbolic"
                    text: i18n("Delete…")
                    enabled: page.deleteIds.length >= 1 && !restoreSnapshotsListView.stale && appBackend.daemon_usable
                    onClicked: {
                        var destId = page.deleteDestinationId;
                        var ids = page.deleteIds.slice();
                        page.endDeleteMode();
                        page.openDeleteDialog(destId, ids);
                    }
                }
                Controls.Button {
                    objectName: "cancelDeleteModeButton"
                    text: Texts.label("cancel")
                    onClicked: page.endDeleteMode()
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

    ColumnLayout {
        width: parent.width
        spacing: Kirigami.Units.mediumSpacing

        Kirigami.LoadingPlaceholder {
            objectName: "restoreSnapshotsLoading"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            visible: page.loading
            text: Texts.label("loading_snapshots")
        }

        LiteralMessage {
            objectName: "restoreSnapshotsError"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            icon.name: page.group === "" ? appBackend.restore_snapshots_error_icon : ""
            visible: !page.loading && page.errorText !== ""
            plainText: page.errorText
            actions: [
                Kirigami.Action {
                    text: Texts.label("retry")
                    onTriggered: page.group === "" ? page.reload() : appBackend.loadRestoreOverview()
                },
                Kirigami.Action {
                    objectName: "restoreSnapshotsHelpAction"
                    icon.name: "help-contents-symbolic"
                    visible: page.group === "" && appBackend.restore_snapshots_error_kind !== ""
                    text: Texts.label("help")
                    onTriggered: rootWindow.openHelpForErrorKind(appBackend.restore_snapshots_error_kind)
                }
            ]
        }

        Kirigami.PlaceholderMessage {
            objectName: "restoreSnapshotsEmpty"
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing
            visible: !page.loading && restoreSnapshotsListView.count === 0 && page.errorText === ""
            icon.name: "view-history"
            text: page.group === "unassigned" ? i18n("No unassigned snapshots")
                : page.group === "orphaned" ? i18n("No orphaned backups")
                : Texts.label("no_snapshots_yet")
            // Only a backup of this computer can be started; a further group cannot.
            helpfulAction: page.group === "" ? restoreBackUpNowAction : null

            Controls.Label {
                objectName: "restoreSnapshotsEmptyExplanation"
                visible: page.group === "" && page.backUpNowReason() !== ""
                text: page.backUpNowReason()
                textFormat: Text.PlainText
                opacity: 0.75
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
                Layout.fillWidth: true
            }
        }

        Kirigami.Action {
            id: restoreBackUpNowAction
            objectName: "restoreSnapshotsBackUpNowAction"
            icon.name: "media-playback-start-symbolic"
            text: Texts.label("back_up_now")
            enabled: page.backupData !== null && !page.backupData.isRunning
                && page.backupData.available && appBackend.blocking_kind === ""
            onTriggered: appBackend.startBackup(page.backupId)
        }

        Controls.Label {
            objectName: "restoreSnapshotsStaleMarker"
            Layout.fillWidth: true
            visible: !page.loading && page.group === "" && appBackend.restore_snapshots_stale
                && appBackend.restore_snapshots_stale_marker !== ""
                && restoreSnapshotsListView.count > 0
            text: appBackend.restore_snapshots_stale_marker
            textFormat: Text.PlainText
            opacity: 0.75
            wrapMode: Text.Wrap
        }

        KeyboardList {
            id: restoreSnapshotsListView
            objectName: "restoreSnapshotsListView"
            Layout.fillWidth: true
            Layout.preferredHeight: contentHeight
            readonly property bool stale: page.group === "" && appBackend.restore_snapshots_stale
            visible: !page.loading && count > 0
            enabled: !stale && appBackend.daemon_usable
            opacity: stale ? 0.55 : 1.0
            interactive: false
            keyNavigationEnabled: true
            model: restoreSnapshotsModel
            spacing: Kirigami.Units.smallSpacing

            onActiveFocusChanged: {
                if (activeFocus && count > 0 && currentIndex < 0) {
                    currentIndex = 0;
                }
            }

            section.property: "sectionName"
            // A section name may carry details after its first line (a backup not configured
            // here: number of snapshots, newest one); they wrap below the heading.
            section.delegate: ColumnLayout {
                id: sectionItem
                required property string section
                readonly property int lineBreak: section.indexOf("\n")
                width: ListView.view.width
                spacing: 0

                Kirigami.ListSectionHeader {
                    id: sectionHeader
                    objectName: "restoreSnapshotSectionHeader"
                    Layout.fillWidth: true
                    text: sectionItem.lineBreak < 0 ? sectionItem.section
                        : sectionItem.section.substring(0, sectionItem.lineBreak)
                    contentItem: RowLayout {
                        spacing: Kirigami.Units.largeSpacing
                        Kirigami.Heading {
                            Layout.maximumWidth: parent.width
                            Layout.alignment: Qt.AlignVCenter
                            opacity: 0.75
                            level: 5
                            type: Kirigami.Heading.Primary
                            text: sectionHeader.text
                            textFormat: Text.PlainText
                            elide: Text.ElideRight
                            font.weight: Font.Bold
                            Accessible.ignored: true
                        }
                        Kirigami.Separator {
                            Layout.fillWidth: true
                            Layout.alignment: Qt.AlignVCenter
                            Accessible.ignored: true
                        }
                    }
                }
                Controls.Label {
                    objectName: "restoreSnapshotSectionDetail"
                    visible: sectionItem.lineBreak >= 0
                    text: visible ? sectionItem.section.substring(sectionItem.lineBreak + 1) : ""
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                    opacity: 0.75
                    leftPadding: sectionHeader.leftPadding
                    rightPadding: sectionHeader.rightPadding
                    Layout.fillWidth: true
                }
            }

            delegate: Controls.ItemDelegate {
                id: snapRow
                objectName: "restoreSnapshotListItem"
                required property int index
                required property string snapshotId
                required property string shortId
                required property string title
                required property string subtitle
                required property string previousSnapshotId
                required property string destinationId
                required property string hint
                required property string tags
                required property string dateTime

                readonly property bool chosen: page.compareIds.indexOf(snapshotId) >= 0
                readonly property bool chosenForDelete: page.deleteIds.indexOf(snapshotId) >= 0

                width: ListView.view.width
                focusPolicy: Qt.ClickFocus
                highlighted: ListView.isCurrentItem
                readonly property bool shownSelected: highlighted || down
                Accessible.name: title
                Accessible.description: Texts.labelArgs("two_parts", [dateTime, page.compareMode && chosen
                    ? i18n("Chosen to compare")
                    : (hint === "" ? subtitle : Texts.labelArgs("two_parts", [subtitle, hint]))])

                onClicked: {
                    ListView.view.currentIndex = index;
                    if (page.compareMode) {
                        page.toggleCompare(snapRow);
                    } else if (page.deleteMode) {
                        page.toggleDelete(snapRow);
                    } else {
                        page.browseRequested(destinationId, snapshotId);
                    }
                }

                Keys.onPressed: function(event) {
                    if (page.compareMode && event.key === Qt.Key_Space) {
                        page.toggleCompare(snapRow);
                        event.accepted = true;
                    } else if (page.compareMode && event.key === Qt.Key_Escape) {
                        page.endCompare();
                        event.accepted = true;
                    } else if (page.deleteMode && event.key === Qt.Key_Space) {
                        page.toggleDelete(snapRow);
                        event.accepted = true;
                    } else if (page.deleteMode && event.key === Qt.Key_Escape) {
                        page.endDeleteMode();
                        event.accepted = true;
                    } else if (event.key === Qt.Key_Menu
                            || (event.key === Qt.Key_F10 && (event.modifiers & Qt.ShiftModifier))) {
                        page.openSnapshotMenu(snapRow);
                        event.accepted = true;
                    }
                }

                // The menu opens on the press of the right button, at the pointer, like KDE's
                // context menus; a hold or a small move before the release changes nothing.
                MouseArea {
                    anchors.fill: parent
                    acceptedButtons: Qt.RightButton
                    onPressed: function(mouse) {
                        page.openSnapshotMenu(snapRow, mouse.x, mouse.y);
                    }
                }

                FocusRing {
                    target: snapRow
                }

                contentItem: RowLayout {
                    spacing: Kirigami.Units.mediumSpacing

                    Controls.CheckBox {
                        objectName: "compareSnapshotCheck"
                        visible: page.compareMode
                        checked: snapRow.chosen
                        enabled: snapRow.chosen || page.canChoose(snapRow)
                        focusPolicy: Qt.NoFocus
                        Accessible.name: i18n("Choose %1 to compare", snapRow.title)
                        onToggled: page.toggleCompare(snapRow)
                    }

                    Controls.CheckBox {
                        objectName: "deleteSnapshotCheck"
                        visible: page.deleteMode
                        checked: snapRow.chosenForDelete
                        enabled: snapRow.chosenForDelete || page.canChooseDelete(snapRow)
                        focusPolicy: Qt.NoFocus
                        Accessible.name: i18n("Choose %1 to delete", snapRow.title)
                        onToggled: page.toggleDelete(snapRow)
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 2

                        RowLayout {
                            Layout.fillWidth: true
                            Controls.Label {
                                objectName: "restoreSnapshotTitle"
                                text: snapRow.title
                                textFormat: Text.PlainText
                                font.bold: snapRow.highlighted
                                color: snapRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                                Layout.fillWidth: true
                            }
                            Controls.Label {
                                visible: appBackend.expert_mode
                                text: snapRow.shortId
                                textFormat: Text.PlainText
                                font: Kirigami.Theme.fixedWidthFont
                                color: snapRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                                opacity: snapRow.shownSelected ? 1.0 : 0.7
                            }
                        }
                        Controls.Label {
                            objectName: "restoreSnapshotSubtitle"
                            text: snapRow.subtitle
                            textFormat: Text.PlainText
                            color: snapRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                            opacity: snapRow.shownSelected ? 1.0 : 0.75
                            elide: Text.ElideRight
                            Layout.fillWidth: true
                        }
                        Controls.Label {
                            objectName: "restoreSnapshotTags"
                            visible: appBackend.expert_mode && snapRow.tags !== ""
                            text: snapRow.tags
                            textFormat: Text.PlainText
                            font: Kirigami.Theme.fixedWidthFont
                            color: snapRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                            opacity: snapRow.shownSelected ? 1.0 : 0.7
                            elide: Text.ElideRight
                            Layout.fillWidth: true
                        }
                        RowLayout {
                            visible: snapRow.hint !== ""
                            spacing: Kirigami.Units.smallSpacing
                            Layout.fillWidth: true
                            RowIcon {
                                objectName: "restoreSnapshotHintIcon"
                                source: "dialog-information-symbolic"
                                onSelection: snapRow.shownSelected
                            }
                            Controls.Label {
                                objectName: "restoreSnapshotHint"
                                text: snapRow.hint
                                textFormat: Text.PlainText
                                color: snapRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                                opacity: snapRow.shownSelected ? 1.0 : 0.75
                                elide: Text.ElideRight
                                Layout.fillWidth: true
                            }
                        }
                    }

                    RowChevron {
                        visible: !page.compareMode && !page.deleteMode
                        objectName: "restoreSnapshotChevron"
                        onSelection: snapRow.shownSelected
                    }
                }
            }
        }
    }

    Controls.Menu {
        id: snapshotMenu
        objectName: "snapshotContextMenu"

        property string destinationId: ""
        property string snapshotId: ""
        property string previousSnapshotId: ""

        Controls.MenuItem {
            objectName: "browseSnapshotMenuItem"
            icon.name: "document-open-folder-symbolic"
            text: i18n("Browse")
            enabled: !restoreSnapshotsListView.stale && page.appBackend.daemon_usable
            onTriggered: {
                page.endCompare();
                page.endDeleteMode();
                page.browseRequested(snapshotMenu.destinationId, snapshotMenu.snapshotId);
            }
        }
        Controls.MenuItem {
            objectName: "compareWithPreviousMenuItem"
            icon.name: "vcs-diff-symbolic"
            text: i18n("Compare with Previous")
            enabled: snapshotMenu.previousSnapshotId !== "" && !restoreSnapshotsListView.stale && page.appBackend.daemon_usable
            onTriggered: {
                page.endCompare();
                page.endDeleteMode();
                page.compareRequested(snapshotMenu.destinationId,
                    snapshotMenu.previousSnapshotId, snapshotMenu.snapshotId);
            }
        }
        Controls.MenuItem {
            objectName: "restoreSnapshotMenuItem"
            icon.name: "document-revert-symbolic"
            text: Texts.label("restore_ellipsis")
            enabled: !restoreSnapshotsListView.stale && page.appBackend.daemon_usable
            onTriggered: page.restoreRequested(snapshotMenu.destinationId, snapshotMenu.snapshotId)
        }
        Controls.MenuItem {
            objectName: "mountSnapshotMenuItem"
            icon.name: "folder-open-symbolic"
            text: page.isDestinationMounted(snapshotMenu.destinationId, page.appBackend.active_mounts_json)
                ? Texts.label("open_in_folder")
                : Texts.label("mount_as_folder")
            enabled: !page.appBackend.mount_busy && snapshotMenu.destinationId !== ""
                && !restoreSnapshotsListView.stale && page.appBackend.daemon_usable
            onTriggered: page.appBackend.mountDestination(
                snapshotMenu.destinationId, snapshotMenu.snapshotId)
        }
        Controls.MenuItem {
            objectName: "copySnapshotIdMenuItem"
            icon.name: "edit-copy-symbolic"
            text: i18n("Copy Snapshot ID")
            onTriggered: {
                page.GuiHelpers.copyToClipboard(snapshotMenu.snapshotId);
                page.rootWindow.showToast(i18n("Snapshot ID copied to clipboard"));
            }
        }
        Controls.MenuItem {
            objectName: "deleteSnapshotMenuItem"
            icon.name: "edit-delete-symbolic"
            text: i18n("Delete Snapshot…")
            enabled: page.group === "" && !restoreSnapshotsListView.stale && page.appBackend.daemon_usable
                && page.destinationCanDelete(snapshotMenu.destinationId)
            onTriggered: {
                page.ensureActiveColumn(true);
                page.openDeleteDialog(snapshotMenu.destinationId, [snapshotMenu.snapshotId]);
            }
        }

        onClosed: {
            if (!deleteSnapshotsDialog.visible) {
                var item = restoreSnapshotsListView.itemAtIndex(restoreSnapshotsListView.currentIndex);
                if (item) item.forceActiveFocus(Qt.TabFocusReason);
            }
        }
    }

    DeleteSnapshotsDialog {
        id: deleteSnapshotsDialog
        rootWindow: page.rootWindow
        appBackend: page.appBackend
        onDeleted: function(runId) {
            page.pendingDeleteRunId = runId;
        }
        onClosedDialog: restoreSnapshotsListView.forceActiveFocus(Qt.TabFocusReason)
    }
}
