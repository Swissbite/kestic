// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// After a wizard saved a destination whose recovery kit could not be activated: the message that
// the kit shown is not (or possibly not) active, and the reason in a secondary colour.
ColumnLayout {
    id: outcomeView

    // `not_active` or `possibly_not_active`; empty hides the view.
    property string outcome: ""
    property string detail: ""
    property string namePrefix: "kit"

    visible: outcome !== ""
    spacing: Kirigami.Units.smallSpacing

    Kirigami.InlineMessage {
        objectName: outcomeView.namePrefix + "KitOutcome"
        Layout.fillWidth: true
        visible: outcomeView.outcome !== ""
        type: outcomeView.outcome === "not_active" ? Kirigami.MessageType.Error : Kirigami.MessageType.Warning
        text: outcomeView.outcome === "not_active"
            ? i18n("The destination is saved, but the recovery kit is not active: the kit shown does not open the backups. Create a new kit on the destination’s recovery kit page.")
            : i18n("The destination is saved, but the recovery kit is possibly not active: Kestic could not check it. Do not rely on the kit shown; create a new kit on the destination’s recovery kit page.")
    }

    Controls.Label {
        objectName: outcomeView.namePrefix + "KitOutcomeDetail"
        Layout.fillWidth: true
        visible: outcomeView.detail !== ""
        textFormat: Text.PlainText
        wrapMode: Text.WordWrap
        opacity: 0.75
        text: outcomeView.detail
    }
}
