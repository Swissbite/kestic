// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S29 smoke scenes: the retention timeline on the retention page and in its preview.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m6.h"
#include <QAccessible>
#include <QColor>
#include <QIcon>
#include <QJsonDocument>
#include <QQmlContext>
#include <QQmlExpression>
#include <QSet>
#include <QVariantList>
#include <QVariantMap>
#include <utility>

namespace kestic::smoke {

namespace {

QQuickItem* item(QQuickWindow* w, const char* name) {
    return lookup(w, name);
}

QVariantMap timeline_of(QQuickItem* timeline) {
    return timeline ? timeline->property("timeline").toMap() : QVariantMap();
}

int lane_count(QQuickItem* timeline) {
    return timeline_of(timeline).value(QStringLiteral("lanes")).toList().size();
}

QString sentence_of(QQuickItem* timeline) {
    return timeline_of(timeline).value(QStringLiteral("sentence")).toString();
}

QString text_of(QQuickItem* label) {
    return label ? label->property("text").toString() : QString();
}

// The colour `name` of the Kirigami theme as `item` sees it.
QColor theme_color(QQuickItem* item, const char* name) {
    QQmlExpression expr(qmlContext(item), item, QStringLiteral("Kirigami.Theme.%1").arg(QLatin1String(name)));
    return expr.evaluate().value<QColor>();
}

// The visual descendants of `root` (itself included) whose objectName is `name`.
QList<QQuickItem*> descendants_named(QQuickItem* root, const QString& name) {
    QList<QQuickItem*> all;
    collect_visual_descendants(root, all);
    QList<QQuickItem*> out;
    for (QQuickItem* it : std::as_const(all)) {
        if (it->objectName() == name) out.append(it);
    }
    return out;
}

// Every object the accessibility tree of `window` exposes.
QSet<QObject*> accessible_objects(QQuickWindow* window) {
    if (!QAccessible::isActive()) {
        QAccessible::setActive(true);
    }
    QSet<QObject*> out;
    QList<QAccessibleInterface*> todo;
    if (QAccessibleInterface* root = QAccessible::queryAccessibleInterface(window)) {
        todo.append(root);
    }
    while (!todo.isEmpty()) {
        QAccessibleInterface* iface = todo.takeLast();
        if (iface->object()) out.insert(iface->object());
        for (int i = 0; i < iface->childCount(); ++i) {
            if (QAccessibleInterface* child = iface->child(i)) todo.append(child);
        }
    }
    return out;
}

// The dark runs (`KESTIC_SMOKE_ICON_THEME`) use the icons of Breeze Dark, as Plasma does with
// that colour scheme: 0, or `code`.
int icon_theme_checks(int code) {
    const QString icon_theme = qEnvironmentVariable("KESTIC_SMOKE_ICON_THEME");
    if (!icon_theme.isEmpty()) {
        CHECK_EQ(code, QIcon::themeName(), icon_theme, "the icon theme of the colour scheme");
    }
    return 0;
}

// Clicks the check box `name` of the retention table and waits until the timeline has
// `lanes` lanes and another sentence than `before`.
bool toggle_rule(QQuickWindow* w, const char* name, QQuickItem* timeline, int lanes, const QString& before) {
    QQuickItem* check = item(w, name);
    if (!check || !click_ui_item(w, check, name)) return false;
    return wait_until([&] { return lane_count(timeline) == lanes && sentence_of(timeline) != before; }, 3000);
}

// AC-M6-29-1 (b), -4, -5: the timeline of the retention page with the standard rules: the
// chart, its lanes, bands and marks, the details on focus and hover, the sentence, «Show as
// List…» and the chart hidden from screen readers; then it follows changes of the rules.
int timeline_example_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    CHECK_RC(icon_theme_checks(2940));
    QQuickItem* page = open_backup_editor(w, "editRetentionRow", "backupRetentionPage");
    CHECK(2900, page != nullptr, "the retention page did not open");
    QQuickItem* timeline = item(w, "retentionTimeline");
    QQuickItem* chart = item(w, "retentionTimelineChart");
    CHECK2(2901, timeline != nullptr, chart != nullptr, "the timeline is missing");
    CHECK(2902, wait_until([&] { return chart->isVisible() && chart->height() > 0 && lane_count(timeline) == 3; }, 3000),
          "(b) three lanes for 7 daily, 4 weekly, 12 monthly");
    w->grabWindow();

    // AC-M6-45-2 (a): the preset names how far back it reaches.
    QQuickItem* preset_combo = item(w, "retentionPresetCombo");
    CHECK(3191, preset_combo != nullptr, "the preset is missing");
    const QString preset_text = preset_combo->property("currentText").toString();
    const QString reach = lang == QLatin1String("de") ? QStringLiteral("reicht etwa 1 Jahr zurück")
                                                       : QStringLiteral("reaches back about 1 year");
    CHECK(3192, preset_text.contains(reach), "(a) the standard preset names its reach");

