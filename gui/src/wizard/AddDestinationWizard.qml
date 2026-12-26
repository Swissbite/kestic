// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

WizardPage {
    id: page
    objectName: "addDestinationWizard"
    title: i18n("Add Destination")
    hasInput: destDraft.hasAnyInput
    canGoBack: step > 1 && step !== summaryStep && createdId === ""
    locked: submitting || kitOutcome !== "" || step === summaryStep || createdId !== ""
    discardTitle: i18n("Discard new destination?")
    discardObjectName: "discardDestDialog"
    onBackClicked: step -= 1
    onLockedButtonClicked: {
        if (step === 2) {
            detailsForm.focusFirstRefusedField();
        }
    }
    shownStep: step

    required property var appBackend
    property var destinationCreatedCallback: null
    property string routeAfterConnect: ""
    property bool readOnlyConnect: false
    property bool usedRecoveryConnect: false

    property int step: 1
    // `setupMode` is set by `Main.qml`, `destName` by the offscreen smoke.
    property alias destName: destDraft.name
    property alias setupMode: destDraft.setupMode

    // The kit step saves the destination: after the password of a new repository, or right
    // after the details of a connected one. A connected repository then shows what it holds.
    readonly property bool connectMode: destDraft.setupMode === "connect"
    readonly property int totalSteps: 4
    readonly property int kitStep: connectMode ? 3 : 4
    readonly property int summaryStep: connectMode ? 4 : -1
    readonly property bool isFinalStep: step === kitStep
    readonly property bool detailsFieldsReady: destDraft.detailsValid && (destDraft.setupMode !== "connect" || (destDraft.repoPassword.length > 0 && destDraft.repoPasswordAccepted))
    readonly property bool detailsReady: detailsFieldsReady && destDraft.connectionAccepted
    readonly property bool canAdvance: {
        if (step === 1) return typeChooser.choiceValid;
        if (step === 2) return detailsFieldsReady && !destDraft.testing && !destDraft.lastTestFailed && (destDraft.testNote === "" || destDraft.testNoteConfirmed) && appBackend.blocking_kind === "";
        if (step < kitStep) return destDraft.detailsValid && destDraft.passwordsMatch && appBackend.blocking_kind === "";
        return detailsReady && (destDraft.setupMode === "connect" || destDraft.passwordsMatch) && passphrase !== "" && kitSheet.kitText !== "" && kitSheet.stored && appBackend.blocking_kind === "";
    }

    function currentStepName() {
        if (step === 1) return Texts.label("destination_type");
        if (step === 2) return Texts.label("destination_details");
        if (step === summaryStep) return Texts.label("summary");
        if (step === kitStep) return Texts.label("recovery_kit");
        return Texts.label("backup_password");
    }

    // The recovery passphrase, made once when the kit step is first reached and kept while the
    // wizard is open, so the kit the user stored is the one that gets activated.
    property string passphrase: ""
    // The kit text for the current fields; read by the offscreen smoke.
    readonly property alias kitText: kitSheet.kitText
    // After saving: `not_active` or `possibly_not_active` when the kit could not be activated.
    property string kitOutcome: ""
    property string kitOutcomeDetail: ""
    property string createdId: ""
    // What the connected repository holds (`SummaryView` in `gui/src/adopt.rs`); null while
    // it is asked for.
    property var summary: null
    property int summaryRequest: -1
    property int actionRequest: -1
    // Why the destination could not be saved, shown on the kit step.
    property string saveError: ""

    onStepChanged: {
        if (step === kitStep) {
            if (passphrase === "") {
                passphrase = appBackend.newRecoveryPassphrase();
            }
            kitSheet.kitText = passphrase === "" ? "" : GuiHelpers.recoveryKitText(destDraft.fieldsJson(), passphrase);
        } else {
            // A changed address or type makes another kit: it has to be confirmed again.
            kitSheet.stored = false;
            saveError = "";
        }
    }

    // Fields of an edited connection to add as a new destination (`DestinationDraft.prefillData()`).
    property var prefill: null
    // Read by the offscreen smoke.
    readonly property alias draft: destDraft

    DestinationDraft {
        id: destDraft
        appBackend: page.appBackend
        onAdvanceRequested: {
            if (page.step === 2) {
                if (page.connectMode) {
                    page.connectExistingDestination(true);
                } else {
                    page.step += 1;
                }
            }
        }
    }

    Component.onCompleted: {
        if (prefill) {
            destDraft.loadPrefill(prefill);
            step = 2;
        } else if (destDraft.setupMode === "connect") {
            destDraft.forcedConnectMode = true;
        }
    }

    // The destination is on its way to the daemon; finishing waits for it.
    property bool submitting: false
    function scrollBusyIntoView() {
        if (!page.submitting || !page.flickable) return;
        page.flickable.contentY = Math.max(0, page.flickable.contentHeight - page.flickable.height);
    }
    onSubmittingChanged: if (submitting) scrollBusyIntoView()
    Connections {
        target: page.flickable
        function onContentHeightChanged() {
            if (page.submitting) page.scrollBusyIntoView();
        }
    }

    function connectExistingDestination(advanceAfterConnect) {
        if (submitting) return;
        submitting = true;
        saveError = "";
        var request = appBackend.connectDestination(
            destDraft.fieldsJson(),
            destDraft.repoPassword,
            destDraft.backendSecretsJson(),
            destDraft.asRecoveryPassphrase
        );
        actionRequest = request;
        rootWindow.afterDaemonCallFor(request, page, function(ok, result) {
            actionRequest = -1;
            if (!ok) {
                submitting = false;
                saveError = appBackend.last_action_error;
                destDraft.showError(saveError, true);
                return;
            }
            var res = {};
            try {
                res = JSON.parse(result);
            } catch (e) {
                res = {};
            }
            createdId = res.destination_id || "";
            readOnlyConnect = !!res.read_only;
            usedRecoveryConnect = !!res.used_recovery_passphrase;
            if (readOnlyConnect || usedRecoveryConnect) {
                submitting = false;
                passphrase = "";
                kitSheet.kitText = "";
                rootWindow.showToast(Texts.label("destination_saved"));
                step = summaryStep;
                loadSummary();
                if (!readOnlyConnect && res.old_daily_key && res.removal_token) {
                    oldDailyKeyDialog.openOffer(createdId, res.old_daily_key, res.keys || [], res.removal_token);
                }
            } else if (advanceAfterConnect) {
                submitting = false;
                step = kitStep;
            } else {
                activateKit();
            }
        });
    }

    function finishWizard() {
        if (!canAdvance || submitting) return;
        if (connectMode) {
            if (createdId === "") {
                connectExistingDestination(false);
            } else {
                submitting = true;
                saveError = "";
                activateKit();
            }
            return;
        }
        submitting = true;
        saveError = "";
        var request = appBackend.addDestination(
            destDraft.fieldsJson(),
            destDraft.setupMode,
            destDraft.repoPassword,
            destDraft.backendSecretsJson()
        );
        actionRequest = request;
        rootWindow.afterDaemonCallFor(request, page, function(ok, id) {
            actionRequest = -1;
            if (ok && id !== "") {
                createdId = id;
                activateKit();
            } else {
                submitting = false;
                saveError = appBackend.last_action_error;
                destDraft.showError(saveError, true);
            }
        });
    }

    // The destination is saved; the kit the user confirmed becomes its recovery key.
    function activateKit() {
        var request = appBackend.activateRecoveryKit(createdId, passphrase, "", false);
        actionRequest = request;
        rootWindow.afterDaemonCallFor(request, page, function(ok, outcome) {
            actionRequest = -1;
            submitting = false;
            if (ok && outcome === "active") {
                rootWindow.showToast(Texts.label("destination_saved"));
                if (connectMode) {
                    passphrase = "";
                    kitSheet.kitText = "";
                    step = summaryStep;
                    loadSummary();
                } else {
                    closeWizard();
                }
            } else {
                // The shown passphrase is not relied on any more.
                passphrase = "";
                kitSheet.kitText = "";
                kitOutcomeDetail = appBackend.last_action_error;
                kitOutcome = ok ? outcome : "possibly_not_active";
                // The destination is saved either way: a connected repository still shows
                // what it holds, below the outcome of the kit.
                if (connectMode) {
                    step = summaryStep;
                    loadSummary();
                }
            }
        });
    }

    function loadSummary() {
        var request = appBackend.repositorySummaryJson(createdId);
        summaryRequest = request;
        rootWindow.afterDaemonCallFor(request, page, function(ok, result) {
            if (request !== page.summaryRequest) return;
            page.summaryRequest = -1;
            page.summary = JSON.parse(result);
        });
    }

    // Answers that arrive after the wizard closed go nowhere.
    Component.onDestruction: {
        rootWindow.forgetPendingCall(summaryRequest);
        rootWindow.forgetPendingCall(actionRequest);
    }

    function closeWizard() {
        passphrase = "";
        kitSheet.kitText = "";
        var route = routeAfterConnect;
        var hasOther = summary && summary.hasOtherHostBackups;
        rootWindow.closeWizardLayer();
        if (typeof destinationCreatedCallback === "function") {
            destinationCreatedCallback(createdId, destDraft.name.trim());
        } else if (route === "restore") {
            rootWindow.switchTab(4);
        } else if (route === "auto") {
            rootWindow.switchTab(hasOther ? 0 : 4);
        }
    }

    OldDailyKeyDialog {
        id: oldDailyKeyDialog
        rootWindow: page.rootWindow
        appBackend: page.appBackend
    }

    ColumnLayout {
        width: parent.width

        ColumnLayout {
            Layout.fillWidth: true
            Layout.maximumWidth: Kirigami.Units.gridUnit * 44
            Layout.alignment: Qt.AlignHCenter
            spacing: Kirigami.Units.largeSpacing

            WizardProgress {
                step: page.step
                totalSteps: page.totalSteps
                stepName: page.currentStepName()
            }

            DestinationTypeChooser {
                id: typeChooser
                visible: page.step === 1
                Layout.fillWidth: true
                draft: destDraft
                namePrefix: "wizDest"
            }

            DestinationDetailsForm {
                id: detailsForm
                objectName: "wizDestDetailsForm"
                visible: page.step === 2
                enabled: !page.submitting
                Layout.fillWidth: true
                draft: destDraft
                namePrefix: "wizDest"
                allowRecoveryPassphrase: page.connectMode
            }

            DestinationPasswordForm {
                visible: page.step === 3 && page.step !== page.kitStep
                Layout.fillWidth: true
                draft: destDraft
                namePrefix: "wizDest"
                showErrors: true
            }

            RecoveryKitSheet {
                id: kitSheet
                visible: page.step === page.kitStep && page.kitOutcome === ""
                enabled: !page.submitting
                Layout.fillWidth: true
                appBackend: page.appBackend
                namePrefix: "wizDest"
            }

            RowLayout {
                objectName: "wizDestSubmittingRow"
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                visible: page.submitting && (page.step === 2 || (page.step === page.kitStep && page.kitOutcome === ""))
                onHeightChanged: if (visible) page.scrollBusyIntoView()
                onYChanged: if (visible) page.scrollBusyIntoView()

                Controls.BusyIndicator {
                    objectName: "wizDestSubmittingIndicator"
                    running: visible
                    Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                    Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                    Accessible.name: wizDestSubmittingLabel.text
                }

                Controls.Label {
                    id: wizDestSubmittingLabel
                    objectName: "wizDestSubmittingLabel"
                    Layout.fillWidth: true
                    wrapMode: Text.WordWrap
                    textFormat: Text.PlainText
                    text: {
                        if (page.step === 2) {
                            return i18n("Connecting to destination…");
                        }
                        return page.connectMode
                            ? i18n("Saving destination and activating recovery kit…")
                            : i18n("Creating destination and activating recovery kit…");
                    }
                    Accessible.name: text
                }
            }

            LiteralMessage {
                objectName: "wizDestSaveError"
                Layout.fillWidth: true
                visible: page.step === page.kitStep && page.saveError !== "" && page.kitOutcome === ""
                type: Kirigami.MessageType.Error
                plainText: page.saveError
            }

            KitOutcomeMessage {
                Layout.fillWidth: true
                outcome: page.kitOutcome
                detail: page.kitOutcomeDetail
                namePrefix: "wizDest"
            }

            // What the connected repository holds; the texts come from `summary_view`.
            ColumnLayout {
                objectName: "wizDestSummary"
                visible: page.step === page.summaryStep
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                Kirigami.Heading {
                    level: 2
                    text: Texts.label("summary")
                }

                Controls.BusyIndicator {
                    visible: page.summary === null
                    running: visible
                    Accessible.name: i18n("Reading the repository…")
                }

                Controls.Label {
                    objectName: "wizDestSummaryRepository"
                    Layout.fillWidth: true
                    visible: page.summary !== null
                    text: page.summary ? page.summary.repositoryText : ""
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                }

                Controls.Label {
                    objectName: "wizDestSummarySnapshots"
                    Layout.fillWidth: true
                    visible: text !== ""
                    text: page.summary ? page.summary.snapshotsText : ""
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                }

                Repeater {
                    model: page.summary ? page.summary.hostLines : []
                    delegate: Controls.Label {
                        required property string modelData
                        required property int index
                        objectName: "wizDestSummaryHost_" + index
                        Layout.fillWidth: true
                        Layout.leftMargin: Kirigami.Units.largeSpacing
                        text: modelData
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                    }
                }

                Controls.Label {
                    objectName: "wizDestSummaryUntagged"
                    Layout.fillWidth: true
                    visible: text !== ""
                    text: page.summary ? page.summary.untaggedText : ""
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                }

                LiteralMessage {
                    objectName: "wizDestSummaryError"
                    Layout.fillWidth: true
                    visible: page.summary !== null && page.summary.errorText !== ""
                    type: Kirigami.MessageType.Warning
                    plainText: page.summary ? page.summary.errorText : ""
                }

                Controls.Label {
                    objectName: "wizDestSummaryNeverRemoves"
                    Layout.fillWidth: true
                    Layout.topMargin: Kirigami.Units.largeSpacing
                    text: i18n("Kestic never removes snapshots without its own tag.")
                    wrapMode: Text.Wrap
                }

                Controls.Label {
                    objectName: "wizDestSummaryMaintenance"
                    Layout.fillWidth: true
                    visible: text !== ""
                    text: page.summary ? page.summary.maintenanceText : ""
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                }

                Kirigami.InlineMessage {
                    objectName: "wizDestSummaryReadOnlyNotice"
                    Layout.fillWidth: true
                    visible: page.readOnlyConnect
                    type: Kirigami.MessageType.Information
                    text: page.usedRecoveryConnect
                        ? i18n("This destination is read-only. Your recovery passphrase was saved without adding a new backup password or recovery kit.")
                        : i18n("This destination is read-only. You can restore files from it, but backups and maintenance are disabled.")
                }
            }
        }
    }

    footerButtons: [
        Controls.Button {
            objectName: "wizDestShowCommandButton"
            visible: (page.step === page.kitStep || page.step === page.summaryStep) && page.kitOutcome === ""
            enabled: !page.submitting
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            Accessible.name: text
            onClicked: rootWindow.openShowCommandDialog(
                GuiHelpers.getWizardCommandText(
                    page.connectMode ? "cat_config,snapshots,key_add" : "init,key_add",
                    page.createdId,
                    destDraft.fieldsJson(),
                    ""
                ),
                destDraft.name.trim()
            )
        },
        Controls.Button {
            objectName: "wizDestNextButton"
            visible: page.kitOutcome === "" && page.step !== page.summaryStep
            text: page.isFinalStep ? i18n("Save Destination") : Texts.label("next")
            highlighted: true
            enabled: page.canAdvance && !page.submitting
            Accessible.name: text
            onClicked: {
                if (page.step === 2 && !destDraft.connectionAccepted) {
                    destDraft.runConnectionTestAndAdvance();
                } else if (page.step === 2 && page.connectMode && page.createdId === "") {
                    page.connectExistingDestination(true);
                } else if (!page.isFinalStep) {
                    page.step += 1;
                } else {
                    page.finishWizard();
                }
            }
        },
        Controls.Button {
            objectName: "wizDestCloseButton"
            visible: page.kitOutcome !== "" || page.step === page.summaryStep || (page.connectMode && page.createdId !== "" && !page.submitting)
            text: Texts.label("close")
            highlighted: page.kitOutcome !== "" || page.step === page.summaryStep
            Accessible.name: text
            onClicked: page.closeWizard()
        }
    ]
}
