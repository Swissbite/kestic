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

    readonly property var hostWindow: tip.T.Overlay.overlay
        ? tip.T.Overlay.overlay.Window.window
        : null

    function closeOtherToolTips() {
        var overlay = tip.T.Overlay.overlay;
        if (!overlay) {
            return;
        }
        var siblings = overlay.children;
        var toClose = [];
        for (var i = 0; i < siblings.length; ++i) {
            var popupItem = siblings[i];
            var owner = popupItem && popupItem.contentItem
                ? popupItem.contentItem.kesticWrappedToolTip
                : null;
            if (owner && owner !== tip) {
                toClose.push(owner);
            }
        }
        for (var j = 0; j < toClose.length; ++j) {
            toClose[j].close();
        }
    }

    Kirigami.Theme.colorSet: parent && parent.Kirigami.Theme.colorSet === Kirigami.Theme.Complementary
        ? Kirigami.Theme.Complementary : Kirigami.Theme.Tooltip
    Kirigami.Theme.inherit: false

    x: parent ? Math.round((parent.width - implicitWidth) / 2) : 0
    y: -implicitHeight - Math.round(Kirigami.Units.smallSpacing / 2)
    z: Kirigami.OverlayZStacking.z

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            Math.ceil(contentWidth) + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             Math.ceil(contentHeight) + topPadding + bottomPadding)

    margins: Kirigami.Units.smallSpacing
    padding: Kirigami.Units.smallSpacing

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

    onAboutToShow: {
        var win = tip.hostWindow;
        if (win && !win.active) {
            return;
        }
        tip.closeOtherToolTips();
    }

    onOpened: {
        var win = tip.hostWindow;
        if (win && !win.active) {
            tip.close();
            return;
        }
        tip.closeOtherToolTips();
    }

    Binding {
        target: tip
        property: "visible"
        value: false
        when: tip.hostWindow !== null && !tip.hostWindow.active
        restoreMode: Binding.RestoreBindingOrValue
    }

    Connections {
        target: tip.hostWindow
        function onActiveChanged() {
            if (tip.hostWindow && !tip.hostWindow.active && tip.visible) {
                tip.close();
            }
        }
    }

    background: Kirigami.ShadowedRectangle {
        radius: Kirigami.Units.cornerRadius
        color: Kirigami.Theme.backgroundColor
        Kirigami.Theme.colorSet: tip.Kirigami.Theme.colorSet
        shadow.xOffset: 0
        shadow.yOffset: 4
        shadow.size: 16
        shadow.color: Kirigami.ColorUtils.scaleColor(
            Kirigami.ColorUtils.adjustColor(color, { alpha: 255 }),
            { red: -100, green: -100, blue: -100, alpha: -80 }
        )
        border.width: 1
        border.color: Kirigami.ColorUtils.linearInterpolation(color, Kirigami.Theme.textColor, Kirigami.Theme.frameContrast)
    }

    contentItem: Item {
        readonly property var kesticWrappedToolTip: tip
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
