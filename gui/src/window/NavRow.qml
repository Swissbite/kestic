// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// A row of a detail page that opens a subpage: icon, one line of text and the «go next»
// arrow. The caller sets `objectName`, `onClicked` and the three properties below. A screen reader
// reads the visible text as name and `effect` (what activating the row does) as description.
Controls.ItemDelegate {
    id: navRow

    required property string effect
    required property string iconSource
    required property string labelText

    Layout.fillWidth: true
    activeFocusOnTab: true
    readonly property bool shownSelected: highlighted || down
    Accessible.name: labelText
    Accessible.description: effect

    FocusRing {
        target: navRow
    }

    contentItem: RowLayout {
        spacing: Kirigami.Units.smallSpacing
        Kirigami.Icon {
            source: navRow.iconSource
            selected: navRow.shownSelected
            Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
            Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
        }
        Controls.Label {
            objectName: navRow.objectName !== "" ? navRow.objectName + "Label" : ""
            text: navRow.labelText
            textFormat: Text.PlainText
            color: navRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
            elide: Text.ElideRight
            Layout.fillWidth: true
        }
        Kirigami.Icon {
            source: "go-next-symbolic"
            selected: navRow.shownSelected
            Layout.preferredWidth: Kirigami.Units.iconSizes.small
            Layout.preferredHeight: Kirigami.Units.iconSizes.small
        }
    }
}
