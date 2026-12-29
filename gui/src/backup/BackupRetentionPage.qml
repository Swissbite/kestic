// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

EditorPage {
    id: page
    objectName: "backupRetentionPage"
    title: Texts.label("retention")

    required property string backupId

    property var initialData: rootWindow.findBackupData(backupId)
    property string savedPolicyJson: initialData ? initialData.retentionJson : "{}"
    property string presetName: initialData ? initialData.retentionPreset : "standard"
    property bool hydrating: false
    property string validationError: ""

    // The rules; loading the saved policy fills in the values core offers for rules that are off.
    property bool keepLastOn: false
    property int keepLastNum: 0
    property bool keepLastAll: false
    property bool keepHourlyOn: false
    property int keepHourlyNum: 0
    property bool keepHourlyAll: false
    property bool keepDailyOn: false
    property int keepDailyNum: 0
    property bool keepDailyAll: false
    property bool keepWeeklyOn: false
    property int keepWeeklyNum: 0
    property bool keepWeeklyAll: false
    property bool keepMonthlyOn: false
    property int keepMonthlyNum: 0
    property bool keepMonthlyAll: false
    property bool keepYearlyOn: false
    property int keepYearlyNum: 0
    property bool keepYearlyAll: false

    property bool withinAllOn: false
    property int withinAllNum: 0
    property string withinAllUnit: "d"
    property bool withinHourlyOn: false
    property int withinHourlyNum: 0
    property string withinHourlyUnit: "d"
    property bool withinDailyOn: false
    property int withinDailyNum: 0
    property string withinDailyUnit: "d"
    property bool withinWeeklyOn: false
    property int withinWeeklyNum: 0
    property string withinWeeklyUnit: "d"
    property bool withinMonthlyOn: false
    property int withinMonthlyNum: 0
    property string withinMonthlyUnit: "d"
    property bool withinYearlyOn: false
    property int withinYearlyNum: 0
    property string withinYearlyUnit: "d"

    property string pendingSaveRetentionJson: ""
    property int pendingRemoveCount: 0
    property var pendingRemoveSnapshots: []
    property string previewFailedReason: ""
    property bool saveBusy: false
    // The rules take no input while the preview before saving runs: the save commits the rules
    // the preview checked.
    busy: saving || saveBusy
    enabled: !busy
    property string savePreviewId: ""
    property bool pendingPopAfterSave: false

    readonly property var unitValues: ["h", "d", "m", "y"]

    // The rules of the form as core names them, with the prefix of their page properties.
    readonly property var countRules: ({
        keep_last: "keepLast", keep_hourly: "keepHourly", keep_daily: "keepDaily",
        keep_weekly: "keepWeekly", keep_monthly: "keepMonthly", keep_yearly: "keepYearly"
    })
    readonly property var withinRules: ({
        keep_within: "withinAll", keep_within_hourly: "withinHourly",
        keep_within_daily: "withinDaily", keep_within_weekly: "withinWeekly",
        keep_within_monthly: "withinMonthly", keep_within_yearly: "withinYearly"
    })

    // The fields as core reads them.
    function currentForm() {
        var form = {};
        for (var key in countRules) {
            var c = countRules[key];
            form[key] = { on: page[c + "On"], all: page[c + "All"], num: page[c + "Num"] };
        }
        for (var wkey in withinRules) {
            var w = withinRules[wkey];
            form[wkey] = { on: page[w + "On"], num: page[w + "Num"], unit: page[w + "Unit"] };
        }
        return form;
    }

    // What core makes of the fields: the policy, its preset, whether it differs from the saved
    // one and whether a rule is on.
    readonly property var formState: rootWindow.parseJsonOr(
        GuiHelpers.retentionFormState(JSON.stringify(currentForm()), savedPolicyJson), ({}))

    function loadFromPolicyJson(jsonText) {
        hydrating = true;
        var form = rootWindow.parseJsonOr(GuiHelpers.retentionFormJson(jsonText), {});
        for (var key in countRules) {
            var c = countRules[key];
            page[c + "On"] = form[key].on;
            page[c + "All"] = form[key].all;
            page[c + "Num"] = form[key].num;
        }
        for (var wkey in withinRules) {
            var w = withinRules[wkey];
            page[w + "On"] = form[wkey].on;
            page[w + "Num"] = form[wkey].num;
            page[w + "Unit"] = form[wkey].unit;
        }
        presetName = formState.preset || "custom";
        hydrating = false;
    }

    function currentPolicyJson() {
        return JSON.stringify(formState.policy || {});
    }

    function onFieldEdited() {
        if (!hydrating) {
            presetName = formState.preset || "custom";
        }
    }

    readonly property bool hasAnyRule: formState.has_rule === true
    readonly property bool hourlyScheduleHintVisible: initialData !== null
        && GuiHelpers.hourlyRuleMeetsSlowerSchedule(currentPolicyJson(), initialData.scheduleJson)

    dirty: initialData !== null && formState.dirty === true

    // Shows the backup as the daemon has it now, with its revision.
    function reloadFromDaemon() {
        initialData = rootWindow.findBackupData(backupId);
        revision = appBackend.backupRevision(backupId);
        if (initialData) {
            savedPolicyJson = initialData.retentionJson;
            loadFromPolicyJson(savedPolicyJson);
        }
    }

    Component.onCompleted: reloadFromDaemon()

    Component.onDestruction: {
        savePollTimer.stop();
        // A preview still starting is cancelled once the daemon has started it.
        GuiHelpers.forgetDaemonCall(saveStartRequest);
        GuiHelpers.forgetDaemonCall(savePollRequest);
        if (saveBusy && savePreviewId !== "") {
            appBackend.cancelRetentionPreview(savePreviewId);
        }
    }

    // Saves; `done(ok)` runs once the daemon has answered.
    function commitSave(jsonStr, done) {
        saving = true;
        page.callDaemon(appBackend.updateBackupRetention(backupId, jsonStr, page.revision), function(ok, answer) {
            saving = false;
            page.afterSave(ok, answer, page.reloadFromDaemon);
            if (ok) {
                initialData = rootWindow.findBackupData(backupId);
                if (initialData) {
                    savedPolicyJson = initialData.retentionJson;
                    loadFromPolicyJson(savedPolicyJson);
                }
                validationError = "";
                rootWindow.showToast(i18n("Retention rules saved"));
            } else if (answer !== "conflict") {
                validationError = appBackend.last_action_error;
            }
            if (done) done(ok);
        });
    }

    function finishSave(jsonStr, popOnSuccess, done) {
        commitSave(jsonStr, function(ok) {
            if (ok && popOnSuccess && rootWindow.pageStack.currentItem === page) {
                rootWindow.popSubPage();
            }
            if (done) done(ok);
        });
    }

    // Saves, first checking the rules with a preview where needed; `done(ok)` runs once the
    // daemon has answered (with `false` when the save waits for the preview).
    function triggerSave(popAfterSave, done) {
        if (!hasAnyRule || saveBusy || saving) {
            if (done) done(false);
            return false;
        }
        validationError = "";
        var jsonStr = currentPolicyJson();
        pendingSaveRetentionJson = jsonStr;
        pendingPopAfterSave = Boolean(popAfterSave);
        saveBusy = true;
        savePreviewId = "";
        saveStartRequest = appBackend.startRetentionPreview(backupId, jsonStr);
        if (saveStartRequest === 0) {
            saveBusy = false;
            handleSavePreviewFailure(appBackend.retention_preview_error || appBackend.last_action_error || Texts.label("preview_could_not_be_started"));
            if (done) done(false);
            return false;
        }
        if (done) done(false);
        return false;
    }

    // Handles a preview that could not start or failed: saves directly only when Kestic knows
    // that the backup has no snapshots; otherwise asks the user.
    function handleSavePreviewFailure(reason) {
        if (GuiHelpers.backupKnownToHaveNoSnapshots(backupId)) {
            finishSave(pendingSaveRetentionJson, pendingPopAfterSave);
            return;
        }
        previewFailedReason = reason || Texts.label("preview_failed");
        previewFailedDialog.open();
    }

    // The preview before saving started (`id`), or could not start: ask before saving unless
    // Kestic knows there are no snapshots.
    function savePreviewStarted(ok, id) {
        if (!ok || id === "") {
            saveBusy = false;
            handleSavePreviewFailure(appBackend.retention_preview_error || appBackend.last_action_error || Texts.label("preview_could_not_be_started"));
            return;
        }
        savePreviewId = id;
        savePollTimer.start();
    }

    // The requests of the preview before saving (0: none); answers arrive through
    // `daemonCallDone`.
    property int saveStartRequest: 0
    property int savePollRequest: 0

    Connections {
        target: appBackend
        function onDaemonCallDone(request, ok, result) {
            if (request === page.saveStartRequest) {
                page.saveStartRequest = 0;
                page.savePreviewStarted(ok, result);
            } else if (request === page.savePollRequest) {
                page.savePollRequest = 0;
                page.savePreviewAnswered(ok ? rootWindow.parseJsonOr(result, null) : null);
            }
        }
    }

    function saveForGuard(done) {
        triggerSave(false, done);
    }

    function openPreviewPage() {
        if (!hasAnyRule) return;
        validationError = "";
        rootWindow.openRetentionPreviewPage(backupId, currentPolicyJson());
    }

    Timer {
        id: savePollTimer
        interval: 50
        repeat: true
        onTriggered: {
            if (page.savePreviewId === "") {
                stop();
                page.saveBusy = false;
                return;
            }
            if (page.savePollRequest === 0) {
                page.savePollRequest = appBackend.pollRetentionPreview(page.savePreviewId);
            }
        }
    }

    // One answer `dto` (null: none) of the preview before saving.
    function savePreviewAnswered(dto) {
        if (dto && dto.state === "running") {
            return;
        }
        savePollTimer.stop();
        saveBusy = false;
        savePreviewId = "";
        if (dto && dto.state === "done" && dto.result && dto.result.remove_count && dto.result.remove_count > 0) {
            pendingRemoveCount = dto.result.remove_count;
            pendingRemoveSnapshots = (dto.result.snapshots || [])
                .filter(s => s.action === "remove")
                .map(s => s.short_id + " (" + s.time_text + ")");
            confirmRemoveDialog.open();
            return;
        }
        if (dto && dto.state === "cancelled") {
            page.pendingPopAfterSave = false;
            return;
        }
        if (!dto || dto.state !== "done") {
            handleSavePreviewFailure(appBackend.retention_preview_error || Texts.label("preview_failed"));
            return;
        }
        finishSave(pendingSaveRetentionJson, pendingPopAfterSave);
    }

    actions: [
        Kirigami.Action {
            id: previewRetentionAction
            objectName: "previewRetentionAction"
            icon.name: "document-preview-symbolic"
            text: Texts.label("preview")
            enabled: page.hasAnyRule && appBackend.daemon_usable
            onTriggered: page.openPreviewPage()
        },
        Kirigami.Action {
            id: saveRetentionAction
            objectName: "saveRetentionAction"
            icon.name: "document-save-symbolic"
            text: Texts.label("save")
            enabled: page.dirty && page.hasAnyRule && !page.saveBusy && !page.saving && appBackend.daemon_usable
            onTriggered: page.triggerSave(false)
        },
        Kirigami.Action {
            id: closeRetentionAction
            objectName: "closeRetentionAction"
            icon.name: "window-close-symbolic"
            text: Texts.label("close")
            onTriggered: page.requestClose()
        }
    ]

    Kirigami.Dialog {
        id: retentionExamplesDialog
        objectName: "retentionExamplesDialog"
        title: i18n("How Retention Rules Work")
        standardButtons: Kirigami.Dialog.Close
        padding: Kirigami.Units.largeSpacing

        ColumnLayout {
            implicitWidth: Kirigami.Units.gridUnit * 28
            spacing: Kirigami.Units.mediumSpacing

            Controls.Label {
                text: i18n("1. By count (‘keep last 7 daily’):\nOnly days with a backup count. Days without a backup are skipped.\nExample: Your PC runs only from Monday to Thursday. Then ‘7 daily’ keeps the backups of the last 7 days with a backup, which covers almost 2 weeks.")
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }

            Controls.Label {
                text: i18n("2. By time period (‘daily for the last 7 days’):\nCounts calendar days back from the newest snapshot.\nExample: ‘Daily for the last 7 days’ keeps one backup per day for the 7 days before the newest backup.")
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
        }
    }

    unsavedObjectName: "unsavedRetentionDialog"
    unsavedSubtitle: i18n("You have unsaved changes to retention rules.")
    extraDialogs: [retentionExamplesDialog, confirmRemoveDialog, previewFailedDialog, retentionTimeline.listDialog]

    onUnsavedSaveRequested: page.triggerSave(true)
    onUnsavedDiscardRequested: {
        page.loadFromPolicyJson(page.savedPolicyJson);
        rootWindow.popSubPage();
    }

    Kirigami.PromptDialog {
        id: previewFailedDialog
        objectName: "retentionPreviewFailedDialog"
        maximumWidth: Math.min(Kirigami.Units.gridUnit * 34, page.rootWindow.width - Kirigami.Units.largeSpacing * 4)
        focus: true
        // The prompt may allow removing snapshots without a preview: «Cancel» takes the focus.
        readonly property bool cancelTakesFocus: true
        readonly property var cancelAction: previewFailedCancelAction
        property bool closingForAction: false
        title: i18n("Could not check which snapshots will be removed")
        standardButtons: Kirigami.Dialog.NoButton
        onOpened: {
            var cancelBtn = footer && footer.buttonFor ? footer.buttonFor(previewFailedCancelAction) : null;
            if (cancelBtn) {
                cancelBtn.forceActiveFocus(Qt.TabFocusReason);
            }
        }
        onClosed: {
            if (!closingForAction) {
                page.pendingPopAfterSave = false;
                if (rootWindow.pageStack.currentItem === page) {
                    page.forceActiveFocus(Qt.TabFocusReason);
                }
            }
            closingForAction = false;
        }
        onRejected: page.pendingPopAfterSave = false
        customFooterActions: [
            DialogAction {
                id: previewFailedHelpAction
                objectName: "retentionPreviewFailedHelpAction"
                icon.name: "help-contents-symbolic"
                text: Texts.label("help")
                buttonRole: Controls.DialogButtonBox.HelpRole
                onTriggered: rootWindow.openHelpForErrorKind(appBackend.retention_preview_error_kind)
            },
            DialogAction {
                id: previewFailedRetryAction
                objectName: "retentionPreviewFailedRetryAction"
                icon.name: "view-refresh-symbolic"
                text: i18n("Try Again")
                buttonRole: Controls.DialogButtonBox.ActionRole
                enabled: !page.saving && !page.saveBusy
                onTriggered: {
                    previewFailedDialog.closingForAction = true;
                    previewFailedDialog.close();
                    page.triggerSave(page.pendingPopAfterSave);
                }
            },
            DialogAction {
                id: previewFailedSaveAnywayAction
                objectName: "retentionPreviewFailedSaveAnywayAction"
                icon.name: "document-save-symbolic"
                text: i18n("Save Anyway")
                buttonRole: Controls.DialogButtonBox.AcceptRole
                enabled: !page.saving && !page.saveBusy
                onTriggered: {
                    if (page.saving || page.saveBusy) return;
                    previewFailedDialog.closingForAction = true;
                    previewFailedDialog.close();
                    page.finishSave(page.pendingSaveRetentionJson, page.pendingPopAfterSave);
                }
            },
            DialogAction {
                id: previewFailedCancelAction
                objectName: "retentionPreviewFailedCancelAction"
                icon.name: "dialog-cancel-symbolic"
                text: Texts.label("cancel")
                buttonRole: Controls.DialogButtonBox.RejectRole
                onTriggered: previewFailedDialog.reject()
            }
        ]
        footer: Item {
            id: previewFailedFooter
            readonly property real maxFooterWidth: Math.max(0, page.rootWindow.width - Kirigami.Units.gridUnit * 2)
            readonly property real singleRowWidth: previewFailedHelpBtn.implicitWidth
                + previewFailedSaveBtn.implicitWidth + previewFailedRetryBtn.implicitWidth
                + previewFailedCancelBtn.implicitWidth + Kirigami.Units.smallSpacing * 3
                + Kirigami.Units.largeSpacing * 3
            readonly property bool twoRows: singleRowWidth > Math.min(previewFailedDialog.maximumWidth, maxFooterWidth)
            implicitWidth: twoRows
                ? Math.min(
                    Math.max(
                        previewFailedHelpBtn.implicitWidth,
                        previewFailedSaveBtn.implicitWidth + previewFailedRetryBtn.implicitWidth + previewFailedCancelBtn.implicitWidth + Kirigami.Units.smallSpacing * 2
                    ) + Kirigami.Units.largeSpacing * 2,
                    maxFooterWidth
                )
                : Math.min(singleRowWidth, maxFooterWidth)
            implicitHeight: previewFailedFooterLayout.implicitHeight + Kirigami.Units.largeSpacing * 2

            function buttonFor(act) {
                for (var i = 0; i < [previewFailedHelpBtn, previewFailedSaveBtn, previewFailedRetryBtn, previewFailedCancelBtn].length; ++i) {
                    var btn = [previewFailedHelpBtn, previewFailedSaveBtn, previewFailedRetryBtn, previewFailedCancelBtn][i];
                    if (btn.action === act) return btn;
                }
                return null;
            }

            Kirigami.Separator {
                anchors {
                    left: parent.left
                    right: parent.right
                    top: parent.top
                }
            }

            GridLayout {
                id: previewFailedFooterLayout
                anchors {
                    fill: parent
                    margins: Kirigami.Units.largeSpacing
                }
                columns: previewFailedFooter.twoRows ? 1 : 2
                rowSpacing: Kirigami.Units.smallSpacing
                columnSpacing: Kirigami.Units.largeSpacing

                Controls.Button {
                    id: previewFailedHelpBtn
                    action: previewFailedHelpAction
                    Layout.alignment: Qt.AlignLeft | Qt.AlignVCenter
                }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing

                    Item { Layout.fillWidth: true }

                    Controls.Button {
                        id: previewFailedSaveBtn
                        action: previewFailedSaveAnywayAction
                    }

                    Controls.Button {
                        id: previewFailedRetryBtn
                        action: previewFailedRetryAction
                    }

                    Controls.Button {
                        id: previewFailedCancelBtn
                        action: previewFailedCancelAction
                    }
                }
            }
        }

        Kirigami.SelectableLabel {
            objectName: "retentionPreviewFailedText"
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing
            Layout.bottomMargin: Kirigami.Units.largeSpacing
            textFormat: TextEdit.PlainText
            wrapMode: TextEdit.Wrap
            text: i18n("Saving now may remove existing snapshots on the next run without warning.\n\nReason: %1", page.previewFailedReason)
        }
    }

    Kirigami.PromptDialog {
        id: confirmRemoveDialog
        objectName: "confirmRetentionRemoveDialog"
        maximumWidth: Math.min(Kirigami.Units.gridUnit * 28, page.rootWindow.width - Kirigami.Units.largeSpacing * 4)
        // The prompt removes or discards something: «Cancel» takes the focus.
        readonly property bool cancelTakesFocus: true
        // qml-token-allow: V-06 title formats only an integer snapshot count
        title: i18np("%1 snapshot will be permanently removed on the next run", "%1 snapshots will be permanently removed on the next run", page.pendingRemoveCount)
        standardButtons: Kirigami.Dialog.Cancel
        onRejected: page.pendingPopAfterSave = false
        customFooterActions: [
            DialogAction {
                id: confirmRetentionSaveAction
                objectName: "confirmRetentionSaveAction"
                icon.name: "document-save-symbolic"
                text: i18n("Save Rules")
                onTriggered: {
                    confirmRemoveDialog.close();
                    page.finishSave(page.pendingSaveRetentionJson, page.pendingPopAfterSave);
                }
            }
        ]
        footer: DialogFooter { dialog: confirmRemoveDialog }

        Kirigami.SelectableLabel {
            objectName: "confirmRetentionRemoveText"
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.largeSpacing
            textFormat: TextEdit.PlainText
            wrapMode: TextEdit.Wrap
            text: page.pendingRemoveSnapshots.length > 0
                ? i18n("Snapshots that will be removed:\n%1", page.pendingRemoveSnapshots.slice(0, 8).join("\n"))
                : i18np("If you save these rules, the next run removes %1 existing snapshot.", "If you save these rules, the next run removes %1 existing snapshots.", page.pendingRemoveCount)
        }
    }

    // The rows of the rule table: the unit and the page properties of its count rule and its
    // time rule; `countName` and `withinName` name the two rules for screen readers.
    readonly property var ruleRows: [
        { label: i18n("Snapshots:"), count: "keepLast", within: "withinAll",
          countName: i18n("Last backups:"), withinName: i18n("All backups:") },
        { label: i18n("Hourly:"), count: "keepHourly", within: "withinHourly",
          countName: i18n("Hourly:"), withinName: i18n("Hourly:") },
        { label: i18n("Daily:"), count: "keepDaily", within: "withinDaily",
          countName: i18n("Daily:"), withinName: i18n("Daily:") },
        { label: i18n("Weekly:"), count: "keepWeekly", within: "withinWeekly",
          countName: i18n("Weekly:"), withinName: i18n("Weekly:") },
        { label: i18n("Monthly:"), count: "keepMonthly", within: "withinMonthly",
          countName: i18n("Monthly:"), withinName: i18n("Monthly:") },
        { label: i18n("Yearly:"), count: "keepYearly", within: "withinYearly",
          countName: i18n("Yearly:"), withinName: i18n("Yearly:") }
    ]

    ColumnLayout {
        width: parent.width
        spacing: Kirigami.Units.mediumSpacing

        Controls.ProgressBar {
            // Fusion leaves the bar 0 px high and draws nothing; 6 px is the bar of Breeze.
            Layout.minimumHeight: topInset + bottomInset + Math.round(Kirigami.Units.smallSpacing * 1.5)
            id: retentionSaveProgress
            objectName: "retentionSaveProgress"
            Layout.fillWidth: true
            indeterminate: true
            visible: page.saveBusy
            Accessible.role: Accessible.ProgressBar
            Accessible.name: i18n("Saving retention rules…")
        }

        LiteralMessage {
            id: retentionValidationError
            objectName: "retentionValidationError"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: !page.hasAnyRule || page.validationError !== ""
            plainText: !page.hasAnyRule
                ? i18n("At least one retention rule must be active.")
                : page.validationError
        }

        Kirigami.InlineMessage {
            id: retentionHourlyScheduleHint
            objectName: "retentionHourlyScheduleHint"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Information
            visible: page.hourlyScheduleHintVisible
            text: i18n("This backup runs less than hourly. Hourly retention rules act like daily ones here.")
        }

        // The preset starts at the page margin like the table below it.
        RowLayout {
            Layout.fillWidth: true
            spacing: Kirigami.Units.smallSpacing

            Controls.Label {
                objectName: "retentionPresetLabel"
                text: i18n("Preset:")
            }

            Controls.ComboBox {
                id: retentionPresetCombo
                objectName: "retentionPresetCombo"
                // In a narrow page the box shortens its text with «…» instead of reaching past
                // the page; the style itself would cut it off at the edge. The style draws the
                // box as wide as its widest entry plus its frame (`fullWidth`).
                readonly property real fullWidth: implicitBackgroundWidth + leftInset + rightInset
                Layout.fillWidth: true
                Layout.preferredWidth: fullWidth
                Layout.maximumWidth: fullWidth
                Layout.minimumWidth: Kirigami.Units.gridUnit * 6
                // Elided after the layout has settled: the text feeds back into the size hints.
                property string shownText: currentText
                displayText: shownText
                function elideShownText() {
                    presetShownText.elideWidth = width - (fullWidth - widestText);
                    shownText = presetShownText.elidedText;
                }
                onWidthChanged: Qt.callLater(elideShownText)
                onCurrentTextChanged: Qt.callLater(elideShownText)
                model: [
                    Texts.label("preset_standard"),
                    Texts.label("preset_economical"),
                    Texts.label("preset_long"),
                    i18n("Custom")
                ]
                readonly property var presetKeys: ["standard", "economical", "long", "custom"]
                currentIndex: Math.max(0, presetKeys.indexOf(page.presetName))
                Accessible.name: i18n("Retention preset")
                onActivated: function(idx) {
                    var key = presetKeys[idx];
                    if (key === "standard" || key === "economical" || key === "long") {
                        page.loadFromPolicyJson(GuiHelpers.retentionPresetJson(key));
                    } else {
                        page.presetName = "custom";
                    }
                }

                // The width of the widest entry, measured as the style measures it.
                readonly property real widestText: {
                    var widest = 75;
                    for (var i = 0; i < model.length; ++i) {
                        widest = Math.max(widest, presetFont.boundingRect(model[i]).width);
                    }
                    return widest;
                }
                FontMetrics {
                    id: presetFont
                    font: retentionPresetCombo.font
                }
                TextMetrics {
                    id: presetShownText
                    font: retentionPresetCombo.font
                    text: retentionPresetCombo.currentText
                    elide: Text.ElideRight
                }
            }
        }


        // One table: a row per unit, the count rules and the time rules side by side. Where the
        // two groups do not fit next to each other they stack, each with its own unit column.
        GridLayout {
            id: rulesGrid
            objectName: "retentionRulesGrid"
            Layout.fillWidth: true
            columnSpacing: Kirigami.Units.smallSpacing
            rowSpacing: Kirigami.Units.smallSpacing

            // The width of the table with both groups side by side, measured while they are,
            // against the width of the page (the content of a scrollable page may grow wider).
            property real sideBySideWidth: 0
            readonly property bool stacked: page.rootWindow.narrowMode
                || (sideBySideWidth > 0 && page.width - page.leftPadding - page.rightPadding < sideBySideWidth)
            onImplicitWidthChanged: if (!stacked) sideBySideWidth = implicitWidth
            onStackedChanged: Qt.callLater(orderFocusChain)

            // The grid row of unit `unit` (−1: the column headers, −2: the group header) in
            // group `group` (0: by count, 1: by time period).
            function cellRow(group, unit) {
                return (stacked ? group * (page.ruleRows.length + 2) : 0) + 2 + unit;
            }
            // The grid column of column `column` (0: unit, 1: switch, 2: number, 3: all or
            // unit of time) in group `group`.
            function cellColumn(group, column) {
                return (stacked || group === 0 || column === 0) ? column : column + 3;
            }

            // Tab follows what the eye reads: row by row, left to right, and group by group when
            // the groups are stacked. The focus chain follows the order of the grid's children.
            function orderFocusChain() {
                var ordered = [];
                var groups = [
                    [countHeader, countNumberHeader, countAllHeader,
                     countLabels, countSwitches, countNumbers, countAlls],
                    [withinHeader, withinAmountHeader, withinUnitHeader,
                     withinLabels, withinSwitches, withinAmounts, withinUnits]
                ];
                var g, r, c;
                if (stacked) {
                    for (g = 0; g < 2; ++g) {
                        ordered.push(groups[g][0], groups[g][1], groups[g][2]);
                        for (r = 0; r < page.ruleRows.length; ++r) {
                            for (c = 3; c < 7; ++c) ordered.push(groups[g][c].itemAt(r));
                        }
                    }
                } else {
                    for (g = 0; g < 2; ++g) ordered.push(groups[g][0]);
                    for (g = 0; g < 2; ++g) ordered.push(groups[g][1], groups[g][2]);
                    for (r = 0; r < page.ruleRows.length; ++r) {
                        for (g = 0; g < 2; ++g) {
                            for (c = 3; c < 7; ++c) ordered.push(groups[g][c].itemAt(r));
                        }
                    }
                }
                // An item given back to the grid becomes its last child.
                var focused = page.rootWindow.activeFocusItem;
                for (var i = 0; i < ordered.length; ++i) {
                    if (!ordered[i]) continue;
                    ordered[i].parent = null;
                    ordered[i].parent = rulesGrid;
                }
                if (focused && !focused.activeFocus && focused.visible) {
                    focused.forceActiveFocus(Qt.TabFocusReason);
                }
            }
            Component.onCompleted: Qt.callLater(orderFocusChain)

            RowLayout {
                id: countHeader
                Layout.row: rulesGrid.cellRow(0, -2)
                Layout.column: rulesGrid.stacked ? 0 : 1
                Layout.columnSpan: rulesGrid.stacked ? 4 : 3
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                Kirigami.Heading {
                    objectName: "countRulesHeading"
                    level: 3
                    Layout.topMargin: Kirigami.Units.largeSpacing
                    text: i18n("By Count")
                }

                Controls.ToolButton {
                    id: countRulesHelpButton
                    objectName: "countRulesHelpButton"
                    readonly property bool hasOwnFocusToolTip: true
                    icon.name: "help-contextual-symbolic"
                    text: "?"
                    display: Controls.AbstractButton.IconOnly
                    Accessible.name: i18n("Explain count rules")
                    WrappedToolTip {
                        visible: {
                            var hovered = countRulesHelpButton.hovered;
                            var focused = countRulesHelpButton.visualFocus;
                            return hovered || focused;
                        }
                        delay: 150
                        text: i18n("Only days with a backup count. Click for an example.")
                    }
                    onClicked: retentionExamplesDialog.open()
                }
            }

            RowLayout {
                id: withinHeader
                Layout.row: rulesGrid.cellRow(1, -2)
                Layout.column: rulesGrid.stacked ? 0 : 4
                Layout.columnSpan: rulesGrid.stacked ? 4 : 3
                Layout.leftMargin: rulesGrid.stacked ? 0 : Kirigami.Units.gridUnit
                Layout.topMargin: rulesGrid.stacked ? Kirigami.Units.largeSpacing : 0
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                Kirigami.Heading {
                    objectName: "withinRulesHeading"
                    level: 3
                    Layout.topMargin: Kirigami.Units.largeSpacing
                    text: i18n("By Time Period")
                }

                Controls.ToolButton {
                    id: withinRulesHelpButton
                    objectName: "withinRulesHelpButton"
                    readonly property bool hasOwnFocusToolTip: true
                    icon.name: "help-contextual-symbolic"
                    text: "?"
                    display: Controls.AbstractButton.IconOnly
                    Accessible.name: i18n("Explain time rules")
                    WrappedToolTip {
                        visible: {
                            var hovered = withinRulesHelpButton.hovered;
                            var focused = withinRulesHelpButton.visualFocus;
                            return hovered || focused;
                        }
                        delay: 150
                        text: i18n("Counts calendar days back from the newest snapshot. Click for an example.")
                    }
                    onClicked: retentionExamplesDialog.open()
                }
            }

            Controls.Label {
                id: countNumberHeader
                objectName: "countNumberHeader"
                text: i18n("Count")
                font.bold: true
                Layout.row: rulesGrid.cellRow(0, -1)
                Layout.column: rulesGrid.cellColumn(0, 1)
                Layout.columnSpan: 2
            }
            Controls.Label {
                id: countAllHeader
                objectName: "countAllHeader"
                text: Texts.label("all")
                font.bold: true
                Layout.row: rulesGrid.cellRow(0, -1)
                Layout.column: rulesGrid.cellColumn(0, 3)
            }
            Controls.Label {
                id: withinAmountHeader
                objectName: "withinAmountHeader"
                text: i18n("Amount")
                font.bold: true
                Layout.row: rulesGrid.cellRow(1, -1)
                Layout.column: rulesGrid.cellColumn(1, 1)
                Layout.columnSpan: 2
                Layout.leftMargin: rulesGrid.stacked ? 0 : Kirigami.Units.gridUnit
            }
            Controls.Label {
                id: withinUnitHeader
                objectName: "withinUnitHeader"
                text: i18n("Unit")
                font.bold: true
                Layout.row: rulesGrid.cellRow(1, -1)
                Layout.column: rulesGrid.cellColumn(1, 3)
            }

            Repeater {
                id: countLabels
                model: page.ruleRows
                delegate: Controls.Label {
                    required property var modelData
                    required property int index
                    objectName: modelData.count + "Label"
                    textFormat: Text.PlainText
                    text: modelData.label
                    Layout.row: rulesGrid.cellRow(0, index)
                    Layout.column: 0
                }
                onItemAdded: Qt.callLater(rulesGrid.orderFocusChain)
            }

            // Not a list: form rows of the retention table, the switch of each count rule.
            Repeater {
                id: countSwitches
                model: page.ruleRows
                delegate: Controls.CheckBox {
                    required property var modelData
                    required property int index
                    objectName: modelData.count + "Check"
                    checked: page[modelData.count + "On"]
                    Accessible.name: i18n("Keep %1", modelData.countName)
                    Layout.row: rulesGrid.cellRow(0, index)
                    Layout.column: rulesGrid.cellColumn(0, 1)
                    onToggled: {
                        page[modelData.count + "On"] = checked;
                        page.onFieldEdited();
                        forceActiveFocus(Qt.TabFocusReason);
                    }
                }
                onItemAdded: Qt.callLater(rulesGrid.orderFocusChain)
            }

            // Not a list: form rows of the retention table, the number of each count rule.
            Repeater {
                id: countNumbers
                model: page.ruleRows
                delegate: Controls.SpinBox {
                    required property var modelData
                    required property int index
                    objectName: modelData.count + "Spin"
                    // The digits are centred in the whole box: Fusion makes the box lower than
                    // the padding of the style allows and would cut them.
                    topPadding: 0
                    bottomPadding: 0
                    from: 1
                    to: 9999
                    editable: true
                    enabled: page[modelData.count + "On"] && !page[modelData.count + "All"]
                    value: page[modelData.count + "Num"]
                    Accessible.name: i18n("Number of %1 snapshots", modelData.countName)
                    Layout.row: rulesGrid.cellRow(0, index)
                    Layout.column: rulesGrid.cellColumn(0, 2)
                    onValueModified: {
                        page[modelData.count + "Num"] = value;
                        page.onFieldEdited();
                    }
                }
                onItemAdded: Qt.callLater(rulesGrid.orderFocusChain)
            }

            // Not a list: form rows of the retention table, «All» of each count rule.
            Repeater {
                id: countAlls
                model: page.ruleRows
                delegate: Controls.CheckBox {
                    required property var modelData
                    required property int index
                    objectName: modelData.count + "UnlimitedCheck"
                    enabled: page[modelData.count + "On"]
                    checked: page[modelData.count + "All"]
                    Accessible.name: i18n("Keep all %1 snapshots without limit", modelData.countName)
                    Layout.row: rulesGrid.cellRow(0, index)
                    Layout.column: rulesGrid.cellColumn(0, 3)
                    onToggled: {
                        page[modelData.count + "All"] = checked;
                        page.onFieldEdited();
                        forceActiveFocus(Qt.TabFocusReason);
                    }
                }
                onItemAdded: Qt.callLater(rulesGrid.orderFocusChain)
            }

            Repeater {
                id: withinLabels
                model: page.ruleRows
                delegate: Controls.Label {
                    required property var modelData
                    required property int index
                    objectName: modelData.within + "Label"
                    textFormat: Text.PlainText
                    text: modelData.label
                    // Side by side the row's unit stands once, left of the count rules.
                    visible: rulesGrid.stacked
                    Layout.row: rulesGrid.cellRow(1, index)
                    Layout.column: 0
                }
                onItemAdded: Qt.callLater(rulesGrid.orderFocusChain)
            }

            // Not a list: form rows of the retention table, the switch of each time rule.
            Repeater {
                id: withinSwitches
                model: page.ruleRows
                delegate: Controls.CheckBox {
                    required property var modelData
                    required property int index
                    objectName: modelData.within + "Check"
                    checked: page[modelData.within + "On"]
                    Accessible.name: i18n("Keep %1 by time period", modelData.withinName)
                    Layout.row: rulesGrid.cellRow(1, index)
                    Layout.column: rulesGrid.cellColumn(1, 1)
                    Layout.leftMargin: rulesGrid.stacked ? 0 : Kirigami.Units.gridUnit
                    onToggled: {
                        page[modelData.within + "On"] = checked;
                        page.onFieldEdited();
                        forceActiveFocus(Qt.TabFocusReason);
                    }
                }
                onItemAdded: Qt.callLater(rulesGrid.orderFocusChain)
            }

            // Not a list: form rows of the retention table, the amount of each time rule.
            Repeater {
                id: withinAmounts
                model: page.ruleRows
                delegate: Controls.SpinBox {
                    required property var modelData
                    required property int index
                    objectName: modelData.within + "Spin"
                    // The digits are centred in the whole box: Fusion makes the box lower than
                    // the padding of the style allows and would cut them.
                    topPadding: 0
                    bottomPadding: 0
                    from: 1
                    to: 9999
                    editable: true
                    enabled: page[modelData.within + "On"]
                    value: page[modelData.within + "Num"]
                    Accessible.name: i18n("Time period length for %1", modelData.withinName)
                    Layout.row: rulesGrid.cellRow(1, index)
                    Layout.column: rulesGrid.cellColumn(1, 2)
                    onValueModified: {
                        page[modelData.within + "Num"] = value;
                        page.onFieldEdited();
                    }
                }
                onItemAdded: Qt.callLater(rulesGrid.orderFocusChain)
            }

            // Not a list: form rows of the retention table, the unit of each time rule.
            Repeater {
                id: withinUnits
                model: page.ruleRows
                delegate: Controls.ComboBox {
                    required property var modelData
                    required property int index
                    objectName: modelData.within + "UnitCombo"
                    enabled: page[modelData.within + "On"]
                    model: [i18n("Hours"), i18n("Days"), i18n("Months"), i18n("Years")]
                    currentIndex: Math.max(0, page.unitValues.indexOf(page[modelData.within + "Unit"]))
                    Accessible.name: i18n("Time unit for %1", modelData.withinName)
                    Layout.row: rulesGrid.cellRow(1, index)
                    Layout.column: rulesGrid.cellColumn(1, 3)
                    onActivated: function(idx) {
                        page[modelData.within + "Unit"] = page.unitValues[idx] || "d";
                        page.onFieldEdited();
                    }
                }
                onItemAdded: Qt.callLater(rulesGrid.orderFocusChain)
            }
        }

        Kirigami.Heading {
            objectName: "retentionTimelineHeading"
            level: 3
            text: i18n("Timeline")
            visible: retentionTimeline.visible
            Layout.topMargin: Kirigami.Units.largeSpacing
        }

        // What the rules keep with the backup's schedule over two years; follows every change of
        // the fields and initialData.
        RetentionTimeline {
            id: retentionTimeline
            Layout.fillWidth: true
            visible: page.hasAnyRule
            timeline: page.hasAnyRule
                ? page.rootWindow.parseJsonOr(
                    GuiHelpers.retentionTimelineExample(
                        page.currentPolicyJson(),
                        page.initialData ? page.initialData.scheduleJson : ""
                    ),
                    ({})
                )
                : ({})
        }

        // Permanent help stays small text, not a message.
        Controls.Label {
            id: retentionSemanticsInfo
            objectName: "retentionSemanticsInfo"
            Layout.fillWidth: true
            font: Kirigami.Theme.smallFont
            wrapMode: Text.WordWrap
            text: i18n("Count rules (‘last 7 daily’) skip days without a backup. Time rules (‘daily for the last 7 days’) count calendar days back from the newest snapshot. Timeline: filled = time period, outlined = count.")
        }

        Controls.Button {
            objectName: "retentionShowExampleButton"
            icon.name: "help-contextual-symbolic"
            text: i18n("Show Example…")
            Accessible.name: text
            onClicked: retentionExamplesDialog.open()
        }
    }
}
