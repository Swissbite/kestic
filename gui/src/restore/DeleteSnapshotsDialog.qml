// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Preview and confirmation dialog for deleting selected snapshots by ID (NFR-08).
// Loads `StartDeleteSnapshotsPreview` on open, cancels on close/Esc while running,
// warns when all snapshots of a backup would be removed, and keeps default focus on Cancel.
Kirigami.Dialog {
    id: dialog
    objectName: "deleteSnapshotsDialog"
    readonly property bool cancelTakesFocus: true
    title: i18n("Delete Snapshots")
    standardButtons: Kirigami.Dialog.NoButton
    modal: true
    padding: Kirigami.Units.largeSpacing

    required property var rootWindow
    required property var appBackend

    property string destinationId: ""
    property string destinationName: ""
    property var snapshotIds: []

    property string previewId: ""
    property int startRequest: 0
    property int pollRequest: 0
    property int deleteRequest: 0
    property bool previewLoading: false
    property bool previewReady: false
    property bool deleting: false
    property string errorText: ""
    property var previewSnapshots: []
    property var removesAllForBackups: []
    property bool hasEstimatedFreed: false
    property string estimatedFreedText: ""
    property string transparentCommand: ""

    signal deleted(string runId)
    signal closedDialog()

    function openForSnapshots(destId, destName, ids) {
        destinationId = destId;
        destinationName = destName;
        snapshotIds = ids;
        open();
        startPreview();
    }

    function startPreview() {
        previewId = "";
        previewSnapshots = [];
        removesAllForBackups = [];
        hasEstimatedFreed = false;
        estimatedFreedText = "";
        transparentCommand = "";
        errorText = "";
        previewReady = false;
        deleting = false;
        previewLoading = true;
        startRequest = appBackend.startDeleteSnapshotsPreview(
            destinationId,
            JSON.stringify(snapshotIds)
        );
    }

    function cancelOngoing() {
        pollTimer.stop();
        if (startRequest !== 0) {
            appBackend.forgetDaemonCall(startRequest);
            startRequest = 0;
        }
        if (previewLoading && previewId !== "") {
            appBackend.cancelDeleteSnapshotsPreview(previewId);
        }
        previewLoading = false;
    }

    function focusCancel() {
        if (footerLoader && footerLoader.buttonFor) {
            var cancelBtn = footerLoader.buttonFor(cancelAction);
            if (cancelBtn) cancelBtn.forceActiveFocus();
        }
    }

    onOpened: focusCancel()
    onRejected: cancelOngoing()
    onClosed: {
        cancelOngoing();
        dialog.closedDialog();
    }

    Timer {
        id: pollTimer
        interval: 250
        repeat: false
        onTriggered: {
            if (dialog.previewLoading && dialog.previewId !== "") {
                dialog.pollRequest = dialog.appBackend.pollDeleteSnapshotsPreview(dialog.previewId);
            }
        }
    }

    Connections {
        target: dialog.appBackend
        function onDaemonCallDone(request, ok, result) {
            if (request === dialog.startRequest) {
                dialog.startRequest = 0;
                if (!dialog.visible || !dialog.previewLoading) {
                    if (ok && result !== "") {
                        dialog.appBackend.cancelDeleteSnapshotsPreview(result);
                    }
                    return;
                }
                if (!ok || result === "") {
                    dialog.previewLoading = false;
                    dialog.errorText = dialog.appBackend.delete_preview_error !== ""
                        ? dialog.appBackend.delete_preview_error
                        : i18n("Failed to start delete preview.");
                    dialog.focusCancel();
                    return;
                }
                dialog.previewId = result;
                dialog.pollRequest = dialog.appBackend.pollDeleteSnapshotsPreview(result);
            } else if (request === dialog.pollRequest) {
                dialog.pollRequest = 0;
                if (!dialog.visible || !dialog.previewLoading) return;
                var st = (ok && result !== "")
                    ? dialog.rootWindow.parseJsonOr(result, null)
                    : null;
                if (!st) {
                    dialog.previewLoading = false;
                    dialog.errorText = dialog.appBackend.delete_preview_error !== ""
                        ? dialog.appBackend.delete_preview_error
                        : i18n("Failed to load delete preview.");
                    dialog.focusCancel();
                    return;
                }
                if (st.state === "running") {
                    pollTimer.start();
                } else if (st.state === "done" && st.result) {
                    dialog.previewLoading = false;
                    dialog.previewSnapshots = st.result.snapshots || [];
                    dialog.removesAllForBackups = st.result.removes_all_for_backups || [];
                    dialog.hasEstimatedFreed = !!st.result.has_estimated_freed;
                    dialog.estimatedFreedText = st.result.estimated_freed_text || "";
                    dialog.transparentCommand = st.result.transparent_command || "";
                    dialog.previewReady = true;
                    dialog.focusCancel();
                } else if (st.state === "cancelled") {
                    dialog.previewLoading = false;
                } else {
                    dialog.previewLoading = false;
                    dialog.errorText = dialog.appBackend.delete_preview_error !== ""
                        ? dialog.appBackend.delete_preview_error
                        : (st.error_detail || i18n("Failed to load delete preview."));
                    dialog.focusCancel();
                }
            } else if (request === dialog.deleteRequest) {
                dialog.deleteRequest = 0;
                dialog.deleting = false;
                if (!ok || result === "") {
                    dialog.errorText = dialog.appBackend.delete_preview_error !== ""
                        ? dialog.appBackend.delete_preview_error
                        : i18n("Failed to delete snapshots.");
                    dialog.previewReady = false;
                    dialog.focusCancel();
                    return;
                }
                dialog.deleted(result);
                dialog.close();
            }
        }
    }

    footer: DialogFooter {
        id: footerLoader
        dialog: dialog
    }

    customFooterActions: [
        DialogAction {
            id: confirmDeleteAction
            objectName: "confirmDeleteSnapshotsAction"
            icon.name: "edit-delete-symbolic"
            text: i18n("Delete Permanently")
            enabled: dialog.previewReady && !dialog.previewLoading && !dialog.deleting
            buttonRole: Controls.DialogButtonBox.DestructiveRole
            onTriggered: {
                dialog.deleting = true;
                dialog.errorText = "";
                dialog.deleteRequest = dialog.appBackend.deleteSnapshots(
                    dialog.destinationId,
                    JSON.stringify(dialog.snapshotIds),
                    dialog.previewId
                );
            }
        },
        DialogAction {
            id: cancelAction
            objectName: "cancelDeleteSnapshotsAction"
            text: Texts.label("cancel")
            buttonRole: Controls.DialogButtonBox.RejectRole
            onTriggered: {
                dialog.cancelOngoing();
                dialog.close();
            }
        }
    ]

    ColumnLayout {
        implicitWidth: Math.min(dialog.parent ? dialog.parent.width - Kirigami.Units.gridUnit * 4 : Kirigami.Units.gridUnit * 28,
                                Kirigami.Units.gridUnit * 28)
        spacing: Kirigami.Units.mediumSpacing

        Kirigami.LoadingPlaceholder {
            objectName: "deleteSnapshotsLoading"
            Layout.fillWidth: true
            visible: dialog.previewLoading
            text: i18n("Calculating space to be freed…")
        }

        LiteralMessage {
            objectName: "deleteSnapshotsError"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: !dialog.previewLoading && dialog.errorText !== ""
            plainText: dialog.errorText
            actions: [
                Kirigami.Action {
                    text: Texts.label("retry")
                    onTriggered: dialog.startPreview()
                },
                Kirigami.Action {
                    icon.name: "help-contents-symbolic"
                    visible: dialog.appBackend.delete_preview_error_kind !== ""
                    text: Texts.label("help")
                    onTriggered: dialog.rootWindow.openHelpForErrorKind(dialog.appBackend.delete_preview_error_kind)
                }
            ]
        }

        LiteralMessage {
            objectName: "deleteAllSnapshotsWarning"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Warning
            visible: dialog.previewReady && dialog.removesAllForBackups.length > 0
            plainText: dialog.removesAllForBackups.length > 0
                ? i18n("This deletes all remaining snapshots of: %1.",
                    dialog.removesAllForBackups.map(function(w) { return w.backup_name; }).join(", "))
                : ""
        }

        Controls.Label {
            objectName: "deleteSnapshotsConsequence"
            Layout.fillWidth: true
            visible: dialog.previewReady
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            text: i18np(
                "1 snapshot will be permanently deleted from %2. This cannot be undone.",
                "%1 snapshots will be permanently deleted from %2. This cannot be undone.",
                dialog.snapshotIds.length,
                dialog.destinationName
            )
        }

        Controls.Label {
            objectName: "deleteSnapshotsFreedSpace"
            Layout.fillWidth: true
            visible: dialog.previewReady
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            font.bold: true
            text: dialog.hasEstimatedFreed
                ? i18n("Estimated space freed: %1", dialog.estimatedFreedText)
                : i18n("Estimated space freed: unknown")
        }

        ColumnLayout {
            Layout.fillWidth: true
            visible: dialog.previewReady && dialog.previewSnapshots.length > 0
            spacing: Kirigami.Units.smallSpacing

            Repeater {
                model: dialog.previewSnapshots
                delegate: RowLayout {
                    required property var modelData
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing

                    Controls.Label {
                        Layout.fillWidth: true
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        text: Texts.labelArgs("two_parts", [modelData.backup_name, modelData.time_display])
                    }
                    Controls.Label {
                        visible: dialog.appBackend.expert_mode
                        textFormat: Text.PlainText
                        font: Kirigami.Theme.fixedWidthFont
                        opacity: 0.75
                        text: modelData.short_id
                    }
                }
            }
        }

        Controls.Button {
            objectName: "deleteSnapshotsShowCommandButton"
            visible: dialog.previewReady && dialog.transparentCommand !== ""
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            Accessible.name: Texts.label("show_command")
            onClicked: dialog.rootWindow.openShowCommandDialog(dialog.transparentCommand, "")
        }
    }
}
