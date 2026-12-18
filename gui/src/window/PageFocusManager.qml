// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import net.daester.kestic 1.0

QtObject {
    id: manager

    required property var rootWindow
    required property var pageStack

    property Item savedFocusDepth1: null
    property Item savedFocusDepth2: null
    property Item savedFocusDepth3: null
    property Item pendingRestoreFocusItem: null
    property Item nextTriggerItem: null
    property int breadcrumbRevision: 0
    // The controls that already carry the status of their page as description.
    property var describedItems: []
    property bool instantTransitionActive: false

    // Suppresses Kirigami ColumnView's slide/cross-fade animation during cross-tab jumps so
    // intermediate root pages never bleed through the target detail page in narrow mode.
    property Binding instantScrollDurationBinding: Binding {
        target: manager.pageStack ? manager.pageStack.columnView : null
        property: "scrollDuration"
        value: 0
        when: manager.instantTransitionActive
        restoreMode: Binding.RestoreBindingOrValue
    }

    function clearInstantTransition() {
        instantTransitionActive = false;
    }

    property Timer focusRestoreTimer: Timer {
        interval: 35
        repeat: true
        property int remainingTicks: 0
        property Item targetItem: null
        property Item targetPage: null
        // The page's primary list takes the focus, on its highlighted row, once the list has
        // created that row.
        property bool preferSelection: false
        onTriggered: {
            manager.updatePageStackViewportAndFocusability();
            if (preferSelection && targetPage) {
                // Once the focus is in the list, its row stays: the user may have moved on.
                var list = manager.focusInPrimaryList(targetPage)
                    ? targetPage.primaryList
                    : manager.selectPrimaryList(targetPage);
                if (list) {
                    targetItem = list;
                    preferSelection = false;
                }
            }
            if (!targetItem && targetPage) {
                targetItem = manager.firstFocusFor(targetPage, remainingTicks > 1);
            }
            if (!targetItem || !targetItem.visible || !targetItem.enabled) {
                remainingTicks -= 1;
                if (remainingTicks <= 0) stop();
                return;
            }
            var cur = manager.rootWindow.activeFocusItem;
            if (cur && cur !== targetItem && cur !== targetPage
                    && (manager.isInteractiveTabLeaf(cur) || manager.isRowOfTabStopList(cur))) {
                // Only override cur if cur is the default PageRow/Kirigami auto-forwarded first child of targetPage
                // when we are explicitly restoring a saved trigger item (such as editExcludesRow after pop).
                var curFirstInPage = targetPage ? manager.firstFocusFor(targetPage) : null;
                if (cur !== curFirstInPage) {
                    stop();
                    return;
                }
            }
            if (targetPage) {
                for (var i = 0; i < manager.pageStack.depth; ++i) {
                    if (manager.pageStack.get(i) === targetPage) {
                        if (manager.pageStack.currentIndex !== i) {
                            manager.pageStack.currentIndex = i;
                        }
                        break;
                    }
                }
            }
            manager.updatePageStackViewportAndFocusability();
            targetItem.forceActiveFocus(Qt.TabFocusReason);
            remainingTicks -= 1;
            if (remainingTicks <= 0) {
                stop();
            }
        }
    }

    // Whichever way a control gets the focus (Tab, Shift+Tab, a shortcut or a call), it is
    // scrolled into the visible part of the flickables around it.
    property Connections focusInViewConnection: Connections {
        target: manager.rootWindow
        function onActiveFocusItemChanged() { Qt.callLater(manager.keepFocusInView); }
    }

    // Scrolls each flickable around the control with the focus just so far that the control is
    // in view; a control taller than the view only so far that part of it shows. Lists and grids
    // keep their own rows in view, so the flickable of a list is passed over.
    function keepFocusInView() {
        var item = rootWindow.activeFocusItem;
        if (!item || !item.visible) return;
        for (var p = item.parent; p; p = p.parent) {
            if (!(p instanceof Flickable) || p instanceof ListView || p instanceof GridView) continue;
            if (p.contentHeight <= p.height) continue;
            var top = item.mapToItem(p.contentItem, 0, 0).y;
            var bottom = top + item.height;
            var y = p.contentY;
            if (item.height <= p.height) {
                if (bottom > y + p.height) y = bottom - p.height;
                if (top < y) y = top;
            } else if (bottom <= y) {
                y = bottom - p.height;
            } else if (top >= y + p.height) {
                y = top;
            }
            var minY = p.originY - p.topMargin;
            var maxY = Math.max(minY, p.originY + p.contentHeight + p.bottomMargin - p.height);
            p.contentY = Math.max(minY, Math.min(maxY, y));
        }
    }

    function clearSavedFocus() {
        savedFocusDepth1 = null;
        savedFocusDepth2 = null;
        savedFocusDepth3 = null;
        pendingRestoreFocusItem = null;
        nextTriggerItem = null;
    }

    function saveFocusForDepth(depth, item) {
        if (depth === 1) savedFocusDepth1 = item;
        else if (depth === 2) savedFocusDepth2 = item;
        else savedFocusDepth3 = item;
    }

    function takeSavedFocusForDepth(depth) {
        var it = null;
        if (depth === 1) { it = savedFocusDepth1; savedFocusDepth1 = null; }
        else if (depth === 2) { it = savedFocusDepth2; savedFocusDepth2 = null; }
        else { it = savedFocusDepth3; savedFocusDepth3 = null; }
        return it;
    }

    function isItemInsidePage(item, pageObjectName) {
        for (var p = item; p; p = p.parent) {
            if (p.objectName === pageObjectName) {
                return true;
            }
        }
        return false;
    }

    function updatePageStackViewportAndFocusability() {
        if (!pageStack || !rootWindow) return;
        var d = pageStack.depth;
        var minVisibleIdx = rootWindow.narrowMode ? Math.max(0, d - 1) : Math.max(0, d - 2);
        for (var i = 0; i < d; ++i) {
            var pg = pageStack.get(i);
            if (pg) {
                pg.enabled = (i >= minVisibleIdx);
            }
        }
        if ((!rootWindow.narrowMode || (instantTransitionActive && pageStack.currentIndex === d - 1))
                && pageStack.columnView && d > 0) {
            var firstVis = pageStack.get(minVisibleIdx);
            if (firstVis && (minVisibleIdx === 0 || firstVis.x > 0)
                    && pageStack.columnView.contentX !== firstVis.x) {
                pageStack.columnView.contentX = firstVis.x;
            }
        }
        breadcrumbRevision += 1;
    }

    function canNavigateBackInBreadcrumb(rev) {
        if (!pageStack || !rootWindow || rev < 0 || rootWindow.inWizardLayer) return false;
        if (rootWindow.narrowMode) return pageStack.depth > 1;
        if (rootWindow.isListDetailTab(rootWindow.activeTab)) {
            return pageStack.depth > 2;
        }
        return pageStack.depth > 1;
    }

    function defaultTitleForDepth(idx, rev) {
        if (rev >= 0 && idx === 0) {
            switch (rootWindow.activeTab) {
            case 0: return Texts.label("overview");
            case 1: return Texts.label("backups");
            case 2: return Texts.label("destinations");
            case 3: return Texts.label("history");
            case 4: return Texts.label("snapshots");
            default: return Texts.label("overview");
            }
        }
        return "";
    }

    // Whether the keyboard focus is in the primary list of `listPage`.
    function focusInPrimaryList(listPage) {
        var list = listPage ? listPage.primaryList : null;
        for (var item = rootWindow.activeFocusItem; item && list; item = item.parent) {
            if (item === list) return true;
        }
        return false;
    }

    // The primary list of `listPage` with its highlighted row made the current row, once; null
    // while the list has not created that row. Later ticks focus the list, not a row: the list
    // passes the focus to its current row, so a row the user moved to with the arrow keys keeps
    // it.
    function selectPrimaryList(listPage) {
        var list = listPage ? listPage.primaryList : null;
        return list && selectPrimaryListRow(listPage) ? list : null;
    }

    // The highlighted row of the primary list of `listPage`, made the list's current row; null
    // without one.
    function selectPrimaryListRow(listPage) {
        var list = listPage ? listPage.primaryList : null;
        if (!list) return null;
        for (var i = 0; i < list.count; ++i) {
            var item = list.itemAtIndex(i);
            if (item && item.highlighted) {
                list.currentIndex = i;
                return item;
            }
        }
        return null;
    }

    function focusPrimaryListSelection() {
        if (pageStack.depth <= 0) return;
        var listPage = pageStack.get(0);
        if (!listPage) return;
        var item = selectPrimaryListRow(listPage);
        if (item) {
            focusItemInPageStack(item);
            return;
        }
        focusPageContent(listPage);
    }

    function clearObjectNamesRecursive(rootObj) {
        if (!rootObj) return;
        var visited = new Set();
        var stack = [rootObj];
        while (stack.length > 0) {
            var obj = stack.pop();
            if (!obj || visited.has(obj)) continue;
            visited.add(obj);
            if (typeof obj.objectName === "string" && obj.objectName !== "") {
                obj.objectName = "";
            }
            if (obj.contentItem && obj.contentItem !== obj && !visited.has(obj.contentItem)) {
                stack.push(obj.contentItem);
            }
            if (obj.actions) {
                for (var a = 0; a < obj.actions.length; ++a) {
                    var act = obj.actions[a];
                    if (act && !visited.has(act)) stack.push(act);
                }
            }
            if (obj.children) {
                for (var i = 0; i < obj.children.length; ++i) {
                    var ch = obj.children[i];
                    if (ch && !visited.has(ch)) stack.push(ch);
                }
            }
            if (obj.resources) {
                for (var j = 0; j < obj.resources.length; ++j) {
                    var res = obj.resources[j];
                    if (res && !visited.has(res)) stack.push(res);
                }
            }
            if (obj.data) {
                for (var k = 0; k < obj.data.length; ++k) {
                    var dt = obj.data[k];
                    if (dt && !visited.has(dt)) stack.push(dt);
                }
            }
        }
    }

    function removeTopPageFromStack() {
        if (pageStack.depth <= 0) return;
        var removed = pageStack.removePage(pageStack.depth - 1);
        if (removed) {
            clearObjectNamesRecursive(removed);
            removed.visible = false;
            removed.enabled = false;
        }
    }

    function navigateToBreadcrumbIndex(targetIdx) {
        if (targetIdx < 0 || targetIdx >= pageStack.depth) return;
        if (targetIdx === pageStack.depth - 1) {
            focusPageContent(pageStack.get(targetIdx));
            return;
        }
        // A dirty editor below the top page would be closed silently by the removal below.
        var dirtyBelowTop = rootWindow.dirtyPageFrom(targetIdx + 1);
        var cur = pageStack.depth > 0 ? pageStack.get(pageStack.depth - 1) : null;
        if (dirtyBelowTop && dirtyBelowTop !== cur
                && rootWindow.guardDirtyNavigation(function() { navigateToBreadcrumbIndex(targetIdx); })) {
            return;
        }
        if (cur && typeof cur.backRequested === "function") {
            var backEvent = { accepted: false };
            cur.backRequested(backEvent);
            if (backEvent.accepted) {
                return;
            }
        }
        if (!rootWindow.narrowMode && targetIdx === 0 && (rootWindow.isListDetailTab(rootWindow.activeTab))) {
            while (pageStack.depth > 2) {
                removeTopPageFromStack();
            }
            clearInstantTransition();
            updatePageStackViewportAndFocusability();
            Qt.callLater(function() {
                updatePageStackViewportAndFocusability();
                focusPrimaryListSelection();
            });
            return;
        }
        var desiredDepth = targetIdx + 1;
        var restoreItem = takeSavedFocusForDepth(desiredDepth);
        pendingRestoreFocusItem = restoreItem;
        while (pageStack.depth > desiredDepth) {
            removeTopPageFromStack();
        }
        clearInstantTransition();
        if (pageStack.depth > 0) {
            pageStack.currentIndex = pageStack.depth - 1;
        }
        updatePageStackViewportAndFocusability();
        Qt.callLater(function() {
            updatePageStackViewportAndFocusability();
            if (restoreItem && restoreItem.visible && restoreItem.enabled) {
                focusItemInPageStack(restoreItem);
            } else if (pageStack.depth > 0) {
                focusPageContent(pageStack.get(pageStack.depth - 1));
            }
        });
    }

    function isInteractiveTabLeaf(item) {
        if (!item || !item.visible || !item.enabled || !item.activeFocusOnTab) return false;
        // Kirigami.ScrollablePage's internal ScrollView has a flickable child and is a container, not an interactive leaf control.
        if (typeof item.flickable !== "undefined" && item.flickable !== null && typeof item.text === "undefined") {
            return false;
        }
        return true;
    }

    // Whether `item` lies in a list that is one Tab stop (KeyboardList): the list is the Tab
    // stop, its current row holds the focus, so the row counts like a focused control.
    function isRowOfTabStopList(item) {
        for (var p = item ? item.parent : null; p; p = p.parent) {
            if (p.activeFocusOnTab && typeof p.keyNavigationEnabled === "boolean") {
                return p.visible && p.enabled;
            }
        }
        return false;
    }

    function cancelFocusRestoreTimer() {
        focusRestoreTimer.stop();
        focusRestoreTimer.targetItem = null;
        focusRestoreTimer.targetPage = null;
        focusRestoreTimer.preferSelection = false;
        pendingRestoreFocusItem = null;
    }

    function focusItemInPageStack(targetItem) {
        if (!targetItem) return false;
        updatePageStackViewportAndFocusability();
        if (!targetItem.enabled) return false;
        var foundPage = null;
        for (var p = targetItem; p; p = p.parent) {
            for (var i = 0; i < pageStack.depth; ++i) {
                if (pageStack.get(i) === p) {
                    foundPage = p;
                    if (pageStack.currentIndex !== i) {
                        pageStack.currentIndex = i;
                    }
                    break;
                }
            }
            if (foundPage) break;
        }
        updatePageStackViewportAndFocusability();
        targetItem.forceActiveFocus(Qt.TabFocusReason);
        focusRestoreTimer.targetItem = targetItem;
        focusRestoreTimer.targetPage = foundPage;
        focusRestoreTimer.remainingTicks = 4;
        focusRestoreTimer.restart();
        return true;
    }

    function findFirstTabFocusable(item) {
        if (!item || !item.visible || !item.enabled) return null;
        if (isInteractiveTabLeaf(item)) {
            return item;
        }
        var children = [];
        if (item.flickable && item.flickable.contentItem) {
            children.push(item.flickable.contentItem);
        }
        if (item.contentItem) {
            children.push(item.contentItem);
        }
        if (item.children) {
            for (var i = 0; i < item.children.length; ++i) {
                if (item.header && item.children[i] === item.header) continue;
                children.push(item.children[i]);
            }
        }
        for (var j = 0; j < children.length; ++j) {
            var found = findFirstTabFocusable(children[j]);
            if (found) return found;
        }
        if (item.header) {
            var headerFound = findFirstTabFocusable(item.header);
            if (headerFound) return headerFound;
        }
        return null;
    }

    // The control a page focuses when it opens: the button of its `defaultFocusAction` when the
    // page names one and that button is shown and enabled, else its first control. With
    // `waitForAction`, null while the action is usable but its button is not laid out yet.
    function firstFocusFor(pageItem, waitForAction) {
        var own = pageItem ? pageItem.defaultFocusItem : undefined;
        if (own && isInteractiveTabLeaf(own)) {
            return describedByPage(own, pageItem);
        }
        var act = pageItem ? pageItem.defaultFocusAction : undefined;
        if (act) {
            var button = findActionButton(pageStack, act);
            if (button) return describedByPage(button, pageItem);
            if (waitForAction && act.visible && act.enabled) return null;
        }
        var first = findFirstTabFocusable(pageItem);
        return first ? describedByPage(first, pageItem) : null;
    }

    // A screen reader announces the focused control, not the page: the control that takes the
    // focus when a page opens carries the page's `focusDescription` (its status) as description.
    function describedByPage(item, pageItem) {
        if (typeof pageItem.focusDescription !== "string" || describedItems.indexOf(item) >= 0) {
            return item;
        }
        // Controls of closed pages drop out as null.
        describedItems = describedItems.filter(function(i) { return i; }).concat([item]);
        // A control with a description of its own keeps it after the status.
        var own = item.Accessible.description;
        item.Accessible.description = Qt.binding(function() {
            return own === "" ? pageItem.focusDescription
                              : (pageItem.focusDescription === "" ? own : pageItem.focusDescription + " · " + own);
        });
        return item;
    }

    // The shown, enabled button of `act` below `item`, wherever the page's action bar draws it.
    function findActionButton(item, act) {
        if (!item || !item.visible) return null;
        if (item.action === act && isInteractiveTabLeaf(item)) {
            return item;
        }
        var children = item.children ? item.children : [];
        for (var i = 0; i < children.length; ++i) {
            var found = findActionButton(children[i], act);
            if (found) return found;
        }
        return null;
    }

    // Focuses the first control of `pageItem`; with `preferSelection` the highlighted row of its
    // primary list instead, when it has one (a list page may hold other rows above or below it).
    function focusPageContent(pageItem, preferSelection) {
        if (!pageItem) return;
        updatePageStackViewportAndFocusability();
        for (var i = 0; i < pageStack.depth; ++i) {
            if (pageStack.get(i) === pageItem) {
                if (pageStack.currentIndex !== i) {
                    pageStack.currentIndex = i;
                }
                break;
            }
        }
        updatePageStackViewportAndFocusability();
        focusRestoreTimer.targetPage = pageItem;
        focusRestoreTimer.targetItem = null;
        focusRestoreTimer.preferSelection = Boolean(preferSelection);
        focusRestoreTimer.remainingTicks = 4;
        focusRestoreTimer.restart();
        Qt.callLater(function() {
            if (!pageItem) return;
            updatePageStackViewportAndFocusability();
            var selected = preferSelection ? selectPrimaryList(pageItem) : null;
            if (selected && focusRestoreTimer.targetPage === pageItem) {
                // Selected once: the ticks after it only focus the list.
                focusRestoreTimer.preferSelection = false;
            }
            var first = selected || firstFocusFor(pageItem, true);
            if (first) {
                focusItemInPageStack(first);
            } else if (!pageItem.defaultFocusAction) {
                focusItemInPageStack(pageItem);
            }
        });
    }

    function pushSubPageAtDepth(pageObj, targetDepth) {
        var leavingDepth = (typeof targetDepth === "number" && targetDepth >= 1)
            ? Math.min(targetDepth, pageStack.depth)
            : pageStack.depth;
        if (pageStack.depth > leavingDepth && rootWindow.lockedPageFrom(leavingDepth) !== null) {
            rootWindow.nextTriggerItem = null;
            pageObj.destroy();
            return;
        }
        if (pageStack.depth > leavingDepth
                && rootWindow.guardDirtyNavigation(function() { pushSubPageAtDepth(pageObj, targetDepth); },
                                                    function() {
                                                        rootWindow.nextTriggerItem = null;
                                                        pageObj.destroy();
                                                    })) {
            return;
        }
        var trig = nextTriggerItem;
        nextTriggerItem = null;
        var focusCandidate = (trig && trig.visible && trig.enabled)
            ? trig
            : rootWindow.activeFocusItem;
        var desiredParentDepth = (typeof targetDepth === "number" && targetDepth >= 1)
            ? Math.min(targetDepth, pageStack.depth)
            : pageStack.depth;
        var parentPage = desiredParentDepth > 0 ? pageStack.get(desiredParentDepth - 1) : null;
        if (focusCandidate && (!parentPage || isItemInsidePage(focusCandidate, parentPage.objectName))) {
            saveFocusForDepth(desiredParentDepth, focusCandidate);
        }
        while (pageStack.depth > desiredParentDepth) {
            removeTopPageFromStack();
        }
        pendingRestoreFocusItem = null;
        if (pageStack.depth > 0) {
            pageStack.currentIndex = pageStack.depth - 1;
        }
        clearInstantTransition();
        pageStack.push(pageObj);
        pageStack.currentIndex = pageStack.depth - 1;
        updatePageStackViewportAndFocusability();
        focusPageContent(pageObj);
    }

    function popSubPage(skipFocusRestore) {
        if (pageStack.depth <= 1) return;
        if (rootWindow.lockedPageFrom(pageStack.depth - 1) !== null) return;
        var targetDepth = pageStack.depth - 1;
        var restoreItem = skipFocusRestore ? null : takeSavedFocusForDepth(targetDepth);
        pendingRestoreFocusItem = restoreItem;
        removeTopPageFromStack();
        clearInstantTransition();
        if (pageStack.depth > 0) {
            pageStack.currentIndex = pageStack.depth - 1;
        }
        updatePageStackViewportAndFocusability();
        if (skipFocusRestore) {
            focusRestoreTimer.stop();
            return;
        }
        Qt.callLater(function() {
            updatePageStackViewportAndFocusability();
            if (restoreItem && restoreItem.visible && restoreItem.enabled) {
                focusItemInPageStack(restoreItem);
            } else if (pageStack.depth > 0) {
                focusPageContent(pageStack.get(pageStack.depth - 1));
            }
        });
    }

    // Replaces the stack with `pageList` and lands directly on the last page without sliding
    // or cross-fading through intermediate pages in narrow mode.
    function replaceStackPages(pageList) {
        if (!pageList || pageList.length === 0) return;
        instantTransitionActive = pageList.length > 1;
        while (pageStack.depth > 1) {
            removeTopPageFromStack();
        }
        var oldRoot = pageStack.depth === 1 ? pageStack.get(0) : null;
        if (pageStack.depth === 1) {
            pageStack.replace(pageList.slice());
        } else {
            pageStack.push(pageList.slice());
        }
        if (oldRoot) {
            clearObjectNamesRecursive(oldRoot);
            oldRoot.visible = false;
            oldRoot.enabled = false;
        }
        updatePageStackViewportAndFocusability();
    }

    function replaceRootPage(pageObj) {
        replaceStackPages([pageObj]);
    }
}
