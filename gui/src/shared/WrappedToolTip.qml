// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Plain-text wrapping tooltip using an Item wrapper around TextMetrics and Label so
// implicitWidth stays writable in Qt 6.8/6.10.
Controls.ToolTip {
    id: tip
    property font tipFont: Kirigami.Theme.defaultFont
    property real maxTipWidth: Kirigami.Units.gridUnit * 14
    property string labelObjectName: ""

    contentItem: Item {
        implicitWidth: tipLabel.width
        implicitHeight: tipLabel.implicitHeight

        TextMetrics {
            id: tipMetrics
            font: tip.tipFont
            text: tip.text
        }

        Controls.Label {
            id: tipLabel
            objectName: tip.labelObjectName
            width: Math.min(tip.maxTipWidth, Math.ceil(Math.max(tipMetrics.advanceWidth, tipMetrics.boundingRect.width)))
            text: tip.text
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            font: tip.tipFont
            color: Kirigami.Theme.textColor
            Kirigami.Theme.colorSet: tip.Kirigami.Theme.colorSet
        }
    }
}
