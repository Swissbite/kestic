// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

Kirigami.ScrollablePage {
    id: page
    objectName: "historyPage"
    title: Texts.label("history")

    required property var rootWindow
    required property var appBackend
    required property var backupsModel
    required property var runsModel

    property string selectedBackupId: ""
    property string selectedRunId: ""

    // The list whose selected row gets the focus when the page is shown again.
    readonly property var primaryList: runsListView
    // The field that Ctrl+F focuses (WindowShortcuts.qml).
    readonly property Item findField: historySearchField

    // Some filter hides runs: a backup, «Issues», «Maintenance» or a search text.
    readonly property bool filterActive: selectedBackupId !== "" || issuesChip.checked || maintenanceChip.checked || historySearchField.text.trim() !== ""

    function applyFilter() {
        runsModel.setFilter(selectedBackupId, issuesChip.checked, maintenanceChip.checked, historySearchField.text);
    }

    function resetFilter() {
        selectedBackupId = "";
        backupFilterCombo.currentIndex = 0;
        issuesChip.checked = false;
        maintenanceChip.checked = false;
        historySearchField.text = "";
        applyFilter();
    }

    function buildBackupFilterOptions() {
        var opts = [{ backupId: "", label: Texts.label("all_backups") }];
        var count = backupsModel.rowCount(backupsModel.index(-1, -1));
        for (var i = 0; i < count; ++i) {
            var bid = backupsModel.data(backupsModel.index(i, 0), 0);
            var name = backupsModel.data(backupsModel.index(i, 0), 1);
            if (bid) {
                opts.push({ backupId: bid, label: name || bid });
            }
        }
        backupFilterCombo.model = opts;
        var restoreIdx = 0;
        for (var j = 0; j < opts.length; ++j) {
            if (opts[j].backupId === selectedBackupId) {
                restoreIdx = j;
                break;
            }
        }
        backupFilterCombo.currentIndex = restoreIdx;
    }

    Connections {
        target: appBackend
        function onModelsUpdated() {
            page.buildBackupFilterOptions();
            page.applyFilter();
        }
    }

    Component.onCompleted: {
        buildBackupFilterOptions();
        applyFilter();
    }

    header: Controls.ToolBar {
        objectName: "historyFilterBar"
        leftPadding: Kirigami.Units.largeSpacing
        rightPadding: Kirigami.Units.largeSpacing
        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            Controls.ComboBox {
                id: backupFilterCombo
                objectName: "historyBackupFilter"
                textRole: "label"
                Accessible.name: i18n("Filter history by backup")
                onActivated: {
                    var item = model[currentIndex];
                    page.selectedBackupId = item ? item.backupId : "";
                    page.applyFilter();
                }
            }

            Kirigami.Chip {
                id: issuesChip
                objectName: "historyIssuesChip"
                text: i18n("Issues")
                checkable: true
                closable: false
                Accessible.name: i18n("Filter runs with issues")
                onToggled: {
                    page.applyFilter();
                    issuesChip.forceActiveFocus(Qt.TabFocusReason);
                }

                FocusRing {
                    target: issuesChip
                    radius: Math.round(issuesChip.height / 2)
                    ringColor: issuesChip.checked ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.highlightColor
                }
            }

            Kirigami.Chip {
                id: maintenanceChip
                objectName: "historyMaintenanceChip"
                text: Texts.label("maintenance")
                checkable: true
                closable: false
                Accessible.name: i18n("Filter maintenance runs")
                onToggled: {
                    page.applyFilter();
                    maintenanceChip.forceActiveFocus(Qt.TabFocusReason);
                }

                FocusRing {
                    target: maintenanceChip
                    radius: Math.round(maintenanceChip.height / 2)
                    ringColor: maintenanceChip.checked ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.highlightColor
                }
            }

            Kirigami.SearchField {
                id: historySearchField
                objectName: "historySearchField"
                Layout.fillWidth: true
                placeholderText: i18n("Search history")
                Accessible.name: i18n("Filter runs")
                // Ctrl+F reaches it through the window (WindowShortcuts.qml), which also gives its hint.
                focusSequences: []
                onTextChanged: page.applyFilter()
                WrappedToolTip {
                    focusRevision: historySearchField.text.length === 0 ? 1 : 0
                    text: rootWindow.findShortcutText
                    visible: {
                        var hovered = historySearchField.hovered;
                        var focused = historySearchField.activeFocus;
                        return historySearchField.text.length === 0 && (hovered || focused)
                            && rootWindow.findShortcutText !== "";
                    }
                }
            }
        }
    }

    KeyboardList {
        id: runsListView
        objectName: "runsListView"
        model: runsModel
        spacing: Kirigami.Units.smallSpacing
        keyNavigationEnabled: true

        onActiveFocusChanged: {
            if (activeFocus && count > 0 && currentIndex < 0) {
                currentIndex = Math.max(0, runsModel.rowOf(page.selectedRunId));
            }
        }

        Kirigami.PlaceholderMessage {
            objectName: "historyEmptyPlaceholder"
            anchors.centerIn: parent
            width: parent.width - Kirigami.Units.largeSpacing * 4
            // Nothing is known before the first state arrived.
            visible: runsListView.count === 0 && !appBackend.state_loading
            icon.name: "view-history"
            text: page.filterActive ? i18n("No matching runs") : Texts.label("no_runs_yet")
            explanation: page.filterActive ? "" : i18n("Completed, failed, and active backup runs appear here.")
            helpfulAction: page.filterActive ? resetFilterAction : null
        }

        Kirigami.Action {
            id: resetFilterAction
            objectName: "historyResetFilterAction"
            icon.name: "edit-clear-all-symbolic"
            text: i18n("Reset Filter")
            // The button goes away with the placeholder, so the focus moves to the search field.
            onTriggered: {
                page.resetFilter();
                historySearchField.forceActiveFocus(Qt.TabFocusReason);
            }
        }

        section.property: "dayGroup"
        section.delegate: Kirigami.ListSectionHeader {
            id: historySectionHeader
            required property string section
            width: ListView.view.width
            text: section
            contentItem: RowLayout {
                spacing: Kirigami.Units.largeSpacing
                Kirigami.Heading {
                    Layout.maximumWidth: parent.width
                    Layout.alignment: Qt.AlignVCenter
                    opacity: 0.75
                    level: 5
                    type: Kirigami.Heading.Primary
                    text: historySectionHeader.text
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    font.weight: Font.Bold
                    Accessible.ignored: true
                }
                Kirigami.Separator {
                    Layout.fillWidth: true
                    Layout.alignment: Qt.AlignVCenter
                    Accessible.ignored: true
                }
            }
        }

        delegate: Controls.ItemDelegate {
            id: runRow
            objectName: "runListItem"
            required property int index
            required property string runId
            required property string title
            required property string statusText
            required property string statusIcon
            required property string statusColorKind
            required property string dayGroup
            required property string timeShort
            required property string durationText
            required property string summaryText

            width: ListView.view.width
            focusPolicy: Qt.ClickFocus
            highlighted: page.selectedRunId === runId
            readonly property bool shownSelected: highlighted || down
            Accessible.name: title
            // The day stands in the section header above the row, which a screen reader skips.
            Accessible.description: Texts.labelArgs("two_parts", [statusText, dayGroup + " " + timeShort])
            Accessible.selectable: true
            Accessible.selected: highlighted
            // Exposed for the smoke test: selected rows must use the selection text colour.
            readonly property color selectedTextColor: Kirigami.Theme.highlightedTextColor

            onClicked: {
                ListView.view.currentIndex = index;
                page.selectedRunId = runId;
                runRow.forceActiveFocus(Qt.TabFocusReason);
                rootWindow.openRunDetailById(runId);
            }

            FocusRing {
                target: runRow
            }

            contentItem: RowLayout {
                spacing: Kirigami.Units.mediumSpacing

                Kirigami.Icon {
                    source: runRow.statusIcon
                    color: runRow.shownSelected
                        ? Kirigami.Theme.highlightedTextColor
                        : rootWindow.iconColorFor(runRow.statusColorKind, page.Kirigami.Theme)
                    selected: runRow.shownSelected
                    Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                    Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 2

                    Controls.Label {
                        objectName: "runRowTitle"
                        text: Texts.labelArgs("two_parts", [runRow.timeShort, runRow.title])
                        textFormat: Text.PlainText
                        font.bold: true
                        color: runRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }

                    Controls.Label {
                        objectName: "runRowSummary"
                        text: runRow.summaryText !== ""
                            ? Texts.labelArgs("two_parts", [runRow.statusText, runRow.summaryText])
                            : (runRow.durationText !== "" && runRow.durationText !== runRow.statusText
                                ? Texts.labelArgs("two_parts", [runRow.statusText, runRow.durationText])
                                : runRow.statusText)
                        textFormat: Text.PlainText
                        opacity: runRow.shownSelected ? 1.0 : 0.8
                        color: runRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }
                }

                RowChevron {
                    onSelection: runRow.shownSelected
                }
            }
        }
    }
}
