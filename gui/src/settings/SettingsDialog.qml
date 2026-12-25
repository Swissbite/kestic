// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

Kirigami.ApplicationWindow {
    id: settingsWindow
    objectName: "settingsWindow"
    title: i18n("Configure Kestic")
    width: 720
    height: 640
    minimumWidth: 520
    minimumHeight: 460
    visible: false

    required property var appBackend

    property string pendingProviderKind: "automatic"
    property string pendingCustomPath: ""
    property int sourceDialogGeneration: 0
    property int pendingApplyGeneration: 0
    // Checked each time the window opens, so a program installed in the meantime counts.
    property bool systemSettingsAvailable: false
    property string settingsErrorText: ""

    function showToast(msg) {
        settingsWindow.showPassiveNotification(msg);
    }

    property string handbookUrlText: ""

    function openHandbookUrlDialog(url) {
        if (appBackend.hasOpenModalPopup() || resticSourceDialog.opened || settingsCommandDialog.opened || settingsHandbookUrlDialog.opened) {
            appBackend.copyToClipboard(url);
            showToast(Texts.label("address_copied") + ": " + url);
            return;
        }
        handbookUrlText = url;
        settingsHandbookUrlDialog.open();
    }

    HandbookUrlDialog {
        id: settingsHandbookUrlDialog
        objectName: "settingsHandbookUrlDialog"
        textAreaObjectName: "settingsHandbookUrlTextArea"
        copyActionObjectName: "settingsHandbookUrlCopyAction"
        rootWindow: settingsWindow
        appBackend: settingsWindow.appBackend
        urlText: settingsWindow.handbookUrlText
    }

    ShowCommandDialog {
        id: settingsCommandDialog
        objectName: "settingsShowCommandDialog"
        textAreaObjectName: "settingsShowCommandTextArea"
        rootWindow: settingsWindow
        appBackend: settingsWindow.appBackend
    }

    onVisibleChanged: if (visible) systemSettingsAvailable = appBackend.systemSettingsAvailable()

    // A program removed since the window opened: the buttons turn off and the hints show.
    function openSystemSettings(module) {
        if (!appBackend.openSystemSettings(module)) {
            systemSettingsAvailable = appBackend.systemSettingsAvailable();
        }
    }

    // Applies the choice of the source dialog and closes it when the daemon accepted it or the
    // download of the restic managed by Kestic started.
    function applyResticSourceChoice() {
        if (!appBackend.daemon_usable || resticSourceAnswer.waiting) {
            return;
        }
        if (settingsWindow.pendingProviderKind === "custom" && settingsWindow.pendingCustomPath.trim().length === 0) {
            return;
        }
        settingsWindow.pendingApplyGeneration = settingsWindow.sourceDialogGeneration;
        resticSourceAnswer.track(appBackend.applyResticSource(settingsWindow.pendingProviderKind, settingsWindow.pendingCustomPath));
    }

    DaemonAnswer {
        id: resticSourceAnswer
        backend: settingsWindow.appBackend
        onAnswered: function(ok, result) {
            if (ok && settingsWindow.pendingApplyGeneration === settingsWindow.sourceDialogGeneration) {
                resticSourceDialog.close();
            }
        }
    }

    DaemonAnswer {
        id: expertModeAnswer
        backend: settingsWindow.appBackend
        onAnswered: function(ok, result) {
            if (!ok) {
                settingsWindow.settingsErrorText = settingsWindow.appBackend.last_action_error;
                expertModeSwitch.checked = settingsWindow.appBackend.expert_mode;
            }
        }
    }

    DaemonAnswer {
        id: kitReminderAnswer
        backend: settingsWindow.appBackend
        onAnswered: function(ok, result) {
            if (!ok) {
                settingsWindow.settingsErrorText = settingsWindow.appBackend.last_action_error;
                kitReminderCombo.syncFromBackend();
            }
        }
    }

    function saveSettingsFromUi() {
        appBackend.updateSettings(
            defaultOverdueSpinBox.value,
            manualOnlyHintSpinBox.value,
            notifErrorSwitch.checked,
            notifWarningSwitch.checked,
            notifOverdueSwitch.checked,
            notifMaintenanceSwitch.checked
        );
    }

    onClosing: function(close) {
        settingsErrorText = "";
        close.accepted = false;
        visible = false;
    }

    // Opens the window; with `section` "restic" it scrolls to the restic section.
    function openWindow(section) {
        settingsErrorText = "";
        expertModeSwitch.checked = appBackend.expert_mode;
        kitReminderCombo.syncFromBackend();
        visible = true;
        if (Qt.platform.pluginName !== "offscreen") {
            raise();
        }
        requestActivate();
        if (section === "restic") {
            resticScrollTimer.restart();
        }
    }

    // The restic section is the last one: scrolling to the end shows it.
    function showResticSection() {
        var page = pageStack.initialPage;
        var flick = page ? page.flickable : null;
        if (!flick) return;
        flick.contentY = Math.max(0, flick.contentHeight - flick.height);
    }

    // Opens the restic section with the focus on the download offered there; the download
    // starts only with a click on it.
    function showResticDownload() {
        openWindow("restic");
        if (downloadResticButton.visible) {
            downloadResticButton.forceActiveFocus();
        }
    }

    // A window that was hidden knows its page height only after its first layout pass.
    Timer {
        id: resticScrollTimer
        interval: 100
        onTriggered: settingsWindow.showResticSection()
    }

    // Polls the installation while it runs, also while this window is hidden.
    Timer {
        objectName: "resticInstallPollTimer"
        interval: 500
        repeat: true
        running: appBackend.restic_install_state === "running"
        onTriggered: appBackend.pollResticInstall()
    }

    ReturnActivator {
        id: returnActivator
    }

    function canActivateFocusedControlWithReturn() {
        return returnActivator.canActivate(settingsWindow.activeFocusItem);
    }

    function activateFocusedControlWithReturn() {
        returnActivator.activate(settingsWindow.activeFocusItem);
    }

    function handleEscape() {
        if (settingsHandbookUrlDialog.opened || settingsHandbookUrlDialog.visible) {
            settingsHandbookUrlDialog.close();
            return true;
        }
        if (settingsCommandDialog.opened || settingsCommandDialog.visible) {
            settingsCommandDialog.close();
            return true;
        }
        if (resticSourceDialog.opened || resticSourceDialog.visible) {
            resticSourceDialog.close();
            return true;
        }
        settingsWindow.close();
        return true;
    }

    Kirigami.Dialog {
        id: resticSourceDialog
        objectName: "resticSourceDialog"
        title: i18n("Change restic Source")
        standardButtons: Kirigami.Dialog.Cancel
        padding: Kirigami.Units.largeSpacing
        onOpened: settingsWindow.sourceDialogGeneration += 1
        onClosed: {
            if (resticSourceAnswer.waiting) {
                appBackend.cancelPendingResticSwitch();
            }
        }

        customFooterActions: [
            DialogAction {
                id: applyResticSourceAction
                objectName: "applyResticSourceAction"
                icon.name: "dialog-ok-apply-symbolic"
                text: i18n("Apply")
                enabled: appBackend.daemon_usable && !resticSourceAnswer.waiting
                    && (settingsWindow.pendingProviderKind !== "custom" || settingsWindow.pendingCustomPath.trim().length > 0)
                onTriggered: settingsWindow.applyResticSourceChoice()
            }
        ]
        footer: DialogFooter { dialog: resticSourceDialog }

        ColumnLayout {
            id: resticSourceOptions

            // Hints and the path field start where the text of the options starts.
            readonly property real optionTextIndent: resticSourceAutomaticRadio.leftPadding + resticSourceAutomaticRadio.contentItem.leftPadding

            spacing: Kirigami.Units.mediumSpacing
            implicitWidth: Kirigami.Units.gridUnit * 22

            Controls.ButtonGroup {
                id: resticSourceGroup
            }

            Controls.RadioButton {
                id: resticSourceAutomaticRadio
                objectName: "resticSourceAutomaticRadio"
                text: Texts.label("restic_automatic")
                checked: settingsWindow.pendingProviderKind === "automatic"
                Controls.ButtonGroup.group: resticSourceGroup
                Accessible.name: text
                Accessible.description: automaticHint.text
                onToggled: if (checked) settingsWindow.pendingProviderKind = "automatic"
            }

            Controls.Label {
                id: automaticHint
                textFormat: Text.PlainText
                text: i18n("The system restic from %1 on, otherwise the restic managed by Kestic.", appBackend.resticMinimumVersion())
                opacity: 0.75
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
                Layout.leftMargin: resticSourceOptions.optionTextIndent
            }

            Controls.RadioButton {
                objectName: "resticSourceSystemRadio"
                text: Texts.label("restic_system")
                checked: settingsWindow.pendingProviderKind === "system"
                Controls.ButtonGroup.group: resticSourceGroup
                Accessible.name: text
                Accessible.description: systemHint.text
                onToggled: if (checked) settingsWindow.pendingProviderKind = "system"
            }

            Controls.Label {
                id: systemHint
                text: i18n("The restic installed on the system (from PATH).")
                opacity: 0.75
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
                Layout.leftMargin: resticSourceOptions.optionTextIndent
            }

            Controls.RadioButton {
                objectName: "resticSourceAppManagedRadio"
                text: Texts.label("restic_app_managed")
                checked: settingsWindow.pendingProviderKind === "app_managed"
                Controls.ButtonGroup.group: resticSourceGroup
                Accessible.name: text
                Accessible.description: appManagedHint.text
                onToggled: if (checked) settingsWindow.pendingProviderKind = "app_managed"
            }

            Controls.Label {
                id: appManagedHint
                objectName: "resticSourceAppManagedHint"
                text: appBackend.restic_app_managed_installed
                    ? i18n("The official restic release that Kestic downloaded and checked.")
                    : i18n("Not installed yet: Apply downloads and checks the official restic release first.")
                opacity: 0.75
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
                Layout.leftMargin: resticSourceOptions.optionTextIndent
            }

            Controls.RadioButton {
                objectName: "resticSourceCustomRadio"
                text: Texts.label("restic_custom")
                checked: settingsWindow.pendingProviderKind === "custom"
                Controls.ButtonGroup.group: resticSourceGroup
                Accessible.name: text
                onToggled: if (checked) settingsWindow.pendingProviderKind = "custom"
            }

            Controls.TextField {
                id: customResticPathField
                objectName: "customResticPathField"
                enabled: settingsWindow.pendingProviderKind === "custom"
                text: settingsWindow.pendingCustomPath
                onTextChanged: settingsWindow.pendingCustomPath = text
                onAccepted: if (appBackend.daemon_usable) settingsWindow.applyResticSourceChoice()
                placeholderText: "/usr/local/bin/restic"
                Accessible.name: i18n("Custom restic program path")
                Layout.fillWidth: true
                Layout.leftMargin: resticSourceOptions.optionTextIndent
            }

            Controls.Label {
                visible: appBackend.last_action_error !== ""
                text: appBackend.last_action_error
                textFormat: Text.PlainText
                color: Kirigami.Theme.negativeTextColor
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
        }
    }

    pageStack.initialPage: Kirigami.ScrollablePage {
        objectName: "settingsPage"
        title: i18n("Configure Kestic")

        ColumnLayout {
            spacing: Kirigami.Units.largeSpacing

            // Messages stand above the form.
            LiteralMessage {
                objectName: "settingsErrorMessage"
                type: Kirigami.MessageType.Error
                visible: settingsWindow.settingsErrorText !== ""
                plainText: settingsWindow.settingsErrorText
                Layout.fillWidth: true
            }

            Kirigami.InlineMessage {
                objectName: "resticSwitchMessage"
                type: Kirigami.MessageType.Information
                visible: appBackend.restic_offer_switch
                text: i18n("System restic is now recent enough – switch?")
                Layout.fillWidth: true
                actions: [
                    Kirigami.Action {
                        objectName: "switchResticToAutomaticAction"
                        text: Texts.label("restic_automatic")
                        enabled: appBackend.daemon_usable
                        onTriggered: {
                            appBackend.switchResticToAutomatic();
                            changeResticSourceButton.forceActiveFocus();
                        }
                    }
                ]
            }

            Kirigami.InlineMessage {
                objectName: "resticRemoveMessage"
                type: Kirigami.MessageType.Information
                visible: appBackend.restic_offer_remove
                text: i18n("The restic managed by Kestic is no longer used.")
                Layout.fillWidth: true
                actions: [
                    Kirigami.Action {
                        objectName: "removeAppManagedResticAction"
                        icon.name: "edit-delete-symbolic"
                        text: i18n("Delete")
                        enabled: appBackend.restic_offer_enabled
                        onTriggered: {
                            appBackend.removeAppManagedRestic();
                            changeResticSourceButton.forceActiveFocus();
                        }
                    }
                ]
            }

            LiteralMessage {
                objectName: "resticInstallResultMessage"
                type: Kirigami.MessageType.Positive
                visible: resticInstallPanel.installState === "done"
                plainText: appBackend.restic_install_result
                Layout.fillWidth: true
            }

            LiteralMessage {
                objectName: "resticInstallErrorMessage"
                type: Kirigami.MessageType.Error
                visible: resticInstallPanel.installState === "error"
                plainText: appBackend.restic_install_error
                Layout.fillWidth: true
                actions: [
                    Kirigami.Action {
                        objectName: "resticInstallDetailsAction"
                        visible: appBackend.restic_install_error_detail !== ""
                        icon.name: resticInstallPanel.detailsExpanded ? "go-up-symbolic" : "go-down-symbolic"
                        text: resticInstallPanel.detailsExpanded ? Texts.label("hide_details") : Texts.label("details")
                        onTriggered: resticInstallPanel.detailsExpanded = !resticInstallPanel.detailsExpanded
                    },
                    Kirigami.Action {
                        objectName: "resticInstallHelpAction"
                        icon.name: "help-contents-symbolic"
                        text: Texts.label("help")
                        onTriggered: {
                            const fallback = appBackend.openHelpForErrorKind("restic_unavailable");
                            if (fallback !== "") settingsWindow.openHandbookUrlDialog(fallback);
                        }
                    }
                ]
            }

            Kirigami.FormLayout {
                Layout.fillWidth: true
                Kirigami.Separator {
                    Kirigami.FormData.isSection: true
                    Kirigami.FormData.label: i18n("Appearance")
                }

                Controls.Switch {
                    id: expertModeSwitch
                    objectName: "expertModeSwitch"
                    Kirigami.FormData.label: i18n("Expert mode:")
                    checked: appBackend.expert_mode
                    enabled: appBackend.daemon_usable
                    Accessible.name: i18n("Expert mode")
                    onToggled: {
                        settingsWindow.settingsErrorText = "";
                        expertModeAnswer.track(appBackend.updateExpertMode(checked));
                    }
                }

                Controls.Label {
                    text: Texts.labelArgs("expert_mode_shows", [Texts.label("expert_mode_definition")])
                    opacity: 0.75
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 22
                }

                Kirigami.Separator {
                    Kirigami.FormData.isSection: true
                    Kirigami.FormData.label: i18n("Monitoring & Notifications")
                }

                Controls.SpinBox {
                    id: defaultOverdueSpinBox
                    objectName: "defaultOverdueSpinBox"
                    // The digits are centred in the whole box: Fusion makes the box lower than the
                    // padding of the style allows and would cut them.
                    topPadding: 0
                    bottomPadding: 0
                    Kirigami.FormData.label: i18n("Mark overdue after missed runs:")
                    from: 1
                    to: 99
                    value: appBackend.default_overdue_threshold
                    enabled: appBackend.daemon_usable
                    Accessible.name: i18n("Mark overdue after missed runs")
                    onValueModified: settingsWindow.saveSettingsFromUi()
                }

                Controls.Label {
                    text: i18n("A scheduled backup counts as overdue when this many scheduled runs in a row did not happen.")
                    opacity: 0.75
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 22
                }

                Controls.SpinBox {
                    id: manualOnlyHintSpinBox
                    objectName: "manualOnlyHintSpinBox"
                    topPadding: 0
                    bottomPadding: 0
                    Kirigami.FormData.label: i18n("Manual only: hint after days:")
                    from: 1
                    to: 365
                    value: appBackend.manual_only_hint_days
                    enabled: appBackend.daemon_usable
                    Accessible.name: i18n("Manual only: hint after days")
                    onValueModified: settingsWindow.saveSettingsFromUi()
                }

                Controls.Label {
                    text: i18n("A backup that only runs manually gets a hint on its card after this many days without a backup. It never counts as overdue.")
                    opacity: 0.75
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 22
                }

                Controls.ComboBox {
                    id: kitReminderCombo
                    objectName: "kitReminderCombo"
                    Kirigami.FormData.label: i18n("Recovery kit test reminder:")
                    enabled: appBackend.daemon_usable
                    Accessible.name: i18n("Recovery kit test reminder")
                    readonly property var intervals: [0, 6, 12]
                    model: [
                        i18n("Off"),
                        i18n("Every 6 months"),
                        i18n("Every 12 months")
                    ]
                    function syncFromBackend() {
                        var idx = intervals.indexOf(appBackend.recovery_kit_reminder_months);
                        currentIndex = idx >= 0 ? idx : 0;
                    }
                    Component.onCompleted: syncFromBackend()
                    Connections {
                        target: settingsWindow.appBackend
                        function onRecovery_kit_reminder_monthsChanged() {
                            if (!kitReminderAnswer.waiting) {
                                kitReminderCombo.syncFromBackend();
                            }
                        }
                    }
                    onActivated: function(index) {
                        settingsWindow.settingsErrorText = "";
                        var months = intervals[index];
                        kitReminderAnswer.track(appBackend.setRecoveryKitReminder(months));
                    }
                }

                Controls.Label {
                    text: i18n("Gently reminds you on Overview and the kit page to verify your recovery kit. Never blocks backups.")
                    opacity: 0.75
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 22
                }

                Controls.Switch {
                    id: notifErrorSwitch
                    objectName: "notifErrorSwitch"
                    Kirigami.FormData.label: i18n("Notify on:")
                    checked: appBackend.notif_on_error
                    enabled: appBackend.daemon_usable
                    text: i18n("Errors")
                    Accessible.name: text
                    Accessible.description: i18n("Notify on backup errors")
                    onToggled: settingsWindow.saveSettingsFromUi()
                }

                Controls.Switch {
                    id: notifWarningSwitch
                    objectName: "notifWarningSwitch"
                    checked: appBackend.notif_on_warning
                    enabled: appBackend.daemon_usable
                    text: i18n("Warnings")
                    Accessible.name: text
                    Accessible.description: i18n("Notify on warnings")
                    onToggled: settingsWindow.saveSettingsFromUi()
                }

                Controls.Switch {
                    id: notifOverdueSwitch
                    objectName: "notifOverdueSwitch"
                    checked: appBackend.notif_on_overdue
                    enabled: appBackend.daemon_usable
                    text: i18n("Overdue backups")
                    Accessible.name: text
                    Accessible.description: i18n("Notify when backup is overdue")
                    onToggled: settingsWindow.saveSettingsFromUi()
                }

                Controls.Switch {
                    id: notifMaintenanceSwitch
                    objectName: "notifMaintenanceSwitch"
                    checked: appBackend.notif_on_maintenance_failed
                    enabled: appBackend.daemon_usable
                    text: i18n("Failed maintenance")
                    Accessible.name: text
                    Accessible.description: i18n("Notify on maintenance failures")
                    onToggled: settingsWindow.saveSettingsFromUi()
                }

                Controls.Button {
                    objectName: "notificationSettingsButton"
                    text: i18n("Notifications in System Settings…")
                    enabled: settingsWindow.systemSettingsAvailable
                    Accessible.name: i18n("Notifications in System Settings")
                    Accessible.description: notificationSettingsHint.visible ? notificationSettingsHint.text : ""
                    onClicked: settingsWindow.openSystemSettings("kcm_notifications")
                }

                Controls.Label {
                    id: notificationSettingsHint
                    objectName: "notificationSettingsHint"
                    visible: !settingsWindow.systemSettingsAvailable
                    text: i18n("Kestic cannot open System Settings on this computer. Open System Settings yourself and search for ‘Notifications’.")
                    opacity: 0.75
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 22
                }

                Kirigami.Separator {
                    Kirigami.FormData.isSection: true
                    Kirigami.FormData.label: i18n("Background Service")
                }

                Controls.Label {
                    objectName: "backgroundServiceStatusLabel"
                    Kirigami.FormData.label: Texts.label("status_label")
                    text: appBackend.daemon_reachable
                        ? i18n("Running · starts when you log in")
                        : i18n("Not running")
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 22
                }

                Controls.Label {
                    objectName: "closeWindowExplanation"
                    text: i18n("Closing the window does not quit Kestic; backups keep running. To quit, use the Kestic icon in the system tray.")
                    opacity: 0.75
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 22
                }

                Controls.Button {
                    objectName: "autostartSettingsButton"
                    text: i18n("Autostart in System Settings…")
                    enabled: settingsWindow.systemSettingsAvailable
                    Accessible.name: i18n("Autostart in System Settings")
                    Accessible.description: autostartSettingsHint.visible ? autostartSettingsHint.text : ""
                    onClicked: settingsWindow.openSystemSettings("kcm_autostart")
                }

                Controls.Label {
                    id: autostartSettingsHint
                    objectName: "autostartSettingsHint"
                    visible: !settingsWindow.systemSettingsAvailable
                    text: i18n("Kestic cannot open System Settings on this computer. Open System Settings yourself and search for ‘Autostart’.")
                    opacity: 0.75
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 22
                }

                Kirigami.Separator {
                    Kirigami.FormData.isSection: true
                    Kirigami.FormData.label: i18n("restic")
                }

                Controls.Label {
                    objectName: "resticSourceLabel"
                    Kirigami.FormData.label: Texts.label("source_label")
                    text: appBackend.restic_source_text
                    textFormat: Text.PlainText
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 22
                }

                Controls.Label {
                    objectName: "resticVersionLabel"
                    Kirigami.FormData.label: i18n("Version:")
                    visible: appBackend.restic_version_text !== ""
                    text: appBackend.restic_version_text
                    textFormat: Text.PlainText
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 22
                }

                // A path of the file system: plain text, broken anywhere so a long one stays inside.
                Controls.Label {
                    objectName: "resticProgramLabel"
                    Kirigami.FormData.label: i18n("Program:")
                    visible: appBackend.restic_program_text !== ""
                    text: appBackend.restic_program_text
                    textFormat: Text.PlainText
                    wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 22
                }

                Controls.Label {
                    objectName: "resticAvailableLabel"
                    Kirigami.FormData.label: i18n("Available:")
                    visible: appBackend.restic_available_text !== ""
                    text: appBackend.restic_available_text
                    textFormat: Text.PlainText
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 22
                }

                // Why restic cannot be used, with the raw reason under «Details».
                ColumnLayout {
                    id: resticProblemPanel
                    spacing: Kirigami.Units.smallSpacing
                    visible: appBackend.restic_problem_text !== ""
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 22

                    property bool detailsExpanded: false

                    // The reason names the path the user entered: plain text, never markup.
                    RowLayout {
                        id: resticProblemRow
                        spacing: Kirigami.Units.smallSpacing
                        Layout.fillWidth: true

                        Kirigami.Icon {
                            id: resticProblemIcon
                            source: "dialog-error-symbolic"
                            implicitWidth: Kirigami.Units.iconSizes.smallMedium
                            implicitHeight: Kirigami.Units.iconSizes.smallMedium
                            Layout.alignment: Qt.AlignTop
                        }

                        Controls.Label {
                            objectName: "resticProblemMessage"
                            text: appBackend.restic_problem_text
                            textFormat: Text.PlainText
                            color: Kirigami.Theme.negativeTextColor
                            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                            Layout.fillWidth: true
                        }

                    }

                    // Below the message, so a long message keeps the width of the section.
                    Controls.Button {
                        objectName: "resticProblemDetailsButton"
                        visible: appBackend.restic_problem_detail !== ""
                        flat: true
                        icon.name: resticProblemPanel.detailsExpanded ? "go-up-symbolic" : "go-down-symbolic"
                        text: resticProblemPanel.detailsExpanded ? Texts.label("hide_details") : Texts.label("details")
                        Accessible.name: text
                        Layout.leftMargin: resticProblemIcon.width + resticProblemRow.spacing
                        onClicked: resticProblemPanel.detailsExpanded = !resticProblemPanel.detailsExpanded
                    }

                    // Raw text of the operating system: shown as plain text, never as markup.
                    Controls.Label {
                        objectName: "resticProblemDetail"
                        visible: resticProblemPanel.detailsExpanded && appBackend.restic_problem_detail !== ""
                        text: appBackend.restic_problem_detail
                        textFormat: Text.PlainText
                        font: Kirigami.Theme.fixedWidthFont
                        wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                        Layout.fillWidth: true
                        Layout.leftMargin: resticProblemIcon.width + resticProblemRow.spacing
                    }
                }

                Controls.Label {
                    objectName: "resticMinimumLabel"
                    visible: appBackend.restic_explain_minimum
                    textFormat: Text.PlainText
                    text: Texts.labelArgs("restic_explain_minimum", [appBackend.resticMinimumVersion()])
                    opacity: 0.75
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 22
                }

                Controls.Label {
                    objectName: "resticActionError"
                    visible: appBackend.restic_action_error !== ""
                    text: appBackend.restic_action_error
                    textFormat: Text.PlainText
                    color: Kirigami.Theme.negativeTextColor
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 22
                }

                RowLayout {
                    spacing: Kirigami.Units.smallSpacing

                    Controls.Button {
                        id: changeResticSourceButton
                        objectName: "changeResticSourceButton"
                        text: i18n("Change restic Source…")
                        Accessible.name: i18n("Change restic Source")
                        onClicked: {
                            settingsWindow.pendingProviderKind = appBackend.restic_provider_kind !== ""
                                ? appBackend.restic_provider_kind : "automatic";
                            settingsWindow.pendingCustomPath = appBackend.restic_provider_kind === "custom"
                                ? appBackend.restic_binary_path : "";
                            resticSourceDialog.open();
                        }
                    }

                    Controls.Button {
                        id: downloadResticButton
                        objectName: "downloadResticButton"
                        visible: appBackend.restic_offer_download
                        enabled: appBackend.restic_offer_enabled
                        icon.name: "download-symbolic"
                        text: Texts.label("download_restic")
                        Accessible.name: text
                        onClicked: appBackend.startResticInstall()
                    }

                    Controls.Button {
                        id: updateResticButton
                        objectName: "updateResticButton"
                        visible: appBackend.restic_offer_update
                        enabled: appBackend.restic_offer_enabled
                        icon.name: "system-software-update-symbolic"
                        text: i18n("Update Now")
                        Accessible.name: i18n("Update restic now")
                        onClicked: appBackend.startResticInstall()
                    }

                    Controls.ToolButton {
                        id: resticShowCommandButton
                        objectName: "resticShowCommandButton"
                        icon.name: "utilities-terminal-symbolic"
                        text: Texts.label("show_command")
                        display: Controls.AbstractButton.IconOnly
                        Accessible.name: text
                        WrappedToolTip {
                            visible: {
                                var hovered = resticShowCommandButton.hovered;
                                var focused = resticShowCommandButton.visualFocus;
                                return hovered || focused;
                            }
                            delay: Kirigami.Units.toolTipDelay
                            text: resticShowCommandButton.text
                        }
                        onClicked: {
                            settingsCommandDialog.cmdText = appBackend.getCommandText("version", "", "");
                            settingsCommandDialog.cmdTitle = "restic";
                            settingsCommandDialog.open();
                        }
                    }
                }

                // Progress, result or error of the last installation of the restic managed by Kestic.
                ColumnLayout {
                    id: resticInstallPanel
                    objectName: "resticInstallPanel"
                    spacing: Kirigami.Units.smallSpacing
                    Layout.fillWidth: true
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 22

                    readonly property string installState: appBackend.restic_install_state
                    readonly property bool running: installState === "running"
                    property bool detailsExpanded: false

                    visible: installState === "running" || installState === "done" || installState === "error"

                    onInstallStateChanged: detailsExpanded = false

                    Controls.Label {
                        objectName: "resticInstallPhaseLabel"
                        visible: resticInstallPanel.running
                        text: appBackend.restic_install_phase_text
                        textFormat: Text.PlainText
                        wrapMode: Text.WordWrap
                        Layout.fillWidth: true
                    }

                    RowLayout {
                        visible: resticInstallPanel.running
                        spacing: Kirigami.Units.smallSpacing
                        Layout.fillWidth: true

                        Controls.ProgressBar {
                            objectName: "resticInstallProgressBar"
                            Layout.minimumHeight: topInset + bottomInset + Math.round(Kirigami.Units.smallSpacing * 1.5)
                            from: 0
                            to: 1
                            indeterminate: appBackend.restic_install_progress < 0
                            value: Math.max(0, appBackend.restic_install_progress)
                            Accessible.role: Accessible.ProgressBar
                            Accessible.name: Texts.progressName(
                                appBackend.restic_install_phase_text,
                                appBackend.restic_install_phase_text,
                                indeterminate,
                                Math.round(value * 100),
                                Texts.label("loading"))
                            Layout.fillWidth: true
                        }

                        Controls.Button {
                            objectName: "cancelResticInstallButton"
                            icon.name: "process-stop-symbolic"
                            text: Texts.label("cancel")
                            enabled: appBackend.restic_install_cancellable
                            Accessible.name: text
                            onClicked: appBackend.cancelResticInstall()
                        }
                    }

                    // Raw text from the network or from gpgv: shown as plain text, never as markup.
                    Controls.Label {
                        objectName: "resticInstallErrorDetail"
                        visible: resticInstallPanel.installState === "error" && resticInstallPanel.detailsExpanded
                            && appBackend.restic_install_error_detail !== ""
                        text: appBackend.restic_install_error_detail
                        textFormat: Text.PlainText
                        font: Kirigami.Theme.fixedWidthFont
                        wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                        Layout.fillWidth: true
                    }
                }
            }
        }
    }
}
