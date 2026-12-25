// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// The retention timeline: which snapshots stay and which rule keeps each one. A top lane with
// every snapshot (one that goes is dashed), below it one lane per rule. The unit of a rule
// (snapshots, hour, day, week, month, year) gives the colour and the tick height of its lane,
// the kind gives its band: filled by time period, outlined by count, fading out to the left
// where the rule reaches further. A sample of the band stands before each lane name. In the top
// lane a snapshot kept by several rules takes colour and height of its finest rule, the first of
// its lanes. «now» is at the right edge. Hover or the arrow keys show date and reasons. For
// screen readers the chart is decoration: the sentence below it and «Show as List…» say the
// same.
ColumnLayout {
    id: root
    objectName: "retentionTimeline"

    // The timeline as `retentionTimelineExample` / `retentionTimelinePreview` give it.
    property var timeline: ({})
    // The list dialog, for the page's `extraDialogs`.
    readonly property alias listDialog: timelineListDialog

    readonly property var lanes: timeline && timeline.lanes ? timeline.lanes : []
    readonly property var snapshots: timeline && timeline.snapshots ? timeline.snapshots : []
    readonly property var marks: timeline && timeline.marks ? timeline.marks : []
    // The snapshot that shows its details (−1: none).
    property int current: -1

    spacing: Kirigami.Units.smallSpacing

    // A band of a lane, or its sample: filled (about 70 %) for a rule by time period, for a rule
    // by count a 1 px outline in full colour around a faint fill. `strength` dims it where it
    // fades out; the edges go where the band ends.
    component TimelineBand: Item {
        id: band
        property color bandColor: Kirigami.Theme.textColor
        property bool outlined: false
        property real strength: 1
        property bool leftEdge: true
        property bool rightEdge: true

        Rectangle {
            anchors.fill: parent
            color: band.bandColor
            opacity: (band.outlined ? 0.15 : 0.7) * band.strength
        }
        Rectangle {
            visible: band.outlined
            width: parent.width
            height: 1
            color: band.bandColor
            opacity: band.strength
        }
        Rectangle {
            visible: band.outlined
            y: parent.height - 1
            width: parent.width
            height: 1
            color: band.bandColor
            opacity: band.strength
        }
        Rectangle {
            visible: band.outlined && band.leftEdge
            width: 1
            height: parent.height
            color: band.bandColor
            opacity: band.strength
        }
        Rectangle {
            visible: band.outlined && band.rightEdge
            x: parent.width - 1
            width: 1
            height: parent.height
            color: band.bandColor
            opacity: band.strength
        }
    }

    // The colours of the units: snapshots, hour, day, week, month, year. The tick heights of
    // the units differ as well, so no unit is told apart by colour alone. Red is left out: it
    // means «would be removed». The two blues go to hour and year, which stand far apart on the
    // axis and in the order of the lanes.
    readonly property var laneColors: [
        Kirigami.Theme.textColor,
        Kirigami.Theme.activeTextColor,
        Kirigami.Theme.positiveTextColor,
        Kirigami.Theme.visitedLinkColor,
        Kirigami.Theme.neutralTextColor,
        Kirigami.Theme.linkColor
    ]

    function laneColor(lane) {
        return lane >= 0 && lane < lanes.length
            ? laneColors[lanes[lane].color % laneColors.length]
            // qml-token-allow: V-05 Fallback color for out-of-range chart lane
            : Kirigami.Theme.disabledTextColor;
    }

    function laneTickHeight(lane) {
        return lane >= 0 && lane < lanes.length ? lanes[lane].tick_height : 0.4;
    }

    onSnapshotsChanged: if (current >= snapshots.length) current = snapshots.length - 1

    Item {
        id: chart
        objectName: "retentionTimelineChart"
        Layout.fillWidth: true
        implicitHeight: (root.lanes.length + 1) * laneHeight + axisHeight
        visible: root.snapshots.length > 0

        Accessible.role: Accessible.Chart
        Accessible.name: i18n("Retention timeline")
        Accessible.ignored: true
        activeFocusOnTab: visible
        readonly property bool hovering: plotMouse.containsMouse
        readonly property bool showsDetail: root.current >= 0 && (hovering || activeFocus)

        readonly property real laneHeight: Math.round(Kirigami.Units.gridUnit * 1.5)
        // The height of a tick of the top lane at a tick height of 1.
        readonly property real topTickRoom: laneHeight - Kirigami.Units.smallSpacing
        readonly property real bandHeight: Math.max(6, Math.round(Kirigami.Units.smallSpacing * 1.5))
        // The sample of the band before each lane name.
        readonly property real sampleWidth: Math.round(Kirigami.Units.gridUnit * 0.75)
        readonly property real labelX: inset + sampleWidth + Kirigami.Units.smallSpacing
        readonly property real axisHeight: labelFont.height + Kirigami.Units.smallSpacing * 2
        readonly property var laneLabels: [i18n("All snapshots")].concat(root.lanes.map(l => l.label))
        readonly property real widestLabel: {
            var widest = 0;
            for (var i = 0; i < laneLabels.length; ++i) {
                widest = Math.max(widest, labelFont.advanceWidth(laneLabels[i]));
            }
            return widest;
        }
        // Room for the focus ring around the content.
        readonly property real inset: Kirigami.Units.smallSpacing
        // The names take at most 60 % of the width, so they stay whole in the narrow mode.
        readonly property real plotX: Math.min(labelX + widestLabel + Kirigami.Units.largeSpacing, inset + width * 0.6)
        readonly property real plotWidth: Math.max(1, width - plotX - inset * 2)

        function xOf(fraction) {
            return plotX + fraction * plotWidth;
        }

        // The snapshot nearest to the point `px` of the chart, or −1 when none is close.
        function nearest(px) {
            var best = -1;
            var bestDistance = Kirigami.Units.gridUnit;
            for (var i = 0; i < root.snapshots.length; ++i) {
                var d = Math.abs(xOf(root.snapshots[i].x) - px);
                if (d < bestDistance) {
                    best = i;
                    bestDistance = d;
                }
            }
            return best;
        }

        // Entering the chart by keyboard starts at the newest snapshot.
        onActiveFocusChanged: if (activeFocus && root.snapshots.length > 0) root.current = 0
        // Left goes back in time, right towards «now».
        Keys.onLeftPressed: root.current = Math.min(root.snapshots.length - 1, root.current + 1)
        Keys.onRightPressed: root.current = Math.max(0, root.current - 1)
        Keys.onPressed: function(event) {
            if (event.key === Qt.Key_Home) {
                root.current = 0;
                event.accepted = true;
            } else if (event.key === Qt.Key_End) {
                root.current = root.snapshots.length - 1;
                event.accepted = true;
            }
        }

        // The font of the lane names and marks as the labels resolve it.
        Controls.Label {
            id: fontProbe
            visible: false
            Accessible.ignored: true
            font: Kirigami.Theme.smallFont
        }
        FontMetrics {
            id: labelFont
            font: fontProbe.font
        }

        // The rows: the top lane and one per rule, each with its name and a base line; the rule
        // lanes with a sample of their band before the name.
        Repeater {
            model: chart.laneLabels
            delegate: Item {
                id: labelRow
                required property string modelData
                required property int index
                x: 0
                y: index * chart.laneHeight
                width: chart.width
                height: chart.laneHeight

                TimelineBand {
                    objectName: "retentionTimelineLegendBand"
                    visible: labelRow.index > 0
                    x: chart.inset
                    width: chart.sampleWidth
                    height: chart.bandHeight
                    anchors.verticalCenter: parent.verticalCenter
                    bandColor: root.laneColor(labelRow.index - 1)
                    outlined: labelRow.index > 0 && labelRow.index <= root.lanes.length
                        && !root.lanes[labelRow.index - 1].by_period
                }
                Controls.Label {
                    objectName: "retentionTimelineLaneLabel"
                    Accessible.ignored: true
                    textFormat: Text.PlainText
                    text: modelData
                    font: Kirigami.Theme.smallFont
                    x: chart.labelX
                    width: chart.plotX - chart.labelX - Kirigami.Units.smallSpacing
                    elide: Text.ElideRight
                    anchors.verticalCenter: parent.verticalCenter
                }
                Rectangle {
                    x: chart.plotX
                    width: chart.plotWidth
                    y: parent.height - 1
                    height: 1
                    // qml-token-allow: V-05 1 px chart grid divider line, not an active label
                    color: Kirigami.Theme.disabledTextColor
                    opacity: 0.4
                }
            }
        }

        // The top lane: every snapshot, in the colour and height of its finest rule; one that
        // goes is dashed. Snapshots on the same spot share a tick.
        Repeater {
            id: topTicks
            objectName: "retentionTimelineTopTicks"
            model: root.timeline && root.timeline.top_ticks ? root.timeline.top_ticks : []
            delegate: Column {
                id: topTick
                required property var modelData
                readonly property bool dashed: !modelData.keep
                // A snapshot that goes is dashed over the whole lane, so the gaps show.
                readonly property real fullHeight: chart.topTickRoom
                    * (dashed ? 1 : root.laneTickHeight(modelData.lane))
                readonly property color tickColor: root.laneColor(modelData.lane)
                x: chart.xOf(modelData.x) - 1
                y: chart.laneHeight - 1 - height
                width: 2
                height: fullHeight
                spacing: dashed ? Math.max(2, Math.round(fullHeight / 7)) : 0
                Repeater {
                    model: topTick.dashed ? 4 : 1
                    delegate: Rectangle {
                        width: 2
                        height: topTick.dashed
                            ? (topTick.fullHeight - 3 * topTick.spacing) / 4
                            : topTick.fullHeight
                        color: topTick.tickColor
                    }
                }
            }
        }

        // One lane per rule: its band and the snapshots it keeps.
        Repeater {
            id: laneRows
            objectName: "retentionTimelineLanes"
            model: root.lanes
            delegate: Item {
                id: laneRow
                required property var modelData
                required property int index
                readonly property color laneColor: root.laneColor(index)
                readonly property real tickHeight: (chart.laneHeight - chart.bandHeight - Kirigami.Units.smallSpacing) * modelData.tick_height
                readonly property real bandLeft: chart.xOf(modelData.band_from)
                readonly property real bandRight: chart.xOf(modelData.band_to)
                // Where the band fades out on the left because the rule reaches further back.
                readonly property real fadeWidth: modelData.open_left
                    ? Math.min(Kirigami.Units.gridUnit * 1.5, bandRight - bandLeft) : 0
                objectName: "retentionTimelineLane"
                x: 0
                y: (index + 1) * chart.laneHeight
                width: chart.width
                height: chart.laneHeight

                // Filled by time period, outlined by count.
                TimelineBand {
                    objectName: "retentionTimelineBand"
                    // A band no wider than its fade still ends at the newest snapshot.
                    x: Math.min(laneRow.bandLeft + laneRow.fadeWidth, laneRow.bandRight - 2)
                    width: Math.max(2, laneRow.bandRight - laneRow.bandLeft - laneRow.fadeWidth)
                    y: laneRow.height - 1 - chart.bandHeight
                    height: chart.bandHeight
                    bandColor: laneRow.laneColor
                    outlined: !laneRow.modelData.by_period
                    leftEdge: laneRow.fadeWidth <= 0
                }
                // Fading out to the left, in the same style.
                Repeater {
                    model: laneRow.fadeWidth > 0 ? 3 : 0
                    delegate: TimelineBand {
                        required property int index
                        objectName: "retentionTimelineBandFade"
                        x: laneRow.bandLeft + index * laneRow.fadeWidth / 3
                        width: laneRow.fadeWidth / 3
                        y: laneRow.height - 1 - chart.bandHeight
                        height: chart.bandHeight
                        bandColor: laneRow.laneColor
                        outlined: !laneRow.modelData.by_period
                        strength: (index + 1) / 4
                        leftEdge: false
                        rightEdge: false
                    }
                }
                Repeater {
                    model: laneRow.modelData.ticks
                    delegate: Rectangle {
                        required property var modelData
                        x: chart.xOf(modelData) - 1
                        y: laneRow.height - 1 - chart.bandHeight - height
                        width: 2
                        height: laneRow.tickHeight
                        color: laneRow.laneColor
                    }
                }
            }
        }

        // The time axis with its marks; a mark that would overlap the one right of it is left
        // out.
        Rectangle {
            x: chart.plotX
            y: (root.lanes.length + 1) * chart.laneHeight
            width: chart.plotWidth
            height: 1
            color: Kirigami.Theme.textColor
            opacity: 0.6
        }
        readonly property var markPlaces: {
            var places = [];
            var leftmost = chart.width + Kirigami.Units.largeSpacing;
            for (var i = 0; i < root.marks.length; ++i) {
                var w = Math.ceil(Math.max(labelFont.advanceWidth(root.marks[i].text), labelFont.boundingRect(root.marks[i].text).width));
                // Under the axis, not under the lane names, and clear of the focus ring.
                var left = Math.max(plotX, Math.min(chart.width - inset - w, xOf(root.marks[i].x) - w / 2));
                var fits = left + w + Kirigami.Units.largeSpacing <= leftmost;
                places.push({ left: left, shown: fits });
                if (fits) leftmost = left;
            }
            return places;
        }
        Repeater {
            model: root.marks
            delegate: Item {
                required property var modelData
                required property int index
                readonly property var place: chart.markPlaces[index] || ({ left: 0, shown: false })
                visible: place.shown
                // Below the axis, clear of the band of the last lane.
                Rectangle {
                    x: chart.xOf(modelData.x)
                    y: (root.lanes.length + 1) * chart.laneHeight
                    width: 1
                    height: Kirigami.Units.smallSpacing
                    color: Kirigami.Theme.textColor
                    opacity: 0.6
                }
                Controls.Label {
                    objectName: "retentionTimelineMark"
                    Accessible.ignored: true
                    x: Math.max(chart.plotX, Math.min(parent.place.left, chart.width - chart.inset - width))
                    y: (root.lanes.length + 1) * chart.laneHeight + Kirigami.Units.smallSpacing
                    textFormat: Text.PlainText
                    text: modelData.text
                    font: Kirigami.Theme.smallFont
                    opacity: 0.8
                }
            }
        }

        // The snapshot whose details show.
        Rectangle {
            visible: chart.showsDetail
            x: root.current >= 0 && root.current < root.snapshots.length ? chart.xOf(root.snapshots[root.current].x) - 1 : 0
            y: 0
            width: 2
            height: (root.lanes.length + 1) * chart.laneHeight
            color: Kirigami.Theme.highlightColor
            opacity: 0.5
        }

        MouseArea {
            id: plotMouse
            x: chart.plotX - Kirigami.Units.smallSpacing
            width: chart.plotWidth + Kirigami.Units.smallSpacing * 2
            height: (root.lanes.length + 1) * chart.laneHeight
            hoverEnabled: true
            acceptedButtons: Qt.NoButton
            onPositionChanged: function(mouse) {
                var n = chart.nearest(mouse.x + x);
                if (n >= 0) root.current = n;
            }
        }

        WrappedToolTip {
            objectName: "retentionTimelineDetail"
            hoverTarget: plotMouse
            focusRevision: root.current
            visible: {
                var hovered = chart.hovering;
                var focused = chart.activeFocus;
                return root.current >= 0 && (hovered || focused);
            }
            x: root.current >= 0 && root.current < root.snapshots.length
                ? Math.max(0, Math.min(chart.width - width, chart.xOf(root.snapshots[root.current].x) - width / 2))
                : 0
            y: -height - Kirigami.Units.smallSpacing
            text: root.current >= 0 && root.current < root.snapshots.length
                ? root.snapshots[root.current].time_text + "\n" + root.snapshots[root.current].detail
                : ""
        }

        FocusRing {
            target: chart
        }
    }

    // The sentence with «Show as List…» beside it: the page keeps its height for the rules.
    RowLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.largeSpacing

        Controls.Label {
            objectName: "retentionTimelineSentence"
            Layout.fillWidth: true
            textFormat: Text.PlainText
            text: root.timeline && root.timeline.sentence ? root.timeline.sentence : ""
            wrapMode: Text.WordWrap
            visible: text !== ""
        }

        Controls.Button {
            objectName: "retentionTimelineListButton"
            Layout.alignment: Qt.AlignTop
            text: i18n("Show as List…")
            icon.name: "view-list-details-symbolic"
            visible: root.snapshots.length > 0
            Accessible.name: text
            onClicked: timelineListDialog.open()
        }
    }

    Kirigami.Dialog {
        id: timelineListDialog
        objectName: "retentionTimelineListDialog"
        title: i18n("Snapshots on the Timeline")
        standardButtons: Kirigami.Dialog.Close
        // Narrower than the window, so the dialog never has to shrink its content. Centred
        // without the move animation: a height that grows while the header and the buttons are
        // laid out would move the dialog as it centres itself.
        preferredWidth: Math.min(Kirigami.Units.gridUnit * 28, root.Window.width - Kirigami.Units.gridUnit * 4)
        y: parent ? Math.round((parent.height - height) / 2) : 0
        onOpened: timelineList.forceActiveFocus(Qt.TabFocusReason)

        // The list in a frame: the dialog would otherwise take the height of the list's rows.
        Item {
            implicitWidth: timelineListDialog.preferredWidth
            implicitHeight: Math.min(Kirigami.Units.gridUnit * 16, root.Window.height - Kirigami.Units.gridUnit * 10)

            KeyboardList {
                id: timelineList
                objectName: "retentionTimelineList"
                anchors.fill: parent
                clip: true
                model: root.snapshots
                Controls.ScrollBar.vertical: Controls.ScrollBar {}
                Accessible.name: i18n("Snapshots on the Timeline")
                delegate: Controls.ItemDelegate {
                    id: listRow
                    required property var modelData
                    width: ListView.view.width
                    focusPolicy: Qt.ClickFocus
                    readonly property bool shownSelected: highlighted || down
                    text: modelData.time_text + " — " + modelData.detail
                    Accessible.name: text

                    FocusRing {
                        target: listRow
                    }

                    contentItem: RowLayout {
                        spacing: Kirigami.Units.smallSpacing
                        Kirigami.Icon {
                            source: listRow.modelData.keep ? "emblem-ok-symbolic" : "edit-delete-symbolic"
                            color: listRow.shownSelected
                                ? Kirigami.Theme.highlightedTextColor
                                : (listRow.modelData.keep ? Kirigami.Theme.positiveTextColor : Kirigami.Theme.negativeTextColor)
                            selected: listRow.shownSelected
                            Layout.preferredWidth: Kirigami.Units.iconSizes.small
                            Layout.preferredHeight: Kirigami.Units.iconSizes.small
                        }
                        Controls.Label {
                            textFormat: Text.PlainText
                            text: listRow.modelData.time_text
                            font: Kirigami.Theme.fixedWidthFont
                            color: listRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                        }
                        Controls.Label {
                            textFormat: Text.PlainText
                            text: listRow.modelData.detail
                            color: listRow.shownSelected ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                            elide: Text.ElideRight
                            Layout.fillWidth: true
                        }
                    }
                }
            }
        }
    }
}
