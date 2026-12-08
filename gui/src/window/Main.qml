// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

Kirigami.ApplicationWindow {
    id: root
    objectName: "kesticMainWindow"
    title: "Kestic"
    width: 1180
    height: 740
    minimumWidth: Math.round(Kirigami.Units.gridUnit * 26)
    minimumHeight: Math.round(Kirigami.Units.gridUnit * 24)
    visible: true

    // The geometry of the last start, applied before the window shows; afterwards the window
    // keeps whatever size the user gives it.
    readonly property var startGeometry: parseJsonOr(appBackend.startupWindowGeometry(
        Qt.platform.pluginName, minimumWidth, minimumHeight, 1180, 740), ({}))
    property bool startGeometryApplied: false
    Binding on width {
        when: !root.startGeometryApplied && root.startGeometry.width !== undefined
        value: root.startGeometry.width
        restoreMode: Binding.RestoreNone
    }
    Binding on height {
        when: !root.startGeometryApplied && root.startGeometry.height !== undefined
        value: root.startGeometry.height
        restoreMode: Binding.RestoreNone
    }
    Binding on x {
        when: !root.startGeometryApplied && root.startGeometry.x !== undefined
        value: root.startGeometry.x
        restoreMode: Binding.RestoreNone
    }
    Binding on y {
        when: !root.startGeometryApplied && root.startGeometry.y !== undefined
        value: root.startGeometry.y
        restoreMode: Binding.RestoreNone
    }

    // Keeps the size (and, where the platform allows it, the position) for the next start, only
    // of a normal window: a maximized or full-screen one keeps the size it had before, and a
    // hidden one (after closing) has nothing new to keep.
    function saveWindowGeometry() {
        if (!startGeometryApplied || visibility !== Window.Windowed) {
            return;
        }
        appBackend.saveWindowGeometry(Qt.platform.pluginName, width, height, x, y);
    }
    Timer {
        id: saveGeometryTimer
        interval: 500
        onTriggered: root.saveWindowGeometry()
    }
    onWidthChanged: if (startGeometryApplied) saveGeometryTimer.restart()
    onHeightChanged: if (startGeometryApplied) saveGeometryTimer.restart()
    onXChanged: if (startGeometryApplied) saveGeometryTimer.restart()
    onYChanged: if (startGeometryApplied) saveGeometryTimer.restart()
    Connections {
        target: Qt.application
        function onAboutToQuit() { root.saveWindowGeometry(); }
    }

    // Primary tabs: Overview (0), Restore (4), Backups (1), Destinations (2), History (3); the
    // number is the tab's `tabIndex`, not its position in the tab bar.
    property int activeTab: 0
    onActiveTabChanged: syncNavChecked()
    readonly property bool narrowMode: width < Kirigami.Units.gridUnit * 35
    readonly property bool inWizardLayer: wizardPageStack.depth > 0
    readonly property bool mainMenuOpen: hamburgerMenu.visible

    property string cmdDialogText: ""
    property string cmdDialogTitle: ""
    property string pwdDialogDestId: ""
    property string pwdDialogDestName: ""
    property string renameBackupId: ""
    property string renameBackupCurrentName: ""
    property string removeBackupId: ""
    property string removeBackupName: ""
    property string removeDestId: ""
    property string removeDestName: ""
    property var pendingNavAction: null
    property var pendingNavCancel: null
    property bool navGuardBypass: false
    property bool pendingTrayRestore: false

    onActiveChanged: appBackend.windowActive(active, tabNameForIndex(activeTab))
    onClosing: function(close) {
        if (guardDirtyNavigation(function() { root.close(); })) {
            close.accepted = false;
            return;
        }
        saveGeometryTimer.stop();
        saveWindowGeometry();
        appBackend.windowActive(false, "");
        appBackend.windowClosed();
        aboutWindow.visible = false;
    }

    readonly property var backendRef: appBackend
    readonly property var backupsModelRef: backupsModel
    readonly property var destinationsModelRef: destinationsModel
    readonly property var runsModelRef: runsModel
    readonly property var snapshotsModelRef: snapshotsModel
    readonly property var runLogsModelRef: runLogsModel
    readonly property var restoreBackupsModelRef: restoreBackupsModel
    readonly property var restoreSnapshotsModelRef: restoreSnapshotsModel
    readonly property var restoreGroupsModelRef: restoreGroupsModel

    function tabNameForIndex(idx) {
        switch (idx) {
        case 0: return "overview";
        case 1: return "backups";
        case 2: return "destinations";
        case 3: return "history";
        case 4: return "restore";
        default: return "overview";
        }
    }

    function syncAllModels() {
        backupsModel.sync();
        destinationsModel.sync();
        runsModel.sync();
        snapshotsModel.sync();
        runLogsModel.sync();
    }

    // All roles of the backup row by role name, or null if there is no such row.
    function findBackupData(backupId) {
        var row = backupsModelRef.rowMap(backupId);
        return row ? row : null;
    }

    function findDestinationData(destId) {
        var row = destinationsModelRef.rowMap(destId);
        return row ? row : null;
    }

    property alias pendingRestoreFocusItem: focusManager.pendingRestoreFocusItem
    property alias nextTriggerItem: focusManager.nextTriggerItem
    property alias breadcrumbRevision: focusManager.breadcrumbRevision

    onNarrowModeChanged: focusManager.updatePageStackViewportAndFocusability()

    function clearSavedFocus() { focusManager.clearSavedFocus(); }
    function saveFocusForDepth(depth, item) { focusManager.saveFocusForDepth(depth, item); }
    function isItemInsidePage(item, pageObjectName) { return focusManager.isItemInsidePage(item, pageObjectName); }
    function updatePageStackViewportAndFocusability() { focusManager.updatePageStackViewportAndFocusability(); }
    function canNavigateBackInBreadcrumb(rev) { return focusManager.canNavigateBackInBreadcrumb(rev); }
    function defaultTitleForDepth(idx, rev) { return focusManager.defaultTitleForDepth(idx, rev); }
    function focusPrimaryListSelection() { focusManager.focusPrimaryListSelection(); }
    function removeTopPageFromStack() { focusManager.removeTopPageFromStack(); }
    function navigateToBreadcrumbIndex(targetIdx) { focusManager.navigateToBreadcrumbIndex(targetIdx); }
    function cancelFocusRestoreTimer() { focusManager.cancelFocusRestoreTimer(); }
    function focusItemInPageStack(targetItem) { return focusManager.focusItemInPageStack(targetItem); }
    function findActionButton(item, act) { return focusManager.findActionButton(item, act); }
    function focusPageContent(pageItem, preferSelection) { focusManager.focusPageContent(pageItem, preferSelection); }
    function pushSubPageAtDepth(pageObj, targetDepth) { focusManager.pushSubPageAtDepth(pageObj, targetDepth); }
    function popSubPage() { focusManager.popSubPage(); }
    function replaceRootPage(pageObj) { focusManager.replaceRootPage(pageObj); }

    // Daemon calls that QML waits for: request id → what to do with the answer.
    property var pendingDaemonCalls: ({})

    // Runs `done(ok, result)` once the daemon answered `request` (an id an invokable returned);
    // at once with `ok` false for 0, a call that failed before it reached the daemon.
    function afterDaemonCall(request, done) {
        if (request <= 0) {
            done(false, "");
            return;
        }
        pendingDaemonCalls[request] = done;
    }

    // Runs `done(ok, result)` only if `owner` is still alive when the answer arrives.
    function afterDaemonCallFor(request, owner, done) {
        afterDaemonCall(request, function(ok, result) {
            if (!owner) return;
            done(ok, result);
        });
    }

    // Drops any waiting closure for `request` and tells the backend to cancel its follow-up.
    function forgetPendingCall(request) {
        if (request > 0) {
            delete pendingDaemonCalls[request];
            appBackend.forgetDaemonCall(request);
        }
    }

    Connections {
        target: appBackend
        function onDaemonCallDone(request, ok, result) {
            const done = root.pendingDaemonCalls[request];
            if (done) {
                delete root.pendingDaemonCalls[request];
                done(ok, result);
            }
        }
    }

    // `JSON.parse(raw)`, or `fallback` for an empty or malformed text.
    function parseJsonOr(raw, fallback) {
        if (!raw) return fallback;
        try {
            return JSON.parse(raw);
        } catch (e) {
            return fallback;
        }
    }

    // Colour of a status icon for a colour kind; `theme` is the `Kirigami.Theme` of the page.
    function iconColorFor(kind, theme) {
        switch (kind) {
        case "positive": return theme.positiveTextColor;
        case "highlight": return theme.highlightColor;
        case "neutral": return theme.neutralTextColor;
        case "negative": return theme.negativeTextColor;
        default: return theme.textColor;
        }
    }

    function syncNavChecked() {
        for (var i = 0; i < navActions.length; ++i) {
            navActions[i].checked = (navActions[i].tabIndex === root.activeTab);
        }
    }

    // The topmost page with unsaved changes at or above stack index `fromIdx`, or null. A page
    // above the editor (such as a preview) must not hide the editor's changes.
    function dirtyPageFrom(fromIdx) {
        for (var i = pageStack.depth - 1; i >= fromIdx; --i) {
            var page = pageStack.get(i);
            if (page && page.dirty === true) return page;
        }
        return null;
    }

    function isActivePageDirty() {
        return dirtyPageFrom(0) !== null;
    }

    // Saves the dirty page; `done(ok)` runs once it is saved or the save failed.
    function saveActiveDirtyPage(done) {
        var page = dirtyPageFrom(0);
        if (!page) {
            done(true);
            return;
        }
        if (typeof page.saveForGuard !== "function") {
            done(false);
            return;
        }
        page.saveForGuard(done);
    }

    // every navigation that would leave a dirty editor goes through this guard.
    function guardDirtyNavigation(action, cancel) {
        if (navGuardBypass || !isActivePageDirty()) return false;
        pendingNavAction = action;
        pendingNavCancel = cancel || null;
        syncNavChecked();
        dialogs.unsavedTabSwitchDialog.open();
        return true;
    }

    function runPendingNavigation() {
        var action = pendingNavAction;
        pendingNavAction = null;
        pendingNavCancel = null;
        if (action) {
            navGuardBypass = true;
            try {
                action();
            } finally {
                navGuardBypass = false;
            }
        }
    }

    function cancelPendingNavigation() {
        var cancel = pendingNavCancel;
        pendingNavAction = null;
        pendingNavCancel = null;
        if (cancel) cancel();
        syncNavChecked();
    }

    // A wizard that is saving or shows the outcome of its save stays until it is closed.
    function wizardLocked() {
        var wiz = wizardPageStack.depth > 0 ? wizardPageStack.currentItem : null;
        return !!(wiz && wiz.locked);
    }

    // A sub-page waiting on a daemon call stays until it finishes.
    function lockedPageFrom(fromIdx) {
        for (var i = pageStack.depth - 1; i >= fromIdx; --i) {
            var page = pageStack.get(i);
            if (page && page.locked === true) return page;
        }
        return null;
    }

    function navigationLocked() {
        return wizardLocked() || lockedPageFrom(0) !== null;
    }

    function switchTab(idx) {
        if (navigationLocked()) {
            syncNavChecked();
            return;
        }
        if (guardDirtyNavigation(function() { performSwitchTab(idx); })) return;
        performSwitchTab(idx);
    }

    function performSwitchTab(idx) {
        while (wizardPageStack.depth > 0) {
            closeWizardLayer();
        }
        clearSavedFocus();
        activeTab = idx;
        syncNavChecked();
        var primaryPage = null;
        if (idx === 0) {
            primaryPage = overviewPageComponent.createObject(pageStack, {});
            replaceRootPage(primaryPage);
        } else if (idx === 1) {
            var firstId = backupsModel.idAt(0);
            primaryPage = backupsPageComponent.createObject(pageStack, { selectedBackupId: firstId });
            replaceRootPage(primaryPage);
            if (!narrowMode && firstId !== "") {
                pageStack.push(backupDetailComponent.createObject(pageStack, { backupId: firstId }));
                pageStack.currentIndex = 0;
            }
        } else if (idx === 2) {
            var firstDest = destinationsModel.idAt(0);
            primaryPage = destinationsPageComponent.createObject(pageStack, { selectedDestinationId: firstDest });
            replaceRootPage(primaryPage);
            if (!narrowMode && firstDest !== "") {
                pageStack.push(destinationDetailComponent.createObject(pageStack, { destinationId: firstDest }));
                pageStack.currentIndex = 0;
            }
        } else if (idx === 4) {
            restoreBackupsModel.sync();
            var firstRestoreId = restoreBackupsModel.idAt(0);
            primaryPage = restorePageComponent.createObject(pageStack, { selectedBackupId: firstRestoreId });
            replaceRootPage(primaryPage);
            if (!narrowMode && firstRestoreId !== "") {
                pageStack.push(restoreSnapshotsComponent.createObject(pageStack, {
                    backupId: firstRestoreId,
                    backupName: backupNameOf(firstRestoreId)
                }));
                pageStack.currentIndex = 0;
            }
        } else if (idx === 3) {
            runsModel.setFilter("", false, "");
            var firstRun = runsModel.idAt(0);
            primaryPage = historyPageComponent.createObject(pageStack, { selectedRunId: firstRun });
            replaceRootPage(primaryPage);
            if (!narrowMode && firstRun !== "") {
                pageStack.push(runDetailComponent.createObject(pageStack, { runId: firstRun }));
                pageStack.currentIndex = 0;
            }
        }
        updatePageStackViewportAndFocusability();
        if (primaryPage) {
            focusPageContent(primaryPage, true);
        }
    }

    ReturnActivator {
        id: returnActivator
    }

    function canActivateFocusedControlWithReturn() {
        return returnActivator.canActivate(root.activeFocusItem);
    }

    function activateFocusedControlWithReturn() {
        returnActivator.activate(root.activeFocusItem);
    }

    // Closes `dlg` if it is open; true if it was.
    function closeIfOpen(dlg) {
        if (!dlg.opened && !dlg.visible) return false;
        dlg.close();
        return true;
    }

    // Escape closes the popup on top (`topPopup`, found by the key filter) and nothing below it;
    // without a popup it leaves the assistant or the page.
    function handleGlobalEscape(topPopup) {
        var it = root.activeFocusItem;
        // A field's own popup (a combo box list, a date picker) closes first, unless a popup
        // above it holds the keys.
        if (it && it.hasOwnProperty("popup") && it.popup && (!topPopup || topPopup === it.popup)
                && closeIfOpen(it.popup)) {
            return true;
        }
        if (topPopup === dialogs.unsavedTabSwitchDialog
                || (!topPopup && (dialogs.unsavedTabSwitchDialog.opened || dialogs.unsavedTabSwitchDialog.visible))) {
            dialogs.unsavedTabSwitchDialog.close();
            root.cancelPendingNavigation();
            return true;
        }
        if (topPopup) {
            if (topPopup.closePolicy & Controls.Popup.CloseOnEscape) {
                // Rejecting (not only closing) stops what a dialog runs, such as the restore preview.
                if (typeof topPopup.reject === "function") {
                    topPopup.reject();
                } else {
                    topPopup.close();
                }
            }
            return true;
        }
        if (hamburgerMenu.visible) {
            hamburgerMenu.close();
            return true;
        }
        for (const dlg of [dialogs.quitConfirmDialog, dialogs.removeDestinationDialog, dialogs.removeBackupDialog,
                           dialogs.renameBackupDialog, dialogs.updatePasswordDialog, dialogs.showCommandDialog,
                           dialogs.conditionOverrideDialog]) {
            if (closeIfOpen(dlg)) return true;
        }
        // Rejecting (not only closing) stops the restore dialog's running preview.
        if (restoreDialog.opened || restoreDialog.visible) {
            restoreDialog.reject();
            return true;
        }
        if (root.inWizardLayer) {
            var wiz = wizardPageStack.currentItem;
            if (wiz && typeof wiz.handleEscape === "function") {
                if (wiz.handleEscape()) return true;
            }
            closeWizardLayer();
            return true;
        }
        var cur = pageStack.depth > 0 ? pageStack.get(pageStack.depth - 1) : pageStack.currentItem;
        if (cur && typeof cur.handleEscape === "function") {
            if (cur.handleEscape()) return true;
        }
        if (pageStack.depth > 1) {
            var backEvent = { accepted: false };
            if (cur && typeof cur.backRequested === "function") {
                cur.backRequested(backEvent);
            }
            if (!backEvent.accepted) {
                if (!root.narrowMode && pageStack.depth === 2 && root.isListDetailTab(root.activeTab)) {
                    focusPrimaryListSelection();
                } else {
                    popSubPage();
                }
            }
            return true;
        }
        return false;
    }

    function openBackupDetailById(backupId) {
        if (navigationLocked()) return;
        if (guardDirtyNavigation(function() { openBackupDetailById(backupId); })) return;
        if (activeTab !== 1) {
            activeTab = 1;
            clearSavedFocus();
            replaceRootPage(backupsPageComponent.createObject(pageStack, { selectedBackupId: backupId }));
            var detailFromOtherTab = backupDetailComponent.createObject(pageStack, { backupId: backupId });
            pageStack.push(detailFromOtherTab);
            updatePageStackViewportAndFocusability();
            focusPageContent(detailFromOtherTab);
            return;
        }
        var prevFocus = root.activeFocusItem;
        while (pageStack.depth > 2) {
            removeTopPageFromStack();
        }
        var rootListPage = pageStack.depth >= 1 ? pageStack.get(0) : null;
        if (rootListPage && rootListPage.hasOwnProperty("selectedBackupId")) {
            rootListPage.selectedBackupId = backupId;
        }
        var existingDetail = pageStack.depth === 2 ? pageStack.get(1) : null;
        if (existingDetail && existingDetail.objectName === "backupDetailPage") {
            existingDetail.backupId = backupId;
            existingDetail.refreshFromModel();
        } else {
            while (pageStack.depth > 1) removeTopPageFromStack();
            pageStack.push(backupDetailComponent.createObject(pageStack, { backupId: backupId }));
        }
        updatePageStackViewportAndFocusability();
        Qt.callLater(function() {
            updatePageStackViewportAndFocusability();
            if (prevFocus && prevFocus.visible && prevFocus.enabled) {
                focusItemInPageStack(prevFocus);
            }
        });
    }

    function openDestinationDetailById(destId) {
        if (navigationLocked()) return;
        if (guardDirtyNavigation(function() { openDestinationDetailById(destId); })) return;
        if (activeTab !== 2) {
            activeTab = 2;
            clearSavedFocus();
            replaceRootPage(destinationsPageComponent.createObject(pageStack, { selectedDestinationId: destId }));
            var destDetailFromOtherTab = destinationDetailComponent.createObject(pageStack, { destinationId: destId });
            pageStack.push(destDetailFromOtherTab);
            updatePageStackViewportAndFocusability();
            focusPageContent(destDetailFromOtherTab);
            return;
        }
        var prevFocus = root.activeFocusItem;
        while (pageStack.depth > 2) {
            removeTopPageFromStack();
        }
        var existingDestDetail = pageStack.depth === 2 ? pageStack.get(1) : null;
        if (existingDestDetail && existingDestDetail.objectName === "destinationDetailPage") {
            existingDestDetail.destinationId = destId;
            existingDestDetail.refreshFromModel();
        } else {
            while (pageStack.depth > 1) removeTopPageFromStack();
            pageStack.push(destinationDetailComponent.createObject(pageStack, { destinationId: destId }));
        }
        updatePageStackViewportAndFocusability();
        Qt.callLater(function() {
            updatePageStackViewportAndFocusability();
            if (prevFocus && prevFocus.visible && prevFocus.enabled) {
                focusItemInPageStack(prevFocus);
            }
        });
    }

    function targetDepthForBackupEditor() {
        var trig = nextTriggerItem || root.activeFocusItem;
        if (trig && isItemInsidePage(trig, "backupFullConfigPage")) {
            return 3;
        }
        return 2;
    }

    function openDestinationEditPage(destId) {
        pushSubPageAtDepth(destinationEditComponent.createObject(pageStack, { destinationId: destId }), 2);
    }

    function openDestinationMaintenancePage(destId) {
        pushSubPageAtDepth(destinationMaintenanceComponent.createObject(pageStack, { destinationId: destId }), 2);
    }

    function openBackupSourcePage(backupId) {
        pushSubPageAtDepth(backupSourceEditComponent.createObject(pageStack, { backupId: backupId }), targetDepthForBackupEditor());
    }

    function openBackupExcludesPage(backupId) {
        pushSubPageAtDepth(backupExcludesEditComponent.createObject(pageStack, { backupId: backupId }), targetDepthForBackupEditor());
    }

    function openBackupRetentionPage(backupId) {
        pushSubPageAtDepth(backupRetentionComponent.createObject(pageStack, { backupId: backupId }), targetDepthForBackupEditor());
    }

    function openBackupSchedulePage(backupId) {
        pushSubPageAtDepth(backupScheduleEditComponent.createObject(pageStack, { backupId: backupId }), targetDepthForBackupEditor());
    }

    function openBackupConditionsPage(backupId) {
        pushSubPageAtDepth(backupConditionsEditComponent.createObject(pageStack, { backupId: backupId }), targetDepthForBackupEditor());
    }

    function openBackupDryRunPreviewPage(backupId, excludesJson) {
        var topPage = pageStack.depth > 0 ? pageStack.get(pageStack.depth - 1) : pageStack.currentItem;
        if (topPage && topPage.objectName === "backupPreviewPage") {
            topPage.backupId = backupId;
            topPage.mode = "dry_run";
            topPage.excludesJson = excludesJson || "";
            topPage.startDryRunIfNeeded();
            focusPageContent(topPage);
            return;
        }
        pushSubPageAtDepth(backupPreviewComponent.createObject(pageStack, {
            backupId: backupId,
            mode: "dry_run",
            excludesJson: excludesJson || ""
        }), Math.min(pageStack.depth, 3));
    }

    function openRetentionPreviewPage(backupId, retentionJson) {
        var topPage = pageStack.depth > 0 ? pageStack.get(pageStack.depth - 1) : pageStack.currentItem;
        if (topPage && topPage.objectName === "backupPreviewPage") {
            topPage.backupId = backupId;
            topPage.mode = "retention";
            topPage.retentionJson = retentionJson || "";
            topPage.startRetentionPreviewIfNeeded();
            focusPageContent(topPage);
            return;
        }
        pushSubPageAtDepth(backupPreviewComponent.createObject(pageStack, {
            backupId: backupId,
            mode: "retention",
            retentionJson: retentionJson || ""
        }), Math.min(pageStack.depth, 3));
    }

    // Name of the configured backup `backupId`, empty if there is none.
    function backupNameOf(backupId) {
        var data = backupsModel.rowMap(backupId);
        return data ? data.name : "";
    }

    // Shows the snapshots of `backupId` next to the backup list of the restore area.
    function openRestoreSnapshots(backupId) {
        showRestoreSnapshots(backupId, "", backupNameOf(backupId));
    }

    // Shows the further snapshot group `group` (unassigned, orphaned, not configured here),
    // titled `name`, next to the backup list of the restore area.
    function openRestoreGroup(group, name) {
        showRestoreSnapshots("", group, name);
    }

    function showRestoreSnapshots(backupId, group, title) {
        if (navigationLocked()) return;
        if (activeTab !== 4) {
            performSwitchTab(4);
        }
        var list = pageStack.get(0);
        if (list && list.objectName === "restorePage") {
            list.selectedBackupId = backupId;
            list.selectedGroup = group;
        }
        while (pageStack.depth > 2) {
            removeTopPageFromStack();
        }
        var existing = pageStack.depth === 2 ? pageStack.get(1) : null;
        if (existing && existing.objectName === "restoreSnapshotsPage") {
            existing.showSource(backupId, group, title);
        } else {
            while (pageStack.depth > 1) removeTopPageFromStack();
            pageStack.push(restoreSnapshotsComponent.createObject(pageStack, {
                backupId: backupId,
                group: group,
                backupName: title
            }));
        }
        updatePageStackViewportAndFocusability();
    }

    // Opens snapshot `snapshotId` of the snapshot list for browsing, next to that list.
    function openSnapshotBrowser(destinationId, snapshotId) {
        var snap = restoreSnapshotsModel.rowMap(snapshotId);
        pushSubPageAtDepth(restoreBrowseComponent.createObject(pageStack, {
            destinationId: destinationId,
            snapshotId: snapshotId,
            startDir: snap ? snap.startDir : "/",
            topDir: snap ? snap.startDir : "",
            snapshotTitle: snap ? snap.dateTime : "",
            snapshotSummary: snap ? snap.headerSummary : "",
            snapshotTags: snap ? snap.tags : ""
        }), 2);
    }

    // Shows the differences from snapshot `fromId` to `toId` of the snapshot list, next to
    // that list.
    function openSnapshotCompare(destinationId, fromId, toId) {
        var from = restoreSnapshotsModel.rowMap(fromId);
        var to = restoreSnapshotsModel.rowMap(toId);
        pushSubPageAtDepth(restoreCompareComponent.createObject(pageStack, {
            destinationId: destinationId,
            fromSnapshotId: fromId,
            toSnapshotId: toId,
            fromSnapshotText: from ? from.dateTime : "",
            toSnapshotText: to ? to.dateTime : ""
        }), 2);
    }

    // Searches the snapshots of `backupId` for `text`, next to the snapshot list.
    function openSnapshotSearch(backupId, text) {
        var backup = backupsModel.rowMap(backupId);
        pushSubPageAtDepth(restoreSearchComponent.createObject(pageStack, {
            destinationId: backup ? backup.destinationId : "",
            backupId: backupId,
            searchText: text,
            startDirOf: function(snapshotId) {
                var snap = restoreSnapshotsModel.rowMap(snapshotId);
                return snap ? snap.startDir : "";
            }
        }), 2);
    }

    // Opens the folder `folder` of snapshot `snapshotId` with the search hit `path` (a folder when
    // `isDir`) selected, next to the hits.
    function openSearchHit(destinationId, snapshotId, folder, path, isDir, snapshotText) {
        // The hits are snapshots of the backup whose snapshot list is shown.
        var snap = restoreSnapshotsModel.rowMap(snapshotId);
        pushSubPageAtDepth(restoreBrowseComponent.createObject(pageStack, {
            destinationId: destinationId,
            snapshotId: snapshotId,
            startDir: folder,
            topDir: snap ? snap.startDir : "",
            focusPath: path,
            focusIsDir: isDir,
            snapshotTitle: snapshotText,
            snapshotSummary: snap ? snap.headerSummary : "",
            snapshotTags: snap ? snap.tags : ""
        }), 3);
    }

    function openBackupReassignPage(backupId) {
        pushSubPageAtDepth(backupReassignComponent.createObject(pageStack, { backupId: backupId }), targetDepthForBackupEditor());
    }

    function openBackupSnapshotsPage(backupId, backupName) {
        pushSubPageAtDepth(backupSnapshotsComponent.createObject(pageStack, { backupId: backupId, backupName: backupName }), 2);
    }

    function openBackupFullConfigPage(backupId) {
        pushSubPageAtDepth(backupFullConfigComponent.createObject(pageStack, { backupId: backupId }), 2);
    }

    function openRunDetailById(runId) {
        if (navigationLocked()) return;
        if (guardDirtyNavigation(function() { openRunDetailById(runId); })) return;
        if (activeTab !== 3) {
            activeTab = 3;
            clearSavedFocus();
            replaceRootPage(historyPageComponent.createObject(pageStack, { selectedRunId: runId }));
            var runDetailFromOtherTab = runDetailComponent.createObject(pageStack, { runId: runId });
            pageStack.push(runDetailFromOtherTab);
            updatePageStackViewportAndFocusability();
            focusPageContent(runDetailFromOtherTab);
            return;
        }
        var prevFocus = root.activeFocusItem;
        while (pageStack.depth > 2) {
            removeTopPageFromStack();
        }
        var listPage = pageStack.depth >= 1 ? pageStack.get(0) : null;
        if (listPage && typeof listPage.selectedRunId !== "undefined") {
            listPage.selectedRunId = runId;
        }
        var existingRunDetail = pageStack.depth === 2 ? pageStack.get(1) : null;
        if (existingRunDetail && existingRunDetail.objectName === "runDetailPage") {
            existingRunDetail.runId = runId;
            existingRunDetail.refreshDetail();
        } else {
            while (pageStack.depth > 1) removeTopPageFromStack();
            pageStack.push(runDetailComponent.createObject(pageStack, { runId: runId }));
        }
        updatePageStackViewportAndFocusability();
        Qt.callLater(function() {
            updatePageStackViewportAndFocusability();
            if (prevFocus && prevFocus.visible && prevFocus.enabled) {
                focusItemInPageStack(prevFocus);
            }
        });
    }

    // A notification button opens the run detail: its focus goes to the recovery action or the
    // status of the run, and `fix` also runs that action.
    function openRunDetailFromNotification(runId, fix) {
        if (navigationLocked()) return;
        if (guardDirtyNavigation(function() { openRunDetailFromNotification(runId, fix); })) return;
        openRunDetailById(runId);
        var detail = pageStack.depth === 2 ? pageStack.get(1) : null;
        if (detail && detail.objectName === "runDetailPage" && detail.runId === runId) {
            detail.focusAfterNotification(fix);
        }
    }

    function closeWizardLayer() {
        if (wizardPageStack.depth > 1) {
            wizardPageStack.pop();
        } else if (wizardPageStack.depth === 1) {
            var p = wizardPageStack.currentItem;
            wizardPageStack.clear();
            if (p) {
                p.destroy();
            }
        }
    }

    function openNewBackupWizard(firstSetup) {
        var topLayer = wizardPageStack.currentItem;
        if (topLayer && topLayer.objectName === "newBackupWizard") {
            return;
        }
        var hasDestinations = destinationsModel.rowCount(destinationsModel.index(-1, -1)) > 0;
        var integrated = !hasDestinations;
        var titleText = firstSetup ? Texts.label("set_up_first_backup") : Texts.label("new_backup");
        wizardPageStack.push(newBackupWizardComponent.createObject(wizardPageStack, {
            integratedDestFlow: integrated,
            wizardTitle: titleText
        }));
    }

    function openRestoreFromTray() {
        var hasDestinations = destinationsModel.rowCount(destinationsModel.index(-1, -1)) > 0;
        if (!hasDestinations && appBackend.blocking_kind === "") {
            pushAddDestinationWizard(null, "connect", null, "restore");
        } else {
            switchTab(4);
        }
    }

    function openAddDestinationWizard(callback, initialSetupMode) {
        pushAddDestinationWizard(callback, initialSetupMode, null, "");
    }

    function openConnectDestinationWizard(routeAfterConnect) {
        pushAddDestinationWizard(null, "connect", null, routeAfterConnect || "");
    }

    // Opens «Add Destination» at its details with `prefill` (`DestinationDraft.prefillData()` of
    // an edited connection).
    function openAddDestinationWizardWith(prefill) {
        pushAddDestinationWizard(null, prefill.setupMode, prefill, "");
    }

    function pushAddDestinationWizard(callback, initialSetupMode, prefill, routeAfterConnect) {
        var topLayer = wizardPageStack.currentItem;
        if (topLayer && topLayer.objectName === "addDestinationWizard") {
            return;
        }
        wizardPageStack.push(addDestinationWizardComponent.createObject(wizardPageStack, {
            destinationCreatedCallback: callback || null,
            setupMode: initialSetupMode || "init",
            prefill: prefill,
            routeAfterConnect: routeAfterConnect || ""
        }));
    }

    function openShowCommandDialog(cmdText, title) {
        cmdDialogText = cmdText;
        cmdDialogTitle = title;
        dialogs.showCommandDialog.open();
    }

    function openUpdatePasswordDialog(destId, destName) {
        pwdDialogDestId = destId;
        pwdDialogDestName = destName;
        dialogs.updatePasswordDialog.clearPasswordField();
        dialogs.updatePasswordDialog.open();
    }

    function openRenameBackupDialog(backupId, currentName) {
        renameBackupId = backupId;
        renameBackupCurrentName = currentName;
        dialogs.renameBackupDialog.setRenameText(currentName);
        dialogs.renameBackupDialog.open();
    }

    function openRemoveBackupDialog(backupId, backupName) {
        removeBackupId = backupId;
        removeBackupName = backupName;
        dialogs.removeBackupDialog.open();
    }

    function openRemoveDestinationDialog(destId, destName) {
        removeDestId = destId;
        removeDestName = destName;
        dialogs.removeDestinationDialog.open();
    }

    function openSettingsWindow() {
        settingsWindow.openWindow();
    }

    function showResticDownload() {
        settingsWindow.showResticDownload();
    }

    function resizeToMinWidthForSmoke() {
        width = Math.round(Kirigami.Units.gridUnit * 26);
        height = Math.round(Kirigami.Units.gridUnit * 24);
    }

    KesticApp {
        id: appBackend
        objectName: "appBackend"
        onModelsUpdated: {
            root.syncAllModels();
            if (root.pendingTrayRestore && !appBackend.state_loading) {
                root.pendingTrayRestore = false;
                root.openRestoreFromTray();
            }
        }
        onPassiveNotification: function(message) {
            root.showToast(message);
        }
        onAnnouncementRequested: function(message, assertive) {
            root.pageStack.Accessible.announce(message, assertive ? Accessible.Assertive : Accessible.Polite);
        }
        onShowWindowRequested: {
            root.show();
            if (Qt.platform.pluginName !== "offscreen") {
                root.raise();
            }
            root.requestActivate();
        }
        onAboutRequested: root.openAboutPage()
        onRestoreTabRequested: root.openRestoreFromTray()
        onRunDetailRequested: function(runId, fix) { root.openRunDetailFromNotification(runId, fix); }
        onBackupDetailRequested: function(backupId) { root.openBackupDetailById(backupId); }
        onQuitConfirmationRequested: function() {
            root.show();
            if (Qt.platform.pluginName !== "offscreen") {
                root.raise();
            }
            root.requestActivate();
            dialogs.quitConfirmDialog.open();
        }
        onConditionOverrideRequested: function(backupId, backupName, message) {
            dialogs.conditionOverrideDialog.open();
        }
    }

    BackupsModel { id: backupsModel; objectName: "backupsModel" }
    DestinationsModel { id: destinationsModel; objectName: "destinationsModel" }
    RunsModel { id: runsModel; objectName: "runsModel" }
    SnapshotsModel { id: snapshotsModel; objectName: "snapshotsModel" }
    RunLogsModel { id: runLogsModel; objectName: "runLogsModel" }
    RestoreBackupsModel { id: restoreBackupsModel; objectName: "restoreBackupsModel" }
    RestoreSnapshotsModel { id: restoreSnapshotsModel; objectName: "restoreSnapshotsModel" }
    RestoreGroupsModel { id: restoreGroupsModel; objectName: "restoreGroupsModel" }
    RestorePreviewModel { id: restorePreviewModel; objectName: "restorePreviewModel" }

    RestoreDialog {
        id: restoreDialog
        model: restorePreviewModel
        rootWindow: root
        appBackend: root.backendRef
    }

    PageFocusManager {
        id: focusManager
        rootWindow: root
        pageStack: root.pageStack
    }

    SettingsDialog {
        id: settingsWindow
        appBackend: root.backendRef
    }

    // Closing it gives the focus back to the main window, where the menu button still has it.
    AboutWindow {
        id: aboutWindow
        transientParent: root
        appBackend: root.backendRef
        onVisibleChanged: if (!visible) root.requestActivate()
    }

    // The key of the search (Ctrl+F), which the search fields show as their hint.
    readonly property alias findShortcutText: windowShortcuts.findText

    // Shows a short note above the bottom bars; used instead of Kirigami's passive
    // notifications, which cover the bar of the page.
    function showToast(message) {
        toastHost.show(message);
    }

    ToastHost {
        id: toastHost
        objectName: "toastHost"
        anchors.fill: parent
        z: 100
        pageRows: [root.pageStack, wizardPageStack]
    }

    WindowShortcuts {
        id: windowShortcuts
        objectName: "windowShortcuts"
        rootWindow: root
        pageStack: root.pageStack
        pageRows: [root.pageStack, wizardPageStack]
        kirigamiWindows: [root, settingsWindow, aboutWindow]
        appBackend: root.backendRef
    }

    Shortcut {
        sequence: "Ctrl+N"
        context: Qt.ApplicationShortcut
        enabled: appBackend.daemon_reachable && appBackend.blocking_kind !== "daemon_unreachable" && !root.inWizardLayer
        onActivated: root.openNewBackupWizard(false)
    }

    function isMenuPopupFocused() {
        if (hamburgerMenu.visible) {
            return false;
        }
        var p = root.activeFocusItem;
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
            if (anchor.mapToItem(null, 0, anchor.height).y + menu.height > root.height) {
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

    // Opens the «About Kestic» window, or brings an open one to the front.
    function openAboutPage() {
        aboutWindow.openWindow();
    }

    // Static main menu behind the ☰ button: no New Backup…, no Add Destination…, no Quit Kestic…
    // Its action carries Ctrl+Shift+, also while the menu is closed.
    Controls.Menu {
        id: hamburgerMenu
        objectName: "hamburgerMenu"

        Controls.MenuItem {
            objectName: "configureKesticMenuItem"
            action: Kirigami.Action {
                icon.name: "configure-symbolic"
                text: i18n("Configure Kestic…")
                shortcut: "Ctrl+Shift+,"
                onTriggered: root.openSettingsWindow()
            }
        }
        Controls.MenuItem {
            objectName: "aboutKesticMenuItem"
            action: Kirigami.Action {
                icon.name: "help-about-symbolic"
                text: Texts.label("about_kestic")
                onTriggered: root.openAboutPage()
            }
        }
    }

    // Restore, Backups, Destinations and History show a list with its detail next to it.
    function isListDetailTab(tab) {
        return tab === 1 || tab === 2 || tab === 3 || tab === 4;
    }

    property list<Kirigami.Action> navActions: [
        Kirigami.Action {
            readonly property int tabIndex: 0
            objectName: "overviewTabAction"
            icon.name: "dashboard-show-symbolic"
            text: Texts.label("overview")
            checked: root.activeTab === 0
            onTriggered: root.switchTab(0)
        },
        Kirigami.Action {
            readonly property int tabIndex: 4
            objectName: "restoreTabAction"
            icon.name: "document-revert-symbolic"
            text: Texts.label("restore")
            checked: root.activeTab === 4
            onTriggered: root.switchTab(4)
        },
        Kirigami.Action {
            readonly property int tabIndex: 1
            objectName: "backupsTabAction"
            icon.name: "folder-sync-symbolic"
            text: Texts.label("backups")
            checked: root.activeTab === 1
            onTriggered: root.switchTab(1)
        },
        Kirigami.Action {
            readonly property int tabIndex: 2
            objectName: "destinationsTabAction"
            icon.name: "network-server-symbolic"
            text: Texts.label("destinations")
            checked: root.activeTab === 2
            onTriggered: root.switchTab(2)
        },
        Kirigami.Action {
            readonly property int tabIndex: 3
            objectName: "historyTabAction"
            icon.name: "view-history-symbolic"
            text: Texts.label("history")
            checked: root.activeTab === 3
            onTriggered: root.switchTab(3)
        }
    ]

    header: MainHeaderArea {
        objectName: "mainHeaderArea"
        width: parent ? parent.width : 0
        rootWindow: root
        appBackend: root.backendRef
        pageStackRef: pageStack
        restoreModel: restorePreviewModel
    }

    footer: Kirigami.NavigationTabBar {
        id: bottomNavBar
        objectName: "bottomNavBar"
        visible: root.narrowMode && !root.inWizardLayer
        height: visible ? implicitHeight : 0
        position: Controls.ToolBar.Footer
        actions: root.navActions
        delegate: Kirigami.NavigationTabButton {
            id: bottomNavTab
            required property Controls.Action modelData
            parent: bottomNavBar.contentItem
            action: modelData
            onActionChanged: action.checkable = true
            // All tabs are equally wide unless a label does not fit on one line: then it takes
            // the room from the tabs with shorter labels («Wiederherstellen» in German).
            Layout.minimumWidth: Math.ceil(bottomNavTabText.advanceWidth) + leftPadding + rightPadding + Kirigami.Units.smallSpacing * 2
            Layout.preferredWidth: bottomNavBar.buttonWidth
            Layout.fillWidth: true
            Layout.fillHeight: true
            Accessible.description: bottomTabEmblem.visible ? Texts.label("needs_attention") : ""

            TextMetrics {
                id: bottomNavTabText
                font: bottomNavTab.font
                text: bottomNavTab.text
            }

            Kirigami.Icon {
                id: bottomTabEmblem
                objectName: "bottomTabEmblem"
                // The tab's own icon: the first item of its content.
                readonly property Item tabIcon: bottomNavTab.contentItem && bottomNavTab.contentItem.children.length > 0 ? bottomNavTab.contentItem.children[0] : null
                source: "emblem-important-symbolic"
                visible: (modelData.objectName === "backupsTabAction" && appBackend.backups_have_attention)
                      || (modelData.objectName === "destinationsTabAction" && appBackend.destinations_have_attention)
                color: Kirigami.Theme.negativeTextColor
                width: Kirigami.Units.iconSizes.small
                height: Kirigami.Units.iconSizes.small
                // On the top right corner of the tab's icon, so it reads as part of the icon.
                x: tabIcon ? bottomNavTab.contentItem.x + tabIcon.x + tabIcon.width - width / 2 : bottomNavTab.width - width
                y: tabIcon ? Math.max(0, bottomNavTab.contentItem.y + tabIcon.y - height / 2) : 0
            }
        }
    }

    pageStack.visible: !root.inWizardLayer
    // One breakpoint for the whole window: narrow shows one column and the tab bar at the
    // bottom, wide two columns side by side and the tab bar at the top.
    pageStack.defaultColumnWidth: root.narrowMode ? pageStack.width : Math.floor((pageStack.width - 2) / 2)
    pageStack.columnView.interactive: false
    pageStack.globalToolBar.style: Kirigami.ApplicationHeaderStyle.Breadcrumb
    pageStack.globalToolBar.showNavigationButtons: Kirigami.ApplicationHeaderStyle.NoNavigationButtons
    pageStack.globalToolBar.minimumHeight: 0
    pageStack.globalToolBar.preferredHeight: 0
    pageStack.globalToolBar.maximumHeight: 0

    Kirigami.PageRow {
        id: wizardPageStack
        anchors.fill: parent
        z: 50
        visible: depth > 0
        defaultColumnWidth: Math.max(width, Kirigami.Units.gridUnit * 40)
        columnView.columnResizeMode: Kirigami.ColumnView.SingleColumn
        globalToolBar.style: Kirigami.ApplicationHeaderStyle.Breadcrumb
        globalToolBar.showNavigationButtons: Kirigami.ApplicationHeaderStyle.NoNavigationButtons
        onPageRemoved: function(page) {
            if (page) {
                page.destroy();
            }
        }
    }

    Connections {
        target: pageStack
        function onDepthChanged() {
            root.updatePageStackViewportAndFocusability();
        }
        function onWidthChanged() {
            root.updatePageStackViewportAndFocusability();
        }
        function onPageRemoved(page) {
            if (page) {
                page.destroy();
            }
            root.updatePageStackViewportAndFocusability();
            if (root.pendingRestoreFocusItem) {
                var target = root.pendingRestoreFocusItem;
                root.pendingRestoreFocusItem = null;
                Qt.callLater(function() {
                    root.updatePageStackViewportAndFocusability();
                    if (target && target.visible && target.enabled) {
                        root.focusItemInPageStack(target);
                    }
                });
            }
        }
    }

    Component.onCompleted: {
        startGeometryApplied = true;
        appBackend.initialize();
        pageStack.push(overviewPageComponent.createObject(pageStack, {}));
        appBackend.windowActive(true, "overview");
        // Kirigami loads its own translations once the event loop runs; the About page reads
        // some of them only once, so it opens after that.
        if (appBackend.show_about_on_start) {
            Qt.callLater(openAboutPage);
        }
        if (appBackend.show_restore_on_start) {
            if (appBackend.state_loading) {
                pendingTrayRestore = true;
            } else {
                Qt.callLater(openRestoreFromTray);
            }
        }
        if (appBackend.show_run_on_start !== "") {
            Qt.callLater(openRunDetailFromNotification, appBackend.show_run_on_start, appBackend.show_run_fix_on_start);
        } else if (appBackend.show_backup_on_start !== "") {
            Qt.callLater(openBackupDetailById, appBackend.show_backup_on_start);
        }
    }

    MainDialogs {
        id: dialogs
        rootWindow: root
        appBackend: root.backendRef
    }

    // Page Components
    Component {
        id: overviewPageComponent
        OverviewPage {
            rootWindow: root
            appBackend: root.backendRef
            backupsModel: root.backupsModelRef
        }
    }

    Component {
        id: restorePageComponent
        RestorePage {
            rootWindow: root
            appBackend: root.backendRef
            restoreBackupsModel: root.restoreBackupsModelRef
            restoreGroupsModel: root.restoreGroupsModelRef
        }
    }

    Component {
        id: restoreSnapshotsComponent
        RestoreSnapshotsPage {
            rootWindow: root
            appBackend: root.backendRef
            restoreSnapshotsModel: root.restoreSnapshotsModelRef
            onBrowseRequested: function(destinationId, snapshotId) {
                root.openSnapshotBrowser(destinationId, snapshotId);
            }
            onSearchRequested: function(backupId, text) {
                root.openSnapshotSearch(backupId, text);
            }
            onCompareRequested: function(destinationId, fromSnapshotId, toSnapshotId) {
                root.openSnapshotCompare(destinationId, fromSnapshotId, toSnapshotId);
            }
            onRestoreRequested: function(destinationId, snapshotId) {
                restoreDialog.openFor(destinationId, snapshotId, [], primaryList);
            }
        }
    }

    Component {
        id: restoreCompareComponent
        RestoreComparePage {
            rootWindow: root
            appBackend: root.backendRef
        }
    }

    Component {
        id: restoreSearchComponent
        RestoreSearchPage {
            rootWindow: root
            appBackend: root.backendRef
            onShowRequested: function(destinationId, snapshotId, folder, path, isDir, snapshotText) {
                root.openSearchHit(destinationId, snapshotId, folder, path, isDir, snapshotText);
            }
            onRestoreRequested: function(destinationId, snapshotId, selection) {
                restoreDialog.openFor(destinationId, snapshotId, selection, primaryList);
            }
        }
    }

    Component {
        id: restoreBrowseComponent
        RestoreBrowsePage {
            rootWindow: root
            appBackend: root.backendRef
            onRestoreRequested: function(destinationId, snapshotId, selection) {
                restoreDialog.openFor(destinationId, snapshotId, selection, primaryList);
            }
        }
    }

    Component {
        id: backupsPageComponent
        BackupsPage {
            rootWindow: root
            appBackend: root.backendRef
            backupsModel: root.backupsModelRef
        }
    }

    Component {
        id: backupDetailComponent
        BackupDetailPage {
            rootWindow: root
            appBackend: root.backendRef
        }
    }

    Component {
        id: backupSourceEditComponent
        BackupSourceEditPage {
            rootWindow: root
            appBackend: root.backendRef
        }
    }

    Component {
        id: backupExcludesEditComponent
        BackupExcludesEditPage {
            rootWindow: root
            appBackend: root.backendRef
        }
    }

    Component {
        id: backupRetentionComponent
        BackupRetentionPage {
            rootWindow: root
            appBackend: root.backendRef
        }
    }

    Component {
        id: backupScheduleEditComponent
        BackupScheduleEditPage {
            rootWindow: root
            appBackend: root.backendRef
        }
    }

    Component {
        id: backupConditionsEditComponent
        BackupConditionsEditPage {
            rootWindow: root
            appBackend: root.backendRef
        }
    }

    Component {
        id: backupPreviewComponent
        BackupPreviewPage {
            rootWindow: root
            appBackend: root.backendRef
        }
    }

    Component {
        id: backupReassignComponent
        BackupReassignPage {
            rootWindow: root
            appBackend: root.backendRef
            destinationsModel: root.destinationsModelRef
        }
    }

    Component {
        id: backupSnapshotsComponent
        BackupSnapshotsPage {
            rootWindow: root
            appBackend: root.backendRef
            snapshotsModel: root.snapshotsModelRef
        }
    }

    Component {
        id: backupFullConfigComponent
        BackupFullConfigPage {
            rootWindow: root
            appBackend: root.backendRef
        }
    }

    Component {
        id: destinationsPageComponent
        DestinationsPage {
            rootWindow: root
            appBackend: root.backendRef
            destinationsModel: root.destinationsModelRef
        }
    }

    Component {
        id: destinationDetailComponent
        DestinationDetailPage {
            rootWindow: root
            appBackend: root.backendRef
        }
    }

    Component {
        id: destinationEditComponent
        DestinationEditPage {
            rootWindow: root
            appBackend: root.backendRef
        }
    }

    Component {
        id: destinationMaintenanceComponent
        DestinationMaintenancePage {
            rootWindow: root
            appBackend: root.backendRef
        }
    }

    Component {
        id: historyPageComponent
        HistoryPage {
            rootWindow: root
            appBackend: root.backendRef
            backupsModel: root.backupsModelRef
            runsModel: root.runsModelRef
        }
    }

    Component {
        id: runDetailComponent
        RunDetailPage {
            rootWindow: root
            appBackend: root.backendRef
            runLogsModel: root.runLogsModelRef
        }
    }

    Component {
        id: addDestinationWizardComponent
        AddDestinationWizard {
            rootWindow: root
            appBackend: root.backendRef
        }
    }

    Component {
        id: newBackupWizardComponent
        NewBackupWizard {
            rootWindow: root
            appBackend: root.backendRef
            destinationsModel: root.destinationsModelRef
        }
    }
}
