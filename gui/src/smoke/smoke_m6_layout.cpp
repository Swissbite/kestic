// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S28 smoke scenes: edit-page layout heights, retention table geometry and tab order,
// and saved window geometry across starts.

#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include <QFile>
#include <cmath>

namespace kestic::smoke {

namespace {

// M6-S28: the edit pages at the default window size and the window size between starts.

// The rules of the retention table, as their objectName prefixes, row by row.
const char* const kCountRules[] = { "keepLast", "keepHourly", "keepDaily", "keepWeekly", "keepMonthly", "keepYearly" };
const char* const kWithinRules[] = { "withinAll", "withinHourly", "withinDaily", "withinWeekly", "withinMonthly", "withinYearly" };

QQuickItem* named(QQuickWindow* w, const QString& name) {
    return lookup(w, name.toUtf8().constData());
}



// Lays the scene out now: grabbing a frame polishes every item, so sizes and positions are
// current.
void lay_out(QQuickWindow* w) {
    w->grabWindow();
}

QQuickItem* flickable_of(QQuickItem* page) {
    return page ? qvariant_cast<QQuickItem*>(page->property("flickable")) : nullptr;
}

// The height of the page's content and of its viewport, for messages.
QString heights(QQuickItem* flick) {
    return QStringLiteral("content %1 px, page %2 px")
        .arg(flick->property("contentHeight").toDouble()).arg(flick->height());
}

// `item` lies inside the viewport of `flick` without scrolling.
bool inside_viewport(QQuickItem* flick, QQuickItem* item) {
    if (!item || !item->isVisible() || item->height() <= 0.0) {
        return false;
    }
    const QPointF top = item->mapToItem(flick, QPointF(0, 0));
    return top.y() >= -0.5 && top.y() + item->height() <= flick->height() + 0.5
        && top.x() >= -0.5 && top.x() + item->width() <= flick->width() + 0.5;
}

double left_of(QQuickItem* item) { return item->mapToScene(QPointF(0, 0)).x(); }
double top_of(QQuickItem* item) { return item->mapToScene(QPointF(0, 0)).y(); }
double middle_of(QQuickItem* item) { return item->mapToScene(QPointF(0, item->height() / 2)).y(); }

// AC-M6-28-1: at the default size the retention page shows every rule of both kinds (a) in its
// viewport, (b) as one table: a row per unit with its label, the count rule and the time rule
// side by side under the column headers, and (c) its content fits the page.
int retention_table_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    CHECK(2800, w->width() == 1180 && w->height() == 740, "the window does not have the default size");
    QQuickItem* page = open_backup_editor(w, "editRetentionRow", "backupRetentionPage");
    QQuickItem* flick = flickable_of(page);
    CHECK(2801, flick != nullptr, "the retention page did not open");
    QQuickItem* grid = named(w, QStringLiteral("retentionRulesGrid"));
    CHECK(2802, grid && !grid->property("stacked").toBool(), "(b) the rule groups are stacked at the default size");
    QQuickItem* first_count = named(w, QStringLiteral("keepLastCheck"));
    QQuickItem* first_within = named(w, QStringLiteral("withinAllCheck"));
    // The grid lays itself out once its rows exist.
    wait_until([&] {
        return first_count && first_within && left_of(first_within) > left_of(first_count)
            && std::abs(middle_of(first_count) - middle_of(first_within)) <= 2.0;
    }, 3000);
    CHECK_RC(shot(w, out_path, 2803));
    for (int r = 0; r < 6; ++r) {
        for (const QString& suffix : { QStringLiteral("Check"), QStringLiteral("Spin"), QStringLiteral("UnlimitedCheck") }) {
            QQuickItem* cell = named(w, QLatin1String(kCountRules[r]) + suffix);
            CHECK(2810, inside_viewport(flick, cell),
                  qPrintable(QStringLiteral("(a) %1%2 is not visible without scrolling").arg(QLatin1String(kCountRules[r]), suffix)));
        }
        for (const QString& suffix : { QStringLiteral("Check"), QStringLiteral("Spin"), QStringLiteral("UnitCombo") }) {
            QQuickItem* cell = named(w, QLatin1String(kWithinRules[r]) + suffix);
            CHECK(2811, inside_viewport(flick, cell),
                  qPrintable(QStringLiteral("(a) %1%2 is not visible without scrolling").arg(QLatin1String(kWithinRules[r]), suffix)));
        }
    }
    QQuickItem* count_header = named(w, QStringLiteral("countNumberHeader"));
    QQuickItem* all_header = named(w, QStringLiteral("countAllHeader"));
    QQuickItem* amount_header = named(w, QStringLiteral("withinAmountHeader"));
    QQuickItem* unit_header = named(w, QStringLiteral("withinUnitHeader"));
    CHECK4(2820, inside_viewport(flick, count_header), inside_viewport(flick, all_header),
           inside_viewport(flick, amount_header), inside_viewport(flick, unit_header),
           "(b) a column header of the table is not visible");
    QQuickItem* count_heading = named(w, QStringLiteral("countRulesHeading"));
    QQuickItem* within_heading = named(w, QStringLiteral("withinRulesHeading"));
    CHECK(2828, count_heading && within_heading && std::abs(top_of(count_heading) - top_of(within_heading)) <= 1.0
              && top_of(count_heading) + count_heading->height() <= top_of(count_header) + 0.5
              && std::abs(left_of(count_heading) - left_of(count_header)) <= 1.0
              && std::abs(left_of(within_heading) - left_of(amount_header)) <= 1.0,
          "(b) «By count» and «By time period» do not head their column groups");
    CHECK(2821, std::abs(top_of(count_header) - top_of(amount_header)) <= 1.0
              && left_of(all_header) > left_of(count_header) && left_of(amount_header) > left_of(all_header)
              && left_of(unit_header) > left_of(amount_header),
          "(b) the column headers are not one row «Count, All, Amount, Unit»");
    double previous_middle = -1.0;
    for (int r = 0; r < 6; ++r) {
        QQuickItem* label = named(w, QLatin1String(kCountRules[r]) + QStringLiteral("Label"));
        QQuickItem* count = named(w, QLatin1String(kCountRules[r]) + QStringLiteral("Check"));
        QQuickItem* all = named(w, QLatin1String(kCountRules[r]) + QStringLiteral("UnlimitedCheck"));
        QQuickItem* within = named(w, QLatin1String(kWithinRules[r]) + QStringLiteral("Check"));
        QQuickItem* unit = named(w, QLatin1String(kWithinRules[r]) + QStringLiteral("UnitCombo"));
        QQuickItem* within_label = named(w, QLatin1String(kWithinRules[r]) + QStringLiteral("Label"));
        CHECK(2822, inside_viewport(flick, label), "(b) the unit of a row is not visible");
        CHECK(2823, std::abs(middle_of(label) - middle_of(count)) <= 2.0 && std::abs(middle_of(count) - middle_of(within)) <= 2.0
                  && std::abs(middle_of(within) - middle_of(unit)) <= 2.0,
              qPrintable(QStringLiteral("(b) the rules of row %1 are not on one line").arg(r)));
        CHECK(2824, left_of(label) < left_of(count) && left_of(count) < left_of(all) && left_of(all) < left_of(within)
                  && left_of(within) < left_of(unit),
              qPrintable(QStringLiteral("(b) row %1 is not «unit, count rule, time rule» from left to right").arg(r)));
        CHECK(2825, std::abs(left_of(all) - left_of(all_header)) <= 1.0 && std::abs(left_of(unit) - left_of(unit_header)) <= 1.0,
              qPrintable(QStringLiteral("(b) row %1 is not under the column headers").arg(r)));
        CHECK(2826, within_label && !within_label->isVisible(), "(b) the unit stands twice in a row");
        CHECK(2827, middle_of(label) > previous_middle, "(b) the units are not one row each, top to bottom");
        previous_middle = middle_of(label);
    }
    CHECK(2830, flick->property("contentHeight").toDouble() <= flick->height() + 0.5,
          qPrintable(QStringLiteral("(c) the page scrolls: %1").arg(heights(flick))));
    return 0;
}

// AC-M6-28-2: in the narrow window the retention page (a) stacks the time rules below the count
// rules, each group with the same columns, and (b) shows every label of the table whole.
int retention_narrow_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    CHECK(2840, w->property("narrowMode").toBool(), "the window is not narrow");
    QQuickItem* page = open_backup_editor(w, "editRetentionRow", "backupRetentionPage");
    QQuickItem* flick = flickable_of(page);
    CHECK(2841, flick != nullptr, "the retention page did not open");
    QQuickItem* grid = named(w, QStringLiteral("retentionRulesGrid"));
    CHECK(2842, grid && grid->property("stacked").toBool(), "(a) the rule groups are side by side in the narrow window");
    QStringList labels = { QStringLiteral("countRulesHeading"), QStringLiteral("withinRulesHeading"),
        QStringLiteral("countNumberHeader"), QStringLiteral("countAllHeader"),
        QStringLiteral("withinAmountHeader"), QStringLiteral("withinUnitHeader") };
    for (int r = 0; r < 6; ++r) {
        labels << QLatin1String(kCountRules[r]) + QStringLiteral("Label") << QLatin1String(kWithinRules[r]) + QStringLiteral("Label");
    }
    auto right_in_page = [&](QQuickItem* item) { return item->mapToItem(flick, QPointF(item->width(), 0)).x(); };
    QQuickItem* last_count = named(w, QStringLiteral("keepYearlyUnlimitedCheck"));
    QQuickItem* within_heading = named(w, QStringLiteral("withinRulesHeading"));
    // The grid lays itself out again once it has stacked and its children are in reading order.
    wait_until([&] {
        if (!last_count || !within_heading || top_of(within_heading) <= top_of(last_count)) {
            return false;
        }
        for (const QString& name : std::as_const(labels)) {
            QQuickItem* label = named(w, name);
            if (!label || right_in_page(label) > flick->width() + 0.5) {
                return false;
            }
        }
        return true;
    }, 3000);
    CHECK_RC(shot(w, out_path, 2849));
    CHECK(2843, last_count && within_heading && top_of(within_heading) >= top_of(last_count) + last_count->height(),
          "(a) «By time period» does not start below the count rules");
    for (int r = 0; r < 6; ++r) {
        QQuickItem* count = named(w, QLatin1String(kCountRules[r]) + QStringLiteral("Check"));
        QQuickItem* within = named(w, QLatin1String(kWithinRules[r]) + QStringLiteral("Check"));
        QQuickItem* count_label = named(w, QLatin1String(kCountRules[r]) + QStringLiteral("Label"));
        QQuickItem* within_label = named(w, QLatin1String(kWithinRules[r]) + QStringLiteral("Label"));
        CHECK(2844, count && within && std::abs(left_of(count) - left_of(within)) <= 1.0 && top_of(within) > top_of(within_heading),
              qPrintable(QStringLiteral("(a) the time rule of row %1 is not in the stacked group").arg(r)));
        CHECK(2845, within_label && within_label->isVisible() && std::abs(left_of(within_label) - left_of(count_label)) <= 1.0,
              qPrintable(QStringLiteral("(a) the time rules of row %1 have no unit of their own").arg(r)));
    }
    for (const QString& name : std::as_const(labels)) {
        QQuickItem* label = named(w, name);
        CHECK(2846, label && label->isVisible(), qPrintable(QStringLiteral("(b) %1 is missing").arg(name)));
        CHECK(2847, !label->property("truncated").toBool() && label->property("implicitWidth").toDouble() <= label->width() + 0.5,
              qPrintable(QStringLiteral("(b) %1 is cut: needs %2 px, has %3 px")
                  .arg(name).arg(label->property("implicitWidth").toDouble()).arg(label->width())));
        CHECK(2848, right_in_page(label) <= flick->width() + 0.5,
              qPrintable(QStringLiteral("(b) %1 reaches past the page: %2 > %3").arg(name).arg(right_in_page(label)).arg(flick->width())));
    }
    show_on_page(w, "backupRetentionPage", named(w, QStringLiteral("withinYearlyUnitCombo")));
    return shot(w, other_shot(out_path, "m6-retention-narrow", "m6-retention-narrow-end"), 2850);
}

