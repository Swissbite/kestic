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
    // Optional revision callers can bind (e.g. keyboard-selected index within one activeFocusItem)
    // so in-control keyboard navigation resets pointer dismissal.
    property var focusRevision: 0
    // Optional hit-test item when the interactive hover region is a sub-item of `parent`.
    property Item hoverTarget: null

    readonly property var hostOverlay: tip.T.Overlay.overlay
    readonly property var hostWindow: hostOverlay ? hostOverlay.Window.window : null

    property var pointerTracker: null
    property bool pointerDismissed: false
    property bool pointerWasInsideTarget: false
    property bool hasPointerAnchor: false
    property real pointerAnchorX: 0
    property real pointerAnchorY: 0

    function ensurePointerTracker(overlay) {
        if (!overlay) {
            return null;
        }
        var kids = overlay.children;
        for (var i = 0; i < kids.length; ++i) {
            if (kids[i] && kids[i].objectName === "kesticToolTipPointerTracker") {
                return kids[i];
            }
        }
        return Qt.createQmlObject(
            "import QtQuick\n"
            + "Item {\n"
            + "    objectName: \"kesticToolTipPointerTracker\"\n"
            + "    visible: false\n"
            + "    enabled: false\n"
            + "    property bool hasPoint: false\n"
            + "    property real pointerX: 0\n"
            + "    property real pointerY: 0\n"
            + "    property int moveSeq: 0\n"
            + "    property int leaveSeq: 0\n"
            + "    function recordMove(px, py) {\n"
            + "        if (isNaN(px) || isNaN(py)) return;\n"
            + "        if (!hasPoint || px !== pointerX || py !== pointerY) {\n"
            + "            pointerX = px;\n"
            + "            pointerY = py;\n"
            + "            hasPoint = true;\n"
            + "            moveSeq += 1;\n"
            + "        }\n"
            + "    }\n"
            + "    function recordLeave() {\n"
            + "        if (hasPoint) leaveSeq += 1;\n"
            + "    }\n"
            + "}\n",
            overlay,
            "kesticToolTipPointerTracker"
        );
    }

    function isOccludedByOverlayPopup(targetItem, sceneX, sceneY) {
        var overlay = tip.hostOverlay;
        if (!overlay) {
            return false;
        }
        var targetOverlayChild = null;
        for (var a = targetItem; a; a = a.parent) {
            if (a.parent === overlay) {
                targetOverlayChild = a;
                break;
            }
        }
        var kids = overlay.children;
        var targetIndex = targetOverlayChild ? kids.indexOf(targetOverlayChild) : -1;
        for (var i = 0; i < kids.length; ++i) {
            var child = kids[i];
            if (!child || child === targetOverlayChild
                || child.objectName === "kesticToolTipPointerTracker"
                || !child.visible || child.opacity <= 0.01) {
                continue;
            }
            if (child.contentItem && child.contentItem.kesticWrappedToolTip) {
                continue;
            }
            if (String(child).indexOf("QQuickPopupItem") !== 0) {
                continue;
            }
            if (targetOverlayChild !== null) {
                if (child.z < targetOverlayChild.z
                    || (child.z === targetOverlayChild.z && i < targetIndex)) {
                    continue;
                }
            }
            var pt = child.mapFromItem(null, sceneX, sceneY);
            if (child.contains(pt)) {
                return true;
            }
        }
        return false;
    }

    function isScenePointInsideParent(sceneX, sceneY) {
        var p = tip.hoverTarget ? tip.hoverTarget : tip.parent;
        if (!p || !p.visible || !p.Window.window || p.width <= 0 || p.height <= 0) {
            return false;
        }
        var localPt = p.mapFromItem(null, sceneX, sceneY);
        if (!p.contains(localPt)) {
            return false;
        }
        for (var a = p.parent; a; a = a.parent) {
            if (!a.visible) {
                return false;
            }
            if (a.clip) {
                var aPt = a.mapFromItem(null, sceneX, sceneY);
                if (!a.contains(aPt)) {
                    return false;
                }
            }
        }
        return !tip.isOccludedByOverlayPopup(p, sceneX, sceneY);
    }

    function dismissByPointer() {
        if (!tip.pointerDismissed) {
            tip.pointerDismissed = true;
        }
        tip.close();
    }

    function resetPointerDismissal() {
        tip.pointerDismissed = false;
        var tracker = tip.pointerTracker;
        if (tracker && tracker.hasPoint) {
            tip.pointerAnchorX = tracker.pointerX;
            tip.pointerAnchorY = tracker.pointerY;
            tip.hasPointerAnchor = true;
            tip.pointerWasInsideTarget = tip.isScenePointInsideParent(tracker.pointerX, tracker.pointerY);
        } else {
            tip.hasPointerAnchor = false;
            tip.pointerWasInsideTarget = false;
        }
    }

    function syncTracker() {
        tip.pointerTracker = tip.ensurePointerTracker(tip.hostOverlay);
        var tracker = tip.pointerTracker;
        if (tracker && tracker.hasPoint) {
            tip.pointerAnchorX = tracker.pointerX;
            tip.pointerAnchorY = tracker.pointerY;
            tip.hasPointerAnchor = true;
            tip.pointerWasInsideTarget = tip.isScenePointInsideParent(tracker.pointerX, tracker.pointerY);
        }
    }

    function handlePointerMove() {
        var tracker = tip.pointerTracker;
        if (!tracker || !tracker.hasPoint) {
            return;
        }
        var px = tracker.pointerX;
        var py = tracker.pointerY;
        if (tip.isScenePointInsideParent(px, py)) {
            tip.pointerWasInsideTarget = true;
            tip.pointerDismissed = false;
            tip.pointerAnchorX = px;
            tip.pointerAnchorY = py;
            tip.hasPointerAnchor = true;
            return;
        }
        if (tip.pointerWasInsideTarget) {
            tip.pointerWasInsideTarget = false;
            tip.pointerAnchorX = px;
            tip.pointerAnchorY = py;
            tip.hasPointerAnchor = true;
            tip.dismissByPointer();
            return;
        }
        if (!tip.hasPointerAnchor) {
            tip.pointerAnchorX = px;
            tip.pointerAnchorY = py;
            tip.hasPointerAnchor = true;
            return;
        }
        var dx = px - tip.pointerAnchorX;
        var dy = py - tip.pointerAnchorY;
        if (dx * dx + dy * dy >= 16) {
            tip.pointerAnchorX = px;
            tip.pointerAnchorY = py;
            tip.dismissByPointer();
        }
    }

    function closeOtherToolTips() {
        var overlay = tip.hostOverlay;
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

    Component.onCompleted: tip.syncTracker()
    onHostOverlayChanged: tip.syncTracker()
    onFocusRevisionChanged: tip.resetPointerDismissal()
    onParentChanged: {
        var tracker = tip.pointerTracker;
        if (tracker && tracker.hasPoint) {
            tip.pointerWasInsideTarget = tip.isScenePointInsideParent(tracker.pointerX, tracker.pointerY);
        } else {
            tip.pointerWasInsideTarget = false;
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
        if (tip.pointerDismissed || (win && !win.active)) {
            tip.close();
            return;
        }
        tip.closeOtherToolTips();
    }

    onOpened: {
        var win = tip.hostWindow;
        if (tip.pointerDismissed || (win && !win.active)) {
            tip.close();
            return;
        }
        tip.closeOtherToolTips();
    }

    Binding {
        target: tip
        property: "visible"
        value: false
        when: tip.pointerDismissed || (tip.hostWindow !== null && !tip.hostWindow.active)
        restoreMode: Binding.RestoreBindingOrValue
    }

    Connections {
        target: tip.hostWindow
        function onActiveChanged() {
            if (tip.hostWindow && !tip.hostWindow.active && tip.visible) {
                tip.close();
            }
        }
        function onActiveFocusItemChanged() {
            tip.resetPointerDismissal();
        }
    }

    Connections {
        target: tip.pointerTracker
        function onMoveSeqChanged() {
            tip.handlePointerMove();
        }
        function onLeaveSeqChanged() {
            if (!tip.hostWindow || tip.hostWindow.active) {
                tip.pointerWasInsideTarget = false;
                tip.dismissByPointer();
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
