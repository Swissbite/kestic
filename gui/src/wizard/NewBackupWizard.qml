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
    property string sourcePath: GuiHelpers.homeDir()
    property string selectedDestId: ""
    onSelectedDestIdChanged: refreshSourceMetadata()
    property string selectedDestName: ""
    property string backupName: ""
    property string excludesText: ""
    property var onboardingExcludes: null
    property bool oneFileSystem: true
    property var draftDryRunMounts: []
    property bool nameManuallyEdited: false
    property string saveErrorText: ""
    property string detectedSourceKind: "folder"
    property string detectedDriveLabel: ""
    property var nestedWarnings: []
    property var otherRepoWarnings: []
    readonly property bool metadataLoading: detectAnswer.waiting || nestedAnswer.waiting || mountsAnswer.waiting

    // Background draft dry-run size estimate on Summary.
    property string draftPreviewId: ""
    property int draftDryRunStartRequest: 0
    property int draftDryRunPollRequest: 0
    property string draftDryRunState: ""
    property double draftDryRunBytes: 0
    property int draftDryRunFiles: 0

    function effectiveExcludesObj() {
        var lines = excludesText.trim() === "" ? [] : excludesText.replace(/\r\n?/g, "\n").split("\n");
        if (onboardingExcludes) {
            return {
                folders: onboardingExcludes.folders || [],
                lines: lines,
                exclude_caches: !!onboardingExcludes.exclude_caches,
                exclude_trash: !!onboardingExcludes.exclude_trash,
                exclude_larger_than: onboardingExcludes.exclude_larger_than || null,
                ignore_case: !!onboardingExcludes.ignore_case,
                exclude_if_present: onboardingExcludes.exclude_if_present || [],
                one_file_system: page.oneFileSystem
            };
        }
        return { lines: lines, one_file_system: page.oneFileSystem };
    }

    property var wizardMounts: []
    property string excludedMounts: ""

    function updateExcludedMounts() {
        excludedMounts = excludedMountsText();
    }

    function refreshMounts() {
        var trimmed = sourcePath.trim();
        wizardMounts = [];
        if (trimmed === "") {
            mountsAnswer.pending = 0;
            return;
        }
        mountsAnswer.track(appBackend.mountsBelowSource(trimmed, page.oneFileSystem));
    }

    onSourcePathChanged: {
        updateExcludedMounts();
        if (passphrase === "" || kitActivationDone) return;
        passphrase = "";
        backupKitSheet.kitText = "";
        backupKitSheet.stored = false;
    }
    onOneFileSystemChanged: {
        updateExcludedMounts();
        refreshMounts();
    }
    onWizardMountsChanged: updateExcludedMounts()
    onDraftDryRunStateChanged: updateExcludedMounts()
    onDraftDryRunMountsChanged: updateExcludedMounts()

    function excludedMountsText() {
        var mounts = (draftDryRunState === "done") ? draftDryRunMounts : wizardMounts;
        if (!page.oneFileSystem || !mounts || mounts.length === 0) return "";
        var excluded = [];
        for (var i = 0; i < mounts.length; ++i) {
            var m = mounts[i];
            if (m && !m.will_be_backed_up && m.mount_point) {
                excluded.push(GuiHelpers.shortenHomePath(m.mount_point));
            }
        }
        return excluded.join(", ");
    }

    function startSummaryDryRun() {
        if (!sourceValid || appBackend.blocking_kind !== "") return;
        cancelSummaryDryRun();
        draftDryRunState = "running";
        draftDryRunBytes = 0;
        draftDryRunFiles = 0;
        draftDryRunMounts = [];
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
            rootWindow.forgetPendingCall(draftDryRunStartRequest);
            draftDryRunStartRequest = 0;
        }
        if (draftPreviewId !== "") {
            appBackend.cancelBackupDryRun(draftPreviewId);
            draftPreviewId = "";
        }
        draftDryRunPollRequest = 0;
        draftDryRunState = "";
        draftDryRunBytes = 0;
        draftDryRunFiles = 0;
        draftDryRunMounts = [];
    }

    property int wizardActionRequest: -1
    Component.onDestruction: {
        cancelSummaryDryRun();
        wizExcludeFolderPickerDialog.close();
        rootWindow.forgetPendingCall(wizardActionRequest);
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
                    page.draftDryRunMounts = st.result.mounts || [];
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
            wizardMounts = [];
            detectAnswer.pending = 0;
            nestedAnswer.pending = 0;
            mountsAnswer.pending = 0;
            return;
        }
        detectAnswer.track(appBackend.detectSource(trimmed));
        refreshMounts();
        var ownDest = integratedDestFlow ? "" : selectedDestId;
        var excludesJson = JSON.stringify(effectiveExcludesObj());
        otherRepoWarnings = rootWindow.parseJsonOr(
            GuiHelpers.sourceRepositoriesInPath("", trimmed, ownDest, excludesJson),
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

    DaemonAnswer {
        id: mountsAnswer
        backend: page.appBackend
        onAnswered: function(ok, result) {
            page.wizardMounts = ok ? page.rootWindow.parseJsonOr(result, []) : [];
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
    // Both are saved, but the kit is not active, or the closing running screen is shown:
    // the wizard waits for its closing button.
    property bool finished: false
    property bool closingRunningScreen: false
    property string closingNextBackupText: ""
    property int excludesRevision: 0
    locked: submitting || finished

    function currentStepName() {
        switch (currentStage) {
        case "source": return Texts.label("source");
        case "choose_dest": return Texts.label("destination");
        case "dest_type": return Texts.label("destination_type");
        case "dest_details": return Texts.label("destination_details");
        case "dest_security":
            return destDraft.setupMode === "connect"
                ? Texts.label("recovery_kit")
                : Texts.label("password_and_recovery_kit");
        default: return Texts.label("summary");
        }
    }

    function summaryExcludesText() {
        if (excludesRevision < 0) return "";
        if (!onboardingExcludes) {
            return Texts.label("none");
        }
        var items = [];
        var hasCache = false;
        var folders = onboardingExcludes.folders || [];
        for (var i = 0; i < folders.length; ++i) {
            var f = folders[i];
            if (f === "$HOME/.cache" || f.endsWith("/.cache")) {
                hasCache = true;
            } else {
                var trimmed = f.replace(/\/+$/, "");
                var idx = trimmed.lastIndexOf("/");
                items.push(idx >= 0 ? trimmed.slice(idx + 1) : trimmed);
            }
        }
        if (onboardingExcludes.exclude_trash) {
            items.push(i18n("Trash"));
        }
        if (hasCache || onboardingExcludes.exclude_caches) {
            items.push(i18n("Cache"));
        }
        if (items.length === 0) {
            return Texts.label("none");
        }
        return items.join(" · ");
    }

    function addExcludedFolder(folderPath) {
        addExcludedFolders([folderPath]);
    }

    function addExcludedFolders(paths) {
        if (!paths || paths.length === 0) return;
        var base = onboardingExcludes ? Object.assign({}, onboardingExcludes) : { folders: [], lines: [], exclude_caches: true, exclude_trash: true, one_file_system: true };
        var existing = base.folders ? base.folders.slice() : [];
        var merged = page.rootWindow.parseJsonOr(
            GuiHelpers.mergeExcludeFolders(JSON.stringify(existing), JSON.stringify(paths)),
            null
        );
        if (merged && JSON.stringify(merged) !== JSON.stringify(existing)) {
            base.folders = merged;
            onboardingExcludes = base;
            excludesRevision += 1;
        }
    }

    function addExcludedFolderUrl(urlString) {
        var res = page.rootWindow.parseJsonOr(
            GuiHelpers.localFolderFromUrl(urlString),
            null
        );
        if (res && res.path && res.path.length > 0) {
            page.addExcludedFolder(res.path);
        }
    }

    function removeExcludedFolder(index) {
        if (!onboardingExcludes || !onboardingExcludes.folders) return;
        var base = Object.assign({}, onboardingExcludes);
        var folders = base.folders.slice();
        folders.splice(index, 1);
        base.folders = folders;
        onboardingExcludes = base;
        excludesRevision += 1;
    }

    readonly property bool kitReady: kitActivationDone || (passphrase !== "" && backupKitSheet.kitText !== "" && backupKitSheet.stored)

    onCurrentStageChanged: {
        if (currentStage !== "summary") {
            wizExcludeFolderPickerDialog.close();
        }
        if (currentStage === "dest_security") {
            cancelSummaryDryRun();
            if (passphrase === "") {
                passphrase = appBackend.newRecoveryPassphrase();
            }
            backupKitSheet.kitText = passphrase === "" ? "" : GuiHelpers.recoveryKitText(destDraft.fieldsJson(), passphrase);
        } else if (currentStage === "summary") {
            refreshMounts();
            startSummaryDryRun();
        } else {
            cancelSummaryDryRun();
            // A changed address or type makes another kit: it has to be confirmed again.
            backupKitSheet.stored = false;
        }
    }

    // Read by the offscreen smoke.
    readonly property alias draft: destDraft

    DestinationDraft {
        id: destDraft
        appBackend: page.appBackend
        onAdvanceRequested: {
            if (page.currentStage === "dest_details") {
                page.stepIndex += 1;
            }
        }
    }

    readonly property bool destDetailsFieldsValid: destDraft.detailsValid && (destDraft.setupMode !== "connect" || (destDraft.repoPassword.length > 0 && destDraft.repoPasswordAccepted))
    readonly property bool destDetailsValid: destDetailsFieldsValid && destDraft.connectionAccepted
    readonly property bool sourceValid: sourcePath.trim().length > 0
    readonly property bool destValid: selectedDestId.length > 0
    readonly property bool hasAnyDestInput: integratedDestFlow && destDraft.hasAnyInput

    readonly property bool summaryValid: {
        if (backupName.trim().length === 0 || !sourceValid) return false;
        if (integratedDestFlow) {
            return destDetailsValid && destDraft.passwordsMatch && kitReady;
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
            return destDetailsFieldsValid && !destDraft.testing && !destDraft.lastTestFailed && (destDraft.testNote === "" || destDraft.testNoteConfirmed) && appBackend.blocking_kind === "";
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
    property bool submittingStartImmediately: false

    // Saves the destination (integrated flow) and the backup, one after the other once the
    // daemon has answered, then starts the backup when asked to.
    function submitBackup(startImmediately) {
        if (!summaryValid || submitting) return;
        saveErrorText = "";
        submittingStartImmediately = startImmediately;
        submitting = true;
        if (integratedDestFlow && createdDestId === "") {
            var request = appBackend.addDestination(
                destDraft.fieldsJson(),
                destDraft.setupMode,
                destDraft.repoPassword,
                destDraft.backendSecretsJson()
            );
            wizardActionRequest = request;
            rootWindow.afterDaemonCallFor(request, page, function(ok, newDestId) {
                wizardActionRequest = -1;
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
        var request = appBackend.activateRecoveryKit(createdDestId, passphrase, "", false);
        wizardActionRequest = request;
        rootWindow.afterDaemonCallFor(request, page, function(ok, outcome) {
            wizardActionRequest = -1;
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
        var request = appBackend.addBackupWithExcludes(
            backupName.trim(),
            sourcePath.trim(),
            targetDestId,
            JSON.stringify(effectiveExcludesObj())
        );
        wizardActionRequest = request;
        rootWindow.afterDaemonCallFor(request, page, function(ok, createdId) {
            wizardActionRequest = -1;
            submitting = false;
            if (ok && createdId !== "") {
                rootWindow.showToast(i18n("Backup saved"));
                if (startImmediately) {
                    appBackend.startBackup(createdId);
                    if (integratedDestFlow && kitOutcome === "") {
                        closingNextBackupText = GuiHelpers.onboardingNextBackupText(createdId);
                        closingRunningScreen = true;
                        finished = true;
                    } else if (kitOutcome === "") {
                        rootWindow.closeWizardLayer();
                    } else {
                        finished = true;
                    }
                } else if (kitOutcome === "") {
                    rootWindow.closeWizardLayer();
                } else {
                    finished = true;
                }
            } else {
                saveErrorText = appBackend.last_action_error;
            }
        });
    }

    Component.onCompleted: {
        backupName = deriveDefaultName(sourcePath);
        if (integratedDestFlow) {
            onboardingExcludes = rootWindow.parseJsonOr(GuiHelpers.onboardingDefaultExcludesJson(), null);
            oneFileSystem = onboardingExcludes ? !!onboardingExcludes.one_file_system : true;
        } else {
            oneFileSystem = true;
        }
        preselectFirstDestinationIfNeeded();
        refreshSourceMetadata();
        updateExcludedMounts();
    }

    Connections {
        target: appBackend
        function onBlocking_kindChanged() {
            if (page.currentStage === "summary" && page.appBackend.blocking_kind === "" && page.draftDryRunState === "") {
                page.startSummaryDryRun();
            }
        }
        function onModelsUpdated() {
            page.preselectFirstDestinationIfNeeded();
        }
    }

    // Opens a new folder dialog at the source folder, else in the home folder; a dialog of its
    // own each time, as a dialog that was open once ignores a new `currentFolder`.
    function chooseSourceFolder() {
        sourcePickDialog.createObject(page, {
            currentFolder: GuiHelpers.folderDialogStart(page.sourcePath)
        }).open();
    }

    Component {
        id: sourcePickDialog

        FolderDialog {
            objectName: "wizBackupSourceDialog"
            title: Texts.label("choose_source_folder_title")
            onAccepted: {
                var reply = page.rootWindow.parseJsonOr(
                    GuiHelpers.localFolderFromUrl(selectedFolder.toString()),
                    null
                );
                if (reply && reply.path && reply.path.length > 0) {
                    page.sourcePath = reply.path;
                    if (!page.nameManuallyEdited) {
                        page.backupName = page.deriveDefaultName(reply.path);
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
                stepName: page.currentStepName()
                labelObjectName: "wizBackupStepLabel"
            }

            OnboardingResticBanner {
                id: wizResticBanner
                appBackend: page.appBackend
                inlineObjectName: "wizResticBanner"
                downloadActionObjectName: "wizDownloadResticAction"
                visible: (page.currentStage === "dest_type" || page.currentStage === "dest_details" || page.currentStage === "summary")
                    && ((!page.appBackend.restic_valid && page.appBackend.daemon_reachable)
                        || page.appBackend.restic_install_state === "running"
                        || page.appBackend.restic_install_state === "error")
            }

            // Stage: Source
            ColumnLayout {
                visible: page.currentStage === "source"
                Layout.fillWidth: true
                spacing: Kirigami.Units.mediumSpacing

                Kirigami.Heading {
                    level: 2
                    text: i18n("What should be backed up?")
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }

                Kirigami.FormLayout {
                    id: sourceForm
                    Layout.fillWidth: true
                    wideMode: !page.rootWindow.narrowMode
                    Component.onCompleted: {
                        if (children.length > 0) {
                            children[0].anchors.horizontalCenter = undefined;
                            children[0].anchors.left = sourceForm.left;
                            children[0].anchors.right = sourceForm.right;
                        }
                    }

                    Item {
                        Kirigami.FormData.label: i18n("Source folder*:")
                        implicitWidth: 0
                        implicitHeight: wizSourceRow.implicitHeight
                        Layout.fillWidth: true

                        GridLayout {
                            id: wizSourceRow
                            anchors.left: parent.left
                            anchors.right: parent.right
                            columns: page.rootWindow.narrowMode ? 1 : 2
                            columnSpacing: Kirigami.Units.smallSpacing
                            rowSpacing: Kirigami.Units.smallSpacing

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
                                Layout.minimumWidth: 0
                            }

                            Controls.Button {
                                text: i18n("Choose Other Folder…")
                                icon.name: "folder-open-symbolic"
                                objectName: "wizBackupChooseSourceButton"
                                Accessible.name: text
                                Accessible.description: Texts.label("choose_source_folder")
                                onClicked: page.chooseSourceFolder()
                            }
                        }
                    }
                }

                LiteralMessage {
                    id: wizDriveDetectedBanner
                    objectName: "wizDriveDetectedBanner"
                    Layout.fillWidth: true
                    type: Kirigami.MessageType.Information
                    visible: page.detectedSourceKind === "drive"
                    plainText: page.detectedDriveLabel !== ""
                        ? i18n("External drive ‘%1’ detected — backed up only when plugged in.", page.detectedDriveLabel)
                        : i18n("External drive detected — backed up only when plugged in.")
                }

                LiteralMessage {
                    id: wizOtherRepoWarningBanner
                    objectName: "wizOtherRepoWarningBanner"
                    Layout.fillWidth: true
                    type: Kirigami.MessageType.Warning
                    visible: page.otherRepoWarnings.length > 0
                    plainText: page.otherRepoWarnings.length > 0
                        ? Texts.labelArgs("source_contains_repo", [page.otherRepoWarnings[0].destination_name])
                        : ""
                    actions: [
                        Kirigami.Action {
                            objectName: "wizExcludeOtherRepoAction"
                            text: Texts.label("exclude")
                            onTriggered: {
                                if (page.otherRepoWarnings.length === 0) return;
                                var rule = page.otherRepoWarnings[0].expert_line;
                                if (page.integratedDestFlow && !page.appBackend.expert_mode) {
                                    page.addExcludedFolder(rule);
                                } else {
                                    var lines = page.excludesText === "" ? [] : page.excludesText.split("\n");
                                    if (lines.indexOf(rule) === -1) {
                                        lines.push(rule);
                                        page.excludesText = lines.join("\n");
                                    }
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
                        required property string statusColorKind
                        required property bool readOnly

                        width: ListView.view.width
                        enabled: !readOnly
                        opacity: enabled ? 1.0 : 0.6
                        highlighted: page.selectedDestId === destinationId
                        readonly property bool shownSelected: highlighted || down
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
                                color: destRow.shownSelected
                                    ? Kirigami.Theme.highlightedTextColor
                                    : rootWindow.iconColorFor(destRow.statusColorKind, page.Kirigami.Theme)
                                selected: destRow.shownSelected
                                Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                                Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                            }
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: Kirigami.Units.smallSpacing / 2
                                Controls.Label {
                                    text: destRow.name
                                    textFormat: Text.PlainText
                                    font.bold: true
                                    color: destRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                                    Layout.fillWidth: true
                                }
                                Controls.Label {
                                    text: destRow.kindLabel + " · " + destRow.statusText
                                    textFormat: Text.PlainText
                                    opacity: destRow.shownSelected ? 1.0 : 0.75
                                    color: destRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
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
                visible: page.currentStage === "summary" && !page.closingRunningScreen
                Layout.fillWidth: true
                spacing: Kirigami.Units.mediumSpacing

                Kirigami.Heading {
                    level: 2
                    text: Texts.label("summary")
                }

                RowLayout {
                    objectName: "wizBackupSubmittingRow"
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing
                    visible: page.submitting

                    Controls.BusyIndicator {
                        objectName: "wizBackupSubmittingIndicator"
                        running: parent.visible
                        Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                        Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                        Accessible.name: wizBackupSubmittingLabel.text
                    }

                    Controls.Label {
                        id: wizBackupSubmittingLabel
                        objectName: "wizBackupSubmittingLabel"
                        Layout.fillWidth: true
                        wrapMode: Text.WordWrap
                        textFormat: Text.PlainText
                        text: {
                            if (page.integratedDestFlow && !page.kitActivationDone) {
                                return page.submittingStartImmediately
                                    ? i18n("Creating destination and starting backup…")
                                    : i18n("Creating destination and saving backup…");
                            }
                            return page.submittingStartImmediately
                                ? i18n("Saving and starting backup…")
                                : i18n("Saving backup…");
                        }
                        Accessible.name: text
                    }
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

                LiteralMessage {
                    Layout.fillWidth: true
                    type: Kirigami.MessageType.Error
                    visible: page.saveErrorText !== "" || appBackend.last_action_error !== ""
                    plainText: page.saveErrorText !== "" ? page.saveErrorText : appBackend.last_action_error
                }

                LiteralMessage {
                    id: wizNestedSourceWarningBanner
                    objectName: "wizNestedSourceWarningBanner"
                    Layout.fillWidth: true
                    type: Kirigami.MessageType.Warning
                    visible: page.nestedWarnings.length > 0
                    plainText: page.nestedWarnings.length > 0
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
                        enabled: !page.locked
                        text: page.backupName
                        onTextEdited: {
                            page.nameManuallyEdited = true;
                            page.backupName = text;
                        }
                        Accessible.name: i18n("Backup name")
                    }

                    Item {
                        implicitWidth: 0
                        Layout.fillWidth: true
                        implicitHeight: wizSummarySourceLabel.implicitHeight
                        Kirigami.FormData.label: Texts.label("source_label")

                        Controls.Label {
                            id: wizSummarySourceLabel
                            anchors.left: parent.left
                            anchors.right: parent.right
                            text: page.sourcePath
                            textFormat: Text.PlainText
                            wrapMode: Text.WordWrap
                        }
                    }

                    Item {
                        implicitWidth: 0
                        Layout.fillWidth: true
                        implicitHeight: wizSummaryDestLabel.implicitHeight
                        Kirigami.FormData.label: i18n("Destination:")

                        Controls.Label {
                            id: wizSummaryDestLabel
                            anchors.left: parent.left
                            anchors.right: parent.right
                            text: page.integratedDestFlow ? destDraft.name.trim() : page.selectedDestName
                            textFormat: Text.PlainText
                            wrapMode: Text.WordWrap
                        }
                    }

                    Item {
                        implicitWidth: 0
                        Layout.fillWidth: true
                        implicitHeight: wizSummaryDefaultsLabel.implicitHeight
                        Kirigami.FormData.label: i18n("Defaults:")

                        Controls.Label {
                            id: wizSummaryDefaultsLabel
                            anchors.left: parent.left
                            anchors.right: parent.right
                            text: page.integratedDestFlow
                                ? (page.oneFileSystem
                                    ? i18n("Daily at 12:00 · Standard retention (7 daily, 4 weekly, 12 monthly) · This file system only · Cache, Trash and Downloads excluded")
                                    : i18n("Daily at 12:00 · Standard retention (7 daily, 4 weekly, 12 monthly) · Cache, Trash and Downloads excluded"))
                                : i18n("Daily at 12:00 (AC power & network) · Standard retention (7 daily, 4 weekly, 12 monthly)")
                            wrapMode: Text.WordWrap
                        }
                    }

                    Item {
                        implicitWidth: 0
                        Layout.fillWidth: true
                        implicitHeight: wizBackupEstimateInner.implicitHeight
                        Kirigami.FormData.label: i18n("Estimated size:")
                        visible: page.draftDryRunState !== ""

                        Controls.Label {
                            id: wizBackupEstimateInner
                            objectName: "wizBackupEstimateLabel"
                            anchors.left: parent.left
                            anchors.right: parent.right
                            textFormat: Text.PlainText
                            text: {
                                if (page.draftDryRunState === "running") {
                                    return i18n("Calculating backup size…");
                                }
                                if (page.draftDryRunState === "done") {
                                    return i18np("%2 (%1 file)", "%2 (%1 files)",
                                        page.draftDryRunFiles,
                                        GuiHelpers.formatBytes(page.draftDryRunBytes));
                                }
                                return i18n("Size estimate unavailable");
                            }
                            wrapMode: Text.WordWrap
                        }
                    }

                    RowLayout {
                        objectName: "wizSummaryExcludesRow"
                        Kirigami.FormData.label: i18n("Not backed up:")
                        Layout.fillWidth: true
                        visible: page.integratedDestFlow
                        spacing: Kirigami.Units.smallSpacing

                        Controls.Label {
                            objectName: "wizSummaryExcludesLabel"
                            text: page.summaryExcludesText()
                            textFormat: Text.PlainText
                            wrapMode: Text.WordWrap
                            Layout.fillWidth: true
                        }

                        Controls.Button {
                            objectName: "wizSummaryExcludesChangeButton"
                            text: i18n("Change…")
                            enabled: !page.locked
                            Accessible.name: text
                            onClicked: excludeFoldersDialog.open()
                        }
                    }

                    Controls.CheckBox {
                        id: wizOneFileSystemCheck
                        objectName: "wizOneFileSystemCheck"
                        Kirigami.FormData.label: i18n("File system:")
                        enabled: !page.locked
                        text: Texts.label("only_this_file_system")
                        checked: page.oneFileSystem
                        Accessible.name: Texts.label("only_this_file_system")
                        onToggled: {
                            page.oneFileSystem = checked;
                            if (page.onboardingExcludes) {
                                var base = Object.assign({}, page.onboardingExcludes);
                                base.one_file_system = checked;
                                page.onboardingExcludes = base;
                            }
                            if (page.currentStage === "summary") {
                                page.startSummaryDryRun();
                            }
                        }
                    }

                    Item {
                        implicitWidth: 0
                        Layout.fillWidth: true
                        implicitHeight: wizSummaryMountsLabel.implicitHeight
                        Kirigami.FormData.label: i18n("Other file systems:")
                        visible: page.excludedMounts !== ""

                        Controls.Label {
                            id: wizSummaryMountsLabel
                            objectName: "wizSummaryMountsLabel"
                            anchors.left: parent.left
                            anchors.right: parent.right
                            visible: page.excludedMounts !== ""
                            text: i18n("Not backed up: %1", page.excludedMounts)
                            textFormat: Text.PlainText
                            wrapMode: Text.WordWrap
                        }
                    }

                    Controls.ScrollView {
                        Kirigami.FormData.label: i18n("Exclude rules:")
                        visible: !page.integratedDestFlow || page.appBackend.expert_mode
                        Layout.fillWidth: true
                        Layout.preferredHeight: Kirigami.Units.gridUnit * 7

                        TabNavTextArea {
                            id: wizBackupExcludesArea
                            objectName: "wizBackupExcludesArea"
                            enabled: !page.locked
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

                Controls.Label {
                    objectName: "wizSummaryResticDisabledReason"
                    visible: page.appBackend.blocking_kind !== ""
                    text: page.appBackend.onboarding_restic_message !== ""
                        ? page.appBackend.onboarding_restic_message
                        : page.appBackend.blocking_message
                    textFormat: Text.PlainText
                    opacity: 0.75
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }
            }

            // Closing screen after «Back up now» at the end of onboarding
            ColumnLayout {
                objectName: "wizClosingRunningScreen"
                visible: page.closingRunningScreen
                Layout.fillWidth: true
                spacing: Kirigami.Units.mediumSpacing

                Kirigami.Heading {
                    objectName: "wizClosingRunningHeading"
                    level: 2
                    text: i18n("First Backup Is Running")
                }

                Controls.Label {
                    objectName: "wizClosingNextBackupLabel"
                    visible: page.closingNextBackupText !== ""
                    textFormat: Text.PlainText
                    text: page.closingNextBackupText
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }
            }
        }
    }

    Kirigami.Dialog {
        id: excludeFoldersDialog
        objectName: "wizExcludeFoldersDialog"
        title: Texts.label("exclude_rules")
        standardButtons: Kirigami.Dialog.Close
        onClosed: {
            wizExcludeFolderPickerDialog.close();
            if (page.currentStage === "summary") {
                page.startSummaryDryRun();
            }
        }

        ColumnLayout {
            spacing: Kirigami.Units.mediumSpacing
            Layout.preferredWidth: Kirigami.Units.gridUnit * 24

            KeyboardList {
                id: wizExcludeFoldersList
                objectName: "wizExcludeFoldersList"
                Layout.fillWidth: true
                Layout.preferredHeight: Kirigami.Units.gridUnit * 8
                model: page.excludesRevision >= 0 && page.onboardingExcludes && page.onboardingExcludes.folders ? page.onboardingExcludes.folders : []
                delegate: Controls.ItemDelegate {
                    id: excludeFolderRow
                    width: ListView.view.width
                    focusPolicy: Qt.ClickFocus
                    text: modelData
                    highlighted: ListView.isCurrentItem
                    readonly property bool shownSelected: highlighted || down
                    Accessible.name: modelData
                    onClicked: ListView.view.currentIndex = index
                    contentItem: Controls.Label {
                        text: modelData
                        textFormat: Text.PlainText
                        elide: Text.ElideMiddle
                        color: excludeFolderRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                    }
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                Controls.Button {
                    id: wizExcludeAddFolderButton
                    objectName: "wizExcludeAddFolderButton"
                    icon.name: "folder-new-symbolic"
                    text: Texts.label("add_folder_ellipsis")
                    Accessible.name: text
                    onClicked: {
                        var existing = page.onboardingExcludes && page.onboardingExcludes.folders
                            ? page.onboardingExcludes.folders
                            : [];
                        wizExcludeFolderPickerDialog.openPicker(page.sourcePath, existing);
                    }
                }

                Controls.Button {
                    objectName: "wizExcludeRemoveSelectedButton"
                    icon.name: "list-remove-symbolic"
                    text: Texts.label("remove")
                    enabled: wizExcludeFoldersList.currentIndex >= 0 && wizExcludeFoldersList.currentIndex < wizExcludeFoldersList.count
                    Accessible.name: text
                    onClicked: page.removeExcludedFolder(wizExcludeFoldersList.currentIndex)
                }
            }
        }
    }

    ExcludeFolderPickerDialog {
        id: wizExcludeFolderPickerDialog
        objectName: "wizExcludeFolderPickerDialog"
        rootWindow: page.rootWindow
        appBackend: page.appBackend
        returnFocusTarget: wizExcludeAddFolderButton
        onFoldersSelected: function(rules) {
            page.addExcludedFolders(rules);
        }
    }

    footerButtons: [
        Controls.Button {
            objectName: "wizBackupShowCommandButton"
            visible: page.currentStage === "summary" && !page.finished
            enabled: !page.submitting
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            Accessible.name: text
            onClicked: rootWindow.openShowCommandDialog(
                GuiHelpers.getWizardCommandText(
                    page.integratedDestFlow
                        ? (destDraft.setupMode === "connect"
                            ? "cat_config,snapshots,key_add,backup,forget_plan,forget_snapshots"
                            : "init,key_add,backup,forget_plan,forget_snapshots")
                        : "backup,forget_plan,forget_snapshots",
                    page.integratedDestFlow ? page.createdDestId : page.selectedDestId,
                    page.integratedDestFlow ? destDraft.fieldsJson() : "",
                    JSON.stringify({
                        name: page.backupName,
                        sourcePath: page.sourcePath,
                        excludesInput: page.integratedDestFlow ? JSON.stringify(page.effectiveExcludesObj()) : page.excludesText,
                        excludesIsJson: page.integratedDestFlow,
                        oneFileSystem: page.oneFileSystem
                    })
                ),
                page.backupName.trim()
            )
        },
        Controls.Button {
            objectName: "wizBackupNextButton"
            visible: page.currentStage !== "summary"
            text: Texts.label("next")
            highlighted: true
            enabled: page.canAdvance
            Accessible.name: Texts.label("next")
            onClicked: {
                if (page.currentStage === "dest_details" && !destDraft.connectionAccepted) {
                    destDraft.runConnectionTestAndAdvance();
                } else {
                    page.stepIndex += 1;
                }
            }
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
            text: page.closingRunningScreen ? i18n("Go to Overview") : Texts.label("close")
            highlighted: true
            Accessible.name: text
            onClicked: {
                if (page.closingRunningScreen) {
                    page.rootWindow.activeTab = 0;
                }
                page.rootWindow.closeWizardLayer();
            }
        }
    ]
}