// AC-M6-28-2 (b) just above the narrow break: the window is wide, its columns are narrow, so
// the rules stack by the width of the page; no rule, field or label reaches past the page.
int retention_between_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    // The minimum width is 26 grid units, the narrow break 35.
    const int width = static_cast<int>(std::ceil(w->minimumWidth() / 26.0 * 35.0)) + 2;
    w->resize(width, 740);
    CHECK(2852, wait_until([&] { return w->width() == width && !w->property("narrowMode").toBool(); }, 2000),
          "the window did not become wide just above the break");
    QQuickItem* flick = flickable_of(open_backup_editor(w, "editRetentionRow", "backupRetentionPage"));
    CHECK(2853, flick != nullptr, "the retention page did not open");
    QStringList cells = { QStringLiteral("retentionPresetCombo"), QStringLiteral("countRulesHeading"),
        QStringLiteral("withinRulesHeading"), QStringLiteral("countNumberHeader"), QStringLiteral("countAllHeader"),
        QStringLiteral("withinAmountHeader"), QStringLiteral("withinUnitHeader") };
    for (int r = 0; r < 6; ++r) {
        for (const char* suffix : { "Label", "Check", "Spin", "UnlimitedCheck" }) {
            cells << QLatin1String(kCountRules[r]) + QLatin1String(suffix);
        }
        for (const char* suffix : { "Label", "Check", "Spin", "UnitCombo" }) {
            cells << QLatin1String(kWithinRules[r]) + QLatin1String(suffix);
        }
    }
    auto right_in_page = [&](QQuickItem* item) { return item->mapToItem(flick, QPointF(item->width(), 0)).x(); };
    lay_out(w);
    CHECK_RC(shot(w, out_path, 2854));
    QQuickItem* preset = named(w, QStringLiteral("retentionPresetCombo"));
    const QString shown = preset ? preset->property("displayText").toString() : QString();
    const QString full = preset ? preset->property("currentText").toString() : QString();
    // The full text of the preset is wider than the box at this width.
    CHECK(2858, shown.endsWith(QChar(0x2026)),
          qPrintable(QStringLiteral("(b) the preset shows '%1' of '%2' without «…»").arg(shown, full)));
    CHECK(2859, full.startsWith(shown.chopped(1)),
          qPrintable(QStringLiteral("(b) the preset shows '%1', not the start of '%2'").arg(shown, full)));
    for (const QString& name : std::as_const(cells)) {
        QQuickItem* cell = named(w, name);
        CHECK(2855, cell && cell->isVisible(), qPrintable(QStringLiteral("(b) %1 is missing").arg(name)));
        CHECK(2856, right_in_page(cell) <= flick->width() + 0.5,
              qPrintable(QStringLiteral("(b) %1 reaches past the page: %2 > %3").arg(name).arg(right_in_page(cell)).arg(flick->width())));
        CHECK(2857, !cell->property("truncated").toBool(), qPrintable(QStringLiteral("(b) %1 is cut").arg(name)));
    }
    return 0;
}

