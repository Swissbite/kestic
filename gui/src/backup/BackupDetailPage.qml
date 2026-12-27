// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

ActionScrollablePage {
    id: page
    objectName: "backupDetailPage"
    title: currentData ? currentData.name : i18n("Backup")

    required property var appBackend
    required property string backupId

    // The page opens with the focus on «Back Up Now» (or what replaces it).
    readonly property var defaultFocusAction: detailBackupNowAction
    // The status of the backup, read out at the control that has the focus when the page opens.
    readonly property string focusDescription: currentData
        ? (currentData.statusText + (currentData.lastRunSummary !== "" ? " · " + currentData.lastRunSummary : ""))
        : ""
    // Shortcut of «Back Up Now» for the backup shown here.
    readonly property string backUpNowShortcut: "Ctrl+Shift+B"
    property var currentData: null
    property var nestedWarnings: []
    property var otherRepoWarnings: []
    property var lintWarnings: []
    property var snapshotPreview: ({ loading: false, totalCount: 0, rows: [] })
    property bool _snapshotPreviewLoaded: false
    readonly property bool snapshotPreviewLoaded: _snapshotPreviewLoaded
    readonly property bool snapshotPreviewLoading: Boolean(snapshotPreview && snapshotPreview.loading)
    property int detectRequest: -1

    function pauseMenuAnchor(source) {
        if (source && typeof source.mapToItem === "function" && source.visible) return source;
        var bar = page.activeActionsBar;
        return rootWindow.findActionButton(bar, backupDetailPauseAction) || bar;
    }

    function refreshFromModel() {
        var found = rootWindow.findBackupData(backupId);
        currentData = found;
        if (found) {
            nestedWarnings = rootWindow.parseJsonOr(found.nestedWarningsJson, []);
            otherRepoWarnings = rootWindow.parseJsonOr(
                GuiHelpers.sourceRepositoriesInPath(backupId, found.sourcePath, found.destinationId, found.excludesJson),
                []
            );
            lintWarnings = rootWindow.parseJsonOr(found.excludeLintJson, []);
        } else {
            nestedWarnings = [];
            otherRepoWarnings = [];
            lintWarnings = [];
        }
    }

    function readSnapshotPreview() {
        snapshotPreview = rootWindow.parseJsonOr(
            GuiHelpers.backupSnapshotPreviewJson(backupId),
            { loading: false, totalCount: 0, rows: [] }
        );
    }

    function requestSnapshotPreview() {
        _snapshotPreviewLoaded = false;
        readSnapshotPreview();
        if (backupId !== "") {
            appBackend.loadBackupSnapshotPreview(backupId);
        }
    }

    Connections {
        target: appBackend
        function onModelsUpdated() {
            page.refreshFromModel();
            if (page.backupId !== "") {
                appBackend.refreshBackupSnapshotPreviewIfChanged(page.backupId);
            }
        }
        function onBackupSnapshotPreviewUpdated(updatedBackupId) {
            if (updatedBackupId === page.backupId) {
                page.readSnapshotPreview();
                if (!page.snapshotPreview.loading) {
                    page._snapshotPreviewLoaded = true;
                }
            }
        }
    }

    onBackupIdChanged: {
        refreshFromModel();
        requestSnapshotPreview();
    }

    Component.onCompleted: {
        refreshFromModel();
        requestSnapshotPreview();
    }
    Component.onDestruction: rootWindow.forgetPendingCall(detectRequest)

    actions: [
        Kirigami.Action {
            id: detailBackupNowAction
            objectName: "detailBackupNowAction"
            icon.name: currentData && currentData.isRunning
                ? "process-stop-symbolic"
                : (currentData && currentData.hasError && currentData.errorAction === "update_stored_password"
                    ? "dialog-password-symbolic"
                    : "media-playback-start-symbolic")
            text: currentData && currentData.isRunning
                ? Texts.label("cancel")
                : (currentData && currentData.hasError && currentData.errorAction === "update_stored_password"
                    ? GuiHelpers.recoveryActionLabel("update_stored_password")
                    : Texts.label("back_up_now"))
            enabled: currentData !== null && ((currentData.isRunning && appBackend.daemon_usable)
                || (currentData.hasError && currentData.errorAction === "update_stored_password" && appBackend.blocking_kind === "")
                || (currentData.available && appBackend.blocking_kind === ""))
            // Ctrl+Shift+B starts this backup; it never cancels a run or opens the password dialog.
            shortcut: currentData && !currentData.isRunning
                && !(currentData.hasError && currentData.errorAction === "update_stored_password")
                ? page.backUpNowShortcut : ""
            tooltip: currentData && currentData.hasError && currentData.errorAction === "update_stored_password"
                ? i18n("Update saved backup password before backing up")
                : (currentData && !currentData.available
                    ? currentData.availabilityReason
                    : (appBackend.blocking_kind !== "" ? appBackend.blocking_message : i18n("Start backup now")))
            onTriggered: {
                if (!currentData) return;
                if (currentData.isRunning) {
                    appBackend.cancelRun(currentData.activeRunId);
                } else if (currentData.hasError && currentData.errorAction === "update_stored_password") {
                    rootWindow.openUpdatePasswordDialog(currentData.destinationId, currentData.destinationName);
                } else {
                    appBackend.startBackup(backupId);
                }
            }
        },
        Kirigami.Action {
            id: backupDetailPauseAction
            objectName: "backupDetailPauseAction"
            icon.name: currentData && currentData.isPaused ? "media-playback-start-symbolic" : "state-pause-symbolic"
            // The button opens a menu of durations, so it carries ▾.
            text: currentData && currentData.isPaused ? Texts.label("resume") : i18n("Pause") + "\u00a0▾"
            enabled: currentData !== null && appBackend.daemon_usable
            tooltip: currentData && currentData.isPaused ? currentData.pausedLine : i18n("Temporarily pause this backup’s schedule")
            onTriggered: function(source) {
                if (currentData && currentData.isPaused) {
                    appBackend.resumeBackup(backupId);
                } else {
                    rootWindow.popupMenuAt(backupPauseMenu, page.pauseMenuAnchor(source));
                }
            }
        },
        Kirigami.Action {
            objectName: "backupDetailBackUpAnywayAction"
            icon.name: "media-playback-start-symbolic"
            text: Texts.label("back_up_now_anyway")
            displayHint: Kirigami.DisplayHint.AlwaysHide
            visible: currentData !== null && !currentData.isRunning && currentData.hasError && currentData.errorAction === "update_stored_password"
            enabled: currentData !== null && currentData.available && !currentData.isRunning && appBackend.blocking_kind === ""
            shortcut: visible ? page.backUpNowShortcut : ""
            onTriggered: appBackend.startBackup(backupId)
        },
        Kirigami.Action {
            objectName: "backupDetailSafelyRemoveAction"
            icon.name: "media-eject-symbolic"
            text: Texts.label("safely_remove")
            visible: currentData !== null && currentData.destinationIsRemovable && currentData.destinationAvailable && !currentData.isRunning
            enabled: currentData !== null && !currentData.destinationBusy && appBackend.daemon_usable
            tooltip: Texts.label("safely_remove_this_drive")
            onTriggered: if (currentData) appBackend.ejectDestination(currentData.destinationId)
        },
        Kirigami.Action {
            objectName: "backupDetailPreviewAction"
            icon.name: "document-preview-symbolic"
            text: Texts.label("preview_what_would_be_backed_up")
            displayHint: Kirigami.DisplayHint.AlwaysHide
            enabled: currentData !== null && appBackend.daemon_usable
            onTriggered: if (currentData) rootWindow.openBackupDryRunPreviewPage(backupId, "")
        },
        Kirigami.Action {
            objectName: "backupDetailRenameAction"
            icon.name: "edit-rename-symbolic"
            text: Texts.label("rename_ellipsis")
            displayHint: Kirigami.DisplayHint.AlwaysHide
            enabled: currentData !== null && appBackend.daemon_usable
            onTriggered: if (currentData) rootWindow.openRenameBackupDialog(backupId, currentData.name)
        },
        Kirigami.Action {
            objectName: "backupDetailShowCommandAction"
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            displayHint: Kirigami.DisplayHint.AlwaysHide
            enabled: currentData !== null
            onTriggered: if (currentData) rootWindow.openShowCommandDialog(
                appBackend.getBackupTransparentCommand(backupId),
                currentData.name
            )
        },
        Kirigami.Action {
            objectName: "backupDetailRemoveAction"
            icon.name: "list-remove-symbolic"
            text: Texts.label("remove_from_kestic_ellipsis")
            displayHint: Kirigami.DisplayHint.AlwaysHide
            enabled: currentData !== null && appBackend.daemon_usable
            onTriggered: if (currentData) rootWindow.openRemoveBackupDialog(backupId, currentData.name)
        }
    ]

    Controls.Menu {
        id: backupPauseMenu
        objectName: "backupPauseMenu"

        Controls.MenuItem {
            objectName: "pauseBackup1hItem"
            text: Texts.label("pause_one_hour")
            Accessible.name: text
            onTriggered: appBackend.pauseBackup(backupId, "1h")
        }
        Controls.MenuItem {
            objectName: "pauseBackup3hItem"
            text: Texts.label("pause_three_hours")
            Accessible.name: text
            onTriggered: appBackend.pauseBackup(backupId, "3h")
        }
        Controls.MenuItem {
            objectName: "pauseBackupTomorrowItem"
            text: Texts.label("pause_until_tomorrow")
            Accessible.name: text
            onTriggered: appBackend.pauseBackup(backupId, "tomorrow")
        }
        Controls.MenuItem {
            objectName: "pauseBackupIndefiniteItem"
            text: Texts.label("pause_until_resume")
            Accessible.name: text
            onTriggered: appBackend.pauseBackup(backupId, "indefinite")
        }
    }

    ColumnLayout {
        width: parent.width
        spacing: Kirigami.Units.largeSpacing
        visible: currentData !== null

        LiteralMessage {
            objectName: "backupDetailLastActionErrorBanner"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: appBackend.last_action_error !== ""
            plainText: appBackend.last_action_error
        }

        LiteralMessage {
            objectName: "backupDetailPausedBanner"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Information
            visible: currentData !== null && currentData.isPaused
            // «Resume» stands once, in the page actions above.
            plainText: currentData ? currentData.pausedLine : ""
        }

        Kirigami.InlineMessage {
            objectName: "backupDetailMetaPendingBanner"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Information
            visible: currentData !== null && currentData.metaPending
            text: Texts.label("metadata_pending_detail")
        }

        LiteralMessage {
            objectName: "backupDetailErrorBanner"
            Layout.fillWidth: true
            type: currentData && currentData.hasError ? Kirigami.MessageType.Error : Kirigami.MessageType.Warning
            visible: currentData !== null && (currentData.hasError || currentData.errorKind !== "") && currentData.errorSummary !== ""
            plainText: currentData ? currentData.errorSummary : ""
            actions: [
                Kirigami.Action {
                    objectName: "backupErrorRecoveryAction"
                    visible: currentData !== null && currentData.errorAction !== ""
                    enabled: appBackend.daemon_usable
                    // The action opens the exclude rules, where the path is added.
                    text: !currentData ? ""
                        : currentData.errorAction === "add_to_excludes" ? Texts.label("open_exclude_rules")
                        : GuiHelpers.recoveryActionLabel(currentData.errorAction)
                    onTriggered: {
                        if (!currentData) return;
                        if (currentData.errorAction === "update_stored_password") {
                            rootWindow.openUpdatePasswordDialog(currentData.destinationId, currentData.destinationName);
                        } else if (currentData.errorAction === "add_to_excludes") {
                            rootWindow.openBackupExcludesPage(backupId);
                        } else if (currentData.errorAction === "check_restic_source") {
                            rootWindow.openSettingsWindow();
                        } else if (currentData.errorAction === "unlock_repository") {
                            rootWindow.openDestinationDetailById(currentData.destinationId);
                        } else {
                            appBackend.startBackup(backupId);
                        }
                    }
                },
                Kirigami.Action {
                    objectName: "backupHelpAction"
                    icon.name: "help-contents-symbolic"
                    visible: currentData !== null && currentData.errorKind !== ""
                    text: Texts.label("help")
                    onTriggered: if (currentData) rootWindow.openHelpForErrorKind(currentData.errorKind)
                }
            ]
        }

        LiteralMessage {
            id: nestedSourceWarningBanner
            objectName: "nestedSourceWarningBanner"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Warning
            visible: page.nestedWarnings.length > 0
            plainText: page.nestedWarnings.length > 0
                ? Texts.labelArgs("source_overlap", [page.nestedWarnings[0].other_backup_name,
                       page.nestedWarnings[0].other_source_path])
                : ""
        }

        LiteralMessage {
            id: otherRepoWarningBanner
            objectName: "otherRepoWarningBanner"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Warning
            visible: page.otherRepoWarnings.length > 0
            plainText: page.otherRepoWarnings.length > 0
                ? Texts.labelArgs("source_contains_repo", [page.otherRepoWarnings[0].destination_name])
                : ""
            actions: [
                Kirigami.Action {
                    objectName: "excludeOtherRepoAction"
                    text: Texts.label("exclude")
                    enabled: appBackend.daemon_usable
                    onTriggered: {
                        if (page.otherRepoWarnings.length === 0) return;
                        var rule = page.otherRepoWarnings[0].normalized_rule;
                        var req = appBackend.addExcludeFolderToBackup(backupId, rule, appBackend.backupRevision(backupId));
                        page.detectRequest = req;
                        rootWindow.afterDaemonCallFor(req, page, function(ok) {
                            page.detectRequest = -1;
                            if (ok) page.refreshFromModel();
                        });
                    }
                }
            ]
        }

        LiteralMessage {
            objectName: "backupDetailLintWarningBanner"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Warning
            visible: page.lintWarnings.length > 0
            plainText: {
                if (page.lintWarnings.length === 0) return "";
                var w = page.lintWarnings[0];
                if (w.kind === "missing_env_prefix") {
                    return Texts.labelArgs("exclude_lint_missing_env_prefix",
                                           [w.line_number, w.rule, w.parent_rule, w.suggested_fix]);
                }
                if (w.kind === "duplicate_rule") {
                    return Texts.labelArgs("exclude_lint_duplicate_rule",
                                           [w.line_number, w.rule, w.parent_rule]);
                }
                if (w.suggested_fix) {
                    return Texts.labelArgs("exclude_lint_ineffective_negation",
                                           [w.line_number, w.rule, w.parent_rule, w.suggested_fix]);
                }
                var sentinel = "\u001F";
                var full = Texts.labelArgs("exclude_lint_ineffective_negation",
                                           [w.line_number, w.rule, w.parent_rule, sentinel]);
                var sentinelPos = full.indexOf(sentinel);
                var sentenceEnd = sentinelPos > 0 ? full.lastIndexOf(". ", sentinelPos) : -1;
                return sentenceEnd > 0 ? full.slice(0, sentenceEnd + 1) : full.replace(sentinel, "");
            }
            actions: [
                Kirigami.Action {
                    objectName: "reviewExcludeRulesAction"
                    text: i18n("Review Exclude Rules…")
                    onTriggered: rootWindow.openBackupExcludesPage(backupId)
                }
            ]
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            RowLayout {
                id: detailStatusRow
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                Kirigami.Icon {
                    source: currentData ? currentData.statusIcon : "state-information"
                    color: rootWindow.iconColorFor(currentData ? currentData.statusColorKind : "text", page.Kirigami.Theme)
                    Layout.preferredWidth: Kirigami.Units.iconSizes.small
                    Layout.preferredHeight: Kirigami.Units.iconSizes.small
                }

                Controls.Label {
                    objectName: "backupDetailStatusLine"
                    text: page.focusDescription
                    textFormat: Text.PlainText
                    color: Kirigami.Theme.textColor
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }
            }

            // The further reasons why the backup waits, below the first one in the status line.
            Controls.Label {
                objectName: "backupDetailMorePendingReasonsLabel"
                readonly property string reasons: currentData
                    ? currentData.pendingReasonsText.split("\n")
                        .filter(function(line) { return line !== "" && line !== currentData.statusText; })
                        .join("\n")
                    : ""
                visible: currentData !== null && !currentData.isRunning && reasons !== ""
                text: reasons
                textFormat: Text.PlainText
                opacity: 0.8
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }

            Controls.Label {
                objectName: "backupDetailNextScheduledLabel"
                visible: currentData !== null && !currentData.isRunning && currentData.nextScheduledAtText !== ""
                text: currentData ? currentData.nextScheduledAtText : ""
                textFormat: Text.PlainText
                opacity: 0.75
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }

            Controls.ProgressBar {
                objectName: "backupDetailProgressBar"
                // Fusion leaves the bar 0 px high and draws nothing; 6 px is the bar of Breeze.
                Layout.minimumHeight: topInset + bottomInset + Math.round(Kirigami.Units.smallSpacing * 1.5)
                visible: currentData !== null && currentData.isRunning
                from: 0
                to: 100
                indeterminate: currentData !== null && currentData.activeScanning
                value: currentData ? currentData.activePercent : 0
                Layout.fillWidth: true
                Accessible.role: Accessible.ProgressBar
                Accessible.name: {
                    if (!currentData) {
                        return "";
                    }
                    var base = currentData.activeProgressText !== ""
                        ? currentData.activeProgressText
                        : currentData.statusText;
                    return Texts.progressName(base, base, indeterminate, Math.round(value), Texts.label("loading"));
                }
            }

            Controls.Label {
                id: backupDetailUnavailableReason
                objectName: "backupDetailUnavailableReason"
                visible: currentData !== null && !currentData.isRunning && !currentData.available
                    && currentData.availabilityReason !== ""
                    && currentData.statusIcon !== "drive-removable-media"
                text: currentData ? currentData.availabilityReason : ""
                textFormat: Text.PlainText
                opacity: 0.85
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
        }

        NavRow {
            id: viewLastRunRow
            objectName: "viewLastRunRow"
            readonly property string targetRunId: currentData
                ? (currentData.activeRunId !== "" ? currentData.activeRunId : currentData.lastRunId)
                : ""
            visible: currentData !== null && targetRunId !== ""
            effect: i18n("View last run")
            iconSource: "view-history-symbolic"
            labelText: i18n("View last run")
            onClicked: {
                if (targetRunId !== "") {
                    rootWindow.openRunDetailById(targetRunId);
                }
            }
        }

        Kirigami.Heading {
            level: 3
            Layout.topMargin: Kirigami.Units.largeSpacing
            text: Texts.label("snapshots")
        }

        RowLayout {
            id: snapshotPreviewLoadingRow
            objectName: "snapshotPreviewLoadingRow"
            visible: page.snapshotPreview.loading && page.snapshotPreview.rows.length === 0
            spacing: Kirigami.Units.smallSpacing
            Layout.fillWidth: true

            Controls.BusyIndicator {
                implicitWidth: Kirigami.Units.iconSizes.small
                implicitHeight: Kirigami.Units.iconSizes.small
                running: visible
            }

            Controls.Label {
                text: Texts.label("loading_snapshots")
                textFormat: Text.PlainText
                opacity: 0.75
                Layout.fillWidth: true
            }
        }

        Repeater {
            model: page.snapshotPreview.rows || []

            delegate: NavRow {
                required property var modelData
                required property int index
                objectName: "snapshotPreviewRow" + index
                effect: i18n("Browse snapshot")
                iconSource: "document-revert-symbolic"
                labelText: modelData.label
                onClicked: {
                    rootWindow.openBackupSnapshotBrowser(page.backupId, modelData);
                }
            }
        }

        NavRow {
            id: showSnapshotsButton
            objectName: "showSnapshotsButton"
            readonly property string showLabel: page.snapshotPreview.totalCount > 0
                ? i18np("Show %1 snapshot", "Show all %1 snapshots", page.snapshotPreview.totalCount)
                : i18n("Show all snapshots")
            effect: showLabel
            iconSource: "view-list-details-symbolic"
            labelText: showLabel
            onClicked: {
                rootWindow.openRestoreSnapshots(backupId);
            }
        }

        Kirigami.Heading {
            level: 3
            Layout.topMargin: Kirigami.Units.largeSpacing
            text: Texts.label("settings")
        }

        NavRow {
            id: editSourceRow
            objectName: "editSourceRow"
            effect: i18n("Edit source folder")
            iconSource: currentData && currentData.sourceKind === "drive" ? "drive-harddisk-symbolic" : "folder-symbolic"
            labelText: currentData
                ? i18n("Source: %1 (%2)", currentData.sourcePath, currentData.sourceKindLabel)
                : Texts.label("source")
            onClicked: {
                rootWindow.nextTriggerItem = editSourceRow;
                rootWindow.openBackupSourcePage(backupId);
            }
        }

        NavRow {
            id: editExcludesRow
            objectName: "editExcludesRow"
            effect: i18n("Edit exclude rules")
            iconSource: "filter-symbolic"
            labelText: currentData
                ? i18n("Exclude rules: %1", currentData.excludeSummary)
                : i18n("Exclude rules")
            onClicked: {
                rootWindow.nextTriggerItem = editExcludesRow;
                rootWindow.openBackupExcludesPage(backupId);
            }
        }

        NavRow {
            id: editRetentionRow
            objectName: "editRetentionRow"
            effect: i18n("Edit retention")
            iconSource: "chronometer-symbolic"
            labelText: currentData
                ? i18n("Retention: %1", currentData.retentionSummary)
                : Texts.label("retention")
            onClicked: {
                rootWindow.nextTriggerItem = editRetentionRow;
                rootWindow.openBackupRetentionPage(backupId);
            }
        }

        NavRow {
            id: editScheduleRow
            objectName: "editScheduleRow"
            effect: i18n("Edit schedule")
            iconSource: "view-calendar-symbolic"
            labelText: currentData
                ? i18n("Schedule: %1", currentData.scheduleSummary)
                : Texts.label("schedule")
            onClicked: {
                rootWindow.nextTriggerItem = editScheduleRow;
                rootWindow.openBackupSchedulePage(backupId);
            }
        }

        NavRow {
            id: editConditionsRow
            objectName: "editConditionsRow"
            effect: i18n("Edit run conditions")
            iconSource: "configure-symbolic"
            labelText: currentData
                ? i18n("Run conditions: %1", currentData.conditionsSummary)
                : Texts.label("run_conditions")
            onClicked: {
                rootWindow.nextTriggerItem = editConditionsRow;
                rootWindow.openBackupConditionsPage(backupId);
            }
        }

        NavRow {
            id: editDestinationRow
            objectName: "editDestinationRow"
            effect: i18n("Assign destination")
            iconSource: "network-server-symbolic"
            labelText: Texts.labelArgs("destination_colon", [currentData ? currentData.destinationName : ""])
            onClicked: {
                rootWindow.nextTriggerItem = editDestinationRow;
                rootWindow.openBackupReassignPage(backupId);
            }
        }

        NavRow {
            id: viewFullConfigRow
            objectName: "viewFullConfigRow"
            effect: i18n("View full configuration")
            iconSource: "document-properties-symbolic"
            labelText: i18n("View full configuration")
            onClicked: {
                rootWindow.nextTriggerItem = viewFullConfigRow;
                rootWindow.openBackupFullConfigPage(backupId);
            }
        }
    }
}
