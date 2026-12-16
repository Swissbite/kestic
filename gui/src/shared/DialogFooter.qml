// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// The footer of a dialog: its standard buttons and the buttons of its `customFooterActions`
// (`DialogAction`s) in one `DialogButtonBox`. Each button has the role of its action, so the
// platform orders confirm and cancel (KDE: confirm left of cancel). A dialog connects a button
// box that is its footer by itself and would close for every `AcceptRole` button, so the box sits
// in an item: a confirming button then leaves the closing to its action, and the box forwards the
// other buttons to the dialog itself.
Item {
    id: root

    required property var dialog

    readonly property real maxFooterWidth: {
        var host = (root.dialog && root.dialog.rootWindow)
            ? root.dialog.rootWindow
            : root.Controls.Overlay.overlay;
        return host && host.width > 0
            ? Math.max(0, host.width - Kirigami.Units.gridUnit * 2)
            : Number.POSITIVE_INFINITY;
    }

    readonly property real unwrappedWidth: {
        var total = box.leftPadding + box.rightPadding;
        var visibleCount = 0;
        for (var i = 0; i < box.count; ++i) {
            var item = box.itemAt(i);
            if (item && item.visible) {
                if (visibleCount > 0) total += box.spacing;
                total += item.implicitWidth;
                visibleCount += 1;
            }
        }
        return total;
    }

    implicitWidth: Math.min(unwrappedWidth, maxFooterWidth)
    implicitHeight: root.wrapped && box.contentItem && box.contentItem.hasOwnProperty("contentHeight")
        ? Math.max(box.implicitHeight, box.contentItem.contentHeight + box.topPadding + box.bottomPadding)
        : box.implicitHeight

    readonly property real availableButtonWidth: Math.max(0, width - box.leftPadding - box.rightPadding)
    readonly property bool wrapped: {
        if (availableButtonWidth <= 0) return false;
        var visibleCount = 0;
        for (var i = 0; i < box.count; ++i) {
            var item = box.itemAt(i);
            if (item && item.visible) visibleCount += 1;
        }
        return visibleCount > 1 && unwrappedWidth - box.leftPadding - box.rightPadding > availableButtonWidth;
    }

    // The button that triggers `action`, or null.
    function buttonFor(action) {
        for (var i = 0; i < buttons.count; ++i) {
            var button = buttons.itemAt(i);
            if (button && button.action === action) return button;
        }
        return null;
    }

    Binding {
        target: box.contentItem
        property: "currentIndex"
        value: -1
        when: box.contentItem && box.contentItem.hasOwnProperty("currentIndex")
    }
    Binding {
        target: box.contentItem
        property: "x"
        value: box.leftPadding
        when: root.wrapped && box.contentItem !== null
    }
    Binding {
        target: box.contentItem
        property: "width"
        value: root.availableButtonWidth
        when: root.wrapped && box.contentItem !== null
    }
    Binding {
        target: box.contentItem
        property: "implicitWidth"
        value: root.availableButtonWidth
        when: root.wrapped && box.contentItem && box.contentItem.hasOwnProperty("implicitWidth")
    }
    Binding {
        target: box.contentItem
        property: "orientation"
        value: root.wrapped ? ListView.Vertical : ListView.Horizontal
        when: box.contentItem && box.contentItem.hasOwnProperty("orientation")
    }
    Binding {
        target: box.contentItem
        property: "implicitHeight"
        value: box.contentItem ? box.contentItem.contentHeight : 0
        when: root.wrapped && box.contentItem && box.contentItem.hasOwnProperty("contentHeight")
    }

    Controls.DialogButtonBox {
        id: box

        anchors.fill: parent
        standardButtons: root.dialog.standardButtons
        position: Controls.DialogButtonBox.Footer
        alignment: root.wrapped ? 0 : Qt.AlignRight
        padding: Kirigami.Units.largeSpacing

        onRejected: root.dialog.reject()
        onApplied: root.dialog.applied()
        onDiscarded: root.dialog.discarded()
        onHelpRequested: root.dialog.helpRequested()
        onReset: root.dialog.reset()

        background: Item {
            Kirigami.Separator {
                anchors {
                    left: parent.left
                    right: parent.right
                    top: parent.top
                }
            }
        }

        // Not a list: the buttons of a dialog footer, one per action.
        Repeater {
            id: buttons
            model: root.dialog.customFooterActions
                ? root.dialog.customFooterActions.filter(function(a) { return a && a.visible !== false; })
                : []
            delegate: Controls.Button {
                required property var modelData
                readonly property real maxBtnWidth: root.maxFooterWidth - box.leftPadding - box.rightPadding
                width: maxBtnWidth > 0 && isFinite(maxBtnWidth) ? Math.min(implicitWidth, maxBtnWidth) : implicitWidth
                height: implicitHeight
                action: modelData
                highlighted: modelData.highlighted === true
                Controls.DialogButtonBox.buttonRole: modelData.buttonRole !== undefined
                    ? modelData.buttonRole : Controls.DialogButtonBox.AcceptRole
            }
        }
    }
}
