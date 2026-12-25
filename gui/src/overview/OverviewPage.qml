// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

Kirigami.ScrollablePage {
    id: page
    objectName: "overviewPage"
    title: Texts.label("overview")

    required property var rootWindow
    required property var appBackend
    required property var backupsModel

    // Destinations without a recovery kit whose hint is not put off: id, name, reason.
    property var missingKits: []
    property string missingKitsJson: "[]"
    // Destinations with a due recovery kit test reminder not currently snoozed: id, name.
    property var kitTestReminders: []
    property string kitTestRemindersJson: "[]"

    // Takes a new list only when it changed, so progress ticks never rebuild the messages and a
    // focused button keeps its focus.
    function refreshMissingKits() {
        var json = appBackend.missingKits();
        if (json === missingKitsJson) {
            return;
        }
        missingKitsJson = json;
        missingKits = JSON.parse(json);
    }

    function refreshKitTestReminders() {
        var json = appBackend.kitTestReminders();
        if (json === kitTestRemindersJson) {
            return;
        }
        kitTestRemindersJson = json;
        kitTestReminders = JSON.parse(json);
    }

    function escapedMarkup(text) {
        return String(text).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
    }

    // The × of an InlineMessage, which hides the message without a signal of its own.
    function closeButtonOf(message) {
        var items = message.contentItem ? message.contentItem.children : [];
        for (var i = 0; i < items.length; ++i) {
            if (items[i].icon && items[i].icon.name === "dialog-close") {
                return items[i];
            }
        }
        return null;
    }

    function putOffKitHint(destId) {
        appBackend.putOffKitHint(destId);
        refreshMissingKits();
    }

    function putOffKitTestReminder(destId) {
        appBackend.putOffKitTestReminder(destId);
        refreshKitTestReminders();
    }

    function openKitPage(destId) {
        rootWindow.openDestinationDetailById(destId);
        var detail = rootWindow.pageStack.depth >= 2 ? rootWindow.pageStack.get(1) : null;
        if (detail && detail.objectName === "destinationDetailPage" && detail.destinationId === destId) {
            detail.openRecoveryKit();
        }
    }

    function openKitTest(destId) {
        rootWindow.openDestinationDetailById(destId);
        var detail = rootWindow.pageStack.depth >= 2 ? rootWindow.pageStack.get(1) : null;
        if (detail && detail.objectName === "destinationDetailPage" && detail.destinationId === destId) {
            detail.openRecoveryKitAndTest();
        }
    }

    // The destination whose backups of other computers the overview offers while this computer
    // has no backup of its own; asked once for each set of configured destinations, and asked
    // again on the next update while an answer without a find missed a destination.
    property string foundKey: ""
    property bool foundAsked: false
    property bool foundIncomplete: false
    property bool foundLoading: false
    property int foundRequest: -1
    property string foundDestId: ""
    property string foundHeading: ""
    readonly property bool withoutBackups: appBackend.has_config_file && appBackend.backups_count === 0
        && !appBackend.state_loading
    readonly property bool foundShown: withoutBackups && !foundLoading && foundDestId !== ""

    function refreshFound() {
        if (appBackend.state_loading) return;
        if (appBackend.backups_count > 0) {
            // Once a backup exists, a later return to none asks again.
            foundAsked = false;
            foundIncomplete = false;
            return;
        }
        var key = appBackend.destinationIdsKey();
        // Asking again keeps the overview as it is until a find shows.
        var retry = foundAsked && foundIncomplete && key === foundKey;
        if (foundAsked && key === foundKey && !retry) return;
        if (retry && foundRequest !== -1) return;
        rootWindow.forgetPendingCall(foundRequest);
        foundKey = key;
        foundAsked = true;
        foundIncomplete = false;
        foundDestId = "";
        foundHeading = "";
        if (key === "") {
            foundLoading = false;
            foundRequest = -1;
            return;
        }
        foundLoading = !retry;
        var request = appBackend.foundBackupsJson();
        foundRequest = request;
        rootWindow.afterDaemonCallFor(request, page, function(ok, result) {
            if (!page || request !== page.foundRequest) return;
            page.foundRequest = -1;
            page.foundLoading = false;
            var found = JSON.parse(result);
            // An answer for destinations that changed meanwhile is not shown.
            if (found.key !== page.foundKey) return;
            page.foundDestId = found.destinationId;
            page.foundHeading = found.heading;
            page.foundIncomplete = found.destinationId === "" && !found.complete;
        });
    }

    function openAdoptBackups(destId) {
        rootWindow.openDestinationDetailById(destId);
        var detail = rootWindow.pageStack.depth >= 2 ? rootWindow.pageStack.get(1) : null;
        if (detail && detail.objectName === "destinationDetailPage" && detail.destinationId === destId) {
            detail.openAdoptBackups();
        }
    }

    Component.onCompleted: {
        refreshMissingKits();
        refreshKitTestReminders();
        refreshFound();
    }

    Component.onDestruction: rootWindow.forgetPendingCall(foundRequest)

    Connections {
        target: page.appBackend
        function onModelsUpdated() {
            page.refreshMissingKits();
            page.refreshKitTestReminders();
            page.refreshFound();
        }
    }

    // The page shows its actions in its own bars (PageActionsBar.qml), not in Kirigami's.
    globalToolBarStyle: Kirigami.ApplicationHeaderStyle.None

    // Why «Back Up All Now» cannot start every backup stands beside the action, in the bar
    // that shows it.
    header: PageActionsBar {
        ownerPage: page
        narrow: page.rootWindow.narrowMode
        leadingShown: !narrow && backUpAllAction.visible && appBackend.back_up_all_hint !== ""

        Controls.Label {
            objectName: "backUpAllHintLabel"
            textFormat: Text.PlainText
            text: appBackend.back_up_all_hint
            horizontalAlignment: Text.AlignRight
            opacity: 0.8
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }
    }

    footer: PageActionsBar {
        ownerPage: page
        narrow: page.rootWindow.narrowMode
        atBottom: true
        leadingShown: narrow && backUpAllAction.visible && appBackend.back_up_all_hint !== ""

        Controls.Label {
            objectName: "backUpAllHintLabelNarrow"
            textFormat: Text.PlainText
            text: appBackend.back_up_all_hint
            opacity: 0.8
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }
    }

    actions: [
        Kirigami.Action {
            id: backUpAllAction
            objectName: "backUpAllAction"
            icon.name: "media-playback-start-symbolic"
            text: i18n("Back Up All Now")
            visible: appBackend.has_config_file && appBackend.backups_count > 0
            enabled: appBackend.blocking_kind === ""
            tooltip: appBackend.blocking_kind !== ""
                ? appBackend.blocking_message
                : (appBackend.back_up_all_hint !== "" ? appBackend.back_up_all_hint : i18n("Start all available backups"))
            onTriggered: appBackend.startAllBackups()
        },
        Kirigami.Action {
            id: pauseSchedulesAction
            objectName: "pauseSchedulesAction"
            // Resuming the schedules looks different from «Back Up All Now».
            icon.name: appBackend.global_paused ? "chronometer-start-symbolic" : "state-pause-symbolic"
            // Pausing opens a menu of durations, so the button carries ▾.
            text: appBackend.global_paused ? Texts.label("resume_schedules") : Texts.label("pause_schedules") + "\u00a0▾"
            visible: appBackend.has_config_file && appBackend.backups_count > 0
            enabled: appBackend.daemon_usable
            tooltip: appBackend.global_paused ? appBackend.global_paused_line : i18n("Temporarily pause scheduled backups")
            onTriggered: function(source) {
                if (appBackend.global_paused) {
                    appBackend.resumeGlobal();
                } else {
                    rootWindow.popupMenuAt(globalPauseMenu, source);
                }
            }
        },
        Kirigami.Action {
            id: overviewCheckConnectionAction
            objectName: "overviewCheckConnectionAction"
            icon.name: "view-refresh-symbolic"
            text: Texts.label("check_connection")
            visible: appBackend.has_config_file && appBackend.has_unreachable_destination
            enabled: appBackend.daemon_usable
            tooltip: Texts.label("check_connection")
            onTriggered: appBackend.checkAvailability(true)
        }
    ]

    Controls.Menu {
        id: globalPauseMenu
        objectName: "globalPauseMenu"

        Controls.MenuItem {
            objectName: "pauseGlobal1hItem"
            text: Texts.label("pause_one_hour")
            Accessible.name: text
            onTriggered: appBackend.pauseGlobal("1h")
        }
        Controls.MenuItem {
            objectName: "pauseGlobal3hItem"
            text: Texts.label("pause_three_hours")
            Accessible.name: text
            onTriggered: appBackend.pauseGlobal("3h")
        }
        Controls.MenuItem {
            objectName: "pauseGlobalTomorrowItem"
            text: Texts.label("pause_until_tomorrow")
            Accessible.name: text
            onTriggered: appBackend.pauseGlobal("tomorrow")
        }
        Controls.MenuItem {
            objectName: "pauseGlobalIndefiniteItem"
            text: Texts.label("pause_until_resume")
            Accessible.name: text
            onTriggered: appBackend.pauseGlobal("indefinite")
        }
    }

    ColumnLayout {
        width: parent.width
        spacing: Kirigami.Units.largeSpacing

        // The first state of the daemon is still on its way, or the daemon is still starting.
        Kirigami.LoadingPlaceholder {
            objectName: "stateLoadingPlaceholder"
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.gridUnit * 4
            visible: appBackend.state_loading
            text: appBackend.blocking_kind === "daemon_starting" ? appBackend.blocking_message : Texts.label("loading")
        }

        // The destinations are asked for backups of other computers.
        Kirigami.LoadingPlaceholder {
            objectName: "foundBackupsLoading"
            Layout.fillWidth: true
            Layout.topMargin: Kirigami.Units.gridUnit * 4
            visible: page.withoutBackups && page.foundLoading
            text: Texts.label("loading")
        }

        // A destination holds backups of other computers, and this computer has none.
        ColumnLayout {
            objectName: "foundBackupsView"
            visible: page.foundShown
            Layout.fillWidth: true
            Layout.topMargin: rootWindow.narrowMode ? Kirigami.Units.smallSpacing : Kirigami.Units.gridUnit * 2
            spacing: rootWindow.narrowMode ? Kirigami.Units.mediumSpacing : Kirigami.Units.largeSpacing

            Kirigami.Icon {
                source: "kestic"
                fallback: "kestic-symbolic"
                Layout.alignment: Qt.AlignHCenter
                Layout.preferredWidth: rootWindow.narrowMode ? 72 : 96
                Layout.preferredHeight: rootWindow.narrowMode ? 72 : 96
            }

            Kirigami.Heading {
                objectName: "foundBackupsHeading"
                level: 1
                text: page.foundHeading
                textFormat: Text.PlainText
                wrapMode: Text.WordWrap
                horizontalAlignment: Text.AlignHCenter
                Layout.alignment: Qt.AlignHCenter
                Layout.fillWidth: true
            }

            Controls.Button {
                objectName: "foundRestoreButton"
                text: i18n("Restore Files")
                icon.name: "document-revert-symbolic"
                highlighted: true
                Accessible.name: text
                Layout.alignment: Qt.AlignHCenter
                onClicked: rootWindow.switchTab(4)
            }

            Controls.Button {
                objectName: "foundAdoptButton"
                text: i18n("Take Backups Over…")
                icon.name: "document-import-symbolic"
                enabled: appBackend.blocking_kind === ""
                    && !(rootWindow.findDestinationData(page.foundDestId) && rootWindow.findDestinationData(page.foundDestId).readOnly)
                Accessible.name: Texts.label("take_backups_over")
                Layout.alignment: Qt.AlignHCenter
                onClicked: page.openAdoptBackups(page.foundDestId)
            }
        }

        // Welcome view when no config exists
        ColumnLayout {
            id: welcomeView
            objectName: "welcomeView"
            // While the state loads, nothing is known about a configuration yet.
            visible: (!appBackend.has_config_file || appBackend.backups_count === 0)
                && !appBackend.state_loading && !page.foundShown && !(page.withoutBackups && page.foundLoading)
            Layout.fillWidth: true
            Layout.topMargin: rootWindow.narrowMode ? Kirigami.Units.smallSpacing : Kirigami.Units.gridUnit * 2
            spacing: rootWindow.narrowMode ? Kirigami.Units.mediumSpacing : Kirigami.Units.largeSpacing

            Kirigami.Icon {
                source: "kestic"
                fallback: "kestic-symbolic"
                Layout.alignment: Qt.AlignHCenter
                Layout.preferredWidth: rootWindow.narrowMode ? 72 : 96
                Layout.preferredHeight: rootWindow.narrowMode ? 72 : 96
            }

            Kirigami.Heading {
                level: 1
                text: i18n("Welcome to Kestic")
                horizontalAlignment: Text.AlignHCenter
                Layout.alignment: Qt.AlignHCenter
                Layout.fillWidth: true
            }

            Controls.Label {
                text: i18n("Kestic encrypts your files and backs them up regularly to a drive, a server, or the cloud.")
                wrapMode: Text.WordWrap
                horizontalAlignment: Text.AlignHCenter
                Layout.alignment: Qt.AlignHCenter
                Layout.maximumWidth: Kirigami.Units.gridUnit * 28
                Layout.fillWidth: true
            }

            OnboardingResticBanner {
                id: welcomeResticBanner
                appBackend: page.appBackend
                inlineObjectName: "welcomeResticInfoBanner"
                downloadActionObjectName: "welcomeDownloadResticAction"
                bannerText: Texts.label("welcome_restic_needed")
                extraText: ""
                Layout.maximumWidth: Kirigami.Units.gridUnit * 32
                Layout.alignment: Qt.AlignHCenter
            }

            Controls.Button {
                id: setupFirstBackupButton
                objectName: "setupFirstBackupButton"
                text: Texts.label("set_up_first_backup_ellipsis")
                icon.name: "list-add-symbolic"
                highlighted: true
                enabled: appBackend.daemon_usable
                Accessible.name: Texts.label("set_up_first_backup")
                Layout.alignment: Qt.AlignHCenter
                onClicked: rootWindow.openNewBackupWizard(true)
            }

            Controls.ToolButton {
                id: connectExistingButton
                objectName: "connectExistingButton"
                text: i18n("Connect Existing Backup…")
                enabled: appBackend.daemon_reachable && appBackend.blocking_kind === ""
                Accessible.name: i18n("Connect Existing Backup")
                Layout.alignment: Qt.AlignHCenter
                onClicked: rootWindow.openConnectDestinationWizard("auto")
            }

            Controls.Label {
                objectName: "connectExistingDisabledReason"
                visible: !connectExistingButton.enabled && appBackend.blocking_kind !== ""
                text: appBackend.blocking_kind === "restic_unavailable"
                    ? Texts.label("welcome_restic_needed")
                    : appBackend.blocking_message
                textFormat: Text.PlainText
                opacity: 0.75
                wrapMode: Text.WordWrap
                horizontalAlignment: Text.AlignHCenter
                Layout.alignment: Qt.AlignHCenter
                Layout.maximumWidth: Kirigami.Units.gridUnit * 28
                Layout.fillWidth: true
            }
        }

        // Populated overview
        ColumnLayout {
            id: overviewContent
            objectName: "overviewContent"
            visible: appBackend.has_config_file && appBackend.backups_count > 0
            Layout.fillWidth: true
            spacing: Kirigami.Units.largeSpacing

            LiteralMessage {
                objectName: "overviewLastActionErrorBanner"
                Layout.fillWidth: true
                type: Kirigami.MessageType.Error
                visible: appBackend.last_action_error !== ""
                plainText: appBackend.last_action_error
            }

            LiteralMessage {
                id: startAllSkippedBanner
                objectName: "startAllSkippedBanner"
                Layout.fillWidth: true
                type: Kirigami.MessageType.Information
                visible: appBackend.start_all_skipped_message !== ""
                showCloseButton: true
                plainText: appBackend.start_all_skipped_message
                onVisibleChanged: if (!visible && appBackend.start_all_skipped_message !== "") appBackend.dismissStartAllSkipped()
            }

            // One warning per destination without a recovery kit; «Later» and × put it off.
            Repeater {
                objectName: "kitHintRepeater"
                model: page.missingKits

                // Built synchronously: at most a few inline banners, avoiding teardown races.
                delegate: Loader {
                    id: kitHintLoader
                    required property var modelData
                    Layout.fillWidth: true
                    sourceComponent: Kirigami.InlineMessage {
                        id: kitHint
                        readonly property var modelData: kitHintLoader.modelData
                        objectName: "kitHint"
                        type: Kirigami.MessageType.Warning
                        visible: true
                        showCloseButton: true
                        // Rich text, so an escaped name shows as typed. The line break keeps the actions
                        // below the text at every width: with them beside a single line, a narrowing
                        // window flips the message between both layouts in a binding loop.
                        // qml-token-allow: V-06 uses page.escapedMarkup() for all interpolated values with intentional <br> breaks
                        text: page.escapedMarkup(i18n("For the destination ‘%1’ there is no recovery kit.", modelData.name))
                            + "<br>" + page.escapedMarkup(i18n("Without the kit, the data cannot be read if the password is lost."))
                            + (modelData.reason !== "" ? "<br>" + page.escapedMarkup(modelData.reason) : "")
                        actions: [
                            Kirigami.Action {
                                objectName: "kitHintCreateAction"
                                icon.name: "dialog-password-symbolic"
                                text: Texts.label("create_kit_ellipsis")
                                enabled: kitHint.modelData.reason === ""
                                tooltip: kitHint.modelData.reason
                                onTriggered: page.openKitPage(kitHint.modelData.id)
                            },
                            Kirigami.Action {
                                objectName: "kitHintLaterAction"
                                text: Texts.label("later")
                                onTriggered: page.putOffKitHint(kitHint.modelData.id)
                            }
                        ]
                        // × puts the hint off like «Later»; only its click does, so a rebuilt or
                        // hidden message never starts the seven days.
                        Component.onCompleted: {
                            var close = page.closeButtonOf(kitHint);
                            if (close) {
                                close.clicked.connect(function() { page.putOffKitHint(kitHint.modelData.id); });
                            }
                        }
                    }
                }
            }

            // Gentle optional reminder per destination whose recovery kit test is due.
            Repeater {
                objectName: "kitTestReminderRepeater"
                model: page.kitTestReminders

                delegate: Loader {
                    id: kitTestReminderLoader
                    required property var modelData
                    Layout.fillWidth: true
                    sourceComponent: LiteralMessage {
                        id: kitTestReminderBanner
                        readonly property var modelData: kitTestReminderLoader.modelData
                        objectName: "kitTestReminder"
                        type: Kirigami.MessageType.Information
                        visible: true
                        showCloseButton: true
                        plainText: i18n("Still have your recovery kit for ‘%1’ handy? Test it now.", modelData.name)
                        actions: [
                            Kirigami.Action {
                                objectName: "kitTestReminderOpenAction"
                                icon.name: "checkmark-symbolic"
                                text: Texts.label("test_recovery_kit_ellipsis")
                                enabled: appBackend.daemon_usable
                                onTriggered: page.openKitTest(kitTestReminderBanner.modelData.id)
                            },
                            Kirigami.Action {
                                objectName: "kitTestReminderLaterAction"
                                text: Texts.label("later")
                                onTriggered: page.putOffKitTestReminder(kitTestReminderBanner.modelData.id)
                            }
                        ]
                        // Only clicking × starts the 30-day snooze, never a view rebuild.
                        Component.onCompleted: {
                            var close = page.closeButtonOf(kitTestReminderBanner);
                            if (close) {
                                close.clicked.connect(function() {
                                    page.putOffKitTestReminder(kitTestReminderBanner.modelData.id);
                                });
                            }
                        }
                    }
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.largeSpacing

                Kirigami.Icon {
                    source: appBackend.overall_icon !== "" ? appBackend.overall_icon : "state-ok"
                    color: rootWindow.iconColorFor(appBackend.overall_color_kind, page.Kirigami.Theme)
                    Layout.preferredWidth: Kirigami.Units.iconSizes.large
                    Layout.preferredHeight: Kirigami.Units.iconSizes.large
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing

                    Kirigami.Heading {
                        id: overallHeadlineLabel
                        objectName: "overallHeadlineLabel"
                        level: 1
                        text: appBackend.overall_headline
                        textFormat: Text.PlainText
                        wrapMode: Text.WordWrap
                        Layout.fillWidth: true
                    }

                    Controls.Label {
                        visible: appBackend.overall_subtitle !== ""
                        text: appBackend.overall_subtitle
                        textFormat: Text.PlainText
                        color: Kirigami.Theme.textColor
                        opacity: 0.8
                        wrapMode: Text.WordWrap
                        Layout.fillWidth: true
                    }
                }
            }

            Kirigami.CardsLayout {
                objectName: "overviewCardsLayout"
                minimumColumnWidth: Kirigami.Units.gridUnit * 16
                maximumColumns: rootWindow.narrowMode ? 1 : 2
                uniformCellWidths: true
                Layout.fillWidth: true

                // Not a list: the backup cards, a card grid; each card is a Tab stop of its own.
                Repeater {
                    model: backupsModel

                    delegate: Kirigami.Card {
                        id: card
                        objectName: "overviewBackupCard"
                        required property string backupId
                        required property string name
                        required property string sourcePath
                        required property string sourceKind
                        required property string destinationId
                        required property string destinationName
                        required property string statusText
                        required property string statusIcon
                        required property string statusColorKind
                        required property string availabilityReason
                        required property bool available
                        required property bool destinationAvailable
                        required property bool destinationIsRemovable
                        required property bool destinationBusy
                        required property bool lastRunOk
                        required property bool hasError
                        required property bool isRunning
                        required property string activeRunId
                        required property double activePercent
                        required property string activeProgressText
                        required property bool activeScanning
                        required property string errorAction
                        required property string nextScheduledAtText
                        required property string nextScheduledAtTooltip
                        required property string statusTooltip
                        required property string pendingReasonsText
                        // Keyboard focus opens one tooltip: the next backup's, else the status line's.
                        readonly property bool focusShowsNext: !isRunning && nextScheduledAtText !== ""
                            && nextScheduledAtTooltip !== ""

                        // Without banner and actions: Kirigami's empty banner has a negative height
                        // and pulled the content onto the top border, its empty action bar added
                        // space below.
                        header: null
                        footer: null
                        showClickFeedback: true
                        activeFocusOnTab: true
                        Accessible.name: card.name
                        Accessible.description: card.statusText
                        onClicked: rootWindow.openBackupDetailById(backupId)
                        Keys.onSpacePressed: function(event) {
                            event.accepted = true;
                            rootWindow.openBackupDetailById(card.backupId);
                        }
                        // The context menu of the card is its ⋮ menu, opened at the card.
                        Keys.onPressed: function(event) {
                            if (event.key === Qt.Key_Menu
                                    || (event.key === Qt.Key_F10 && (event.modifiers & Qt.ShiftModifier))) {
                                event.accepted = true;
                                rootWindow.popupMenuAt(cardMenu, card);
                            }
                        }

                        FocusRing {
                            target: card
                        }

                        contentItem: ColumnLayout {
                            spacing: Kirigami.Units.smallSpacing

                            RowLayout {
                                Layout.fillWidth: true
                                spacing: Kirigami.Units.smallSpacing

                                Kirigami.Icon {
                                    source: card.sourceKind === "drive" ? "drive-harddisk" : "folder"
                                    Layout.preferredWidth: Kirigami.Units.iconSizes.medium
                                    Layout.preferredHeight: Kirigami.Units.iconSizes.medium
                                }

                                ColumnLayout {
                                    Layout.fillWidth: true
                                    spacing: Kirigami.Units.smallSpacing / 2

                                    Kirigami.Heading {
                                        level: 4
                                        text: card.name
                                        textFormat: Text.PlainText
                                        wrapMode: Text.WordWrap
                                        Layout.fillWidth: true
                                    }

                                    Controls.Label {
                                        objectName: "overviewBackupCardSubtitle"
                                        text: i18n("%1 → %2", card.sourcePath, card.destinationName)
                                        textFormat: Text.PlainText
                                        opacity: 0.75
                                        elide: Text.ElideMiddle
                                        Layout.fillWidth: true
                                    }
                                }
                            }

                            RowLayout {
                                id: cardStatusRow
                                Layout.fillWidth: true
                                spacing: Kirigami.Units.smallSpacing

                                Kirigami.Icon {
                                    source: card.statusIcon
                                    color: rootWindow.iconColorFor(card.statusColorKind, page.Kirigami.Theme)
                                    Layout.preferredWidth: Kirigami.Units.iconSizes.small
                                    Layout.preferredHeight: Kirigami.Units.iconSizes.small
                                }

                                Controls.Label {
                                    objectName: "cardStatusLabel"
                                    text: card.statusText
                                    textFormat: Text.PlainText
                                    color: Kirigami.Theme.textColor
                                    wrapMode: Text.WordWrap
                                    Layout.fillWidth: true
                                    HoverHandler {
                                        id: cardStatusHover
                                    }
                                    // The exact time behind «2 hours ago».
                                    WrappedToolTip {
                                        text: card.statusTooltip
                                        visible: {
                                            var hovered = cardStatusHover.hovered;
                                            var focused = card.visualFocus && !card.focusShowsNext;
                                            return (hovered || focused) && card.statusTooltip !== "";
                                        }
                                        delay: Kirigami.Units.toolTipDelay
                                    }
                                }
                            }

                            // The further reasons why the backup waits, below the first one in
                            // the status line.
                            Controls.Label {
                                objectName: "cardMorePendingReasonsLabel"
                                readonly property string reasons: card.pendingReasonsText.split("\n")
                                    .filter(function(line) { return line !== "" && line !== card.statusText; })
                                    .join("\n")
                                visible: !card.isRunning && reasons !== ""
                                text: reasons
                                textFormat: Text.PlainText
                                opacity: 0.8
                                wrapMode: Text.WordWrap
                                Layout.fillWidth: true
                            }

                            // Why «Back Up Now» is disabled, unless the status line or the reasons
                            // to wait say so already.
                            Controls.Label {
                                objectName: "cardBackUpNowReasonLabel"
                                visible: !card.isRunning && !card.available && card.availabilityReason !== ""
                                    && card.statusIcon !== "drive-removable-media"
                                    && (card.statusText + "\n" + card.pendingReasonsText).toLowerCase()
                                        .indexOf(card.availabilityReason.toLowerCase()) < 0
                                text: card.availabilityReason
                                textFormat: Text.PlainText
                                opacity: 0.8
                                wrapMode: Text.WordWrap
                                Layout.fillWidth: true
                            }

                            Controls.Label {
                                objectName: "cardNextScheduledLabel"
                                visible: !card.isRunning && card.nextScheduledAtText !== ""
                                textFormat: Text.PlainText
                                text: card.nextScheduledAtText
                                opacity: 0.7
                                wrapMode: Text.WordWrap
                                Layout.fillWidth: true
                                HoverHandler {
                                    id: cardNextHover
                                }
                                // The exact date behind «tomorrow 12:00».
                                WrappedToolTip {
                                    text: card.nextScheduledAtTooltip
                                    visible: {
                                        var hovered = cardNextHover.hovered;
                                        var focused = card.visualFocus;
                                        return (hovered || focused) && card.focusShowsNext
                                            && card.nextScheduledAtTooltip !== "";
                                    }
                                    delay: Kirigami.Units.toolTipDelay
                                }
                            }

                            Controls.ProgressBar {
                                // Fusion leaves the bar 0 px high and draws nothing; 6 px is the bar of Breeze.
                                Layout.minimumHeight: topInset + bottomInset + Math.round(Kirigami.Units.smallSpacing * 1.5)
                                objectName: "backupCardProgressBar"
                                visible: card.isRunning
                                from: 0
                                to: 100
                                indeterminate: card.activeScanning
                                value: card.activePercent
                                Layout.fillWidth: true
                                Accessible.role: Accessible.ProgressBar
                                Accessible.name: {
                                    var base = card.activeProgressText !== "" ? card.activeProgressText : card.statusText;
                                    return Texts.progressName(base, base, indeterminate, Math.round(value), Texts.label("loading"));
                                }
                            }

                            Controls.Label {
                                objectName: "cardActiveProgressLabel"
                                visible: card.isRunning && card.activeProgressText !== ""
                                text: card.activeProgressText
                                textFormat: Text.PlainText
                                opacity: 0.8
                                wrapMode: Text.WordWrap
                                Layout.fillWidth: true
                            }

                            // A card stretched to a taller neighbour keeps its rows together and
                            // its buttons at the bottom.
                            Item {
                                Layout.fillHeight: true
                            }

                            RowLayout {
                                Layout.fillWidth: true
                                spacing: Kirigami.Units.smallSpacing

                                Flow {
                                    id: cardActionsFlow
                                    Layout.fillWidth: true
                                    Layout.minimumWidth: 0
                                    spacing: Kirigami.Units.smallSpacing

                                    Controls.Button {
                                        objectName: "overviewBackUpNowButton"
                                        width: Math.min(implicitWidth, cardActionsFlow.width)
                                        visible: !card.isRunning && !(card.hasError && card.errorAction === "update_stored_password")
                                        icon.name: "media-playback-start-symbolic"
                                        text: Texts.label("back_up_now")
                                        enabled: card.available && appBackend.blocking_kind === ""
                                        Accessible.name: i18n("Back Up Now: %1", card.name)
                                        Accessible.description: enabled ? "" : (appBackend.blocking_kind !== ""
                                            ? appBackend.blocking_message
                                            : card.availabilityReason)
                                        onClicked: appBackend.startBackup(card.backupId)
                                    }

                                    Controls.Button {
                                        objectName: "overviewUpdatePasswordButton"
                                        width: Math.min(implicitWidth, cardActionsFlow.width)
                                        visible: !card.isRunning && card.hasError && card.errorAction === "update_stored_password"
                                        icon.name: "dialog-password-symbolic"
                                        text: appBackend.recoveryActionLabel("update_stored_password")
                                        enabled: appBackend.blocking_kind === ""
                                        Accessible.name: i18n("Update Saved Password for %1", card.name)
                                        onClicked: rootWindow.openUpdatePasswordDialog(card.destinationId, card.destinationName)
                                    }

                                    Controls.Button {
                                        objectName: "overviewCheckConnectionButton"
                                        width: Math.min(implicitWidth, cardActionsFlow.width)
                                        visible: !card.isRunning && !card.destinationAvailable
                                            && !(card.hasError && card.errorAction === "update_stored_password")
                                        icon.name: "view-refresh-symbolic"
                                        text: Texts.label("check_connection")
                                        enabled: appBackend.daemon_usable
                                        Accessible.name: i18n("Check Connection: %1", card.name)
                                        Accessible.description: card.destinationName
                                        onClicked: appBackend.checkAvailability(true)
                                    }

                                    Controls.Button {
                                        objectName: "overviewSafelyRemoveButton"
                                        width: Math.min(implicitWidth, cardActionsFlow.width)
                                        visible: !card.isRunning && card.destinationIsRemovable && card.destinationAvailable && card.lastRunOk
                                        icon.name: "media-eject-symbolic"
                                        text: Texts.label("safely_remove")
                                        enabled: !card.destinationBusy && appBackend.daemon_usable
                                        Accessible.name: i18n("Safely Remove: %1", card.name)
                                        onClicked: appBackend.ejectDestination(card.destinationId)
                                    }

                                    Controls.Button {
                                        width: Math.min(implicitWidth, cardActionsFlow.width)
                                        visible: card.isRunning
                                        enabled: appBackend.daemon_usable
                                        icon.name: "process-stop-symbolic"
                                        text: Texts.label("cancel")
                                        Accessible.name: i18n("Cancel backup %1", card.name)
                                        onClicked: appBackend.cancelRun(card.activeRunId)
                                    }
                                }

                                Controls.ToolButton {
                                    id: cardMenuButton
                                    Layout.alignment: Qt.AlignBottom
                                    objectName: "overviewCardMenuButton"
                                    icon.name: "overflow-menu-symbolic"
                                    text: i18n("More actions for %1", card.name)
                                    display: Controls.AbstractButton.IconOnly
                                    Accessible.name: text
                                    Accessible.role: Accessible.ButtonMenu
                                    onClicked: rootWindow.popupMenuAt(cardMenu, cardMenuButton)

                                    WrappedToolTip {
                                        id: cardMenuTip
                                        visible: cardMenuButton.hovered && !cardMenu.visible
                                        delay: Kirigami.Units.toolTipDelay
                                        text: cardMenuButton.text
                                    }

                                    Controls.Menu {
                                        id: cardMenu
                                        objectName: "overviewCardMenu"
                                        Controls.MenuItem {
                                            objectName: "overviewCardBackUpMenuItem"
                                            text: (card.hasError && card.errorAction === "update_stored_password")
                                                ? Texts.label("back_up_now_anyway")
                                                : Texts.label("back_up_now")
                                            enabled: card.available && !card.isRunning && appBackend.blocking_kind === ""
                                            onTriggered: appBackend.startBackup(card.backupId)
                                        }
                                        Controls.MenuItem {
                                            objectName: "overviewCardSafelyRemoveMenuItem"
                                            visible: card.destinationIsRemovable && card.destinationAvailable
                                            height: visible ? implicitHeight : 0
                                            enabled: !card.isRunning && !card.destinationBusy && appBackend.daemon_usable
                                            text: Texts.label("safely_remove")
                                            onTriggered: appBackend.ejectDestination(card.destinationId)
                                        }
                                        Controls.MenuItem {
                                            text: Texts.label("show_command")
                                            onTriggered: rootWindow.openShowCommandDialog(
                                                appBackend.getBackupTransparentCommand(card.backupId),
                                                card.name
                                            )
                                        }
                                        Controls.MenuItem {
                                            text: Texts.label("rename_ellipsis")
                                            enabled: appBackend.daemon_usable
                                            onTriggered: rootWindow.openRenameBackupDialog(card.backupId, card.name)
                                        }
                                        Controls.MenuItem {
                                            text: Texts.label("remove_from_kestic_ellipsis")
                                            enabled: appBackend.daemon_usable
                                            onTriggered: rootWindow.openRemoveBackupDialog(card.backupId, card.name)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