    // AC-M6-29-4 (b): the three standard rules are three units: a colour and a tick height each.
    const QList<QQuickItem*> lanes = descendants_named(chart, QStringLiteral("retentionTimelineLane"));
    CHECK(2903, lanes.size() == 3, "(b) one lane item per rule");
    QSet<QRgb> colors;
    QSet<int> heights;
    for (QQuickItem* lane : lanes) {
        colors.insert(lane->property("laneColor").value<QColor>().rgba());
        heights.insert(qRound(lane->property("tickHeight").toDouble() * 10));
        // AC-M6-29-4 (c): the band of a rule by count, from the newest snapshot back.
        const QList<QQuickItem*> bands = descendants_named(lane, QStringLiteral("retentionTimelineBand"));
        CHECK2(2904, bands.size() == 1, bands.value(0) && bands.value(0)->isVisible() && bands.value(0)->width() > 2,
               "(c) a band per lane");
    }
    CHECK(2905, colors.size() == 3, "(b) a colour per unit");
    CHECK(2906, heights.size() == 3, "(b) a tick height per unit");

    // AC-M6-29-4 (d): the top lane has every snapshot that stays.
    const int kept = timeline_of(timeline).value(QStringLiteral("kept")).toInt();
    QObject* top = lookup<QObject>(w, "retentionTimelineTopTicks");
    CHECK2(2907, top != nullptr, top && top->property("count").toInt() == kept, "(d) the top lane shows every snapshot");
    CHECK(2908, kept > 10, "the example keeps snapshots");

    // AC-M6-29-4 (a): «now» at the right edge, the marks right to left.
    const QList<QQuickItem*> marks = descendants_named(chart, QStringLiteral("retentionTimelineMark"));
    CHECK(2909, !marks.isEmpty(), "(a) the axis has marks");
    const QString now = lang == QLatin1String("de") ? QStringLiteral("jetzt") : QStringLiteral("now");
    QQuickItem* now_mark = nullptr;
    for (QQuickItem* mark : marks) {
        if (text_of(mark) == now) now_mark = mark;
    }
    CHECK(2910, now_mark && now_mark->isVisible(), "(a) the axis shows «now»");
    // At the right edge, inside the room left for the focus ring.
    const double inset = chart->property("inset").toDouble();
    CHECK(2939, inset > 0.0, "the chart leaves room for the focus ring");
    CHECK(2911, scene_x(now_mark) + now_mark->width() >= scene_x(chart) + chart->width() - inset - 2.0
              && scene_x(now_mark) + now_mark->width() <= scene_x(chart) + chart->width() - inset + 0.5,
          qPrintable(QStringLiteral("(a) «now» stands at the right edge: label %1 + %2, chart %3 + %4")
              .arg(scene_x(now_mark)).arg(now_mark->width()).arg(scene_x(chart)).arg(chart->width())
              + QStringLiteral(" plot %1 + %2 places %3").arg(chart->property("plotX").toDouble()).arg(chart->property("plotWidth").toDouble())
              .arg(QString::fromUtf8(QJsonDocument::fromVariant(chart->property("markPlaces")).toJson(QJsonDocument::Compact)))));
    int shown = 0;
    for (QQuickItem* mark : marks) {
        if (mark == now_mark || !mark->isVisible() || !mark->parentItem()->isVisible()) continue;
        shown += 1;
        CHECK(2912, scene_x(mark) + mark->width() <= scene_x(now_mark), "(a) older marks stand left of «now»");
    }
    CHECK(2937, shown >= 2, "(a) the axis shows older marks too");

    // AC-M6-29-5 (a), (b): the sentence below the chart and «Show as List…».
    QQuickItem* sentence = item(w, "retentionTimelineSentence");
    CHECK2(2913, sentence && sentence->isVisible(), text_of(sentence) == sentence_of(timeline), "(a) the sentence shows");
    CHECK(2914, text_of(sentence).contains(QString::number(kept)), "(a) the sentence gives the numbers");
    CHECK(2915, scene_y(sentence) >= scene_y(chart) + chart->height() - 0.5, "(a) the sentence stands below the chart");
    // AC-M6-29-5 (c): the chart, with everything in it, is no part of the accessibility tree; the
    // sentence is.
    const QSet<QObject*> exposed = accessible_objects(w);
    QList<QQuickItem*> in_chart;
    collect_visual_descendants(chart, in_chart);
    in_chart.append(chart);
    for (QQuickItem* it : std::as_const(in_chart)) {
        CHECK(2916, !exposed.contains(it), "(c) the chart is decoration for screen readers");
    }
    CHECK(2917, exposed.contains(sentence), "(a) the sentence is read");

    QQuickItem* list_button = item(w, "retentionTimelineListButton");
    CHECK(2918, list_button && list_button->isVisible(), "(b) «Show as List…» is there");
    show_on_page(w, "backupRetentionPage", list_button);
    CHECK(2919, click_ui_item(w, list_button, "retentionTimelineListButton"), "(b) «Show as List…» did not click");
    QObject* dialog = lookup<QObject>(w, "retentionTimelineListDialog");
    CHECK(2920, wait_until([&] { return is_open(dialog); }, 3000), "(b) the list did not open");
    QObject* list = lookup<QObject>(w, "retentionTimelineList");
    CHECK(2921, list && wait_until([&] { return list->property("count").toInt() == kept; }, 2000),
          "(b) the list has every snapshot of the timeline");
    CHECK_RC(shot(w, other_shot(out_path, "m6-timeline-example", "m6-timeline-list"), 2922));
    send_key(w, Qt::Key_Escape);
    CHECK(2923, wait_until([&] { return is_closed(dialog); }, 3000), "Escape did not close the list");

