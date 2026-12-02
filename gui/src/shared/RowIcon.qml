// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// An icon on a list row. On the selected row the icon is drawn in its selected state and
// without a backdrop, so no light area stands out on the highlight. A margin (`frame`) around
// the icon keeps the highlight visible between the icon and a focus ring.
Item {
    id: rowIcon

    property alias source: icon.source
    property int iconSize: Kirigami.Units.iconSizes.small
    // Whether the row is selected (highlighted).
    property bool onSelection: false
    readonly property int frame: 2

    implicitWidth: iconSize + 2 * frame
    implicitHeight: iconSize + 2 * frame

    Kirigami.Icon {
        id: icon
        objectName: rowIcon.objectName.length > 0 ? rowIcon.objectName + "Image" : ""
        anchors.centerIn: parent
        width: rowIcon.iconSize
        height: rowIcon.iconSize
        selected: rowIcon.onSelection
    }
}
