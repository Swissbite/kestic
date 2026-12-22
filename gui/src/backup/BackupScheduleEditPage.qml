// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0
import org.kde.kirigamiaddons.dateandtime as DateAndTime

EditorPage {
    id: page
    objectName: "backupScheduleEditPage"
    title: Texts.label("schedule")

    required property string backupId

    property var initialData: null
    property string savedScheduleJson: "{}"
    property int savedOverdueThreshold: 0
    property int savedUnpluggedReminderDays: 0
    property bool hydrating: false

    // The fields; the first load fills them with the values core starts the editor with.
    property bool loaded: false
    property string scheduleKind: "daily"
    property var selectedWeekdays: []
    property int intervalDays: 0
    property int intervalHours: 1
    property int minIntervalHours: 24
    property string startDate: ""
    property int hour: 0
    property int minute: 0
    property bool useGlobalOverdue: true
    property int customOverdueThreshold: 0
    property bool useUnpluggedReminder: false
    property int unpluggedReminderDays: 14
    property var previewSlots: []

    readonly property bool destinationIsRemovable: initialData !== null && initialData.destinationIsRemovable === true

    readonly property var frequencyOptions: {
        var opts = [
            { key: "daily", label: Texts.label("daily") },
            { key: "specific_weekdays", label: i18n("On specific weekdays") },
            { key: "every_n_days", label: i18n("Every n days") },
            { key: "every_n_hours", label: i18n("Every n hours") },
            { key: "manual_only", label: Texts.label("manual_only") }
        ];
        if (destinationIsRemovable || scheduleKind === "on_connect") {
            opts.push({ key: "on_connect", label: Texts.label("when_drive_connected") });
        }
        return opts;
    }

    readonly property var weekdayOptions: [
        { key: "monday", shortLabel: Texts.label("mon"), fullLabel: Texts.label("monday") },
        { key: "tuesday", shortLabel: Texts.label("tue"), fullLabel: Texts.label("tuesday") },
        { key: "wednesday", shortLabel: Texts.label("wed"), fullLabel: Texts.label("wednesday") },
        { key: "thursday", shortLabel: Texts.label("thu"), fullLabel: Texts.label("thursday") },
        { key: "friday", shortLabel: Texts.label("fri"), fullLabel: Texts.label("friday") },
        { key: "saturday", shortLabel: Texts.label("sat"), fullLabel: Texts.label("saturday") },
        { key: "sunday", shortLabel: Texts.label("sun"), fullLabel: Texts.label("sunday") }
    ]

    function todayIsoDate() {
        return appBackend.todayIsoDate();
    }

    // The fields as core reads them.
    function currentForm() {
        return {
            kind: scheduleKind,
            weekdays: selectedWeekdays,
            interval_days: intervalDays,
            interval_hours: intervalHours,
            min_interval_hours: minIntervalHours,
            start_date: startDate,
            hour: hour,
            minute: minute,
            use_global_overdue: useGlobalOverdue,
            custom_overdue_threshold: customOverdueThreshold
        };
    }

    // What core makes of the fields: the schedule, the overdue threshold, whether they differ
    // from the saved ones, and the day the date picker opens on.
    readonly property var formState: rootWindow.parseJsonOr(appBackend.scheduleFormState(
        JSON.stringify(currentForm()), savedScheduleJson, savedOverdueThreshold), ({}))

    readonly property var validationResult: rootWindow.parseJsonOr(
        appBackend.validateScheduleJson(currentScheduleJson()), { field: "", message: "" })
    readonly property string validationField: validationResult.field || ""
    readonly property string validationError: validationResult.message || ""
    readonly property bool intervalInvalid: validationField === "interval"
    readonly property bool startDateInvalid: validationField === "start_date"
    readonly property bool weekdaysInvalid: validationField === "weekdays"
    readonly property bool valid: validationError === ""

    function currentScheduleJson() {
        return JSON.stringify(formState.schedule || {});
    }

    readonly property int effectiveOverdueThreshold: formState.overdue_threshold || 0
    readonly property int currentUnpluggedReminderDays: (!destinationIsRemovable || scheduleKind === "manual_only")
        ? savedUnpluggedReminderDays
        : (useUnpluggedReminder ? unpluggedReminderDays : 0)
    readonly property bool hourlyRetentionHintVisible: initialData !== null
        && appBackend.hourlyRuleMeetsSlowerSchedule(initialData.retentionJson, currentScheduleJson())
    dirty: initialData !== null && (formState.dirty === true || currentUnpluggedReminderDays !== savedUnpluggedReminderDays)

    function refreshPreview() {
        if (!valid || scheduleKind === "manual_only" || scheduleKind === "on_connect") {
            previewSlots = [];
            return;
        }
        previewSlots = rootWindow.parseJsonOr(
            appBackend.previewScheduleSlotsJson(currentScheduleJson()), []);
    }

    function loadFromSaved(schedJson, thresholdVal, reminderDaysVal) {
        hydrating = true;
        // Fields the saved schedule does not use keep their value, except on the first load.
        var form = rootWindow.parseJsonOr(appBackend.scheduleFormJson(
            schedJson, thresholdVal, loaded ? JSON.stringify(currentForm()) : ""), {});
        loaded = true;
        scheduleKind = form.kind;
        selectedWeekdays = form.weekdays;
        intervalDays = form.interval_days;
        intervalHours = form.interval_hours;
        minIntervalHours = form.min_interval_hours;
        startDate = form.start_date;
        hour = form.hour;
        minute = form.minute;
        useGlobalOverdue = form.use_global_overdue;
        customOverdueThreshold = form.custom_overdue_threshold;
        var rem = reminderDaysVal || 0;
        useUnpluggedReminder = rem > 0;
        unpluggedReminderDays = rem > 0 ? rem : 14;
        hydrating = false;
        refreshPreview();
    }

    function toggleWeekday(key) {
        selectedWeekdays = rootWindow.parseJsonOr(
            appBackend.toggleScheduleWeekday(JSON.stringify(selectedWeekdays), key),
            selectedWeekdays
        );
        refreshPreview();
    }

    // Saves; `done(ok)` runs once the daemon has answered.
    function commitSave(popOnSuccess, done) {
        if (!dirty || !valid || saving) {
            if (done) done(false);
            return;
        }
        saving = true;
        page.callDaemon(appBackend.updateBackupScheduleWithReminder(
            backupId, currentScheduleJson(), effectiveOverdueThreshold, currentUnpluggedReminderDays, page.revision
        ), function(ok, answer) {
            saving = false;
            page.afterSave(ok, answer, page.reloadFromDaemon);
            if (ok) {
                initialData = rootWindow.findBackupData(backupId);
                if (initialData) {
                    savedScheduleJson = initialData.scheduleJson;
                    savedOverdueThreshold = initialData.overdueThreshold;
                    savedUnpluggedReminderDays = initialData.unpluggedReminderDays;
                    loadFromSaved(savedScheduleJson, savedOverdueThreshold, savedUnpluggedReminderDays);
                }
                rootWindow.showToast(i18n("Schedule saved"));
                if (popOnSuccess && rootWindow.pageStack.currentItem === page) {
                    rootWindow.popSubPage();
                }
            }
            if (done) done(ok);
        });
    }

    function saveForGuard(done) {
        commitSave(false, done);
    }

    // Shows the backup as the daemon has it now, with its revision.
    function reloadFromDaemon() {
        initialData = rootWindow.findBackupData(backupId);
        revision = appBackend.backupRevision(backupId);
        if (initialData) {
            savedScheduleJson = initialData.scheduleJson;
            savedOverdueThreshold = initialData.overdueThreshold;
            savedUnpluggedReminderDays = initialData.unpluggedReminderDays;
            loadFromSaved(savedScheduleJson, savedOverdueThreshold, savedUnpluggedReminderDays);
        } else {
            savedUnpluggedReminderDays = 0;
            loadFromSaved("", 0, 0);
        }
    }

    Component.onCompleted: reloadFromDaemon()

    actions: [
        Kirigami.Action {
            id: saveScheduleAction
            objectName: "saveScheduleAction"
            icon.name: "document-save-symbolic"
            text: Texts.label("save")
            enabled: page.dirty && page.valid && !page.saving && appBackend.daemon_usable
            onTriggered: page.commitSave(false)
        },
        Kirigami.Action {
            id: closeScheduleAction
            objectName: "closeScheduleAction"
            icon.name: "window-close-symbolic"
            text: Texts.label("close")
            onTriggered: page.requestClose()
        }
    ]

    // The date picker exists from its first use on: built with the page, it creates its month
    // views asynchronously and drops some of them while the page is still being laid out.
    property QtObject startDatePickerPopup: null

    Component {
        id: startDatePickerComponent

        DateAndTime.DatePopup {
            objectName: "scheduleStartDatePopup"
            parent: page.rootWindow ? page.rootWindow.overlay : page
            onAccepted: {
                var dt = value;
                var yyyy = String(dt.getFullYear());
                var mm = String(dt.getMonth() + 1).padStart(2, "0");
                var dd = String(dt.getDate()).padStart(2, "0");
                page.startDate = yyyy + "-" + mm + "-" + dd;
                page.refreshPreview();
            }
        }
    }

    unsavedObjectName: "unsavedScheduleDialog"
    unsavedSubtitle: i18n("You have unsaved changes to the backup schedule.")
    extraDialogs: startDatePickerPopup ? [startDatePickerPopup] : []

    onUnsavedSaveRequested: page.commitSave(true)
    onUnsavedDiscardRequested: {
        page.loadFromSaved(page.savedScheduleJson, page.savedOverdueThreshold, page.savedUnpluggedReminderDays);
        rootWindow.popSubPage();
    }

    ColumnLayout {
        width: parent.width
        spacing: Kirigami.Units.largeSpacing

        LiteralMessage {
            id: scheduleValidationBanner
            objectName: "scheduleValidationBanner"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: page.validationError !== ""
            plainText: page.validationError
        }

        LiteralMessage {
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: appBackend.last_action_error !== ""
            plainText: appBackend.last_action_error
        }

        Kirigami.InlineMessage {
            id: scheduleHourlyRetentionHint
            objectName: "scheduleHourlyRetentionHint"
            Layout.fillWidth: true
            type: Kirigami.MessageType.Information
            visible: page.hourlyRetentionHintVisible
            text: i18n("Hourly retention rules are set for this backup. With this schedule, they act like daily ones.")
        }

        Kirigami.FormLayout {
            Layout.fillWidth: true

            Controls.ComboBox {
                objectName: "scheduleFrequencyCombo"
                Kirigami.FormData.label: Texts.label("frequency_label")
                model: page.frequencyOptions
                textRole: "label"
                valueRole: "key"
                focusPolicy: Qt.StrongFocus
                Accessible.name: i18n("Backup frequency")
                currentIndex: appBackend.scheduleFrequencyIndex(page.scheduleKind)
                onActivated: function(idx) {
                    page.scheduleKind = page.frequencyOptions[idx].key;
                    if (page.scheduleKind === "every_n_days" && page.startDateInvalid) {
                        page.startDate = page.todayIsoDate();
                    }
                    page.refreshPreview();
                }
            }

            ColumnLayout {
                Kirigami.FormData.label: i18n("Weekdays:")
                visible: page.scheduleKind === "specific_weekdays"
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                Rectangle {
                    objectName: "scheduleWeekdaysFrame"
                    color: "transparent"
                    radius: Kirigami.Units.cornerRadius
                    border.width: page.weekdaysInvalid ? 2 : 0
                    border.color: Kirigami.Theme.negativeTextColor
                    implicitWidth: weekdaysFlow.implicitWidth + Kirigami.Units.smallSpacing * 2
                    implicitHeight: weekdaysFlow.implicitHeight + Kirigami.Units.smallSpacing * 2
                    Layout.fillWidth: true

                    Flow {
                        id: weekdaysFlow
                        anchors.fill: parent
                        anchors.margins: Kirigami.Units.smallSpacing
                        spacing: Kirigami.Units.smallSpacing

                        // Not a list: a row of buttons, one per weekday.
                        Repeater {
                            model: page.weekdayOptions
                            delegate: Controls.Button {
                                required property var modelData
                                objectName: "weekdayButton_" + modelData.key
                                text: modelData.shortLabel
                                checkable: true
                                checked: page.selectedWeekdays.indexOf(modelData.key) >= 0
                                Accessible.name: modelData.fullLabel
                                Accessible.description: page.weekdaysInvalid ? page.validationError : ""
                                onClicked: {
                                    page.toggleWeekday(modelData.key);
                                    // A click toggles the button itself; the chosen days decide.
                                    checked = Qt.binding(() => page.selectedWeekdays.indexOf(modelData.key) >= 0);
                                }
                            }
                        }
                    }
                }
            }

            RowLayout {
                Kirigami.FormData.label: i18n("Interval:")
                visible: page.scheduleKind === "every_n_days"
                spacing: Kirigami.Units.smallSpacing

                Controls.Label {
                    text: i18n("Every")
                }

                Item {
                    implicitWidth: intervalSpinBox.implicitWidth + 4
                    implicitHeight: intervalSpinBox.implicitHeight + 4

                    Controls.SpinBox {
                        id: intervalSpinBox
                        objectName: "scheduleIntervalSpinBox"
                        // The digits are centred in the whole box: Fusion makes the box lower than the
                        // padding of the style allows and would cut them.
                        topPadding: 0
                        bottomPadding: 0
                        anchors.centerIn: parent
                        from: 0
                        to: page.formState.interval_days_max
                        value: page.intervalDays
                        editable: true
                        Accessible.name: i18n("Interval in days")
                        Accessible.description: page.intervalInvalid ? page.validationError : ""
                        onValueModified: {
                            if (!page.hydrating) {
                                page.intervalDays = value;
                                page.refreshPreview();
                            }
                        }
                        onValueChanged: {
                            if (!page.hydrating && page.intervalDays !== value) {
                                page.intervalDays = value;
                                page.refreshPreview();
                            }
                        }
                    }

                    Rectangle {
                        objectName: "scheduleIntervalInvalidBorder"
                        anchors.fill: parent
                        color: "transparent"
                        radius: Kirigami.Units.cornerRadius
                        border.width: page.intervalInvalid ? 2 : 0
                        border.color: Kirigami.Theme.negativeTextColor
                        visible: page.intervalInvalid
                    }
                }

                Controls.Label {
                    textFormat: Text.PlainText
                    text: i18np("day", "days", page.intervalDays)
                }
            }

            RowLayout {
                Kirigami.FormData.label: i18n("Interval:")
                visible: page.scheduleKind === "every_n_hours"
                spacing: Kirigami.Units.smallSpacing

                Controls.Label {
                    text: i18n("Every")
                }

                Item {
                    implicitWidth: intervalHoursSpinBox.implicitWidth + 4
                    implicitHeight: intervalHoursSpinBox.implicitHeight + 4

                    Controls.SpinBox {
                        id: intervalHoursSpinBox
                        objectName: "scheduleIntervalHoursSpinBox"
                        // The digits are centred in the whole box: Fusion makes the box lower than the
                        // padding of the style allows and would cut them.
                        topPadding: 0
                        bottomPadding: 0
                        anchors.centerIn: parent
                        from: 0
                        to: page.formState.interval_hours_max
                        value: page.intervalHours
                        editable: true
                        Accessible.name: i18n("Interval in hours")
                        Accessible.description: page.intervalInvalid ? page.validationError : ""
                        onValueModified: {
                            if (!page.hydrating) {
                                page.intervalHours = value;
                                page.refreshPreview();
                            }
                        }
                        onValueChanged: {
                            if (!page.hydrating && page.intervalHours !== value) {
                                page.intervalHours = value;
                                page.refreshPreview();
                            }
                        }
                    }

                    Rectangle {
                        objectName: "scheduleIntervalHoursInvalidBorder"
                        anchors.fill: parent
                        color: "transparent"
                        radius: Kirigami.Units.cornerRadius
                        border.width: page.intervalInvalid ? 2 : 0
                        border.color: Kirigami.Theme.negativeTextColor
                        visible: page.intervalInvalid
                    }
                }

                Controls.Label {
                    textFormat: Text.PlainText
                    text: i18np("hour", "hours", page.intervalHours)
                }
            }

            RowLayout {
                Kirigami.FormData.label: i18n("Minimum interval:")
                visible: page.scheduleKind === "on_connect"
                spacing: Kirigami.Units.smallSpacing

                Controls.Label {
                    text: i18n("At least")
                }

                Item {
                    implicitWidth: minIntervalHoursSpinBox.implicitWidth + 4
                    implicitHeight: minIntervalHoursSpinBox.implicitHeight + 4

                    Controls.SpinBox {
                        id: minIntervalHoursSpinBox
                        objectName: "scheduleMinIntervalHoursSpinBox"
                        topPadding: 0
                        bottomPadding: 0
                        anchors.centerIn: parent
                        from: 0
                        to: page.formState.min_interval_hours_max
                        value: page.minIntervalHours
                        editable: true
                        Accessible.name: i18n("Minimum interval in hours")
                        Accessible.description: page.intervalInvalid ? page.validationError : ""
                        onValueModified: {
                            if (!page.hydrating) {
                                page.minIntervalHours = value;
                            }
                        }
                        onValueChanged: {
                            if (!page.hydrating && page.minIntervalHours !== value) {
                                page.minIntervalHours = value;
                            }
                        }
                    }

                    Rectangle {
                        objectName: "scheduleMinIntervalHoursInvalidBorder"
                        anchors.fill: parent
                        color: "transparent"
                        radius: Kirigami.Units.cornerRadius
                        border.width: page.intervalInvalid ? 2 : 0
                        border.color: Kirigami.Theme.negativeTextColor
                        visible: page.intervalInvalid
                    }
                }

                Controls.Label {
                    textFormat: Text.PlainText
                    text: i18np("hour", "hours", page.minIntervalHours)
                }
            }

            RowLayout {
                Kirigami.FormData.label: i18n("Start date:")
                visible: page.scheduleKind === "every_n_days"
                spacing: Kirigami.Units.smallSpacing

                Controls.Button {
                    id: startDatePickerButton
                    objectName: "scheduleStartDatePickerButton"
                    property bool startDateFocusTipReady: false
                    onVisualFocusChanged: if (!visualFocus) startDateFocusTipReady = false
                    icon.name: "view-calendar-symbolic"
                    text: page.startDate !== "" ? page.startDate : i18n("Choose date…")
                    Accessible.name: i18n("Start date: %1", text)
                    Accessible.description: page.startDateInvalid ? page.validationError : i18n("Choose start date")
                    Controls.ToolTip.visible: hovered || (visualFocus && startDateFocusTipReady)
                    Controls.ToolTip.delay: Kirigami.Units.toolTipDelay
                    Controls.ToolTip.text: i18n("Choose start date")

                    Timer {
                        id: startDateFocusTipTimer
                        interval: Kirigami.Units.toolTipDelay
                        running: startDatePickerButton.visualFocus && !startDatePickerButton.hovered
                        onTriggered: startDatePickerButton.startDateFocusTipReady = true
                    }

                    Rectangle {
                        objectName: "scheduleStartDateInvalidBorder"
                        anchors.fill: parent
                        color: "transparent"
                        radius: Kirigami.Units.cornerRadius
                        border.width: 2
                        border.color: Kirigami.Theme.negativeTextColor
                        visible: page.startDateInvalid
                    }

                    onClicked: {
                        var day = page.formState.picker_date;
                        if (!page.startDatePickerPopup) {
                            page.startDatePickerPopup = startDatePickerComponent.createObject(page);
                        }
                        page.startDatePickerPopup.value = new Date(day.year, day.month - 1, day.day);
                        page.startDatePickerPopup.open();
                    }
                }
            }

            RowLayout {
                Kirigami.FormData.label: Texts.label("time_label")
                visible: page.scheduleKind === "daily" || page.scheduleKind === "specific_weekdays" || page.scheduleKind === "every_n_days"
                spacing: Kirigami.Units.smallSpacing

                Controls.SpinBox {
                    id: hourSpinBox
                    objectName: "scheduleHourSpinBox"
                    // The digits are centred in the whole box: Fusion makes the box lower than the
                    // padding of the style allows and would cut them.
                    topPadding: 0
                    bottomPadding: 0
                    from: 0
                    to: 23
                    value: page.hour
                    editable: true
                    textFromValue: function(v) { return v < 10 ? "0" + v : String(v); }
                    valueFromText: function(t) { var n = parseInt(t, 10); return isNaN(n) ? hourSpinBox.value : n; }
                    Accessible.name: i18n("Hour")
                    onValueModified: {
                        if (!page.hydrating) {
                            page.hour = value;
                            page.refreshPreview();
                        }
                    }
                    onValueChanged: {
                        if (!page.hydrating && page.hour !== value) {
                            page.hour = value;
                            page.refreshPreview();
                        }
                    }
                }

                Controls.Label { text: ":" }

                Controls.SpinBox {
                    id: minuteSpinBox
                    objectName: "scheduleMinuteSpinBox"
                    // The digits are centred in the whole box: Fusion makes the box lower than the
                    // padding of the style allows and would cut them.
                    topPadding: 0
                    bottomPadding: 0
                    from: 0
                    to: 59
                    value: page.minute
                    editable: true
                    textFromValue: function(v) { return v < 10 ? "0" + v : String(v); }
                    valueFromText: function(t) { var n = parseInt(t, 10); return isNaN(n) ? minuteSpinBox.value : n; }
                    Accessible.name: i18n("Minute")
                    onValueModified: {
                        if (!page.hydrating) {
                            page.minute = value;
                            page.refreshPreview();
                        }
                    }
                    onValueChanged: {
                        if (!page.hydrating && page.minute !== value) {
                            page.minute = value;
                            page.refreshPreview();
                        }
                    }
                }
            }

            Kirigami.Separator {
                Kirigami.FormData.isSection: true
                Kirigami.FormData.label: i18n("Monitoring")
                visible: page.scheduleKind !== "manual_only" && (page.scheduleKind !== "on_connect" || page.destinationIsRemovable)
            }

            Controls.CheckBox {
                id: useGlobalOverdueCheck
                objectName: "useGlobalOverdueCheck"
                visible: page.scheduleKind !== "manual_only" && page.scheduleKind !== "on_connect"
                Kirigami.FormData.label: i18n("Report overdue after:")
                text: i18np("Use global default (%1 missed run)", "Use global default (%1 missed runs)", appBackend.default_overdue_threshold)
                Accessible.name: text
                checked: page.useGlobalOverdue
                onToggled: if (!page.hydrating) page.useGlobalOverdue = checked
            }

            RowLayout {
                visible: page.scheduleKind !== "manual_only" && page.scheduleKind !== "on_connect" && !page.useGlobalOverdue
                spacing: Kirigami.Units.smallSpacing

                Controls.SpinBox {
                    id: overdueThresholdSpinBox
                    objectName: "overdueThresholdSpinBox"
                    // The digits are centred in the whole box: Fusion makes the box lower than the
                    // padding of the style allows and would cut them.
                    topPadding: 0
                    bottomPadding: 0
                    from: 1
                    to: 99
                    value: page.customOverdueThreshold
                    editable: true
                    Accessible.name: i18n("Missed runs before reporting overdue")
                    onValueModified: if (!page.hydrating) page.customOverdueThreshold = value
                    onValueChanged: if (!page.hydrating && page.customOverdueThreshold !== value) page.customOverdueThreshold = value
                }

                Controls.Label {
                    textFormat: Text.PlainText
                    text: i18np("missed run", "missed runs", page.customOverdueThreshold)
                }
            }

            Controls.CheckBox {
                id: unpluggedReminderCheck
                objectName: "unpluggedReminderCheck"
                visible: page.destinationIsRemovable && page.scheduleKind !== "manual_only"
                Kirigami.FormData.label: i18n("Unplugged drive:")
                text: i18np("Use custom reminder threshold (default: %1 day)", "Use custom reminder threshold (default: %1 days)", 14)
                Accessible.name: text
                checked: page.useUnpluggedReminder
                onToggled: if (!page.hydrating) page.useUnpluggedReminder = checked
            }

            RowLayout {
                objectName: "unpluggedReminderRow"
                visible: page.destinationIsRemovable && page.scheduleKind !== "manual_only" && page.useUnpluggedReminder
                spacing: Kirigami.Units.smallSpacing

                Controls.SpinBox {
                    id: unpluggedReminderDaysSpinBox
                    objectName: "unpluggedReminderDaysSpinBox"
                    topPadding: 0
                    bottomPadding: 0
                    from: 1
                    to: page.formState.unplugged_reminder_days_max
                    value: page.unpluggedReminderDays
                    editable: true
                    Accessible.name: i18n("Days before unplugged reminder")
                    onValueModified: if (!page.hydrating) page.unpluggedReminderDays = value
                    onValueChanged: if (!page.hydrating && page.unpluggedReminderDays !== value) page.unpluggedReminderDays = value
                }

                Controls.Label {
                    textFormat: Text.PlainText
                    text: i18np("day without connection", "days without connection", page.unpluggedReminderDays)
                }
            }
        }

        Controls.Label {
            objectName: "scheduleManualOnlyHint"
            Layout.fillWidth: true
            font: Kirigami.Theme.smallFont
            wrapMode: Text.WordWrap
            visible: page.scheduleKind === "manual_only"
            text: i18n("Manual backups do not run automatically and are never marked as overdue.")
        }

        Controls.Label {
            objectName: "scheduleOnConnectHint"
            Layout.fillWidth: true
            font: Kirigami.Theme.smallFont
            wrapMode: Text.WordWrap
            visible: page.scheduleKind === "on_connect"
            text: i18n("Automatically backs up when this drive is connected, if the minimum interval has elapsed. Disconnected drives are never marked as overdue.")
        }

        ColumnLayout {
            Layout.fillWidth: true
            visible: page.scheduleKind !== "manual_only" && page.scheduleKind !== "on_connect" && page.valid && page.previewSlots.length > 0
            spacing: Kirigami.Units.smallSpacing

            Kirigami.Heading {
                level: 3
                Layout.topMargin: Kirigami.Units.largeSpacing
                text: i18n("Next 3 Scheduled Runs")
            }

            Repeater {
                model: page.previewSlots
                delegate: Controls.Label {
                    required property string modelData
                    objectName: "schedulePreviewSlotLabel"
                    textFormat: Text.PlainText
                    text: "• " + modelData
                    opacity: 0.85
                    Layout.fillWidth: true
                }
            }
        }
    }
}
