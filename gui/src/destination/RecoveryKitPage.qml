// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// The recovery kit of a destination: its key ID and creation day, never the passphrase (Kestic
// does not keep it). Creating or renewing a kit runs in steps on this page: explanation, the kit
// with the required confirmation, the result.
Kirigami.ScrollablePage {
    id: page
    objectName: "recoveryKitPage"
    title: i18n("Recovery Kit")

    required property var rootWindow
    required property var appBackend
    required property string destinationId

    // `status`, `explain`, `sheet` (the new kit is shown) or `result`.
    property string stage: "status"
    property var kitStatus: ({ has_kit: false, key_id: "", created: "" })
    // Whether the flow replaces an existing kit; set when the flow starts.
    property bool renewing: false
    property string passphrase: ""
    property bool submitting: false
    // `active`, `not_active` or `possibly_not_active`.
    property string outcome: ""
    property string outcomeDetail: ""

    function refreshStatus() {
        kitStatus = JSON.parse(appBackend.recoveryKitStatus(destinationId));
    }

    function startFlow() {
        renewing = kitStatus.has_kit;
        stage = "explain";
    }

    function showKit() {
        if (passphrase === "") {
            passphrase = appBackend.newRecoveryPassphrase();
        }
        if (passphrase === "") return;
        kitSheet.stored = false;
        kitSheet.kitText = appBackend.destinationKitText(destinationId, passphrase);
        // Without a kit text there is nothing the user could store.
        if (kitSheet.kitText === "") return;
        stage = "sheet";
    }

    function activate() {
        if (!kitSheet.stored || kitSheet.kitText === "" || submitting) return;
        submitting = true;
        var request = appBackend.activateRecoveryKit(destinationId, passphrase);
        rootWindow.afterDaemonCall(request, function(ok, answer) {
            submitting = false;
            outcome = ok ? answer : "possibly_not_active";
            outcomeDetail = outcome === "active" ? "" : appBackend.last_action_error;
            // The passphrase leaves the page with the kit sheet.
            passphrase = "";
            kitSheet.kitText = "";
            stage = "result";
        });
    }

    function finishFlow() {
        outcome = "";
        outcomeDetail = "";
        refreshStatus();
        stage = "status";
    }

    Connections {
        target: page.appBackend
        function onModelsUpdated() {
            page.refreshStatus();
        }
    }

    Component.onCompleted: refreshStatus()

    // While the activation runs, the page stays: its result is only shown here.
    onBackRequested: function(event) {
        if (submitting) event.accepted = true;
    }

    function handleEscape() {
        return submitting;
    }

    // The control that takes the focus when the stage changes, so the keyboard stays in the flow.
    function stageFocusItem() {
        if (stage === "explain") return nextButton;
        if (stage === "sheet") return kitSheet.storedCheckItem;
        if (stage === "result") return doneButton;
        return kitStatus.has_kit && renewButton.enabled ? renewButton : null;
    }

    onStageChanged: Qt.callLater(function() {
        var item = page.stageFocusItem();
        if (item && item.visible) item.forceActiveFocus(Qt.TabFocusReason);
    })

    ColumnLayout {
        width: parent.width
        spacing: Kirigami.Units.largeSpacing

        // The kit as it is: key ID and creation day.
        ColumnLayout {
            Layout.fillWidth: true
            visible: page.stage === "status" && page.kitStatus.has_kit
            spacing: Kirigami.Units.largeSpacing

            Controls.Label {
                objectName: "kitStatusLabel"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: page.kitStatus.created !== ""
                    ? i18n("Kit present · created on %1 · Key ID %2", page.kitStatus.created, page.kitStatus.key_id)
                    : i18n("Kit present · Key ID %1", page.kitStatus.key_id)
            }

            Controls.Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: i18n("With the kit, the data can also be read without this computer and without the everyday password. Kestic does not keep the kit passphrase.")
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.largeSpacing

                Controls.Button {
                    id: renewButton
                    objectName: "kitRenewButton"
                    text: i18n("Renew Kit…")
                    icon.name: "view-refresh-symbolic"
                    Accessible.name: text
                    // Replacing the recovery key is not offered yet: a second kit would not
                    // make the first one invalid.
                    enabled: false
                    Accessible.description: renewHint.text
                    onClicked: page.startFlow()
                }

                Controls.Label {
                    id: renewHint
                    objectName: "kitRenewHint"
                    Layout.fillWidth: true
                    wrapMode: Text.WordWrap
                    opacity: 0.75
                    text: i18n("Renewing the kit is not possible yet. The current kit stays valid.")
                }
            }
        }

        Kirigami.PlaceholderMessage {
            objectName: "kitMissingPlaceholder"
            Layout.fillWidth: true
            visible: page.stage === "status" && !page.kitStatus.has_kit
            icon.name: "dialog-password-symbolic"
            text: i18n("No Recovery Kit")
            helpfulAction: Kirigami.Action {
                objectName: "kitCreateAction"
                icon.name: "list-add-symbolic"
                text: i18n("Create Kit…")
                onTriggered: page.startFlow()
            }
        }

        // Step 1: what the kit is for.
        ColumnLayout {
            Layout.fillWidth: true
            visible: page.stage === "explain"
            spacing: Kirigami.Units.largeSpacing

            Controls.Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: i18n("The kit holds a second passphrase for the backups of this destination. With it, the backups can be read without this computer and without the everyday password, also with restic alone.")
            }

            Controls.Label {
                Layout.fillWidth: true
                visible: page.renewing
                wrapMode: Text.WordWrap
                text: i18n("Once the new kit is active, the previous kit stops working.")
            }
        }

        // Step 2: the kit and the confirmation that it is stored safely.
        RecoveryKitSheet {
            id: kitSheet
            Layout.fillWidth: true
            visible: page.stage === "sheet"
            enabled: !page.submitting
            appBackend: page.appBackend
            namePrefix: "kitPage"
        }

        // Step 3: the result.
        Kirigami.InlineMessage {
            objectName: "kitResultMessage"
            Layout.fillWidth: true
            visible: page.stage === "result"
            type: page.outcome === "active"
                ? Kirigami.MessageType.Positive
                : page.outcome === "not_active" ? Kirigami.MessageType.Error : Kirigami.MessageType.Warning
            text: {
                if (page.outcome === "active") return i18n("The recovery kit is active.");
                if (page.outcome === "not_active") {
                    return page.renewing
                        ? i18n("The new kit is not active and does not open the backups. The previous kit stays valid.")
                        : i18n("The kit is not active and does not open the backups. Create a new kit.");
                }
                return page.renewing
                    ? i18n("Kestic could not check whether the new kit is active. Do not rely on it; the previous kit may still be valid.")
                    : i18n("Kestic could not check whether the kit is active. Do not rely on it; create a new kit once the destination is reachable.");
            }
        }

        Controls.Label {
            objectName: "kitResultDetail"
            Layout.fillWidth: true
            visible: page.stage === "result" && page.outcomeDetail !== ""
            wrapMode: Text.WordWrap
            color: Kirigami.Theme.disabledTextColor
            text: page.outcomeDetail
        }
    }

    footer: Controls.ToolBar {
        visible: page.stage !== "status"
        leftPadding: Kirigami.Units.largeSpacing
        rightPadding: Kirigami.Units.largeSpacing
        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            Item { Layout.fillWidth: true }

            Controls.Button {
                id: nextButton
                objectName: "kitNextButton"
                visible: page.stage === "explain"
                text: Texts.label("next")
                highlighted: true
                Accessible.name: text
                onClicked: page.showKit()
            }

            Controls.Button {
                objectName: "kitActivateButton"
                visible: page.stage === "sheet"
                text: i18n("Activate Kit")
                highlighted: true
                enabled: kitSheet.stored && kitSheet.kitText !== "" && !page.submitting
                Accessible.name: text
                onClicked: page.activate()
            }

            Controls.Button {
                id: doneButton
                objectName: "kitDoneButton"
                visible: page.stage === "result"
                text: Texts.label("close")
                highlighted: true
                Accessible.name: text
                onClicked: page.finishFlow()
            }

            Controls.Button {
                objectName: "kitCancelButton"
                visible: page.stage === "explain" || (page.stage === "sheet" && !page.submitting)
                text: Texts.label("cancel")
                Accessible.name: text
                onClicked: {
                    page.passphrase = "";
                    kitSheet.kitText = "";
                    page.stage = "status";
                }
            }
        }
    }
}
