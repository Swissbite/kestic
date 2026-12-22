// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// «Step 1 of 3» with a progress bar at the top of a wizard.
RowLayout {
    id: progress

    required property int step
    required property int totalSteps
    property string stepName: ""
    property string labelObjectName: ""

    Layout.fillWidth: true
    spacing: Kirigami.Units.mediumSpacing

    Controls.Label {
        id: progressLabel
        objectName: progress.labelObjectName
        textFormat: Text.PlainText
        text: progress.stepName !== ""
            ? i18n("Step %1 of %2 · %3", progress.step, progress.totalSteps, progress.stepName)
            : i18n("Step %1 of %2", progress.step, progress.totalSteps)
        font.bold: true
    }

    Controls.ProgressBar {
        objectName: "wizardProgressBar"
        Accessible.role: Accessible.ProgressBar
        Accessible.name: progressLabel.text + " · " + Texts.percent(Math.round((progress.step / Math.max(1, progress.totalSteps)) * 100))
        // Fusion leaves the bar 0 px high and draws nothing; 6 px is the bar of Breeze.
        Layout.minimumHeight: topInset + bottomInset + Math.round(Kirigami.Units.smallSpacing * 1.5)
        from: 0
        to: progress.totalSteps
        value: progress.step
        Layout.fillWidth: true
    }
}
