// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import net.daester.kestic 1.0

// Tab switching, subpage routing, navigation guards, and wizard-layer navigation for `Main.qml`.
QtObject {
    id: router

    required property var rootWindow
    required property var pageStack
    required property var wizardPageStack
    required property var pages
    required property var appBackend
    required property var dialogs
    required property var hamburgerMenu
    required property var restoreDialog

    property var pendingNavAction: null
    property var pendingNavCancel: null
    property bool navGuardBypass: false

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

    // Every navigation that would leave a dirty editor goes through this guard.
    function guardDirtyNavigation(action, cancel) {
        if (navGuardBypass || !isActivePageDirty()) return false;
        pendingNavAction = action;
        pendingNavCancel = cancel || null;
        rootWindow.syncNavChecked();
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
        rootWindow.syncNavChecked();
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

    // Closes `dlg` if it is open; true if it was.
    function closeIfOpen(dlg) {
        if (!dlg.opened && !dlg.visible) return false;
        dlg.close();
        return true;
    }

    // Escape closes the popup on top (`topPopup`, found by the key filter) and nothing below it;
    // without a popup it leaves the assistant or the page.
    function handleGlobalEscape(topPopup) {
        var it = rootWindow.activeFocusItem;
        // A field's own popup (a combo box list, a date picker) closes first, unless a popup
        // above it holds the keys.
        if (it && it.hasOwnProperty("popup") && it.popup && (!topPopup || topPopup === it.popup)
                && closeIfOpen(it.popup)) {
            return true;
        }
        if (topPopup === dialogs.unsavedTabSwitchDialog
                || (!topPopup && (dialogs.unsavedTabSwitchDialog.opened || dialogs.unsavedTabSwitchDialog.visible))) {
            dialogs.unsavedTabSwitchDialog.close();
            cancelPendingNavigation();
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
                           dialogs.renameBackupDialog, dialogs.showCommandDialog, dialogs.updatePasswordDialog,
                           dialogs.changeRepoPasswordDialog, dialogs.handbookUrlDialog,
                           dialogs.conditionOverrideDialog, dialogs.diagnosticExportDialog,
                           dialogs.runMaintenanceDialog]) {
            if (dlg === dialogs.changeRepoPasswordDialog && dlg.busy && (dlg.opened || dlg.visible)) {
                return true;
            }
            if (dlg === dialogs.updatePasswordDialog && dlg.pendingRequest !== 0 && (dlg.opened || dlg.visible)) {
                return true;
            }
            if (closeIfOpen(dlg)) return true;
        }
        // Rejecting (not only closing) stops the restore dialog's running preview.
        if (restoreDialog.opened || restoreDialog.visible) {
            restoreDialog.reject();
            return true;
        }
        if (rootWindow.inWizardLayer) {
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
                if (!rootWindow.narrowMode && pageStack.depth === 2 && rootWindow.isListDetailTab(rootWindow.activeTab)) {
                    rootWindow.focusPrimaryListSelection();
                } else {
                    rootWindow.popSubPage();
                }
            }
            return true;
        }
        return false;
    }

    function switchTab(idx) {
        if (rootWindow.navigationLocked()) {
            rootWindow.syncNavChecked();
            return;
        }
        if (rootWindow.guardDirtyNavigation(function() { performSwitchTab(idx); })) return;
        performSwitchTab(idx);
    }

    function performSwitchTab(idx) {
        while (wizardPageStack.depth > 0) {
            closeWizardLayer();
        }
        rootWindow.clearSavedFocus();
        rootWindow.activeTab = idx;
        rootWindow.syncNavChecked();
        var primaryPage = null;
        if (idx === 0) {
            primaryPage = pages.overviewPage.createObject(pageStack, {});
            rootWindow.replaceRootPage(primaryPage);
        } else if (idx === 1) {
            var firstId = rootWindow.backupsModelRef.idAt(0);
            primaryPage = pages.backupsPage.createObject(pageStack, { selectedBackupId: firstId });
            rootWindow.replaceRootPage(primaryPage);
            if (!rootWindow.narrowMode && firstId !== "") {
                pageStack.push(pages.backupDetail.createObject(pageStack, { backupId: firstId }));
                pageStack.currentIndex = 0;
            }
        } else if (idx === 2) {
            var firstDest = rootWindow.destinationsModelRef.idAt(0);
            primaryPage = pages.destinationsPage.createObject(pageStack, { selectedDestinationId: firstDest });
            rootWindow.replaceRootPage(primaryPage);
            if (!rootWindow.narrowMode && firstDest !== "") {
                pageStack.push(pages.destinationDetail.createObject(pageStack, { destinationId: firstDest }));
                pageStack.currentIndex = 0;
            }
        } else if (idx === 4) {
            rootWindow.restoreBackupsModelRef.sync();
            var restoreBackupCount = rootWindow.restoreBackupsModelRef.rowCount(
                rootWindow.restoreBackupsModelRef.index(-1, -1));
            if (restoreBackupCount >= 2) {
                appBackend.clearRestoreOverviewCache();
                rootWindow.restoreBackupsModelRef.sync();
            }
            var autoSelectId = restoreBackupCount === 1
                ? rootWindow.restoreBackupsModelRef.idAt(0)
                : "";
            primaryPage = pages.restorePage.createObject(pageStack, {
                selectedBackupId: autoSelectId,
                autoLoadOverviewOnOpen: restoreBackupCount < 2
            });
            rootWindow.replaceRootPage(primaryPage);
            if (!rootWindow.narrowMode) {
                if (autoSelectId !== "") {
                    pageStack.push(pages.restoreSnapshots.createObject(pageStack, {
                        backupId: autoSelectId,
                        backupName: rootWindow.backupNameOf(autoSelectId)
                    }));
                    pageStack.currentIndex = 0;
                } else if (restoreBackupCount >= 2) {
                    pageStack.push(pages.restorePlaceholder.createObject(pageStack, {}));
                    pageStack.currentIndex = 0;
                }
            }
        } else if (idx === 3) {
            rootWindow.runsModelRef.setFilter("", false, false, "");
            var firstRun = rootWindow.runsModelRef.idAt(0);
            primaryPage = pages.historyPage.createObject(pageStack, { selectedRunId: firstRun });
            rootWindow.replaceRootPage(primaryPage);
            if (!rootWindow.narrowMode && firstRun !== "") {
                pageStack.push(pages.runDetail.createObject(pageStack, { runId: firstRun }));
                pageStack.currentIndex = 0;
            }
        }
        rootWindow.updatePageStackViewportAndFocusability();
        if (primaryPage) {
            rootWindow.focusPageContent(primaryPage, true);
        }
    }

    function openBackupDetailById(backupId) {
        if (rootWindow.navigationLocked()) return;
        if (rootWindow.guardDirtyNavigation(function() { openBackupDetailById(backupId); })) return;
        if (rootWindow.activeTab !== 1) {
            rootWindow.activeTab = 1;
            rootWindow.clearSavedFocus();
            var backupsRoot = pages.backupsPage.createObject(pageStack, { selectedBackupId: backupId });
            var detailFromOtherTab = pages.backupDetail.createObject(pageStack, { backupId: backupId });
            rootWindow.replaceStackPages([backupsRoot, detailFromOtherTab]);
            rootWindow.focusPageContent(detailFromOtherTab);
            return;
        }
        var prevFocus = rootWindow.activeFocusItem;
        while (pageStack.depth > 2) {
            rootWindow.removeTopPageFromStack();
        }
        var rootListPage = pageStack.depth >= 1 ? pageStack.get(0) : null;
        if (rootListPage && rootListPage.hasOwnProperty("selectedBackupId")) {
            rootListPage.selectedBackupId = backupId;
        }
        var existingDetail = pageStack.depth === 2 ? pageStack.get(1) : null;
        var detailPage = null;
        if (existingDetail && existingDetail.objectName === "backupDetailPage") {
            existingDetail.backupId = backupId;
            existingDetail.refreshFromModel();
            detailPage = existingDetail;
        } else {
            while (pageStack.depth > 1) rootWindow.removeTopPageFromStack();
            detailPage = pages.backupDetail.createObject(pageStack, { backupId: backupId });
            pageStack.push(detailPage);
        }
        if (rootWindow.narrowMode) {
            if (prevFocus && (!rootListPage || rootWindow.isItemInsidePage(prevFocus, rootListPage.objectName))) {
                rootWindow.saveFocusForDepth(1, prevFocus);
            } else if (prevFocus) {
                rootWindow.saveFocusForDepth(1, null);
            }
            pageStack.currentIndex = 1;
            rootWindow.updatePageStackViewportAndFocusability();
            rootWindow.focusPageContent(detailPage);
            return;
        }
        rootWindow.updatePageStackViewportAndFocusability();
        Qt.callLater(function() {
            rootWindow.updatePageStackViewportAndFocusability();
            if (prevFocus && prevFocus.visible && prevFocus.enabled) {
                rootWindow.focusItemInPageStack(prevFocus);
            }
        });
    }

    function openDestinationDetailById(destId) {
        if (rootWindow.navigationLocked()) return;
        if (rootWindow.guardDirtyNavigation(function() { openDestinationDetailById(destId); })) return;
        if (rootWindow.activeTab !== 2) {
            rootWindow.activeTab = 2;
            rootWindow.clearSavedFocus();
            var destRoot = pages.destinationsPage.createObject(pageStack, { selectedDestinationId: destId });
            var destDetailFromOtherTab = pages.destinationDetail.createObject(pageStack, { destinationId: destId });
            rootWindow.replaceStackPages([destRoot, destDetailFromOtherTab]);
            rootWindow.focusPageContent(destDetailFromOtherTab);
            return;
        }
        var prevFocus = rootWindow.activeFocusItem;
        while (pageStack.depth > 2) {
            rootWindow.removeTopPageFromStack();
        }
        var rootListPage = pageStack.depth >= 1 ? pageStack.get(0) : null;
        if (rootListPage && rootListPage.hasOwnProperty("selectedDestinationId")) {
            rootListPage.selectedDestinationId = destId;
        }
        var existingDestDetail = pageStack.depth === 2 ? pageStack.get(1) : null;
        var detailPage = null;
        if (existingDestDetail && existingDestDetail.objectName === "destinationDetailPage") {
            existingDestDetail.destinationId = destId;
            existingDestDetail.refreshFromModel();
            detailPage = existingDestDetail;
        } else {
            while (pageStack.depth > 1) rootWindow.removeTopPageFromStack();
            detailPage = pages.destinationDetail.createObject(pageStack, { destinationId: destId });
            pageStack.push(detailPage);
        }
        if (rootWindow.narrowMode) {
            if (prevFocus && (!rootListPage || rootWindow.isItemInsidePage(prevFocus, rootListPage.objectName))) {
                rootWindow.saveFocusForDepth(1, prevFocus);
            } else if (prevFocus) {
                rootWindow.saveFocusForDepth(1, null);
            }
            pageStack.currentIndex = 1;
            rootWindow.updatePageStackViewportAndFocusability();
            rootWindow.focusPageContent(detailPage);
            return;
        }
        rootWindow.updatePageStackViewportAndFocusability();
        Qt.callLater(function() {
            rootWindow.updatePageStackViewportAndFocusability();
            if (prevFocus && prevFocus.visible && prevFocus.enabled) {
                rootWindow.focusItemInPageStack(prevFocus);
            }
        });
    }

    function targetDepthForBackupEditor() {
        var trig = rootWindow.nextTriggerItem || rootWindow.activeFocusItem;
        if (trig && rootWindow.isItemInsidePage(trig, "backupFullConfigPage")) {
            return 3;
        }
        return 2;
    }

    function openDestinationEditPage(destId) {
        rootWindow.pushSubPageAtDepth(pages.destinationEdit.createObject(pageStack, { destinationId: destId }), 2);
    }

    function openDestinationMaintenancePage(destId) {
        rootWindow.pushSubPageAtDepth(pages.destinationMaintenance.createObject(pageStack, { destinationId: destId }), 2);
    }

    function openBackupSourcePage(backupId) {
        rootWindow.pushSubPageAtDepth(pages.backupSourceEdit.createObject(pageStack, { backupId: backupId }), targetDepthForBackupEditor());
    }

    function openBackupExcludesPage(backupId) {
        rootWindow.pushSubPageAtDepth(pages.backupExcludesEdit.createObject(pageStack, { backupId: backupId }), targetDepthForBackupEditor());
    }

    function openBackupRetentionPage(backupId) {
        rootWindow.pushSubPageAtDepth(pages.backupRetention.createObject(pageStack, { backupId: backupId }), targetDepthForBackupEditor());
    }

    function openBackupSchedulePage(backupId) {
        rootWindow.pushSubPageAtDepth(pages.backupScheduleEdit.createObject(pageStack, { backupId: backupId }), targetDepthForBackupEditor());
    }

    function openBackupConditionsPage(backupId) {
        rootWindow.pushSubPageAtDepth(pages.backupConditionsEdit.createObject(pageStack, { backupId: backupId }), targetDepthForBackupEditor());
    }

    function openBackupDryRunPreviewPage(backupId, excludesJson) {
        var topPage = pageStack.depth > 0 ? pageStack.get(pageStack.depth - 1) : pageStack.currentItem;
        if (topPage && topPage.objectName === "backupPreviewPage") {
            topPage.backupId = backupId;
            topPage.mode = "dry_run";
            topPage.excludesJson = excludesJson || "";
            topPage.startDryRunIfNeeded();
            rootWindow.focusPageContent(topPage);
            return;
        }
        rootWindow.pushSubPageAtDepth(pages.backupPreview.createObject(pageStack, {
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
            rootWindow.focusPageContent(topPage);
            return;
        }
        rootWindow.pushSubPageAtDepth(pages.backupPreview.createObject(pageStack, {
            backupId: backupId,
            mode: "retention",
            retentionJson: retentionJson || ""
        }), Math.min(pageStack.depth, 3));
    }

    function openRestoreSnapshots(backupId) {
        showRestoreSnapshots(backupId, "", rootWindow.backupNameOf(backupId));
    }

    function openRestoreGroup(group, name) {
        showRestoreSnapshots("", group, name);
    }

    function showRestoreSnapshots(backupId, group, title, focusSnaps) {
        if (focusSnaps === undefined) focusSnaps = true;
        if (rootWindow.navigationLocked()) return;
        if (rootWindow.guardDirtyNavigation(function() { showRestoreSnapshots(backupId, group, title, focusSnaps); })) return;
        if (rootWindow.activeTab !== 4) {
            while (wizardPageStack.depth > 0) {
                closeWizardLayer();
            }
            rootWindow.clearSavedFocus();
            rootWindow.activeTab = 4;
            rootWindow.syncNavChecked();
            appBackend.clearRestoreOverviewCache();
            rootWindow.restoreBackupsModelRef.sync();
            var restoreRoot = pages.restorePage.createObject(pageStack, {
                selectedBackupId: backupId,
                selectedGroup: group,
                selectedGroupTitle: title,
                autoLoadOverviewOnOpen: false
            });
            var snapsFromOtherTab = pages.restoreSnapshots.createObject(pageStack, {
                backupId: backupId,
                group: group,
                backupName: title
            });
            rootWindow.replaceStackPages([restoreRoot, snapsFromOtherTab]);
            if (focusSnaps) {
                rootWindow.focusPageContent(snapsFromOtherTab);
            }
            return;
        }
        var prevFocus = rootWindow.activeFocusItem;
        var list = pageStack.get(0);
        if (list && list.objectName === "restorePage") {
            list.selectedBackupId = backupId;
            list.selectedGroup = group;
            list.selectedGroupTitle = title;
        }
        while (pageStack.depth > 2) {
            rootWindow.removeTopPageFromStack();
        }
        var existing = pageStack.depth === 2 ? pageStack.get(1) : null;
        var detailPage = null;
        if (existing && existing.objectName === "restoreSnapshotsPage") {
            existing.showSource(backupId, group, title);
            detailPage = existing;
        } else {
            while (pageStack.depth > 1) rootWindow.removeTopPageFromStack();
            detailPage = pages.restoreSnapshots.createObject(pageStack, {
                backupId: backupId,
                group: group,
                backupName: title
            });
            pageStack.push(detailPage);
        }
        if (rootWindow.narrowMode) {
            if (prevFocus && (!list || rootWindow.isItemInsidePage(prevFocus, list.objectName))) {
                rootWindow.saveFocusForDepth(1, prevFocus);
            } else if (prevFocus) {
                rootWindow.saveFocusForDepth(1, null);
            }
            pageStack.currentIndex = 1;
            rootWindow.updatePageStackViewportAndFocusability();
            if (focusSnaps) {
                rootWindow.focusPageContent(detailPage);
            }
            return;
        }
        rootWindow.updatePageStackViewportAndFocusability();
    }

    function openSnapshotBrowser(destinationId, snapshotId) {
        var snap = rootWindow.restoreSnapshotsModelRef.rowMap(snapshotId);
        rootWindow.pushSubPageAtDepth(pages.restoreBrowse.createObject(pageStack, {
            destinationId: destinationId,
            snapshotId: snapshotId,
            startDir: snap ? snap.startDir : "/",
            topDir: snap ? snap.startDir : "",
            snapshotTitle: snap ? snap.dateTime : "",
            snapshotSummary: snap ? snap.headerSummary : "",
            snapshotTags: snap ? snap.tags : ""
        }), 2);
    }

    function openBackupSnapshotBrowser(backupId, snapMeta) {
        if (rootWindow.navigationLocked()) return;
        if (rootWindow.guardDirtyNavigation(function() { openBackupSnapshotBrowser(backupId, snapMeta); })) return;
        if (rootWindow.activeTab !== 4 && snapMeta) {
            while (wizardPageStack.depth > 0) {
                closeWizardLayer();
            }
            rootWindow.clearSavedFocus();
            rootWindow.activeTab = 4;
            rootWindow.syncNavChecked();
            appBackend.clearRestoreOverviewCache();
            rootWindow.restoreBackupsModelRef.sync();
            var title = rootWindow.backupNameOf(backupId);
            var destId = snapMeta.destinationId || "";
            var snapId = snapMeta.snapshotId || "";
            var startDir = snapMeta.startDir || "/";
            var restoreRoot = pages.restorePage.createObject(pageStack, {
                selectedBackupId: backupId,
                selectedGroup: "",
                selectedGroupTitle: title,
                autoLoadOverviewOnOpen: false
            });
            var snapsPage = pages.restoreSnapshots.createObject(pageStack, {
                backupId: backupId,
                group: "",
                backupName: title
            });
            var browsePage = pages.restoreBrowse.createObject(pageStack, {
                destinationId: destId,
                snapshotId: snapId,
                startDir: startDir,
                topDir: startDir,
                snapshotTitle: snapMeta.dateTime || "",
                snapshotSummary: snapMeta.headerSummary || "",
                snapshotTags: snapMeta.tags || ""
            });
            rootWindow.replaceStackPages([restoreRoot, snapsPage, browsePage]);
            rootWindow.focusPageContent(browsePage);
            return;
        }
        showRestoreSnapshots(backupId, "", rootWindow.backupNameOf(backupId), !snapMeta);
        if (!snapMeta) return;
        var destId = snapMeta.destinationId || "";
        var snapId = snapMeta.snapshotId || "";
        var startDir = snapMeta.startDir || "/";
        rootWindow.pushSubPageAtDepth(pages.restoreBrowse.createObject(pageStack, {
            destinationId: destId,
            snapshotId: snapId,
            startDir: startDir,
            topDir: startDir,
            snapshotTitle: snapMeta.dateTime || "",
            snapshotSummary: snapMeta.headerSummary || "",
            snapshotTags: snapMeta.tags || ""
        }), 2);
    }

    function openSnapshotCompare(destinationId, fromId, toId) {
        var from = rootWindow.restoreSnapshotsModelRef.rowMap(fromId);
        var to = rootWindow.restoreSnapshotsModelRef.rowMap(toId);
        rootWindow.pushSubPageAtDepth(pages.restoreCompare.createObject(pageStack, {
            destinationId: destinationId,
            fromSnapshotId: fromId,
            toSnapshotId: toId,
            fromSnapshotText: from ? from.dateTime : "",
            toSnapshotText: to ? to.dateTime : ""
        }), 2);
    }

    function openSnapshotSearch(backupId, text) {
        var backup = rootWindow.backupsModelRef.rowMap(backupId);
        rootWindow.pushSubPageAtDepth(pages.restoreSearch.createObject(pageStack, {
            destinationId: backup ? backup.destinationId : "",
            backupId: backupId,
            searchText: text,
            startDirOf: function(snapshotId) {
                var snap = rootWindow.restoreSnapshotsModelRef.rowMap(snapshotId);
                return snap ? snap.startDir : "";
            }
        }), 2);
    }

    function openSearchHit(destinationId, snapshotId, folder, path, isDir, snapshotText) {
        // The hits are snapshots of the backup whose snapshot list is shown.
        var snap = rootWindow.restoreSnapshotsModelRef.rowMap(snapshotId);
        rootWindow.pushSubPageAtDepth(pages.restoreBrowse.createObject(pageStack, {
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
        rootWindow.pushSubPageAtDepth(pages.backupReassign.createObject(pageStack, { backupId: backupId }), targetDepthForBackupEditor());
    }

    function openBackupFullConfigPage(backupId) {
        rootWindow.pushSubPageAtDepth(pages.backupFullConfig.createObject(pageStack, { backupId: backupId }), 2);
    }

    function openRunDetailById(runId) {
        if (rootWindow.navigationLocked()) return;
        if (rootWindow.guardDirtyNavigation(function() { openRunDetailById(runId); })) return;
        if (rootWindow.activeTab !== 3) {
            rootWindow.activeTab = 3;
            rootWindow.clearSavedFocus();
            var historyRoot = pages.historyPage.createObject(pageStack, { selectedRunId: runId });
            var runDetailFromOtherTab = pages.runDetail.createObject(pageStack, { runId: runId });
            rootWindow.replaceStackPages([historyRoot, runDetailFromOtherTab]);
            rootWindow.focusPageContent(runDetailFromOtherTab);
            return;
        }
        var prevFocus = rootWindow.activeFocusItem;
        while (pageStack.depth > 2) {
            rootWindow.removeTopPageFromStack();
        }
        var listPage = pageStack.depth >= 1 ? pageStack.get(0) : null;
        if (listPage && typeof listPage.selectedRunId !== "undefined") {
            listPage.selectedRunId = runId;
        }
        var existingRunDetail = pageStack.depth === 2 ? pageStack.get(1) : null;
        var detailPage = null;
        if (existingRunDetail && existingRunDetail.objectName === "runDetailPage") {
            existingRunDetail.runId = runId;
            existingRunDetail.refreshDetail();
            detailPage = existingRunDetail;
        } else {
            while (pageStack.depth > 1) rootWindow.removeTopPageFromStack();
            detailPage = pages.runDetail.createObject(pageStack, { runId: runId });
            pageStack.push(detailPage);
        }
        if (rootWindow.narrowMode) {
            if (prevFocus && (!listPage || rootWindow.isItemInsidePage(prevFocus, listPage.objectName))) {
                rootWindow.saveFocusForDepth(1, prevFocus);
            } else if (prevFocus) {
                rootWindow.saveFocusForDepth(1, null);
            }
            pageStack.currentIndex = 1;
            rootWindow.updatePageStackViewportAndFocusability();
            rootWindow.focusPageContent(detailPage);
            return;
        }
        rootWindow.updatePageStackViewportAndFocusability();
        Qt.callLater(function() {
            rootWindow.updatePageStackViewportAndFocusability();
            if (prevFocus && prevFocus.visible && prevFocus.enabled) {
                rootWindow.focusItemInPageStack(prevFocus);
            }
        });
    }

    // A notification button opens the run detail: its focus goes to the recovery action or the
    // status of the run, and `fix` also runs that action.
    function openRunDetailFromNotification(runId, fix) {
        if (rootWindow.navigationLocked()) return;
        if (rootWindow.guardDirtyNavigation(function() { openRunDetailFromNotification(runId, fix); })) return;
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
        var hasDestinations = rootWindow.destinationsModelRef.rowCount(rootWindow.destinationsModelRef.index(-1, -1)) > 0;
        var integrated = !hasDestinations;
        var titleText = firstSetup ? Texts.label("set_up_first_backup") : Texts.label("new_backup");
        wizardPageStack.push(pages.newBackupWizard.createObject(wizardPageStack, {
            integratedDestFlow: integrated,
            wizardTitle: titleText
        }));
    }

    function openRestoreFromTray() {
        var hasDestinations = rootWindow.destinationsModelRef.rowCount(rootWindow.destinationsModelRef.index(-1, -1)) > 0;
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

    function openAddDestinationWizardWith(prefill) {
        pushAddDestinationWizard(null, prefill.setupMode, prefill, "");
    }

    function pushAddDestinationWizard(callback, initialSetupMode, prefill, routeAfterConnect) {
        var topLayer = wizardPageStack.currentItem;
        if (topLayer && topLayer.objectName === "addDestinationWizard") {
            return;
        }
        wizardPageStack.push(pages.addDestinationWizard.createObject(wizardPageStack, {
            destinationCreatedCallback: callback || null,
            setupMode: initialSetupMode || "init",
            prefill: prefill,
            routeAfterConnect: routeAfterConnect || ""
        }));
    }
}