    // AC-M6-29-4 (e): keyboard focus shows date and reasons of the newest snapshot; Left goes
    // back to the next older one. The pointer leaves the page first: hovering the chart would
    // show the snapshot under it.
    send_mouse(w, QPointF(1, 1), Qt::NoButton, QEvent::MouseMove, 20);
    show_on_page(w, "backupRetentionPage", chart);
    CHECK(2924, tab_until_object(w, QStringLiteral("retentionTimelineChart"), 60) != nullptr, "(e) Tab did not reach the chart");
    QObject* detail = lookup<QObject>(w, "retentionTimelineDetail");
    const QVariantList snaps = timeline_of(timeline).value(QStringLiteral("snapshots")).toList();
    auto detail_of = [&](int n) {
        const QVariantMap s = snaps.value(n).toMap();
        return s.value(QStringLiteral("time_text")).toString() + QLatin1Char('\n') + s.value(QStringLiteral("detail")).toString();
    };
    CHECK(2925, detail && wait_until([&] { return is_open(detail); }, 2000), "(e) focus shows no details");
    CHECK_EQ(2926, detail->property("text").toString(), detail_of(0), "(e) the details of the newest snapshot");
    const QString newest_reasons = snaps.value(0).toMap().value(QStringLiteral("detail")).toString();
    CHECK(2927, newest_reasons.count(QLatin1Char(',')) == 2, "(e) the newest counts for all three rules");
    w->grabWindow();
    CHECK_RC(shot(w, out_path, 2928));
    // Issue #802: pointer movement outside chart dismisses detail tooltip, moving over the
    // non-interactive left legend labels inside chart keeps it dismissed, and Left arrow reopens it.
    send_mouse(w, QPointF(25, 25), Qt::NoButton, QEvent::MouseMove, 20);
    CHECK(27690, wait_until([&] { return is_closed(detail); }, 1000),
          "Issue #802: pointer movement outside retentionTimelineChart did not dismiss detail tooltip");
    send_mouse(w, chart->mapToScene(QPointF(8.0, 20.0)), Qt::NoButton, QEvent::MouseMove, 20);
    // quiet window: verify hovering left legend column outside plotMouse does not reopen detail tooltip
    wait_ms(700);
    CHECK(27695, is_closed(detail),
          "Issue #802: hovering legend labels outside plotMouse falsely reopened retentionTimelineDetail");
    send_key(w, Qt::Key_Left);
    CHECK(27691, wait_until([&] { return is_open(detail); }, 3000),
          "Issue #802: Left arrow did not reopen retentionTimelineDetail after pointer dismissal");
    CHECK(2929, wait_until([&] { return detail->property("text").toString() == detail_of(1); }, 2000),
          "(e) Left shows the next older snapshot");
    // Hover over the third snapshot shows its details.
    const double plot_x = chart->property("plotX").toDouble();
    const double plot_w = chart->property("plotWidth").toDouble();
    const double x3 = snaps.value(2).toMap().value(QStringLiteral("x")).toDouble();
    const QPointF at = chart->mapToScene(QPointF(plot_x + x3 * plot_w, chart->property("laneHeight").toDouble() / 2));
    send_mouse(w, at, Qt::NoButton, QEvent::MouseMove, 20);
    CHECK(2930, wait_until([&] { return detail->property("text").toString() == detail_of(2); }, 2000),
          "(e) hover shows the snapshot under the pointer");

    // AC-M6-29-1 (b): every change of the rules changes the timeline.
    QString before = sentence_of(timeline);
    show_on_page(w, "backupRetentionPage", item(w, "keepYearlyCheck"));
    CHECK(2931, toggle_rule(w, "keepYearlyCheck", timeline, 4, before), "(b) switching yearly on adds its lane");
    // AC-M6-28-1 (c) with the timeline: at the default size the page with four rules (as the
    // preset «Long») still does not scroll.
    if (w->width() == 1180 && w->height() == 740) {
        QQuickItem* flick = qvariant_cast<QQuickItem*>(page->property("flickable"));
        w->grabWindow();
        CHECK(2938, flick && flick->property("contentHeight").toDouble() <= flick->height() + 0.5,
              qPrintable(QStringLiteral("AC-M6-28-1 (c): the page scrolls with four rules: content %1 px, page %2 px")
                  .arg(flick ? flick->property("contentHeight").toDouble() : -1).arg(flick ? flick->height() : -1)));
    }
    before = sentence_of(timeline);
    show_on_page(w, "backupRetentionPage", item(w, "withinDailyCheck"));
    CHECK(2932, toggle_rule(w, "withinDailyCheck", timeline, 5, before), "(b) a rule by period adds its lane");
    const QVariantList lanes_now = timeline_of(timeline).value(QStringLiteral("lanes")).toList();
    CHECK(2933, lanes_now.value(1).toMap().value(QStringLiteral("by_period")).toBool(), "(c) the band of a rule by period");
    before = sentence_of(timeline);
    show_on_page(w, "backupRetentionPage", item(w, "keepMonthlyCheck"));
    CHECK(2934, toggle_rule(w, "keepMonthlyCheck", timeline, 4, before), "(b) switching monthly off removes its lane");
    CHECK_EQ(2935, text_of(sentence), sentence_of(timeline), "(b) the sentence follows");
    show_on_page(w, "backupRetentionPage", chart);
    // The details of the last hover have faded out.
    wait_until([&] { return is_closed(detail); }, 2000);
    return shot(w, other_shot(out_path, "m6-timeline-example", "m6-timeline-changed"), 2936);
}

// AC-M6-29-4 (b): eight rules, among them «7 daily» and «daily within 14 days»: the unit gives a
// lane its colour and tick height, the kind its band (filled by time period, outlined by count,
// no gaps where it fades out), the lanes stand by unit from fine to coarse with the rule by
// count first, a sample of the band stands before every lane name and the help text explains
// the bands.
int timeline_units_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    CHECK_RC(icon_theme_checks(2989));
    QQuickItem* page = open_backup_editor(w, "editRetentionRow", "backupRetentionPage");
    CHECK(2965, page != nullptr, "the retention page did not open");
    QQuickItem* timeline = item(w, "retentionTimeline");
    QQuickItem* chart = item(w, "retentionTimelineChart");
    CHECK2(2966, timeline != nullptr, chart != nullptr, "the timeline is missing");
    CHECK(2967, wait_until([&] { return chart->isVisible() && lane_count(timeline) == 3; }, 3000),
          "three lanes for the standard rules");
    // With their default amounts: 10 last, 24 hourly, daily within 14 days, monthly within a
    // year, 5 yearly.
    int lanes_now = 3;
    for (const char* name : { "keepLastCheck", "keepHourlyCheck", "withinDailyCheck", "withinMonthlyCheck", "keepYearlyCheck" }) {
        QQuickItem* check = item(w, name);
        show_on_page(w, "backupRetentionPage", check);
        lanes_now += 1;
        CHECK(2968, check && click_ui_item(w, check, name)
                  && wait_until([&] { return lane_count(timeline) == lanes_now; }, 3000),
              qPrintable(QStringLiteral("switching %1 on adds a lane").arg(QLatin1String(name))));
    }