// The objectName of the control that holds the focus (a SpinBox gives it to its text field).
QString focus_name(QQuickWindow* w) {
    for (QQuickItem* it = w->activeFocusItem(); it; it = it->parentItem()) {
        if (!it->objectName().isEmpty()) {
            return it->objectName();
        }
    }
    return QString();
}

// AC-M6-28-3: with every rule switched on, Tab walks the retention table (a) in the order the
// eye reads it: row by row and left to right side by side, group by group when stacked.
int retention_tab_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    QQuickItem* page = open_backup_editor(w, "editRetentionRow", "backupRetentionPage");
    CHECK(2860, page != nullptr, "the retention page did not open");
    for (int r = 0; r < 6; ++r) {
        page->setProperty((QLatin1String(kCountRules[r]) + QStringLiteral("On")).toUtf8().constData(), true);
        page->setProperty((QLatin1String(kCountRules[r]) + QStringLiteral("All")).toUtf8().constData(), false);
        page->setProperty((QLatin1String(kWithinRules[r]) + QStringLiteral("On")).toUtf8().constData(), true);
    }
    // As after an edit by hand: the preset becomes «Custom».
    QMetaObject::invokeMethod(page, "onFieldEdited");
    const bool stacked = w->property("narrowMode").toBool();
    QStringList expected;
    auto count_row = [&](int r) {
        expected << QLatin1String(kCountRules[r]) + QStringLiteral("Check") << QLatin1String(kCountRules[r]) + QStringLiteral("Spin")
                 << QLatin1String(kCountRules[r]) + QStringLiteral("UnlimitedCheck");
    };
    auto within_row = [&](int r) {
        expected << QLatin1String(kWithinRules[r]) + QStringLiteral("Check") << QLatin1String(kWithinRules[r]) + QStringLiteral("Spin")
                 << QLatin1String(kWithinRules[r]) + QStringLiteral("UnitCombo");
    };
    if (stacked) {
        expected << QStringLiteral("countRulesHelpButton");
        for (int r = 0; r < 6; ++r) count_row(r);
        expected << QStringLiteral("withinRulesHelpButton");
        for (int r = 0; r < 6; ++r) within_row(r);
    } else {
        expected << QStringLiteral("countRulesHelpButton") << QStringLiteral("withinRulesHelpButton");
        for (int r = 0; r < 6; ++r) {
            count_row(r);
            within_row(r);
        }
    }
    CHECK(2861, tab_until_object(w, QStringLiteral("retentionPresetCombo"), 40) != nullptr, "Tab did not reach the preset");
    QStringList walked;
    for (int i = 0; i < expected.size(); ++i) {
        press_tab(w);
        walked << focus_name(w);
    }
    CHECK_EQ(2862, walked.join(QStringLiteral(", ")), expected.join(QStringLiteral(", ")), "(a) Tab order of the retention table");
    return shot(w, out_path, 2863);
}

