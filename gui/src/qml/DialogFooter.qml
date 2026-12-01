// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami

// The footer of a dialog: its standard buttons and the buttons of its `customFooterActions`
// (`DialogAction`s) in one `DialogButtonBox`. Each button has the role of its action, so the
// platform orders confirm and cancel (KDE: confirm left of cancel). A confirming button does not
// accept the dialog: its action decides when the dialog closes.
Controls.DialogButtonBox {
    id: box

    required property var dialog

    standardButtons: dialog.standardButtons
    position: Controls.DialogButtonBox.Footer
    padding: Kirigami.Units.largeSpacing

    onRejected: dialog.reject()
    onApplied: dialog.applied()
    onDiscarded: dialog.discarded()
    onHelpRequested: dialog.helpRequested()
    onReset: dialog.reset()

    background: Item {
        Kirigami.Separator {
            anchors {
                left: parent.left
                right: parent.right
                top: parent.top
            }
        }
    }

    // The button that triggers `action`, or null.
    function buttonFor(action) {
        for (var i = 0; i < buttons.count; ++i) {
            var button = buttons.itemAt(i);
            if (button && button.action === action) return button;
        }
        return null;
    }

    Repeater {
        id: buttons
        model: box.dialog.customFooterActions
        delegate: Controls.Button {
            required property var modelData
            action: modelData
            Controls.DialogButtonBox.buttonRole: modelData.buttonRole !== undefined
                ? modelData.buttonRole : Controls.DialogButtonBox.AcceptRole
        }
    }
}