    const QVariantList data = timeline_of(timeline).value(QStringLiteral("lanes")).toList();
    QStringList rules;
    for (const QVariant& lane : data) rules.append(lane.toMap().value(QStringLiteral("rule")).toString());
    CHECK_EQ(2969, rules.join(QLatin1Char(',')),
             QStringLiteral("keep_last,keep_hourly,keep_daily,keep_within_daily,keep_weekly,keep_monthly,keep_within_monthly,keep_yearly"),
             "(b) the lanes by unit from fine to coarse, count before period");
    // The unit of each lane in that order: snapshots, hour, day, day, week, month, month, year.
    const QList<int> units = { 0, 1, 2, 2, 3, 4, 4, 5 };

    w->grabWindow();
    const QList<QQuickItem*> lanes = descendants_named(chart, QStringLiteral("retentionTimelineLane"));
    CHECK(2970, lanes.size() == 8, "(b) a lane item per rule");
    QList<QRgb> colors;
    QList<double> heights;
    for (int i = 0; i < lanes.size(); ++i) {
        QQuickItem* lane = lanes.at(i);
        colors.append(lane->property("laneColor").value<QColor>().rgba());
        heights.append(lane->property("tickHeight").toDouble());
        const bool by_period = data.value(i).toMap().value(QStringLiteral("by_period")).toBool();
        const QList<QQuickItem*> bands = descendants_named(lane, QStringLiteral("retentionTimelineBand"));
        CHECK(2971, bands.size() == 1, qPrintable(QStringLiteral("(b) lane %1 has one band").arg(rules.value(i))));
        CHECK2(2988, bands.at(0)->isVisible(), bands.at(0)->width() > 2,
               qPrintable(QStringLiteral("(b) the band of %1 shows").arg(rules.value(i))));
        CHECK_EQ(2972, bands.at(0)->property("outlined").toBool() ? QStringLiteral("outlined") : QStringLiteral("filled"),
                 by_period ? QStringLiteral("filled") : QStringLiteral("outlined"),
                 qPrintable(QStringLiteral("(b) the band of %1 shows its kind").arg(rules.value(i))));
        CHECK(2973, bands.at(0)->height() >= 6.0,
              qPrintable(QStringLiteral("(b) the band of %1 is %2 px high").arg(rules.value(i)).arg(bands.at(0)->height())));
        // Where the band fades out, its pieces join without gaps: no dashed band.
        const QList<QQuickItem*> fade = descendants_named(lane, QStringLiteral("retentionTimelineBandFade"));
        double right = fade.isEmpty() ? bands.at(0)->x() : fade.at(0)->x();
        for (QQuickItem* piece : fade) {
            CHECK(2974, qAbs(piece->x() - right) < 0.5,
                  qPrintable(QStringLiteral("(b) the band of %1 fades out without gaps").arg(rules.value(i))));
            CHECK(2990, piece->property("outlined").toBool() != by_period,
                  qPrintable(QStringLiteral("(b) the band of %1 fades out in its kind").arg(rules.value(i))));
            right = piece->x() + piece->width();
        }
        CHECK(2975, qAbs(bands.at(0)->x() - right) < 0.5,
              qPrintable(QStringLiteral("(b) the band of %1 joins its fade").arg(rules.value(i))));
    }
    for (int i = 0; i < lanes.size(); ++i) {
        for (int j = i + 1; j < lanes.size(); ++j) {
            const bool same_unit = units.at(i) == units.at(j);
            CHECK(2976, (colors.at(i) == colors.at(j)) == same_unit,
                  qPrintable(QStringLiteral("(b) %1 and %2: the same colour exactly for the same unit")
                      .arg(rules.value(i), rules.value(j))));
            CHECK(2977, (qAbs(heights.at(i) - heights.at(j)) < 0.5) == same_unit,
                  qPrintable(QStringLiteral("(b) %1 and %2: the same tick height exactly for the same unit (%3, %4)")
                      .arg(rules.value(i), rules.value(j)).arg(heights.at(i)).arg(heights.at(j))));
        }
    }