// AC-M6-28-5: at the default size the schedule and run-conditions pages (a) show all their fields
// without scrolling; the exclude rules (a growing list) only get a screenshot.
// The content of the page in `flick` is no higher than the page.
bool fits(QQuickItem* flick) {
    return flick->property("contentHeight").toDouble() <= flick->height() + 0.5;
}

int edit_pages_height_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    CHECK(2870, w->width() == 1180 && w->height() == 740, "the window does not have the default size");

    QQuickItem* flick = flickable_of(open_backup_editor(w, "editConditionsRow", "backupConditionsEditPage"));
    CHECK(2871, flick != nullptr, "the run conditions did not open");
    QQuickItem* network = lookup(w, "requireNetworkCheck");
    CHECK(2872, network && network->isVisible() && lookup(w, "knownNetworkCheck_OfficeWifi"),
          "(a) the run conditions show no network conditions");
    CHECK(2873, fits(flick), qPrintable(QStringLiteral("(a) the run conditions scroll: %1").arg(heights(flick))));
    CHECK_RC(shot(w, other_shot(out_path, "m6-edit-pages-height", "m6-edit-pages-conditions"), 2874));
    finish_incubation(w);

    flick = flickable_of(open_backup_editor(w, "editExcludesRow", "backupExcludesEditPage"));
    CHECK(2875, flick != nullptr, "the exclude rules did not open");
    CHECK_RC(shot(w, other_shot(out_path, "m6-edit-pages-height", "m6-edit-pages-excludes"), 2876));
    finish_incubation(w);

    QQuickItem* page = open_backup_editor(w, "editScheduleRow", "backupScheduleEditPage");
    flick = flickable_of(page);
    CHECK(2877, flick != nullptr, "the schedule did not open");
    // Every frequency, with the global overdue threshold and with one of its own (one more row).
    for (const bool global_overdue : { true, false }) {
        page->setProperty("useGlobalOverdue", global_overdue);
        for (const char* kind : { "daily", "specific_weekdays", "every_n_days", "every_n_hours", "manual_only" }) {
            page->setProperty("scheduleKind", QString::fromLatin1(kind));
            lay_out(w);
            CHECK(2878, fits(flick), qPrintable(QStringLiteral("(a) the schedule «%1» (global overdue threshold: %2) scrolls: %3")
                .arg(QLatin1String(kind)).arg(global_overdue).arg(heights(flick))));
        }
    }
    page->setProperty("useGlobalOverdue", true);
    page->setProperty("scheduleKind", QStringLiteral("daily"));
    lay_out(w);
    return shot(w, out_path, 2879);
}


