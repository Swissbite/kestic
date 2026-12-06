// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// An action in the footer of a dialog. `buttonRole` is the role of its button in the
// `DialogButtonBox`: the platform orders the buttons by their roles. The default `AcceptRole`
// confirms; the footer does not close the dialog for it: the action decides when it closes. A button
// with `RejectRole` rejects the dialog, so its action does nothing else.
Kirigami.Action {
    property int buttonRole: Controls.DialogButtonBox.AcceptRole
    property bool highlighted: false
}
