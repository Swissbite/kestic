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

    MainGeometry {
        id: windowGeometry
        rootWindow: root
        appBackend: root.backendRef
    }
    property alias startGeometryApplied: windowGeometry.startGeometryApplied
    function saveWindowGeometry() { windowGeometry.saveWindowGeometry(); }
    onWidthChanged: windowGeometry.scheduleSave()
    onHeightChanged: windowGeometry.scheduleSave()
    onXChanged: windowGeometry.scheduleSave()
    onYChanged: windowGeometry.scheduleSave()

    // Primary tabs: Overview (0), Restore (4), Backups (1), Destinations (2), History (3); the
    // number is the tab's `tabIndex`, not its position in the tab bar.
    property int activeTab: 0
    onActiveTabChanged: syncNavChecked()
    readonly property bool narrowMode: width < Kirigami.Units.gridUnit * 35
    readonly property bool inWizardLayer: wizardPageStack.depth > 0
    readonly property bool mainMenuOpen: hamburgerMenu.visible

    property string cmdDialogText: ""
    property string cmdDialogTitle: ""
    property string handbookUrlText: ""
    property string pwdDialogDestId: ""
    property string pwdDialogDestName: ""
    property string renameBackupId: ""
    property string renameBackupCurrentName: ""
    property string removeBackupId: ""
    property string removeBackupName: ""
    property string removeDestId: ""
    property string removeDestName: ""
    property alias pendingNavAction: router.pendingNavAction
    property alias pendingNavCancel: router.pendingNavCancel
    property alias navGuardBypass: router.navGuardBypass
    property bool pendingTrayRestore: false

    onActiveChanged: appBackend.windowActive(active, tabNameForIndex(activeTab))
    onClosing: function(close) {
        if (guardDirtyNavigation(function() { root.close(); })) {
            close.accepted = false;
            return;
        }
        windowGeometry.stopSaveTimer();
        windowGeometry.saveWindowGeometry();
        appBackend.windowActive(false, "");
        appBackend.windowClosed();
        aboutWindow.visible = false;
    }

    readonly property var backendRef: appBackend
    readonly property var backupsModelRef: backupsModel
    readonly property var destinationsModelRef: destinationsModel
    readonly property var runsModelRef: runsModel
    readonly property var runLogsModelRef: runLogsModel
    readonly property var restoreBackupsModelRef: restoreBackupsModel
    readonly property var restoreSnapshotsModelRef: restoreSnapshotsModel
    readonly property var restoreGroupsModelRef: restoreGroupsModel

    function tabNameForIndex(idx) {
        return GuiHelpers.tabNameForIndex(idx);
    }

    function syncAllModels() {
        backupsModel.sync();
        destinationsModel.sync();
        runsModel.sync();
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
    property int lastNonMinimizedVisibility: Window.Windowed
    onVisibilityChanged: function(vis) {
        if (vis === Window.Windowed || vis === Window.Maximized || vis === Window.FullScreen) {
            lastNonMinimizedVisibility = vis;
        }
    }

    function showAndActivateWindow() {
        if (root.visibility === Window.Minimized) {
            root.visibility = root.lastNonMinimizedVisibility === Window.Maximized
                ? Window.Maximized
                : (root.lastNonMinimizedVisibility === Window.FullScreen
                    ? Window.FullScreen
                    : Window.AutomaticVisibility);
        } else {
            root.show();
        }
        if (Qt.platform.pluginName !== "offscreen") {
            root.raise();
        }
        root.requestActivate();
    }
    property alias nextTriggerItem: focusManager.nextTriggerItem
    property alias breadcrumbRevision: focusManager.breadcrumbRevision

    onNarrowModeChanged: {
        if (narrowMode) {
            var top = pageStack.depth === 2 ? pageStack.lastItem : null;
            if (top && top.objectName === "restorePlaceholderPage") {
                removeTopPageFromStack();
            }
        } else if (activeTab === 4 && pageStack.depth === 1) {
            var list = pageStack.get(0);
            var cnt = restoreBackupsModelRef.rowCount(restoreBackupsModelRef.index(-1, -1));
            if (list && list.objectName === "restorePage") {
                if (list.selectedBackupId !== "") {
                    pageStack.push(restoreSnapshotsComponent.createObject(pageStack, {
                        backupId: list.selectedBackupId,
                        backupName: backupNameOf(list.selectedBackupId)
                    }));
                    pageStack.currentIndex = 0;
                } else if (list.selectedGroup !== "") {
                    pageStack.push(restoreSnapshotsComponent.createObject(pageStack, {
                        backupId: "",
                        group: list.selectedGroup,
                        backupName: list.selectedGroupTitle
                    }));
                    pageStack.currentIndex = 0;
                } else if (cnt >= 2) {
                    pageStack.push(restorePlaceholderComponent.createObject(pageStack, {}));
                    pageStack.currentIndex = 0;
                }
            }
        }
        focusManager.updatePageStackViewportAndFocusability();
    }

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
    function popSubPage() { focusManager.popSubPage(false); }
    function popSubPageWithoutFocusRestore() { focusManager.popSubPage(true); }
    function replaceRootPage(pageObj) { focusManager.replaceRootPage(pageObj); }
    function replaceStackPages(pageList) { focusManager.replaceStackPages(pageList); }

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
            GuiHelpers.forgetDaemonCall(request);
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

    function dirtyPageFrom(fromIdx) { return router.dirtyPageFrom(fromIdx); }
    function isActivePageDirty() { return router.isActivePageDirty(); }
    function saveActiveDirtyPage(done) { router.saveActiveDirtyPage(done); }
    function guardDirtyNavigation(action, cancel) { return router.guardDirtyNavigation(action, cancel); }
    function runPendingNavigation() { router.runPendingNavigation(); }
    function cancelPendingNavigation() { router.cancelPendingNavigation(); }
    function wizardLocked() { return router.wizardLocked(); }
    function lockedPageFrom(fromIdx) { return router.lockedPageFrom(fromIdx); }
    function navigationLocked() { return router.navigationLocked(); }
    function switchTab(idx) { router.switchTab(idx); }
    function performSwitchTab(idx) { router.performSwitchTab(idx); }

    ReturnActivator {
        id: returnActivator
    }

    function canActivateFocusedControlWithReturn() {
        return returnActivator.canActivate(root.activeFocusItem);
    }

    function activateFocusedControlWithReturn() {
        returnActivator.activate(root.activeFocusItem);
    }

    function closeIfOpen(dlg) { return router.closeIfOpen(dlg); }
    function handleGlobalEscape(topPopup) { return router.handleGlobalEscape(topPopup); }

    function openBackupDetailById(backupId) { router.openBackupDetailById(backupId); }
    function openDestinationDetailById(destId) { router.openDestinationDetailById(destId); }
    function targetDepthForBackupEditor() { return router.targetDepthForBackupEditor(); }
    function openDestinationEditPage(destId) { router.openDestinationEditPage(destId); }
    function openDestinationMaintenancePage(destId) { router.openDestinationMaintenancePage(destId); }
    function openBackupSourcePage(backupId) { router.openBackupSourcePage(backupId); }
    function openBackupExcludesPage(backupId) { router.openBackupExcludesPage(backupId); }
    function openBackupRetentionPage(backupId) { router.openBackupRetentionPage(backupId); }
    function openBackupSchedulePage(backupId) { router.openBackupSchedulePage(backupId); }
    function openBackupConditionsPage(backupId) { router.openBackupConditionsPage(backupId); }
    function openBackupDryRunPreviewPage(backupId, excludesJson) { router.openBackupDryRunPreviewPage(backupId, excludesJson); }
    function openRetentionPreviewPage(backupId, retentionJson) { router.openRetentionPreviewPage(backupId, retentionJson); }

    // Name of the configured backup `backupId`, empty if there is none.
    function backupNameOf(backupId) {
        var data = backupsModel.rowMap(backupId);
        return data ? data.name : "";
    }

    function openRestoreSnapshots(backupId) { router.openRestoreSnapshots(backupId); }
    function openBackupSnapshotBrowser(backupId, snapMeta) { router.openBackupSnapshotBrowser(backupId, snapMeta); }
    function openRestoreGroup(group, name) { router.openRestoreGroup(group, name); }
    function showRestoreSnapshots(backupId, group, title) { router.showRestoreSnapshots(backupId, group, title); }
    function openSnapshotBrowser(destinationId, snapshotId) { router.openSnapshotBrowser(destinationId, snapshotId); }
    function openSnapshotCompare(destinationId, fromId, toId) { router.openSnapshotCompare(destinationId, fromId, toId); }
    function openSnapshotSearch(backupId, text) { router.openSnapshotSearch(backupId, text); }
    function openSearchHit(destinationId, snapshotId, folder, path, isDir, snapshotText) {
        router.openSearchHit(destinationId, snapshotId, folder, path, isDir, snapshotText);
    }
    function openBackupReassignPage(backupId) { router.openBackupReassignPage(backupId); }
    function openBackupFullConfigPage(backupId) { router.openBackupFullConfigPage(backupId); }
    function openRunDetailById(runId) { router.openRunDetailById(runId); }
    function openRunDetailFromNotification(runId, fix) { router.openRunDetailFromNotification(runId, fix); }
    function closeWizardLayer() { router.closeWizardLayer(); }
    function openNewBackupWizard(firstSetup) { router.openNewBackupWizard(firstSetup); }
    function openRestoreFromTray() { router.openRestoreFromTray(); }
    function openAddDestinationWizard(callback, initialSetupMode) { router.openAddDestinationWizard(callback, initialSetupMode); }
    function openConnectDestinationWizard(routeAfterConnect) { router.openConnectDestinationWizard(routeAfterConnect); }
    function openAddDestinationWizardWith(prefill) { router.openAddDestinationWizardWith(prefill); }
    function pushAddDestinationWizard(callback, initialSetupMode, prefill, routeAfterConnect) {
        router.pushAddDestinationWizard(callback, initialSetupMode, prefill, routeAfterConnect);
    }

    function openShowCommandDialog(cmdText, title) {
        cmdDialogText = cmdText;
        cmdDialogTitle = title;
        dialogs.showCommandDialog.open();
    }

    function hasOpenModalDialog() {
        for (const dlg of [dialogs.quitConfirmDialog, dialogs.removeDestinationDialog, dialogs.removeBackupDialog,
                           dialogs.renameBackupDialog, dialogs.updatePasswordDialog, dialogs.changeRepoPasswordDialog,
                           dialogs.showCommandDialog, dialogs.handbookUrlDialog, dialogs.conditionOverrideDialog,
                           dialogs.unsavedTabSwitchDialog, dialogs.diagnosticExportDialog,
                           dialogs.runMaintenanceDialog, restoreDialog]) {
            if (dlg && dlg.opened) return true;
        }
        return false;
    }

    function openHandbookUrlDialog(url) {
        if (settingsWindow.visible && settingsWindow.active) {
            settingsWindow.openHandbookUrlDialog(url);
            return;
        }
        if (aboutWindow.visible && aboutWindow.active) {
            aboutWindow.openHandbookUrlDialog(url);
            return;
        }
        if (GuiHelpers.hasOpenModalPopup() || hasOpenModalDialog() || restoreDialog.opened) {
            GuiHelpers.copyToClipboard(url);
            showToast(Texts.label("address_copied") + ": " + url);
            return;
        }
        handbookUrlText = url;
        dialogs.handbookUrlDialog.open();
    }

    function handleUrlOpenResult(fallbackUrl) {
        if (fallbackUrl !== "") {
            openHandbookUrlDialog(fallbackUrl);
        }
    }

    function openHandbook() {
        handleUrlOpenResult(GuiHelpers.openHandbook());
    }

    function openHelpForErrorKind(kind) {
        handleUrlOpenResult(GuiHelpers.openHelpForErrorKind(kind));
    }

    function openHelpForConnectionTest(code) {
        handleUrlOpenResult(GuiHelpers.openHelpForConnectionTest(code));
    }

    signal savedPasswordUpdated(string destId)

    function openUpdatePasswordDialog(destId, destName) {
        pwdDialogDestId = destId;
        pwdDialogDestName = destName;
        dialogs.updatePasswordDialog.prepareToOpen();
        dialogs.updatePasswordDialog.open();
    }

    function openUpdatePasswordDialogForMismatch(destId, destName) {
        pwdDialogDestId = destId;
        pwdDialogDestName = destName;
        dialogs.updatePasswordDialog.prepareToOpen();
        dialogs.updatePasswordDialog.mismatchHint = true;
        dialogs.updatePasswordDialog.open();
    }

    function openChangeRepoPasswordDialog(destId, destName, hasKit) {
        dialogs.changeRepoPasswordDialog.openFor(destId, destName, hasKit);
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

    function openRunMaintenanceDialog(destId) {
        dialogs.runMaintenanceDialog.openForDestination(destId);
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
        onShowWindowRequested: root.showAndActivateWindow()
        onToggleWindowRequested: {
            if (root.visible && root.visibility !== Window.Minimized) {
                root.hide();
            } else {
                root.showAndActivateWindow();
            }
        }
        onAboutRequested: root.openAboutPage()
        onRestoreTabRequested: root.openRestoreFromTray()
        onRunDetailRequested: function(runId, fix) { root.openRunDetailFromNotification(runId, fix); }
        onBackupDetailRequested: function(backupId) { root.openBackupDetailById(backupId); }
        onQuitConfirmationRequested: function() {
            root.showAndActivateWindow();
            dialogs.quitConfirmDialog.open();
        }
        onConditionOverrideRequested: function(backupId, backupName, message) {
            dialogs.conditionOverrideDialog.open();
        }
        onMountOpenFolderRequested: function(path) {
            if (path !== "" && Qt.platform.pluginName !== "offscreen") {
                Qt.openUrlExternally("file://" + path.split("/").map(encodeURIComponent).join("/"));
            }
        }
    }

    BackupsModel { id: backupsModel; objectName: "backupsModel" }
    DestinationsModel { id: destinationsModel; objectName: "destinationsModel" }
    RunsModel { id: runsModel; objectName: "runsModel" }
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
        enabled: appBackend.daemon_usable && !root.inWizardLayer
        onActivated: root.openNewBackupWizard(false)
    }

    Shortcut {
        objectName: "handbookShortcut"
        sequence: "F1"
        context: Qt.ApplicationShortcut
        onActivated: root.openHandbook()
    }

    function isMenuPopupFocused() { return hamburgerMenu.isMenuPopupFocused(); }
    function openMainMenu(button) { hamburgerMenu.openMainMenu(button); }
    function popupMenuAt(menu, anchor) { hamburgerMenu.popupMenuAt(menu, anchor); }

    // Opens the «About Kestic» window, or brings an open one to the front.
    function openAboutPage() {
        aboutWindow.openWindow();
    }

    function openDiagnosticExportDialog() {
        dialogs.diagnosticExportDialog.openExport();
    }

    function focusMainMenuButton() {
        mainHeaderArea.focusMainMenuButton();
    }

    MainMenu {
        id: hamburgerMenu
        rootWindow: root
    }

    // Restore, Backups, Destinations and History show a list with its detail next to it.
    function isListDetailTab(tab) {
        return GuiHelpers.isListDetailTab(tab);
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
            text: Texts.label("snapshots")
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
        id: mainHeaderArea
        objectName: "mainHeaderArea"
        width: parent ? parent.width : 0
        rootWindow: root
        appBackend: root.backendRef
        pageStackRef: pageStack
        restoreModel: restorePreviewModel
    }

    footer: MainBottomNavBar {
        rootWindow: root
        appBackend: root.backendRef
    }

    pageStack.visible: !root.inWizardLayer
    // One breakpoint for the whole window: narrow shows one column and the tab bar at the
    // bottom, wide two columns side by side and the tab bar at the top.
    pageStack.defaultColumnWidth: root.narrowMode ? pageStack.width : Math.floor((pageStack.width - 2) / 2)
    pageStack.columnView.interactive: false
    // Disable Kirigami's ColumnView slide/cross-fade animation globally so narrow-mode
    // pushes and cross-tab jumps never bleed the outgoing page through the incoming one.
    pageStack.columnView.scrollDuration: 0
    pageStack.globalToolBar.style: Kirigami.ApplicationHeaderStyle.None
    pageStack.globalToolBar.showNavigationButtons: Kirigami.ApplicationHeaderStyle.NoNavigationButtons
    pageStack.globalToolBar.minimumHeight: 0
    pageStack.globalToolBar.preferredHeight: 0
    pageStack.globalToolBar.maximumHeight: 0

    Kirigami.PageRow {
        id: wizardPageStack
        objectName: "wizardPageStack"
        anchors.fill: parent
        z: 50
        visible: depth > 0
        defaultColumnWidth: Math.max(width, Kirigami.Units.gridUnit * 40)
        columnView.columnResizeMode: Kirigami.ColumnView.SingleColumn
        columnView.scrollDuration: 0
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
        windowGeometry.startGeometryApplied = true;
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

    MainRouter {
        id: router
        rootWindow: root
        pageStack: root.pageStack
        wizardPageStack: wizardPageStack
        appBackend: root.backendRef
        dialogs: dialogs
        hamburgerMenu: hamburgerMenu
        restoreDialog: restoreDialog
        pages: ({
            overviewPage: overviewPageComponent,
            restorePage: restorePageComponent,
            restorePlaceholder: restorePlaceholderComponent,
            restoreSnapshots: restoreSnapshotsComponent,
            restoreCompare: restoreCompareComponent,
            restoreSearch: restoreSearchComponent,
            restoreBrowse: restoreBrowseComponent,
            backupsPage: backupsPageComponent,
            backupDetail: backupDetailComponent,
            backupSourceEdit: backupSourceEditComponent,
            backupExcludesEdit: backupExcludesEditComponent,
            backupRetention: backupRetentionComponent,
            backupScheduleEdit: backupScheduleEditComponent,
            backupConditionsEdit: backupConditionsEditComponent,
            backupPreview: backupPreviewComponent,
            backupReassign: backupReassignComponent,
            backupFullConfig: backupFullConfigComponent,
            destinationsPage: destinationsPageComponent,
            destinationDetail: destinationDetailComponent,
            destinationEdit: destinationEditComponent,
            destinationMaintenance: destinationMaintenanceComponent,
            historyPage: historyPageComponent,
            runDetail: runDetailComponent,
            addDestinationWizard: addDestinationWizardComponent,
            newBackupWizard: newBackupWizardComponent
        })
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
        id: restorePlaceholderComponent
        RestorePlaceholderPage {}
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