// The text of the saved window geometry (empty without a file).
QString window_file_text() {
    QFile file(qEnvironmentVariable("XDG_STATE_HOME") + QStringLiteral("/kestic/window.toml"));
    return file.open(QIODevice::ReadOnly) ? QString::fromUtf8(file.readAll()) : QString();
}

// AC-M6-28-4 in three starts (`KESTIC_SMOKE_WINDOW_STEP`): `first` starts (d) at the default size
// without a file, then (a) keeps the size and position it is given in the state folder; `second`
// starts (b) at that size and (c) position (the offscreen platform places windows); `unusable`
// starts (d) at the default size with the file the test wrote.
int window_size_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    const QString step = qEnvironmentVariable("KESTIC_SMOKE_WINDOW_STEP");
    if (step == QLatin1String("first")) {
        CHECK(2880, window_file_text().isEmpty(), "a window file exists before the first start");
        CHECK(2881, w->width() == 1180 && w->height() == 740,
              qPrintable(QStringLiteral("(d) without a file the window is %1 × %2").arg(w->width()).arg(w->height())));
        w->setGeometry(40, 30, 1000, 800);
        CHECK(2882, wait_until([&] {
            const QString text = window_file_text();
            return text.contains(QLatin1String("width = 1000")) && text.contains(QLatin1String("height = 800"))
                && text.contains(QLatin1String("x = 40")) && text.contains(QLatin1String("y = 30"));
        }, 3000), qPrintable(QStringLiteral("(a) the state folder does not keep the size: '%1'").arg(window_file_text())));
    } else if (step == QLatin1String("second")) {
        CHECK(2883, w->width() == 1000 && w->height() == 800,
              qPrintable(QStringLiteral("(b) the window starts at %1 × %2, not 1000 × 800").arg(w->width()).arg(w->height())));
        CHECK(2884, w->x() == 40 && w->y() == 30,
              qPrintable(QStringLiteral("(c) the window starts at %1, %2, not 40, 30").arg(w->x()).arg(w->y())));
        // A maximized window keeps the size it had before.
        w->showMaximized();
        CHECK(2890, wait_until([&] { return w->visibility() == QWindow::Maximized && w->width() != 1000; }, 2000),
              "the window did not maximize");
        QMetaObject::invokeMethod(w, "saveWindowGeometry");
        CHECK(2889, window_file_text().contains(QLatin1String("width = 1000")),
              qPrintable(QStringLiteral("(a) a maximized window replaced the kept size: '%1'").arg(window_file_text())));
        w->showNormal();
    } else if (step == QLatin1String("unusable")) {
        CHECK(2885, !window_file_text().isEmpty(), "the test wrote no window file");
        CHECK(2886, w->width() == 1180 && w->height() == 740,
              qPrintable(QStringLiteral("(d) with an unusable file the window is %1 × %2").arg(w->width()).arg(w->height())));
    } else {
        CHECK(2887, false, "KESTIC_SMOKE_WINDOW_STEP not set");
    }
    return shot(w, out_path, 2888);
}