    // Red means «would be removed» and grey «kept for another reason»: no unit takes them.
    const QColor red = theme_color(chart, "negativeTextColor");
    const QColor grey = theme_color(chart, "disabledTextColor");
    CHECK2(2991, red.isValid(), grey.isValid(), "the theme colours could not be read");
    for (int i = 0; i < colors.size(); ++i) {
        CHECK(2992, colors.at(i) != red.rgba(), qPrintable(QStringLiteral("(b) %1 is not red").arg(rules.value(i))));
        CHECK(2993, colors.at(i) != grey.rgba(), qPrintable(QStringLiteral("(b) %1 is not grey").arg(rules.value(i))));
    }

    // The top lane: a snapshot kept by several rules takes colour and tick height of its finest
    // rule, the first of its lanes; the newest, kept by every rule, those of «Last 10».
    const double room = chart->property("topTickRoom").toDouble();
    QList<QQuickItem*> in_chart;
    collect_visual_descendants(chart, in_chart);
    int top_ticks = 0;
    double newest_x = -1.0;
    int newest_lane = -2;
    for (QQuickItem* tick : std::as_const(in_chart)) {
        if (!tick->property("dashed").isValid()) continue;
        top_ticks += 1;
        const QVariantMap m = tick->property("modelData").toMap();
        const int lane = m.value(QStringLiteral("lane")).toInt();
        CHECK(2994, lane >= 0 && lane < lanes.size(), "(b) every snapshot of the example has a lane");
        CHECK(2995, tick->property("tickColor").value<QColor>().rgba() == colors.at(lane),
              qPrintable(QStringLiteral("(b) a top tick of %1 has its colour").arg(rules.value(lane))));
        const double expected = room * data.value(lane).toMap().value(QStringLiteral("tick_height")).toDouble();
        CHECK(2996, qAbs(tick->property("fullHeight").toDouble() - expected) < 0.5,
              qPrintable(QStringLiteral("(b) a top tick of %1 is %2 px high, not %3")
                  .arg(rules.value(lane)).arg(tick->property("fullHeight").toDouble()).arg(expected)));
        if (m.value(QStringLiteral("x")).toDouble() > newest_x) {
            newest_x = m.value(QStringLiteral("x")).toDouble();
            newest_lane = lane;
        }
    }
    CHECK(2997, top_ticks > 0, "(d) the top lane has ticks");
    CHECK(2998, newest_lane == 0, "(b) the newest snapshot takes the lane of its finest rule, «Last 10»");

    // The legend: a sample of the band before every lane name, none before «All snapshots».
    const QList<QQuickItem*> samples = descendants_named(chart, QStringLiteral("retentionTimelineLegendBand"));
    CHECK(2978, samples.size() == 9, "(b) a place for a sample in every row");
    CHECK(2979, !samples.at(0)->isVisible(), "(b) no sample before «All snapshots»");
    const QList<QQuickItem*> labels = descendants_named(chart, QStringLiteral("retentionTimelineLaneLabel"));
    CHECK(2980, labels.size() == 9, "(b) a name per row");
    for (int i = 1; i < samples.size(); ++i) {
        QQuickItem* sample = samples.at(i);
        const bool by_period = data.value(i - 1).toMap().value(QStringLiteral("by_period")).toBool();
        CHECK(2981, sample->isVisible() && sample->width() > 2 && sample->height() >= 6.0,
              qPrintable(QStringLiteral("(b) the sample before %1 shows").arg(rules.value(i - 1))));
        CHECK(2982, sample->property("outlined").toBool() != by_period,
              qPrintable(QStringLiteral("(b) the sample before %1 shows its kind").arg(rules.value(i - 1))));
        CHECK(2983, sample->property("bandColor").value<QColor>().rgba() == colors.at(i - 1),
              qPrintable(QStringLiteral("(b) the sample before %1 has its colour").arg(rules.value(i - 1))));
        CHECK(2984, scene_x(sample) + sample->width() <= scene_x(labels.at(i)) + 0.5,
              qPrintable(QStringLiteral("(b) the sample stands before the name of %1").arg(rules.value(i - 1))));
        CHECK(2985, labels.at(i)->property("truncated").toBool() == false,
              qPrintable(QStringLiteral("(b) the name of %1 is not cut off: %2 px for %3 px")
                  .arg(rules.value(i - 1)).arg(labels.at(i)->width()).arg(labels.at(i)->implicitWidth())
));
    }

