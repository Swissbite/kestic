// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Short notes after an action («Schedule saved»), stacked at the bottom of the window: above the
// window's tab bar (the host lies in the window's content) and above the bottom bar of the pages
// on screen, the newest at the bottom. Notes never overlap; the oldest goes when a fourth comes.
Item {
    id: host

    // The page rows whose pages may carry a bar at their bottom.
    property var pageRows: []
    // How long a note stays, in milliseconds.
    property int timeout: 5000
    readonly property int maximumCount: 3
    readonly property alias count: toastModel.count

    // The tallest visible bottom bar of the pages on screen.
    readonly property real bottomInset: {
        var inset = 0;
        for (var r = 0; r < host.pageRows.length; ++r) {
            var row = host.pageRows[r];
            if (!row || !row.visible) continue;
            var pages = row.layers.depth > 1 ? [row.layers.currentItem] : row.items;
            for (var i = 0; i < pages.length; ++i) {
                var bar = pages[i] ? pages[i].footer : null;
                if (pages[i] && pages[i].visible && bar && bar.visible) {
                    inset = Math.max(inset, bar.height);
                }
            }
        }
        return inset;
    }

    function show(message) {
        if (message === undefined || message === "") return;
        toastModel.append({ message: message });
        while (toastModel.count > host.maximumCount) {
            toastModel.remove(0);
        }
    }

    ListModel {
        id: toastModel
    }

    Column {
        id: toastColumn
        objectName: "toastColumn"
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: host.bottomInset + Kirigami.Units.largeSpacing
        width: Math.min(host.width - Kirigami.Units.gridUnit * 2, Kirigami.Units.gridUnit * 30)
        spacing: Kirigami.Units.smallSpacing

        Repeater {
            model: toastModel

            delegate: Controls.Control {
                id: toast

                required property int index
                required property string message

                objectName: "toast_" + index
                anchors.horizontalCenter: parent.horizontalCenter
                width: Math.min(toastColumn.width, implicitWidth)
                padding: Kirigami.Units.largeSpacing
                Kirigami.Theme.colorSet: Kirigami.Theme.Complementary
                Kirigami.Theme.inherit: false
                Accessible.role: Accessible.AlertMessage
                Accessible.name: message

                background: Rectangle {
                    radius: Kirigami.Units.cornerRadius
                    color: Kirigami.Theme.backgroundColor
                    opacity: 0.95
                }

                contentItem: Controls.Label {
                    objectName: "toastText"
                    text: toast.message
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                    color: Kirigami.Theme.textColor
                }

                Timer {
                    running: true
                    interval: host.timeout
                    onTriggered: toastModel.remove(toast.index)
                }
            }
        }
    }
}
