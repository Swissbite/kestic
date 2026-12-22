// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

EditorPage {
    id: page
    objectName: "destinationMaintenancePage"
    title: Texts.label("maintenance")

    required property string destinationId

    property var initialData: null
    property string savedMaintenanceJson: "{}"
    property string savedUntaggedJson: "{}"
    property bool hydrating: false
    property bool untaggedEnabled: false
    property string untaggedTagFilter: ""
    property string untaggedPolicyPreset: "standard"
    property var savedUntaggedPolicy: ({ keep_daily: 7, keep_weekly: 4, keep_monthly: 12 })
    property bool untaggedPresetChanged: false

    // Clean up and verify; loading the saved schedule fills them in.
    property string pruneKind: "manual_only"
    property string pruneNth: "first"
    property string pruneWeekday: "sunday"
    property int pruneHour: 0
    property int pruneMinute: 0
    property string checkKind: "manual_only"
    property string checkNth: "first"
    property string checkWeekday: "sunday"
    property int checkHour: 0
    property int checkMinute: 0

    property bool pendingPopAfterConfirm: false
    property string previewSummaryText: ""
    property bool previewSettled: false

    readonly property var freqOptions: [
        { key: "weekly", label: i18n("Weekly") },
        { key: "monthly", label: i18n("Monthly") },
        { key: "daily", label: Texts.label("daily") },
        { key: "manual_only", label: Texts.label("manual_only") }
    ]

    readonly property var nthOptions: [
        { key: "first", label: i18n("First") },
        { key: "second", label: i18n("Second") },
        { key: "third", label: i18n("Third") },
        { key: "fourth", label: i18n("Fourth") },
        { key: "last", label: i18n("Last") }
    ]

    readonly property var weekdayOptions: [
        { key: "monday", label: Texts.label("monday") },
        { key: "tuesday", label: Texts.label("tuesday") },
        { key: "wednesday", label: Texts.label("wednesday") },
        { key: "thursday", label: Texts.label("thursday") },
        { key: "friday", label: Texts.label("friday") },
        { key: "saturday", label: Texts.label("saturday") },
        { key: "sunday", label: Texts.label("sunday") }
    ]

    // The fields as core reads them.
    function currentForm() {
        return {
            prune: { kind: pruneKind, nth: pruneNth, weekday: pruneWeekday, hour: pruneHour, minute: pruneMinute },
            check: { kind: checkKind, nth: checkNth, weekday: checkWeekday, hour: checkHour, minute: checkMinute }
        };
    }

    // What core makes of the fields: the schedule and whether clean up or verify differ from
    // the saved ones.
    readonly property var formState: rootWindow.parseJsonOr(
        appBackend.maintenanceFormState(JSON.stringify(currentForm()), savedMaintenanceJson), ({}))

    function currentMaintJson() {
        return JSON.stringify(formState.maintenance || {});
    }

    readonly property bool pruneDirty: initialData !== null && formState.prune_dirty === true
    readonly property var untaggedPolicyPresets: [
        { key: "standard", label: i18n("Standard (7 daily, 4 weekly, 12 monthly)") },
        { key: "economical", label: i18n("Economical (7 daily, 4 weekly)") },
        { key: "last_5", label: i18n("Keep last 5 snapshots") }
    ]

    function policyForPreset(key) {
        if (key === "economical") return { keep_daily: 7, keep_weekly: 4 };
        if (key === "last_5") return { keep_last: 5 };
        return { keep_daily: 7, keep_weekly: 4, keep_monthly: 12 };
    }

    function sameRetentionPolicy(a, b) {
        if (!a || !b) return false;
        return (a.keep_daily || 0) === (b.keep_daily || 0)
            && (a.keep_weekly || 0) === (b.keep_weekly || 0)
            && (a.keep_monthly || 0) === (b.keep_monthly || 0)
            && (a.keep_yearly || 0) === (b.keep_yearly || 0)
            && (a.keep_last || 0) === (b.keep_last || 0);
    }

    function currentUntaggedConfig() {
        var policy = page.untaggedPresetChanged
            ? policyForPreset(untaggedPolicyPreset)
            : page.savedUntaggedPolicy;
        var trimmed = untaggedTagFilter.trim();
        var cfg = { enabled: untaggedEnabled };
        if (trimmed !== "") {
            cfg.tag_filter = trimmed;
        }
        cfg.policy = policy;
        return cfg;
    }

    function presetForPolicy(policy) {
        if (!policy) return "standard";
        if (policy.keep_last === 5 && !policy.keep_daily) return "last_5";
        if (policy.keep_daily === 7 && policy.keep_weekly === 4 && !policy.keep_monthly) return "economical";
        return "standard";
    }

    function savedUntaggedFields() {
        var parsed = rootWindow.parseJsonOr(savedUntaggedJson, {});
        return {
            enabled: parsed.enabled === true,
            tag_filter: (parsed.tag_filter || "").trim(),
            policy: parsed.policy || { keep_daily: 7, keep_weekly: 4, keep_monthly: 12 }
        };
    }

    readonly property bool untaggedDirty: {
        if (initialData === null) return false;
        var saved = savedUntaggedFields();
        var trimmedTag = untaggedTagFilter.trim();
        return untaggedEnabled !== saved.enabled
            || trimmedTag !== saved.tag_filter
            || untaggedPresetChanged;
    }

    dirty: initialData !== null && (formState.dirty === true || untaggedDirty)

    function loadFromSaved(maintJson) {
        hydrating = true;
        var form = rootWindow.parseJsonOr(appBackend.maintenanceFormJson(maintJson), {});
        pruneKind = form.prune.kind;
        pruneNth = form.prune.nth;
        pruneWeekday = form.prune.weekday;
        pruneHour = form.prune.hour;
        pruneMinute = form.prune.minute;
        checkKind = form.check.kind;
        checkNth = form.check.nth;
        checkWeekday = form.check.weekday;
        checkHour = form.check.hour;
        checkMinute = form.check.minute;
        var uCfg = rootWindow.parseJsonOr(savedUntaggedJson || "{}", {});
        untaggedEnabled = uCfg.enabled === true;
        untaggedTagFilter = uCfg.tag_filter || "";
        savedUntaggedPolicy = uCfg.policy || { keep_daily: 7, keep_weekly: 4, keep_monthly: 12 };
        untaggedPolicyPreset = presetForPolicy(uCfg.policy);
        untaggedPresetChanged = false;
        hydrating = false;
    }

    // Saves; `done(ok)` runs once the daemon has answered.
    function commitSave(popOnSuccess, done) {
        if (!dirty || saving) {
            if (done) done(false);
            return;
        }
        saving = true;
        var maintChanged = formState.dirty === true;
        var untaggedChanged = page.untaggedDirty;
        function finishAfterAll(ok) {
            saving = false;
            if (ok) {
                initialData = rootWindow.findDestinationData(destinationId);
                if (initialData) {
                    savedMaintenanceJson = initialData.maintenanceJson;
                    savedUntaggedJson = initialData.untaggedRetentionJson || "{}";
                    loadFromSaved(savedMaintenanceJson);
                }
                rootWindow.showToast(i18n("Maintenance schedule saved"));
                if (popOnSuccess && rootWindow.pageStack.currentItem === page) {
                    rootWindow.popSubPage();
                }
            }
            if (done) done(ok);
        }
        function saveUntagged() {
            if (!untaggedChanged) {
                finishAfterAll(true);
                return;
            }
            page.callDaemon(
                appBackend.updateDestinationUntaggedRetention(destinationId, JSON.stringify(currentUntaggedConfig())),
                finishAfterAll
            );
        }
        if (maintChanged) {
            page.callDaemon(appBackend.updateDestinationMaintenance(destinationId, currentMaintJson()), function(ok) {
                if (ok) {
                    var fresh = rootWindow.findDestinationData(destinationId);
                    if (fresh) {
                        initialData = fresh;
                        savedMaintenanceJson = fresh.maintenanceJson;
                    }
                    saveUntagged();
                } else {
                    finishAfterAll(false);
                }
            });
        } else {
            saveUntagged();
        }
    }

    Connections {
        target: appBackend
        function onMaintenancePreviewReady(destId, summaryJson, errorMessage) {
            if (!pruneConfirmDialog.visible || destId !== page.destinationId) {
                return;
            }
            page.previewSettled = true;
            page.previewSummaryText = appBackend.maintenancePreviewText(errorMessage !== "" ? "" : summaryJson);
        }
    }

    function requestSave(popOnSuccess) {
        if (!dirty) return;
        pendingPopAfterConfirm = Boolean(popOnSuccess);
        if (pruneDirty) {
            previewSummaryText = "";
            previewSettled = false;
            pruneConfirmDialog.open();
            appBackend.previewDestinationMaintenance(destinationId);
        } else {
            commitSave(popOnSuccess);
        }
    }

    function saveForGuard(done) {
        if (pruneDirty) {
            // Saving waits for the confirmation of the pruning; the navigation does not.
            requestSave(false);
            done(false);
            return;
        }
        commitSave(false, done);
    }

    function indexOfOption(arr, key) {
        for (var i = 0; i < arr.length; ++i) {
            if (arr[i].key === key) return i;
        }
        return 0;
    }

    Component.onCompleted: {
        initialData = rootWindow.findDestinationData(destinationId);
        if (initialData) {
            savedMaintenanceJson = initialData.maintenanceJson;
            savedUntaggedJson = initialData.untaggedRetentionJson || "{}";
            loadFromSaved(savedMaintenanceJson);
        } else {
            savedUntaggedJson = "{}";
            loadFromSaved("{}");
        }
    }

    actions: [
        Kirigami.Action {
            id: saveMaintenanceAction
            objectName: "saveMaintenanceAction"
            icon.name: "document-save-symbolic"
            text: Texts.label("save")
            enabled: page.dirty && !page.saving && appBackend.daemon_usable
            onTriggered: page.requestSave(false)
        },
        Kirigami.Action {
            objectName: "maintenanceShowCommandAction"
            icon.name: "utilities-terminal-symbolic"
            text: Texts.label("show_command")
            enabled: destinationId !== "" && (page.pruneKind !== "manual_only" || page.checkKind !== "manual_only")
            onTriggered: rootWindow.openShowCommandDialog(
                appBackend.getCommandText(
                    (page.pruneKind !== "manual_only" && page.checkKind !== "manual_only")
                        ? "prune,check"
                        : (page.pruneKind !== "manual_only" ? "prune" : "check"),
                    "",
                    destinationId
                ),
                page.initialData ? page.initialData.name : ""
            )
        },
        Kirigami.Action {
            id: closeMaintenanceAction
            objectName: "closeMaintenanceAction"
            icon.name: "window-close-symbolic"
            text: Texts.label("close")
            onTriggered: page.requestClose()
        }
    ]

    Kirigami.Dialog {
        id: pruneConfirmDialog
        objectName: "pruneConfirmDialog"
        // Cleaning up deletes data for good: «Cancel» takes the focus.
        readonly property bool cancelTakesFocus: true
        title: i18n("Confirm Clean Up Schedule")
        standardButtons: Kirigami.Dialog.Cancel
        padding: Kirigami.Units.largeSpacing

        customFooterActions: [
            DialogAction {
                objectName: "prunePreviewShowCommandAction"
                icon.name: "utilities-terminal-symbolic"
                text: Texts.label("show_command")
                onTriggered: rootWindow.openShowCommandDialog(
                    appBackend.getCommandText("prune_dry_run", "", destinationId),
                    page.initialData ? page.initialData.name : ""
                )
            },
            DialogAction {
                id: confirmPruneSaveAction
                objectName: "confirmPruneSaveAction"
                icon.name: "document-save-symbolic"
                text: i18n("Save Maintenance Schedule")
                // confirmation is only possible once the preview loaded or failed.
                enabled: page.previewSettled && !appBackend.maintenance_preview_loading
                onTriggered: {
                    pruneConfirmDialog.close();
                    page.commitSave(page.pendingPopAfterConfirm);
                }
            }
        ]
        footer: DialogFooter { dialog: pruneConfirmDialog }

        ColumnLayout {
            implicitWidth: Math.min(Kirigami.Units.gridUnit * 26, Math.max(Kirigami.Units.gridUnit * 18, page.rootWindow.width - Kirigami.Units.largeSpacing * 4))
            spacing: Kirigami.Units.mediumSpacing

            Controls.Label {
                text: i18n("Cleaning up deletes data on the destination that no snapshot uses anymore. Deleted data cannot be restored.")
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing
                visible: appBackend.maintenance_preview_loading

                Controls.BusyIndicator {
                    running: appBackend.maintenance_preview_loading
                    implicitWidth: Kirigami.Units.iconSizes.smallMedium
                    implicitHeight: Kirigami.Units.iconSizes.smallMedium
                }

                Controls.Label {
                    text: i18n("Loading test run preview…")
                    Layout.fillWidth: true
                }
            }

            Controls.Label {
                objectName: "prunePreviewSummaryLabel"
                visible: !appBackend.maintenance_preview_loading
                text: page.previewSummaryText
                textFormat: Text.PlainText
                font.bold: true
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
        }
    }

    unsavedObjectName: "unsavedMaintenanceDialog"
    unsavedSubtitle: i18n("You have unsaved changes to the maintenance schedule.")
    extraDialogs: [pruneConfirmDialog]

    onUnsavedSaveRequested: page.requestSave(true)
    onUnsavedDiscardRequested: {
        page.loadFromSaved(page.savedMaintenanceJson);
        rootWindow.popSubPage();
    }

    ColumnLayout {
        width: parent.width
        spacing: Kirigami.Units.largeSpacing

        LiteralMessage {
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: appBackend.last_action_error !== ""
            plainText: appBackend.last_action_error
        }

        Kirigami.FormLayout {
            Layout.fillWidth: true

            Kirigami.Separator {
                Kirigami.FormData.isSection: true
                Kirigami.FormData.label: appBackend.expert_mode ? Texts.label("clean_up_expert") : Texts.label("clean_up")
            }

            Controls.ComboBox {
                id: pruneFrequencyCombo
                objectName: "pruneFrequencyCombo"
                Kirigami.FormData.label: Texts.label("frequency_label")
                implicitWidth: 0
                Layout.preferredWidth: Kirigami.Units.gridUnit * 18
                Layout.minimumWidth: 0
                Layout.fillWidth: true
                model: page.freqOptions
                textRole: "label"
                valueRole: "key"
                focusPolicy: Qt.StrongFocus
                Accessible.name: i18n("Clean up frequency")
                currentIndex: page.indexOfOption(page.freqOptions, page.pruneKind)
                onActivated: function(idx) { page.pruneKind = page.freqOptions[idx].key; }
            }

            Controls.ComboBox {
                id: pruneNthCombo
                objectName: "pruneNthCombo"
                visible: page.pruneKind === "monthly"
                Kirigami.FormData.label: i18n("Week of month:")
                implicitWidth: 0
                Layout.preferredWidth: Kirigami.Units.gridUnit * 18
                Layout.minimumWidth: 0
                Layout.fillWidth: true
                model: page.nthOptions
                textRole: "label"
                valueRole: "key"
                focusPolicy: Qt.StrongFocus
                Accessible.name: i18n("Clean up week of month")
                currentIndex: page.indexOfOption(page.nthOptions, page.pruneNth)
                onActivated: function(idx) { page.pruneNth = page.nthOptions[idx].key; }
            }

            Controls.ComboBox {
                id: pruneWeekdayCombo
                objectName: "pruneWeekdayCombo"
                visible: page.pruneKind === "weekly" || page.pruneKind === "monthly"
                Kirigami.FormData.label: i18n("Weekday:")
                implicitWidth: 0
                Layout.preferredWidth: Kirigami.Units.gridUnit * 18
                Layout.minimumWidth: 0
                Layout.fillWidth: true
                model: page.weekdayOptions
                textRole: "label"
                valueRole: "key"
                focusPolicy: Qt.StrongFocus
                Accessible.name: i18n("Clean up weekday")
                currentIndex: page.indexOfOption(page.weekdayOptions, page.pruneWeekday)
                onActivated: function(idx) { page.pruneWeekday = page.weekdayOptions[idx].key; }
            }

            RowLayout {
                visible: page.pruneKind !== "manual_only"
                Kirigami.FormData.label: Texts.label("time_label")
                spacing: Kirigami.Units.smallSpacing

                Controls.SpinBox {
                    id: pruneHourSpin
                    objectName: "pruneHourSpin"
                    // The digits are centred in the whole box: Fusion makes the box lower than the
                    // padding of the style allows and would cut them.
                    topPadding: 0
                    bottomPadding: 0
                    from: 0
                    to: 23
                    value: page.pruneHour
                    editable: true
                    textFromValue: function(v) { return v < 10 ? "0" + v : String(v); }
                    valueFromText: function(t) { var n = parseInt(t, 10); return isNaN(n) ? pruneHourSpin.value : n; }
                    Accessible.name: i18n("Clean up hour")
                    onValueModified: if (!page.hydrating) page.pruneHour = value
                    onValueChanged: if (!page.hydrating && page.pruneHour !== value) page.pruneHour = value
                }
                Controls.Label { text: ":" }
                Controls.SpinBox {
                    id: pruneMinuteSpin
                    objectName: "pruneMinuteSpin"
                    // The digits are centred in the whole box: Fusion makes the box lower than the
                    // padding of the style allows and would cut them.
                    topPadding: 0
                    bottomPadding: 0
                    from: 0
                    to: 59
                    value: page.pruneMinute
                    editable: true
                    textFromValue: function(v) { return v < 10 ? "0" + v : String(v); }
                    valueFromText: function(t) { var n = parseInt(t, 10); return isNaN(n) ? pruneMinuteSpin.value : n; }
                    Accessible.name: i18n("Clean up minute")
                    onValueModified: if (!page.hydrating) page.pruneMinute = value
                    onValueChanged: if (!page.hydrating && page.pruneMinute !== value) page.pruneMinute = value
                }
            }

            Kirigami.Separator {
                Kirigami.FormData.isSection: true
                Kirigami.FormData.label: appBackend.expert_mode ? Texts.label("verify_expert") : i18n("Verify")
            }

            Controls.ComboBox {
                id: checkFrequencyCombo
                objectName: "checkFrequencyCombo"
                Kirigami.FormData.label: Texts.label("frequency_label")
                implicitWidth: 0
                Layout.preferredWidth: Kirigami.Units.gridUnit * 18
                Layout.minimumWidth: 0
                Layout.fillWidth: true
                model: page.freqOptions
                textRole: "label"
                valueRole: "key"
                focusPolicy: Qt.StrongFocus
                Accessible.name: i18n("Verify frequency")
                currentIndex: page.indexOfOption(page.freqOptions, page.checkKind)
                onActivated: function(idx) { page.checkKind = page.freqOptions[idx].key; }
            }

            Controls.ComboBox {
                id: checkNthCombo
                objectName: "checkNthCombo"
                visible: page.checkKind === "monthly"
                Kirigami.FormData.label: i18n("Week of month:")
                implicitWidth: 0
                Layout.preferredWidth: Kirigami.Units.gridUnit * 18
                Layout.minimumWidth: 0
                Layout.fillWidth: true
                model: page.nthOptions
                textRole: "label"
                valueRole: "key"
                focusPolicy: Qt.StrongFocus
                Accessible.name: i18n("Verify week of month")
                currentIndex: page.indexOfOption(page.nthOptions, page.checkNth)
                onActivated: function(idx) { page.checkNth = page.nthOptions[idx].key; }
            }

            Controls.ComboBox {
                id: checkWeekdayCombo
                objectName: "checkWeekdayCombo"
                visible: page.checkKind === "weekly" || page.checkKind === "monthly"
                Kirigami.FormData.label: i18n("Weekday:")
                implicitWidth: 0
                Layout.preferredWidth: Kirigami.Units.gridUnit * 18
                Layout.minimumWidth: 0
                Layout.fillWidth: true
                model: page.weekdayOptions
                textRole: "label"
                valueRole: "key"
                focusPolicy: Qt.StrongFocus
                Accessible.name: i18n("Verify weekday")
                currentIndex: page.indexOfOption(page.weekdayOptions, page.checkWeekday)
                onActivated: function(idx) { page.checkWeekday = page.weekdayOptions[idx].key; }
            }

            RowLayout {
                visible: page.checkKind !== "manual_only"
                Kirigami.FormData.label: Texts.label("time_label")
                spacing: Kirigami.Units.smallSpacing

                Controls.SpinBox {
                    id: checkHourSpin
                    objectName: "checkHourSpin"
                    // The digits are centred in the whole box: Fusion makes the box lower than the
                    // padding of the style allows and would cut them.
                    topPadding: 0
                    bottomPadding: 0
                    from: 0
                    to: 23
                    value: page.checkHour
                    editable: true
                    textFromValue: function(v) { return v < 10 ? "0" + v : String(v); }
                    valueFromText: function(t) { var n = parseInt(t, 10); return isNaN(n) ? checkHourSpin.value : n; }
                    Accessible.name: i18n("Verify hour")
                    onValueModified: if (!page.hydrating) page.checkHour = value
                    onValueChanged: if (!page.hydrating && page.checkHour !== value) page.checkHour = value
                }
                Controls.Label { text: ":" }
                Controls.SpinBox {
                    id: checkMinuteSpin
                    objectName: "checkMinuteSpin"
                    // The digits are centred in the whole box: Fusion makes the box lower than the
                    // padding of the style allows and would cut them.
                    topPadding: 0
                    bottomPadding: 0
                    from: 0
                    to: 59
                    value: page.checkMinute
                    editable: true
                    textFromValue: function(v) { return v < 10 ? "0" + v : String(v); }
                    valueFromText: function(t) { var n = parseInt(t, 10); return isNaN(n) ? checkMinuteSpin.value : n; }
                    Accessible.name: i18n("Verify minute")
                    onValueModified: if (!page.hydrating) page.checkMinute = value
                    onValueChanged: if (!page.hydrating && page.checkMinute !== value) page.checkMinute = value
                }
            }

            Kirigami.Separator {
                Kirigami.FormData.isSection: true
                Kirigami.FormData.label: i18n("Unassigned Snapshots")
            }

            Controls.Switch {
                id: untaggedRetentionSwitch
                objectName: "untaggedRetentionSwitch"
                Kirigami.FormData.label: i18n("Automatic retention:")
                checked: page.untaggedEnabled
                Accessible.name: untaggedRetentionHint.text
                onToggled: if (!page.hydrating) page.untaggedEnabled = checked
            }

            Item {
                id: untaggedRetentionHintWrapper
                objectName: "untaggedRetentionHintWrapper"
                implicitWidth: 0
                implicitHeight: untaggedRetentionHint.implicitHeight
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.preferredWidth: Kirigami.Units.gridUnit * 18

                Controls.Label {
                    id: untaggedRetentionHint
                    objectName: "untaggedRetentionHint"
                    anchors.left: parent.left
                    anchors.right: parent.right
                    text: i18n("Also clean up unassigned snapshots")
                    opacity: 0.75
                    wrapMode: Text.WordWrap
                }
            }

            Kirigami.InlineMessage {
                objectName: "untaggedRetentionWarning"
                visible: page.untaggedEnabled
                type: Kirigami.MessageType.Warning
                text: i18n("Only snapshots without Kestic tags are included, grouped by computer and folder. Backups managed by Kestic remain untouched.")
                implicitWidth: 0
                Layout.fillWidth: true
            }

            Controls.ComboBox {
                id: untaggedRetentionPresetCombo
                objectName: "untaggedRetentionPresetCombo"
                visible: page.untaggedEnabled
                Kirigami.FormData.label: i18n("Keep:")
                implicitWidth: 0
                Layout.preferredWidth: Kirigami.Units.gridUnit * 18
                Layout.minimumWidth: 0
                Layout.fillWidth: true
                model: page.untaggedPolicyPresets
                textRole: "label"
                valueRole: "key"
                focusPolicy: Qt.StrongFocus
                Accessible.name: i18n("Unassigned snapshot retention rule")
                currentIndex: page.indexOfOption(page.untaggedPolicyPresets, page.untaggedPolicyPreset)
                onActivated: function(idx) {
                    page.untaggedPolicyPreset = page.untaggedPolicyPresets[idx].key;
                    page.untaggedPresetChanged = !page.sameRetentionPolicy(
                        page.policyForPreset(page.untaggedPolicyPreset),
                        page.savedUntaggedPolicy
                    );
                }
            }

            Controls.TextField {
                id: untaggedTagFilterField
                objectName: "untaggedTagFilterField"
                visible: page.untaggedEnabled
                Kirigami.FormData.label: i18n("Only with tag (optional):")
                placeholderText: i18n("All non-Kestic snapshots")
                text: page.untaggedTagFilter
                implicitWidth: 0
                Layout.preferredWidth: Kirigami.Units.gridUnit * 18
                Layout.minimumWidth: 0
                Layout.fillWidth: true
                Accessible.name: i18n("Optional tag filter for unassigned snapshots")
                onTextEdited: if (!page.hydrating) page.untaggedTagFilter = text
            }
        }
    }
}
