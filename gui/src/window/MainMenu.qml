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

    function isMenuPopupFocused() {
        if (hamburgerMenu.visible) {
            return false;
        }
        var p = rootWindow.activeFocusItem;
        for (var i = 0; i < 8 && p; ++i) {
            if (p.Accessible && (p.Accessible.role === Accessible.MenuItem
                    || p.Accessible.role === Accessible.PopupMenu)) {
                return true;
            }
            if (("" + p).indexOf("QQuickMenu") !== -1) {
                return true;
            }
            // The item of an open Menu popup (Qt names it after the popup type, Kirigami's ⋮
            // menu is an ActionsMenu); a menu item with the focus (the pointer rests on it) lies
            // below it.
            if (("" + p).indexOf("QQuickPopupItem") !== -1
                    && (p.objectName === "Menu" || p.objectName === "ActionsMenu")) {
                return true;
            }
            p = p.parent;
        }
        return false;
    }

    // Opens the main menu below `button`, right-aligned with it.
    function openMainMenu(button) {
        hamburgerMenu.popup(button, button.width - hamburgerMenu.width, button.height);
    }

    // Opens `menu` at `anchor` (a button, card or row): below it, or above it where the window
    // ends; at the top-right of its parent when no visible anchor item was passed.
    function popupMenuAt(menu, anchor) {
        if (!anchor || typeof anchor.mapToItem !== "function" || !anchor.visible) {
            var parentItem = menu.parent;
            if (parentItem) {
                menu.popup(parentItem, Math.max(0, parentItem.width - menu.width - Kirigami.Units.largeSpacing), 0);
            } else {
                menu.popup();
            }
        } else {
            var below = anchor.mapToItem(menu.parent, 0, anchor.height);
            menu.popup(below.x, below.y);
            // The open menu knows its height.
            if (anchor.mapToItem(null, 0, anchor.height).y + menu.height > rootWindow.height) {
                menu.y = anchor.mapToItem(menu.parent, 0, 0).y - menu.height;
            }
        }
        for (var i = 0; i < menu.count; ++i) {
            var item = menu.itemAt(i);
            if (item && item.visible && item.enabled) {
                menu.currentIndex = i;
                item.forceActiveFocus(Qt.TabFocusReason);
                break;
            }
        }
    }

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
        objectName: "handbookMenuItem"
        action: Kirigami.Action {
            icon.name: "help-contents-symbolic"
            text: Texts.label("handbook")
            onTriggered: hamburgerMenu.rootWindow.openHandbook()
        }
    }
    Controls.MenuItem {
        objectName: "exportDiagnosticsMenuItem"
        action: Kirigami.Action {
            objectName: "exportDiagnosticsAction"
            icon.name: "document-export-symbolic"
            text: i18n("Export Diagnostics…")
            onTriggered: hamburgerMenu.rootWindow.openDiagnosticExportDialog()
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
