// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

Kirigami.ScrollablePage {
    id: page
    objectName: "backupSnapshotsPage"
    title: i18n("Snapshots · %1", backupName)

    required property var rootWindow
    required property var appBackend
    required property var snapshotsModel
    required property string backupId
    required property string backupName
    // The backup's current state; «Back Up Now» needs it to know whether a run can start.
    property var backupData: rootWindow.findBackupData(backupId)

    // Why «Back Up Now» is not offered: Kirigami hides the button of a disabled placeholder action,
    // so the placeholder says the reason instead.
    function backUpNowReason() {
        if (backupData === null) return "";
        if (backupData.isRunning) return backupData.statusText;
        if (!backupData.available) return backupData.availabilityReason;
        return appBackend.blocking_kind !== "" ? appBackend.blocking_message : "";
    }

    Component.onCompleted: {
        appBackend.loadBackupSnapshots(backupId);
        snapshotsModel.sync();
    }

    Connections {
        target: appBackend
        function onSnapshotsUpdated() {
            snapshotsModel.sync();
        }
        function onModelsUpdated() {
            page.backupData = rootWindow.findBackupData(page.backupId);
        }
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
            icon.name: "view-refresh-symbolic"
            text: Texts.label("refresh")
            onTriggered: appBackend.loadBackupSnapshots(backupId)
        },
        Kirigami.Action {
            objectName: "backupSnapshotsShowCommandAction"
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            enabled: backupId !== ""
            onTriggered: rootWindow.openShowCommandDialog(
                appBackend.getCommandText("snapshots", backupId, ""),
                ""
            )
        },
        Kirigami.Action {
            id: closeSnapshotsAction
            objectName: "closeSnapshotsAction"
            icon.name: "window-close-symbolic"
            text: Texts.label("close")
            onTriggered: rootWindow.popSubPage()
        }
    ]

    ColumnLayout {
        width: parent.width
        spacing: Kirigami.Units.mediumSpacing

        Kirigami.LoadingPlaceholder {
            Layout.fillWidth: true
            visible: appBackend.snapshots_loading
            text: Texts.label("loading_snapshots")
        }

        Kirigami.InlineMessage {
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: !appBackend.snapshots_loading && appBackend.snapshots_error !== ""
            text: appBackend.snapshots_error
            actions: [
                Kirigami.Action {
                    text: Texts.label("retry")
                    onTriggered: appBackend.loadBackupSnapshots(backupId)
                },
                Kirigami.Action {
                    objectName: "backupSnapshotsHelpAction"
                    icon.name: "help-contents-symbolic"
                    visible: appBackend.snapshots_error_kind !== ""
                    text: Texts.label("help")
                    onTriggered: rootWindow.openHelpForErrorKind(appBackend.snapshots_error_kind)
                }
            ]
        }

        Kirigami.PlaceholderMessage {
            objectName: "snapshotsEmptyPlaceholder"
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.gridUnit * 2
            visible: !appBackend.snapshots_loading && snapshotsListView.count === 0 && appBackend.snapshots_error === ""
            icon.name: "view-history"
            text: Texts.label("no_snapshots_yet")
            explanation: page.backUpNowReason()
            helpfulAction: Kirigami.Action {
                objectName: "snapshotsEmptyBackUpNowAction"
                icon.name: "media-playback-start-symbolic"
                text: Texts.label("back_up_now")
                enabled: page.backupData !== null && !page.backupData.isRunning
                    && page.backupData.available && appBackend.blocking_kind === ""
                onTriggered: appBackend.startBackup(page.backupId)
            }
        }

        KeyboardList {
            id: snapshotsListView
            objectName: "snapshotsListView"
            Layout.fillWidth: true
            Layout.preferredHeight: Math.max(contentHeight, Kirigami.Units.gridUnit * 12)
            visible: !appBackend.snapshots_loading && count > 0
            keyNavigationEnabled: true
            model: snapshotsModel
            spacing: Kirigami.Units.smallSpacing

            onActiveFocusChanged: {
                if (activeFocus && count > 0 && currentIndex < 0) {
                    currentIndex = 0;
                }
            }

            section.property: "sectionName"
            section.delegate: Kirigami.ListSectionHeader {
                required property string section
                objectName: "snapshotSectionHeader"
                width: ListView.view.width
                text: section
            }

            delegate: Controls.ItemDelegate {
                id: snapRow
                focusPolicy: Qt.ClickFocus
                objectName: "snapshotListItem"
                required property int index
                required property string shortId
                required property string timeDisplay
                required property string pathsText
                required property string statsText

                width: ListView.view.width
                highlighted: ListView.isCurrentItem && snapshotsListView.activeFocus
                Accessible.name: timeDisplay
                onClicked: ListView.view.currentIndex = index

                FocusRing {
                    target: snapRow
                }

                contentItem: ColumnLayout {
                    spacing: 2
                    RowLayout {
                        Layout.fillWidth: true
                        Controls.Label {
                            text: snapRow.timeDisplay
                            font.bold: true
                            Layout.fillWidth: true
                        }
                        Controls.Label {
                            visible: appBackend.expert_mode
                            text: snapRow.shortId
                            font: Kirigami.Theme.fixedWidthFont
                            opacity: 0.7
                        }
                    }
                    Controls.Label {
                        text: snapRow.statsText + (snapRow.pathsText !== "" ? " · " + snapRow.pathsText : "")
                        opacity: 0.75
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }
                }
            }
        }
    }
}
