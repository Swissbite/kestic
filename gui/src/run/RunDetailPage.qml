// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

ActionScrollablePage {
    id: page
    objectName: "runDetailPage"
    title: appBackend.selected_run_title !== "" ? appBackend.selected_run_title : i18n("Run Details")

    required property var appBackend
    required property var runLogsModel
    required property string runId

    property bool rawErrorExpanded: false
    property string pendingExcludePath: ""
    property string pendingExcludeRuleLabel: ""
    property bool pendingExcludeIsDir: false
    property int detailRequest: -1
    readonly property bool detailLoading: detailRequest > 0
    property bool hasLoadedDetailOnce: false
    property bool showLoadingIndicator: false
    property bool logAutoFollow: true
    property bool _updatingLogs: false
    property real _savedLogContentY: 0
    readonly property bool isRunActive: appBackend.daemon_reachable
        && page.runId !== ""
        && appBackend.selected_run_id === page.runId
        && (appBackend.selected_run_status_icon === "state-sync"
            || appBackend.selected_run_status_icon === "chronometer")
    onRunIdChanged: {
        logAutoFollow = true;
        hasLoadedDetailOnce = false;
        notificationFocus = "";
        notificationFocusRetry.stop();
        notificationFocusTries = 0;
        stateLoadingWaitTries = 0;
    }
    onDetailLoadingChanged: {
        if (detailLoading) {
            showLoadingIndicator = false;
            loadingIndicatorTimer.restart();
        } else {
            loadingIndicatorTimer.stop();
            showLoadingIndicator = false;
        }
    }
    property int modelsUpdateCountWhileLoading: 0
    property int destModelRevision: 0
    readonly property var currentDestination: destModelRevision >= 0
        && appBackend.selected_run_destination_id !== ""
        ? rootWindow.findDestinationData(appBackend.selected_run_destination_id)
        : null
    // The field that Ctrl+F focuses (WindowShortcuts.qml), shown on the tab «Log».
    readonly property Item findField: logSearchField
    // The page opens with the focus on the tab «Result», which reads out the status of the run.
    readonly property Item defaultFocusItem: resultTabButton
    readonly property string focusDescription: appBackend.selected_run_status_line

    // Opened from a notification: "focus" or "fix" until the detail has loaded.
    property string notificationFocus: ""
    property int notificationFocusTries: 0
    property int stateLoadingWaitTries: 0

    readonly property var unreadableFiles: rootWindow.parseJsonOr(appBackend.selected_run_unreadable_json, [])
    readonly property var commandsList: rootWindow.parseJsonOr(appBackend.selected_run_commands_json, [])
    readonly property var cleanUpRows: rootWindow.parseJsonOr(appBackend.selected_run_clean_up_json, [])

    // Asks whether the unreadable file `path` goes into the exclude rules of the run's backup.
    function askToExclude(path) {
        page.pendingExcludePath = path;
        page.pendingExcludeRuleLabel = path;
        page.pendingExcludeIsDir = false;
        // The dialog opens once the daemon has said how the rule reads; without an answer it
        // offers the path itself.
        excludeRuleAnswer.track(appBackend.formatExcludeRuleForItem(path));
    }

    DaemonAnswer {
        id: excludeRuleAnswer
        backend: page.appBackend
        onAnswered: function(ok, result) {
            var dto = ok ? page.rootWindow.parseJsonOr(result, null) : null;
            if (dto) {
                page.pendingExcludeRuleLabel = dto.rule || page.pendingExcludePath;
                page.pendingExcludeIsDir = Boolean(dto.is_dir);
            }
            addExcludeDialog.open();
        }
    }

    // Loads the run's detail; the log filter applies once it has arrived.
    function refreshDetail() {
        notificationFocusRetry.stop();
        notificationFocusTries = 0;
        stateLoadingWaitTries = 0;
        rootWindow.forgetPendingCall(detailRequest);
        detailRequest = -1;
        modelsUpdateCountWhileLoading = 0;
        detailRequest = appBackend.loadRunDetail(runId);
        runLogsModel.sync();
        rootWindow.afterDaemonCallFor(detailRequest, page, function(ok) {
            detailRequest = -1;
            page.hasLoadedDetailOnce = true;
            var missedUpdate = modelsUpdateCountWhileLoading >= 2;
            modelsUpdateCountWhileLoading = 0;
            runLogsModel.setFilter(logLevelFilter(), logSearchField.text);
            // Only the answer that filled in this run's detail decides the focus; an answer
            // superseded by a later load has not.
            if (ok && page.notificationFocus !== "" && appBackend.selected_run_id === page.runId) {
                Qt.callLater(page.applyNotificationFocus);
            }
            if (ok && missedUpdate && shouldRefreshActiveRun()) {
                page.refreshDetail();
            }
        });
    }

    function shouldRefreshActiveRun() {
        if (page.runId === "" || appBackend.selected_run_id !== page.runId) return false;
        var icon = appBackend.selected_run_status_icon;
        if (icon !== "state-sync" && icon !== "chronometer") return false;
        var latestIcon = appBackend.runStatusIcon(page.runId);
        return latestIcon !== "" && latestIcon !== icon;
    }

    // Once the detail has loaded, focuses the run's recovery action or, without one, its status;
    // `fix` also runs the action.
    function focusAfterNotification(fix) {
        notificationFocusRetry.stop();
        notificationFocusTries = 0;
        stateLoadingWaitTries = 0;
        notificationFocus = fix ? "fix" : "focus";
        refreshDetail();
    }

    function applyNotificationFocus() {
        if (appBackend.selected_run_id !== page.runId) return;
        if (appBackend.state_loading && stateLoadingWaitTries < 600) {
            stateLoadingWaitTries += 1;
            notificationFocusRetry.restart();
            return;
        }
        detailTabBar.currentIndex = 0;
        var hasAction = page.canRunRecoveryAction();
        var button = hasAction ? rootWindow.findActionButton(runDetailErrorMessage, runFixAction) : null;
        // The error message builds its buttons only once it shows; until then, try again.
        if (hasAction && !button && notificationFocusTries < 40) {
            notificationFocusTries += 1;
            notificationFocusRetry.restart();
            return;
        }
        var fix = notificationFocus === "fix";
        notificationFocus = "";
        notificationFocusTries = 0;
        stateLoadingWaitTries = 0;
        rootWindow.focusItemInPageStack(button ? button : runStatusLineLabel);
        if (fix && button) {
            runFixAction.trigger();
        }
    }

    function canRunRecoveryAction() {
        var action = appBackend.selected_run_error_action;
        if (action === "") return false;
        if (action === "add_to_excludes") {
            return appBackend.selected_run_backup_id !== "";
        }
        if (action === "check_restic_source") {
            return true;
        }
        if (action === "update_stored_password") {
            return appBackend.selected_run_destination_id !== ""
                && Boolean(page.currentDestination);
        }
        if (action === "unlock_repository") {
            return appBackend.selected_run_destination_id !== ""
                && Boolean(page.currentDestination)
                && !page.currentDestination.readOnly;
        }
        return false;
    }

    // Runs the action that fixes the run's error or warning, as the error message offers it.
    function runRecoveryAction() {
        var action = appBackend.selected_run_error_action;
        var dest = page.currentDestination;
        var hasDest = appBackend.selected_run_destination_id !== "" && Boolean(dest);
        if (action === "add_to_excludes" && appBackend.selected_run_backup_id !== "") {
            rootWindow.openBackupExcludesPage(appBackend.selected_run_backup_id);
        } else if (action === "check_restic_source") {
            rootWindow.openSettingsWindow();
        } else if (action === "update_stored_password" && hasDest) {
            rootWindow.openUpdatePasswordDialog(
                appBackend.selected_run_destination_id,
                dest ? dest.name : appBackend.selected_run_destination_name
            );
        } else if (action === "unlock_repository" && hasDest) {
            // The destination detail offers to remove the lock.
            rootWindow.openDestinationDetailById(appBackend.selected_run_destination_id);
        } else {
            detailTabBar.currentIndex = 1;
        }
    }

    function logLevelFilter() {
        switch (logFilterCombo.currentIndex) {
        case 1: return "warnings";
        case 2: return "errors";
        default: return "";
        }
    }

    function handleEscape() {
        if (addExcludeDialog.opened || addExcludeDialog.visible) {
            addExcludeDialog.close();
            return true;
        }
        return false;
    }

    Component.onCompleted: refreshDetail()
    Component.onDestruction: {
        loadingIndicatorTimer.stop();
        activeLogRefreshTimer.stop();
        notificationFocusRetry.stop();
        rootWindow.forgetPendingCall(detailRequest);
    }

    Timer {
        id: activeLogRefreshTimer
        objectName: "activeLogRefreshTimer"
        interval: 1000
        repeat: true
        running: rootWindow.visible
            && page.visible
            && page.isRunActive
            && detailTabBar.currentIndex === 1
            && !page.detailLoading
        onTriggered: page.refreshDetail()
    }

    Connections {
        target: page.runLogsModel
        function onModelAboutToBeReset() {
            page._updatingLogs = true;
            page._savedLogContentY = runLogsListView.contentY;
        }
        function onModelReset() {
            if (detailTabBar.currentIndex !== 1) {
                page._updatingLogs = false;
                return;
            }
            if (page.isRunActive && page.logAutoFollow && runLogsListView.count > 0) {
                runLogsListView.positionViewAtEnd();
            }
            Qt.callLater(function() {
                if (!page || !runLogsListView) {
                    return;
                }
                if (detailTabBar.currentIndex === 1 && page.isRunActive) {
                    if (page.logAutoFollow && runLogsListView.count > 0) {
                        runLogsListView.positionViewAtEnd();
                    } else if (!page.logAutoFollow) {
                        var minY = runLogsListView.originY;
                        var maxY = minY + Math.max(0, runLogsListView.contentHeight - runLogsListView.height);
                        runLogsListView.contentY = Math.max(minY, Math.min(page._savedLogContentY, maxY));
                    }
                }
                page._updatingLogs = false;
            });
        }
    }

    Timer {
        id: loadingIndicatorTimer
        interval: 150
        onTriggered: {
            if (page.detailLoading) {
                page.showLoadingIndicator = true;
            }
        }
    }

    Timer {
        id: notificationFocusRetry
        interval: 50
        onTriggered: page.applyNotificationFocus()
    }

    Connections {
        target: appBackend
        function onModelsUpdated() {
            page.destModelRevision += 1;
            runLogsModel.sync();
            if (page.detailRequest > 0) {
                page.modelsUpdateCountWhileLoading += 1;
            } else if (page.shouldRefreshActiveRun()) {
                page.refreshDetail();
            }
        }
    }

    // Show Command is ALWAYS present in ⋮ regardless of expert_mode
    actions: [
        Kirigami.Action {
            id: runDetailShowCommandAction
            objectName: "runDetailShowCommandAction"
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            displayHint: Kirigami.DisplayHint.AlwaysHide
            onTriggered: rootWindow.openShowCommandDialog(
                appBackend.selected_run_transparent_command,
                appBackend.selected_run_title
            )
        }
    ]

    Kirigami.PromptDialog {
        id: addExcludeDialog
        objectName: "addExcludePromptDialog"
        title: i18n("Add to Exclude Rules?")
        standardButtons: Kirigami.Dialog.Cancel
        customFooterActions: [
            DialogAction {
                id: confirmAddExcludeAction
                objectName: "confirmAddExcludeAction"
                icon.name: "list-add-symbolic"
                text: i18n("Add and Save")
                enabled: appBackend.daemon_usable
                onTriggered: {
                    rootWindow.afterDaemonCall(appBackend.addExcludePathToBackup(appBackend.selected_run_backup_id, page.pendingExcludePath), function(ok) {
                        if (ok) {
                            addExcludeDialog.close();
                            page.refreshDetail();
                        }
                    });
                }
            }
        ]
        footer: DialogFooter { dialog: addExcludeDialog }

        // Its own text instead of `subtitle`, which sits right below the title without a gap.
        Kirigami.SelectableLabel {
            objectName: "addExcludeDialogText"
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing
            textFormat: TextEdit.PlainText
            wrapMode: TextEdit.Wrap
            text: i18n("New rule (%1): %2\n\nFrom the next backup on, this path is no longer backed up. Existing snapshots do not change.",
                       page.pendingExcludeIsDir ? i18n("folder rule") : i18n("expert file rule"),
                       page.pendingExcludeRuleLabel !== "" ? page.pendingExcludeRuleLabel : page.pendingExcludePath)
        }
    }

    ColumnLayout {
        width: parent.width
        spacing: Kirigami.Units.largeSpacing

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            Kirigami.Icon {
                source: appBackend.selected_run_status_icon !== "" ? appBackend.selected_run_status_icon : "state-information"
                Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
            }

            ColumnLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing / 2

                Controls.Label {
                    id: runStatusLineLabel
                    objectName: "runStatusLineLabel"
                    text: appBackend.selected_run_status_line
                    textFormat: Text.PlainText
                    font.bold: true
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                    // Takes the focus only when the run opens from a notification and has no
                    // recovery action: the screen reader then reads the status.
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                    Accessible.focusable: true

                    // Around the text with some room, not across the whole row.
                    FocusRing {
                        target: runStatusLineLabel
                        anchors.fill: undefined
                        x: -Kirigami.Units.smallSpacing
                        y: -Kirigami.Units.smallSpacing
                        width: runStatusLineLabel.contentWidth + 2 * Kirigami.Units.smallSpacing
                        height: runStatusLineLabel.contentHeight + 2 * Kirigami.Units.smallSpacing
                    }
                }

                Controls.Label {
                    objectName: "runSubtitleLabel"
                    text: appBackend.selected_run_subtitle
                    textFormat: Text.PlainText
                    opacity: 0.8
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }
            }
        }

        Controls.TabBar {
            id: detailTabBar
            objectName: "runDetailTabBar"
            Layout.fillWidth: true

            onCurrentIndexChanged: {
                if (currentIndex === 1 && page.isRunActive && page.logAutoFollow && runLogsListView.count > 0) {
                    page._updatingLogs = true;
                    runLogsListView.positionViewAtEnd();
                    Qt.callLater(function() {
                        if (!page || !runLogsListView) {
                            return;
                        }
                        if (detailTabBar.currentIndex === 1 && page.isRunActive && page.logAutoFollow && runLogsListView.count > 0) {
                            runLogsListView.positionViewAtEnd();
                        }
                        page._updatingLogs = false;
                    });
                }
            }

            Keys.onLeftPressed: function(event) {
                if (currentIndex > 0) {
                    currentIndex -= 1;
                    if (currentItem) currentItem.forceActiveFocus(Qt.TabFocusReason);
                    event.accepted = true;
                }
            }

            Keys.onRightPressed: function(event) {
                if (currentIndex < count - 1) {
                    currentIndex += 1;
                    if (currentItem) currentItem.forceActiveFocus(Qt.TabFocusReason);
                    event.accepted = true;
                }
            }

            Controls.TabButton {
                id: resultTabButton
                text: i18n("Result")
                Accessible.name: i18n("Result")

                FocusRing {
                    target: resultTabButton
                }
            }
            Controls.TabButton {
                id: logTabButton
                text: i18n("Log")
                Accessible.name: i18n("Log")

                FocusRing {
                    target: logTabButton
                }
            }
            Controls.TabButton {
                id: commandsTabButton
                text: i18n("Commands")
                Accessible.name: i18n("Commands")

                FocusRing {
                    target: commandsTabButton
                }
            }
        }

        StackLayout {
            id: detailStack
            objectName: "runDetailStack"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            currentIndex: detailTabBar.currentIndex

            // Tab 0: Result
            ColumnLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.mediumSpacing

                Controls.Label {
                    objectName: "runResultSummaryLabel"
                    text: appBackend.selected_run_result_summary
                    textFormat: Text.PlainText
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }

                // The result of `prune --json` (restic 0.20.0 and later) as a table.
                Kirigami.Heading {
                    level: 3
                    Layout.topMargin: Kirigami.Units.largeSpacing
                    visible: page.cleanUpRows.length > 0
                    text: Texts.label("clean_up")
                }

                GridLayout {
                    objectName: "runCleanUpTable"
                    visible: page.cleanUpRows.length > 0
                    Layout.fillWidth: true
                    columns: 3
                    columnSpacing: Kirigami.Units.largeSpacing
                    rowSpacing: Kirigami.Units.smallSpacing

                    Item { Layout.fillWidth: true; implicitHeight: 1 }
                    Controls.Label {
                        objectName: "runCleanUpBlobsHeader"
                        text: i18n("Blobs")
                        font.bold: true
                        Layout.alignment: Qt.AlignRight
                    }
                    Controls.Label {
                        objectName: "runCleanUpSizeHeader"
                        text: Texts.label("size")
                        font.bold: true
                        Layout.alignment: Qt.AlignRight
                    }

                    // Three cells per row: label, blobs, size.
                    Repeater {
                        model: page.cleanUpRows.length * 3
                        delegate: Controls.Label {
                            required property int index
                            readonly property var row: page.cleanUpRows[Math.floor(index / 3)]
                            readonly property int column: index % 3
                            objectName: "runCleanUpCell"
                            textFormat: Text.PlainText
                            text: column === 0 ? row.label : (column === 1 ? row.blobs : row.size)
                            Layout.fillWidth: column === 0
                            Layout.alignment: column === 0 ? Qt.AlignLeft : Qt.AlignRight
                            elide: Text.ElideRight
                        }
                    }
                }

                LiteralMessage {
                    id: runDetailErrorMessage
                    objectName: "runDetailErrorMessage"
                    Layout.fillWidth: true
                    // A run that ended with a warning shows its cause as a warning, not as an error.
                    type: appBackend.selected_run_status_color === "neutral"
                        ? Kirigami.MessageType.Warning
                        : Kirigami.MessageType.Error
                    visible: appBackend.selected_run_error_summary !== ""
                    plainText: appBackend.selected_run_error_summary
                    actions: [
                        Kirigami.Action {
                            id: runFixAction
                            objectName: "runFixAction"
                            visible: page.canRunRecoveryAction()
                            enabled: appBackend.daemon_usable
                            // The action opens the exclude rules; adding one path is the button
                            // in the list of unreadable files.
                            text: appBackend.selected_run_error_action === "add_to_excludes"
                                ? Texts.label("open_exclude_rules")
                                : appBackend.recoveryActionLabel(appBackend.selected_run_error_action)
                            onTriggered: page.runRecoveryAction()
                        },
                        Kirigami.Action {
                            visible: appBackend.selected_run_error_raw !== ""
                            text: page.rawErrorExpanded ? Texts.label("hide_details") : Texts.label("details")
                            onTriggered: page.rawErrorExpanded = !page.rawErrorExpanded
                        },
                        Kirigami.Action {
                            objectName: "runHelpAction"
                            icon.name: "help-contents-symbolic"
                            visible: appBackend.selected_run_error_kind !== ""
                            text: Texts.label("help")
                            onTriggered: rootWindow.openHelpForErrorKind(appBackend.selected_run_error_kind)
                        }
                    ]
                }

                TabNavTextArea {
                    id: rawErrorArea
                    visible: page.rawErrorExpanded && appBackend.selected_run_error_raw !== ""
                    readOnly: true
                    font: Kirigami.Theme.fixedWidthFont
                    text: appBackend.selected_run_error_raw
                    wrapMode: TextEdit.Wrap
                    Layout.fillWidth: true

                    FocusRing {
                        target: rawErrorArea
                    }
                }

                Kirigami.Heading {
                    level: 3
                    Layout.topMargin: Kirigami.Units.largeSpacing
                    visible: page.unreadableFiles.length > 0
                    text: i18n("Unreadable Files")
                }

                // One Tab stop: the arrow keys choose a file, Enter asks to add it to the exclude
                // rules like the button of its row.
                KeyboardList {
                    objectName: "unreadableFilesList"
                    Layout.fillWidth: true
                    implicitHeight: contentHeight
                    interactive: false
                    // No row is marked until the list gets the focus.
                    currentIndex: -1
                    model: page.unreadableFiles

                    delegate: Controls.ItemDelegate {
                        id: unreadableRow
                        required property int index
                        required property string modelData
                        width: ListView.view.width
                        focusPolicy: Qt.ClickFocus
                        highlighted: ListView.isCurrentItem
                        readonly property bool shownSelected: highlighted || down
                        Accessible.name: modelData
                        // A click, or Enter (the window activates the focused control), asks to
                        // add the file to the exclude rules like the button of the row.
                        onClicked: {
                            ListView.view.currentIndex = index;
                            if (appBackend.selected_run_backup_id !== "" && appBackend.daemon_usable) page.askToExclude(modelData);
                        }

                        FocusRing {
                            target: unreadableRow
                        }

                        contentItem: RowLayout {
                            spacing: Kirigami.Units.smallSpacing

                            Controls.Label {
                                text: unreadableRow.modelData
                                textFormat: Text.PlainText
                                font: Kirigami.Theme.fixedWidthFont
                                elide: Text.ElideMiddle
                                Layout.fillWidth: true
                                color: unreadableRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                            }

                            Controls.Button {
                                objectName: "addUnreadableExcludeButton"
                                text: appBackend.recoveryActionLabel("add_to_excludes")
                                visible: appBackend.selected_run_backup_id !== ""
                                enabled: appBackend.daemon_usable
                                focusPolicy: Qt.NoFocus
                                Accessible.name: i18n("Add %1 to exclude rules", unreadableRow.modelData)
                                onClicked: page.askToExclude(unreadableRow.modelData)
                            }
                        }
                    }
                }
            }

            // Tab 1: Log
            ColumnLayout {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                spacing: Kirigami.Units.smallSpacing

                // The search field keeps a usable width: when the other controls leave it too
                // little, it takes a row of its own above them; in narrow layouts where the
                // controls exceed one row, «Open Log File» wraps cleanly onto a third row.
                GridLayout {
                    id: logToolbar
                    readonly property real searchMinimumWidth: Kirigami.Units.gridUnit * 12
                    readonly property real controlsWidth: logFilterCombo.implicitWidth
                        + copyLogButton.implicitWidth + openLogButton.implicitWidth + 3 * columnSpacing
                    readonly property bool searchOnOwnRow: width < controlsWidth + searchMinimumWidth
                    readonly property bool openLogOnOwnRow: searchOnOwnRow && width < controlsWidth
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    columns: 4
                    columnSpacing: Kirigami.Units.smallSpacing
                    rowSpacing: Kirigami.Units.smallSpacing

                    Kirigami.SearchField {
                        id: logSearchField
                        objectName: "runLogSearchField"
                        Layout.fillWidth: true
                        Layout.columnSpan: logToolbar.searchOnOwnRow ? 4 : 1
                        Layout.minimumWidth: Math.min(logToolbar.searchMinimumWidth, logToolbar.width)
                        placeholderText: i18n("Filter log lines")
                        Accessible.name: placeholderText
                        // Ctrl+F reaches it through the window (WindowShortcuts.qml), which also gives its hint.
                        focusSequences: []
                        onTextChanged: runLogsModel.setFilter(page.logLevelFilter(), text)
                        WrappedToolTip {
                            text: rootWindow.findShortcutText
                            visible: logSearchField.text.length === 0 && (logSearchField.hovered || logSearchField.activeFocus)
                                && rootWindow.findShortcutText !== ""
                        }
                    }

                    Controls.ComboBox {
                        id: logFilterCombo
                        objectName: "runLogFilterCombo"
                        model: [Texts.label("all"), i18n("Warnings only"), i18n("Errors only")]
                        Accessible.name: i18n("Filter log severity")
                        onActivated: runLogsModel.setFilter(page.logLevelFilter(), logSearchField.text)
                    }

                    Controls.Button {
                        id: copyLogButton
                        icon.name: "edit-copy-symbolic"
                        text: i18n("Copy Log")
                        Accessible.name: i18n("Copy Log")
                        onClicked: {
                            appBackend.copyToClipboard(runLogsModel.copyText());
                            rootWindow.showToast(i18n("Log copied to clipboard"));
                        }
                    }

                    Item {
                        visible: logToolbar.openLogOnOwnRow
                        Layout.columnSpan: 2
                        Layout.fillWidth: true
                    }

                    Controls.Button {
                        id: openLogButton
                        icon.name: "document-open-symbolic"
                        text: i18n("Open Log File")
                        enabled: appBackend.selected_run_log_path !== ""
                        Layout.columnSpan: logToolbar.openLogOnOwnRow ? 4 : 1
                        Layout.alignment: Qt.AlignLeft
                        Accessible.name: i18n("Open Log File")
                        onClicked: Qt.openUrlExternally("file://" + appBackend.selected_run_log_path)
                    }

                    // Takes the rest of the second row, so the search field above spans the page.
                    Item {
                        visible: logToolbar.searchOnOwnRow && !logToolbar.openLogOnOwnRow
                        Layout.fillWidth: true
                    }
                }

                Kirigami.LoadingPlaceholder {
                    objectName: "runLogLoadingPlaceholder"
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    Layout.topMargin: Kirigami.Units.largeSpacing
                    visible: page.showLoadingIndicator && !page.hasLoadedDetailOnce && runLogsListView.count === 0
                    text: Texts.label("loading")
                }

                Kirigami.PlaceholderMessage {
                    objectName: "runLogEmptyPlaceholder"
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    visible: (!page.detailLoading || page.hasLoadedDetailOnce) && runLogsListView.count === 0
                    icon.name: "text-x-generic"
                    text: i18n("No log available for this run")
                }

                // Width of the severity column: the longest severity word in bold.
                TextMetrics {
                    id: severityMetrics
                    font.bold: true
                    text: runLogsModel.longestSeverityText()
                }

                TextMetrics {
                    id: timeMetrics
                    font: Kirigami.Theme.fixedWidthFont
                    text: "00:00:00"
                }

                KeyboardList {
                    id: runLogsListView
                    objectName: "runLogsListView"
                    Layout.fillWidth: true
                    // Fills the page below the toolbar, so the page itself does not scroll and
                    // the bottom row is not hidden below its edge.
                    Layout.preferredHeight: Math.max(Kirigami.Units.gridUnit * 4,
                        page.flickable.height - page.topPadding - page.bottomPadding
                            - detailStack.y - logToolbar.height - Kirigami.Units.smallSpacing)
                    visible: count > 0
                    keyNavigationEnabled: true
                    clip: true
                    model: runLogsModel

                    onAtYEndChanged: {
                        if (page.isRunActive && !page._updatingLogs && detailTabBar.currentIndex === 1 && runLogsListView.visible) {
                            page.logAutoFollow = atYEnd;
                        }
                    }

                    onContentHeightChanged: {
                        if (page.isRunActive && page._updatingLogs && page.logAutoFollow && runLogsListView.count > 0
                                && !atYEnd && !dragging && !flicking) {
                            positionViewAtEnd();
                        }
                    }

                    onActiveFocusChanged: {
                        if (activeFocus && count > 0 && currentIndex < 0) {
                            currentIndex = 0;
                        }
                    }

                    // One row per message: time, severity (icon and word for warnings and
                    // errors) and text.
                    delegate: Controls.ItemDelegate {
                        id: logRow
                        focusPolicy: Qt.ClickFocus
                        required property int index
                        required property string lineText
                        required property string level
                        required property string timeText
                        required property string severityText
                        required property string rawLine
                        required property string accessibleText

                        readonly property bool isDarkBackground: Kirigami.ColorUtils.brightnessForColor(Kirigami.Theme.backgroundColor) === Kirigami.ColorUtils.Dark
                        readonly property bool isHighlightedOrDown: logRow.highlighted || logRow.down
                        readonly property color errorColor: isDarkBackground
                            ? Kirigami.ColorUtils.linearInterpolation(Kirigami.Theme.negativeTextColor, Kirigami.Theme.textColor, 0.6)
                            : Kirigami.Theme.negativeTextColor
                        readonly property color rowColor: logRow.isHighlightedOrDown
                            ? Kirigami.Theme.highlightedTextColor
                            : (logRow.level === "error"
                                ? logRow.errorColor
                                : (logRow.level === "warning" ? Kirigami.Theme.neutralTextColor : Kirigami.Theme.textColor))

                        width: ListView.view.width
                        leftPadding: Kirigami.Units.smallSpacing
                        rightPadding: Kirigami.Units.smallSpacing
                        topPadding: Kirigami.Units.smallSpacing / 2
                        bottomPadding: Kirigami.Units.smallSpacing / 2
                        highlighted: ListView.isCurrentItem && runLogsListView.activeFocus
                        Accessible.name: accessibleText
                        onClicked: ListView.view.currentIndex = index

                        // In expert mode the raw line of the log file shows as plain-text tooltip.
                        readonly property bool wantRawToolTip: appBackend.expert_mode && rawLine !== lineText
                            && (hovered || (ListView.isCurrentItem && runLogsListView.activeFocus))
                        onWantRawToolTipChanged: {
                            if (wantRawToolTip) {
                                rawLogTipTimer.restart();
                            } else {
                                rawLogTipTimer.stop();
                                rawLogTip.close();
                            }
                        }

                        Timer {
                            id: rawLogTipTimer
                            interval: Kirigami.Units.toolTipDelay
                            onTriggered: if (logRow.wantRawToolTip) rawLogTip.open()
                        }

                        WrappedToolTip {
                            id: rawLogTip
                            objectName: "runLogRawToolTip"
                            labelObjectName: "runLogRawToolTipLabel"
                            visible: false
                            tipFont: Kirigami.Theme.fixedWidthFont
                            maxTipWidth: Kirigami.Units.gridUnit * 28
                            text: logRow.rawLine
                        }

                        FocusRing {
                            target: logRow
                            focused: (logRow.activeFocus || logRow.visualFocus || (logRow.ListView.isCurrentItem && runLogsListView.activeFocus))
                        }

                        contentItem: RowLayout {
                            spacing: Kirigami.Units.smallSpacing

                            Controls.Label {
                                objectName: "runLogTimeLabel"
                                textFormat: Text.PlainText
                                text: logRow.timeText
                                font: Kirigami.Theme.fixedWidthFont
                                color: logRow.rowColor
                                horizontalAlignment: Text.AlignRight
                                Layout.preferredWidth: Math.ceil(timeMetrics.advanceWidth)
                                Layout.alignment: Qt.AlignTop
                            }

                            // Information rows keep the place of the icon empty, so the
                            // columns line up.
                            Kirigami.Icon {
                                objectName: "runLogSeverityIcon"
                                source: logRow.level === "error" ? "dialog-error-symbolic"
                                    : (logRow.level === "warning" ? "dialog-warning-symbolic" : "")
                                color: logRow.rowColor
                                selected: logRow.isHighlightedOrDown
                                Layout.preferredWidth: Kirigami.Units.iconSizes.small
                                Layout.preferredHeight: Kirigami.Units.iconSizes.small
                                Layout.alignment: Qt.AlignTop
                            }

                            Controls.Label {
                                objectName: "runLogSeverityLabel"
                                textFormat: Text.PlainText
                                text: logRow.severityText
                                font.bold: logRow.level !== "info"
                                color: logRow.rowColor
                                Layout.preferredWidth: severityMetrics.advanceWidth + Kirigami.Units.smallSpacing
                                Layout.alignment: Qt.AlignTop
                            }

                            Controls.Label {
                                objectName: "runLogTextLabel"
                                text: logRow.lineText
                                // File names in a snapshot are not trusted: never read them as markup.
                                textFormat: Text.PlainText
                                font: Kirigami.Theme.fixedWidthFont
                                wrapMode: Text.Wrap
                                color: logRow.rowColor
                                Layout.fillWidth: true
                            }
                        }
                    }
                }
            }

            // Tab 2: Commands
            ColumnLayout {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                spacing: Kirigami.Units.mediumSpacing

                Kirigami.LoadingPlaceholder {
                    objectName: "runCommandsLoadingPlaceholder"
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    Layout.topMargin: Kirigami.Units.largeSpacing
                    visible: page.showLoadingIndicator && page.commandsList.length === 0
                    text: Texts.label("loading")
                }

                Kirigami.PlaceholderMessage {
                    objectName: "runCommandsEmptyPlaceholder"
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    visible: !page.detailLoading && page.commandsList.length === 0
                    icon.name: "utilities-terminal"
                    text: i18n("No commands recorded for this run")
                }

                // Not a list: one card per command, each with its text to read and copy.
                Repeater {
                    model: page.commandsList

                    delegate: Kirigami.AbstractCard {
                        required property var modelData
                        objectName: "runCommandCard"
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0

                        contentItem: ColumnLayout {
                            Layout.minimumWidth: 0
                            spacing: Kirigami.Units.smallSpacing

                            TabNavTextArea {
                                id: runCmdTextArea
                                objectName: "runCommandTextArea"
                                readOnly: true
                                textFormat: TextEdit.PlainText
                                font: Kirigami.Theme.fixedWidthFont
                                text: modelData.command || ""
                                wrapMode: TextEdit.Wrap
                                Layout.fillWidth: true
                                Layout.minimumWidth: 0

                                FocusRing {
                                    target: runCmdTextArea
                                }
                            }

                            RowLayout {
                                Layout.fillWidth: true
                                Layout.minimumWidth: 0
                                Controls.Label {
                                    objectName: "runCommandMeta"
                                    text: modelData.meta || ""
                                    textFormat: Text.PlainText
                                    wrapMode: Text.Wrap
                                    opacity: 0.75
                                    Layout.fillWidth: true
                                    Layout.minimumWidth: 0
                                }
                                Controls.Button {
                                    objectName: "runCommandCopyButton"
                                    icon.name: "edit-copy-symbolic"
                                    text: Texts.label("copy")
                                    Accessible.name: i18n("Copy command")
                                    onClicked: {
                                        appBackend.copyToClipboard(modelData.command || "");
                                        rootWindow.showToast(Texts.label("command_copied"));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
