// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Offers to remove the old everyday key after connecting with a recovery passphrase.
Kirigami.Dialog {
    id: dialog
    objectName: "oldDailyKeyDialog"
    readonly property bool cancelTakesFocus: true
    title: i18n("Remove Old Backup Password?")
    standardButtons: Kirigami.Dialog.NoButton
    showCloseButton: !dialog.busy
    closePolicy: dialog.busy
        ? Controls.Popup.NoAutoClose
        : (Controls.Popup.CloseOnEscape | Controls.Popup.CloseOnReleaseOutside)
    padding: Kirigami.Units.largeSpacing

    required property var rootWindow
    required property var appBackend
    property string destId: ""
    property string oldKeyId: ""
    property string removalToken: ""
    property var keyEntries: []
    property bool busy: false
    property string errorText: ""
    property bool handled: false

    function openOffer(destinationId, oldKey, keys, token) {
        destId = destinationId;
        oldKeyId = oldKey ? oldKey.id : "";
        keyEntries = keys || [];
        removalToken = token || "";
        errorText = "";
        busy = false;
        handled = false;
        open();
    }

    function dismissIfPending() {
        if (handled || removalToken === "") return;
        handled = true;
        var token = removalToken;
        removalToken = "";
        appBackend.dismissOldDailyKeyOffer(token);
    }

    onOpened: {
        var keepBtn = dialogFooter.buttonFor(keepAction);
        if (keepBtn) keepBtn.forceActiveFocus(Qt.TabFocusReason);
    }
    onBusyChanged: {
        if (!busy && visible) {
            Qt.callLater(function() {
                if (!dialog.busy && dialog.visible) {
                    var keepBtn = dialogFooter.buttonFor(keepAction);
                    if (keepBtn && keepBtn.enabled) keepBtn.forceActiveFocus(Qt.TabFocusReason);
                }
            });
        }
    }
    onRejected: dismissIfPending()
    onClosed: dismissIfPending()

    customFooterActions: [
        DialogAction {
            id: keepAction
            objectName: "oldDailyKeyKeepAction"
            icon.name: "dialog-ok-symbolic"
            text: Texts.label("keep")
            buttonRole: Controls.DialogButtonBox.RejectRole
            highlighted: true
            enabled: !dialog.busy
        },
        DialogAction {
            id: removeAction
            objectName: "oldDailyKeyRemoveAction"
            icon.name: "list-remove-symbolic"
            text: i18n("Remove Old Key")
            buttonRole: Controls.DialogButtonBox.DestructiveRole
            enabled: !dialog.busy && dialog.destId !== "" && dialog.oldKeyId !== "" && dialog.removalToken !== ""
            onTriggered: {
                dialog.busy = true;
                dialog.errorText = "";
                dialog.rootWindow.afterDaemonCall(
                    dialog.appBackend.removeOldDailyKey(dialog.destId, dialog.oldKeyId, dialog.removalToken),
                    function(ok) {
                        dialog.busy = false;
                        if (ok) {
                            dialog.handled = true;
                            dialog.removalToken = "";
                            dialog.close();
                            dialog.rootWindow.showToast(i18n("Old key removed"));
                        } else {
                            dialog.errorText = dialog.appBackend.last_action_error;
                        }
                    }
                );
            }
        }
    ]
    footer: DialogFooter { id: dialogFooter; dialog: dialog }

    ColumnLayout {
        implicitWidth: Kirigami.Units.gridUnit * 28
        spacing: Kirigami.Units.mediumSpacing

        Kirigami.InlineMessage {
            objectName: "oldDailyKeyWarning"
            Layout.fillWidth: true
            visible: true
            type: Kirigami.MessageType.Warning
            text: i18n("Every computer and every script using this password will no longer have access.")
        }

        Kirigami.InlineMessage {
            objectName: "oldDailyKeyError"
            Layout.fillWidth: true
            visible: dialog.errorText !== ""
            type: Kirigami.MessageType.Error
            text: dialog.errorText
        }

        Controls.Label {
            text: i18n("Repository keys:")
            font.bold: true
            Layout.fillWidth: true
        }

        Repeater {
            model: dialog.keyEntries
            delegate: Controls.Label {
                required property var modelData
                required property int index
                objectName: "oldDailyKeyEntry_" + index
                Layout.fillWidth: true
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                text: {
                    var shortId = (modelData.id || "").slice(0, 8);
                    var userHost = (modelData.user_name || "") + "@" + (modelData.host_name || "");
                    var date = (modelData.created || "").slice(0, 10);
                    var suffix = modelData.current
                        ? i18n("this computer")
                        : modelData.id === dialog.oldKeyId
                            ? i18n("old key")
                            : modelData.role === "recovery"
                                ? i18n("recovery")
                                : "";
                    return suffix !== ""
                        ? shortId + " · " + userHost + " · " + date + " (" + suffix + ")"
                        : shortId + " · " + userHost + " · " + date;
                }
            }
        }

        RowLayout {
            objectName: "oldDailyKeyBusyRow"
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            visible: dialog.busy

            Controls.BusyIndicator {
                objectName: "oldDailyKeyBusyIndicator"
                running: visible
                Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                Accessible.name: oldDailyKeyBusyLabel.text
            }

            Controls.Label {
                id: oldDailyKeyBusyLabel
                objectName: "oldDailyKeyBusyLabel"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: i18n("Removing old key…")
                Accessible.name: text
            }
        }
    }
}