    // #322: the durations of «within» rules are words, not restic's «14d» and «1y».
    const bool de = lang == QLatin1String("de");
    QStringList lane_names;
    for (const QVariant& lane : data) lane_names.append(lane.toMap().value(QStringLiteral("label")).toString());
    const QString names = lane_names.join(QLatin1Char('\n'));
    CHECK(4360, names.contains(de ? QStringLiteral("tägliche innerhalb von 14 Tagen") : QStringLiteral("daily within 14 days")),
          qPrintable(QStringLiteral("#322: the lane names give 14d in words: %1").arg(names)));
    CHECK(4362, names.contains(de ? QStringLiteral("monatliche innerhalb von 1 Jahr") : QStringLiteral("monthly within 1 year")),
          qPrintable(QStringLiteral("#322: the lane names give 1y in words: %1").arg(names)));
    CHECK(4361, !names.contains(QStringLiteral("14d")),
          qPrintable(QStringLiteral("#322: no lane name shows 14d: %1").arg(names)));
    CHECK(4363, !names.contains(QStringLiteral("1y")),
          qPrintable(QStringLiteral("#322: no lane name shows 1y: %1").arg(names)));
    // Every unit in the singular and the plural, as the editor's «daily within» row sets it.
    struct DurationCase { int num; const char* unit; const char* de_text; const char* en_text; };
    static const DurationCase cases[] = {
        { 1, "y", "tägliche innerhalb von 1 Jahr", "daily within 1 year" },
        { 2, "y", "tägliche innerhalb von 2 Jahren", "daily within 2 years" },
        { 1, "m", "tägliche innerhalb von 1 Monat", "daily within 1 month" },
        { 6, "m", "tägliche innerhalb von 6 Monaten", "daily within 6 months" },
        { 1, "d", "tägliche innerhalb von 1 Tag", "daily within 1 day" },
        { 1, "h", "tägliche innerhalb von 1 Stunde", "daily within 1 hour" },
        { 48, "h", "tägliche innerhalb von 48 Stunden", "daily within 48 hours" },
    };
    for (const DurationCase& c : cases) {
        const QString want = QString::fromUtf8(de ? c.de_text : c.en_text);
        page->setProperty("withinDailyNum", c.num);
        page->setProperty("withinDailyUnit", QString::fromLatin1(c.unit));
        const auto has_label = [&] {
            const QVariantList now = timeline_of(timeline).value(QStringLiteral("lanes")).toList();
            for (const QVariant& lane : now) {
                if (lane.toMap().value(QStringLiteral("label")).toString() == want) return true;
            }
            return false;
        };
        CHECK(4364, wait_until(has_label, 3000),
              qPrintable(QStringLiteral("#322: %1%2 reads «%3»").arg(c.num).arg(QLatin1String(c.unit), want)));
    }

    // The help text explains the bands.
    QQuickItem* help = item(w, "retentionSemanticsInfo");
    const QString legend = lang == QLatin1String("de") ? QStringLiteral("gefüllt = Zeitraum, umrandet = Anzahl")
                                                       : QStringLiteral("filled = time period, outlined = count");
    CHECK(2986, help && help->property("text").toString().contains(legend), "(b) the help text explains the bands");

    show_on_page(w, "backupRetentionPage", chart);
    w->grabWindow();
    return shot(w, out_path, 2987);
}

// AC-M6-29-3: «Preview» with changed, unsaved rules shows the same timeline from the
// destination's snapshots: (a) what stays, what goes (dashed) and the reasons, (b) before
// «Save».
int timeline_preview_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    CHECK_RC(icon_theme_checks(2964));
    QQuickItem* page = open_backup_editor(w, "editRetentionRow", "backupRetentionPage");
    CHECK(2950, page != nullptr, "the retention page did not open");
    const QString saved = page->property("savedPolicyJson").toString();
    // 7 daily only: the weekly and monthly snapshots go.
    for (const char* name : { "keepWeeklyCheck", "keepMonthlyCheck" }) {
        QQuickItem* check = item(w, name);
        CHECK(2951, check && click_ui_item(w, check, name), "a rule did not switch off");
    }
    CHECK(2952, wait_until([&] { return page->property("dirty").toBool(); }, 2000), "the rules did not change");
    QObject* preview_action = lookup<QObject>(w, "previewRetentionAction");
    CHECK(2953, preview_action != nullptr, "no «Preview»");
    trigger(preview_action);
    QQuickItem* timeline = nullptr;
    CHECK(2954, wait_until([&] {
        finish_incubation(w);
        timeline = item(w, "retentionPreviewTimeline");
        return timeline && timeline->isVisible() && lane_count(timeline) == 1;
    }, 30000), "(a) the preview shows no timeline");
    const QVariantMap data = timeline_of(timeline);
    const int removed = data.value(QStringLiteral("removed")).toInt();
    CHECK(2955, removed > 0, "(a) the preview removes snapshots");
    QQuickItem* chart = descendants_named(timeline, QStringLiteral("retentionTimelineChart")).value(0);
    CHECK(2956, chart != nullptr, "(a) the preview has the chart");
    QList<QQuickItem*> all;
    collect_visual_descendants(chart, all);
    int dashed = 0;
    int solid = 0;
    for (QQuickItem* it : std::as_const(all)) {
        if (!it->property("dashed").isValid()) continue;
        (it->property("dashed").toBool() ? dashed : solid) += 1;
        if (it->property("dashed").toBool()) {
            CHECK(2941, qAbs(it->property("fullHeight").toDouble() - chart->property("topTickRoom").toDouble()) < 0.5,
                  "(a) a removed snapshot is dashed over the whole lane");
        }
    }
    CHECK_EQ(2957, QString::number(dashed), QString::number(removed), "(a) every removed snapshot is dashed");
    CHECK_EQ(2958, QString::number(solid), QString::number(data.value(QStringLiteral("kept")).toInt()),
             "(a) every kept snapshot is solid");
    const QVariantList snaps = data.value(QStringLiteral("snapshots")).toList();
    bool reasons = true;
    for (const QVariant& s : snaps) {
        const QVariantMap m = s.toMap();
        if (m.value(QStringLiteral("keep")).toBool()) {
            reasons = reasons && !m.value(QStringLiteral("detail")).toString().isEmpty();
        }
    }
    CHECK(2959, reasons, "(a) kept snapshots carry restic's reasons");
    QQuickItem* sentence = descendants_named(timeline, QStringLiteral("retentionTimelineSentence")).value(0);
    CHECK(2960, text_of(sentence).contains(QString::number(removed)), "(a) the sentence names the removed snapshots");
    // (b) nothing was saved: the backup still has its rules.
    QQuickItem* retention_page = item(w, "backupRetentionPage");
    CHECK(2961, retention_page && retention_page->property("dirty").toBool(), "(b) the rules were saved");
    QVariant data_now;
    QMetaObject::invokeMethod(w, "findBackupData", Q_RETURN_ARG(QVariant, data_now),
        Q_ARG(QVariant, retention_page->property("backupId")));
    CHECK_EQ(2962, data_now.toMap().value(QStringLiteral("retentionJson")).toString(), saved, "(b) the saved rules are unchanged");
    w->grabWindow();
    return shot(w, out_path, 2963);
}

