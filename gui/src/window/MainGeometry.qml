// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import net.daester.kestic 1.0

// Startup window geometry restoration and debounced persistence for `Main.qml`.
QtObject {
    id: geometry

    required property var rootWindow
    required property var appBackend

    readonly property var startGeometry: rootWindow.parseJsonOr(
        appBackend.startupWindowGeometry(
            Qt.platform.pluginName,
            rootWindow.minimumWidth,
            rootWindow.minimumHeight,
            1180,
            740
        ),
        ({})
    )
    property bool startGeometryApplied: false

    property Binding widthBinding: Binding {
        target: geometry.rootWindow
        property: "width"
        when: !geometry.startGeometryApplied && geometry.startGeometry.width !== undefined
        value: geometry.startGeometry.width
        restoreMode: Binding.RestoreNone
    }

    property Binding heightBinding: Binding {
        target: geometry.rootWindow
        property: "height"
        when: !geometry.startGeometryApplied && geometry.startGeometry.height !== undefined
        value: geometry.startGeometry.height
        restoreMode: Binding.RestoreNone
    }

    property Binding xBinding: Binding {
        target: geometry.rootWindow
        property: "x"
        when: !geometry.startGeometryApplied && geometry.startGeometry.x !== undefined
        value: geometry.startGeometry.x
        restoreMode: Binding.RestoreNone
    }

    property Binding yBinding: Binding {
        target: geometry.rootWindow
        property: "y"
        when: !geometry.startGeometryApplied && geometry.startGeometry.y !== undefined
        value: geometry.startGeometry.y
        restoreMode: Binding.RestoreNone
    }

    function saveWindowGeometry() {
        if (!startGeometryApplied || rootWindow.visibility !== Window.Windowed) {
            return;
        }
        appBackend.saveWindowGeometry(
            Qt.platform.pluginName,
            rootWindow.width,
            rootWindow.height,
            rootWindow.x,
            rootWindow.y
        );
    }

    function scheduleSave() {
        if (startGeometryApplied) {
            saveTimer.restart();
        }
    }

    function stopSaveTimer() {
        saveTimer.stop();
    }

    property Timer saveTimer: Timer {
        interval: 500
        onTriggered: geometry.saveWindowGeometry()
    }

    property Connections appConnections: Connections {
        target: Qt.application
        function onAboutToQuit() {
            geometry.saveWindowGeometry();
        }
    }
}
