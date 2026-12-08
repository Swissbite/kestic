// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// The chevron at the end of a list row that leads on. A text glyph, so it takes the colour of
// the row's text on every platform (an icon is recoloured only by Plasma's icon loader); on the
// highlighted row it has the colour of highlighted text. Right to left, it points to the left.
Controls.Label {
    // Whether the row is highlighted.
    property bool onSelection: false

    text: Qt.application.layoutDirection === Qt.RightToLeft ? "‹" : "›"
    color: onSelection ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
    // qml-token-allow: V-03 Text glyph sized to Kirigami.Units.iconSizes.small
    font.pixelSize: Kirigami.Units.iconSizes.small * 1.5
    horizontalAlignment: Text.AlignHCenter
    verticalAlignment: Text.AlignVCenter
    Layout.preferredWidth: Kirigami.Units.iconSizes.small
    Layout.preferredHeight: Kirigami.Units.iconSizes.small
    Accessible.ignored: true
}
