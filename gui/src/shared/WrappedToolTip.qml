// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Templates as T
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Plain-text wrapping tooltip based on QtQuick.Templates.ToolTip so Breeze's default
// AutoText Label is never instantiated behind our Text.PlainText contentItem.
T.ToolTip {
    id: tip
    property font tipFont: Kirigami.Theme.defaultFont
    property real maxTipWidth: Kirigami.Units.gridUnit * 14
    property string labelObjectName: ""

    Kirigami.Theme.colorSet: parent && parent.Kirigami.Theme.colorSet === Kirigami.Theme.Complementary
        ? Kirigami.Theme.Complementary : Kirigami.Theme.Tooltip
    Kirigami.Theme.inherit: false

    x: parent ? Math.round((parent.width - implicitWidth) / 2) : 0
    y: -implicitHeight - 3
    z: Kirigami.OverlayZStacking.z

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            Math.ceil(contentWidth) + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             Math.ceil(contentHeight) + topPadding + bottomPadding)

    margins: 6
    padding: 6

    visible: {
        if (!parent || text.length === 0) {
            return false;
        }
        if (Kirigami.Settings.tabletMode) {
            return parent.pressed ?? false;
        }
        return parent.hovered ?? parent.containsMouse ?? false;
    }
    delay: Kirigami.Settings.tabletMode ? Qt.styleHints.mousePressAndHoldInterval : Kirigami.Units.toolTipDelay
    timeout: -1
    closePolicy: T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutsideParent | T.Popup.CloseOnReleaseOutsideParent

    background: Kirigami.ShadowedRectangle {
        radius: Kirigami.Units.cornerRadius
        color: Kirigami.Theme.backgroundColor
        Kirigami.Theme.colorSet: tip.Kirigami.Theme.colorSet
        shadow.xOffset: 0
        shadow.yOffset: 4
        shadow.size: 16
        shadow.color: Kirigami.ColorUtils.adjustColor(Kirigami.Theme.textColor, { alpha: 0.2 })
        border.width: 1
        border.color: Kirigami.ColorUtils.linearInterpolation(color, Kirigami.Theme.textColor, Kirigami.Theme.frameContrast)
    }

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
