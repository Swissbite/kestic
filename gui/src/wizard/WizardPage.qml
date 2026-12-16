// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// Base of the wizard pages: asks before leaving when something is entered, and has the
// footer with Back, its own buttons and Cancel at the trailing edge. A wizard sets `hasInput`, `canGoBack`, the discard dialog
// texts and puts its own buttons into `footerButtons`.
Kirigami.ScrollablePage {
    id: wizard

    required property var rootWindow

    // Something is entered that closing the wizard would lose.
    property bool hasInput: false
    property bool canGoBack: false
    // While the wizard saves, or once it shows the result of saving, it cannot be left by Back,
    // Cancel or Escape: the wizard's own buttons end it.
    property bool locked: false
    property string discardTitle: ""
    property string discardObjectName: ""
    property alias footerButtons: stepButtons.data

    // The step the wizard shows; its first control takes the focus when the step appears.
    property int shownStep: 0

    signal backClicked()
    // A click on a button of the step that is locked because the step is not complete yet: a
    // try to go on, so the step can show what is missing.
    signal lockedButtonClicked()

    onShownStepChanged: stepFocusTimer.restart()
    Component.onCompleted: stepFocusTimer.restart()

    function firstControl(item) {
        if (!item || !item.visible) return null;
        if (item.enabled && item.activeFocusOnTab) return item;
        for (var i = 0; i < item.children.length; ++i) {
            var found = firstControl(item.children[i]);
            if (found) return found;
        }
        return null;
    }

    function isDescendantOf(item, ancestor) {
        for (var cur = item; cur; cur = cur.parent) {
            if (cur === ancestor) return true;
        }
        return false;
    }

    // The wizard arrives in a layer and a step builds its fields after it changed, so the focus
    // waits a few ticks for the first control of the step.
    Timer {
        id: stepFocusTimer
        interval: 35
        repeat: true
        property int ticks: 0
        onRunningChanged: if (running) ticks = 4
        onTriggered: {
            var currentFocus = wizard.rootWindow ? wizard.rootWindow.activeFocusItem : null;
            if (currentFocus && currentFocus.visible && wizard.isDescendantOf(currentFocus, wizard.flickable.contentItem)) {
                stop();
                return;
            }
            var first = wizard.firstControl(wizard.flickable.contentItem) || wizard.firstControl(wizard.footer);
            if (first) {
                first.forceActiveFocus(Qt.TabFocusReason);
            }
            ticks -= 1;
            if (first || ticks <= 0) stop();
        }
    }

    onBackRequested: function(event) {
        if (locked) {
            event.accepted = true;
        } else if (hasInput) {
            event.accepted = true;
            discardDialog.open();
        }
    }

    function handleEscape() {
        if (rootWindow.closeIfOpen(discardDialog)) return true;
        if (locked) return true;
        if (hasInput) {
            discardDialog.open();
            return true;
        }
        return false;
    }

    Kirigami.PromptDialog {
        id: discardDialog
        objectName: wizard.discardObjectName
        // The prompt removes or discards something: «Cancel» takes the focus.
        readonly property bool cancelTakesFocus: true
        title: wizard.discardTitle
        subtitle: Texts.label("nothing_created_yet")
        standardButtons: Kirigami.Dialog.Discard | Kirigami.Dialog.Cancel
        onDiscarded: wizard.rootWindow.closeWizardLayer()
    }

    footer: Controls.ToolBar {
        objectName: "wizardFooter"
        leftPadding: Kirigami.Units.largeSpacing
        rightPadding: Kirigami.Units.largeSpacing
        contentItem: Item {
            id: footerRow
            implicitHeight: footerRowLayout.implicitHeight

            // A disabled button takes no click; the click reaches this row.
            TapHandler {
                onTapped: function(eventPoint) {
                    var at = stepButtons.mapFromItem(footerRow, eventPoint.position.x, eventPoint.position.y);
                    var button = stepButtons.childAt(at.x, at.y);
                    if (button && button.visible && !button.enabled) {
                        wizard.lockedButtonClicked();
                    }
                }
            }

            RowLayout {
                id: footerRowLayout
                anchors.fill: parent
                spacing: Kirigami.Units.smallSpacing

                Item {
                    Layout.fillWidth: true
                }

                Flow {
                    id: footerFlow
                    readonly property real totalLeadingWidth:
                        (backBtn.visible ? backBtn.implicitWidth + spacing : 0)
                        + stepButtons.contentButtonsWidth
                    readonly property real maxFlowWidth: Math.max(0, footerRow.width
                        - (cancelBtn.visible ? cancelBtn.implicitWidth + footerRowLayout.spacing * 2 : 0))
                    Layout.preferredWidth: Math.min(totalLeadingWidth, maxFlowWidth)
                    Layout.maximumWidth: maxFlowWidth
                    spacing: Kirigami.Units.smallSpacing

                    Controls.Button {
                        id: backBtn
                        text: Texts.label("back")
                        visible: wizard.canGoBack && !wizard.locked
                        Accessible.name: text
                        onClicked: wizard.backClicked()
                    }

                    Flow {
                        id: stepButtons
                        readonly property real contentButtonsWidth: {
                            var total = 0;
                            var count = 0;
                            for (var i = 0; i < children.length; ++i) {
                                var c = children[i];
                                if (c && c.visible) {
                                    if (count > 0) total += spacing;
                                    total += c.implicitWidth;
                                    count += 1;
                                }
                            }
                            return total;
                        }
                        width: Math.min(contentButtonsWidth, footerFlow.Layout.maximumWidth)
                        spacing: Kirigami.Units.smallSpacing
                    }
                }

                Controls.Button {
                    id: cancelBtn
                    objectName: "wizardCancelButton"
                    text: Texts.label("cancel")
                    visible: !wizard.locked
                    Layout.alignment: Qt.AlignBottom
                    Accessible.name: text
                    onClicked: {
                        if (wizard.hasInput) {
                            discardDialog.open();
                        } else {
                            wizard.rootWindow.closeWizardLayer();
                        }
                    }
                }
            }
        }
    }
}
