// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// The keys of the main window that act on the window as a whole: closing it, the navigation,
// «Back», «Rename…» and the search. Each key has one shortcut here that picks its target, so no
// key is claimed by two pages shown side by side. Also the tooltip of a focused icon-only button.
Item {
    id: keys

    required property var rootWindow
    required property var pageStack
    // Every page row of the window: the pages and the layer of the wizards.
    required property var pageRows
    // Every Kirigami window of the GUI: each has a Quit shortcut of its own for the whole
    // application.
    required property var kirigamiWindows
    required property var appBackend

    // The page that Ctrl+R / F5 refreshes: the focused page when it is RestoreSnapshotsPage or
    // RunDetailPage, else the frontmost shown page.
    function refreshTarget() {
        var focusPage = pageOf(rootWindow.activeFocusItem);
        if (focusPage && focusPage.visible && focusPage.enabled
            && (focusPage.objectName === "restoreSnapshotsPage" || focusPage.objectName === "runDetailPage")) {
            return focusPage;
        }
        var shown = shownPages();
        return shown.length > 0 ? shown[0] : null;
    }

    // The search field that Ctrl+F focuses: the one of the page with the focus, else the one of
    // the frontmost column that shows one; null without one.
    readonly property Item findTarget: rootWindow.inWizardLayer ? null : searchFieldTarget(rootWindow.activeFocusItem)

    // The page of the stack that holds `item`, or null.
    function pageOf(item) {
        for (var i = 0; i < pageStack.depth; ++i) {
            var page = pageStack.get(i);
            for (var p = item; p; p = p.parent) {
                if (p === page) return page;
            }
        }
        return null;
    }

    // The pages of the stack the window shows, frontmost first.
    function shownPages() {
        var pages = [];
        for (var i = pageStack.depth - 1; i >= 0; --i) {
            var page = pageStack.get(i);
            if (page && page.visible && page.enabled) pages.push(page);
        }
        return pages;
    }

    function usableSearchField(page) {
        var field = page ? page.findField : null;
        return field && field.visible && field.enabled ? field : null;
    }

    function searchFieldTarget(focusItem) {
        var own = usableSearchField(pageOf(focusItem));
        if (own) return own;
        for (const page of shownPages()) {
            var field = usableSearchField(page);
            if (field) return field;
        }
        return null;
    }

    // The backup that F2 renames, as { backupId, name }: the focused row of the backup list,
    // else the backup of the detail page with the focus, else that of the frontmost detail page.
    function renameTarget() {
        var focusItem = rootWindow.activeFocusItem;
        var page = pageOf(focusItem);
        if (page && page.objectName === "backupsListPage") {
            var list = page.primaryList;
            for (var p = focusItem; p; p = p.parent) {
                if (p === list && list.currentItem) {
                    return { backupId: list.currentItem.backupId, name: list.currentItem.name };
                }
            }
        }
        var details = shownPages().filter(function(pg) { return pg.objectName === "backupDetailPage" && pg.currentData; });
        if (page && details.indexOf(page) >= 0) {
            details = [page];
        }
        return details.length > 0 ? { backupId: details[0].backupId, name: details[0].currentData.name } : null;
    }

    // Ctrl+Q and Ctrl+W close the window like its ×; the background service keeps running.
    Shortcut {
        objectName: "closeWindowShortcut"
        sequences: ["Ctrl+Q", "Ctrl+W"]
        onActivated: keys.rootWindow.close()
    }

    // Alt+1 … Alt+5 select the entries of the navigation in the order the tab bar shows them.
    Instantiator {
        model: keys.rootWindow.navActions.length
        delegate: Shortcut {
            required property int index
            objectName: "navigationShortcut" + (index + 1)
            sequence: "Alt+" + (index + 1)
            enabled: !keys.rootWindow.inWizardLayer
            onActivated: keys.rootWindow.switchTab(keys.rootWindow.navActions[index].tabIndex)
        }
    }

    // Kirigami's own shortcuts for the same keys would make them ambiguous, so they are off: the
    // Quit shortcut of each window (Ctrl+Q on the desktop, for the whole application) and the Back
    // shortcut of each page row (Alt+Left on the desktop, which only scrolls to the column before).
    Component.onCompleted: {
        for (const win of kirigamiWindows) {
            win.quitAction.enabled = false;
        }
        for (const row of pageRows) {
            for (const obj of row.data) {
                if (String(obj).startsWith("QQuickShortcut") && obj.sequences.indexOf(StandardKey.Back) >= 0) {
                    obj.enabled = false;
                }
            }
        }
    }

    // Alt+Left does what «Back» in the breadcrumb does, only where «Back» is shown.
    Shortcut {
        objectName: "backShortcut"
        sequence: "Alt+Left"
        enabled: keys.rootWindow.canNavigateBackInBreadcrumb(keys.rootWindow.breadcrumbRevision)
        onActivated: keys.rootWindow.handleGlobalEscape()
    }

    Shortcut {
        objectName: "renameShortcut"
        sequence: "F2"
        enabled: !keys.rootWindow.inWizardLayer && keys.appBackend.daemon_usable
        onActivated: {
            var target = keys.renameTarget();
            if (target) keys.rootWindow.openRenameBackupDialog(target.backupId, target.name);
        }
    }

    // The key of the search, for the hint of the search fields.
    readonly property string findText: findShortcut.nativeText

    Shortcut {
        id: findShortcut
        objectName: "findShortcut"
        sequences: [StandardKey.Find]
        enabled: keys.findTarget !== null
        onActivated: {
            var field = keys.findTarget;
            field.forceActiveFocus(Qt.ShortcutFocusReason);
            field.selectAll();
        }
    }

    Shortcut {
        objectName: "refreshShortcut"
        sequences: ["Ctrl+R", "F5"]
        enabled: !keys.rootWindow.inWizardLayer
        onActivated: {
            if (keys.appBackend.hasOpenModalPopup() || keys.rootWindow.hasOpenModalDialog()) {
                return;
            }
            var page = keys.refreshTarget();
            if (page && page.objectName === "restoreSnapshotsPage") {
                page.refresh();
            } else if (page && page.objectName === "runDetailPage") {
                page.refreshDetail();
            } else {
                keys.appBackend.checkAvailability(true);
            }
        }
    }

    // An icon-only button shows its name as a tooltip also while it has the keyboard focus; the
    // pointer shows the button's own tooltip.
    WrappedToolTip {
        id: focusToolTip
        objectName: "keyboardFocusToolTip"
        readonly property Item focusedButton: keys.iconOnlyButton(keys.rootWindow.activeFocusItem)
        readonly property Item target: (focusedButton && focusedButton.hovered !== true) ? focusedButton : null
        parent: focusedButton ? focusedButton : keys
        visible: target !== null
        text: focusedButton ? focusedButton.Accessible.name : ""
        delay: Kirigami.Units.toolTipDelay
    }

    function iconOnlyButton(item) {
        if (!item || item.visualFocus !== true || item.hasOwnFocusToolTip === true
            || !item.icon || item.icon.name === "") {
            return null;
        }
        var iconOnly = item.display === Controls.AbstractButton.IconOnly || item.text === "";
        return iconOnly && item.Accessible.name !== "" ? item : null;
    }
}
