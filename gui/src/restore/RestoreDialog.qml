// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Dialog «Restore n items»: where to (a new folder by default, the original location or a
// chosen folder) and, at the original location or in a folder with content, what happens to
// existing files. The preview runs on its own; «Restore Now» stays disabled until it is done.
// Overwriting names the consequence and turns the button into «Overwrite and Restore».
Kirigami.Dialog {
    id: dialog
    objectName: "restoreDialog"
    title: dialog.model ? dialog.model.title : ""
    // «Cancel» is a footer action like «Restore Now», before it, so both stand in the order they
    // show, also for Tab; the close button of the header follows «Restore Now» in the Tab cycle.
    standardButtons: Kirigami.Dialog.NoButton
    padding: Kirigami.Units.largeSpacing
    // Centred by its content height: positioning the popup may adjust `height`, which the
    // default binding of `y` reads.
    y: parent ? Math.max(0, Math.round((parent.height - implicitHeight) / 2)) : 0

    required property var model
    required property var rootWindow
    required property var appBackend
    property string destinationId: ""
    property bool listShown: false
    // The width of the longest outcome text of the preview list.
    property int outcomeColumnWidth: 0

    // Full path shown on hover when an elided path label does not fit; plain text so markup or
    // ampersands in folder names are shown literally.
    component PathToolTip: Controls.ToolTip {
        id: pathTip
        property bool wantOpen: false
        visible: false
        Timer {
            id: showTimer
            interval: Kirigami.Units.toolTipDelay
            onTriggered: if (pathTip.wantOpen) pathTip.open()
        }
        onWantOpenChanged: {
            if (wantOpen) {
                showTimer.restart();
            } else {
                showTimer.stop();
                close();
            }
        }
        contentItem: Item {
            readonly property real maxTextWidth: Math.max(
                Kirigami.Units.gridUnit * 10,
                Math.min(Kirigami.Units.gridUnit * 24, dialog.width - Kirigami.Units.gridUnit * 2)
            )
            implicitWidth: Math.min(maxTextWidth, Math.ceil(Math.max(tipMetrics.advanceWidth, tipMetrics.boundingRect.width)))
            implicitHeight: tipLabel.implicitHeight

            TextMetrics {
                id: tipMetrics
                font: pathTip.font
                text: pathTip.text
            }

            Controls.Label {
                id: tipLabel
                width: parent.width
                text: pathTip.text
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                font: pathTip.font
                color: Kirigami.Theme.textColor
                Kirigami.Theme.colorSet: pathTip.Kirigami.Theme.colorSet
            }
        }
    }

    TextMetrics {
        id: outcomeMetrics
        font: Kirigami.Theme.defaultFont
    }

    Component.onCompleted: {
        var texts = dialog.model.outcomeTexts();
        var widest = 0;
        for (var i = 0; i < texts.length; ++i) {
            outcomeMetrics.text = texts[i];
            widest = Math.max(widest, outcomeMetrics.advanceWidth);
        }
        outcomeColumnWidth = Math.ceil(widest);
    }
    // The folder chooser returned a network folder (smb://, sftp://…), which is no target.
    property bool networkFolderRefused: false

    // Takes the folder the chooser returned. A local folder (also one mounted from the network
    // through fstab or systemd) becomes the target; restic writes only to local paths, so for a
    // network URL the dialog says so and keeps its target, without asking the daemon.
    function chooseFolderUrl(url) {
        var text = url.toString();
        if (text === "") {
            return;
        }
        var reply = dialog.rootWindow.parseJsonOr(
            dialog.appBackend.localFolderFromUrl(text),
            null
        );
        if (!reply || !reply.path || reply.path.length === 0) {
            networkFolderRefused = true;
            return;
        }
        networkFolderRefused = false;
        dialog.model.chooseFolder(reply.path);
    }

    // The list that gets the focus back when the dialog closes: the dialog may open from a
    // context menu, whose item is gone by then.
    property var returnFocusList: null

    // Opens the dialog for `selection` (absolute snapshot paths, empty = the whole snapshot);
    // `focusList` (optional) gets the focus back on its current row afterwards.
    function openFor(destinationId, snapshotId, selection, focusList) {
        dialog.destinationId = destinationId;
        returnFocusList = focusList || null;
        kindChips.uncheckAll();
        listShown = false;
        networkFolderRefused = false;
        previewFilter.resetFilter();
        model.open(destinationId, snapshotId, selection);
        open();
    }

    // The folder the files go to, and what restoring there does: the screen reader reads them
    // as the description of the options and of the confirming button.
    readonly property string targetFolder: dialog.model
        ? (dialog.model.target_original ? dialog.model.original_dir : dialog.model.target_dir)
        : ""
    readonly property string consequence: {
        if (!dialog.model || dialog.model.state !== "done") return "";
        if (dialog.model.overwrites) return dialog.model.summary_text + ". " + dialog.model.consequence_text;
        if (dialog.model.preview_required) return dialog.model.summary_text;
        return i18n("Everything is restored into this folder; nothing is overwritten.");
    }
    readonly property string restoreDescription: [targetFolder, consequence]
        .filter(function(part) { return part.length > 0; }).join(" · ")

    onOpened: {
        var restoreButton = restoreFooter.buttonFor(restoreNowAction);
        if (restoreButton) restoreButton.Accessible.description = Qt.binding(function() { return dialog.restoreDescription; });
        (originalRadio.checked ? originalRadio : newFolderRadio).forceActiveFocus(Qt.TabFocusReason);
    }
    // However the dialog closes (Cancel, Escape, a click outside), a running preview stops.
    onClosed: {
        model.cancel();
        var list = returnFocusList;
        returnFocusList = null;
        if (list) {
            if (list.currentItem) list.currentItem.forceActiveFocus(Qt.PopupFocusReason);
            else list.forceActiveFocus(Qt.PopupFocusReason);
        }
    }

    // When files would be overwritten, «Cancel» is the default: it holds the focus and the
    // default frame, so Return cancels. The focus stays on the list of modes while the user
    // steps through it.
    readonly property bool overwrites: dialog.model !== null && dialog.model.overwrites
    onOverwritesChanged: {
        var cancel = restoreFooter.buttonFor(cancelAction);
        if (cancel) {
            cancel.Accessible.defaultButton = overwrites;
            if (overwrites && !overwriteBox.activeFocus) cancel.forceActiveFocus(Qt.TabFocusReason);
        }
    }

    customFooterActions: [
        DialogAction {
            objectName: "restoreShowCommandAction"
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            enabled: dialog.destinationId !== ""
            onTriggered: {
                var modes = ["never", "if-newer", "if-changed", "always"];
                var mode = modes[overwriteBox.currentIndex] || "never";
                dialog.rootWindow.openShowCommandDialog(
                    dialog.appBackend.getRestoreCommandText(
                        dialog.destinationId,
                        mode,
                        Boolean(dialog.model && dialog.model.preview_required)
                    ),
                    ""
                );
            }
        },
        DialogAction {
            id: cancelAction
            objectName: "restoreCancelAction"
            icon.name: "dialog-cancel-symbolic"
            text: Texts.label("cancel")
            buttonRole: Controls.DialogButtonBox.RejectRole
        },
        DialogAction {
            id: restoreNowAction
            objectName: "restoreNowAction"
            icon.name: dialog.overwrites ? "document-replace-symbolic" : "document-revert-symbolic"
            text: dialog.model && dialog.model.overwrites
                ? i18n("Overwrite and Restore")
                : i18n("Restore Now")
            enabled: dialog.model !== null && dialog.model.state === "done" && dialog.model.can_restore
            onTriggered: {
                dialog.model.startRestore();
                dialog.close();
            }
        }
    ]
    footer: DialogFooter {
        id: restoreFooter
        dialog: dialog
    }

    Timer {
        interval: 150
        repeat: true
        running: dialog.visible && dialog.model !== null && dialog.model.state === "running"
        onTriggered: dialog.model.poll()
    }

    FolderDialog {
        id: folderDialog
        title: i18n("Choose Folder to Restore Into")
        onAccepted: dialog.chooseFolderUrl(selectedFolder)
    }

    ColumnLayout {
        spacing: Kirigami.Units.mediumSpacing

        LiteralMessage {
            objectName: "restoreNetworkFolderMessage"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Warning
            visible: dialog.networkFolderRefused
            plainText: i18n("Network folders such as smb:// cannot be chosen directly. Mount the folder first or choose a local folder.")
        }

        LiteralMessage {
            objectName: "restoreCheckMessage"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: dialog.model !== null && dialog.model.check_text.length > 0
            plainText: dialog.model ? dialog.model.check_text : ""
        }

        // A refused original location stays refused: the error offers the new folder instead.
        LiteralMessage {
            objectName: "restorePreviewError"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: dialog.model !== null && dialog.model.state === "error"
            plainText: dialog.model ? dialog.model.error_text : ""
            actions: [
                Kirigami.Action {
                    objectName: "restoreFolderInsteadAction"
                    icon.name: "folder-symbolic"
                    text: i18n("Restore Folder")
                    visible: dialog.model !== null && dialog.model.folder_instead.length > 0
                    onTriggered: dialog.model.restoreFolderInstead()
                },
                Kirigami.Action {
                    objectName: "restoreNewFolderInsteadAction"
                    icon.name: "folder-new-symbolic"
                    text: i18n("Into a New Folder")
                    visible: dialog.model !== null && dialog.model.target_original
                        && dialog.model.folder_instead.length === 0
                    onTriggered: dialog.model.chooseFolder("")
                },
                Kirigami.Action {
                    objectName: "restoreRetryAction"
                    icon.name: "view-refresh-symbolic"
                    text: Texts.label("retry")
                    // A refused target is refused again: only the new folder helps then.
                    visible: dialog.model !== null && dialog.model.folder_instead.length === 0
                        && !dialog.model.target_refused
                    onTriggered: dialog.model.retry()
                }
            ]
        }

        LiteralMessage {
            objectName: "restoreConsequenceMessage"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Warning
            visible: dialog.model !== null && dialog.model.state === "done" && dialog.model.overwrites
            plainText: dialog.model ? dialog.model.consequence_text : ""
        }

        LiteralMessage {
            objectName: "restoreMountWarningMessage"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Warning
            visible: dialog.model !== null && dialog.model.state === "done"
                && dialog.model.mount_warning_text.length > 0
            plainText: dialog.model ? dialog.model.mount_warning_text : ""
        }

        LiteralMessage {
            objectName: "restoreNotesMessage"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Information
            visible: dialog.model !== null && dialog.model.state === "done" && dialog.model.notes_text.length > 0
            plainText: dialog.model ? dialog.model.notes_text : ""
        }

        Kirigami.FormLayout {
            id: restoreForm
            Layout.fillWidth: true
            // The width of the dialog: a layout computes its own implicit width from its children,
            // so the form carries it, also when only a short message follows.
            Layout.preferredWidth: Math.min(Kirigami.Units.gridUnit * 34,
                dialog.absoluteMaximumWidth - dialog.leftPadding - dialog.rightPadding - Kirigami.Units.gridUnit)

            Controls.RadioButton {
                id: newFolderRadio
                Kirigami.FormData.label: i18n("Where to:")
                objectName: "restoreNewFolderRadio"
                Layout.fillWidth: true
                // A chosen folder that already holds files is not new.
                text: dialog.model && !dialog.model.target_original && dialog.model.preview_required
                    ? i18n("Into a folder") : i18n("Into a new folder")
                Accessible.description: dialog.model
                    ? (dialog.model.target_original ? dialog.model.new_folder : dialog.model.target_dir)
                    : ""
                onClicked: {
                    dialog.networkFolderRefused = false;
                    dialog.model.chooseFolder("");
                }
            }
            // A click must not break the link to the model: the dialog opens again with its state.
            Binding {
                target: newFolderRadio
                property: "checked"
                value: dialog.model !== null && !dialog.model.target_original
            }

            RowLayout {
                id: targetDirRow
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                // Claim the form's right column width so FormLayout does not shrink the column to
                // the radio button width while still shrinking cleanly in narrow windows.
                Layout.preferredWidth: Kirigami.Units.gridUnit * 24
                Layout.leftMargin: Kirigami.Units.gridUnit
                spacing: Kirigami.Units.smallSpacing
                // Without a preview there is no folder to show: the selection has to change first.
                visible: dialog.model !== null && dialog.model.folder_instead.length === 0

                // The path takes the remaining width of the row and elides instead of pushing the
                // Choose button out.
                Item {
                    id: targetDirWrapper
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    implicitWidth: 0
                    implicitHeight: targetDirLabel.implicitHeight

                    HoverHandler {
                        id: targetDirHover
                    }

                    PathToolTip {
                        objectName: "restoreTargetDirToolTip"
                        wantOpen: dialog.visible && targetDirRow.visible && targetDirHover.hovered
                            && targetDirLabel.truncated && targetDirLabel.text.length > 0
                        text: targetDirLabel.text
                    }

                    Controls.Label {
                        id: targetDirLabel
                        objectName: "restoreTargetDirLabel"
                        width: parent.width
                        text: dialog.model
                            ? (dialog.model.target_original ? dialog.model.new_folder : dialog.model.target_dir)
                            : ""
                        textFormat: Text.PlainText
                        elide: Text.ElideMiddle
                        enabled: newFolderRadio.checked
                    }
                }
                Controls.Button {
                    objectName: "restoreChooseFolderButton"
                    text: Texts.label("choose")
                    icon.name: "folder-open-symbolic"
                    onClicked: folderDialog.open()
                }
            }

            Controls.RadioButton {
                id: originalRadio
                objectName: "restoreOriginalRadio"
                Layout.fillWidth: true
                enabled: dialog.model !== null && dialog.model.original_available
                text: i18n("To the original location")
                // Where the files go, or why they cannot go there.
                Accessible.description: dialog.model
                    ? (dialog.model.original_available ? dialog.model.original_dir : dialog.model.original_note)
                    : ""
                onClicked: {
                    dialog.networkFolderRefused = false;
                    dialog.model.chooseOriginal();
                }
            }
            Binding {
                target: originalRadio
                property: "checked"
                value: dialog.model !== null && dialog.model.target_original
            }

            // Same right-column width as the target folder row, shrinking cleanly in narrow windows.
            Item {
                id: originalDirWrapper
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.preferredWidth: Kirigami.Units.gridUnit * 24
                Layout.leftMargin: Kirigami.Units.gridUnit
                visible: dialog.model !== null && dialog.model.original_dir.length > 0
                implicitWidth: 0
                implicitHeight: originalDirLabel.implicitHeight

                HoverHandler {
                    id: originalDirHover
                }

                PathToolTip {
                    objectName: "restoreOriginalDirToolTip"
                    wantOpen: dialog.visible && originalDirWrapper.visible && originalDirHover.hovered
                        && originalDirLabel.truncated && originalDirLabel.text.length > 0
                    text: originalDirLabel.text
                }

                Controls.Label {
                    id: originalDirLabel
                    objectName: "restoreOriginalDirLabel"
                    width: parent.width
                    text: dialog.model ? dialog.model.original_dir : ""
                    textFormat: Text.PlainText
                    elide: Text.ElideMiddle
                    enabled: originalRadio.checked
                }
            }

            Item {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.leftMargin: Kirigami.Units.gridUnit
                visible: dialog.model !== null && dialog.model.mapping_text.length > 0
                implicitWidth: 0
                implicitHeight: mappingLabel.implicitHeight

                Controls.Label {
                    id: mappingLabel
                    objectName: "restoreMappingLabel"
                    width: parent.width
                    text: dialog.model ? dialog.model.mapping_text : ""
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                    opacity: 0.75
                }
            }

            Item {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.leftMargin: Kirigami.Units.gridUnit
                visible: dialog.model !== null && dialog.model.state === "done" && !dialog.model.original_available
                implicitWidth: 0
                implicitHeight: originalNoteLabel.implicitHeight

                Controls.Label {
                    id: originalNoteLabel
                    objectName: "restoreOriginalNote"
                    width: parent.width
                    text: dialog.model ? dialog.model.original_note : ""
                    textFormat: Text.PlainText
                    wrapMode: Text.WordWrap
                    opacity: 0.75
                }
            }

            Controls.ComboBox {
                id: overwriteBox
                objectName: "restoreOverwriteBox"
                Kirigami.FormData.label: i18n("Existing files:")
                visible: dialog.model !== null && dialog.model.preview_required
                model: [i18n("Never overwrite"), i18n("If older"), i18n("If changed"), i18n("Always")]
                Accessible.name: i18n("Existing files:")
                onActivated: function(index) { dialog.model.chooseOverwrite(index); }
            }
            // Choosing a mode must not break the link to the model: the dialog opens again
            // with «Never».
            Binding {
                target: overwriteBox
                property: "currentIndex"
                value: dialog.model ? dialog.model.overwrite : 0
            }

        }

        Kirigami.Separator {
            Layout.fillWidth: true
        }

        RowLayout {
            Layout.fillWidth: true
            visible: dialog.model !== null && dialog.model.state === "running"
            Controls.BusyIndicator {
                running: parent.visible
                Layout.preferredHeight: Kirigami.Units.iconSizes.medium
                Layout.preferredWidth: Kirigami.Units.iconSizes.medium
            }
            Controls.Label {
                Layout.fillWidth: true
                text: i18n("Checking what the restore would change…")
                wrapMode: Text.WordWrap
            }
        }

        Controls.Label {
            objectName: "restoreDefaultTargetLabel"
            Layout.fillWidth: true
            visible: dialog.model !== null && dialog.model.state === "done" && !dialog.model.preview_required
                && dialog.model.check_text.length === 0
            text: i18n("Everything is restored into this folder; nothing is overwritten.")
            wrapMode: Text.WordWrap
        }

        RowLayout {
            Layout.fillWidth: true
            visible: dialog.model !== null && dialog.model.state === "done" && dialog.model.preview_required
                && dialog.model.summary_text.length > 0
            spacing: Kirigami.Units.smallSpacing

            Controls.Label {
                objectName: "restoreSummaryLabel"
                Layout.fillWidth: true
                text: dialog.model ? dialog.model.summary_text : ""
                textFormat: Text.PlainText
                wrapMode: Text.WordWrap
            }
            Controls.Button {
                objectName: "restoreListButton"
                text: i18n("List")
                icon.name: dialog.listShown ? "arrow-up-symbolic" : "arrow-down-symbolic"
                Accessible.name: dialog.listShown ? i18n("Hide the list of files") : i18n("Show the list of files")
                checkable: true
                checked: dialog.listShown
                onToggled: dialog.listShown = checked
            }
        }

        RowLayout {
            Layout.fillWidth: true
            visible: dialog.listShown && dialog.model !== null && dialog.model.state === "done"
                && dialog.model.preview_required
            spacing: Kirigami.Units.mediumSpacing

            Controls.Label {
                objectName: "restorePreviewCountLabel"
                Layout.fillWidth: true
                textFormat: Text.PlainText
                text: dialog.model ? dialog.model.count_text : ""
                elide: Text.ElideRight
                opacity: 0.8
            }
            FilterField {
                id: previewFilter
                objectName: "restorePreviewFilter"
                filterName: i18n("Filter preview")
                Layout.preferredWidth: Kirigami.Units.gridUnit * 10
                visible: dialog.model !== null && !dialog.model.too_large
                onFilterRequested: function(text) { dialog.model.setFilter(text); }
            }
        }

        Controls.Label {
            objectName: "restorePreviewTooLarge"
            Layout.fillWidth: true
            visible: dialog.listShown && dialog.model !== null && dialog.model.state === "done"
                && dialog.model.too_large
            textFormat: Text.PlainText
            text: dialog.model ? dialog.model.too_large_text : ""
            wrapMode: Text.WordWrap
        }

        KindChips {
            id: kindChips
            objectName: "restoreKindChips"
            Layout.fillWidth: true
            // One kind alone filters nothing.
            visible: dialog.listShown && restoreListView.visible
                && dialog.model !== null && dialog.model.kind_codes.length > 1
            listModel: dialog.model
            namePrefix: "restoreKindChip_"
        }

        KeyboardList {
            id: restoreListView
            objectName: "restorePreviewList"
            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(contentHeight, Kirigami.Units.gridUnit * 10)
            visible: dialog.listShown && dialog.model !== null && dialog.model.state === "done"
                && dialog.model.preview_required && !dialog.model.too_large
            clip: true
            keyNavigationEnabled: true
            model: dialog.model
            Controls.ScrollBar.vertical: Controls.ScrollBar {}
            delegate: Controls.ItemDelegate {
                id: row
                focusPolicy: Qt.ClickFocus
                required property string path
                required property string outcomeText
                required property string sizeText
                width: ListView.view.width
                highlighted: ListView.isCurrentItem
                readonly property bool shownSelected: highlighted || down
                Accessible.name: row.path
                Accessible.description: row.sizeText.length > 0 ? row.outcomeText + ", " + row.sizeText : row.outcomeText

                FocusRing {
                    target: row
                }
                contentItem: RowLayout {
                    spacing: Kirigami.Units.mediumSpacing
                    Controls.Label {
                        Layout.fillWidth: true
                        text: row.path
                        textFormat: Text.PlainText
                        elide: Text.ElideMiddle
                        color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                    }
                    // A column of its own as wide as the longest outcome, so the outcomes line
                    // up; the path gives up the space.
                    Controls.Label {
                        textFormat: Text.PlainText
                        text: row.outcomeText
                        opacity: row.shownSelected ? 1.0 : 0.75
                        color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        Layout.preferredWidth: dialog.outcomeColumnWidth
                    }
                    Controls.Label {
                        textFormat: Text.PlainText
                        text: row.sizeText
                        opacity: row.shownSelected ? 1.0 : 0.75
                        color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        horizontalAlignment: Text.AlignRight
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 4
                    }
                }
            }
        }
    }
}
