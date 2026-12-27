// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

EditorPage {
    id: page
    objectName: "backupSourceEditPage"
    title: Texts.label("source")

    required property string backupId

    property var initialData: null
    property string sourcePath: ""
    property string detectedKindLabel: Texts.label("folder")
    property var nestedWarnings: []
    property var otherRepoWarnings: []
    property bool hydrating: false

    dirty: initialData !== null && sourcePath.trim() !== initialData.sourcePath
    readonly property bool valid: sourcePath.trim().length > 0
    readonly property bool metadataLoading: detectAnswer.waiting || nestedAnswer.waiting

    function refreshSourceMetadata() {
        var trimmed = sourcePath.trim();
        if (trimmed === "") {
            detectedKindLabel = Texts.label("folder");
            nestedWarnings = [];
            otherRepoWarnings = [];
            detectAnswer.pending = 0;
            nestedAnswer.pending = 0;
            return;
        }
        detectAnswer.track(appBackend.detectSource(trimmed));
        if (initialData) {
            nestedAnswer.track(appBackend.checkNestedSources(backupId, trimmed, initialData.destinationId));
            otherRepoWarnings = rootWindow.parseJsonOr(
                GuiHelpers.sourceRepositoriesInPath(backupId, trimmed, initialData.destinationId, ""),
                []
            );
        } else {
            otherRepoWarnings = [];
        }
    }

    // What the daemon finds at the path asked for last: the kind of source and the backups
    // whose sources nest with it.
    DaemonAnswer {
        id: detectAnswer
        backend: page.appBackend
        onAnswered: function(ok, result) {
            var det = ok ? page.rootWindow.parseJsonOr(result, null) : null;
            if (!det) return;
            if (det.kind === "drive") {
                page.detectedKindLabel = det.drive_label && det.drive_label !== ""
                    ? Texts.labelArgs("drive_with_label", [det.drive_label])
                    : Texts.label("drive");
            } else {
                page.detectedKindLabel = Texts.label("folder");
            }
        }
    }

    DaemonAnswer {
        id: nestedAnswer
        backend: page.appBackend
        onAnswered: function(ok, result) {
            page.nestedWarnings = page.rootWindow.parseJsonOr(result, []);
        }
    }

    // Shows the backup as the daemon has it now, with its revision.
    function reloadFromDaemon() {
        hydrating = true;
        initialData = rootWindow.findBackupData(backupId);
        revision = appBackend.backupRevision(backupId);
        if (initialData) {
            sourcePath = initialData.sourcePath;
            detectedKindLabel = initialData.sourceKindLabel;
        }
        hydrating = false;
        refreshSourceMetadata();
    }

    Component.onCompleted: reloadFromDaemon()

    // Saves; `done(ok)` runs once the daemon has answered.
    function commitSave(done) {
        if (!initialData || !valid || saving) {
            if (done) done(false);
            return;
        }
        saving = true;
        page.callDaemon(appBackend.updateBackupSource(backupId, sourcePath.trim(), page.revision), function(ok, answer) {
            saving = false;
            page.afterSave(ok, answer, page.reloadFromDaemon);
            if (ok) {
                initialData = rootWindow.findBackupData(backupId);
                refreshSourceMetadata();
                rootWindow.showToast(i18n("Source saved"));
            }
            if (done) done(ok);
        });
    }

    function saveForGuard(done) {
        commitSave(done);
    }

    actions: [
        Kirigami.Action {
            id: saveSourceAction
            objectName: "saveSourceAction"
            icon.name: "document-save-symbolic"
            text: Texts.label("save")
            enabled: page.dirty && page.valid && !page.saving && appBackend.daemon_usable
            onTriggered: confirmChangeDialog.open()
        },
        Kirigami.Action {
            id: closeSourceAction
            objectName: "closeSourceAction"
            icon.name: "window-close-symbolic"
            text: Texts.label("close")
            onTriggered: page.requestClose()
        }
    ]

    // Opens a new folder dialog at the source folder, else in the home folder; a dialog of its
    // own each time, as a dialog that was open once ignores a new `currentFolder`.
    function chooseSourceFolder() {
        folderDialog.createObject(page, {
            currentFolder: GuiHelpers.folderDialogStart(page.sourcePath)
        }).open();
    }

    Component {
        id: folderDialog

        FolderDialog {
            objectName: "sourceFolderDialog"
            title: Texts.label("choose_source_folder_title")
            onAccepted: {
                var reply = page.rootWindow.parseJsonOr(
                    GuiHelpers.localFolderFromUrl(selectedFolder.toString()),
                    null
                );
                if (reply && reply.path && reply.path.length > 0) {
                    page.sourcePath = reply.path;
                    page.refreshSourceMetadata();
                }
                destroy();
            }
            onRejected: destroy()
        }
    }

    Kirigami.PromptDialog {
        id: confirmChangeDialog
        objectName: "confirmChangeSourceDialog"
        title: i18n("Change Source?")
        subtitle: i18n("Your snapshots stay. The next backup reads the new folder completely. Please check exclude rules that use full paths.")
        standardButtons: Kirigami.Dialog.Cancel
        customFooterActions: [
            DialogAction {
                id: confirmSourceChangeAction
                objectName: "confirmSourceChangeAction"
                icon.name: "document-save-symbolic"
                text: i18n("Change Source")
                onTriggered: {
                    confirmChangeDialog.close();
                    page.commitSave();
                }
            }
        ]
        footer: DialogFooter { dialog: confirmChangeDialog }
    }

    unsavedObjectName: "unsavedSourceDialog"
    unsavedSubtitle: i18n("You have unsaved changes to the source folder.")
    extraDialogs: [confirmChangeDialog]

    onUnsavedSaveRequested: confirmChangeDialog.open()
    onUnsavedDiscardRequested: {
        if (page.initialData) {
            page.sourcePath = page.initialData.sourcePath;
            page.refreshSourceMetadata();
        }
        rootWindow.popSubPage();
    }

    ColumnLayout {
        width: parent.width
        spacing: Kirigami.Units.mediumSpacing

        LiteralMessage {
            id: driveUnmountedInfoBanner
            objectName: "driveUnmountedInfoBanner"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Information
            visible: page.initialData !== null && !page.dirty && page.initialData.sourceKind === "drive" && !page.initialData.available
            plainText: page.initialData && page.initialData.availabilityReason !== ""
                ? page.initialData.availabilityReason
                : i18n("The drive is not mounted; backups wait until it is mounted.")
        }

        LiteralMessage {
            id: sourceNestedWarningBanner
            objectName: "sourceNestedWarningBanner"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Warning
            visible: page.nestedWarnings.length > 0
            plainText: page.nestedWarnings.length > 0
                ? Texts.labelArgs("source_overlap", [page.nestedWarnings[0].other_backup_name,
                       page.nestedWarnings[0].other_source_path])
                : ""
        }

        LiteralMessage {
            id: sourceOtherRepoWarningBanner
            objectName: "sourceOtherRepoWarningBanner"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Warning
            visible: page.otherRepoWarnings.length > 0
            plainText: page.otherRepoWarnings.length > 0
                ? Texts.labelArgs("source_contains_repo", [page.otherRepoWarnings[0].destination_name])
                : ""
            actions: [
                Kirigami.Action {
                    objectName: "sourceExcludeOtherRepoAction"
                    text: Texts.label("exclude")
                    enabled: appBackend.daemon_usable
                    onTriggered: {
                        if (page.otherRepoWarnings.length === 0) return;
                        var rule = page.otherRepoWarnings[0].normalized_rule;
                        page.callDaemon(
                            appBackend.addExcludeFolderToBackup(backupId, rule, page.revision),
                            function(ok) {
                                if (ok) {
                                    page.revision = appBackend.backupRevision(backupId);
                                    page.refreshSourceMetadata();
                                }
                            }
                        );
                    }
                }
            ]
        }

        Kirigami.FormLayout {
            Layout.fillWidth: true

            FieldError {
                objectName: "sourcePathError"
                field: sourcePathField
                visible: !page.valid
                text: i18n("Source path must not be empty.")
                Kirigami.FormData.label: ""
            }

            RowLayout {
                Kirigami.FormData.label: i18n("Folder:")
                Layout.fillWidth: true

                Controls.TextField {
                    id: sourcePathField
                    objectName: "sourcePathField"
                    text: page.sourcePath
                    onTextChanged: {
                        if (!page.hydrating) {
                            page.sourcePath = text;
                            page.refreshSourceMetadata();
                        }
                    }
                    onAccepted: if (page.dirty && page.valid && appBackend.daemon_usable) confirmChangeDialog.open()
                    placeholderText: "/home/user"
                    Accessible.name: Texts.label("source_folder_path")
                    Layout.fillWidth: true
                }

                Controls.Button {
                    text: Texts.label("choose")
                    objectName: "chooseSourceFolderButton"
                    Accessible.name: Texts.label("choose_source_folder")
                    onClicked: page.chooseSourceFolder()
                }
            }

            Item {
                Kirigami.FormData.label: i18n("Kind:")
                implicitWidth: 0
                implicitHeight: detectedKindLbl.implicitHeight
                Layout.fillWidth: true

                Controls.Label {
                    id: detectedKindLbl
                    width: parent.width
                    text: page.detectedKindLabel
                    textFormat: Text.PlainText
                    wrapMode: Text.WordWrap
                }
            }
        }
    }
}
