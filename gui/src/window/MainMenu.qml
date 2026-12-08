// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Static main menu behind the ☰ button: no New Backup…, no Add Destination…, no Quit Kestic…
// Its action carries Ctrl+Shift+, also while the menu is closed.
Controls.Menu {
    id: hamburgerMenu
    objectName: "hamburgerMenu"

    required property var rootWindow

    Controls.MenuItem {
        objectName: "configureKesticMenuItem"
        action: Kirigami.Action {
            icon.name: "configure-symbolic"
            text: i18n("Configure Kestic…")
            shortcut: "Ctrl+Shift+,"
            onTriggered: hamburgerMenu.rootWindow.openSettingsWindow()
        }
    }
    Controls.MenuItem {
        objectName: "aboutKesticMenuItem"
        action: Kirigami.Action {
            icon.name: "help-about-symbolic"
            text: Texts.label("about_kestic")
            onTriggered: hamburgerMenu.rootWindow.openAboutPage()
        }
    }
}