// AC-M6-29-6: an hourly/2-hourly backup shows multiple hourly ticks and the updated sentence on
// BackupRetentionPage.
int timeline_hourly_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    QQuickItem* page = open_backup_editor(w, "editRetentionRow", "backupRetentionPage");
    CHECK(29400, page != nullptr, "the retention page did not open");
    QQuickItem* timeline = item(w, "retentionTimeline");
    QQuickItem* chart = item(w, "retentionTimelineChart");
    CHECK2(29401, timeline != nullptr, chart != nullptr, "the timeline is missing");
    CHECK(29402, wait_until([&] { return chart->isVisible() && chart->height() > 0 && lane_count(timeline) == 1; }, 3000),
          "(a) one lane for keep_within_hourly");
    const int kept = timeline_of(timeline).value(QStringLiteral("kept")).toInt();
    CHECK_EQ(29403, QString::number(kept), QStringLiteral("12"), "(a) 2-hourly keeps 12 hourly snapshots within 24h");
    QObject* top = lookup<QObject>(w, "retentionTimelineTopTicks");
    CHECK2(29404, top != nullptr, top && top->property("count").toInt() == 12, "(b) top lane shows 12 hourly ticks");
    const QString sentence = sentence_of(timeline);
    const QString expected_prefix = lang == QLatin1String("de")
        ? QStringLiteral("Mit einem Backup alle 2 Stunden bleiben 12 Snapshots:")
        : QStringLiteral("With a backup every 2 hours, 12 snapshots are kept:");
    CHECK(29405, sentence.contains(expected_prefix),
          qPrintable(QStringLiteral("(c) unexpected hourly sentence: ") + sentence));
    w->grabWindow();
    return shot(w, out_path, 29406);
}

// Issue #384 (M6-S64): BackupRetentionPage shows a non-blocking hint when an hourly retention rule
// is active and the backup runs less than hourly, and hides it when hourly rules are off.
int retention_hourly_hint_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    QQuickItem* page = open_backup_editor(w, "editRetentionRow", "backupRetentionPage");
    CHECK(26400, page != nullptr, "the retention page did not open");
    QQuickItem* hint = item(w, "retentionHourlyScheduleHint");
    QQuickItem* keep_hourly = item(w, "keepHourlyCheck");
    QObject* save_act = lookup<QObject>(w, "saveRetentionAction");
    CHECK3(26401, hint != nullptr, keep_hourly != nullptr, save_act != nullptr, "retention hint or controls missing");
    CHECK(26402, !hint->isVisible(), "(b) hint is hidden when no hourly rule is active");

    show_on_page(w, "backupRetentionPage", keep_hourly);
    CHECK(26403, click_ui_item(w, keep_hourly, "keepHourlyCheck"), "(a) clicking keepHourlyCheck");
    CHECK(26404, wait_until([&] { return hint->isVisible(); }, 2000), "(a) hint becomes visible");
    const QString expected = lang == QLatin1String("de")
        ? QStringLiteral("Dieses Backup läuft seltener als stündlich. Stündliche Regeln wirken deshalb wie tägliche.")
        : QStringLiteral("This backup runs less than hourly. Hourly retention rules act like daily ones here.");
    CHECK_EQ(26405, hint->property("text").toString(), expected, "(a) retention hint text");
    CHECK(26406, save_act->property("enabled").toBool(), "(a) hint does not block saving");
    show_on_page(w, "backupRetentionPage", hint);
    w->grabWindow();
    CHECK_RC(shot(w, out_path, 26407));

    CHECK(26408, click_ui_item(w, keep_hourly, "keepHourlyCheck"), "(b) unchecking keepHourlyCheck");
    CHECK(26409, wait_until([&] { return !hint->isVisible(); }, 2000), "(b) hint hides again");
    return 0;
}

