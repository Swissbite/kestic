// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

Kirigami.ScrollablePage {
    id: page
    objectName: "adoptBackupsPage"
    title: Texts.label("take_backups_over")

    required property var rootWindow
    required property var appBackend
    required property string destinationId

    // The backups this computer has not set up, as the daemon listed them last.
    property var rows: []
    property string orphanedText: ""
    property string errorText: ""
    // Why the last «Take Over» did not start or did not finish.
    property string runErrorText: ""
    property bool loading: true
    // Only the answer to the latest listing counts.
    property int listRequest: -1
    property int adoptRequest: -1
    property var selectedIds: []

    // What the confirmation asks about, fixed when it opens.
    property var confirmIds: []
    property int confirmSnapshots: 0

    // The adoption run the page waits for; empty when none runs.
    property string runId: ""
    property bool starting: false
    readonly property bool waiting: starting || runId !== ""
    readonly property bool canTakeOver: selectedIds.length > 0 && !waiting && !loading
        && appBackend.blocking_kind === ""

    function scrollWaitingIntoView() {
        if (!page.waiting || !page.flickable) return;
        var top = adoptWaitingMessage.mapToItem(page.flickable, 0, 0).y;
        var bottom = top + adoptWaitingMessage.height;
        if (top < 0) {
            page.flickable.contentY = Math.max(0, page.flickable.contentY + top - Kirigami.Units.largeSpacing);
        } else if (bottom > page.flickable.height) {
            page.flickable.contentY = Math.min(
                Math.max(0, page.flickable.contentHeight - page.flickable.height),
                page.flickable.contentY + (bottom - page.flickable.height) + Kirigami.Units.largeSpacing
            );
        }
    }

    onWaitingChanged: if (waiting) scrollWaitingIntoView()

    function handleEscape() {
        if (confirmAdoptDialog.opened || confirmAdoptDialog.visible) {
            confirmAdoptDialog.close();
            return true;
        }
        return false;
    }

    function load() {
        // The run holds the destination; the list follows once it ended.
        if (waiting) return;
        rootWindow.forgetPendingCall(listRequest);
        loading = true;
        selectedIds = [];
        rows = [];
        orphanedText = "";
        errorText = "";
        var request = appBackend.adoptableBackupsJson(destinationId);
        listRequest = request;
        rootWindow.afterDaemonCallFor(request, page, function(ok, result) {
            if (request !== page.listRequest) return;
            page.listRequest = -1;
            if (page.waiting) return;
            var listed = rootWindow.parseJsonOr(result, { rows: [], orphanedText: "", errorText: "" });
            page.rows = listed.rows;
            page.orphanedText = listed.orphanedText;
            page.errorText = listed.errorText;
            page.loading = false;
        });
    }

    function isSelected(backupId) {
        return selectedIds.indexOf(backupId) >= 0;
    }

    function setSelected(backupId, on) {
        var ids = selectedIds.filter(function(id) { return id !== backupId; });
        if (on) ids.push(backupId);
        selectedIds = ids;
    }

    function openConfirm() {
        var ids = selectedIds.slice();
        var snapshots = 0;
        for (var i = 0; i < rows.length; ++i) {
            if (rows[i].selectable && ids.indexOf(rows[i].backupId) >= 0) snapshots += rows[i].snapshotCount;
        }
        confirmIds = ids;
        confirmSnapshots = snapshots;
        confirmAdoptDialog.open();
    }

    function takeOver() {
        starting = true;
        runErrorText = "";
        confirmAdoptDialog.close();
        var request = appBackend.adoptBackups(destinationId, JSON.stringify(confirmIds));
        adoptRequest = request;
        rootWindow.afterDaemonCallFor(request, page, function(ok, result) {
            page.adoptRequest = -1;
            if (ok) {
                page.runId = result;
                page.starting = false;
                page.followRun();
            } else {
                page.starting = false;
                page.runErrorText = result;
                page.followRun();
                page.load();
            }
        });
    }

    // Looks at the adoption run once the daemon state changed; an ended run shows its outcome.
    function followRun() {
        if (starting) return;
        var progress = JSON.parse(appBackend.adoptionProgressJson(destinationId, runId));
        if (progress.waiting) {
            runId = progress.runId;
            return;
        }
        if (!progress.ended) return;
        runId = "";
        if (progress.ok) {
            runErrorText = "";
            rootWindow.showToast(i18n("Backups taken over"));
        }
        if (!progress.ok) runErrorText = progress.errorText;
        load();
    }

    Connections {
        target: appBackend
        function onModelsUpdated() {
            page.followRun();
        }
    }

    Component.onCompleted: {
        followRun();
        load();
    }

    // Answers that arrive after the page closed go nowhere.
    Component.onDestruction: {
        rootWindow.forgetPendingCall(listRequest);
        rootWindow.forgetPendingCall(adoptRequest);
    }

    // The page shows its actions in its own bars (PageActionsBar.qml), not in Kirigami's.
    globalToolBarStyle: Kirigami.ApplicationHeaderStyle.None

    header: PageActionsBar {
        ownerPage: page
        narrow: page.rootWindow.narrowMode
    }

    footer: PageActionsBar {
        ownerPage: page
        narrow: page.rootWindow.narrowMode
        atBottom: true
    }

    actions: [
        Kirigami.Action {
            id: adoptSelectedAction
            objectName: "adoptSelectedAction"
            icon.name: "document-import-symbolic"
            text: i18n("Take Over Selected")
            enabled: page.canTakeOver
            onTriggered: page.openConfirm()
        },
        Kirigami.Action {
            objectName: "adoptShowCommandAction"
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            enabled: page.destinationId !== ""
            onTriggered: rootWindow.openShowCommandDialog(
                appBackend.getCommandText("snapshots,dump,tag,meta_backup,meta_forget", "", page.destinationId),
                page.title
            )
        },
        Kirigami.Action {
            objectName: "closeAdoptAction"
            icon.name: "window-close-symbolic"
            text: Texts.label("close")
            onTriggered: rootWindow.popSubPage()
        }
    ]

    Kirigami.PromptDialog {
        id: confirmAdoptDialog
        objectName: "confirmAdoptDialog"
        title: i18n("Take Backups Over?")
        subtitle: appBackend.adoptConfirmText(page.confirmSnapshots)
        standardButtons: Kirigami.Dialog.Cancel
        customFooterActions: [
            DialogAction {
                objectName: "confirmAdoptAction"
                text: i18n("Take Over")
                icon.name: "document-import-symbolic"
                enabled: !page.waiting
                onTriggered: page.takeOver()
            }
        ]
        footer: DialogFooter { dialog: confirmAdoptDialog }
    }

    ColumnLayout {
        width: parent.width
        spacing: Kirigami.Units.largeSpacing

        Controls.Label {
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing
            visible: page.rows.length > 0
            text: i18n("Kestic found backups on this destination that are not set up on this computer.")
            wrapMode: Text.WordWrap
        }

        Kirigami.InlineMessage {
            objectName: "adoptErrorMessage"
            Layout.fillWidth: true
            visible: page.errorText !== ""
            type: Kirigami.MessageType.Error
            text: page.errorText
        }

        Kirigami.InlineMessage {
            objectName: "adoptRunErrorMessage"
            Layout.fillWidth: true
            visible: page.runErrorText !== ""
            type: Kirigami.MessageType.Error
            text: page.runErrorText
        }

        RowLayout {
            id: adoptWaitingMessage
            objectName: "adoptWaitingMessage"
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing
            visible: page.waiting
            onHeightChanged: if (visible) page.scrollWaitingIntoView()
            onYChanged: if (visible) page.scrollWaitingIntoView()

            Controls.BusyIndicator {
                objectName: "adoptWaitingIndicator"
                running: visible
                Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                Accessible.name: adoptWaitingLabel.text
            }

            Controls.Label {
                id: adoptWaitingLabel
                objectName: "adoptWaitingLabel"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: i18n("Taking backups over…")
                Accessible.name: text
            }
        }

        // One Tab stop; Up/Down move between the backups, Space or a click selects one.
        KeyboardList {
            objectName: "adoptBackupsList"
            Layout.fillWidth: true
            Layout.preferredHeight: contentHeight
            interactive: false
            enabled: !page.waiting
            model: page.rows
            spacing: Kirigami.Units.smallSpacing

            delegate: Controls.ItemDelegate {
                id: row
                objectName: "adoptRow_" + modelData.backupId
                required property var modelData
                required property int index

                width: ListView.view.width
                focusPolicy: Qt.ClickFocus
                // The checkbox shows what is selected; the current row is marked only while
                // the keyboard is in the list.
                highlighted: ListView.isCurrentItem && ListView.view.activeFocus
                readonly property bool shownSelected: highlighted || down
                // A backup that cannot be selected looks inactive and does not react to hover.
                hoverEnabled: !page.waiting && modelData.selectable
                opacity: modelData.selectable ? 1 : 0.6
                Accessible.name: modelData.name
                Accessible.description: modelData.warningText !== ""
                    ? modelData.warningText
                    : (modelData.unreadableText !== "" ? modelData.unreadableText : modelData.latestText)

                function toggle() {
                    if (page.waiting || !modelData.selectable) return;
                    page.setSelected(modelData.backupId, !page.isSelected(modelData.backupId));
                }

                onClicked: {
                    ListView.view.currentIndex = index;
                    toggle();
                }

                Keys.onPressed: function(event) {
                    if (event.key === Qt.Key_Space) {
                        row.toggle();
                        event.accepted = true;
                    }
                }

                FocusRing {
                    target: row
                }

                contentItem: ColumnLayout {
                    spacing: Kirigami.Units.smallSpacing

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Kirigami.Units.mediumSpacing

                        Controls.CheckBox {
                            objectName: "adoptCheck_" + row.modelData.backupId
                            Layout.alignment: Qt.AlignTop
                            focusPolicy: Qt.NoFocus
                            enabled: !page.waiting && row.modelData.selectable
                            checked: page.isSelected(row.modelData.backupId)
                            Accessible.name: row.modelData.name
                            onToggled: page.setSelected(row.modelData.backupId, checked)
                        }

                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 2
                            Controls.Label {
                                Layout.fillWidth: true
                                text: row.modelData.name
                                textFormat: Text.PlainText
                                font.bold: true
                                color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                                wrapMode: Text.Wrap
                            }
                            Controls.Label {
                                Layout.fillWidth: true
                                visible: text !== ""
                                text: row.modelData.sourceText
                                textFormat: Text.PlainText
                                color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                                wrapMode: Text.Wrap
                            }
                            Controls.Label {
                                objectName: "adoptLatest_" + row.modelData.backupId
                                Layout.fillWidth: true
                                visible: text !== ""
                                text: row.modelData.latestText
                                textFormat: Text.PlainText
                                color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                                opacity: row.shownSelected ? 1.0 : 0.75
                                wrapMode: Text.Wrap
                            }
                            Controls.Label {
                                objectName: "adoptUnreadable_" + row.modelData.backupId
                                Layout.fillWidth: true
                                visible: text !== ""
                                text: row.modelData.unreadableText
                                textFormat: Text.PlainText
                                color: row.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                                opacity: row.shownSelected ? 1.0 : 0.75
                                wrapMode: Text.Wrap
                            }
                        }
                    }

                    Kirigami.InlineMessage {
                        objectName: "adoptWarning_" + row.modelData.backupId
                        Layout.fillWidth: true
                        visible: row.modelData.warningText !== ""
                        type: Kirigami.MessageType.Warning
                        text: row.modelData.warningText
                    }
                }
            }
        }

        Controls.Label {
            objectName: "adoptOrphanedLine"
            Layout.fillWidth: true
            visible: text !== ""
            text: page.orphanedText
            textFormat: Text.PlainText
            wrapMode: Text.WordWrap
        }
    }

    Kirigami.PlaceholderMessage {
        objectName: "adoptEmptyMessage"
        anchors.centerIn: parent
        width: parent.width - Kirigami.Units.gridUnit * 4
        visible: !page.waiting && !page.loading && page.errorText === "" && page.rows.length === 0
        text: i18n("No further backups on this destination")
    }

    Controls.BusyIndicator {
        objectName: "adoptLoadingIndicator"
        anchors.centerIn: parent
        visible: !page.waiting && page.loading && page.rows.length === 0
        running: visible
    }
}
