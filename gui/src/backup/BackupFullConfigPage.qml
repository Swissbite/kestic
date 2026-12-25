// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

ActionScrollablePage {
    id: page
    objectName: "backupFullConfigPage"
    title: i18n("Full Configuration")

    required property var appBackend
    required property string backupId

    property var backupData: rootWindow.findBackupData(backupId)
    readonly property var destData: backupData ? rootWindow.findDestinationData(backupData.destinationId) : null

    readonly property var excludesObj: {
        if (!backupData || !backupData.excludesJson) return {};
        return rootWindow.parseJsonOr(backupData.excludesJson, {});
    }

    Connections {
        target: appBackend
        function onModelsUpdated() {
            page.backupData = rootWindow.findBackupData(page.backupId);
        }
    }

    actions: [
        Kirigami.Action {
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            onTriggered: if (backupData) rootWindow.openShowCommandDialog(
                appBackend.getBackupTransparentCommand(backupId),
                backupData.name
            )
        },
        Kirigami.Action {
            icon.name: "edit-copy-symbolic"
            text: i18n("Copy as Text")
            onTriggered: {
                appBackend.copyToClipboard(appBackend.buildBackupConfigTomlSnippet(backupId));
                rootWindow.showToast(i18n("Configuration copied to clipboard"));
            }
        },
        Kirigami.Action {
            id: closeFullConfigAction
            objectName: "closeFullConfigAction"
            icon.name: "window-close-symbolic"
            text: Texts.label("close")
            onTriggered: rootWindow.popSubPage()
        }
    ]

    component NavSummaryRow: Controls.ItemDelegate {
        id: navRow
        required property string rowTitle
        required property string rowValue
        required property string rowObjectName
        property bool monospace: false
        signal navigate()

        objectName: rowObjectName
        Layout.fillWidth: true
        activeFocusOnTab: true
        readonly property bool shownSelected: highlighted || down
        // The row of the detail beside it shows the same text; this name tells the two apart.
        Accessible.name: i18n("Change %1: %2", rowTitle, rowValue)
        onClicked: {
            rootWindow.nextTriggerItem = navRow;
            navigate();
        }

        FocusRing {
            target: navRow
        }

        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing
            ColumnLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing / 2
                Controls.Label {
                    textFormat: Text.PlainText
                    text: navRow.rowTitle
                    font.bold: true
                    color: navRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                    Layout.fillWidth: true
                }
                Controls.Label {
                    text: navRow.rowValue
                    textFormat: Text.PlainText
                    font: navRow.monospace ? Kirigami.Theme.fixedWidthFont : Kirigami.Theme.defaultFont
                    color: navRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }
            }
            Kirigami.Icon {
                source: "go-next-symbolic"
                selected: navRow.shownSelected
                Layout.preferredWidth: Kirigami.Units.iconSizes.small
                Layout.preferredHeight: Kirigami.Units.iconSizes.small
            }
        }
    }

    ColumnLayout {
        width: parent.width
        spacing: Kirigami.Units.largeSpacing
        visible: backupData !== null

        LiteralMessage {
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: appBackend.last_action_error !== ""
            plainText: appBackend.last_action_error
        }

        Kirigami.FormLayout {
            id: configurationForm
            Layout.fillWidth: true

            Item {
                Kirigami.FormData.label: Texts.label("name_label")
                implicitWidth: 0
                implicitHeight: fullCfgNameLbl.implicitHeight
                Layout.preferredWidth: Kirigami.Units.gridUnit * 18
                Layout.fillWidth: true

                Controls.Label {
                    id: fullCfgNameLbl
                    width: parent.width
                    text: backupData ? backupData.name : ""
                    textFormat: Text.PlainText
                    wrapMode: Text.WordWrap
                }
            }
            Item {
                Kirigami.FormData.label: i18n("ID:")
                implicitWidth: 0
                implicitHeight: fullCfgIdLbl.implicitHeight
                Layout.preferredWidth: Kirigami.Units.gridUnit * 18
                Layout.fillWidth: true

                Controls.Label {
                    id: fullCfgIdLbl
                    width: parent.width
                    text: backupData ? backupData.backupId : ""
                    textFormat: Text.PlainText
                    font: Kirigami.Theme.fixedWidthFont
                    wrapMode: Text.WrapAnywhere
                }
            }
        }

        Kirigami.Heading {
            level: 3
            Layout.topMargin: Kirigami.Units.largeSpacing
            text: Texts.label("source")
        }

        NavSummaryRow {
            rowObjectName: "fullConfigSourceRow"
            rowTitle: i18n("Folder and kind")
            rowValue: backupData ? (backupData.sourcePath + " (" + backupData.sourceKindLabel + ")") : ""
            onNavigate: rootWindow.openBackupSourcePage(backupId)
        }

        Kirigami.Heading {
            level: 3
            Layout.topMargin: Kirigami.Units.largeSpacing
            text: Texts.label("destination")
        }

        NavSummaryRow {
            rowObjectName: "fullConfigDestinationRow"
            rowTitle: i18n("Repository destination")
            rowValue: backupData
                ? (backupData.destinationName + "\n" + i18n("Password in KWallet (Secret Service); never stored unencrypted"))
                : ""
            onNavigate: rootWindow.openBackupReassignPage(backupId)
        }

        Kirigami.Heading {
            level: 3
            Layout.topMargin: Kirigami.Units.largeSpacing
            text: Texts.label("exclude_rules")
        }

        NavSummaryRow {
            rowObjectName: "fullConfigExcludesRow"
            rowTitle: i18n("Configured exclude rules")
            monospace: true
            rowValue: {
                var lines = [];
                var f = page.excludesObj.folders || [];
                if (f.length > 0) lines.push(i18n("Folders:") + " " + f.join(", "));
                if (page.excludesObj.exclude_caches) lines.push(i18n("Exclude cache folders (CACHEDIR.TAG)"));
                if (page.excludesObj.exclude_trash) lines.push(Texts.label("exclude_trash"));
                if (page.excludesObj.one_file_system) lines.push(Texts.label("only_this_file_system"));
                if (page.excludesObj.exclude_larger_than) lines.push(i18n("Files larger than %1", page.excludesObj.exclude_larger_than));
                if (page.excludesObj.ignore_case) lines.push(i18n("Case-insensitive (--iexclude)"));
                if (page.excludesObj.exclude_if_present && page.excludesObj.exclude_if_present.length > 0) {
                    lines.push(i18n("Marker files:") + " " + page.excludesObj.exclude_if_present.join(", "));
                }
                var expertLines = page.excludesObj.lines || [];
                if (expertLines.length > 0) {
                    lines.push(i18n("Expert rules:") + "\n" + expertLines.join("\n"));
                }
                if (lines.length === 0) lines.push(Texts.label("none"));
                if (backupData && backupData.excludeFilePath) {
                    lines.push(i18n("Exclude file:") + " " + backupData.excludeFilePath);
                }
                return lines.join("\n");
            }
            onNavigate: rootWindow.openBackupExcludesPage(backupId)
        }

        Kirigami.Heading {
            level: 3
            Layout.topMargin: Kirigami.Units.largeSpacing
            text: Texts.label("retention")
        }

        NavSummaryRow {
            rowObjectName: "fullConfigRetentionRow"
            rowTitle: i18n("Retention policy")
            rowValue: backupData ? backupData.retentionSummary : ""
            onNavigate: rootWindow.openBackupRetentionPage(backupId)
        }

        Kirigami.Heading {
            level: 3
            Layout.topMargin: Kirigami.Units.largeSpacing
            text: i18n("Schedule & Run Conditions")
        }

        NavSummaryRow {
            rowObjectName: "fullConfigScheduleRow"
            rowTitle: Texts.label("schedule")
            rowValue: backupData ? backupData.scheduleSummary : ""
            onNavigate: rootWindow.openBackupSchedulePage(backupId)
        }

        NavSummaryRow {
            rowObjectName: "fullConfigConditionsRow"
            rowTitle: Texts.label("run_conditions")
            rowValue: backupData ? backupData.conditionsSummary : ""
            onNavigate: rootWindow.openBackupConditionsPage(backupId)
        }

        Kirigami.FormLayout {
            // Both blocks share one column for the labels.
            twinFormLayouts: [configurationForm]
            Layout.fillWidth: true

            Item {
                Kirigami.FormData.label: i18n("Destination maintenance:")
                implicitWidth: 0
                implicitHeight: fullCfgMaintLbl.implicitHeight
                Layout.preferredWidth: Kirigami.Units.gridUnit * 18
                Layout.fillWidth: true

                Controls.Label {
                    id: fullCfgMaintLbl
                    width: parent.width
                    text: backupData && backupData.pendingForget
                        ? i18n("Retention pending: the destination was locked")
                        : i18n("Up to date")
                    wrapMode: Text.WordWrap
                }
            }
        }

        Controls.Button {
            id: fullConfigRunMaintenanceButton
            objectName: "fullConfigRunMaintenanceButton"
            visible: backupData !== null && backupData.pendingForget
            icon.name: "view-refresh-symbolic"
            text: Texts.label("run_maintenance_now_ellipsis")
            Accessible.name: text
            enabled: backupData !== null && destData !== null && !destData.readOnly && !destData.busy && appBackend.daemon_usable
            onClicked: if (backupData) rootWindow.openRunMaintenanceDialog(backupData.destinationId)
        }
    }
}
