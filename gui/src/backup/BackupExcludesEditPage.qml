// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

EditorPage {
    id: page
    objectName: "backupExcludesEditPage"
    title: Texts.label("exclude_rules")
    horizontalScrollBarPolicy: Qt.ScrollBarAlwaysOff

    required property string backupId

    property var initialData: rootWindow.findBackupData(backupId)
    property string savedExcludesJson: initialData ? initialData.excludesJson : "{}"
    property bool hydrating: false

    property var folders: []
    property string autoExcludeFolder: ""
    property string excludesText: ""
    property bool excludeCaches: false
    property bool excludeTrash: false
    property bool oneFileSystem: false
    property bool sizeLimitEnabled: false
    property int sizeLimitNumber: 0
    property string sizeLimitUnit: "M"
    property bool ignoreCase: false
    property string excludeIfPresentText: ""
    property string saveErrorText: ""
    property var lintWarnings: []
    property var missingFoldersMap: ({})
    property var missingExpertLines: []
    property int missingTotalCount: 0
    property int missingScanCount: 0
    property string testPathResultText: ""
    property bool testPathIncluded: true
    property bool hasTestPathResult: false
    readonly property bool asyncChecksLoading: lintAnswer.waiting || missingScanAnswer.waiting

    readonly property var sizeUnitLabels: ["KB", "MB", "GB", "TB"]
    readonly property var sizeUnitSuffixes: ["K", "M", "G", "T"]

    // The fields as core reads them.
    function currentForm() {
        return {
            folders: folders,
            lines_text: excludesText,
            exclude_caches: excludeCaches,
            exclude_trash: excludeTrash,
            one_file_system: oneFileSystem,
            size_limit_enabled: sizeLimitEnabled,
            size_limit_num: sizeLimitNumber,
            size_limit_unit: sizeLimitUnit,
            ignore_case: ignoreCase,
            markers_text: excludeIfPresentText
        };
    }

    // What core makes of the fields: the rules, whether they differ from the saved ones, and
    // how many expert rules the simple mode does not show.
    readonly property var formState: rootWindow.parseJsonOr(
        GuiHelpers.excludeFormState(JSON.stringify(currentForm()), savedExcludesJson), ({}))

    property bool syncingExcludesText: false

    function setExcludesText(next) {
        var value = next !== undefined && next !== null ? String(next) : "";
        excludesText = value;
        if (excludesTextArea && excludesTextArea.text !== value) {
            syncingExcludesText = true;
            excludesTextArea.text = value;
            syncingExcludesText = false;
        }
    }

    function loadFromExcludesJson(jsonStr) {
        hydrating = true;
        var form = rootWindow.parseJsonOr(GuiHelpers.excludeFormJson(jsonStr), {});
        folders = form.folders;
        setExcludesText(form.lines_text);
        excludeCaches = form.exclude_caches;
        excludeTrash = form.exclude_trash;
        oneFileSystem = form.one_file_system;
        sizeLimitEnabled = form.size_limit_enabled;
        sizeLimitNumber = form.size_limit_num;
        sizeLimitUnit = form.size_limit_unit;
        ignoreCase = form.ignore_case;
        excludeIfPresentText = form.markers_text;
        hydrating = false;
        missingFoldersMap = ({});
        missingExpertLines = [];
        missingTotalCount = 0;
        refreshLint();
        refreshMissingScan();
    }

    function currentExcludesJson() {
        return JSON.stringify(formState.rules || {});
    }

    readonly property int expertRuleCount: formState.expert_rule_count || 0
    readonly property bool hasImportableFolders: formState.has_importable_folders === true

    dirty: initialData !== null && formState.dirty === true

    // Shows the backup as the daemon has it now, with its revision.
    function reloadFromDaemon() {
        initialData = rootWindow.findBackupData(backupId);
        revision = appBackend.backupRevision(backupId);
        if (initialData) {
            savedExcludesJson = initialData.excludesJson;
            autoExcludeFolder = GuiHelpers.autoExcludeForBackup(backupId);
            loadFromExcludesJson(savedExcludesJson);
        } else {
            autoExcludeFolder = "";
        }
    }

    Component.onCompleted: reloadFromDaemon()
    Component.onDestruction: {
        excludeFolderPickerDialog.close();
        importExcludeFoldersDialog.close();
        cleanupMissingExcludesDialog.close();
    }

    Connections {
        target: page.rootWindow.pageStack
        function onDepthChanged() {
            var stack = page.rootWindow.pageStack;
            if (!stack || stack.depth === 0 || stack.get(stack.depth - 1) !== page) {
                excludeFolderPickerDialog.close();
                importExcludeFoldersDialog.close();
                cleanupMissingExcludesDialog.close();
            }
        }
    }

    // The lint and the path test asked for last; an older answer is not shown.
    DaemonAnswer {
        id: lintAnswer
        backend: page.appBackend
        onAnswered: function(ok, result) {
            page.lintWarnings = page.rootWindow.parseJsonOr(result, []);
        }
    }

    DaemonAnswer {
        id: missingScanAnswer
        backend: page.appBackend
        onAnswered: function(ok, result) {
            var plan = ok ? page.rootWindow.parseJsonOr(result, {}) : {};
            var mFolders = Array.isArray(plan.missing_folders) ? plan.missing_folders : [];
            var mLines = Array.isArray(plan.missing_expert_lines) ? plan.missing_expert_lines : [];
            var map = {};
            for (var i = 0; i < mFolders.length; ++i) {
                map[mFolders[i].index] = true;
            }
            var hadTopFocus = cleanupMissingExcludesButton.activeFocus;
            var bannerBtn = page.rootWindow.findActionButton(missingExpertRulesNotice, cleanupMissingExpertRulesAction);
            var hadBannerFocus = bannerBtn !== null && bannerBtn.activeFocus;
            page.missingFoldersMap = map;
            page.missingExpertLines = mLines;
            page.missingTotalCount = mFolders.length + mLines.length;
            if (hadTopFocus && page.missingTotalCount === 0 && addExcludeFolderButton.visible) {
                addExcludeFolderButton.forceActiveFocus(Qt.TabFocusReason);
            } else if (hadBannerFocus && page.missingExpertLines.length === 0 && excludesTextArea.visible) {
                excludesTextArea.forceActiveFocus(Qt.TabFocusReason);
            }
            page.missingScanCount += 1;
        }
    }

    DaemonAnswer {
        id: testPathAnswer
        backend: page.appBackend
        onAnswered: function(ok, result) {
            page.showTestPathResult(ok ? page.rootWindow.parseJsonOr(result, null) : null);
        }
    }

    function refreshLint() {
        if (hydrating) return;
        lintAnswer.track(appBackend.lintExcludes(currentExcludesJson()));
    }

    function openCleanupMissingDialog(focusTarget, fallbackTarget) {
        cleanupMissingExcludesDialog.openPreview(
            page.backupId,
            page.initialData && page.initialData.sourcePath ? page.initialData.sourcePath : "",
            page.folders,
            page.excludesText,
            page.ignoreCase,
            focusTarget,
            fallbackTarget
        );
    }

    function refreshMissingScan() {
        if (hydrating) return;
        var src = page.initialData && page.initialData.sourcePath ? page.initialData.sourcePath : "";
        missingScanAnswer.track(appBackend.scanMissingExcludeFolders(
            page.backupId,
            src,
            JSON.stringify(folders),
            excludesText,
            page.ignoreCase
        ));
    }

    function addExcludeFolders(paths) {
        if (!paths || paths.length === 0) return;
        var merged = rootWindow.parseJsonOr(
            GuiHelpers.mergeExcludeFolders(JSON.stringify(folders), JSON.stringify(paths)),
            null
        );
        if (merged) {
            missingFoldersMap = ({});
            folders = merged;
            refreshLint();
            refreshMissingScan();
        }
    }

    function removeExcludeFolder(idx) {
        missingFoldersMap = ({});
        folders = rootWindow.parseJsonOr(
            GuiHelpers.removeExcludeFolderAt(JSON.stringify(folders), idx),
            folders
        );
        refreshLint();
        refreshMissingScan();
    }

    function applyLintSuggestion(warningItem) {
        if (!warningItem) return;
        setExcludesText(GuiHelpers.excludeLintFix(
            excludesText, JSON.stringify(warningItem)));
        refreshLint();
        refreshMissingScan();
    }

    function hasExpertLineAt(lineNumber, rule) {
        if (!rule || !(Number(lineNumber) > 0)) return false;
        var lines = excludesText.split(/\r?\n/);
        var idx = Number(lineNumber) - 1;
        return idx >= 0 && idx < lines.length && lines[idx].trim() === rule;
    }

    function lintWarningText(w) {
        if (!w) return "";
        if (w.kind === "missing_env_prefix") {
            return Texts.labelArgs("exclude_lint_missing_env_prefix",
                                   [w.line_number, w.rule, w.parent_rule, w.suggested_fix]);
        }
        if (w.kind === "duplicate_rule") {
            return Texts.labelArgs("exclude_lint_duplicate_rule",
                                   [w.line_number, w.rule, w.parent_rule]);
        }
        if (w.suggested_fix) {
            return Texts.labelArgs("exclude_lint_ineffective_negation",
                                   [w.line_number, w.rule, w.parent_rule, w.suggested_fix]);
        }
        var sentinel = "\u001F";
        var full = Texts.labelArgs("exclude_lint_ineffective_negation",
                                   [w.line_number, w.rule, w.parent_rule, sentinel]);
        var sentinelPos = full.indexOf(sentinel);
        var sentenceEnd = sentinelPos > 0 ? full.lastIndexOf(". ", sentinelPos) : -1;
        return sentenceEnd > 0 ? full.slice(0, sentenceEnd + 1) : full.replace(sentinel, "");
    }

    function lintActionText(w) {
        if (!w) return "";
        if (w.kind === "duplicate_rule") {
            return i18n("Remove line");
        }
        return i18n("Use ‘%1’", page.elidedActionParam(w.suggested_fix || "/*"));
    }

    function canApplyLintFix(w) {
        if (!w) return false;
        if (w.kind === "missing_env_prefix" || w.kind === "duplicate_rule") return true;
        return Boolean(w.suggested_fix)
            && page.hasExpertLineAt(w.line_number, w.rule)
            && page.hasExpertLineAt(w.parent_line_number, w.parent_rule);
    }

    function elidedActionParam(raw) {
        return GuiHelpers.elideActionParam(raw || "");
    }

    function runTestPath() {
        var tp = testExcludePathField.text.trim();
        if (tp === "") return;
        testPathAnswer.track(appBackend.testExcludePath(backupId, currentExcludesJson(), tp));
    }

    // The options «Test path» does not look at, as a sentence; empty when none is set.
    function uncheckedOptionsText() {
        return GuiHelpers.excludeUncheckedOptionsText(
            JSON.stringify(formState.unchecked_by_path_test || [])
        );
    }

    function showTestPathResult(res) {
        if (!res) return;
        testPathIncluded = Boolean(res.included);
        hasTestPathResult = true;
        testPathResultText = GuiHelpers.excludeTestPathResultText(JSON.stringify(res));
    }

    // Saves; `done(ok)` runs once the daemon has answered.
    function saveForGuard(done) {
        if (!initialData || saving) {
            if (done) done(false);
            return;
        }
        saveErrorText = "";
        saving = true;
        page.callDaemon(appBackend.updateBackupExcludes(backupId, currentExcludesJson(), page.revision), function(ok, answer) {
            saving = false;
            page.afterSave(ok, answer, page.reloadFromDaemon);
            if (ok) {
                initialData = rootWindow.findBackupData(backupId);
                if (initialData) {
                    savedExcludesJson = initialData.excludesJson;
                    loadFromExcludesJson(savedExcludesJson);
                }
                rootWindow.showToast(i18n("Exclude rules saved"));
            } else if (answer !== "conflict") {
                saveErrorText = appBackend.last_action_error;
            }
            if (done) done(ok);
        });
    }

    actions: [
        Kirigami.Action {
            id: previewExcludesAction
            objectName: "previewExcludesAction"
            icon.name: "document-preview-symbolic"
            text: Texts.label("preview")
            enabled: appBackend.daemon_usable
            onTriggered: rootWindow.openBackupDryRunPreviewPage(backupId, page.currentExcludesJson())
        },
        Kirigami.Action {
            id: saveExcludesAction
            objectName: "saveExcludesAction"
            icon.name: "document-save-symbolic"
            text: Texts.label("save")
            enabled: page.dirty && !page.saving && appBackend.daemon_usable
            onTriggered: page.saveForGuard()
        },
        Kirigami.Action {
            id: closeExcludesAction
            objectName: "closeExcludesAction"
            icon.name: "window-close-symbolic"
            text: Texts.label("close")
            onTriggered: page.requestClose()
        }
    ]

    ExcludeFolderPickerDialog {
        id: excludeFolderPickerDialog
        objectName: "excludeFolderPickerDialog"
        rootWindow: page.rootWindow
        appBackend: page.appBackend
        returnFocusTarget: addExcludeFolderButton
        onFoldersSelected: function(rules) {
            page.addExcludeFolders(rules);
        }
    }

    unsavedObjectName: "unsavedExcludesDialog"
    unsavedSubtitle: i18n("You have unsaved changes to exclude rules.")
    extraDialogs: [enableExpertModeDialog, excludeFolderPickerDialog, importExcludeFoldersDialog, cleanupMissingExcludesDialog]

    onUnsavedSaveRequested: {
        page.saveForGuard(function(ok) {
            if (ok && rootWindow.pageStack.currentItem === page) {
                rootWindow.popSubPage();
            }
        });
    }
    onUnsavedDiscardRequested: {
        page.loadFromExcludesJson(page.savedExcludesJson);
        rootWindow.popSubPage();
    }

    Kirigami.PromptDialog {
        id: enableExpertModeDialog
        objectName: "enableExpertModeDialog"
        title: i18n("Enable Expert Mode?")
        subtitle: Texts.labelArgs("expert_mode_ask", [Texts.label("expert_mode_definition")])
        standardButtons: Kirigami.Dialog.Cancel
        customFooterActions: [
            DialogAction {
                id: confirmEnableExpertModeAction
                objectName: "confirmEnableExpertModeAction"
                icon.name: "configure-symbolic"
                text: i18n("Enable Expert Mode")
                onTriggered: {
                    appBackend.updateExpertMode(true);
                    enableExpertModeDialog.close();
                }
            }
        ]
        footer: DialogFooter { dialog: enableExpertModeDialog }
    }

    ColumnLayout {
        id: contentColumn
        objectName: "excludesContentColumn"
        width: parent.width
        spacing: Kirigami.Units.mediumSpacing

        LiteralMessage {
            id: excludeSaveErrorBanner
            objectName: "excludeSaveErrorBanner"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            type: Kirigami.MessageType.Error
            visible: page.saveErrorText !== ""
            plainText: page.saveErrorText
        }

        TextMetrics {
            id: excludeFoldersHeadingMetrics
            font: excludeFoldersHeading.font
            text: excludeFoldersHeading.text
        }

        // Section: Exclude these folders (Simple Mode)
        GridLayout {
            id: excludeFoldersHeader
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            columnSpacing: Kirigami.Units.smallSpacing
            rowSpacing: Kirigami.Units.smallSpacing

            readonly property bool headingFitsInline:
                Math.ceil(excludeFoldersHeadingMetrics.advanceWidth)
                + Kirigami.Units.smallSpacing
                + columnSpacing
                + addExcludeFolderButton.implicitWidth
                <= contentColumn.width
            columns: headingFitsInline ? 2 : 1

            Kirigami.Heading {
                id: excludeFoldersHeading
                level: 3
                Layout.topMargin: Kirigami.Units.largeSpacing
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.alignment: Qt.AlignVCenter
                wrapMode: Text.WordWrap
                text: i18n("Exclude These Folders")
            }

            Controls.Button {
                id: addExcludeFolderButton
                objectName: "addExcludeFolderButton"
                Layout.topMargin: excludeFoldersHeader.headingFitsInline ? Kirigami.Units.largeSpacing : 0
                Layout.alignment: excludeFoldersHeader.headingFitsInline ? Qt.AlignVCenter : Qt.AlignLeft
                icon.name: "list-add-symbolic"
                text: Texts.label("add_folder_ellipsis")
                Accessible.name: i18n("Add folders to exclude")
                onClicked: {
                    var existing = page.autoExcludeFolder !== ""
                        ? page.folders.concat([page.autoExcludeFolder])
                        : page.folders;
                    excludeFolderPickerDialog.openPicker(
                        page.initialData && page.initialData.sourcePath ? page.initialData.sourcePath : "",
                        existing
                    );
                }
            }
        }

        Controls.Label {
            visible: page.folders.length === 0 && page.autoExcludeFolder === ""
            text: i18n("No folders excluded yet.")
            wrapMode: Text.WordWrap
            opacity: 0.75
            Layout.fillWidth: true
            Layout.minimumWidth: 0
        }

        RowLayout {
            id: autoExcludeFolderRow
            objectName: "autoExcludeFolderRow"
            visible: page.autoExcludeFolder !== ""
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            spacing: Kirigami.Units.smallSpacing

            Kirigami.Icon {
                source: "folder-symbolic"
                Layout.preferredWidth: Kirigami.Units.iconSizes.small
                Layout.preferredHeight: Kirigami.Units.iconSizes.small
            }

            ColumnLayout {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                spacing: 0

                Controls.Label {
                    text: page.autoExcludeFolder
                    textFormat: Text.PlainText
                    font: Kirigami.Theme.fixedWidthFont
                    elide: Text.ElideMiddle
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                }

                Controls.Label {
                    objectName: "autoExcludeFolderLabel"
                    text: i18n("Repository of this destination (automatic)")
                    font: Kirigami.Theme.smallFont
                    opacity: 0.75
                    elide: Text.ElideRight
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                }
            }
        }

        // Not a list: form rows, one exclude rule each with its own controls.
        Repeater {
            model: page.folders

            delegate: RowLayout {
                required property int index
                required property string modelData
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                spacing: Kirigami.Units.smallSpacing

                Kirigami.Icon {
                    source: "folder-symbolic"
                    Layout.preferredWidth: Kirigami.Units.iconSizes.small
                    Layout.preferredHeight: Kirigami.Units.iconSizes.small
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    spacing: 0

                    Controls.Label {
                        text: modelData
                        textFormat: Text.PlainText
                        font: Kirigami.Theme.fixedWidthFont
                        elide: Text.ElideMiddle
                        property bool smokeAllowElide: true
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                    }

                    RowLayout {
                        objectName: "missingExcludeFolderNotice_" + index
                        visible: page.missingFoldersMap[index] === true
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        spacing: Kirigami.Units.smallSpacing

                        Kirigami.Icon {
                            source: "data-warning-symbolic"
                            Layout.preferredWidth: Kirigami.Units.iconSizes.small
                            Layout.preferredHeight: Kirigami.Units.iconSizes.small
                        }

                        Controls.Label {
                            text: i18n("Folder no longer exists")
                            font: Kirigami.Theme.smallFont
                            color: Kirigami.Theme.neutralTextColor
                            wrapMode: Text.WordWrap
                            Layout.fillWidth: true
                            Layout.minimumWidth: 0
                        }
                    }
                }

                Controls.ToolButton {
                    objectName: "removeExcludeFolderButton"
                    icon.name: "edit-delete-symbolic"
                    text: i18n("Remove excluded folder %1", modelData)
                    display: Controls.AbstractButton.IconOnly
                    Accessible.name: text
                    onClicked: {
                        page.removeExcludeFolder(index);
                        addExcludeFolderButton.forceActiveFocus(Qt.TabFocusReason);
                    }

                    WrappedToolTip {
                        id: removeExcludeTip
                        visible: parent.hovered
                        delay: Kirigami.Units.toolTipDelay
                        text: parent.text
                    }
                }
            }
        }

        Controls.Label {
            id: excludesFutureOnlyHint
            objectName: "excludesFutureOnlyHint"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            font: Kirigami.Theme.smallFont
            wrapMode: Text.WordWrap
            opacity: 0.75
            text: i18n("Changes apply to future backups only. Existing snapshots do not change.")
        }

        Controls.Button {
            id: importExcludeFoldersButton
            objectName: "importExcludeFoldersButton"
            visible: page.hasImportableFolders
            Layout.alignment: Qt.AlignLeft
            icon.name: "document-import-symbolic"
            text: i18n("Import Folders from Expert Rules…")
            Accessible.name: text
            onClicked: importExcludeFoldersDialog.openPreview(
                page.folders,
                page.excludesText,
                importExcludeFoldersButton,
                addExcludeFolderButton
            )
        }

        Controls.Button {
            id: cleanupMissingExcludesButton
            objectName: "cleanupMissingExcludesButton"
            visible: page.missingTotalCount > 0
            Layout.alignment: Qt.AlignLeft
            icon.name: "edit-clear-list-symbolic"
            text: i18n("Clean Up Missing Folders…")
            Accessible.name: text
            onClicked: page.openCleanupMissingDialog(
                cleanupMissingExcludesButton,
                addExcludeFolderButton
            )
        }

        // Section: Templates
        Kirigami.Heading {
            level: 3
            Layout.topMargin: Kirigami.Units.largeSpacing
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            wrapMode: Text.WordWrap
            text: i18n("Templates")
        }

        Controls.CheckBox {
            id: excludeCachesCheckbox
            objectName: "excludeCachesCheckbox"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            text: i18n("Exclude cache folders (with CACHEDIR.TAG)")
            checked: page.excludeCaches
            onToggled: {
                page.excludeCaches = checked;
                excludeCachesCheckbox.forceActiveFocus(Qt.TabFocusReason);
            }
        }

        Controls.CheckBox {
            id: oneFileSystemCheckbox
            objectName: "oneFileSystemCheckbox"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            text: Texts.label("only_this_file_system")
            checked: page.oneFileSystem
            onToggled: {
                page.oneFileSystem = checked;
                oneFileSystemCheckbox.forceActiveFocus(Qt.TabFocusReason);
            }
            Accessible.name: Texts.label("only_this_file_system")
        }

        Controls.Label {
            objectName: "oneFileSystemHelp"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            Layout.leftMargin: Kirigami.Units.gridUnit * 2
            wrapMode: Text.WordWrap
            opacity: 0.8
            text: i18n("Other drives and mounts below the source are not backed up.")
        }

        Controls.CheckBox {
            id: excludeTrashCheckbox
            objectName: "excludeTrashCheckbox"
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            text: Texts.label("exclude_trash")
            checked: page.excludeTrash
            onToggled: {
                page.excludeTrash = checked;
                excludeTrashCheckbox.forceActiveFocus(Qt.TabFocusReason);
                page.refreshLint();
            }
            Accessible.name: Texts.label("exclude_trash")
        }

        TextMetrics {
            id: sizeLimitCheckMetrics
            font: excludeLargerThanCheckbox.font
            text: excludeLargerThanCheckbox.text
        }

        GridLayout {
            id: sizeLimitRow
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            columnSpacing: Kirigami.Units.smallSpacing
            rowSpacing: Kirigami.Units.smallSpacing

            readonly property real controlsWidth:
                sizeLimitNumberField.implicitWidth + Kirigami.Units.smallSpacing + sizeLimitUnitCombo.implicitWidth
            readonly property real inlineNeededWidth:
                Math.ceil(sizeLimitCheckMetrics.advanceWidth)
                + Kirigami.Units.gridUnit * 2
                + Kirigami.Units.smallSpacing
                + columnSpacing
                + controlsWidth
            readonly property bool stacked: inlineNeededWidth > contentColumn.width
            columns: stacked ? 1 : 2

            Controls.CheckBox {
                id: excludeLargerThanCheckbox
                objectName: "excludeLargerThanCheckbox"
                Layout.fillWidth: sizeLimitRow.stacked
                Layout.minimumWidth: 0
                Layout.alignment: Qt.AlignVCenter
                text: i18n("Exclude files larger than")
                checked: page.sizeLimitEnabled
                onToggled: {
                    page.sizeLimitEnabled = checked;
                    excludeLargerThanCheckbox.forceActiveFocus(Qt.TabFocusReason);
                }
                Accessible.name: i18n("Exclude files larger than")
            }

            RowLayout {
                id: sizeLimitControlsRow
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.leftMargin: sizeLimitRow.stacked ? Kirigami.Units.gridUnit * 2 : 0
                Layout.alignment: Qt.AlignVCenter
                spacing: Kirigami.Units.smallSpacing

                Controls.SpinBox {
                    id: sizeLimitNumberField
                    objectName: "sizeLimitNumberField"
                    // The digits are centred in the whole box: Fusion makes the box lower than the
                    // padding of the style allows and would cut them.
                    topPadding: 0
                    bottomPadding: 0
                    from: 1
                    to: 999999
                    editable: true
                    enabled: page.sizeLimitEnabled
                    value: page.sizeLimitNumber
                    onValueModified: page.sizeLimitNumber = value
                    Accessible.name: i18n("File size limit value")
                }

                Controls.ComboBox {
                    id: sizeLimitUnitCombo
                    objectName: "sizeLimitUnitCombo"
                    enabled: page.sizeLimitEnabled
                    model: page.sizeUnitLabels
                    currentIndex: Math.max(0, page.sizeUnitSuffixes.indexOf(page.sizeLimitUnit))
                    onActivated: function(idx) {
                        page.sizeLimitUnit = page.sizeUnitSuffixes[idx] || "M";
                    }
                    Accessible.name: i18n("File size limit unit")
                }

                Item {
                    Layout.fillWidth: true
                }
            }
        }

        // Simple mode read-only notice for restic rules
        ColumnLayout {
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            visible: !appBackend.expert_mode
            spacing: Kirigami.Units.smallSpacing

            Controls.Label {
                id: expertRulesReadonlyInfo
                objectName: "expertRulesReadonlyInfo"
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                visible: !appBackend.expert_mode
                font: Kirigami.Theme.smallFont
                wrapMode: Text.WordWrap
                textFormat: Text.PlainText
                text: page.expertRuleCount > 0
                    ? i18np("%1 more rule in restic syntax. Enable Expert Mode to edit it.", "%1 more rules in restic syntax. Enable Expert Mode to edit them.", page.expertRuleCount)
                    : i18n("Additional rules in restic syntax can be edited when Expert Mode is enabled.")
            }

            Controls.Button {
                id: enableExpertModeAction
                objectName: "enableExpertModeAction"
                Layout.alignment: Qt.AlignRight
                icon.name: "configure-symbolic"
                text: i18n("Enable Expert Mode…")
                Accessible.name: text
                function trigger() { enableExpertModeDialog.open(); }
                onClicked: trigger()
            }
        }

        // Expert mode section
        ColumnLayout {
            objectName: "excludeExpertSection"
            visible: appBackend.expert_mode
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            spacing: Kirigami.Units.smallSpacing

            Kirigami.Heading {
                level: 3
                Layout.topMargin: Kirigami.Units.largeSpacing
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                wrapMode: Text.WordWrap
                text: i18n("Expert Rules")
            }

            Controls.Label {
                text: i18n("Rules in restic syntax (one per line: globs, **, !exceptions, $VAR; no regex):")
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
                Layout.minimumWidth: 0
            }

            Rectangle {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.preferredHeight: Kirigami.Units.gridUnit * 12
                Kirigami.Theme.colorSet: Kirigami.Theme.View
                Kirigami.Theme.inherit: false
                color: Kirigami.Theme.backgroundColor
                radius: Kirigami.Units.cornerRadius
                border.width: excludesTextArea.activeFocus ? 2 : 1
                border.color: excludesTextArea.activeFocus
                    ? Kirigami.Theme.highlightColor
                    : Kirigami.ColorUtils.linearInterpolation(Kirigami.Theme.backgroundColor, Kirigami.Theme.textColor, 0.25)

                TextMetrics {
                    id: gutterMetrics
                    font: excludesTextArea.font
                    text: "999"
                }

                RowLayout {
                    anchors.fill: parent
                    anchors.margins: 1
                    spacing: 0

                    Item {
                        id: lineNumbersGutter
                        objectName: "excludesLineNumbersGutter"
                        Layout.fillHeight: true
                        Layout.preferredWidth: Math.max(gutterMetrics.advanceWidth, lineNumbersLabel.implicitWidth) + Kirigami.Units.smallSpacing * 2
                        clip: true

                        Controls.Label {
                            id: lineNumbersLabel
                            objectName: "excludesLineNumbersLabel"
                            x: Kirigami.Units.smallSpacing
                            y: excludesTextArea.topPadding - (excludesScroll.contentItem && excludesScroll.contentItem.contentY !== undefined ? excludesScroll.contentItem.contentY : 0)
                            width: parent.width - Kirigami.Units.smallSpacing * 2
                            font: excludesTextArea.font
                            horizontalAlignment: Text.AlignRight
                            opacity: 0.6
                            textFormat: Text.PlainText
                            text: GuiHelpers.lineNumbersText(excludesTextArea.lineCount)
                        }
                    }

                    Rectangle {
                        Layout.fillHeight: true
                        Layout.preferredWidth: 1
                        color: Kirigami.ColorUtils.linearInterpolation(Kirigami.Theme.backgroundColor, Kirigami.Theme.textColor, 0.15)
                    }

                    Controls.ScrollView {
                        id: excludesScroll
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        Layout.fillHeight: true

                        TabNavTextArea {
                            id: excludesTextArea
                            objectName: "excludesTextArea"
                            Kirigami.Theme.colorSet: Kirigami.Theme.View
                            Kirigami.Theme.inherit: false
                            font: Kirigami.Theme.fixedWidthFont
                            color: Kirigami.Theme.textColor
                            background: null
                            wrapMode: TextEdit.NoWrap
                            onTextChanged: {
                                if (page.syncingExcludesText) return;
                                page.excludesText = text;
                                page.refreshLint();
                                page.refreshMissingScan();
                            }
                            placeholderText: "*.tmp\n.cache\n!$HOME/.cache/keep"
                            Accessible.name: Texts.label("exclude_rules_syntax")
                        }
                    }
                }
            }

            LiteralMessage {
                id: missingExpertRulesNotice
                objectName: "missingExpertRulesNotice"
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                visible: page.missingExpertLines.length > 0
                type: Kirigami.MessageType.Warning
                plainText: i18np(
                    "%1 folder path in Expert Rules no longer exists.",
                    "%1 folder paths in Expert Rules no longer exist.",
                    page.missingExpertLines.length
                )
                actions: [
                    Kirigami.Action {
                        id: cleanupMissingExpertRulesAction
                        objectName: "cleanupMissingExpertRulesAction"
                        visible: page.missingExpertLines.length > 0
                        icon.name: "edit-clear-list-symbolic"
                        text: cleanupMissingExcludesButton.text
                        onTriggered: page.openCleanupMissingDialog(
                            page.rootWindow.findActionButton(missingExpertRulesNotice, cleanupMissingExpertRulesAction)
                                || excludesTextArea,
                            excludesTextArea
                        )
                    }
                ]
            }

            LiteralMessage {
                id: excludeLintWarningMessage
                objectName: "excludeLintWarningMessage"
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                readonly property var activeWarn: page.lintWarnings.length > 0 ? page.lintWarnings[0] : null
                visible: activeWarn !== null
                type: Kirigami.MessageType.Warning
                plainText: page.lintWarningText(activeWarn)
                actions: [
                    Kirigami.Action {
                        objectName: "applyLintSuggestionAction"
                        visible: page.canApplyLintFix(excludeLintWarningMessage.activeWarn)
                        text: page.lintActionText(excludeLintWarningMessage.activeWarn)
                        onTriggered: {
                            if (excludeLintWarningMessage.activeWarn) {
                                page.applyLintSuggestion(excludeLintWarningMessage.activeWarn);
                            }
                        }
                    }
                ]
            }

            Controls.CheckBox {
                id: ignoreCaseCheckbox
                objectName: "ignoreCaseCheckbox"
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                text: i18n("Ignore upper/lower case (--iexclude)")
                checked: page.ignoreCase
                onToggled: {
                    page.ignoreCase = checked;
                    ignoreCaseCheckbox.forceActiveFocus(Qt.TabFocusReason);
                    page.refreshLint();
                    page.refreshMissingScan();
                }
                Accessible.name: i18n("Ignore upper and lower case")
            }

            TextMetrics {
                id: markerLabelMetrics
                font: excludeIfPresentLabel.font
                text: excludeIfPresentLabel.text
            }

            GridLayout {
                id: markerFileRow
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                columnSpacing: Kirigami.Units.smallSpacing
                rowSpacing: Kirigami.Units.smallSpacing

                readonly property bool stacked: page.rootWindow.narrowMode
                    || (Math.ceil(markerLabelMetrics.advanceWidth) + Kirigami.Units.gridUnit * 10 + columnSpacing > contentColumn.width)
                columns: stacked ? 1 : 2

                Controls.Label {
                    id: excludeIfPresentLabel
                    text: i18n("Exclude folders with marker file:")
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: markerFileRow.stacked
                    Layout.minimumWidth: 0
                }

                Controls.TextField {
                    id: excludeIfPresentField
                    objectName: "excludeIfPresentField"
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    text: page.excludeIfPresentText
                    placeholderText: ".nobackup"
                    onTextChanged: page.excludeIfPresentText = text
                    Accessible.name: i18n("Marker file name for excluding folders")
                }
            }

            GridLayout {
                id: testPathRow
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.topMargin: Kirigami.Units.mediumSpacing
                columnSpacing: Kirigami.Units.smallSpacing
                rowSpacing: Kirigami.Units.smallSpacing

                readonly property bool stacked: page.rootWindow.narrowMode
                    || (testExcludePathButton.implicitWidth + Kirigami.Units.gridUnit * 14 + columnSpacing > contentColumn.width)
                columns: stacked ? 1 : 2

                Controls.TextField {
                    id: testExcludePathField
                    objectName: "testExcludePathField"
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    placeholderText: i18n("Enter relative or absolute path to test")
                    Accessible.name: i18n("Path to test against exclude rules")
                    onAccepted: page.runTestPath()
                }

                Controls.Button {
                    id: testExcludePathButton
                    objectName: "testExcludePathButton"
                    Layout.alignment: testPathRow.stacked ? Qt.AlignRight : Qt.AlignVCenter
                    text: i18n("Test Path")
                    Accessible.name: i18n("Test path against exclude rules")
                    onClicked: page.runTestPath()
                }
            }

            LiteralMessage {
                id: testPathResultBanner
                objectName: "testPathResultBanner"
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                visible: page.hasTestPathResult
                type: page.testPathIncluded ? Kirigami.MessageType.Positive : Kirigami.MessageType.Information
                plainText: page.testPathResultText
                    + (page.uncheckedOptionsText() === "" ? "" : "\n" + page.uncheckedOptionsText())
            }
        }
    }

    ImportExcludeFoldersDialog {
        id: importExcludeFoldersDialog
        rootWindow: page.rootWindow
        appBackend: page.appBackend
        onImportApplied: function(newFolders, newLinesText) {
            page.missingFoldersMap = ({});
            page.folders = newFolders;
            page.setExcludesText(newLinesText);
            page.refreshLint();
            page.refreshMissingScan();
        }
    }

    CleanupMissingExcludesDialog {
        id: cleanupMissingExcludesDialog
        rootWindow: page.rootWindow
        appBackend: page.appBackend
        onCleanupApplied: function(newFolders, newLinesText) {
            page.missingFoldersMap = ({});
            page.folders = newFolders;
            page.setExcludesText(newLinesText);
            page.refreshLint();
            page.refreshMissingScan();
        }
    }
}
