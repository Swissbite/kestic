// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

ActionScrollablePage {
    id: page
    objectName: "destinationDetailPage"
    title: currentData ? currentData.name : Texts.label("destination")

    component FormValueLabel: Item {
        property alias text: inner.text
        property alias textFormat: inner.textFormat
        property alias wrapMode: inner.wrapMode
        property alias labelOpacity: inner.opacity
        implicitWidth: 0
        implicitHeight: inner.implicitHeight
        Layout.preferredWidth: Math.min(inner.implicitWidth, Kirigami.Units.gridUnit * 18)
        Layout.fillWidth: true

        Controls.Label {
            id: inner
            width: parent.width
            textFormat: Text.PlainText
            wrapMode: Text.WordWrap
        }
    }

    required property var appBackend
    required property string destinationId

    property var currentData: null
    // The page opens with the focus on «Check Connection», which reads out the status.
    readonly property var defaultFocusAction: destCheckConnectionAction
    readonly property string focusDescription: currentData ? currentData.statusText : ""
    readonly property string removeBlockedText: Texts.label("remove_backups_first")

    // The recovery kit as the «Security» row shows it: `has_kit`, `key_id`, `created`.
    property var kitStatus: ({ has_kit: false, key_id: "", created: "" })
    // Pending `UnlockDestination` calls keyed by destination ID so reusing this page in wide
    // split view never leaks the busy state onto another destination.
    property var unlockingRequests: ({})
    readonly property bool unlocking: Boolean(unlockingRequests[destinationId])
    // Pending `RemoveKey` calls for `daily_key_pending_removal`, keyed by destination ID.
    property var removingPendingDailyRequests: ({})
    readonly property bool removingPendingDailyKey: Boolean(removingPendingDailyRequests[destinationId])
    property var removePendingDailyErrors: ({})
    readonly property string removePendingDailyError: removePendingDailyErrors[destinationId] || ""

    function removePendingOldDailyKey() {
        if (removingPendingDailyKey || currentData === null || currentData.pendingOldDailyKeyId === "" || currentData.readOnly || appBackend.blocking_kind !== "") return;
        var targetId = destinationId;
        var keyId = currentData.pendingOldDailyKeyId;
        var errMap = Object.assign({}, removePendingDailyErrors);
        delete errMap[targetId];
        removePendingDailyErrors = errMap;
        var request = appBackend.removeKey(targetId, keyId);
        var next = Object.assign({}, removingPendingDailyRequests);
        next[targetId] = request;
        removingPendingDailyRequests = next;
        rootWindow.afterDaemonCallFor(request, page, function(ok) {
            if (page.removingPendingDailyRequests[targetId] !== request) return;
            var updated = Object.assign({}, page.removingPendingDailyRequests);
            delete updated[targetId];
            page.removingPendingDailyRequests = updated;
            if (ok) {
                rootWindow.showToast(Texts.label("old_key_removed"));
            } else {
                var errs = Object.assign({}, page.removePendingDailyErrors);
                errs[targetId] = appBackend.last_action_error;
                page.removePendingDailyErrors = errs;
            }
        });
    }

    function unlockDestination() {
        if (unlocking || currentData === null || currentData.readOnly || appBackend.blocking_kind !== "") return;
        var targetId = destinationId;
        var request = appBackend.unlockDestination(targetId);
        var next = Object.assign({}, unlockingRequests);
        next[targetId] = request;
        unlockingRequests = next;
        rootWindow.afterDaemonCallFor(request, page, function() {
            if (page.unlockingRequests[targetId] !== request) return;
            var updated = Object.assign({}, page.unlockingRequests);
            delete updated[targetId];
            page.unlockingRequests = updated;
        });
    }

    // Opens the kit page of this destination; «Back» returns to the kit row.
    function openRecoveryKit() {
        openRecoveryKitPage(false);
    }

    function openRecoveryKitAndTest() {
        openRecoveryKitPage(true);
    }

    function openRecoveryKitPage(autoOpenTest) {
        rootWindow.nextTriggerItem = recoveryKitRow;
        rootWindow.pushSubPageAtDepth(recoveryKitComponent.createObject(rootWindow.pageStack, {
            destinationId: page.destinationId,
            autoOpenTestDialog: Boolean(autoOpenTest),
        }), 2);
    }

    // Opens the page «Take Backups Over» of this destination; «Back» returns to its row.
    function openAdoptBackups() {
        rootWindow.nextTriggerItem = adoptBackupsRow;
        rootWindow.pushSubPageAtDepth(adoptBackupsComponent.createObject(rootWindow.pageStack, { destinationId: page.destinationId }), 2);
    }

    function refreshFromModel() {
        currentData = rootWindow.findDestinationData(destinationId);
        kitStatus = JSON.parse(GuiHelpers.recoveryKitStatus(destinationId));
        if ((releaseLockDialog.visible || releaseLockDialog.opened) && (!currentData || !currentData.hasStaleLock)) {
            releaseLockDialog.close();
        }
        if ((!currentData || currentData.pendingOldDailyKeyId === "") && removePendingDailyErrors[destinationId]) {
            var errs = Object.assign({}, removePendingDailyErrors);
            delete errs[destinationId];
            removePendingDailyErrors = errs;
        }
    }

    function handleEscape() {
        if (releaseLockDialog.visible || releaseLockDialog.opened) {
            releaseLockDialog.close();
            return true;
        }
        if (foreignCleanupDialog.visible || foreignCleanupDialog.opened) {
            foreignCleanupDialog.close();
            return true;
        }
        return false;
    }

    onDestinationIdChanged: {
        if (releaseLockDialog.visible || releaseLockDialog.opened) releaseLockDialog.close();
    }

    Connections {
        target: appBackend
        function onModelsUpdated() {
            page.refreshFromModel();
        }
        function onKeyRemovalRetried(destId, ok, errorText) {
            if (!page.removePendingDailyErrors[destId]) return;
            var errs = Object.assign({}, page.removePendingDailyErrors);
            if (ok) {
                delete errs[destId];
                page.removePendingDailyErrors = errs;
                page.refreshFromModel();
                rootWindow.showToast(Texts.label("old_key_removed"));
            } else {
                errs[destId] = errorText;
                page.removePendingDailyErrors = errs;
            }
        }
    }

    Component.onCompleted: refreshFromModel()
    Component.onDestruction: {
        var keys = Object.keys(unlockingRequests);
        for (var i = 0; i < keys.length; ++i) {
            rootWindow.forgetPendingCall(unlockingRequests[keys[i]]);
        }
        var remKeys = Object.keys(removingPendingDailyRequests);
        for (var j = 0; j < remKeys.length; ++j) {
            rootWindow.forgetPendingCall(removingPendingDailyRequests[remKeys[j]]);
        }
    }

    actions: [
        Kirigami.Action {
            id: destCheckConnectionAction
            objectName: "destCheckConnectionAction"
            icon.name: "view-refresh-symbolic"
            text: Texts.label("check_connection")
            enabled: currentData !== null && appBackend.daemon_usable
            onTriggered: appBackend.checkAvailability(true)
        },
        Kirigami.Action {
            objectName: "destSafelyRemoveAction"
            icon.name: "media-eject-symbolic"
            text: Texts.label("safely_remove")
            visible: currentData !== null && currentData.isRemovable && currentData.reachable
            enabled: currentData !== null && !currentData.busy && !page.unlocking && appBackend.daemon_usable
            tooltip: Texts.label("safely_remove_this_drive")
            onTriggered: appBackend.ejectDestination(destinationId)
        },
        Kirigami.Action {
            objectName: "destEditConnectionAction"
            icon.name: "document-edit-symbolic"
            text: i18n("Edit Connection…")
            displayHint: Kirigami.DisplayHint.AlwaysHide
            enabled: currentData !== null && !page.unlocking && appBackend.daemon_usable
            onTriggered: if (currentData) rootWindow.openDestinationEditPage(destinationId)
        },
        Kirigami.Action {
            objectName: "destShowCommandAction"
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            displayHint: Kirigami.DisplayHint.AlwaysHide
            enabled: currentData !== null
            onTriggered: if (currentData) rootWindow.openShowCommandDialog(
                appBackend.getCommandText("cat_config", "", destinationId),
                currentData.name
            )
        },
        Kirigami.Action {
            objectName: "destCopyShellEnvironmentAction"
            icon.name: "edit-copy-symbolic"
            text: i18n("Copy Shell Environment")
            displayHint: Kirigami.DisplayHint.AlwaysHide
            enabled: currentData !== null
            onTriggered: {
                const environment = GuiHelpers.getShellEnvironment(destinationId);
                if (environment.length > 0) {
                    GuiHelpers.copyToClipboard(environment);
                    rootWindow.showToast(i18n("Shell environment copied to clipboard"));
                }
            }
        },
        Kirigami.Action {
            objectName: "destRemoveAction"
            icon.name: "list-remove-symbolic"
            text: i18n("Remove Destination…")
            displayHint: Kirigami.DisplayHint.AlwaysHide
            enabled: currentData !== null && !page.unlocking && currentData.backupCount === 0 && appBackend.daemon_usable
            tooltip: currentData && currentData.backupCount > 0
                ? page.removeBlockedText
                : i18n("Remove destination from Kestic")
            onTriggered: if (currentData) rootWindow.openRemoveDestinationDialog(destinationId, currentData.name)
        }
    ]

    ColumnLayout {
        width: parent.width
        spacing: Kirigami.Units.largeSpacing
        visible: currentData !== null

        LiteralMessage {
            objectName: "destLastActionErrorBanner"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: appBackend.last_action_error !== ""
            plainText: appBackend.last_action_error
        }

        Kirigami.InlineMessage {
            objectName: "destReadOnlyBanner"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Information
            visible: currentData !== null && currentData.readOnly
            text: i18n("Read-only destination: restoring works, while backups and maintenance are disabled.")
        }

        Kirigami.InlineMessage {
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: currentData !== null && currentData.passwordRejected
            text: i18n("The saved password does not match this destination.")
            actions: [
                Kirigami.Action {
                    objectName: "destPasswordRejectedUpdateAction"
                    text: GuiHelpers.recoveryActionLabel("update_stored_password")
                    enabled: !page.unlocking && appBackend.daemon_usable
                    onTriggered: rootWindow.openUpdatePasswordDialog(destinationId, currentData.name)
                },
                Kirigami.Action {
                    objectName: "destPasswordHelpAction"
                    icon.name: "help-contents-symbolic"
                    text: Texts.label("help")
                    onTriggered: rootWindow.openHelpForErrorKind("wrong_password")
                }
            ]
        }

        Kirigami.InlineMessage {
            objectName: "destStaleLockBanner"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Warning
            visible: currentData !== null && currentData.hasStaleLock
            text: i18n("An interrupted run left a repository lock on this destination.")
            actions: [
                Kirigami.Action {
                    objectName: "destUnlockAction"
                    icon.name: "unlock-symbolic"
                    text: GuiHelpers.recoveryActionLabel("unlock_repository")
                    enabled: currentData !== null && !currentData.readOnly && !page.unlocking && appBackend.blocking_kind === ""
                    onTriggered: releaseLockDialog.open()
                },
                Kirigami.Action {
                    objectName: "destLockShowCommandAction"
                    icon.name: "utilities-terminal-symbolic"
                    text: Texts.label("show_command")
                    onTriggered: if (currentData) rootWindow.openShowCommandDialog(
                        appBackend.getCommandText("list_locks,cat_lock,unlock", "", destinationId),
                        currentData.name
                    )
                },
                Kirigami.Action {
                    objectName: "destStaleLockHelpAction"
                    icon.name: "help-contents-symbolic"
                    text: Texts.label("help")
                    onTriggered: rootWindow.openHelpForErrorKind("locked")
                }
            ]
        }

        RowLayout {
            objectName: "destUnlockingRow"
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            visible: page.unlocking

            Controls.BusyIndicator {
                objectName: "destUnlockingIndicator"
                running: visible
                Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                Accessible.name: destUnlockingLabel.text
            }

            Controls.Label {
                id: destUnlockingLabel
                objectName: "destUnlockingLabel"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: i18n("Removing lock…")
                Accessible.name: text
            }
        }

        LiteralMessage {
            objectName: "destPendingForgetBanner"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Warning
            visible: currentData !== null && currentData.pendingForgetCount > 0
            plainText: currentData
                ? i18np("%1 backup still waits for retention because the destination was locked.", "%1 backups still wait for retention because the destination was locked.", currentData.pendingForgetCount)
                : ""
            actions: [
                Kirigami.Action {
                    objectName: "runDestinationMaintenanceAction"
                    icon.name: "view-refresh-symbolic"
                    text: i18n("Apply Retention Now…")
                    enabled: currentData !== null && !currentData.readOnly && !currentData.busy && !page.unlocking && appBackend.daemon_usable
                    onTriggered: rootWindow.openRunMaintenanceDialog(destinationId)
                },
                Kirigami.Action {
                    objectName: "destPendingForgetShowCommandAction"
                    icon.name: "utilities-terminal-symbolic"
                    text: Texts.label("show_command")
                    onTriggered: if (currentData) rootWindow.openShowCommandDialog(
                        appBackend.getCommandText("forget_plan,forget_snapshots", "", destinationId),
                        currentData.name
                    )
                }
            ]
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            Kirigami.Icon {
                source: currentData ? currentData.statusIcon : "network-connect"
                color: rootWindow.iconColorFor(currentData ? currentData.statusColorKind : "text", page.Kirigami.Theme)
                Layout.preferredWidth: Kirigami.Units.iconSizes.small
                Layout.preferredHeight: Kirigami.Units.iconSizes.small
            }

            Controls.Label {
                text: currentData
                    ? i18n("%1 · %2 · %3", currentData.statusText, currentData.kindLabel, currentData.location)
                    : ""
                textFormat: Text.PlainText
                wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                Layout.fillWidth: true
            }
        }

        // The repository ID is shown as last read, also while the destination is unreachable;
        // the format version only while it is reachable.
        Controls.Label {
            objectName: "destRepositoryLabel"
            Layout.fillWidth: true
            textFormat: Text.PlainText
            visible: currentData !== null && currentData.repositoryId !== ""
            text: !currentData || currentData.repositoryId === ""
                ? ""
                : currentData.repositoryFormatVersion > 0
                    ? i18n("Repository %1 · Format version %2", currentData.repositoryId, currentData.repositoryFormatVersion)
                    : i18n("Repository %1", currentData.repositoryId)
            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
        }

        Kirigami.FormLayout {
            id: detailsForm
            Layout.fillWidth: true
            FormValueLabel {
                Kirigami.FormData.label: i18n("Type:")
                text: currentData ? currentData.kindLabel : ""
            }
            FormValueLabel {
                Kirigami.FormData.label: i18n("Location:")
                text: currentData ? currentData.location : ""
                textFormat: Text.PlainText
                // A path or address has no spaces to break at; it wraps within the column.
                wrapMode: Text.WrapAnywhere
            }
            FormValueLabel {
                visible: currentData !== null && currentData.kindName === "rest" && currentData.username !== ""
                Kirigami.FormData.label: Texts.label("username_label")
                text: currentData ? currentData.username : ""
                textFormat: Text.PlainText
                wrapMode: Text.WrapAnywhere
            }
            FormValueLabel {
                Kirigami.FormData.label: i18n("Backups:")
                text: currentData ? i18np("%1 configured backup", "%1 configured backups", currentData.backupCount) : ""
            }
            // Why «Remove Destination…» in the ⋮ menu is disabled.
            FormValueLabel {
                objectName: "destRemoveReasonLabel"
                visible: currentData !== null && currentData.backupCount > 0
                text: page.removeBlockedText
                labelOpacity: 0.75
            }
        }

        Kirigami.Heading {
            level: 3
            Layout.topMargin: Kirigami.Units.largeSpacing
            text: Texts.label("maintenance")
        }

        Kirigami.FormLayout {
            // Both blocks share one column for the labels.
            twinFormLayouts: [detailsForm]
            Layout.fillWidth: true

            FormValueLabel {
                objectName: "maintenanceStatusLabel"
                visible: currentData !== null && currentData.maintenanceStatusText !== ""
                Kirigami.FormData.label: Texts.label("status_label")
                text: currentData ? currentData.maintenanceStatusText : ""
            }
            FormValueLabel {
                Kirigami.FormData.label: i18n("Clean up:")
                text: currentData ? currentData.pruneSummary : ""
            }
            FormValueLabel {
                visible: currentData !== null && currentData.lastPruneAtText !== ""
                Kirigami.FormData.label: i18n("Last clean up:")
                text: currentData ? currentData.lastPruneAtText : ""
            }
            FormValueLabel {
                visible: currentData !== null && currentData.nextPruneAtText !== ""
                Kirigami.FormData.label: i18n("Next clean up:")
                text: currentData ? currentData.nextPruneAtText : ""
            }
            FormValueLabel {
                Kirigami.FormData.label: i18n("Verify:")
                text: currentData ? currentData.checkSummary : ""
            }
            FormValueLabel {
                visible: currentData !== null && currentData.lastCheckAtText !== ""
                Kirigami.FormData.label: i18n("Last verify:")
                text: currentData ? currentData.lastCheckAtText : ""
            }
            FormValueLabel {
                visible: currentData !== null && currentData.nextCheckAtText !== ""
                Kirigami.FormData.label: i18n("Next verify:")
                text: currentData ? currentData.nextCheckAtText : ""
            }
        }

        NavRow {
            id: editMaintenanceRow
            objectName: "editMaintenanceRow"
            effect: i18n("Edit maintenance schedule")
            iconSource: "tools-wizard-symbolic"
            labelText: i18n("Edit maintenance schedule")
            enabled: currentData !== null && !currentData.readOnly && appBackend.daemon_usable
            onClicked: {
                rootWindow.nextTriggerItem = editMaintenanceRow;
                rootWindow.openDestinationMaintenancePage(destinationId);
            }
        }

        Controls.Button {
            id: runDestinationMaintenanceButton
            objectName: "runDestinationMaintenanceButton"
            icon.name: "view-refresh-symbolic"
            text: Texts.label("run_maintenance_now_ellipsis")
            Accessible.name: text
            enabled: currentData !== null && !currentData.readOnly && !currentData.busy && !page.unlocking && appBackend.daemon_usable
            onClicked: rootWindow.openRunMaintenanceDialog(destinationId)
        }

        NavRow {
            id: foreignCleanupRow
            objectName: "foreignCleanupRow"
            effect: i18n("Remove foreign or orphaned snapshots")
            iconSource: "edit-clear-history-symbolic"
            labelText: foreignCleanupDialog.title
            enabled: currentData !== null && !currentData.readOnly && !currentData.busy && appBackend.daemon_usable
            onClicked: foreignCleanupDialog.openForDestination()
        }

        ForeignCleanupDialog {
            id: foreignCleanupDialog
            rootWindow: page.rootWindow
            appBackend: page.appBackend
            destinationId: page.destinationId
            destinationName: currentData ? currentData.name : ""
        }

        Kirigami.Heading {
            level: 3
            Layout.topMargin: Kirigami.Units.largeSpacing
            text: i18n("Security")
        }

        NavRow {
            id: recoveryKitRow
            objectName: "recoveryKitRow"
            effect: i18n("Open the recovery kit")
            iconSource: "dialog-password-symbolic"
            enabled: currentData !== null && !currentData.readOnly && !page.unlocking
            labelText: currentData && currentData.readOnly
                ? i18n("Not available (read-only)")
                : !page.kitStatus.has_kit
                    ? i18n("Kit missing")
                    : page.kitStatus.created !== ""
                        ? i18n("Recovery kit · created on %1", page.kitStatus.created)
                        : i18n("Recovery kit · Key ID %1", page.kitStatus.key_id)
            onClicked: page.openRecoveryKit()
        }

        Controls.ItemDelegate {
            id: updateSavedPasswordRow
            objectName: "updateSavedPasswordRow"
            Layout.fillWidth: true
            activeFocusOnTab: true
            readonly property bool shownSelected: highlighted || down
            text: GuiHelpers.recoveryActionLabel("update_stored_password")
            Accessible.name: text
            Accessible.description: i18n("The password was changed on another computer.")
            enabled: currentData !== null
                && !page.unlocking
                && appBackend.blocking_kind === ""
            onClicked: if (currentData) {
                rootWindow.openUpdatePasswordDialog(destinationId, currentData.name);
            }

            FocusRing {
                target: updateSavedPasswordRow
            }

            contentItem: RowLayout {
                spacing: Kirigami.Units.smallSpacing
                Kirigami.Icon {
                    source: "dialog-password-symbolic"
                    selected: updateSavedPasswordRow.shownSelected
                    Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                    Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    Controls.Label {
                        textFormat: Text.PlainText
                        text: updateSavedPasswordRow.text
                        color: updateSavedPasswordRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        wrapMode: Text.WordWrap
                        Layout.fillWidth: true
                    }
                    Controls.Label {
                        objectName: "updateSavedPasswordSubtitle"
                        textFormat: Text.PlainText
                        text: i18n("The password was changed on another computer.")
                        font: Kirigami.Theme.smallFont
                        opacity: updateSavedPasswordRow.shownSelected ? 1.0 : 0.75
                        color: updateSavedPasswordRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        wrapMode: Text.WordWrap
                        Layout.fillWidth: true
                    }
                }
            }
        }

        Controls.Label {
            objectName: "updateSavedPasswordReasonLabel"
            Layout.fillWidth: true
            textFormat: Text.PlainText
            wrapMode: Text.WordWrap
            visible: currentData !== null
                && (appBackend.blocking_kind !== "" || page.unlocking)
            text: !currentData
                ? ""
                : appBackend.blocking_kind !== ""
                    ? appBackend.blocking_message
                    : i18n("Wait until unlocking finishes.")
        }

        Controls.ItemDelegate {
            id: changeRepoPasswordRow
            objectName: "changeRepoPasswordRow"
            Layout.fillWidth: true
            activeFocusOnTab: true
            readonly property bool shownSelected: highlighted || down
            text: i18n("Change Repository Password…")
            Accessible.name: text
            Accessible.description: i18n("Set a new password. Other computers will need it too.")
            enabled: currentData !== null
                && !currentData.readOnly
                && !currentData.passwordViaEnv
                && !currentData.passwordRejected
                && !page.unlocking
                && !page.removingPendingDailyKey
                && appBackend.blocking_kind === ""
            onClicked: if (currentData) {
                rootWindow.openChangeRepoPasswordDialog(destinationId, currentData.name, page.kitStatus.has_kit);
            }

            FocusRing {
                target: changeRepoPasswordRow
            }

            contentItem: RowLayout {
                spacing: Kirigami.Units.smallSpacing
                Kirigami.Icon {
                    source: "dialog-password-symbolic"
                    selected: changeRepoPasswordRow.shownSelected
                    Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                    Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    Controls.Label {
                        textFormat: Text.PlainText
                        text: changeRepoPasswordRow.text
                        color: changeRepoPasswordRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        wrapMode: Text.WordWrap
                        Layout.fillWidth: true
                    }
                    Controls.Label {
                        objectName: "changeRepoPasswordSubtitle"
                        textFormat: Text.PlainText
                        text: i18n("Set a new password. Other computers will need it too.")
                        font: Kirigami.Theme.smallFont
                        opacity: changeRepoPasswordRow.shownSelected ? 1.0 : 0.75
                        color: changeRepoPasswordRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        wrapMode: Text.WordWrap
                        Layout.fillWidth: true
                    }
                }
            }
        }

        Controls.Label {
            objectName: "changeRepoPasswordReasonLabel"
            Layout.fillWidth: true
            visible: currentData !== null
                && (currentData.readOnly
                    || currentData.passwordViaEnv
                    || currentData.passwordRejected
                    || appBackend.blocking_kind !== ""
                    || page.unlocking
                    || page.removingPendingDailyKey)
            text: !currentData
                ? ""
                : currentData.readOnly
                    ? i18n("Not available for read-only destinations.")
                    : currentData.passwordViaEnv
                        ? i18n("Uses an environment variable – change via the shell environment.")
                        : currentData.passwordRejected
                            ? i18n("Update the saved password first.")
                            : appBackend.blocking_kind !== ""
                                ? appBackend.blocking_message
                                : page.unlocking
                                    ? i18n("Wait until unlocking finishes.")
                                    : i18n("Wait until the old key has been removed.")
            textFormat: Text.PlainText
            opacity: 0.75
            wrapMode: Text.WordWrap
        }

        LiteralMessage {
            objectName: "pendingOldDailyKeyBanner"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Warning
            visible: currentData !== null && currentData.pendingOldDailyKeyId !== ""
            plainText: currentData
                ? i18n("The new password is active, but the old key (%1) is still in the repository.", currentData.pendingOldDailyKeyShortId)
                : ""
            actions: [
                Kirigami.Action {
                    objectName: "removePendingOldDailyKeyAction"
                    icon.name: "list-remove-symbolic"
                    text: Texts.label("remove_old_key")
                    enabled: currentData !== null
                        && !currentData.readOnly
                        && !page.unlocking
                        && !page.removingPendingDailyKey
                        && appBackend.blocking_kind === ""
                    onTriggered: page.removePendingOldDailyKey()
                }
            ]
        }

        LiteralMessage {
            objectName: "removePendingOldDailyKeyError"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: page.removePendingDailyError !== ""
                && currentData !== null
                && currentData.pendingOldDailyKeyId !== ""
            plainText: page.removePendingDailyError
        }

        Kirigami.Heading {
            level: 3
            Layout.topMargin: Kirigami.Units.largeSpacing
            text: i18n("More")
        }

        NavRow {
            id: adoptBackupsRow
            objectName: "adoptBackupsRow"
            effect: i18n("Take backups over from this destination")
            iconSource: "document-import-symbolic"
            labelText: i18n("Take backups over from this destination")
            enabled: currentData !== null && !currentData.readOnly && !page.unlocking
            onClicked: page.openAdoptBackups()
        }
    }

    Component {
        id: recoveryKitComponent
        RecoveryKitPage {
            rootWindow: page.rootWindow
            appBackend: page.appBackend
        }
    }

    Component {
        id: adoptBackupsComponent
        AdoptBackupsPage {
            rootWindow: page.rootWindow
            appBackend: page.appBackend
        }
    }

    Kirigami.PromptDialog {
        id: releaseLockDialog
        objectName: "releaseLockDialog"
        readonly property bool cancelTakesFocus: true
        maximumWidth: Math.min(Kirigami.Units.gridUnit * 28, page.rootWindow.width - Kirigami.Units.largeSpacing * 4)
        title: i18n("Release Lock?")
        standardButtons: Kirigami.Dialog.Cancel
        customFooterActions: [
            DialogAction {
                objectName: "confirmReleaseLockAction"
                icon.name: "unlock-symbolic"
                text: i18n("Release Lock")
                enabled: page.currentData !== null && page.currentData.hasStaleLock && !page.currentData.readOnly && !page.unlocking && appBackend.blocking_kind === ""
                onTriggered: {
                    releaseLockDialog.close();
                    page.unlockDestination();
                }
            }
        ]
        footer: DialogFooter { dialog: releaseLockDialog }

        Controls.Label {
            objectName: "releaseLockMessageLabel"
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing
            Layout.bottomMargin: Kirigami.Units.largeSpacing
            visible: page.currentData !== null
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            text: page.currentData
                ? i18n("An interrupted run has locked the destination ‘%1’. While the lock remains, no backups are possible.", page.currentData.name)
                : ""
        }
    }
}
