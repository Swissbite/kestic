// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Bottom navigation tab bar shown in narrow window mode.
Kirigami.NavigationTabBar {
    id: bottomNavBar
    objectName: "bottomNavBar"

    required property var rootWindow
    required property var appBackend

    visible: rootWindow.narrowMode && !rootWindow.inWizardLayer
    height: visible ? implicitHeight : 0
    position: Controls.ToolBar.Footer
    actions: rootWindow.navActions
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
            visible: (modelData.objectName === "backupsTabAction" && bottomNavBar.appBackend.backups_have_attention)
                  || (modelData.objectName === "destinationsTabAction" && bottomNavBar.appBackend.destinations_have_attention)
            color: Kirigami.Theme.negativeTextColor
            width: Kirigami.Units.iconSizes.small
            height: Kirigami.Units.iconSizes.small
            // On the top right corner of the tab's icon, so it reads as part of the icon.
            x: tabIcon ? bottomNavTab.contentItem.x + tabIcon.x + tabIcon.width - width / 2 : bottomNavTab.width - width
            y: tabIcon ? Math.max(0, bottomNavTab.contentItem.y + tabIcon.y - height / 2) : 0
        }
    }
}
