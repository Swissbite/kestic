// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// Why a form field is refused, below the field: in the negative colour and wrapped to the width
// of the form. While it shows, a screen reader reads it as the description of `field`; otherwise
// the field keeps its placeholder as the description.
Controls.Label {
    id: error

    property Item field: null
    readonly property string fieldDescription: error.visible && error.text.length > 0
        ? error.text
        : (error.field && error.field.placeholderText ? error.field.placeholderText : "")

    color: Kirigami.Theme.negativeTextColor
    wrapMode: Text.Wrap
    Layout.fillWidth: true

    function describeField() {
        if (error.field) error.field.Accessible.description = error.fieldDescription;
    }
    onFieldDescriptionChanged: describeField()
    onFieldChanged: describeField()
    Component.onCompleted: describeField()
}
