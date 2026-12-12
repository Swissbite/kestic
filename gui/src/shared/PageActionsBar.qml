// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// The actions of a page, in a bar of its own: as the page's header in the wide window
// (right-aligned, text beside the icon, the rest behind ⋮) and as its footer in the narrow one
// (centred, text under the icon). Each page declares both; only one shows, and none for a page
// without visible actions. Controls given as children stand before the actions and show in
// both widths while `leadingShown` is set.
Controls.ToolBar {
    id: bar

    required property Kirigami.Page ownerPage
    required property bool narrow
    // The footer of the narrow window; otherwise the header of the wide one.
    property bool atBottom: false
    default property alias leading: leadingRow.data
    // Whether the controls given as children show.
    property bool leadingShown: false

    // Read in a binding, so it follows each action's `visible`.
    readonly property int visibleActionCount: {
        var shown = 0;
        var list = bar.ownerPage ? bar.ownerPage.actions : [];
        for (var i = 0; i < list.length; ++i) {
            if (list[i] && list[i].visible) {
                shown += 1;
            }
        }
        return shown;
    }
    readonly property bool actionsShown: (atBottom ? narrow : !narrow) && visibleActionCount > 0

    objectName: atBottom ? "pageActionsFooter" : "pageActionsHeader"
    visible: actionsShown || leadingShown
    position: atBottom ? Controls.ToolBar.Footer : Controls.ToolBar.Header
    leftPadding: Kirigami.Units.largeSpacing
    rightPadding: Kirigami.Units.largeSpacing

    contentItem: RowLayout {
        spacing: Kirigami.Units.mediumSpacing

        RowLayout {
            id: leadingRow
            visible: bar.leadingShown
            Layout.fillWidth: true
        }

        Kirigami.ActionToolBar {
            objectName: "pageActionsToolBar"
            overflowIconName: "overflow-menu-symbolic"
            visible: bar.actionsShown
            // ToolBarLayout's maximumContentWidth omits the overflow button when an AlwaysHide
            // action is present; reserve space for ⋮ so visible actions do not overflow early.
            readonly property real fullWidth: maximumContentWidth + Kirigami.Units.gridUnit * 2
            Layout.fillWidth: true
            Layout.minimumWidth: Kirigami.Units.gridUnit * 2
            Layout.preferredWidth: bar.leadingShown ? fullWidth : -1
            Layout.maximumWidth: bar.leadingShown ? fullWidth : Number.POSITIVE_INFINITY
            actions: bar.ownerPage ? bar.ownerPage.actions : []
            alignment: bar.atBottom ? Qt.AlignCenter : Qt.AlignRight
            display: bar.atBottom ? Controls.Button.TextUnderIcon : Controls.Button.TextBesideIcon
            position: bar.atBottom ? Controls.ToolBar.Footer : Controls.ToolBar.Header
        }
    }
}
