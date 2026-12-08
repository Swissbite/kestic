// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Guards every navigation that would leave a dirty editor.
UnsavedChangesDialog {
    id: dialog
    objectName: "unsavedTabSwitchDialog"
    subtitle: i18n("You have unsaved changes. Save or discard them before leaving?")

    required property var rootWindow
    required property var appBackend

    onSaveRequested: {
        dialog.rootWindow.saveActiveDirtyPage(function(ok) {
            if (ok) {
                dialog.rootWindow.runPendingNavigation();
            } else {
                // Save failed (invalid input or refused): stay on the page and resync the tab bar.
                dialog.rootWindow.cancelPendingNavigation();
            }
        });
    }
    onDiscardRequested: dialog.rootWindow.runPendingNavigation()
    onCancelRequested: dialog.rootWindow.cancelPendingNavigation()
}
