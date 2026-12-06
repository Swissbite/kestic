// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

WizardPage {
    id: page
    objectName: "newBackupWizard"
    title: wizardTitle
    hasInput: hasAnyDestInput
    // Once the destination is saved, its stages are done: the kit shown there was activated.
    canGoBack: stepIndex > 0 && createdDestId === ""
    discardObjectName: "discardBackupDialog"
    discardTitle: i18n("Discard backup setup?")
    onBackClicked: stepIndex -= 1
    onLockedButtonClicked: {
        if (currentStage === "dest_details") {
            backupDestDetailsForm.focusFirstRefusedField();
        }
    }

    required property var appBackend
    required property var destinationsModel

    property string wizardTitle: Texts.label("new_backup")
    property bool integratedDestFlow: false

    // Linear stage progression:
    // - Existing destinations: source -> choose_dest -> summary (3 steps)
    // - Onboarding / no destinations yet: source -> dest_type -> dest_details -> dest_security -> summary (5 steps)
    readonly property var stages: {
        if (!integratedDestFlow) {
            return ["source", "choose_dest", "summary"];
        }
        return ["source", "dest_type", "dest_details", "dest_security", "summary"];
    }
    property int stepIndex: 0
    readonly property int displayStep: stepIndex + 1
    shownStep: displayStep
    readonly property int totalSteps: stages.length
    readonly property string currentStage: stages[Math.min(stepIndex, stages.length - 1)]

    // Backup state
    property string sourcePath: appBackend.homeDir()
    property string selectedDestId: ""
    onSelectedDestIdChanged: refreshSourceMetadata()
    property string selectedDestName: ""
    property string backupName: ""
    property string excludesText: ""
    property var onboardingExcludes: null
    property bool nameManuallyEdited: false
    property string saveErrorText: ""
    property string detectedSourceKind: "folder"
    property string detectedDriveLabel: ""
    property var nestedWarnings: []
    property var otherRepoWarnings: []

    // Background draft dry-run size estimate on Summary.
    property string draftPreviewId: ""
    property int draftDryRunStartRequest: 0
    property int draftDryRunPollRequest: 0
    property string draftDryRunState: ""
    property double draftDryRunBytes: 0
    property int draftDryRunFiles: 0

    function effectiveExcludesObj() {
        var lines = excludesText.trim() === "" ? [] : excludesText.split("\n");
        if (onboardingExcludes) {
            return {
                folders: onboardingExcludes.folders || [],
                lines: lines,
                exclude_caches: !!onboardingExcludes.exclude_caches,
                exclude_trash: !!onboardingExcludes.exclude_trash,
                exclude_larger_than: onboardingExcludes.exclude_larger_than || null,
                ignore_case: !!onboardingExcludes.ignore_case,
                exclude_if_present: onboardingExcludes.exclude_if_present || [],
                one_file_system: !!onboardingExcludes.one_file_system
            };
        }
        return { lines: lines };
    }

    function startSummaryDryRun() {
        if (!sourceValid || appBackend.blocking_kind !== "") return;
        cancelSummaryDryRun();
        draftDryRunState = "running";
        draftDryRunBytes = 0;
        draftDryRunFiles = 0;
        var localDest = (integratedDestFlow && (destDraft.typeCard === "folder" || destDraft.typeCard === "drive"))
            ? destDraft.location.trim()
            : "";
        draftDryRunStartRequest = appBackend.startDraftBackupDryRun(
            sourcePath.trim(),
            JSON.stringify(effectiveExcludesObj()),
            localDest
        );
    }

    function cancelSummaryDryRun() {
        draftPollTimer.stop();
        if (draftDryRunStartRequest !== 0) {
            appBackend.forgetDaemonCall(draftDryRunStartRequest);
            draftDryRunStartRequest = 0;
        }
        if (draftPreviewId !== "") {
            appBackend.cancelBackupDryRun(draftPreviewId);
            draftPreviewId = "";
        }
        draftDryRunPollRequest = 0;
    }

    Timer {
        id: draftPollTimer
        interval: 150
        repeat: true
        onTriggered: {
            if (page.draftPreviewId === "") {
                stop();
                return;
            }
            if (page.draftDryRunPollRequest === 0) {
                page.draftDryRunPollRequest = appBackend.pollBackupDryRun(page.draftPreviewId);
            }
        }
    }

    Connections {
        target: appBackend
        function onDaemonCallDone(request, ok, result) {
            if (request === page.draftDryRunStartRequest) {
                page.draftDryRunStartRequest = 0;
                if (ok && result !== "") {
                    if (page.currentStage !== "summary") {
                        appBackend.cancelBackupDryRun(result);
                    } else {
                        page.draftPreviewId = result;
                        draftPollTimer.start();
                    }
                } else {
                    page.draftDryRunState = "error";
                }
            } else if (request === page.draftDryRunPollRequest) {
                page.draftDryRunPollRequest = 0;
                var st = ok ? page.rootWindow.parseJsonOr(result, null) : null;
                if (!st) {
                    page.draftDryRunState = "error";
                    draftPollTimer.stop();
                    return;
                }
                if (st.state === "done" && st.result) {
                    page.draftDryRunState = "done";
                    page.draftDryRunBytes = st.result.total_bytes || 0;
                    page.draftDryRunFiles = st.result.total_files || 0;
                    page.draftPreviewId = "";
                    draftPollTimer.stop();
                } else if (st.state === "error" || st.state === "cancelled") {
                    page.draftDryRunState = st.state;
                    page.draftPreviewId = "";
                    draftPollTimer.stop();
                }
            }
        }
    }

    function refreshSourceMetadata() {
        var trimmed = sourcePath.trim();
        if (trimmed === "") {
            detectedSourceKind = "folder";
            detectedDriveLabel = "";
            nestedWarnings = [];
            otherRepoWarnings = [];
            detectAnswer.pending = 0;
            nestedAnswer.pending = 0;
            return;
        }
        detectAnswer.track(appBackend.detectSource(trimmed));
        var ownDest = integratedDestFlow ? "" : selectedDestId;
        var excludesJson = JSON.stringify({
            lines: excludesText === "" ? [] : excludesText.split("\n")
        });
        otherRepoWarnings = rootWindow.parseJsonOr(
            appBackend.sourceRepositoriesInPath("", trimmed, ownDest, excludesJson),
            []
        );
        if (!integratedDestFlow && selectedDestId !== "") {
            nestedAnswer.track(appBackend.checkNestedSources("", trimmed, selectedDestId));
        } else {
            nestedAnswer.pending = 0;
            nestedWarnings = [];
        }
    }

    // What the daemon finds at the path asked for last: the kind of source and the backups
    // whose sources nest with it.
    DaemonAnswer {
        id: detectAnswer
        backend: page.appBackend
        onAnswered: function(ok, result) {
            var det = ok ? page.rootWindow.parseJsonOr(result, null) : null;
            if (!det) return;
            page.detectedSourceKind = det.kind || "folder";
            page.detectedDriveLabel = det.drive_label || "";
        }
    }

    DaemonAnswer {
        id: nestedAnswer
        backend: page.appBackend
        onAnswered: function(ok, result) {
            page.nestedWarnings = page.rootWindow.parseJsonOr(result, []);
        }
    }

    // Integrated destination creation state (used when integratedDestFlow === true)
    property string createdDestId: ""

    // The recovery passphrase of the new destination, made once when the kit stage is first
    // reached, so the kit the user stored is the one that gets activated.
    property string passphrase: ""
    // The kit was offered to the daemon once; a second save only adds the backup.
    property bool kitActivationDone: false
    // `not_active` or `possibly_not_active` when the kit could not be activated.
    property string kitOutcome: ""
    property string kitOutcomeDetail: ""
    // Both are saved, but the kit is not active: the wizard waits for «Close».
    property bool finished: false
    locked: submitting || finished

    readonly property bool kitReady: kitActivationDone || (passphrase !== "" && backupKitSheet.kitText !== "" && backupKitSheet.stored)

    onCurrentStageChanged: {
        if (currentStage === "dest_security") {
            cancelSummaryDryRun();
            if (passphrase === "") {
                passphrase = appBackend.newRecoveryPassphrase();
            }
            backupKitSheet.kitText = passphrase === "" ? "" : appBackend.recoveryKitText(destDraft.fieldsJson(), passphrase);
        } else if (currentStage === "summary") {
            startSummaryDryRun();
        } else {
            cancelSummaryDryRun();
            // A changed address or type makes another kit: it has to be confirmed again.
            backupKitSheet.stored = false;
        }
    }

    // A kit file saved for the previous source may lie in the new one: that passphrase is
    // dropped, and the kit stage shows a new kit that has to be saved and confirmed again.
    onSourcePathChanged: {
        if (passphrase === "" || kitActivationDone) return;
        passphrase = "";
        backupKitSheet.kitText = "";
        backupKitSheet.stored = false;
    }

    // Read by the offscreen smoke.
    readonly property alias draft: destDraft

    DestinationDraft {
        id: destDraft
        appBackend: page.appBackend
    }

    readonly property bool destDetailsValid: destDraft.detailsValid && (destDraft.setupMode !== "connect" || (destDraft.repoPassword.length > 0 && destDraft.repoPasswordAccepted))
    readonly property bool sourceValid: sourcePath.trim().length > 0
    readonly property bool destValid: selectedDestId.length > 0
    readonly property bool hasAnyDestInput: integratedDestFlow && destDraft.hasAnyInput

    readonly property bool summaryValid: {
        if (backupName.trim().length === 0 || !sourceValid) return false;
        if (integratedDestFlow) {
            return destDetailsValid && destDraft.connectionAccepted && destDraft.passwordsMatch && kitReady;
        }
        return destValid;
    }

    readonly property bool canAdvance: {
        switch (currentStage) {
        case "source":
            return sourceValid;
        case "choose_dest":
            return destValid;
        case "dest_type":
            return typeChooser.choiceValid;
        case "dest_details":
            return destDetailsValid && destDraft.connectionAccepted;
        case "dest_security":
            return destDraft.passwordsMatch && kitReady && appBackend.blocking_kind === "";
        default:
            return summaryValid && appBackend.blocking_kind === "";
        }
    }

    function deriveDefaultName(path) {
        var trimmed = path.replace(/\/+$/, "");
        var idx = trimmed.lastIndexOf("/");
        var base = idx >= 0 ? trimmed.slice(idx + 1) : trimmed;
        return base.length > 0 ? base : i18n("Personal folder");
    }

    function preselectFirstDestinationIfNeeded() {
        var firstId = destinationsModel.idAt(0);
        if (firstId !== "" && selectedDestId === "") {
            selectedDestId = firstId;
            selectedDestName = destinationsModel.rowMap(firstId).name || "";
        }
    }

    // A save is on its way to the daemon; the finish buttons wait for it.
    property bool submitting: false

    // Saves the destination (integrated flow) and the backup, one after the other once the
    // daemon has answered, then starts the backup when asked to.
    function submitBackup(startImmediately) {
        if (!summaryValid || submitting) return;
        saveErrorText = "";
        submitting = true;
        if (integratedDestFlow && createdDestId === "") {
            var request = appBackend.addDestination(
                destDraft.fieldsJson(),
                destDraft.setupMode,
                destDraft.repoPassword,
                destDraft.backendSecretsJson()
            );
            rootWindow.afterDaemonCall(request, function(ok, newDestId) {
                if (!ok || newDestId === "") {
                    saveErrorText = appBackend.last_action_error;
                    submitting = false;
                    return;
                }
                createdDestId = newDestId;
                activateKit(startImmediately);
            });
            return;
        }
        if (integratedDestFlow && !kitActivationDone) {
            activateKit(startImmediately);
            return;
        }
        addBackupTo(startImmediately);
    }

    // The destination is saved; the kit the user confirmed becomes its recovery key. The backup
    // is added whatever the outcome; a kit that is not active is reported before the wizard
    // closes.
    function activateKit(startImmediately) {
        var request = appBackend.activateRecoveryKit(createdDestId, passphrase, "");
        rootWindow.afterDaemonCall(request, function(ok, outcome) {
            kitActivationDone = true;
            if (!ok || outcome !== "active") {
                kitOutcomeDetail = appBackend.last_action_error;
                kitOutcome = ok ? outcome : "possibly_not_active";
            }
            passphrase = "";
            backupKitSheet.kitText = "";
            addBackupTo(startImmediately);
        });
    }

    function addBackupTo(startImmediately) {
        var targetDestId = selectedDestId;
        if (integratedDestFlow) {
            targetDestId = createdDestId;
            selectedDestId = createdDestId;
            selectedDestName = destDraft.name.trim();
        }
        var request = integratedDestFlow
            ? appBackend.addBackupWithExcludes(
                backupName.trim(),
                sourcePath.trim(),
                targetDestId,
                JSON.stringify(effectiveExcludesObj())
            )
            : appBackend.addBackup(
                backupName.trim(),
                sourcePath.trim(),
                targetDestId,
                excludesText
            );
        rootWindow.afterDaemonCall(request, function(ok, createdId) {
            submitting = false;
            if (ok && createdId !== "") {
                rootWindow.showToast(i18n("Backup saved"));
                if (kitOutcome === "") {
                    rootWindow.closeWizardLayer();
                } else {
                    finished = true;
                }
                if (startImmediately) {
                    appBackend.startBackup(createdId);
                }
            } else {
                saveErrorText = appBackend.last_action_error;
            }
        });
    }

    Component.onCompleted: {
        backupName = deriveDefaultName(sourcePath);
        if (integratedDestFlow) {
            onboardingExcludes = rootWindow.parseJsonOr(appBackend.onboardingDefaultExcludesJson(), null);
        }
        preselectFirstDestinationIfNeeded();
    }

    Component.onDestruction: cancelSummaryDryRun()

    Connections {
        target: appBackend
        function onModelsUpdated() {
            page.preselectFirstDestinationIfNeeded();
        }
    }

    // Opens a new folder dialog at the source folder, else in the home folder; a dialog of its
    // own each time, as a dialog that was open once ignores a new `currentFolder`.
    function chooseSourceFolder() {
        sourcePickDialog.createObject(page, {
            currentFolder: appBackend.folderDialogStart(page.sourcePath)
        }).open();
    }

    Component {
        id: sourcePickDialog

        FolderDialog {
            objectName: "wizBackupSourceDialog"
            title: Texts.label("choose_source_folder_title")
            onAccepted: {
                var local = selectedFolder.toString().replace(/^file:\/\//, "");
                if (local.length > 0) {
                    page.sourcePath = local;
                    if (!page.nameManuallyEdited) {
                        page.backupName = page.deriveDefaultName(local);
                    }
                }
                destroy();
            }
            onRejected: destroy()
        }
    }

    ColumnLayout {
        width: parent.width

        ColumnLayout {
            Layout.fillWidth: true
            Layout.maximumWidth: Kirigami.Units.gridUnit * 44
            Layout.alignment: Qt.AlignHCenter
            spacing: Kirigami.Units.largeSpacing

            WizardProgress {
                step: page.displayStep
                totalSteps: page.totalSteps
                labelObjectName: "wizBackupStepLabel"
            }

            // Stage: Source
            ColumnLayout {
                visible: page.currentStage === "source"
                Layout.fillWidth: true
                spacing: Kirigami.Units.mediumSpacing

                Kirigami.Heading {
                    level: 2
                    text: i18n("What should be backed up?")
                }

                Kirigami.FormLayout {
                    Layout.fillWidth: true

                    RowLayout {
                        Kirigami.FormData.label: i18n("Source folder*:")
                        Layout.fillWidth: true

                        Controls.TextField {
                            objectName: "wizBackupSourceField"
                            text: page.sourcePath
                            onTextChanged: {
                                page.sourcePath = text;
                                if (!page.nameManuallyEdited) {
                                    page.backupName = page.deriveDefaultName(text);
                                }
                                page.refreshSourceMetadata();
                            }
                            Accessible.name: Texts.label("source_folder_path")
                            Layout.fillWidth: true
                        }

                        Controls.Button {
                            text: i18n("Choose Other Folder…")
                            icon.name: "folder-open-symbolic"
                            objectName: "wizBackupChooseSourceButton"
                            Accessible.description: Texts.label("choose_source_folder")
                            onClicked: page.chooseSourceFolder()
                        }
                    }
                }

                Kirigami.InlineMessage {
                    id: wizDriveDetectedBanner
                    objectName: "wizDriveDetectedBanner"
                    Layout.fillWidth: true
                    type: Kirigami.MessageType.Information
                    visible: page.detectedSourceKind === "drive"
                    text: page.detectedDriveLabel !== ""
                        ? i18n("External drive ‘%1’ detected — backed up only when plugged in.", page.detectedDriveLabel)
                        : i18n("External drive detected — backed up only when plugged in.")
                }

                Kirigami.InlineMessage {
                    id: wizOtherRepoWarningBanner
                    objectName: "wizOtherRepoWarningBanner"
                    Layout.fillWidth: true
                    type: Kirigami.MessageType.Warning
                    visible: page.otherRepoWarnings.length > 0
                    text: page.otherRepoWarnings.length > 0
                        ? Texts.labelArgs("source_contains_repo", [page.otherRepoWarnings[0].destination_name])
                        : ""
                    actions: [
                        Kirigami.Action {
                            objectName: "wizExcludeOtherRepoAction"
                            text: Texts.label("exclude")
                            onTriggered: {
                                if (page.otherRepoWarnings.length === 0) return;
                                var rule = page.otherRepoWarnings[0].expert_line;
                                var lines = page.excludesText === "" ? [] : page.excludesText.split("\n");
                                if (lines.indexOf(rule) === -1) {
                                    lines.push(rule);
                                    page.excludesText = lines.join("\n");
                                }
                                page.refreshSourceMetadata();
                            }
                        }
                    ]
                }
            }

            // Stage: Choose existing destination (when destinations already exist)
            ColumnLayout {
                visible: page.currentStage === "choose_dest"
                Layout.fillWidth: true
                spacing: Kirigami.Units.mediumSpacing

                Kirigami.Heading {
                    level: 2
                    text: i18n("Where should the backup be stored?")
                }

                KeyboardList {
                    objectName: "wizBackupDestList"
                    Layout.fillWidth: true
                    Layout.preferredHeight: Math.max(contentHeight, Kirigami.Units.gridUnit * 8)
                    model: destinationsModel
                    spacing: Kirigami.Units.smallSpacing
                    keyNavigationEnabled: true

                    onActiveFocusChanged: {
                        if (activeFocus && count > 0 && currentIndex < 0) {
                            currentIndex = Math.max(0, destinationsModel.rowOf(page.selectedDestId));
                        }
                    }

                    delegate: Controls.ItemDelegate {
                        id: destRow
                        focusPolicy: Qt.ClickFocus
                        objectName: "wizBackupDestItem"
                        required property int index
                        required property string destinationId
                        required property string name
                        required property string kindLabel
                        required property string statusText
                        required property string statusIcon

                        width: ListView.view.width
                        highlighted: page.selectedDestId === destinationId
                        Accessible.name: name

                        onClicked: {
                            ListView.view.currentIndex = index;
                            page.selectedDestId = destinationId;
                            page.selectedDestName = name;
                            page.refreshSourceMetadata();
                        }

                        FocusRing {
                            target: destRow
                        }

                        contentItem: RowLayout {
                            spacing: Kirigami.Units.mediumSpacing
                            Kirigami.Icon {
                                source: destRow.statusIcon
                                Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                                Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                            }
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 2
                                Controls.Label {
                                    text: destRow.name
                                    font.bold: true
                                    Layout.fillWidth: true
                                }
                                Controls.Label {
                                    text: destRow.kindLabel + " · " + destRow.statusText
                                    opacity: 0.75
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
                    onClicked: rootWindow.openAddDestinationWizard(function(newId, newName) {
                        page.selectedDestId = newId;
                        page.selectedDestName = newName;
                    })
                }
            }

            DestinationTypeChooser {
                id: typeChooser
                visible: page.currentStage === "dest_type"
                Layout.fillWidth: true
                draft: destDraft
                namePrefix: "wizBackupDest"
            }

            DestinationDetailsForm {
                id: backupDestDetailsForm
                visible: page.currentStage === "dest_details"
                Layout.fillWidth: true
                draft: destDraft
                namePrefix: "wizBackupDest"
            }

            ColumnLayout {
                visible: page.currentStage === "dest_security"
                Layout.fillWidth: true
                spacing: Kirigami.Units.largeSpacing

                DestinationPasswordForm {
                    visible: destDraft.setupMode === "init"
                    Layout.fillWidth: true
                    draft: destDraft
                    namePrefix: "wizBackupDest"
                }

                RecoveryKitSheet {
                    id: backupKitSheet
                    Layout.fillWidth: true
                    appBackend: page.appBackend
                    namePrefix: "wizBackupDest"
                    chosenSource: page.sourcePath
                }
            }

            // Stage: Summary & Excludes
            ColumnLayout {
                visible: page.currentStage === "summary"
                Layout.fillWidth: true
                spacing: Kirigami.Units.mediumSpacing

                Kirigami.Heading {
                    level: 2
                    text: Texts.label("summary")
                }

                KitOutcomeMessage {
                    Layout.fillWidth: true
                    outcome: page.kitOutcome
                    detail: page.kitOutcomeDetail
                    namePrefix: "wizBackupDest"
                }

                // The destination and its active kit are saved, only the backup is not: saving
                // again adds just the backup.
                Kirigami.InlineMessage {
                    objectName: "wizBackupDestSavedNote"
                    Layout.fillWidth: true
                    type: Kirigami.MessageType.Information
                    visible: page.createdDestId !== "" && page.kitActivationDone && page.kitOutcome === ""
                        && page.saveErrorText !== ""
                    text: i18n("The destination is saved and its recovery kit is active. Only the backup is not saved yet; saving again adds it.")
                }

                Kirigami.InlineMessage {
                    Layout.fillWidth: true
                    type: Kirigami.MessageType.Error
                    visible: page.saveErrorText !== "" || appBackend.last_action_error !== ""
                    text: page.saveErrorText !== "" ? page.saveErrorText : appBackend.last_action_error
                }

                Kirigami.InlineMessage {
                    id: wizNestedSourceWarningBanner
                    objectName: "wizNestedSourceWarningBanner"
                    Layout.fillWidth: true
                    type: Kirigami.MessageType.Warning
                    visible: page.nestedWarnings.length > 0
                    text: page.nestedWarnings.length > 0
                        ? i18n("This source overlaps with backup ‘%1’ (%2) on the same destination. You can still create the backup, but check the exclude rules.",
                               page.nestedWarnings[0].other_backup_name,
                               page.nestedWarnings[0].other_source_path)
                        : ""
                }

                Kirigami.FormLayout {
                    Layout.fillWidth: true

                    Controls.TextField {
                        id: wizBackupNameField
                        objectName: "wizBackupNameField"
                        Kirigami.FormData.label: Texts.label("required_name_label")
                        text: page.backupName
                        onTextEdited: {
                            page.nameManuallyEdited = true;
                            page.backupName = text;
                        }
                        Accessible.name: i18n("Backup name")
                    }

                    Controls.Label {
                        Kirigami.FormData.label: Texts.label("source_label")
                        text: page.sourcePath
                        wrapMode: Text.WordWrap
                    }

                    Controls.Label {
                        Kirigami.FormData.label: i18n("Destination:")
                        text: page.integratedDestFlow ? destDraft.name.trim() : page.selectedDestName
                    }

                    Controls.Label {
                        Layout.fillWidth: true
                        Kirigami.FormData.label: i18n("Defaults:")
                        text: page.integratedDestFlow
                            ? i18n("Daily at 12:00 · Standard retention (7 daily, 4 weekly, 12 monthly) · This file system only · Cache, Trash and Downloads excluded")
                            : i18n("Daily at 12:00 (AC power & network) · Standard retention (7 daily, 4 weekly, 12 monthly)")
                        wrapMode: Text.WordWrap
                    }

                    Controls.Label {
                        objectName: "wizBackupEstimateLabel"
                        Layout.fillWidth: true
                        Kirigami.FormData.label: i18n("Estimated size:")
                        visible: page.draftDryRunState !== ""
                        text: {
                            if (page.draftDryRunState === "running") {
                                return i18n("Calculating backup size…");
                            }
                            if (page.draftDryRunState === "done") {
                                return i18np("%2 (%1 file)", "%2 (%1 files)",
                                    page.draftDryRunFiles,
                                    page.appBackend.formatBytes(page.draftDryRunBytes));
                            }
                            return i18n("Size estimate unavailable");
                        }
                        wrapMode: Text.WordWrap
                    }

                    Controls.ScrollView {
                        Kirigami.FormData.label: i18n("Exclude rules:")
                        Layout.fillWidth: true
                        Layout.preferredHeight: Kirigami.Units.gridUnit * 7

                        TabNavTextArea {
                            id: wizBackupExcludesArea
                            objectName: "wizBackupExcludesArea"
                            font: Kirigami.Theme.fixedWidthFont
                            text: page.excludesText
                            onTextChanged: page.excludesText = text
                            placeholderText: "*.tmp\n.cache"
                            Accessible.name: Texts.label("exclude_rules_syntax")

                            FocusRing {
                                target: wizBackupExcludesArea
                            }
                        }
                    }
                }
            }
        }
    }

    footerButtons: [
        Controls.Button {
            objectName: "wizBackupNextButton"
            visible: page.currentStage !== "summary"
            text: Texts.label("next")
            highlighted: true
            enabled: page.canAdvance
            Accessible.name: Texts.label("next")
            onClicked: page.stepIndex += 1
        },
        Controls.Button {
            objectName: "wizBackupSaveLaterButton"
            visible: page.currentStage === "summary" && !page.finished
            text: i18n("Save, Back Up Later")
            enabled: page.canAdvance && !page.submitting
            Accessible.name: i18n("Save, Back Up Later")
            onClicked: page.submitBackup(false)
        },
        Controls.Button {
            objectName: "wizBackupStartNowButton"
            visible: page.currentStage === "summary" && !page.finished
            icon.name: "media-playback-start-symbolic"
            text: Texts.label("back_up_now")
            highlighted: true
            enabled: page.canAdvance && !page.submitting
            Accessible.name: i18n("Save and Back Up Now")
            onClicked: page.submitBackup(true)
        },
        Controls.Button {
            objectName: "wizBackupCloseButton"
            visible: page.finished
            text: Texts.label("close")
            highlighted: true
            Accessible.name: text
            onClicked: page.rootWindow.closeWizardLayer()
        }
    ]
}
