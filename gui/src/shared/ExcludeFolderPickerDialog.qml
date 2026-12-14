// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Movable, resizable, root-scoped modal window for selecting multiple folders to exclude.
Kirigami.ApplicationWindow {
    id: dialog
    objectName: "excludeFolderPickerDialog"
    title: i18n("Choose Folders to Exclude")
    flags: Qt.Dialog
    modality: Qt.WindowModal
    transientParent: dialog.rootWindow
    visible: false
    width: Math.round(Kirigami.Units.gridUnit * 38)
    height: Math.round(Kirigami.Units.gridUnit * 30)
    minimumWidth: Math.round(Kirigami.Units.gridUnit * 24)
    minimumHeight: Math.round(Kirigami.Units.gridUnit * 20)

    readonly property bool opened: visible

    required property var rootWindow
    required property var appBackend
    property var returnFocusTarget: null

    signal foldersSelected(var rules)

    property var existingRules: []
    property string rootDir: ""
    property string currentDir: ""
    property var allEntries: []
    property var filteredEntries: []
    property var breadcrumbs: []
    property var selectedList: []
    property int selectedCount: 0
    property bool showHidden: false
    property string filterText: ""
    property bool loading: false
    property bool showBusy: false
    property bool closing: false
    property string loadError: ""

    Component.onCompleted: {
        quitAction.enabled = false;
        for (const obj of pageStack.data) {
            if (String(obj).startsWith("QQuickShortcut") && obj.sequences.indexOf(StandardKey.Back) >= 0) {
                obj.enabled = false;
            }
        }
    }

    function openPicker(sourcePath, existingFolders) {
        dialog.closing = false;
        dialog.existingRules = existingFolders || [];
        dialog.rootDir = "";
        dialog.currentDir = "";
        dialog.allEntries = [];
        dialog.filteredEntries = [];
        dialog.breadcrumbs = [];
        dialog.selectedList = [];
        dialog.selectedCount = 0;
        dialog.showHidden = false;
        dialog.filterText = "";
        filterField.resetFilter();
        dialog.loadError = "";
        dialog.loading = true;
        dialog.showBusy = false;
        busyDelayTimer.restart();
        folderList.currentIndex = -1;
        dialog.visible = true;
        if (Qt.platform.pluginName !== "offscreen") {
            dialog.raise();
        }
        dialog.requestActivate();
        filterField.forceActiveFocus(Qt.TabFocusReason);
        pickerAnswer.track(
            dialog.appBackend.openExcludeFolderPicker(
                sourcePath || "",
                JSON.stringify(dialog.existingRules)
            )
        );
    }

    function closePicker() {
        if (!dialog.visible && !dialog.closing) return;
        dialog.closing = true;
        busyDelayTimer.stop();
        dialog.showBusy = false;
        dialog.loading = false;
        if (pickerAnswer.waiting) {
            dialog.appBackend.forgetDaemonCall(pickerAnswer.pending);
            pickerAnswer.pending = 0;
        }
        dialog.appBackend.closeExcludeFolderPicker();
        dialog.allEntries = [];
        dialog.filteredEntries = [];
        dialog.breadcrumbs = [];
        dialog.selectedList = [];
        dialog.selectedCount = 0;
        dialog.visible = false;
        dialog.closing = false;
        if (dialog.returnFocusTarget && dialog.returnFocusTarget.visible) {
            if (dialog.rootWindow && dialog.rootWindow.requestActivate) {
                dialog.rootWindow.requestActivate();
            }
            dialog.returnFocusTarget.forceActiveFocus(Qt.TabFocusReason);
        }
    }

    function close() {
        dialog.closePicker();
    }

    onClosing: function(close) {
        close.accepted = false;
        dialog.closePicker();
    }

    function navigateTo(targetDir) {
        if (!targetDir || targetDir === dialog.currentDir) return;
        dialog.filterText = "";
        filterField.resetFilter();
        dialog.loadError = "";
        dialog.loading = true;
        dialog.showBusy = false;
        busyDelayTimer.restart();
        folderList.currentIndex = -1;
        pickerAnswer.track(
            dialog.appBackend.listExcludeSubfolders(
                dialog.rootDir,
                targetDir,
                JSON.stringify(dialog.existingRules),
                JSON.stringify(dialog.selectedList)
            )
        );
    }

    function navigateUp() {
        if (dialog.breadcrumbs.length <= 1) return;
        var parentCrumb = dialog.breadcrumbs[dialog.breadcrumbs.length - 2];
        if (parentCrumb && parentCrumb.path) {
            if (dialog.activeFocusItem && dialog.activeFocusItem.objectName.indexOf("excludePickerCrumb_") === 0) {
                filterField.forceActiveFocus(Qt.TabFocusReason);
            }
            dialog.navigateTo(parentCrumb.path);
        }
    }

    function rebuildBreadcrumbs() {
        if (!dialog.rootDir || !dialog.currentDir) {
            dialog.breadcrumbs = [];
            return;
        }
        var rootLabel = dialog.rootDir === "/" ? "/" : dialog.rootDir.split("/").pop();
        var crumbs = [{ label: rootLabel, path: dialog.rootDir }];
        if (dialog.currentDir !== dialog.rootDir && dialog.currentDir.indexOf(dialog.rootDir) === 0) {
            var rel = dialog.currentDir.slice(dialog.rootDir.length);
            if (rel.charAt(0) === "/") rel = rel.slice(1);
            if (rel.length > 0) {
                var parts = rel.split("/");
                var acc = dialog.rootDir === "/" ? "" : dialog.rootDir;
                for (var i = 0; i < parts.length; ++i) {
                    acc = acc + "/" + parts[i];
                    crumbs.push({ label: parts[i], path: acc });
                }
            }
        }
        dialog.breadcrumbs = crumbs;
    }

    function applyFilter() {
        var q = dialog.filterText.trim().toLowerCase();
        var out = [];
        for (var i = 0; i < dialog.allEntries.length; ++i) {
            var entry = dialog.allEntries[i];
            if (!dialog.showHidden && entry.isHidden) continue;
            if (q !== "" && entry.name.toLowerCase().indexOf(q) === -1) continue;
            out.push(entry);
        }
        dialog.filteredEntries = out;
    }

    function isSelected(rule) {
        return dialog.selectedList.indexOf(rule) !== -1;
    }

    function hasExcludedDescendant(rule) {
        if (!rule) return false;
        return dialog.appBackend.hasExcludedDescendant(
            JSON.stringify(dialog.existingRules),
            JSON.stringify(dialog.selectedList),
            rule
        );
    }

    function toggleRule(rule) {
        if (!rule) return;
        var nextJson = dialog.appBackend.togglePendingExcludeRule(
            JSON.stringify(dialog.selectedList),
            rule
        );
        var next = dialog.rootWindow.parseJsonOr(nextJson, dialog.selectedList);
        dialog.selectedList = next;
        dialog.selectedCount = next.length;
    }

    function clearSelection() {
        dialog.selectedList = [];
        dialog.selectedCount = 0;
        if (dialog.currentDir && dialog.rootDir) {
            dialog.loadError = "";
            dialog.loading = true;
            pickerAnswer.track(
                dialog.appBackend.listExcludeSubfolders(
                    dialog.rootDir,
                    dialog.currentDir,
                    JSON.stringify(dialog.existingRules),
                    JSON.stringify(dialog.selectedList)
                )
            );
        }
    }

    function selectedRulesList() {
        return dialog.selectedList.slice();
    }

    ReturnActivator {
        id: returnActivator
    }

    function canActivateFocusedControlWithReturn() {
        return returnActivator.canActivate(dialog.activeFocusItem);
    }

    function activateFocusedControlWithReturn() {
        returnActivator.activate(dialog.activeFocusItem);
    }

    function handleEscape() {
        dialog.closePicker();
        return true;
    }

    Component.onDestruction: {
        if (pickerAnswer.waiting) {
            dialog.appBackend.forgetDaemonCall(pickerAnswer.pending);
            pickerAnswer.pending = 0;
        }
        dialog.appBackend.closeExcludeFolderPicker();
    }

    Timer {
        id: busyDelayTimer
        interval: 150
        onTriggered: {
            if (dialog.loading) dialog.showBusy = true;
        }
    }

    DaemonAnswer {
        id: pickerAnswer
        objectName: "excludePickerAnswer"
        backend: dialog.appBackend
        onAnswered: function(ok, result) {
            if (!dialog.visible || dialog.closing) return;
            busyDelayTimer.stop();
            dialog.loading = false;
            dialog.showBusy = false;
            var reply = ok ? dialog.rootWindow.parseJsonOr(result, null) : null;
            if (!reply) {
                dialog.loadError = i18n("Could not load folders.");
                return;
            }
            dialog.rootDir = reply.root || "";
            dialog.currentDir = reply.dir || "";
            dialog.loadError = reply.error || "";
            dialog.allEntries = reply.entries || [];
            dialog.rebuildBreadcrumbs();
            dialog.applyFilter();
            if (folderList.activeFocus && folderList.count > 0 && folderList.currentIndex < 0) {
                folderList.enterFirstRowIfNone();
            }
        }
    }

    Shortcut {
        sequence: "Escape"
        enabled: dialog.visible
        onActivated: dialog.closePicker()
    }

    Shortcut {
        sequence: "Ctrl+H"
        enabled: dialog.visible
        onActivated: {
            dialog.showHidden = !dialog.showHidden;
            dialog.applyFilter();
        }
    }

    Shortcut {
        sequence: "Alt+Up"
        enabled: dialog.visible
        onActivated: dialog.navigateUp()
    }

    Shortcut {
        sequence: "Backspace"
        enabled: dialog.visible && !filterField.activeFocus
        onActivated: dialog.navigateUp()
    }

    pageStack.globalToolBar.style: Kirigami.ApplicationHeaderStyle.None
    pageStack.initialPage: Kirigami.Page {
        title: dialog.title
        padding: Kirigami.Units.largeSpacing
        globalToolBarStyle: Kirigami.ApplicationHeaderStyle.None

        ColumnLayout {
            anchors.fill: parent
            spacing: Kirigami.Units.smallSpacing

            Keys.onPressed: function(event) {
                if (event.key === Qt.Key_Escape) {
                    dialog.closePicker();
                    event.accepted = true;
                } else if (event.key === Qt.Key_H && (event.modifiers & Qt.ControlModifier)) {
                    dialog.showHidden = !dialog.showHidden;
                    dialog.applyFilter();
                    event.accepted = true;
                } else if (event.key === Qt.Key_Up && (event.modifiers & Qt.AltModifier)) {
                    dialog.navigateUp();
                    event.accepted = true;
                } else if (event.key === Qt.Key_Backspace && !filterField.activeFocus) {
                    dialog.navigateUp();
                    event.accepted = true;
                }
            }

            // Clickable root-scoped path breadcrumb
            Flow {
                id: breadcrumbFlow
                objectName: "excludePickerBreadcrumbs"
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                // Not a list: the path row, a row of breadcrumb buttons.
                Repeater {
                    model: dialog.breadcrumbs
                    delegate: RowLayout {
                        required property int index
                        required property var modelData
                        spacing: Kirigami.Units.smallSpacing

                        Controls.Label {
                            visible: index > 0
                            text: "›"
                            opacity: 0.75
                        }

                        Controls.AbstractButton {
                            id: crumbBtn
                            objectName: "excludePickerCrumb_" + index
                            enabled: index < dialog.breadcrumbs.length - 1
                            Layout.maximumWidth: Kirigami.Units.gridUnit * 12
                            Accessible.name: modelData.label
                            onClicked: {
                                filterField.forceActiveFocus(Qt.TabFocusReason);
                                dialog.navigateTo(modelData.path);
                            }
                            FocusRing { target: crumbBtn }
                            contentItem: Controls.Label {
                                text: modelData.label
                                textFormat: Text.PlainText
                                elide: Text.ElideMiddle
                                color: index < dialog.breadcrumbs.length - 1 ? Kirigami.Theme.linkColor : Kirigami.Theme.textColor
                                font.underline: crumbBtn.hovered && index < dialog.breadcrumbs.length - 1
                                opacity: index < dialog.breadcrumbs.length - 1 ? 1.0 : 0.75
                            }
                        }
                    }
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                FilterField {
                    id: filterField
                    objectName: "excludePickerFilterField"
                    Layout.fillWidth: true
                    filterName: i18n("Filter folders")
                    onFilterRequested: function(text) {
                        dialog.filterText = text;
                        dialog.applyFilter();
                    }
                }

                Controls.CheckBox {
                    id: showHiddenCheck
                    objectName: "excludePickerShowHiddenCheck"
                    text: i18n("Show hidden folders")
                    Accessible.name: text
                    checked: dialog.showHidden
                    onToggled: {
                        dialog.showHidden = checked;
                        checked = Qt.binding(function() { return dialog.showHidden; });
                        dialog.applyFilter();
                    }
                }
            }

            LiteralMessage {
                id: pickerErrorBanner
                objectName: "excludePickerErrorBanner"
                Layout.fillWidth: true
                type: Kirigami.MessageType.Information
                visible: dialog.loadError !== ""
                plainText: dialog.loadError
            }

            Kirigami.Separator {
                Layout.fillWidth: true
            }

            Item {
                id: listContainer
                objectName: "excludePickerListContainer"
                Layout.fillWidth: true
                Layout.fillHeight: true
                clip: true

                KeyboardList {
                    id: folderList
                    objectName: "excludePickerFolderList"
                    anchors.fill: parent
                    clip: true
                    model: dialog.filteredEntries
                    currentIndex: -1
                    Controls.ScrollBar.vertical: Controls.ScrollBar {}

                    delegate: Controls.ItemDelegate {
                        id: row
                        required property int index
                        required property var modelData
                        readonly property bool shownSelected: highlighted || down
                        readonly property bool isDisabled: modelData.status !== "available"
                        readonly property bool isChecked: dialog.isSelected(modelData.rule)
                        readonly property bool isPartiallyChecked: !row.isDisabled
                            && !row.isChecked
                            && dialog.hasExcludedDescendant(modelData.rule)
                        readonly property string partialHintText: i18n("Contains excluded subfolders")

                        objectName: "excludePickerRow_" + index
                        width: ListView.view.width
                        highlighted: ListView.isCurrentItem
                        focusPolicy: Qt.ClickFocus
                        Accessible.name: modelData.name + (
                            row.isDisabled
                                ? " (" + (modelData.status === "already_excluded"
                                    ? i18n("Already excluded")
                                    : i18n("Parent excluded")) + ")"
                                : (row.isPartiallyChecked ? " (" + row.partialHintText + ")" : "")
                        )

                        Accessible.description: row.isChecked
                            ? i18n("Selected for exclusion")
                            : (row.isPartiallyChecked ? row.partialHintText : "")

                        Keys.onSpacePressed: function(event) {
                            if (!row.isDisabled) {
                                dialog.toggleRule(row.modelData.rule);
                            }
                            event.accepted = true;
                        }
                        Keys.onReturnPressed: function(event) {
                            dialog.navigateTo(row.modelData.path);
                            event.accepted = true;
                        }
                        Keys.onEnterPressed: function(event) {
                            dialog.navigateTo(row.modelData.path);
                            event.accepted = true;
                        }

                        onClicked: {
                            folderList.currentIndex = index;
                            dialog.navigateTo(modelData.path);
                        }

                        FocusRing { target: row }

                        contentItem: RowLayout {
                            spacing: Kirigami.Units.smallSpacing

                            Controls.CheckBox {
                                objectName: "excludePickerCheck_" + row.index
                                checkState: row.isChecked
                                    ? Qt.Checked
                                    : (row.isPartiallyChecked ? Qt.PartiallyChecked : Qt.Unchecked)
                                enabled: !row.isDisabled
                                focusPolicy: Qt.NoFocus
                                Accessible.name: i18n("Select %1", row.modelData.name)
                                Accessible.description: row.isPartiallyChecked ? row.partialHintText : ""
                                onToggled: {
                                    folderList.currentIndex = row.index;
                                    dialog.toggleRule(row.modelData.rule);
                                    checkState = Qt.binding(function() {
                                        return row.isChecked
                                            ? Qt.Checked
                                            : (row.isPartiallyChecked ? Qt.PartiallyChecked : Qt.Unchecked);
                                    });
                                }
                            }

                            RowIcon {
                                source: "folder-symbolic"
                                onSelection: row.shownSelected
                                opacity: row.isDisabled ? 0.6 : 1.0
                            }

                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 0

                                Controls.Label {
                                    text: row.modelData.name
                                    textFormat: Text.PlainText
                                    elide: Text.ElideMiddle
                                    Layout.fillWidth: true
                                    color: row.shownSelected
                                        ? Kirigami.Theme.highlightedTextColor
                                        : Kirigami.Theme.textColor
                                    opacity: row.isDisabled ? 0.6 : 1.0
                                }

                                Controls.Label {
                                    objectName: "excludePickerStatus_" + row.index
                                    visible: row.isDisabled
                                    text: row.modelData.status === "already_excluded"
                                        ? i18n("Already excluded")
                                        : i18n("Parent excluded")
                                    textFormat: Text.PlainText
                                    font: Kirigami.Theme.smallFont
                                    elide: Text.ElideRight
                                    Layout.fillWidth: true
                                    color: row.shownSelected
                                        ? Kirigami.Theme.highlightedTextColor
                                        : Kirigami.Theme.textColor
                                    opacity: 0.75
                                }
                            }

                            RowChevron {
                                onSelection: row.shownSelected
                            }
                        }
                    }
                }

                Controls.BusyIndicator {
                    anchors.centerIn: parent
                    running: dialog.showBusy
                    visible: dialog.showBusy
                }

                Kirigami.PlaceholderMessage {
                    anchors.centerIn: parent
                    width: parent.width - Kirigami.Units.largeSpacing * 2
                    visible: !dialog.loading && dialog.loadError === "" && dialog.filteredEntries.length === 0
                    text: dialog.filterText.trim() !== ""
                        ? i18n("No matching folders.")
                        : i18n("No subfolders.")
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                Controls.Label {
                    id: selectionSummaryLabel
                    objectName: "excludePickerSelectionSummary"
                    Layout.fillWidth: true
                    text: dialog.selectedCount === 0
                        ? i18n("No folders selected")
                        : i18np("%1 folder selected", "%1 folders selected", dialog.selectedCount)
                    elide: Text.ElideRight
                    opacity: 0.75
                }

                Controls.Button {
                    id: clearSelectionButton
                    objectName: "excludePickerClearButton"
                    text: Texts.label("clear_selection")
                    enabled: dialog.selectedCount > 0
                    Accessible.name: text
                    onClicked: {
                        if (folderList.count > 0) {
                            folderList.forceActiveFocus(Qt.TabFocusReason);
                        } else {
                            filterField.forceActiveFocus(Qt.TabFocusReason);
                        }
                        dialog.clearSelection();
                    }
                }
            }
        }
    }

    footer: Controls.DialogButtonBox {
        Controls.Button {
            id: confirmExcludeButton
            objectName: "excludePickerConfirmAction"
            icon.name: "list-add-symbolic"
            text: dialog.selectedCount > 0
                ? i18np("Exclude %1 Folder", "Exclude %1 Folders", dialog.selectedCount)
                : i18n("Exclude Folders")
            enabled: dialog.selectedCount > 0
            highlighted: true
            Accessible.name: text
            Controls.DialogButtonBox.buttonRole: Controls.DialogButtonBox.AcceptRole
            onClicked: {
                dialog.foldersSelected(dialog.selectedRulesList());
                dialog.closePicker();
            }
        }

        Controls.Button {
            objectName: "excludePickerCancelButton"
            text: Texts.label("cancel")
            icon.name: "dialog-cancel-symbolic"
            Accessible.name: text
            Controls.DialogButtonBox.buttonRole: Controls.DialogButtonBox.RejectRole
            onClicked: dialog.closePicker()
        }
    }
}
