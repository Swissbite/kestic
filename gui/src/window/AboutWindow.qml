// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// «About Kestic» as a dialog window of its own, like «Configure Kestic». Escape and [Close]
// close it; it stays alive for the next opening.
Kirigami.ApplicationWindow {
    id: aboutWindow
    objectName: "aboutWindow"
    title: Texts.label("about_kestic")
    flags: Qt.Dialog
    width: Math.round(Kirigami.Units.gridUnit * 34)
    height: Math.round(Kirigami.Units.gridUnit * 32)
    minimumWidth: Math.round(Kirigami.Units.gridUnit * 22)
    minimumHeight: Math.round(Kirigami.Units.gridUnit * 18)
    visible: false

    required property var appBackend

    onClosing: function(close) {
        close.accepted = false;
        visible = false;
    }

    function openWindow() {
        if (pageStack.depth === 0) {
            pageStack.push(aboutPageComponent.createObject(pageStack));
        }
        visible = true;
        if (Qt.platform.pluginName !== "offscreen") {
            raise();
        }
        requestActivate();
    }

    Shortcut {
        sequence: "Escape"
        enabled: !aboutHandbookUrlDialog.opened && !aboutHandbookUrlDialog.visible
        onActivated: aboutWindow.close()
    }

    property string handbookUrlText: ""

    function showToast(msg) {
        aboutWindow.showPassiveNotification(msg);
    }

    function openHandbookUrlDialog(url) {
        if (appBackend.hasOpenModalPopup() || aboutHandbookUrlDialog.opened) {
            appBackend.copyToClipboard(url);
            showToast(Texts.label("address_copied") + ": " + url);
            return;
        }
        handbookUrlText = url;
        aboutHandbookUrlDialog.open();
    }

    HandbookUrlDialog {
        id: aboutHandbookUrlDialog
        objectName: "aboutHandbookUrlDialog"
        textAreaObjectName: "aboutHandbookUrlTextArea"
        copyActionObjectName: "aboutHandbookUrlCopyAction"
        rootWindow: aboutWindow
        appBackend: aboutWindow.appBackend
        urlText: aboutWindow.handbookUrlText
    }

    header: Kirigami.InlineMessage {
        objectName: "buildsDifferMessage"
        position: Kirigami.InlineMessage.Position.Header
        type: Kirigami.MessageType.Information
        visible: BuildInfo.differsFromApp(aboutWindow.appBackend.daemon_version, aboutWindow.appBackend.daemon_build_commit)
        text: i18n("The background service runs another version. Close and reopen Kestic to load the new version.")
    }

    pageStack.globalToolBar.style: Kirigami.ApplicationHeaderStyle.None
    // Created on first opening, not with the window at startup: Kirigami fills the page's list
    // of libraries once, in the language its translations are loaded in at that moment.
    Component {
        id: aboutPageComponent
        MainAboutPage {
            appBackend: aboutWindow.appBackend
        }
    }

    footer: Controls.DialogButtonBox {
        Controls.Button {
            objectName: "aboutCloseButton"
            text: Texts.label("close")
            icon.name: "dialog-close-symbolic"
            Accessible.name: text
            Controls.DialogButtonBox.buttonRole: Controls.DialogButtonBox.RejectRole
        }
        onRejected: aboutWindow.close()
    }
}
