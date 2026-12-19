// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Non-blocking informational banner offering in-place restic download in Welcome and Onboarding.
ColumnLayout {
    id: banner

    required property var appBackend
    property string bannerText: appBackend.onboarding_restic_message
    property string extraText: Texts.labelArgs("restic_explain_minimum", [appBackend.resticMinimumVersion()])
    property string inlineObjectName: "onboardingResticInlineMessage"
    property string downloadActionObjectName: "onboardingDownloadResticAction"

    Layout.fillWidth: true
    spacing: Kirigami.Units.smallSpacing
    visible: (!appBackend.restic_valid && appBackend.daemon_reachable)
        || appBackend.restic_install_state === "running"
        || appBackend.restic_install_state === "error"

    readonly property var hostWindow: Controls.ApplicationWindow.window

    Timer {
        interval: 250
        repeat: true
        running: banner.visible && banner.appBackend.restic_install_state === "running"
        onTriggered: banner.appBackend.pollResticInstall()
    }

    Kirigami.InlineMessage {
        objectName: banner.inlineObjectName
        Layout.fillWidth: true
        type: Kirigami.MessageType.Information
        visible: !banner.appBackend.restic_valid && banner.appBackend.daemon_reachable
        text: banner.extraText !== "" ? banner.bannerText + "\n" + banner.extraText : banner.bannerText
        actions: [
            Kirigami.Action {
                objectName: banner.downloadActionObjectName
                icon.name: "download-symbolic"
                text: Texts.label("download_restic")
                enabled: banner.appBackend.restic_offer_download && banner.appBackend.restic_offer_enabled
                onTriggered: banner.appBackend.startResticInstall()
            },
            Kirigami.Action {
                objectName: banner.inlineObjectName + "HelpAction"
                icon.name: "help-contents-symbolic"
                text: Texts.label("help")
                onTriggered: {
                    const fallback = banner.appBackend.openHelpForErrorKind("restic_unavailable");
                    if (fallback !== "" && banner.hostWindow && typeof banner.hostWindow.openHandbookUrlDialog === "function") {
                        banner.hostWindow.openHandbookUrlDialog(fallback);
                    }
                }
            }
        ]
    }

    ColumnLayout {
        objectName: "onboardingResticInstallProgress"
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing
        visible: banner.appBackend.restic_install_state === "running"
            || banner.appBackend.restic_install_state === "error"

        Controls.Label {
            visible: banner.appBackend.restic_install_state === "running"
            text: banner.appBackend.restic_install_phase_text
            textFormat: Text.PlainText
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }

        Controls.ProgressBar {
            objectName: "onboardingResticProgressBar"
            visible: banner.appBackend.restic_install_state === "running"
            Layout.fillWidth: true
            from: 0
            to: 1
            indeterminate: banner.appBackend.restic_install_progress < 0
            value: Math.max(0, banner.appBackend.restic_install_progress)
            Accessible.role: Accessible.ProgressBar
            Accessible.name: {
                var base = banner.appBackend.restic_install_phase_text;
                if (!indeterminate) {
                    var pct = Texts.percent(Math.round(value * 100));
                    return base !== "" ? base + " · " + pct : pct;
                }
                return base;
            }
        }

        Kirigami.InlineMessage {
            Layout.fillWidth: true
            type: Kirigami.MessageType.Error
            visible: banner.appBackend.restic_install_state === "error" && banner.appBackend.restic_install_error !== ""
            text: banner.appBackend.restic_install_error
        }
    }
}