// Issue #384 (M6-S64): BackupRetentionPage hides the hint when the backup has an hourly
// (EveryNHours(1)) schedule even with an active hourly retention rule.
int retention_hourly_schedule_ok_checks(QQuickWindow* w, const QString& /*lang*/, const QString& out_path) {
    QQuickItem* page = open_backup_editor(w, "editRetentionRow", "backupRetentionPage");
    CHECK(26410, page != nullptr, "the retention page did not open");
    QQuickItem* hint = item(w, "retentionHourlyScheduleHint");
    QQuickItem* keep_hourly = item(w, "keepHourlyCheck");
    CHECK2(26411, hint != nullptr, keep_hourly != nullptr, "retention hint or keepHourlyCheck missing");
    CHECK(26412, keep_hourly->property("checked").toBool(), "hourly retention rule is active");
    CHECK(26413, !hint->isVisible(), "(b) hint stays hidden when schedule is EveryNHours(1)");
    w->grabWindow();
    return shot(w, out_path, 26414);
}

// Issue #384 (M6-S64): BackupScheduleEditPage shows a non-blocking counterpart hint when changing a
// backup with hourly retention to a less-than-hourly schedule, and hides it for EveryNHours(1).
int schedule_hourly_hint_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    QQuickItem* page = open_backup_editor(w, "editScheduleRow", "backupScheduleEditPage");
    CHECK(26420, page != nullptr, "the schedule page did not open");
    QQuickItem* hint = item(w, "scheduleHourlyRetentionHint");
    QQuickItem* combo = item(w, "scheduleFrequencyCombo");
    QQuickItem* hours_spin = item(w, "scheduleIntervalHoursSpinBox");
    QObject* save_act = lookup<QObject>(w, "saveScheduleAction");
    CHECK4(26421, hint != nullptr, combo != nullptr, hours_spin != nullptr, save_act != nullptr,
           "schedule hint or controls missing");
    CHECK(26422, !hint->isVisible(), "(b) hint is hidden for EveryNHours(1)");

    hours_spin->setProperty("value", 2);
    CHECK(26423, wait_until([&] { return hint->isVisible(); }, 2000), "(a) hint becomes visible for EveryNHours(2)");
    const QString expected = lang == QLatin1String("de")
        ? QStringLiteral("Für dieses Backup sind stündliche Aufbewahrungsregeln aktiv. Mit diesem Zeitplan wirken sie wie tägliche.")
        : QStringLiteral("Hourly retention rules are set for this backup. With this schedule, they act like daily ones.");
    CHECK_EQ(26424, hint->property("text").toString(), expected, "(a) schedule hint text");
    CHECK(26425, save_act->property("enabled").toBool(), "(a) hint does not block saving");
    w->grabWindow();
    CHECK_RC(shot(w, out_path, 26426));

    // Daily (index 0) also shows the hint.
    combo->setProperty("currentIndex", 0);
    QMetaObject::invokeMethod(combo, "activated", Q_ARG(int, 0));
    CHECK(26427, wait_until([&] { return hint->isVisible(); }, 2000), "(a) hint stays visible for Daily");

    // ManualOnly (index 4) also shows the hint.
    combo->setProperty("currentIndex", 4);
    QMetaObject::invokeMethod(combo, "activated", Q_ARG(int, 4));
    CHECK(26428, wait_until([&] { return hint->isVisible(); }, 2000), "(a) hint stays visible for ManualOnly");

    // Back to EveryNHours(1) (index 3) -> hint hides.
    combo->setProperty("currentIndex", 3);
    QMetaObject::invokeMethod(combo, "activated", Q_ARG(int, 3));
    CHECK(26429, wait_until([&] { return hours_spin->isVisible(); }, 2000), "hours spinbox visible again");
    hours_spin->setProperty("value", 1);
    CHECK(26430, wait_until([&] { return !hint->isVisible(); }, 2000), "(b) hint hides for EveryNHours(1)");
    return 0;
}

// Issue #384 (M6-S64): BackupScheduleEditPage keeps the hint hidden when the backup has no hourly
// retention rules (e.g. Standard preset on Daily).
int schedule_non_hourly_retention_checks(QQuickWindow* w, const QString& /*lang*/, const QString& out_path) {
    QQuickItem* page = open_backup_editor(w, "editScheduleRow", "backupScheduleEditPage");
    CHECK(26440, page != nullptr, "the schedule page did not open");
    QQuickItem* hint = item(w, "scheduleHourlyRetentionHint");
    CHECK(26441, hint != nullptr, "schedule hint missing");
    CHECK(26442, !hint->isVisible(), "hint stays hidden when no hourly retention rule is set");
    w->grabWindow();
    return shot(w, out_path, 26443);
}

} // namespace

void run_timeline_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, const QString&, const QString&)> kScenarios[] = {
        { "m6-timeline-example", timeline_example_checks },
        { "m6-timeline-preview", timeline_preview_checks },
        { "m6-timeline-units", timeline_units_checks },
        { "m6-timeline-hourly", timeline_hourly_checks },
        { "m6-s64-retention-hourly-hint", retention_hourly_hint_checks },
        { "m6-s64-retention-hourly-ok", retention_hourly_schedule_ok_checks },
        { "m6-s64-schedule-hourly-hint", schedule_hourly_hint_checks },
        { "m6-s64-schedule-non-hourly-retention", schedule_non_hourly_retention_checks },
    };
    int rc = -1;
    if (auto* fn = find_scenario(kScenarios, scene)) {
        rc = fn(window, lang, out_path);
    }
    exit_scenario("M6", scene, rc, 2999, *warnings);
}

} // namespace kestic::smoke
