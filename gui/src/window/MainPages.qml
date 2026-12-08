// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import net.daester.kestic 1.0

// Page and wizard Component definitions owned by `Main.qml`.
Item {
    id: pages
    visible: false

    required property var rootWindow
    required property var appBackend
    required property var restoreDialog

    readonly property alias overviewPage: overviewPageComponent
    readonly property alias restorePage: restorePageComponent
    readonly property alias restoreSnapshots: restoreSnapshotsComponent
    readonly property alias restoreCompare: restoreCompareComponent
    readonly property alias restoreSearch: restoreSearchComponent
    readonly property alias restoreBrowse: restoreBrowseComponent
    readonly property alias backupsPage: backupsPageComponent
    readonly property alias backupDetail: backupDetailComponent
    readonly property alias backupSourceEdit: backupSourceEditComponent
    readonly property alias backupExcludesEdit: backupExcludesEditComponent
    readonly property alias backupRetention: backupRetentionComponent
    readonly property alias backupScheduleEdit: backupScheduleEditComponent
    readonly property alias backupConditionsEdit: backupConditionsEditComponent
    readonly property alias backupPreview: backupPreviewComponent
    readonly property alias backupReassign: backupReassignComponent
    readonly property alias backupSnapshots: backupSnapshotsComponent
    readonly property alias backupFullConfig: backupFullConfigComponent
    readonly property alias destinationsPage: destinationsPageComponent
    readonly property alias destinationDetail: destinationDetailComponent
    readonly property alias destinationEdit: destinationEditComponent
    readonly property alias destinationMaintenance: destinationMaintenanceComponent
    readonly property alias historyPage: historyPageComponent
    readonly property alias runDetail: runDetailComponent
    readonly property alias addDestinationWizard: addDestinationWizardComponent
    readonly property alias newBackupWizard: newBackupWizardComponent

    Component {
        id: overviewPageComponent
        OverviewPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
            backupsModel: pages.rootWindow.backupsModelRef
        }
    }

    Component {
        id: restorePageComponent
        RestorePage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
            restoreBackupsModel: pages.rootWindow.restoreBackupsModelRef
            restoreGroupsModel: pages.rootWindow.restoreGroupsModelRef
        }
    }

    Component {
        id: restoreSnapshotsComponent
        RestoreSnapshotsPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
            restoreSnapshotsModel: pages.rootWindow.restoreSnapshotsModelRef
            onBrowseRequested: function(destinationId, snapshotId) {
                pages.rootWindow.openSnapshotBrowser(destinationId, snapshotId);
            }
            onSearchRequested: function(backupId, text) {
                pages.rootWindow.openSnapshotSearch(backupId, text);
            }
            onCompareRequested: function(destinationId, fromSnapshotId, toSnapshotId) {
                pages.rootWindow.openSnapshotCompare(destinationId, fromSnapshotId, toSnapshotId);
            }
            onRestoreRequested: function(destinationId, snapshotId) {
                pages.restoreDialog.openFor(destinationId, snapshotId, [], primaryList);
            }
        }
    }

    Component {
        id: restoreCompareComponent
        RestoreComparePage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
        }
    }

    Component {
        id: restoreSearchComponent
        RestoreSearchPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
            onShowRequested: function(destinationId, snapshotId, folder, path, isDir, snapshotText) {
                pages.rootWindow.openSearchHit(destinationId, snapshotId, folder, path, isDir, snapshotText);
            }
            onRestoreRequested: function(destinationId, snapshotId, selection) {
                pages.restoreDialog.openFor(destinationId, snapshotId, selection, primaryList);
            }
        }
    }

    Component {
        id: restoreBrowseComponent
        RestoreBrowsePage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
            onRestoreRequested: function(destinationId, snapshotId, selection) {
                pages.restoreDialog.openFor(destinationId, snapshotId, selection, primaryList);
            }
        }
    }

    Component {
        id: backupsPageComponent
        BackupsPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
            backupsModel: pages.rootWindow.backupsModelRef
        }
    }

    Component {
        id: backupDetailComponent
        BackupDetailPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
        }
    }

    Component {
        id: backupSourceEditComponent
        BackupSourceEditPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
        }
    }

    Component {
        id: backupExcludesEditComponent
        BackupExcludesEditPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
        }
    }

    Component {
        id: backupRetentionComponent
        BackupRetentionPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
        }
    }

    Component {
        id: backupScheduleEditComponent
        BackupScheduleEditPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
        }
    }

    Component {
        id: backupConditionsEditComponent
        BackupConditionsEditPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
        }
    }

    Component {
        id: backupPreviewComponent
        BackupPreviewPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
        }
    }

    Component {
        id: backupReassignComponent
        BackupReassignPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
            destinationsModel: pages.rootWindow.destinationsModelRef
        }
    }

    Component {
        id: backupSnapshotsComponent
        BackupSnapshotsPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
            snapshotsModel: pages.rootWindow.snapshotsModelRef
        }
    }

    Component {
        id: backupFullConfigComponent
        BackupFullConfigPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
        }
    }

    Component {
        id: destinationsPageComponent
        DestinationsPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
            destinationsModel: pages.rootWindow.destinationsModelRef
        }
    }

    Component {
        id: destinationDetailComponent
        DestinationDetailPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
        }
    }

    Component {
        id: destinationEditComponent
        DestinationEditPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
        }
    }

    Component {
        id: destinationMaintenanceComponent
        DestinationMaintenancePage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
        }
    }

    Component {
        id: historyPageComponent
        HistoryPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
            backupsModel: pages.rootWindow.backupsModelRef
            runsModel: pages.rootWindow.runsModelRef
        }
    }

    Component {
        id: runDetailComponent
        RunDetailPage {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
            runLogsModel: pages.rootWindow.runLogsModelRef
        }
    }

    Component {
        id: addDestinationWizardComponent
        AddDestinationWizard {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
        }
    }

    Component {
        id: newBackupWizardComponent
        NewBackupWizard {
            rootWindow: pages.rootWindow
            appBackend: pages.appBackend
            destinationsModel: pages.rootWindow.destinationsModelRef
        }
    }
}
