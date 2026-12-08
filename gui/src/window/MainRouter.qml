// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import net.daester.kestic 1.0

// Tab switching, subpage routing, and wizard-layer navigation for `Main.qml`.
QtObject {
    id: router

    required property var rootWindow
    required property var pageStack
    required property var wizardPageStack
    required property var pages
    required property var appBackend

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
            var firstRestoreId = rootWindow.restoreBackupsModelRef.idAt(0);
            primaryPage = pages.restorePage.createObject(pageStack, { selectedBackupId: firstRestoreId });
            rootWindow.replaceRootPage(primaryPage);
            if (!rootWindow.narrowMode && firstRestoreId !== "") {
                pageStack.push(pages.restoreSnapshots.createObject(pageStack, {
                    backupId: firstRestoreId,
                    backupName: rootWindow.backupNameOf(firstRestoreId)
                }));
                pageStack.currentIndex = 0;
            }
        } else if (idx === 3) {
            rootWindow.runsModelRef.setFilter("", false, "");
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
            rootWindow.replaceRootPage(pages.backupsPage.createObject(pageStack, { selectedBackupId: backupId }));
            var detailFromOtherTab = pages.backupDetail.createObject(pageStack, { backupId: backupId });
            pageStack.push(detailFromOtherTab);
            rootWindow.updatePageStackViewportAndFocusability();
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
        if (existingDetail && existingDetail.objectName === "backupDetailPage") {
            existingDetail.backupId = backupId;
            existingDetail.refreshFromModel();
        } else {
            while (pageStack.depth > 1) rootWindow.removeTopPageFromStack();
            pageStack.push(pages.backupDetail.createObject(pageStack, { backupId: backupId }));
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
            rootWindow.replaceRootPage(pages.destinationsPage.createObject(pageStack, { selectedDestinationId: destId }));
            var destDetailFromOtherTab = pages.destinationDetail.createObject(pageStack, { destinationId: destId });
            pageStack.push(destDetailFromOtherTab);
            rootWindow.updatePageStackViewportAndFocusability();
            rootWindow.focusPageContent(destDetailFromOtherTab);
            return;
        }
        var prevFocus = rootWindow.activeFocusItem;
        while (pageStack.depth > 2) {
            rootWindow.removeTopPageFromStack();
        }
        var existingDestDetail = pageStack.depth === 2 ? pageStack.get(1) : null;
        if (existingDestDetail && existingDestDetail.objectName === "destinationDetailPage") {
            existingDestDetail.destinationId = destId;
            existingDestDetail.refreshFromModel();
        } else {
            while (pageStack.depth > 1) rootWindow.removeTopPageFromStack();
            pageStack.push(pages.destinationDetail.createObject(pageStack, { destinationId: destId }));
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

    function showRestoreSnapshots(backupId, group, title) {
        if (rootWindow.navigationLocked()) return;
        if (rootWindow.activeTab !== 4) {
            performSwitchTab(4);
        }
        var list = pageStack.get(0);
        if (list && list.objectName === "restorePage") {
            list.selectedBackupId = backupId;
            list.selectedGroup = group;
        }
        while (pageStack.depth > 2) {
            rootWindow.removeTopPageFromStack();
        }
        var existing = pageStack.depth === 2 ? pageStack.get(1) : null;
        if (existing && existing.objectName === "restoreSnapshotsPage") {
            existing.showSource(backupId, group, title);
        } else {
            while (pageStack.depth > 1) rootWindow.removeTopPageFromStack();
            pageStack.push(pages.restoreSnapshots.createObject(pageStack, {
                backupId: backupId,
                group: group,
                backupName: title
            }));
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

    function openBackupSnapshotsPage(backupId, backupName) {
        rootWindow.pushSubPageAtDepth(pages.backupSnapshots.createObject(pageStack, { backupId: backupId, backupName: backupName }), 2);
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
            rootWindow.replaceRootPage(pages.historyPage.createObject(pageStack, { selectedRunId: runId }));
            var runDetailFromOtherTab = pages.runDetail.createObject(pageStack, { runId: runId });
            pageStack.push(runDetailFromOtherTab);
            rootWindow.updatePageStackViewportAndFocusability();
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
        if (existingRunDetail && existingRunDetail.objectName === "runDetailPage") {
            existingRunDetail.runId = runId;
            existingRunDetail.refreshDetail();
        } else {
            while (pageStack.depth > 1) rootWindow.removeTopPageFromStack();
            pageStack.push(pages.runDetail.createObject(pageStack, { runId: runId }));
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
