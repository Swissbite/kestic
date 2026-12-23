// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

Kirigami.Dialog {
    id: dialog
    objectName: "runMaintenanceDialog"
    // Maintenance removes data for good: «Cancel» takes the focus.
    readonly property bool cancelTakesFocus: true
    title: i18n("Run Maintenance?")
    standardButtons: Kirigami.Dialog.Cancel
    padding: Kirigami.Units.largeSpacing

    required property var rootWindow
    required property var appBackend

    property string destId: ""
    property string destName: ""
    property int pendingForgetCount: 0
    property string pruneSummary: ""
    property string checkSummary: ""
    property string previewSummaryText: ""
    property bool previewSettled: false
    property bool previewFailed: false
    property var currentDest: null

    function refreshDest() {
        var d = dialog.destId !== "" ? dialog.rootWindow.findDestinationData(dialog.destId) : null;
        dialog.currentDest = d;
        if (d) {
            dialog.destName = d.name;
            dialog.pendingForgetCount = d.pendingForgetCount;
            dialog.pruneSummary = d.pruneSummary;
            dialog.checkSummary = d.checkSummary;
        }
    }

    function openForDestination(destinationId) {
        if (!destinationId) {
            return;
        }
        dialog.destId = destinationId;
        dialog.destName = "";
        dialog.pendingForgetCount = 0;
        dialog.pruneSummary = "";
        dialog.checkSummary = "";
        dialog.refreshDest();
        dialog.previewSummaryText = "";
        dialog.previewSettled = false;
        dialog.previewFailed = false;
        dialog.open();
        dialog.appBackend.previewDestinationMaintenance(destinationId);
    }

    Connections {
        target: dialog.appBackend
        function onModelsUpdated() {
            if (dialog.visible) {
                dialog.refreshDest();
            }
        }
        function onMaintenancePreviewReady(dId, summaryJson, errorMessage) {
            if (!dialog.visible || dId !== dialog.destId) {
                return;
            }
            dialog.previewSettled = true;
            if (errorMessage !== "") {
                dialog.previewFailed = true;
                dialog.previewSummaryText = errorMessage;
            } else {
                dialog.previewFailed = false;
                dialog.previewSummaryText = dialog.appBackend.maintenancePreviewText(summaryJson);
            }
        }
    }

    customFooterActions: [
        DialogAction {
            objectName: "runMaintenanceShowCommandAction"
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            onTriggered: dialog.rootWindow.openShowCommandDialog(
                dialog.appBackend.getCommandText(
                    dialog.pendingForgetCount > 0
                        ? "forget_plan,forget_snapshots,prune,check"
                        : "prune,check",
                    "",
                    dialog.destId
                ),
                dialog.destName
            )
        },
        DialogAction {
            id: confirmRunMaintenanceAction
            objectName: "confirmRunMaintenanceAction"
            icon.name: "view-refresh-symbolic"
            text: i18n("Run Maintenance")
            enabled: dialog.previewSettled
                && !dialog.appBackend.maintenance_preview_loading
                && dialog.appBackend.daemon_usable
                && dialog.currentDest !== null
                && !dialog.currentDest.readOnly
                && !dialog.currentDest.busy
            onTriggered: {
                dialog.close();
                dialog.appBackend.runDestinationMaintenance(dialog.destId);
            }
        }
    ]
    footer: DialogFooter { dialog: dialog }

    ColumnLayout {
        implicitWidth: Math.min(
            Kirigami.Units.gridUnit * 26,
            Math.max(Kirigami.Units.gridUnit * 18, dialog.rootWindow.width - Kirigami.Units.largeSpacing * 4)
        )
        spacing: Kirigami.Units.mediumSpacing

        Controls.Label {
            objectName: "runMaintenanceDestinationLabel"
            visible: dialog.destName !== ""
            text: Texts.labelArgs("destination_colon", [dialog.destName])
            textFormat: Text.PlainText
            font.bold: true
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }

        Controls.Label {
            objectName: "runMaintenanceConsequenceLabel"
            text: i18n("Maintenance applies pending retention rules and removes unused data on the destination. Removing snapshots and data cannot be undone.")
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }

        Controls.Label {
            objectName: "runMaintenancePendingLabel"
            visible: dialog.pendingForgetCount > 0
            text: i18np(
                "%1 backup has pending retention cleanup.",
                "%1 backups have pending retention cleanup.",
                dialog.pendingForgetCount
            )
            textFormat: Text.PlainText
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }

        Controls.Label {
            objectName: "runMaintenanceScheduleLabel"
            visible: dialog.pruneSummary !== "" || dialog.checkSummary !== ""
            text: dialog.pruneSummary !== "" && dialog.checkSummary !== ""
                ? Texts.labelArgs("clean_up_and_verify_summary", [dialog.pruneSummary, dialog.checkSummary])
                : (dialog.pruneSummary !== ""
                    ? i18n("Clean up: %1", dialog.pruneSummary)
                    : i18n("Verify: %1", dialog.checkSummary))
            textFormat: Text.PlainText
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
            opacity: 0.85
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            visible: dialog.appBackend.maintenance_preview_loading

            Controls.BusyIndicator {
                running: dialog.appBackend.maintenance_preview_loading
                implicitWidth: Kirigami.Units.iconSizes.smallMedium
                implicitHeight: Kirigami.Units.iconSizes.smallMedium
                Accessible.name: Texts.label("loading")
            }

            Controls.Label {
                text: Texts.label("loading")
                Layout.fillWidth: true
            }
        }

        Controls.Label {
            objectName: "runMaintenancePreviewSummaryLabel"
            visible: !dialog.appBackend.maintenance_preview_loading
            text: dialog.previewSummaryText
            textFormat: Text.PlainText
            font.bold: true
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }
    }
}