bool is_descendant_of(QQuickItem* item, QQuickItem* ancestor) {
    if (!ancestor) {
        return false;
    }
    for (QQuickItem* p = item; p != nullptr; p = p->parentItem()) {
        if (p == ancestor) {
            return true;
        }
    }
    return false;
}

int check_excludes_descendants_fit(
    QQuickItem* col,
    QQuickItem* flick,
    QQuickItem* excludes_scroll,
    const QString& mode_label
) {
    auto left_in_flick = [&](QQuickItem* it) { return it->mapToItem(flick, QPointF(0.0, 0.0)).x(); };
    auto right_in_flick = [&](QQuickItem* it) { return it->mapToItem(flick, QPointF(it->width(), 0.0)).x(); };
    const double vp_w = flick->width();

    QList<QQuickItem*> descendants;
    collect_visual_descendants(col, descendants);
    for (QQuickItem* it : std::as_const(descendants)) {
        if (!it->isVisible() || it->width() <= 0.0 || it->height() <= 0.0 || is_descendant_of(it, excludes_scroll)) {
            continue;
        }
        if (it->inherits("QQuickAbstractButton") || it->inherits("QQuickTextField")
            || it->inherits("QQuickSpinBox") || it->inherits("QQuickComboBox")) {
            const double r = right_in_flick(it);
            CHECK(65926, r <= vp_w + 0.5,
                  qPrintable(QStringLiteral("[%1] control '%2' overflows viewport: right=%3 > %4")
                      .arg(mode_label, it->objectName()).arg(r).arg(vp_w)));
        } else if (it->inherits("QQuickTextEdit")) {
            const double r = right_in_flick(it);
            const double cw = it->property("contentWidth").toDouble();
            CHECK(65927, r <= vp_w + 0.5 && cw <= it->width() + 0.5 && left_in_flick(it) + cw <= vp_w + 0.5,
                  qPrintable(QStringLiteral("[%1] text edit '%2' overflows: right=%3 cw=%4 w=%5 vp=%6")
                      .arg(mode_label, it->objectName()).arg(r).arg(cw).arg(it->width()).arg(vp_w)));
        } else if (it->inherits("QQuickText")) {
            const double r = right_in_flick(it);
            const double pw = it->property("paintedWidth").toDouble();
            CHECK(65928, r <= vp_w + 0.5 && pw <= it->width() + 0.5 && left_in_flick(it) + pw <= vp_w + 0.5,
                  qPrintable(QStringLiteral("[%1] text '%2' overflows: right=%3 pw=%4 w=%5 vp=%6")
                      .arg(mode_label, it->objectName()).arg(r).arg(pw).arg(it->width()).arg(vp_w)));
        }
    }
    return 0;
}

