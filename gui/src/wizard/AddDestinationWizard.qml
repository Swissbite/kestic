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
    canGoBack: step > 1
    locked: submitting || kitOutcome !== ""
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

    property int step: 1
    // `setupMode` is set by `Main.qml`, `destName` by the offscreen smoke.
    property alias destName: destDraft.name
    property alias setupMode: destDraft.setupMode

    // The kit is the last step: after the password of a new repository, or right after the
    // details of a connected one.
    readonly property int totalSteps: destDraft.setupMode === "connect" ? 3 : 4
    readonly property int kitStep: totalSteps
    readonly property bool isFinalStep: step === totalSteps
    readonly property bool detailsReady: destDraft.detailsValid && destDraft.connectionAccepted && (destDraft.setupMode !== "connect" || (destDraft.repoPassword.length > 0 && destDraft.repoPasswordAccepted))
    readonly property bool canAdvance: {
        if (step === 1) return typeChooser.choiceValid;
        if (step === 2) return detailsReady;
        if (step < kitStep) return destDraft.detailsValid && destDraft.passwordsMatch && appBackend.blocking_kind === "";
        return detailsReady && (destDraft.setupMode === "connect" || destDraft.passwordsMatch) && passphrase !== "" && kitSheet.stored && appBackend.blocking_kind === "";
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

    onStepChanged: {
        if (step === kitStep) {
            if (passphrase === "") {
                passphrase = appBackend.newRecoveryPassphrase();
            }
            kitSheet.kitText = passphrase === "" ? "" : appBackend.recoveryKitText(destDraft.fieldsJson(), passphrase);
        } else {
            // A changed address or type makes another kit: it has to be confirmed again.
            kitSheet.stored = false;
        }
    }

    // Fields of an edited connection to add as a new destination (`DestinationDraft.prefillData()`).
    property var prefill: null
    // Read by the offscreen smoke.
    readonly property alias draft: destDraft

    DestinationDraft {
        id: destDraft
        appBackend: page.appBackend
    }

    Component.onCompleted: {
        if (prefill) {
            destDraft.loadPrefill(prefill);
            step = 2;
        }
    }

    // The destination is on its way to the daemon; finishing waits for it.
    property bool submitting: false

    function finishWizard() {
        if (!canAdvance || submitting) return;
        submitting = true;
        var request = appBackend.addDestination(
            destDraft.fieldsJson(),
            destDraft.setupMode,
            destDraft.repoPassword,
            destDraft.backendSecretsJson()
        );
        rootWindow.afterDaemonCall(request, function(ok, id) {
            if (ok && id !== "") {
                createdId = id;
                activateKit();
            } else {
                submitting = false;
                destDraft.showError(appBackend.last_action_error);
            }
        });
    }

    // The destination is saved; the kit the user confirmed becomes its recovery key.
    function activateKit() {
        var request = appBackend.activateRecoveryKit(createdId, passphrase);
        rootWindow.afterDaemonCall(request, function(ok, outcome) {
            submitting = false;
            if (ok && outcome === "active") {
                rootWindow.showToast(Texts.label("destination_saved"));
                closeWizard();
            } else {
                // The shown passphrase is not relied on any more.
                passphrase = "";
                kitSheet.kitText = "";
                kitOutcomeDetail = appBackend.last_action_error;
                kitOutcome = ok ? outcome : "possibly_not_active";
            }
        });
    }

    function closeWizard() {
        rootWindow.closeWizardLayer();
        if (typeof destinationCreatedCallback === "function") {
            destinationCreatedCallback(createdId, destDraft.name.trim());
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
                step: page.step
                totalSteps: page.totalSteps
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
                visible: page.step === 2
                Layout.fillWidth: true
                draft: destDraft
                namePrefix: "wizDest"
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

            Kirigami.InlineMessage {
                objectName: "wizDestKitOutcome"
                Layout.fillWidth: true
                visible: page.kitOutcome !== ""
                type: page.kitOutcome === "not_active" ? Kirigami.MessageType.Error : Kirigami.MessageType.Warning
                text: page.kitOutcome === "not_active"
                    ? i18n("The destination is saved, but the recovery kit is not active: the kit shown does not open the backups. Create a new kit on the destination's recovery kit page.")
                    : i18n("The destination is saved, but the recovery kit is possibly not active: Kestic could not check it. Do not rely on the kit shown; create a new kit on the destination's recovery kit page.")
            }

            Controls.Label {
                objectName: "wizDestKitOutcomeDetail"
                Layout.fillWidth: true
                visible: page.kitOutcome !== "" && page.kitOutcomeDetail !== ""
                wrapMode: Text.WordWrap
                color: Kirigami.Theme.disabledTextColor
                text: page.kitOutcomeDetail
            }
        }
    }

    footerButtons: [
        Controls.Button {
            objectName: "wizDestNextButton"
            visible: page.kitOutcome === ""
            text: page.isFinalStep ? i18n("Save Destination") : Texts.label("next")
            highlighted: true
            enabled: page.canAdvance && !page.submitting
            Accessible.name: text
            onClicked: {
                if (!page.isFinalStep) {
                    page.step += 1;
                } else {
                    page.finishWizard();
                }
            }
        },
        Controls.Button {
            objectName: "wizDestCloseButton"
            visible: page.kitOutcome !== ""
            text: Texts.label("close")
            highlighted: true
            Accessible.name: text
            onClicked: page.closeWizard()
        }
    ]
}
