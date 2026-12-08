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

    implicitWidth: box.implicitWidth
    implicitHeight: box.implicitHeight

    // The button that triggers `action`, or null.
    function buttonFor(action) {
        for (var i = 0; i < buttons.count; ++i) {
            var button = buttons.itemAt(i);
            if (button && button.action === action) return button;
        }
        return null;
    }

    Controls.DialogButtonBox {
        id: box

        anchors.fill: parent
        standardButtons: root.dialog.standardButtons
        position: Controls.DialogButtonBox.Footer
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
            delegate: Controls.Button {
                required property var modelData
                action: modelData
                highlighted: modelData.highlighted === true
                Controls.DialogButtonBox.buttonRole: modelData.buttonRole !== undefined
                    ? modelData.buttonRole : Controls.DialogButtonBox.AcceptRole
            }
        }
    }
}
