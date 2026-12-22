// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

Kirigami.Dialog {
    id: dialog
    objectName: "cleanupMissingExcludesDialog"
    title: i18n("Clean Up Missing Folders")
    standardButtons: Kirigami.Dialog.Cancel
    padding: Kirigami.Units.largeSpacing
    preferredWidth: Math.min(Kirigami.Units.gridUnit * 40, dialog.rootWindow.width - Kirigami.Units.gridUnit * 2)
    y: parent ? Math.max(0, Math.round((parent.height - implicitHeight) / 2)) : 0

    required property var rootWindow
    required property var appBackend

    signal cleanupApplied(var newFolders, string newLinesText)

    property string backupId: ""
    property string sourcePath: ""
    property var sourceFolders: []
    property string sourceLinesText: ""
    property bool ignoreCase: false
    property var returnFocusTarget: null
    property var fallbackFocusTarget: null
    property bool loading: false
    property var missingItems: []
    property var selectedKeys: ({})
    property int selectedCount: 0

    function openPreview(bId, srcPath, folders, linesText, ignoreCaseFlag, focusTarget, fallbackTarget) {
        scanAnswer.pending = 0;
        applyAnswer.pending = 0;
        dialog.backupId = bId || "";
        dialog.sourcePath = srcPath || "";
        dialog.sourceFolders = folders ? folders.slice() : [];
        dialog.sourceLinesText = linesText || "";
        dialog.ignoreCase = ignoreCaseFlag === true;
        dialog.returnFocusTarget = focusTarget || null;
        dialog.fallbackFocusTarget = fallbackTarget || null;
        dialog.missingItems = [];
        dialog.selectedKeys = ({});
        dialog.selectedCount = 0;
        dialog.loading = true;
        dialog.open();
        scanAnswer.track(dialog.appBackend.scanMissingExcludeFolders(
            dialog.backupId,
            dialog.sourcePath,
            JSON.stringify(dialog.sourceFolders),
            dialog.sourceLinesText,
            dialog.ignoreCase
        ));
    }

    function toggleKey(key, checked) {
        var next = Object.assign({}, dialog.selectedKeys);
        if (checked) {
            next[key] = true;
        } else {
            delete next[key];
        }
        dialog.selectedKeys = next;
        dialog.recountSelected();
    }

    function recountSelected() {
        var count = 0;
        for (var i = 0; i < dialog.missingItems.length; ++i) {
            if (dialog.selectedKeys[dialog.missingItems[i].key] === true) {
                count += 1;
            }
        }
        dialog.selectedCount = count;
    }

    function selectedFolderIndices() {
        var out = [];
        for (var i = 0; i < dialog.missingItems.length; ++i) {
            var item = dialog.missingItems[i];
            if (item.area === "folder" && dialog.selectedKeys[item.key] === true) {
                out.push(item.index);
            }
        }
        return out;
    }

    function selectedLineNumbers() {
        var out = [];
        for (var i = 0; i < dialog.missingItems.length; ++i) {
            var item = dialog.missingItems[i];
            if (item.area === "expert" && dialog.selectedKeys[item.key] === true) {
                out.push(item.line_number);
            }
        }
        return out;
    }

    DaemonAnswer {
        id: scanAnswer
        backend: dialog.appBackend
        onAnswered: function(ok, result) {
            if (!dialog.visible) return;
            dialog.loading = false;
            var plan = ok ? dialog.rootWindow.parseJsonOr(result, {}) : {};
            var folders = Array.isArray(plan.missing_folders) ? plan.missing_folders : [];
            var lines = Array.isArray(plan.missing_expert_lines) ? plan.missing_expert_lines : [];
            var combined = [];
            var sel = {};
            for (var i = 0; i < folders.length; ++i) {
                var fKey = "f:" + folders[i].index;
                combined.push({
                    key: fKey,
                    area: "folder",
                    index: folders[i].index,
                    line_number: 0,
                    display_path: folders[i].rule,
                    resolved_path: folders[i].resolved_path
                });
                sel[fKey] = true;
            }
            for (var j = 0; j < lines.length; ++j) {
                var lKey = "l:" + lines[j].line_number;
                combined.push({
                    key: lKey,
                    area: "expert",
                    index: -1,
                    line_number: lines[j].line_number,
                    display_path: lines[j].raw_line,
                    resolved_path: lines[j].resolved_path
                });
                sel[lKey] = true;
            }
            dialog.missingItems = combined;
            dialog.selectedKeys = sel;
            dialog.recountSelected();
        }
    }

    DaemonAnswer {
        id: applyAnswer
        backend: dialog.appBackend
        onAnswered: function(ok, result) {
            if (!dialog.visible) return;
            dialog.loading = false;
            var res = ok ? dialog.rootWindow.parseJsonOr(result, null) : null;
            if (res && Array.isArray(res.folders)) {
                dialog.cleanupApplied(res.folders, res.lines_text || "");
            }
            dialog.close();
        }
    }

    onClosed: {
        scanAnswer.pending = 0;
        applyAnswer.pending = 0;
        dialog.loading = false;
        Qt.callLater(function() {
            if (dialog.returnFocusTarget && dialog.returnFocusTarget.visible) {
                dialog.returnFocusTarget.forceActiveFocus(Qt.TabFocusReason);
            } else if (dialog.fallbackFocusTarget && dialog.fallbackFocusTarget.visible) {
                dialog.fallbackFocusTarget.forceActiveFocus(Qt.TabFocusReason);
            }
        });
    }

    customFooterActions: [
        DialogAction {
            id: confirmCleanupAction
            objectName: "cleanupMissingConfirmAction"
            icon.name: "edit-delete-symbolic"
            enabled: !dialog.loading && dialog.selectedCount > 0
            text: dialog.selectedCount > 0
                ? i18np("Remove %1 Entry", "Remove %1 Entries", dialog.selectedCount)
                : Texts.label("remove")
            onTriggered: {
                dialog.loading = true;
                applyAnswer.track(dialog.appBackend.applyMissingExcludeCleanup(
                    dialog.backupId,
                    dialog.sourcePath,
                    JSON.stringify(dialog.sourceFolders),
                    dialog.sourceLinesText,
                    JSON.stringify({
                        folder_indices: dialog.selectedFolderIndices(),
                        line_numbers: dialog.selectedLineNumbers()
                    }),
                    dialog.ignoreCase
                ));
            }
        }
    ]
    footer: DialogFooter { dialog: dialog }

    ColumnLayout {
        Layout.fillWidth: true
        Layout.minimumWidth: 0
        spacing: Kirigami.Units.smallSpacing

        RowLayout {
            visible: dialog.loading
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            Controls.BusyIndicator {
                running: dialog.loading
                Layout.preferredWidth: Kirigami.Units.iconSizes.medium
                Layout.preferredHeight: Kirigami.Units.iconSizes.medium
            }

            Controls.Label {
                text: i18n("Checking excluded folders…")
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
                Layout.minimumWidth: 0
            }
        }

        Controls.Label {
            visible: !dialog.loading && dialog.missingItems.length === 0
            objectName: "cleanupMissingEmptyLabel"
            text: i18n("No missing folders found.")
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
            Layout.minimumWidth: 0
        }

        Controls.Label {
            visible: !dialog.loading && dialog.missingItems.length > 0
            text: i18n("These excluded folders no longer exist on disk. Select the entries to remove:")
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
            Layout.minimumWidth: 0
        }

        KeyboardList {
            id: missingList
            visible: !dialog.loading && dialog.missingItems.length > 0
            objectName: "cleanupMissingList"
            Layout.fillWidth: true
            Layout.preferredWidth: 0
            Layout.preferredHeight: Math.min(Kirigami.Units.gridUnit * 12, Math.max(Kirigami.Units.gridUnit * 4, contentHeight + Kirigami.Units.smallSpacing))
            clip: true
            model: dialog.missingItems
            currentIndex: 0
            Controls.ScrollBar.vertical: Controls.ScrollBar {}

            function toggleRow(idx) {
                if (idx < 0 || idx >= dialog.missingItems.length) return;
                var item = dialog.missingItems[idx];
                dialog.toggleKey(item.key, !(dialog.selectedKeys[item.key] === true));
            }

            Keys.onSpacePressed: function(event) {
                toggleRow(currentIndex);
                event.accepted = true;
            }

            delegate: Controls.ItemDelegate {
                id: missingRow
                required property int index
                required property var modelData
                width: ListView.view.width
                focusPolicy: Qt.ClickFocus
                highlighted: ListView.isCurrentItem
                readonly property bool shownSelected: highlighted || down
                Accessible.name: i18n("Remove %1", modelData.display_path)
                onClicked: {
                    ListView.view.currentIndex = index;
                    missingList.toggleRow(index);
                }

                contentItem: RowLayout {
                    spacing: Kirigami.Units.smallSpacing

                    Controls.CheckBox {
                        objectName: "cleanupMissingCheck_" + missingRow.index
                        focusPolicy: Qt.ClickFocus
                        checked: dialog.selectedKeys[modelData.key] === true
                        Accessible.name: i18n("Remove %1", modelData.display_path)
                        onToggled: {
                            dialog.toggleKey(modelData.key, checked);
                            checked = Qt.binding(function() {
                                return dialog.selectedKeys[modelData.key] === true;
                            });
                        }
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        spacing: 0

                        Controls.Label {
                            text: modelData.display_path
                            textFormat: Text.PlainText
                            font: Kirigami.Theme.fixedWidthFont
                            color: missingRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                            elide: Text.ElideMiddle
                            property bool smokeAllowElide: true
                            Layout.fillWidth: true
                            Layout.minimumWidth: 0
                        }

                        Controls.Label {
                            objectName: "cleanupMissingArea_" + missingRow.index
                            text: modelData.area === "folder"
                                ? i18n("Excluded Folders")
                                : i18n("Expert Rules · Line %1", modelData.line_number)
                            textFormat: Text.PlainText
                            font: Kirigami.Theme.smallFont
                            color: missingRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                            opacity: missingRow.shownSelected ? 0.9 : 0.8
                            wrapMode: Text.WordWrap
                            Layout.fillWidth: true
                            Layout.minimumWidth: 0
                        }
                    }
                }
            }
        }
    }
}
