// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

ColumnLayout {
    id: headerArea
    spacing: 0

    required property var rootWindow
    required property var appBackend
    required property var pageStackRef
    // The restore dialog's model; it follows the restore it started.
    required property var restoreModel

    function focusMainMenuButton() {
        mainMenuButton.forceActiveFocus();
    }

    // Priority order: Daemon unreachable -> Secret store locked -> restic unavailable
    LiteralMessage {
        id: blockingStatusBanner
        objectName: "blockingStatusBanner"
        Layout.fillWidth: true
        position: Kirigami.InlineMessage.Position.Header
        type: headerArea.appBackend.blocking_kind === "secret_store_locked"
            ? Kirigami.MessageType.Warning
            : headerArea.appBackend.blocking_kind === "daemon_starting"
                ? Kirigami.MessageType.Information
                : Kirigami.MessageType.Error
        visible: headerArea.appBackend.blocking_kind !== ""
            && !(headerArea.appBackend.blocking_kind === "restic_unavailable"
                 && (!headerArea.appBackend.has_config_file || headerArea.appBackend.backups_count === 0))
        plainText: headerArea.appBackend.blocking_message

        actions: [
            Kirigami.Action {
                id: retryDaemonAction
                objectName: "retryDaemonAction"
                visible: headerArea.appBackend.blocking_kind === "daemon_unreachable"
                icon.name: "view-refresh-symbolic"
                text: i18n("Start Background Service")
                onTriggered: headerArea.appBackend.retryStartDaemon()
            },
            Kirigami.Action {
                id: unlockSecretStoreAction
                objectName: "unlockSecretStoreAction"
                visible: headerArea.appBackend.blocking_kind === "secret_store_locked"
                icon.name: "dialog-password-symbolic"
                text: Texts.label("unlock_ellipsis")
                onTriggered: headerArea.appBackend.unlockSecretStore()
            },
            Kirigami.Action {
                visible: headerArea.appBackend.blocking_kind === "secret_store_locked"
                icon.name: "view-refresh-symbolic"
                text: Texts.label("retry")
                onTriggered: headerArea.appBackend.checkAvailability(true)
            },
            Kirigami.Action {
                id: downloadResticAction
                objectName: "downloadResticAction"
                visible: headerArea.appBackend.blocking_kind === "restic_unavailable"
                icon.name: "download-symbolic"
                text: i18n("Download restic…")
                enabled: headerArea.appBackend.restic_offer_download && headerArea.appBackend.restic_offer_enabled
                onTriggered: headerArea.rootWindow.showResticDownload()
            },
            Kirigami.Action {
                id: openResticSettingsAction
                objectName: "openResticSettingsAction"
                visible: headerArea.appBackend.blocking_kind === "restic_unavailable"
                icon.name: "configure-symbolic"
                text: Texts.label("settings")
                onTriggered: headerArea.rootWindow.openSettingsWindow()
            },
            Kirigami.Action {
                id: blockingHelpAction
                objectName: "blockingHelpAction"
                visible: headerArea.appBackend.blocking_kind === "secret_store_locked"
                    || headerArea.appBackend.blocking_kind === "restic_unavailable"
                icon.name: "help-contents-symbolic"
                text: Texts.label("help")
                onTriggered: headerArea.rootWindow.openHelpForErrorKind(headerArea.appBackend.blocking_kind)
            }
        ]
    }

    Timer {
        interval: 1000
        repeat: true
        running: headerArea.restoreModel.run_state === "running"
        onTriggered: headerArea.restoreModel.pollRun()
    }

    // A restore is a run: while it runs, with progress text and «Cancel»; at the end its result,
    // with «Open Folder» after a successful one.
    LiteralMessage {
        id: restoreRunBanner
        objectName: "restoreRunBanner"
        Layout.fillWidth: true
        position: Kirigami.InlineMessage.Position.Header
        type: {
            switch (headerArea.restoreModel.run_state) {
            case "ok": return Kirigami.MessageType.Positive;
            case "warning": return Kirigami.MessageType.Warning;
            case "error": return Kirigami.MessageType.Error;
            default: return Kirigami.MessageType.Information;
            }
        }
        // Information keeps Kirigami's emblem; the running and cancelled restore show the icons
        // of their state, which exist in Breeze and Breeze Dark.
        icon.name: {
            switch (headerArea.restoreModel.run_state) {
            case "running": return "document-revert-symbolic";
            case "cancelled": return "process-stop";
            case "interrupted": return "state-offline";
            default: return "";
            }
        }
        visible: headerArea.restoreModel.run_state !== ""
        showCloseButton: headerArea.restoreModel.run_state !== "running"
        plainText: headerArea.restoreModel.run_text
        // Room for the progress bar under the text while the restore runs.
        bottomPadding: restoreRunProgress.visible
            ? restoreRunProgress.height + Kirigami.Units.smallSpacing * 2
            : Kirigami.Units.smallSpacing

        Controls.ProgressBar {
            id: restoreRunProgress
            objectName: "restoreRunProgress"
            visible: headerArea.restoreModel.run_state === "running"
            anchors {
                left: parent.left
                right: parent.right
                bottom: parent.bottom
                leftMargin: Kirigami.Units.largeSpacing
                rightMargin: Kirigami.Units.largeSpacing
                bottomMargin: Kirigami.Units.smallSpacing
            }
            // Fusion leaves the bar 0 px high and draws nothing; 6 px is the bar of Breeze.
            height: topInset + bottomInset + Math.round(Kirigami.Units.smallSpacing * 1.5)
            from: 0
            to: 100
            indeterminate: headerArea.restoreModel.run_percent < 0
            value: Math.max(0, headerArea.restoreModel.run_percent)
            Accessible.name: headerArea.restoreModel.run_text
        }
        // The close button hides the message by setting `visible`, which ends the binding above;
        // it is bound again, so the next restore shows its message.
        onVisibleChanged: {
            if (!visible && headerArea.restoreModel.run_state !== "") {
                headerArea.restoreModel.dismissRun();
                visible = Qt.binding(function() { return headerArea.restoreModel.run_state !== ""; });
            }
        }
        actions: [
            Kirigami.Action {
                objectName: "restoreRunCancelAction"
                visible: headerArea.restoreModel.run_state === "running"
                icon.name: "dialog-cancel-symbolic"
                text: Texts.label("cancel")
                onTriggered: headerArea.restoreModel.cancelRun()
            },
            Kirigami.Action {
                objectName: "restoreRunOpenFolderAction"
                visible: headerArea.restoreModel.run_state === "ok"
                icon.name: "document-open-folder-symbolic"
                text: Texts.label("open_folder")
                onTriggered: Qt.openUrlExternally("file://"
                    + headerArea.restoreModel.run_target.split("/").map(encodeURIComponent).join("/"))
            }
        ]
    }

    ActiveMountBanner {
        Layout.fillWidth: true
        appBackend: headerArea.appBackend
        rootWindow: headerArea.rootWindow
    }

    LiteralMessage {
        id: manualRunBlockedBanner
        objectName: "manualRunBlockedBanner"
        Layout.fillWidth: true
        position: Kirigami.InlineMessage.Position.Header
        type: Kirigami.MessageType.Warning
        visible: headerArea.appBackend.manual_run_blocked_message !== ""
        showCloseButton: true
        plainText: headerArea.appBackend.manual_run_blocked_message
        onVisibleChanged: if (!visible && headerArea.appBackend.manual_run_blocked_message !== "") headerArea.appBackend.dismissManualRunBlocked()
    }

    LiteralMessage {
        id: globalPauseBanner
        objectName: "globalPauseBanner"
        Layout.fillWidth: true
        position: Kirigami.InlineMessage.Position.Header
        type: Kirigami.MessageType.Information
        visible: headerArea.appBackend.global_paused
        plainText: headerArea.appBackend.global_paused_line
        actions: [
            Kirigami.Action {
                objectName: "globalPauseResumeAction"
                icon.name: "media-playback-start-symbolic"
                text: Texts.label("resume")
                onTriggered: headerArea.appBackend.resumeGlobal()
            }
        ]
    }

    // Narrow, ☰ moves into the breadcrumb row once there is one, so the window keeps one row
    // above the page.
    readonly property bool menuInBreadcrumb: rootWindow.narrowMode && breadcrumbToolBar.visible

    // Tabs (wide layout only) and, at the right end, the ☰ button of the main menu.
    RowLayout {
        id: topRow
        Layout.fillWidth: true
        spacing: 0
        visible: !headerArea.rootWindow.inWizardLayer && !headerArea.menuInBreadcrumb

        Kirigami.NavigationTabBar {
            id: topNavBar
            objectName: "topNavBar"
            Layout.fillWidth: true
            visible: !headerArea.rootWindow.narrowMode
            height: visible ? implicitHeight : 0
            maximumContentWidth: visibleActions.length * Kirigami.Units.gridUnit * 9
            position: Controls.ToolBar.Header
            actions: headerArea.rootWindow.navActions
            delegate: Kirigami.NavigationTabButton {
                id: topNavTab
                required property Controls.Action modelData
                parent: topNavBar.contentItem
                action: modelData
                onActionChanged: action.checkable = true
                Layout.minimumWidth: topNavBar.buttonWidth
                Layout.maximumWidth: topNavBar.buttonWidth
                Layout.fillHeight: true
                // The emblem says it in colour; a screen reader says it in words.
                Accessible.description: topTabEmblem.visible ? Texts.label("needs_attention") : ""

                Kirigami.Icon {
                    id: topTabEmblem
                    objectName: "topTabEmblem"
                    // The tab's own icon: the first item of its content.
                    readonly property Item tabIcon: topNavTab.contentItem && topNavTab.contentItem.children.length > 0 ? topNavTab.contentItem.children[0] : null
                    source: "emblem-important-symbolic"
                    visible: (modelData.objectName === "backupsTabAction" && headerArea.appBackend.backups_have_attention)
                          || (modelData.objectName === "destinationsTabAction" && headerArea.appBackend.destinations_have_attention)
                    color: Kirigami.Theme.negativeTextColor
                    width: Kirigami.Units.iconSizes.small
                    height: Kirigami.Units.iconSizes.small
                    // On the top right corner of the tab's icon, so it reads as part of the icon.
                    x: tabIcon ? topNavTab.contentItem.x + tabIcon.x + tabIcon.width - width / 2 : topNavTab.width - width
                    y: tabIcon ? Math.max(0, topNavTab.contentItem.y + tabIcon.y - height / 2) : 0
                }
            }
        }

        Controls.ToolBar {
            id: mainMenuBar
            Layout.fillWidth: !topNavBar.visible
            Layout.fillHeight: true
            position: Controls.ToolBar.Header

            RowLayout {
                id: mainMenuRow
                anchors.fill: parent

                Item {
                    Layout.fillWidth: true
                }

                Controls.ToolButton {
                    id: mainMenuButton
                    parent: headerArea.menuInBreadcrumb ? narrowMenuSlot : mainMenuRow
                    objectName: "mainMenuButton"
                    icon.name: "application-menu-symbolic"
                    text: i18n("Main Menu")
                    display: Controls.AbstractButton.IconOnly
                    down: pressed || headerArea.rootWindow.mainMenuOpen
                    Accessible.name: text
                    Accessible.role: Accessible.ButtonMenu
                    Controls.ToolTip.text: text
                    Controls.ToolTip.visible: hovered && !headerArea.rootWindow.mainMenuOpen
                    Controls.ToolTip.delay: Kirigami.Units.toolTipDelay
                    onClicked: headerArea.rootWindow.openMainMenu(mainMenuButton)

                    FocusRing {
                        target: mainMenuButton
                        z: 0
                    }
                }
            }
        }
    }

    readonly property bool showingRestorePlaceholder: headerArea.pageStackRef.depth === 2
        && headerArea.pageStackRef.lastItem !== null
        && headerArea.pageStackRef.lastItem.objectName === "restorePlaceholderPage"

    Controls.ToolBar {
        id: breadcrumbToolBar
        objectName: "breadcrumbToolBar"
        Layout.fillWidth: true
        visible: !headerArea.rootWindow.inWizardLayer && headerArea.rootWindow.breadcrumbRevision >= 0
            && headerArea.pageStackRef.depth > 1 && !headerArea.showingRestorePlaceholder
        height: visible ? implicitHeight : 0
        position: Controls.ToolBar.Header

        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: Kirigami.Units.smallSpacing
            anchors.rightMargin: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.smallSpacing

            // The crumbs; a trail wider than the row is cut at the right, ☰ beside it stays.
            RowLayout {
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                clip: true
                spacing: Kirigami.Units.smallSpacing

                Controls.ToolButton {
                    id: breadcrumbBackButton
                    objectName: "breadcrumbBackButton"
                    visible: headerArea.rootWindow.canNavigateBackInBreadcrumb(headerArea.rootWindow.breadcrumbRevision)
                    enabled: visible
                    activeFocusOnTab: visible
                    icon.name: "go-previous-symbolic"
                    text: Texts.label("back")
                    display: Controls.AbstractButton.TextBesideIcon
                    Accessible.name: Texts.label("back")
                    onClicked: headerArea.rootWindow.handleGlobalEscape()

                    FocusRing {
                        target: breadcrumbBackButton
                        z: 0
                    }
                }

                Controls.ToolSeparator {
                    visible: breadcrumbBackButton.visible
                }

                // Not a list: the breadcrumb, a row of buttons.
                Repeater {
                    model: headerArea.rootWindow.breadcrumbRevision >= 0 ? headerArea.pageStackRef.depth : 0

                    delegate: RowLayout {
                        id: crumbDelegate
                        required property int index
                        spacing: Kirigami.Units.smallSpacing

                        readonly property Item pageItem: (headerArea.rootWindow.breadcrumbRevision >= 0 && index >= 0 && index < headerArea.pageStackRef.depth)
                            ? headerArea.pageStackRef.get(index)
                            : null
                        readonly property string crumbTitle: (pageItem && pageItem.title !== "")
                            ? pageItem.title
                            : headerArea.rootWindow.defaultTitleForDepth(index, headerArea.rootWindow.breadcrumbRevision)
                        readonly property bool isCurrentCrumb: headerArea.rootWindow.breadcrumbRevision >= 0 && index === headerArea.pageStackRef.depth - 1

                        // Only the current crumb may become narrower than its text (it elides then).
                        Layout.fillWidth: isCurrentCrumb

                        Kirigami.Icon {
                            visible: crumbDelegate.index > 0
                            source: "go-next-symbolic"
                            Layout.preferredWidth: Kirigami.Units.iconSizes.small
                            Layout.preferredHeight: Kirigami.Units.iconSizes.small
                            opacity: 0.65
                        }

                        Controls.ToolButton {
                            id: crumbButton
                            objectName: "breadcrumbButton_" + crumbDelegate.index
                            visible: !crumbDelegate.isCurrentCrumb
                            enabled: visible
                            activeFocusOnTab: visible
                            flat: true
                            // A long name ends in «…», so the crumb of the page shown keeps its
                            // room; the whole name is in the tooltip and the accessible name.
                            text: crumbTitleText.elidedText
                            // The tab of the same name is a different control; this one goes back.
                            Accessible.name: i18n("Back to %1", crumbDelegate.crumbTitle)
                            onClicked: headerArea.rootWindow.navigateToBreadcrumbIndex(crumbDelegate.index)

                            Controls.ToolTip {
                                id: crumbTip
                                visible: (crumbButton.hovered || crumbButton.visualFocus) && crumbTitleText.elidedText !== crumbDelegate.crumbTitle
                                delay: Kirigami.Units.toolTipDelay
                                text: crumbDelegate.crumbTitle
                                contentItem: Item {
                                    implicitWidth: crumbTipLabel.width
                                    implicitHeight: crumbTipLabel.implicitHeight

                                    TextMetrics {
                                        id: crumbTipMetrics
                                        font: Kirigami.Theme.defaultFont
                                        text: crumbTip.text
                                    }

                                    Controls.Label {
                                        id: crumbTipLabel
                                        width: Math.min(Kirigami.Units.gridUnit * 14, Math.ceil(Math.max(crumbTipMetrics.advanceWidth, crumbTipMetrics.boundingRect.width)))
                                        text: crumbTip.text
                                        textFormat: Text.PlainText
                                        wrapMode: Text.Wrap
                                        font: Kirigami.Theme.defaultFont
                                        color: Kirigami.Theme.textColor
                                        Kirigami.Theme.colorSet: crumbTip.Kirigami.Theme.colorSet
                                    }
                                }
                            }

                            TextMetrics {
                                id: crumbTitleText
                                font: crumbButton.font
                                text: crumbDelegate.crumbTitle
                                elide: Text.ElideRight
                                elideWidth: Kirigami.Units.gridUnit * (headerArea.rootWindow.narrowMode ? 6 : 16)
                            }

                            FocusRing {
                                target: crumbButton
                                z: 0
                            }
                        }

                        Controls.Label {
                            id: currentCrumbLabel
                            objectName: "breadcrumbCurrentLabel"
                            visible: crumbDelegate.isCurrentCrumb
                            text: crumbDelegate.crumbTitle
                            textFormat: Text.PlainText
                            font.bold: true
                            // Elides only when the bar is too narrow for the whole trail. The width of
                            // the whole text comes from TextMetrics: the label's implicit width
                            // shrinks with the elided text.
                            elide: Text.ElideRight
                            leftPadding: Kirigami.Units.smallSpacing
                            rightPadding: Kirigami.Units.smallSpacing
                            readonly property real fullWidth: Math.ceil(Math.max(currentCrumbText.advanceWidth, currentCrumbText.boundingRect.width)) + leftPadding + rightPadding
                            Layout.fillWidth: true
                            Layout.minimumWidth: Math.min(fullWidth, Kirigami.Units.gridUnit * 2)
                            Layout.preferredWidth: fullWidth
                            Layout.maximumWidth: fullWidth

                            TextMetrics {
                                id: currentCrumbText
                                font: currentCrumbLabel.font
                                text: currentCrumbLabel.text
                            }
                        }
                    }
                }

                Item {
                    Layout.fillWidth: true
                }
            }

            // Holds ☰ in the narrow window, apart from the crumbs that change with the pages.
            RowLayout {
                id: narrowMenuSlot
                spacing: 0
            }
        }
    }
}
