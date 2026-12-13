// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Restore area, right column when no backup is selected yet: calm placeholder without
// triggering any restic snapshots calls.
Kirigami.Page {
    id: page
    objectName: "restorePlaceholderPage"
    title: ""

    Kirigami.PlaceholderMessage {
        objectName: "restorePlaceholderMessage"
        anchors.centerIn: parent
        width: parent.width - (Kirigami.Units.largeSpacing * 4)
        icon.name: "document-revert"
        text: i18n("Select a backup")
        explanation: i18n("Choose a backup on the left to browse its snapshots.")
    }
}
