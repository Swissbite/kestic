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
ActionScrollablePage {
    id: page
    objectName: "recoveryKitPage"
    title: Texts.label("recovery_kit")

    required property var appBackend
    required property string destinationId

    // `status`, `explain`, `sheet` (the new kit is shown) or `result`.
    property string stage: "status"
    property bool autoOpenTestDialog: false
    property var kitStatus: ({ has_kit: false, key_id: "", full_key_id: "", created: "", last_tested: "", reminder_due: false, pending_key_id: "", pending_short_key_id: "" })
    // A key still due for removal: the kit is renewed only after it is gone.
    readonly property bool keyPending: (kitStatus.pending_key_id || "") !== ""
    property bool removingKey: false
    // Why the last removal of the key due for removal failed; empty after a success.
    property string removeError: ""
    // Whether the flow replaces an existing kit, and which one (full key ID); set when the flow
    // starts, so a kit another window records meanwhile is never replaced unseen.
    property bool renewing: false
    property string replacesKeyId: ""
    property string passphrase: ""
    property bool submitting: false
    property bool testingKit: false
    property string testKitStatus: ""
    property string testKitMessage: ""
    property string testKitDetail: ""
    property int testKitRequest: -1
    // While activating, testing, or invalidating a kit, the page stays open so its outcome is not lost.
    readonly property bool locked: submitting || removingKey || testingKit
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
    // `active`, `active_old_kit_kept`, `not_active` or `possibly_not_active`.
    property string outcome: ""
    property string outcomeDetail: ""
    property int activateRequest: -1
    property int removeRequest: -1

    function refreshStatus() {
        kitStatus = JSON.parse(appBackend.recoveryKitStatus(destinationId));
    }

    function startFlow() {
        renewing = kitStatus.has_kit;
        replacesKeyId = renewing ? (kitStatus.full_key_id || "") : "";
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
        var request = appBackend.activateRecoveryKit(destinationId, passphrase, replacesKeyId, true);
        activateRequest = request;
        rootWindow.afterDaemonCallFor(request, page, function(ok, answer) {
            activateRequest = -1;
            submitting = false;
            outcome = ok ? answer : "possibly_not_active";
            outcomeDetail = outcome === "active" ? "" : appBackend.last_action_error;
            // The passphrase leaves the page with the kit sheet.
            passphrase = "";
            kitSheet.kitText = "";
            stage = "result";
        });
    }

    // Removes the key due for removal; the result shows on this page.
    function removePendingKey() {
        if (!keyPending || removingKey) return;
        removingKey = true;
        removeError = "";
        var request = appBackend.removeKey(destinationId, kitStatus.pending_key_id);
        removeRequest = request;
        rootWindow.afterDaemonCallFor(request, page, function(ok) {
            removeRequest = -1;
            removingKey = false;
            removeError = ok ? "" : appBackend.last_action_error;
            removeKeyDialog.close();
            refreshStatus();
            if (ok) rootWindow.showToast(i18n("The earlier kit no longer opens the backups."));
        });
    }

    function finishFlow() {
        appBackend.clearBlockedKitAction();
        outcome = "";
        outcomeDetail = "";
        refreshStatus();
        stage = "status";
    }

    function openTestKitDialog() {
        if (!kitStatus.has_kit || testingKit) return;
        testKitStatus = "";
        testKitMessage = "";
        testKitDetail = "";
        testKitPassphraseField.text = "";
        testRecoveryKitDialog.open();
    }

    function submitTestKit() {
        if (testingKit || testKitRequest !== -1 || testKitPassphraseField.text.length === 0) return;
        testingKit = true;
        testKitStatus = "";
        testKitMessage = "";
        testKitDetail = "";
        var entered = testKitPassphraseField.text;
        var request = appBackend.testRecoveryKit(destinationId, entered);
        testKitPassphraseField.text = "";
        testKitRequest = request;
        rootWindow.afterDaemonCallFor(request, page, function(ok, answer) {
            testKitRequest = -1;
            testingKit = false;
            testKitPassphraseField.text = "";
            var parsed = ok ? rootWindow.parseJsonOr(answer, {}) : {};
            testKitStatus = parsed.status || "error";
            testKitMessage = parsed.message || "";
            testKitDetail = parsed.detail || "";
            if (testKitStatus === "matched") {
                refreshStatus();
            }
        });
    }

    function putOffReminder() {
        appBackend.putOffKitTestReminder(destinationId);
        refreshStatus();
    }

    Connections {
        target: page.appBackend
        function onModelsUpdated() {
            page.refreshStatus();
        }
        function onKitActivationRetried(destId, outcomeValue, detailText) {
            if (destId !== page.destinationId || page.stage !== "result") return;
            page.outcome = outcomeValue;
            page.outcomeDetail = outcomeValue === "active" ? "" : detailText;
            page.stage = "result";
        }
        function onKeyRemovalRetried(destId, ok, errorText) {
            if (destId !== page.destinationId) return;
            page.removeError = ok ? "" : errorText;
            page.refreshStatus();
            if (ok) rootWindow.showToast(i18n("The earlier kit no longer opens the backups."));
        }
    }

    Component.onCompleted: {
        refreshStatus();
        if (autoOpenTestDialog && kitStatus.has_kit) {
            Qt.callLater(function() { if (page) page.openTestKitDialog(); });
        }
    }
    Component.onDestruction: {
        rootWindow.forgetPendingCall(activateRequest);
        rootWindow.forgetPendingCall(removeRequest);
        rootWindow.forgetPendingCall(testKitRequest);
        testKitPassphraseField.text = "";
        appBackend.clearBlockedKitAction();
    }

    actions: [
        Kirigami.Action {
            id: nextAction
            objectName: "kitNextAction"
            visible: page.stage === "explain"
            icon.name: "go-next-symbolic"
            text: Texts.label("next")
            onTriggered: page.showKit()
        },
        Kirigami.Action {
            id: activateAction
            objectName: "kitActivateAction"
            visible: page.stage === "sheet"
            icon.name: "dialog-ok-apply-symbolic"
            text: i18n("Activate Kit")
            enabled: kitSheet.stored && kitSheet.kitText !== "" && !page.submitting && appBackend.daemon_usable
            onTriggered: page.activate()
        },
        Kirigami.Action {
            id: doneAction
            objectName: "kitDoneAction"
            visible: page.stage === "result"
            icon.name: "window-close-symbolic"
            text: Texts.label("close")
            onTriggered: page.finishFlow()
        },
        Kirigami.Action {
            id: cancelAction
            objectName: "kitCancelAction"
            visible: page.stage === "explain" || (page.stage === "sheet" && !page.submitting)
            icon.name: "dialog-cancel-symbolic"
            text: Texts.label("cancel")
            onTriggered: {
                appBackend.clearBlockedKitAction();
                page.passphrase = "";
                kitSheet.kitText = "";
                page.stage = "status";
            }
        },
        Kirigami.Action {
            objectName: "recoveryKitShowCommandAction"
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            enabled: page.destinationId !== "" && !page.locked
            onTriggered: rootWindow.openShowCommandDialog(
                appBackend.getCommandText("key_list,key_add,key_remove", "", page.destinationId),
                page.title
            )
        }
    ]

    // While the activation or test runs, the page stays: its result is only shown here.
    onBackRequested: function(event) {
        if (locked) event.accepted = true;
    }

    function handleEscape() {
        if (testingKit) return true;
        if (testRecoveryKitDialog.opened) {
            testRecoveryKitDialog.close();
            return true;
        }
        return submitting || removingKey;
    }

    function toolbarButtonFor(act) {
        return actionButton(page.activeActionsBar, act);
    }

    // The control that takes the focus when the stage changes, so the keyboard stays in the flow.
    function stageFocusItem() {
        if (stage === "explain") return toolbarButtonFor(nextAction);
        if (stage === "sheet") return kitSheet.storedCheckItem;
        if (stage === "result") return toolbarButtonFor(doneAction);
        if (kitStatus.has_kit && renewButton.enabled) return renewButton;
        return keyPending ? actionButton(pendingMessage, removeKeyAction) : null;
    }

    // The shown button that the message `item` draws for `act`.
    function actionButton(item, act) {
        if (!item || !item.visible) return null;
        if (item.action === act && item.activeFocusOnTab && item.width > 0) return item;
        var children = item.children ? item.children : [];
        for (var i = 0; i < children.length; ++i) {
            var found = actionButton(children[i], act);
            if (found) return found;
        }
        return null;
    }

    onStageChanged: {
        stageFocusTimer.remainingTicks = 20;
        stageFocusTimer.restart();
    }

    // A message lays out its action buttons a few frames after it is shown, so the focus waits
    // for them a little.
    Timer {
        id: stageFocusTimer
        property int remainingTicks: 0
        interval: 25
        repeat: true
        onTriggered: {
            var item = page.stageFocusItem();
            if (item && item.visible) {
                item.forceActiveFocus(Qt.TabFocusReason);
                stop();
            } else if (--remainingTicks <= 0) {
                stop();
            }
        }
    }

    Kirigami.PromptDialog {
        id: renewDialog
        objectName: "kitRenewDialog"
        title: i18n("Renew Kit?")
        subtitle: i18n("The previous recovery kit becomes invalid.")
        standardButtons: Kirigami.Dialog.Cancel
        readonly property bool cancelTakesFocus: true
        customFooterActions: [
            DialogAction {
                objectName: "kitRenewConfirmAction"
                icon.name: "view-refresh-symbolic"
                text: i18n("Renew Kit")
                enabled: appBackend.daemon_usable
                onTriggered: {
                    renewDialog.close();
                    if (page.stage === "status") page.startFlow();
                }
            }
        ]
        footer: DialogFooter { dialog: renewDialog }
    }

    Kirigami.PromptDialog {
        id: removeKeyDialog
        objectName: "kitRemoveKeyDialog"
        title: i18n("Invalidate Earlier Kit Now?")
        // qml-token-allow: V-06 pending_short_key_id is an 8-char hex key ID; subtitle asserted by smoke_m6_kit_renew
        subtitle: i18n("The kit with Key ID %1 will no longer open the backups of this destination. The current kit stays valid.", page.kitStatus.pending_short_key_id)
        standardButtons: Kirigami.Dialog.Cancel
        closePolicy: page.removingKey
            ? Controls.Popup.NoAutoClose
            : (Controls.Popup.CloseOnEscape | Controls.Popup.CloseOnReleaseOutside)
        readonly property bool cancelTakesFocus: true
        customFooterActions: [
            DialogAction {
                objectName: "kitRemoveKeyConfirmAction"
                icon.name: "edit-delete-symbolic"
                text: i18n("Invalidate Earlier Kit")
                enabled: !page.removingKey && appBackend.daemon_usable
                onTriggered: page.removePendingKey()
            }
        ]
        footer: DialogFooter { dialog: removeKeyDialog; enabled: !page.removingKey }

        RowLayout {
            objectName: "kitRemovingKeyRow"
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            visible: page.removingKey

            Controls.BusyIndicator {
                objectName: "kitRemovingKeyIndicator"
                running: visible
                Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                Accessible.name: kitRemovingKeyLabel.text
            }

            Controls.Label {
                id: kitRemovingKeyLabel
                objectName: "kitRemovingKeyLabel"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: i18n("Invalidating earlier kit…")
                Accessible.name: text
            }
        }
    }

    Kirigami.Dialog {
        id: testRecoveryKitDialog
        objectName: "testRecoveryKitDialog"
        title: Texts.label("test_recovery_kit")
        standardButtons: Kirigami.Dialog.NoButton
        showCloseButton: !page.testingKit
        closePolicy: page.testingKit
            ? Controls.Popup.NoAutoClose
            : (Controls.Popup.CloseOnEscape | Controls.Popup.CloseOnReleaseOutside)
        padding: Kirigami.Units.largeSpacing

        onOpened: {
            testKitPassphraseField.text = "";
            testKitPassphraseField.forceActiveFocus(Qt.TabFocusReason);
        }
        onRejected: if (!page.testingKit) testKitPassphraseField.text = ""
        onClosed: testKitPassphraseField.text = ""

        customFooterActions: [
            DialogAction {
                objectName: "testKitCloseAction"
                icon.name: page.testKitStatus !== "" ? "window-close-symbolic" : "dialog-cancel-symbolic"
                text: page.testKitStatus !== "" ? Texts.label("close") : Texts.label("cancel")
                buttonRole: Controls.DialogButtonBox.RejectRole
                enabled: !page.testingKit
            },
            DialogAction {
                objectName: "testKitSubmitAction"
                icon.name: "dialog-ok-apply-symbolic"
                text: i18n("Test Kit")
                enabled: !page.testingKit && appBackend.daemon_usable && testKitPassphraseField.text.length > 0
                onTriggered: page.submitTestKit()
            }
        ]
        footer: DialogFooter { dialog: testRecoveryKitDialog }

        ColumnLayout {
            implicitWidth: Math.min(Kirigami.Units.gridUnit * 26, Math.max(Kirigami.Units.gridUnit * 18, rootWindow.width - Kirigami.Units.gridUnit * 4))
            spacing: Kirigami.Units.mediumSpacing

            Controls.Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: i18n("Enter the recovery passphrase from your stored kit to verify it still opens the backups. Kestic never stores this passphrase.")
            }

            LiteralMessage {
                objectName: "testKitResultMessage"
                Layout.fillWidth: true
                visible: page.testKitMessage !== ""
                type: page.testKitStatus === "matched"
                    ? Kirigami.MessageType.Positive
                    : page.testKitStatus === "other_key" ? Kirigami.MessageType.Warning
                    : Kirigami.MessageType.Error
                plainText: page.testKitMessage
            }

            Controls.Label {
                objectName: "testKitResultDetail"
                Layout.fillWidth: true
                visible: page.testKitDetail !== ""
                wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                opacity: 0.75
                textFormat: Text.PlainText
                text: page.testKitDetail
            }

            Kirigami.FormLayout {
                Layout.fillWidth: true
                wideMode: !rootWindow.narrowMode

                Kirigami.PasswordField {
                    id: testKitPassphraseField
                    objectName: "testKitPassphraseField"
                    Kirigami.FormData.label: i18n("Recovery passphrase:")
                    echoMode: TextInput.Password
                    inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText
                    placeholderText: ""
                    Accessible.name: i18n("Recovery passphrase")
                    enabled: !page.testingKit && appBackend.daemon_usable
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    onAccepted: {
                        if (!page.testingKit && testKitPassphraseField.text.length > 0 && appBackend.daemon_usable) {
                            page.submitTestKit();
                        }
                    }
                }
            }

            RowLayout {
                objectName: "testKitBusyRow"
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                visible: page.testingKit

                Controls.BusyIndicator {
                    objectName: "testKitBusyIndicator"
                    running: visible
                    Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                    Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                    Accessible.name: testKitBusyLabel.text
                }

                Controls.Label {
                    id: testKitBusyLabel
                    objectName: "testKitBusyLabel"
                    Layout.fillWidth: true
                    wrapMode: Text.WordWrap
                    text: i18n("Testing recovery kit…")
                    Accessible.name: text
                }
            }
        }
    }

    ColumnLayout {
        width: parent.width
        spacing: Kirigami.Units.largeSpacing

        // A key that should have been removed still opens the repository.
        LiteralMessage {
            id: pendingMessage
            objectName: "kitPendingMessage"
            Layout.fillWidth: true
            visible: page.stage === "status" && page.keyPending
            type: Kirigami.MessageType.Warning
            plainText: i18n("An earlier kit with Key ID %1 still opens the backups of this destination. The current kit stays valid.", page.kitStatus.pending_short_key_id)
            actions: [
                Kirigami.Action {
                    id: removeKeyAction
                    objectName: "kitRemoveKeyAction"
                    icon.name: "edit-delete-symbolic"
                    text: i18n("Invalidate Earlier Kit Now…")
                    enabled: !page.removingKey && appBackend.daemon_usable
                    onTriggered: removeKeyDialog.open()
                }
            ]
        }

        LiteralMessage {
            objectName: "kitRemoveErrorMessage"
            Layout.fillWidth: true
            visible: page.stage === "status" && page.keyPending && page.removeError !== ""
            type: Kirigami.MessageType.Error
            plainText: page.removeError
        }

        // The kit as it is: key ID, creation day, last test date, reminder, and test/renew actions.
        ColumnLayout {
            Layout.fillWidth: true
            visible: page.stage === "status" && page.kitStatus.has_kit
            spacing: Kirigami.Units.largeSpacing

            LiteralMessage {
                objectName: "kitTestReminderBanner"
                Layout.fillWidth: true
                visible: page.kitStatus.reminder_due
                type: Kirigami.MessageType.Information
                plainText: i18n("Still have your recovery kit handy? Test it now.")
                actions: [
                    Kirigami.Action {
                        objectName: "kitPageReminderTestAction"
                        icon.name: "checkmark-symbolic"
                        text: Texts.label("test_recovery_kit_ellipsis")
                        enabled: !page.locked && appBackend.daemon_usable
                        onTriggered: page.openTestKitDialog()
                    },
                    Kirigami.Action {
                        objectName: "kitPageReminderLaterAction"
                        text: Texts.label("later")
                        onTriggered: page.putOffReminder()
                    }
                ]
            }

            Controls.Label {
                objectName: "kitStatusLabel"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                textFormat: Text.PlainText
                text: page.kitStatus.created !== ""
                    ? i18n("Kit present · created on %1 · Key ID %2", page.kitStatus.created, page.kitStatus.key_id)
                    : i18n("Kit present · Key ID %1", page.kitStatus.key_id)
            }

            Controls.Label {
                objectName: "kitLastTestedLabel"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                opacity: 0.75
                textFormat: Text.PlainText
                text: page.kitStatus.last_tested !== ""
                    ? i18n("Last tested on %1", page.kitStatus.last_tested)
                    : i18n("Not tested yet")
            }

            Controls.Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: i18n("With the kit, the data can also be read without this computer and without the everyday password. Kestic does not keep the kit passphrase.")
            }

            GridLayout {
                Layout.fillWidth: true
                columns: rootWindow.narrowMode ? 1 : 2
                rowSpacing: Kirigami.Units.smallSpacing
                columnSpacing: Kirigami.Units.largeSpacing

                Controls.Button {
                    id: testKitButton
                    objectName: "kitTestButton"
                    text: Texts.label("test_recovery_kit_ellipsis")
                    icon.name: "checkmark-symbolic"
                    Accessible.name: text
                    enabled: !page.locked && appBackend.daemon_usable
                    Accessible.description: testKitHint.text
                    onClicked: page.openTestKitDialog()
                }

                Controls.Label {
                    id: testKitHint
                    objectName: "kitTestHint"
                    Layout.fillWidth: true
                    wrapMode: Text.WordWrap
                    opacity: 0.75
                    text: i18n("Checks whether your recovery kit opens this destination without saving the passphrase.")
                }

                Controls.Button {
                    id: renewButton
                    objectName: "kitRenewButton"
                    text: i18n("Renew Kit…")
                    icon.name: "view-refresh-symbolic"
                    Accessible.name: text
                    // One key due for removal at a time: the old kit goes first.
                    enabled: !page.keyPending && !page.testingKit && appBackend.daemon_usable
                    Accessible.description: renewHint.text
                    onClicked: renewDialog.open()
                }

                Controls.Label {
                    id: renewHint
                    objectName: "kitRenewHint"
                    Layout.fillWidth: true
                    wrapMode: Text.WordWrap
                    opacity: 0.75
                    text: page.keyPending
                        ? i18n("First invalidate the earlier kit.")
                        : i18n("Creates a new kit; the previous one becomes invalid afterwards.")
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
                text: Texts.label("create_kit_ellipsis")
                enabled: appBackend.daemon_usable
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

        RowLayout {
            objectName: "kitActivatingRow"
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            visible: page.stage === "sheet" && page.submitting
            onHeightChanged: if (visible) page.scrollBusyIntoView()
            onYChanged: if (visible) page.scrollBusyIntoView()

            Controls.BusyIndicator {
                objectName: "kitActivatingIndicator"
                running: visible
                Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                Accessible.name: kitActivatingLabel.text
            }

            Controls.Label {
                id: kitActivatingLabel
                objectName: "kitActivatingLabel"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: page.renewing
                    ? i18n("Activating new recovery kit…")
                    : i18n("Activating recovery kit…")
                Accessible.name: text
            }
        }

        // Step 3: the result.
        LiteralMessage {
            objectName: "kitResultMessage"
            Layout.fillWidth: true
            visible: page.stage === "result"
            type: page.outcome === "active"
                ? Kirigami.MessageType.Positive
                : page.outcome === "active_old_kit_kept" ? Kirigami.MessageType.Warning
                : page.outcome === "not_active" ? Kirigami.MessageType.Error : Kirigami.MessageType.Warning
            plainText: {
                if (page.outcome === "active") return i18n("The recovery kit is active.");
                if (page.outcome === "active_old_kit_kept") {
                    return i18n("The new kit is active. The previous kit could not be invalidated yet and still opens the backups. After “Close”, invalidate it with “Invalidate Earlier Kit Now…”.");
                }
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
            opacity: 0.75
            textFormat: Text.PlainText
            text: page.outcomeDetail
        }
    }
}
