// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Modal dialog that fetches a redacted diagnostic report from the daemon off the Qt thread and
// lets the user save it to a local file (`0600`, never overwriting existing files).
Kirigami.Dialog {
    id: dialog
    objectName: "diagnosticExportDialog"
    title: i18n("Export Diagnostics")
    standardButtons: Kirigami.Dialog.Close
    padding: Kirigami.Units.largeSpacing
    preferredWidth: Math.min(Kirigami.Units.gridUnit * 28, dialog.rootWindow ? dialog.rootWindow.width - Kirigami.Units.gridUnit * 2 : Kirigami.Units.gridUnit * 28)
    y: parent ? Math.max(0, Math.round((parent.height - implicitHeight) / 2)) : 0

    required property var rootWindow
    required property var appBackend

    property bool loading: false
    property string reportText: ""
    property string suggestedFilename: ""
    property string suggestedFileUrl: ""
    property string fetchError: ""
    property string saveError: ""
    property string savedMessage: ""

    Kirigami.Action {
        id: retryAction
        objectName: "diagnosticExportRetryAction"
        icon.name: "view-refresh-symbolic"
        text: Texts.label("retry")
        enabled: !dialog.loading
        onTriggered: dialog.openExport()
    }

    DaemonAnswer {
        id: daemonAnswer
        backend: dialog.appBackend
        onAnswered: function(ok, result) {
            dialog.loading = false;
            if (!dialog.opened && !dialog.visible) return;
            if (ok) {
                try {
                    var parsed = JSON.parse(result);
                    dialog.reportText = parsed.report || "";
                    dialog.suggestedFilename = parsed.suggestedFilename || dialog.appBackend.suggestedDiagnosticFilename();
                    dialog.suggestedFileUrl = parsed.suggestedFileUrl || "";
                    dialog.fetchError = "";
                } catch (err) {
                    dialog.reportText = "";
                    dialog.fetchError = String(err);
                }
            } else {
                dialog.reportText = "";
                dialog.fetchError = result;
            }
        }
    }

    function openExport() {
        dialog.fetchError = "";
        dialog.saveError = "";
        dialog.savedMessage = "";
        dialog.reportText = "";
        dialog.suggestedFileUrl = "";
        dialog.suggestedFilename = dialog.appBackend.suggestedDiagnosticFilename();
        dialog.loading = true;
        dialog.open();
        daemonAnswer.track(dialog.appBackend.fetchDiagnostics());
    }

    function saveTo(url) {
        if ((!dialog.opened && !dialog.visible) || dialog.reportText === "") return;
        var res;
        try {
            res = JSON.parse(dialog.appBackend.saveDiagnosticFile(url, dialog.reportText));
        } catch (err) {
            dialog.savedMessage = "";
            dialog.saveError = String(err);
            return;
        }
        if (res.status === "saved") {
            dialog.saveError = "";
            dialog.savedMessage = res.message || "";
        } else {
            dialog.savedMessage = "";
            dialog.saveError = res.message || "";
        }
    }

    onClosed: {
        if (daemonAnswer.pending !== 0) {
            dialog.appBackend.forgetDaemonCall(daemonAnswer.pending);
            daemonAnswer.pending = 0;
        }
        dialog.loading = false;
        Qt.callLater(function() {
            if (dialog.rootWindow) dialog.rootWindow.focusMainMenuButton();
        });
    }

    customFooterActions: [
        DialogAction {
            id: saveAction
            objectName: "diagnosticExportSaveAction"
            icon.name: "document-save-as-symbolic"
            text: Texts.label("save_as_file")
            enabled: !dialog.loading && dialog.reportText !== ""
            onTriggered: saveDialogComponent.createObject(dialog).open()
        }
    ]
    footer: DialogFooter { dialog: dialog }

    ColumnLayout {
        spacing: Kirigami.Units.largeSpacing

        Controls.Label {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            text: i18n("This file helps investigate issues. It includes settings, recent runs, and recent messages. Passwords and secret keys are removed.")
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            visible: dialog.loading

            Controls.BusyIndicator {
                running: dialog.loading
                implicitWidth: Kirigami.Units.iconSizes.smallMedium
                implicitHeight: Kirigami.Units.iconSizes.smallMedium
            }

            Controls.Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: i18n("Preparing diagnostic file…")
            }
        }

        LiteralMessage {
            id: statusMessage
            objectName: "diagnosticExportStatusMessage"
            Layout.fillWidth: true
            visible: dialog.fetchError !== "" || dialog.saveError !== "" || dialog.savedMessage !== ""
            type: (dialog.fetchError !== "" || dialog.saveError !== "")
                ? Kirigami.MessageType.Error
                : Kirigami.MessageType.Positive
            plainText: dialog.fetchError !== ""
                ? dialog.fetchError
                : (dialog.saveError !== "" ? dialog.saveError : dialog.savedMessage)
            actions: dialog.fetchError !== "" ? [retryAction] : []
        }
    }

    Component {
        id: saveDialogComponent

        FileDialog {
            objectName: "diagnosticExportSaveDialog"
            title: dialog.title
            fileMode: FileDialog.SaveFile
            // Existing files are refused on save rather than overwritten.
            options: FileDialog.DontConfirmOverwrite
            defaultSuffix: "txt"
            selectedFile: dialog.suggestedFileUrl
            nameFilters: [Texts.label("text_files_filter")]
            onAccepted: {
                dialog.saveTo(selectedFile.toString());
                destroy();
            }
            onRejected: destroy()
        }
    }
}