// #659: verifies narrow BackupExcludesEditPage layout fits inside the viewport without horizontal
// overflow or right-edge clipping (both with and without a vertical scrollbar).
int check_excludes_narrow_viewport(QQuickWindow* w, QQuickItem* flick, const QString& mode_label) {
    auto left_in_flick = [&](QQuickItem* it) { return it->mapToItem(flick, QPointF(0.0, 0.0)).x(); };
    auto right_in_flick = [&](QQuickItem* it) { return it->mapToItem(flick, QPointF(it->width(), 0.0)).x(); };
    const double vp_w = flick->width();
    QQuickItem* col = named(w, QStringLiteral("excludesContentColumn"));
    CHECK(65910, col != nullptr && col->width() > 0.0 && left_in_flick(col) >= -0.5
              && col->width() <= vp_w + 0.5 && right_in_flick(col) <= vp_w + 0.5,
          qPrintable(QStringLiteral("[%1] excludesContentColumn overflows: left=%2 w=%3 right=%4 vp=%5")
              .arg(mode_label)
              .arg(col ? left_in_flick(col) : -1.0)
              .arg(col ? col->width() : -1.0)
              .arg(col ? right_in_flick(col) : -1.0)
              .arg(vp_w)));

    auto check_inside = [&](int code, const char* name, bool check_unclipped_width) -> int {
        QQuickItem* it = named(w, QString::fromLatin1(name));
        CHECK(code, it && it->isVisible() && it->width() > 0.0,
              qPrintable(QStringLiteral("[%1] %2 missing or not visible").arg(mode_label, QLatin1String(name))));
        const double l = left_in_flick(it);
        const double r = right_in_flick(it);
        CHECK(code, l >= -0.5 && r <= vp_w + 0.5,
              qPrintable(QStringLiteral("[%1] %2 clipped/overflowing: [%3, %4] vs viewport [0, %5]")
                  .arg(mode_label, QLatin1String(name)).arg(l).arg(r).arg(vp_w)));
        if (check_unclipped_width) {
            CHECK(code, it->width() >= it->implicitWidth() - 0.5,
                  qPrintable(QStringLiteral("[%1] %2 shrunk below implicitWidth: %3 < %4")
                      .arg(mode_label, QLatin1String(name)).arg(it->width()).arg(it->implicitWidth())));
        }
        return 0;
    };

    CHECK_RC(check_inside(65911, "addExcludeFolderButton", true));
    CHECK_RC(check_inside(65912, "excludeCachesCheckbox", false));
    CHECK_RC(check_inside(65913, "oneFileSystemCheckbox", false));
    CHECK_RC(check_inside(65914, "excludeTrashCheckbox", false));
    CHECK_RC(check_inside(65915, "excludeLargerThanCheckbox", false));
    CHECK_RC(check_inside(65916, "sizeLimitNumberField", true));
    CHECK_RC(check_inside(65917, "sizeLimitUnitCombo", true));
    CHECK_RC(check_inside(65918, "ignoreCaseCheckbox", false));
    CHECK_RC(check_inside(65919, "excludeIfPresentField", false));
    CHECK_RC(check_inside(65920, "testExcludePathField", false));
    CHECK_RC(check_inside(65921, "testExcludePathButton", true));

    QQuickItem* spin = named(w, QStringLiteral("sizeLimitNumberField"));
    QQuickItem* combo = named(w, QStringLiteral("sizeLimitUnitCombo"));
    CHECK(65922, right_in_flick(spin) <= left_in_flick(combo) + 0.5,
          qPrintable(QStringLiteral("[%1] sizeLimitNumberField overlaps sizeLimitUnitCombo: %2 > %3")
              .arg(mode_label).arg(right_in_flick(spin)).arg(left_in_flick(combo))));

    QQuickItem* marker_field = named(w, QStringLiteral("excludeIfPresentField"));
    QQuickItem* path_field = named(w, QStringLiteral("testExcludePathField"));
    CHECK(65923, marker_field->width() >= 100.0 && path_field->width() >= 100.0,
          qPrintable(QStringLiteral("[%1] text field too narrow: marker=%2 path=%3")
              .arg(mode_label).arg(marker_field->width()).arg(path_field->width())));

    int remove_count = 0;
    const QList<QObject*> removers = objects_named(w, "removeExcludeFolderButton");
    for (QObject* obj : removers) {
        auto* btn = qobject_cast<QQuickItem*>(obj);
        if (!btn || !btn->isVisible()) {
            continue;
        }
        ++remove_count;
        const double l = left_in_flick(btn);
        const double r = right_in_flick(btn);
        CHECK(65924, l >= -0.5 && r <= vp_w + 0.5,
              qPrintable(QStringLiteral("[%1] removeExcludeFolderButton #%2 clipped: [%3, %4] vs [0, %5]")
                  .arg(mode_label).arg(remove_count).arg(l).arg(r).arg(vp_w)));
    }
    CHECK(65925, remove_count >= 2,
          qPrintable(QStringLiteral("[%1] expected >= 2 removeExcludeFolderButtons, got %2")
              .arg(mode_label).arg(remove_count)));

    QQuickItem* excludes_area = named(w, QStringLiteral("excludesTextArea"));
    QQuickItem* excludes_scroll = excludes_area ? excludes_area->parentItem() : nullptr;
    while (excludes_scroll && !excludes_scroll->inherits("QQuickScrollView")) {
        excludes_scroll = excludes_scroll->parentItem();
    }
    return check_excludes_descendants_fit(col, flick, excludes_scroll, mode_label);
}

