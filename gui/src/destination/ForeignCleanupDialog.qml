// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Guided cleanup dialog for foreign Kestic backups and orphaned metadata snapshots.
Kirigami.Dialog {
    id: dialog
    objectName: "foreignCleanupDialog"
    parent: Controls.Overlay.overlay
    modal: true
    anchors.centerIn: parent
    readonly property bool cancelTakesFocus: true
    title: i18n("Clean up foreign snapshots")
    standardButtons: Kirigami.Dialog.NoButton
    padding: Kirigami.Units.largeSpacing

    required property var rootWindow
    required property var appBackend
    required property string destinationId
    required property string destinationName

    property bool loadingInventory: false
    property string inventoryError: ""
    property var foreignGroups: []
    property var orphanedMetaGroups: []
    property var selectedForeignIds: []
    property var selectedOrphanedIds: []

    property bool inPreviewStep: false
    property bool previewLoading: false
    property int inventoryRequest: 0
    property int startRequest: 0
    property int pollRequest: 0
    property int executeRequest: 0
    property string previewId: ""
    property var previewResult: null
    property string previewError: ""
    property bool executing: false

    function resetState() {
        loadingInventory = false;
        inventoryError = "";
        foreignGroups = [];
        orphanedMetaGroups = [];
        selectedForeignIds = [];
        selectedOrphanedIds = [];
        inPreviewStep = false;
        previewLoading = false;
        inventoryRequest = 0;
        startRequest = 0;
        pollRequest = 0;
        executeRequest = 0;
        previewId = "";
        previewResult = null;
        previewError = "";
        executing = false;
    }

    function openForDestination() {
        resetState();
        loadingInventory = true;
        open();
        inventoryRequest = appBackend.loadForeignCleanupInventory(destinationId);
    }

    function focusCancel() {
        if (!dialog.visible) return;
        if (footer && footer.buttonFor) {
            var cancelBtn = footer.buttonFor(cancelAction);
            if (cancelBtn) cancelBtn.forceActiveFocus();
        }
    }

    function cancelOngoing() {
        pollTimer.stop();
        if (inventoryRequest !== 0) {
            GuiHelpers.forgetDaemonCall(inventoryRequest);
            inventoryRequest = 0;
        }
        if (startRequest !== 0) {
            GuiHelpers.forgetDaemonCall(startRequest);
            startRequest = 0;
        }
        if (pollRequest !== 0) {
            GuiHelpers.forgetDaemonCall(pollRequest);
            pollRequest = 0;
        }
        if (executeRequest !== 0) {
            GuiHelpers.forgetDaemonCall(executeRequest);
            executeRequest = 0;
        }
        if (previewLoading && previewId !== "") {
            GuiHelpers.cancelForeignCleanupPreview(previewId);
        }
        loadingInventory = false;
        previewLoading = false;
        executing = false;
    }

    function toggleId(listProp, idStr, checked) {
        var next = listProp.slice();
        var idx = next.indexOf(idStr);
        if (checked && idx < 0) next.push(idStr);
        else if (!checked && idx >= 0) next.splice(idx, 1);
        return next;
    }

    function startPreview() {
        if (selectedForeignIds.length === 0 && selectedOrphanedIds.length === 0) return;
        inPreviewStep = true;
        previewLoading = true;
        previewError = "";
        previewResult = null;
        previewId = "";
        pollRequest = 0;
        startRequest = appBackend.startForeignCleanupPreview(
            destinationId,
            JSON.stringify(selectedForeignIds),
            JSON.stringify(selectedOrphanedIds)
        );
        if (startRequest === 0) {
            previewLoading = false;
            previewError = appBackend.foreign_cleanup_preview_error || i18n("Preview failed");
            focusCancel();
        }
    }

    onOpened: focusCancel()
    onRejected: cancelOngoing()
    onClosed: cancelOngoing()

    Connections {
        target: appBackend
        function onForeignCleanupInventoryReady(requestId, destId, invJson, errMsg) {
            if (requestId !== dialog.inventoryRequest || !dialog.visible || destId !== dialog.destinationId) return;
            dialog.inventoryRequest = 0;
            dialog.loadingInventory = false;
            dialog.inventoryError = errMsg;
            if (errMsg === "") {
                var parsed = rootWindow.parseJsonOr(invJson, {});
                dialog.foreignGroups = parsed.foreign_backups || [];
                dialog.orphanedMetaGroups = parsed.orphaned_meta || [];
            }
        }
        function onDaemonCallDone(requestId, ok, payload) {
            if (requestId === dialog.startRequest) {
                dialog.startRequest = 0;
                if (!dialog.visible || !dialog.previewLoading) {
                    if (ok && payload !== "") {
                        GuiHelpers.cancelForeignCleanupPreview(payload);
                    }
                    return;
                }
                if (ok && payload !== "") {
                    dialog.previewId = payload;
                    dialog.pollRequest = appBackend.pollForeignCleanupPreview(dialog.previewId);
                    if (dialog.pollRequest === 0) {
                        dialog.previewLoading = false;
                        dialog.previewError = appBackend.foreign_cleanup_preview_error || i18n("Preview failed");
                        dialog.focusCancel();
                    }
                } else {
                    dialog.previewLoading = false;
                    dialog.previewError = appBackend.foreign_cleanup_preview_error || i18n("Preview failed");
                    dialog.focusCancel();
                }
                return;
            }
            if (requestId === dialog.pollRequest) {
                dialog.pollRequest = 0;
                if (!dialog.visible || !dialog.previewLoading) return;
                if (ok && payload !== "") {
                    var st = rootWindow.parseJsonOr(payload, {});
                    if (st.state === "running") {
                        pollTimer.restart();
                    } else if (st.state === "done") {
                        dialog.previewLoading = false;
                        dialog.previewResult = st.result;
                        dialog.focusCancel();
                    } else {
                        dialog.previewLoading = false;
                        dialog.previewError = appBackend.foreign_cleanup_preview_error || st.error_detail || i18n("Preview failed");
                        dialog.focusCancel();
                    }
                } else {
                    dialog.previewLoading = false;
                    dialog.previewError = appBackend.foreign_cleanup_preview_error || i18n("Preview failed");
                    dialog.focusCancel();
                }
                return;
            }
            if (requestId === dialog.executeRequest) {
                dialog.executeRequest = 0;
                if (!dialog.visible || !dialog.executing) return;
                dialog.executing = false;
                if (ok && payload !== "") {
                    rootWindow.showToast(i18n("Foreign snapshot cleanup started"));
                    dialog.close();
                } else {
                    dialog.previewError = appBackend.foreign_cleanup_preview_error || i18n("Cleanup failed");
                    dialog.focusCancel();
                }
            }
        }
    }

    Timer {
        id: pollTimer
        interval: 250
        repeat: false
        onTriggered: {
            if (dialog.visible && dialog.previewLoading && dialog.previewId !== "") {
                dialog.pollRequest = appBackend.pollForeignCleanupPreview(dialog.previewId);
                if (dialog.pollRequest === 0) {
                    dialog.previewLoading = false;
                    dialog.previewError = appBackend.foreign_cleanup_preview_error || i18n("Preview failed");
                    dialog.focusCancel();
                }
            }
        }
    }

    customFooterActions: [
        DialogAction {
            id: showCommandAction
            objectName: "foreignCleanupShowCommandAction"
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            enabled: dialog.inPreviewStep && dialog.previewResult !== null
            onTriggered: rootWindow.openShowCommandDialog(
                dialog.previewResult.transparent_command,
                dialog.destinationName
            )
        },
        DialogAction {
            id: primaryAction
            objectName: "foreignCleanupConfirmAction"
            icon.name: dialog.inPreviewStep ? "edit-delete-symbolic" : "view-preview-symbolic"
            text: dialog.inPreviewStep ? i18n("Delete Foreign Snapshots") : Texts.label("preview")
            buttonRole: dialog.inPreviewStep
                ? Controls.DialogButtonBox.DestructiveRole
                : Controls.DialogButtonBox.AcceptRole
            enabled: dialog.inPreviewStep
                ? (!dialog.previewLoading && dialog.previewResult !== null && !dialog.executing)
                : (!dialog.loadingInventory && (dialog.selectedForeignIds.length > 0 || dialog.selectedOrphanedIds.length > 0))
            onTriggered: {
                if (!dialog.inPreviewStep) {
                    dialog.startPreview();
                } else {
                    dialog.executing = true;
                    dialog.executeRequest = appBackend.executeForeignCleanup(
                        dialog.destinationId,
                        JSON.stringify(dialog.selectedForeignIds),
                        JSON.stringify(dialog.selectedOrphanedIds),
                        dialog.previewId
                    );
                    if (dialog.executeRequest === 0) {
                        dialog.executing = false;
                        dialog.previewError = appBackend.foreign_cleanup_preview_error || i18n("Cleanup failed");
                        dialog.focusCancel();
                    }
                }
            }
        },
        DialogAction {
            id: cancelAction
            objectName: "foreignCleanupCancelAction"
            icon.name: "dialog-cancel-symbolic"
            text: Texts.label("cancel")
            buttonRole: Controls.DialogButtonBox.RejectRole
        }
    ]
    footer: DialogFooter { id: footerRoot; dialog: dialog }

    ColumnLayout {
        implicitWidth: Math.min(Kirigami.Units.gridUnit * 28, Math.max(Kirigami.Units.gridUnit * 18, rootWindow.width - Kirigami.Units.largeSpacing * 4))
        spacing: Kirigami.Units.mediumSpacing

        RowLayout {
            visible: dialog.loadingInventory || dialog.previewLoading
            spacing: Kirigami.Units.smallSpacing
            Controls.BusyIndicator {
                running: dialog.loadingInventory || dialog.previewLoading
                implicitWidth: Kirigami.Units.iconSizes.smallMedium
                implicitHeight: Kirigami.Units.iconSizes.smallMedium
            }
            Controls.Label {
                text: dialog.loadingInventory ? i18n("Loading foreign snapshots…") : i18n("Calculating cleanup preview…")
                textFormat: Text.PlainText
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
        }

        LiteralMessage {
            objectName: "foreignCleanupErrorBanner"
            visible: dialog.inventoryError !== "" || dialog.previewError !== ""
            type: Kirigami.MessageType.Error
            plainText: dialog.inventoryError !== "" ? dialog.inventoryError : dialog.previewError
            Layout.fillWidth: true
        }

        Controls.Label {
            visible: !dialog.inPreviewStep && !dialog.loadingInventory && dialog.inventoryError === ""
                && dialog.foreignGroups.length === 0 && dialog.orphanedMetaGroups.length === 0
            text: i18n("No foreign backups or orphaned metadata snapshots were found on this destination.")
            textFormat: Text.PlainText
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }

        // Selection step
        ColumnLayout {
            visible: !dialog.inPreviewStep && !dialog.loadingInventory
                && (dialog.foreignGroups.length > 0 || dialog.orphanedMetaGroups.length > 0)
            spacing: Kirigami.Units.smallSpacing
            Layout.fillWidth: true

            Controls.Label {
                text: i18n("Select the foreign backups or orphaned metadata snapshots to remove permanently from this destination:")
                textFormat: Text.PlainText
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }

            Controls.ScrollView {
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(selectionList.contentHeight + Kirigami.Units.smallSpacing, Kirigami.Units.gridUnit * 12)
                Controls.ScrollBar.horizontal.policy: Controls.ScrollBar.AlwaysOff

                KeyboardList {
                    id: selectionList
                    objectName: "foreignCleanupSelectionList"
                    model: {
                        var items = [];
                        for (var i = 0; i < dialog.foreignGroups.length; ++i) {
                            var fg = dialog.foreignGroups[i];
                            items.push({
                                kind: "foreign",
                                itemId: fg.backup_id,
                                label: i18np(
                                    "%1 snapshot · %2 (%3)",
                                    "%1 snapshots · %2 (%3)",
                                    fg.snapshot_count,
                                    fg.backup_id,
                                    fg.hostnames.length > 0 ? fg.hostnames.join(", ") : i18n("unknown computer")
                                )
                            });
                        }
                        for (var j = 0; j < dialog.orphanedMetaGroups.length; ++j) {
                            var og = dialog.orphanedMetaGroups[j];
                            items.push({
                                kind: "orphaned_meta",
                                itemId: og.old_backup_id,
                                label: i18n("Orphaned metadata of %1 (adopted by %2)", og.old_backup_id, og.adopted_by_backup_id)
                            });
                        }
                        return items;
                    }
                    delegate: Controls.CheckDelegate {
                        id: cleanupDelegate
                        required property var modelData
                        required property int index
                        objectName: modelData.kind === "foreign"
                            ? "foreignBackupCheck_" + modelData.itemId
                            : "orphanedMetaCheck_" + modelData.itemId
                        width: ListView.view.width
                        focusPolicy: Qt.ClickFocus
                        checked: modelData.kind === "foreign"
                            ? dialog.selectedForeignIds.indexOf(modelData.itemId) >= 0
                            : dialog.selectedOrphanedIds.indexOf(modelData.itemId) >= 0
                        text: modelData.label
                        Accessible.name: text
                        Controls.ToolTip.visible: false
                        WrappedToolTip {
                            id: cleanupTip
                            visible: {
                                var hovered = cleanupDelegate.hovered;
                                var focused = cleanupDelegate.visualFocus;
                                return (hovered || focused) && cleanupLabel.truncated;
                            }
                            text: modelData.label
                        }
                        contentItem: Controls.Label {
                            id: cleanupLabel
                            readonly property bool shownSelected: (cleanupDelegate.pressed && !cleanupDelegate.checked) || cleanupDelegate.highlighted
                            text: modelData.label
                            textFormat: Text.PlainText
                            elide: Text.ElideRight
                            verticalAlignment: Text.AlignVCenter
                            color: shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        }
                        onToggled: {
                            if (modelData.kind === "foreign") {
                                dialog.selectedForeignIds = dialog.toggleId(dialog.selectedForeignIds, modelData.itemId, checked);
                            } else {
                                dialog.selectedOrphanedIds = dialog.toggleId(dialog.selectedOrphanedIds, modelData.itemId, checked);
                            }
                        }
                    }
                }
            }
        }

        // Preview step
        ColumnLayout {
            visible: dialog.inPreviewStep && dialog.previewResult !== null
            spacing: Kirigami.Units.smallSpacing
            Layout.fillWidth: true

            LiteralMessage {
                visible: true
                type: Kirigami.MessageType.Warning
                plainText: i18np(
                    "%1 snapshot will be permanently deleted from this destination. Deleted snapshots cannot be restored.",
                    "%1 snapshots will be permanently deleted from this destination. Deleted snapshots cannot be restored.",
                    dialog.previewResult ? dialog.previewResult.total_snapshot_count : 0
                )
                Layout.fillWidth: true
            }

            Repeater {
                model: dialog.previewResult ? dialog.previewResult.selected_foreign_backups : []
                delegate: Controls.Label {
                    required property var modelData
                    objectName: "foreignPreviewGroup_" + modelData.backup_id
                    text: i18np(
                        "• %1 snapshot · %2 (%3)",
                        "• %1 snapshots · %2 (%3)",
                        modelData.snapshot_count,
                        modelData.backup_id,
                        modelData.hostnames.length > 0 ? modelData.hostnames.join(", ") : i18n("unknown computer")
                    )
                    textFormat: Text.PlainText
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }
            }

            Repeater {
                model: dialog.previewResult ? dialog.previewResult.selected_orphaned_meta : []
                delegate: Controls.Label {
                    required property var modelData
                    objectName: "orphanedMetaPreview_" + modelData.old_backup_id
                    text: i18n("• Orphaned metadata of %1 (adopted by %2)", modelData.old_backup_id, modelData.adopted_by_backup_id)
                    textFormat: Text.PlainText
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }
            }

            Controls.Label {
                visible: dialog.previewResult && dialog.previewResult.has_estimated_freed
                text: dialog.previewResult ? i18n("Estimated freed space: %1", dialog.previewResult.estimated_freed_text) : ""
                textFormat: Text.PlainText
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
        }

        Controls.Button {
            objectName: "foreignCleanupBackButton"
            visible: dialog.inPreviewStep && !dialog.previewLoading
            icon.name: "go-previous-symbolic"
            text: Texts.label("back")
            enabled: !dialog.executing
            Accessible.name: Texts.label("back")
            onClicked: {
                dialog.cancelOngoing();
                dialog.inPreviewStep = false;
                dialog.previewResult = null;
                dialog.previewError = "";
                dialog.focusCancel();
            }
        }
    }
}
