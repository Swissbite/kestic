// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import net.daester.kestic 1.0

// Activates the focused button-like control on Return without hijacking text editors, menus,
// or combo boxes.
QtObject {
    function canActivate(item) {
        if (!item) return false;
        if (item.hasOwnProperty("textDocument") || item.hasOwnProperty("acceptableInput")
                || item.hasOwnProperty("popup") || item.hasOwnProperty("highlightedIndex")
                || item.hasOwnProperty("subMenu")) {
            return false;
        }
        if (item.Accessible && (item.Accessible.role === Accessible.MenuItem
                || item.Accessible.role === Accessible.ComboBox
                || item.Accessible.role === Accessible.EditableText)) {
            return false;
        }
        return typeof item.animateClick === "function"
            || (typeof item.clicked === "function" && (typeof item.down !== "undefined" || typeof item.showClickFeedback !== "undefined"));
    }

    function activate(item) {
        if (!canActivate(item)) return;
        if (item.checkable && typeof item.animateClick === "function") {
            item.animateClick();
            if (item && item.visible && item.enabled) {
                item.forceActiveFocus(Qt.TabFocusReason);
            }
        } else if (item.action) {
            // Emitting `clicked` would not trigger the button's action.
            item.action.trigger(item);
        } else if (typeof item.clicked === "function") {
            item.clicked();
        } else if (typeof item.animateClick === "function") {
            item.animateClick();
        }
    }
}