int excludes_narrow_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    CHECK(65900, w->property("narrowMode").toBool(), "the window is not narrow");
    const int narrow_w = qMax(432, w->minimumWidth());
    w->resize(narrow_w, 600);
    CHECK(65901, wait_until([&] {
        finish_incubation(w);
        return w->width() == narrow_w && w->height() == 600 && w->property("narrowMode").toBool();
    }, 3000), "window did not resize to 432x600 narrow dimensions");

    QQuickItem* page = open_backup_editor(w, "editExcludesRow", "backupExcludesEditPage");
    QQuickItem* flick = flickable_of(page);
    CHECK2(65902, page != nullptr, flick != nullptr, "backupExcludesEditPage did not open");
    QQuickItem* expert_sec = named(w, QStringLiteral("excludeExpertSection"));
    CHECK(65903, expert_sec && expert_sec->isVisible(), "excludeExpertSection must be visible for narrow overflow checks");

    QQuickItem* lint_msg = named(w, QStringLiteral("excludeLintWarningMessage"));
    CHECK(65929, wait_until([&] {
        finish_incubation(w);
        return lint_msg && lint_msg->isVisible() && lint_msg->property("opacity").toDouble() >= 0.99;
    }, 5000), "excludeLintWarningMessage did not become visible");

    QQuickItem* path_field = named(w, QStringLiteral("testExcludePathField"));
    CHECK(65906, path_field != nullptr, "testExcludePathField missing");
    path_field->setProperty("text",
        QStringLiteral("unbroken_exclude_directory_token_0123456789_abcdefghijklmnopqrstuvwxyz_long/file.txt"));
    QMetaObject::invokeMethod(page, "runTestPath");
    QQuickItem* path_banner = named(w, QStringLiteral("testPathResultBanner"));
    CHECK(65930, wait_until([&] {
        finish_incubation(w);
        return path_banner && path_banner->isVisible() && path_banner->property("opacity").toDouble() >= 0.99;
    }, 5000), "testPathResultBanner did not become visible");

    const QString save_err_sample =
        QStringLiteral("Save failed: unbroken_error_detail_token_0123456789_abcdefghijklmnopqrstuvwxyz_long");
    page->setProperty("saveErrorText", save_err_sample);
    QQuickItem* save_banner = named(w, QStringLiteral("excludeSaveErrorBanner"));
    CHECK(65931, wait_until([&] {
        finish_incubation(w);
        return save_banner && save_banner->isVisible() && save_banner->property("opacity").toDouble() >= 0.99;
    }, 2000), "excludeSaveErrorBanner did not become visible");

    lay_out(w);
    finish_incubation(w);
    CHECK(65904, flick->property("contentHeight").toDouble() > flick->height() + 0.5,
          qPrintable(QStringLiteral("expected scrolling excludes page at 600 px height: %1").arg(heights(flick))));
    CHECK_RC(check_excludes_narrow_viewport(w, flick, QStringLiteral("scrolling")));

    page->setProperty("saveErrorText", QString());
    lay_out(w);
    CHECK_RC(shot(w, out_path, 65905));

    QQuickItem* test_btn = named(w, QStringLiteral("testExcludePathButton"));
    CHECK(65932, test_btn != nullptr, "testExcludePathButton missing");
    show_on_page(w, "backupExcludesEditPage", path_banner);
    lay_out(w);
    CHECK_RC(shot(w, other_shot(out_path, "m6-excludes-narrow", "m6-excludes-narrow-bottom"), 65907));

    page->setProperty("saveErrorText", save_err_sample);
    w->resize(narrow_w, 2000);
    CHECK(65908, wait_until([&] {
        finish_incubation(w);
        return w->width() == narrow_w && w->height() == 2000;
    }, 3000), "window did not resize to tall narrow dimensions");
    lay_out(w);
    finish_incubation(w);
    CHECK(65909, flick->property("contentHeight").toDouble() <= flick->height() + 0.5,
          qPrintable(QStringLiteral("expected non-scrolling excludes page at 2000 px height: %1").arg(heights(flick))));
    return check_excludes_narrow_viewport(w, flick, QStringLiteral("tall"));
}

// Combined wide retention layout suite (AC-M6-28-1, -2 just above break, -3 wide tab order).
int retention_wide_suite_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    CHECK_RC(retention_table_checks(w, lang, out_path));
    CHECK_RC(retention_between_checks(w, lang, QString()));
    if (lang == QLatin1String("en")) {
        w->resize(1180, 740);
        wait_until([&] { return w->width() == 1180 && !w->property("narrowMode").toBool(); }, 2000);
        CHECK_RC(retention_tab_checks(w, lang, QString()));
    }
    return 0;
}

// Combined narrow retention layout suite (AC-M6-28-2 narrow stacked, -3 narrow tab order).
int retention_narrow_suite_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    CHECK_RC(retention_narrow_checks(w, lang, out_path));
    if (lang == QLatin1String("en")) {
        CHECK_RC(retention_tab_checks(w, lang, QString()));
    }
    return 0;
}

} // namespace

void run_layout_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, const QString&, const QString&)> kScenarios[] = {
        { "m6-retention-table", retention_table_checks },
        { "m6-retention-narrow", retention_narrow_checks },
        { "m6-retention-between", retention_between_checks },
        { "m6-retention-tab", retention_tab_checks },
        { "m6-retention-wide-suite", retention_wide_suite_checks },
        { "m6-retention-narrow-suite", retention_narrow_suite_checks },
        { "m6-edit-pages-height", edit_pages_height_checks },
        { "m6-edit-pages-excludes-narrow", excludes_narrow_checks },
        { "m6-window-size", window_size_checks },
    };
    int rc = -1;
    if (auto* fn = find_scenario(kScenarios, scene)) {
        rc = fn(window, lang, out_path);
    }
    exit_scenario("M6", scene, rc, 2899, *warnings);
}

} // namespace kestic::smoke
