// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

Kirigami.Dialog {
    id: dialog
    objectName: "importExcludeFoldersDialog"
    title: i18n("Import Folders from Expert Rules")
    standardButtons: Kirigami.Dialog.Cancel
    padding: Kirigami.Units.largeSpacing
    preferredWidth: Math.min(Kirigami.Units.gridUnit * 40, dialog.rootWindow.width - Kirigami.Units.gridUnit * 2)
    y: parent ? Math.max(0, Math.round((parent.height - implicitHeight) / 2)) : 0

    required property var rootWindow
    required property var appBackend

    signal importApplied(var newFolders, string newLinesText)

    property var sourceFolders: []
    property string sourceLinesText: ""
    property var returnFocusTarget: null
    property var fallbackFocusTarget: null
    property bool loading: false
    property var importableItems: []
    property var keptItems: []
    property var selectedLines: ({})
    property int selectedCount: 0

    function openPreview(folders, linesText, focusTarget, fallbackTarget) {
        planAnswer.pending = 0;
        applyAnswer.pending = 0;
        dialog.sourceFolders = folders ? folders.slice() : [];
        dialog.sourceLinesText = linesText || "";
        dialog.returnFocusTarget = focusTarget || null;
        dialog.fallbackFocusTarget = fallbackTarget || null;
        dialog.importableItems = [];
        dialog.keptItems = [];
        dialog.selectedLines = ({});
        dialog.selectedCount = 0;
        dialog.loading = true;
        dialog.open();
        planAnswer.track(dialog.appBackend.planExcludeFolderImport(
            JSON.stringify(dialog.sourceFolders),
            dialog.sourceLinesText
        ));
    }

    function toggleLine(lineNumber, checked) {
        var next = Object.assign({}, dialog.selectedLines);
        if (checked) {
            next[lineNumber] = true;
        } else {
            delete next[lineNumber];
        }
        dialog.selectedLines = next;
        dialog.recountSelected();
    }

    function recountSelected() {
        var count = 0;
        for (var i = 0; i < dialog.importableItems.length; ++i) {
            if (dialog.selectedLines[dialog.importableItems[i].line_number] === true) {
                count += 1;
            }
        }
        dialog.selectedCount = count;
    }

    function selectedLineNumbers() {
        var out = [];
        for (var i = 0; i < dialog.importableItems.length; ++i) {
            var ln = dialog.importableItems[i].line_number;
            if (dialog.selectedLines[ln] === true) {
                out.push(ln);
            }
        }
        return out;
    }

    function folderNoteText(item) {
        if (!item) return "";
        if (!item.exists_on_disk && item.already_in_folders) {
            return i18n("Not found on disk · Already in Excluded Folders");
        }
        if (!item.exists_on_disk) {
            return i18n("Not found on disk");
        }
        if (item.already_in_folders) {
            return i18n("Already in Excluded Folders");
        }
        return "";
    }

    function skipReasonText(reason) {
        if (reason === "glob_pattern") return i18n("Glob pattern");
        if (reason === "negation") return i18n("Exception (!)");
        if (reason === "after_negation") return i18n("Follows an exception (!)");
        if (reason === "relative_path") return i18n("Relative pattern");
        if (reason === "parent_traversal") return i18n("Contains ‘..’");
        if (reason === "unsupported_var") return i18n("Uses variable or ‘~’");
        if (reason === "not_a_directory") return i18n("Regular file");
        if (reason === "invalid_syntax") return i18n("Invalid pattern");
        return "";
    }

    DaemonAnswer {
        id: planAnswer
        backend: dialog.appBackend
        onAnswered: function(ok, result) {
            if (!dialog.visible) return;
            dialog.loading = false;
            var plan = ok ? dialog.rootWindow.parseJsonOr(result, {}) : {};
            var imp = Array.isArray(plan.importable) ? plan.importable : [];
            var kept = Array.isArray(plan.kept) ? plan.kept : [];
            var sel = {};
            for (var i = 0; i < imp.length; ++i) {
                sel[imp[i].line_number] = true;
            }
            dialog.importableItems = imp;
            dialog.keptItems = kept;
            dialog.selectedLines = sel;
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
                dialog.importApplied(res.folders, res.lines_text || "");
            }
            dialog.close();
        }
    }

    onClosed: {
        planAnswer.pending = 0;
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
            id: confirmImportAction
            objectName: "importExcludeFoldersConfirmAction"
            icon.name: "dialog-ok-apply-symbolic"
            enabled: !dialog.loading && dialog.selectedCount > 0
            text: dialog.selectedCount > 0
                ? i18np("Import %1 Folder", "Import %1 Folders", dialog.selectedCount)
                : i18n("Import")
            onTriggered: {
                dialog.loading = true;
                applyAnswer.track(dialog.appBackend.applyExcludeFolderImport(
                    JSON.stringify(dialog.sourceFolders),
                    dialog.sourceLinesText,
                    JSON.stringify(dialog.selectedLineNumbers())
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
                text: i18n("Checking Expert Rules…")
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
                Layout.minimumWidth: 0
            }
        }

        Controls.Label {
            visible: !dialog.loading && dialog.importableItems.length === 0
            objectName: "importExcludeFoldersEmptyLabel"
            text: i18n("No folder paths can be imported from Expert Rules.")
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
            Layout.minimumWidth: 0
        }

        Controls.Label {
            visible: !dialog.loading && dialog.importableItems.length > 0
            text: i18n("Selected paths are moved to Excluded Folders without changing backup behaviour:")
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
            Layout.minimumWidth: 0
        }

        KeyboardList {
            id: importList
            visible: !dialog.loading && dialog.importableItems.length > 0
            objectName: "importExcludeFoldersList"
            Layout.fillWidth: true
            Layout.preferredWidth: 0
            Layout.preferredHeight: Math.min(Kirigami.Units.gridUnit * 11, Math.max(Kirigami.Units.gridUnit * 4, contentHeight + Kirigami.Units.smallSpacing))
            clip: true
            model: dialog.importableItems
            currentIndex: 0
            Controls.ScrollBar.vertical: Controls.ScrollBar {}

            function toggleRow(idx) {
                if (idx < 0 || idx >= dialog.importableItems.length) return;
                var item = dialog.importableItems[idx];
                dialog.toggleLine(item.line_number, !(dialog.selectedLines[item.line_number] === true));
            }

            Keys.onSpacePressed: function(event) {
                toggleRow(currentIndex);
                event.accepted = true;
            }

            delegate: Controls.ItemDelegate {
                id: folderRow
                required property int index
                required property var modelData
                width: ListView.view.width
                focusPolicy: Qt.ClickFocus
                highlighted: ListView.isCurrentItem
                readonly property bool shownSelected: highlighted || down
                Accessible.name: i18n("Import %1", modelData.normalized_path)
                onClicked: {
                    ListView.view.currentIndex = index;
                    importList.toggleRow(index);
                }

                contentItem: RowLayout {
                    width: parent.width
                    spacing: Kirigami.Units.smallSpacing

                    Controls.CheckBox {
                        objectName: "importFolderCheck_" + folderRow.index
                        focusPolicy: Qt.ClickFocus
                        checked: dialog.selectedLines[modelData.line_number] === true
                        Accessible.name: i18n("Import %1", modelData.normalized_path)
                        onToggled: {
                            dialog.toggleLine(modelData.line_number, checked);
                            checked = Qt.binding(function() {
                                return dialog.selectedLines[modelData.line_number] === true;
                            });
                        }
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        spacing: 0

                        Controls.Label {
                            text: modelData.normalized_path
                            textFormat: Text.PlainText
                            font: Kirigami.Theme.fixedWidthFont
                            color: folderRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                            elide: Text.ElideMiddle
                            property bool smokeAllowElide: true
                            Layout.fillWidth: true
                            Layout.minimumWidth: 0
                        }

                        Controls.Label {
                            objectName: "importFolderNote_" + folderRow.index
                            visible: dialog.folderNoteText(modelData) !== ""
                            text: dialog.folderNoteText(modelData)
                            textFormat: Text.PlainText
                            font: Kirigami.Theme.smallFont
                            color: folderRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                            opacity: folderRow.shownSelected ? 0.9 : 0.8
                            wrapMode: Text.WordWrap
                            Layout.fillWidth: true
                            Layout.minimumWidth: 0
                        }
                    }
                }
            }
        }

        Kirigami.Heading {
            visible: !dialog.loading && dialog.keptItems.length > 0
            level: 4
            Layout.topMargin: Kirigami.Units.smallSpacing
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            wrapMode: Text.WordWrap
            text: i18n("Stays in Expert Rules")
        }

        Controls.ScrollView {
            id: keptScroll
            visible: !dialog.loading && dialog.keptItems.length > 0
            objectName: "importExcludeFoldersKeptScrollView"
            Controls.ScrollBar.horizontal.policy: Controls.ScrollBar.AlwaysOff
            Layout.fillWidth: true
            Layout.preferredWidth: 0
            Layout.preferredHeight: Math.min(Kirigami.Units.gridUnit * 8, Math.max(Kirigami.Units.gridUnit * 3, keptCol.implicitHeight + Kirigami.Units.smallSpacing))
            clip: true

            ColumnLayout {
                id: keptCol
                width: keptScroll.availableWidth
                spacing: Kirigami.Units.smallSpacing

                Repeater {
                    model: dialog.keptItems

                    delegate: RowLayout {
                        required property var modelData
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        spacing: Kirigami.Units.smallSpacing

                        Controls.Label {
                            text: modelData.raw_line
                            textFormat: Text.PlainText
                            font: Kirigami.Theme.fixedWidthFont
                            elide: Text.ElideMiddle
                            property bool smokeAllowElide: true
                            Layout.fillWidth: true
                            Layout.minimumWidth: 0
                        }

                        Controls.Label {
                            text: dialog.skipReasonText(modelData.reason)
                            textFormat: Text.PlainText
                            font: Kirigami.Theme.smallFont
                            opacity: 0.75
                            wrapMode: Text.WordWrap
                            horizontalAlignment: Text.AlignRight
                            Layout.maximumWidth: Math.round(keptScroll.availableWidth * 0.45)
                        }
                    }
                }
            }
        }
    }
}
