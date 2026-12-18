// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S39 smoke scenes: the page actions in the header of each column in the wide window, in the
// footer and ☰ in the breadcrumb row in the narrow one, «Back Up Now» once on the backup detail,
// and the file list of «Restore» in the narrow window (Rust tests in
// `daemon/tests/m6_s39_gui_smoke.rs`). M6-S43 smoke scenes of the Overview: when the data was
// last safe, the hint of a manual-only backup, reasons as text and the banner of skipped backups
// (Rust tests in `daemon/tests/m6_s43_gui_smoke.rs`).

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include <QDateTime>
#include <QQmlListReference>
#include <QRegularExpression>
#include <QQmlProperty>
#include <QRectF>
#include <algorithm>
#include <cmath>
#include <functional>
#include <utility>
#include <vector>

namespace kestic::smoke {

namespace {

using m3::loc;

// Tolerance of the geometry checks in pixels (layouts round to whole pixels).
constexpr double kPx = 1.5;

// The name of the third backup of the test, longer than the narrow breadcrumb row.
constexpr const char* kLongName = "Documents of the whole family archive";

QObject* page_stack(QQuickWindow* w) {
    return w->property("pageStack").value<QObject*>();
}

int stack_depth(QQuickWindow* w) {
    QObject* stack = page_stack(w);
    return stack ? stack->property("depth").toInt() : -1;
}

QQuickItem* page_at(QQuickWindow* w, int index) {
    const QQmlListReference pages(page_stack(w), "items");
    return index >= 0 && index < pages.count() ? qobject_cast<QQuickItem*>(pages.at(index)) : nullptr;
}

QRectF scene_rect(const QQuickItem* it) {
    return it->mapRectToScene(QRectF(0.0, 0.0, it->width(), it->height()));
}

// Waits until the pages stand still and every page asked for exists.
void settle(QQuickWindow* w) {
    wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w);
    }, 5000);
    // The bars that the new pages brought are laid out once the top page keeps its place.
    if (QQuickItem* top = page_at(w, stack_depth(w) - 1)) {
        wait_settled(w, top);
    }
    finish_incubation(w);
}

void switch_tab(QQuickWindow* w, int tab) {
    QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, tab));
    wait_until([&] { return w->property("activeTab").toInt() == tab; }, 3000);
    settle(w);
}

// The pages of the page row that the window shows, left to right.
QList<QQuickItem*> shown_pages(QQuickWindow* w) {
    const QRectF window(0.0, 0.0, w->width(), w->height());
    QList<QQuickItem*> pages;
    for (int i = 0; i < stack_depth(w); ++i) {
        QQuickItem* page = page_at(w, i);
        if (page && page->isVisible() && page->width() > 0.0
            && scene_rect(page).intersected(window).width() > page->width() / 2.0) {
            pages << page;
        }
    }
    return pages;
}

QList<QObject*> page_actions(QQuickItem* page) {
    QList<QObject*> actions;
    const QQmlListReference list(page, "actions");
    for (qsizetype i = 0; i < list.count(); ++i) {
        actions << list.at(i);
    }
    return actions;
}

int visible_action_count(QQuickItem* page) {
    const QList<QObject*> actions = page_actions(page);
    return static_cast<int>(std::count_if(actions.cbegin(), actions.cend(),
        [](QObject* a) { return a->property("visible").toBool(); }));
}

// The bar of the page's actions (PageActionsBar.qml) in the page's header or, with `bottom`, in
// its footer; nullptr when the page has none there.
QQuickItem* actions_bar(QQuickItem* page, bool bottom) {
    auto* part = page->property(bottom ? "footer" : "header").value<QQuickItem*>();
    if (!part) {
        return nullptr;
    }
    QList<QQuickItem*> items { part };
    collect_visual_descendants(part, items);
    for (QQuickItem* it : std::as_const(items)) {
        if (it->property("ownerPage").value<QQuickItem*>() == page
            && it->property("atBottom").toBool() == bottom) {
            return it;
        }
    }
    return nullptr;
}

QQuickItem* actions_header(QQuickItem* page) {
    return actions_bar(page, false);
}

QQuickItem* actions_footer(QQuickItem* page) {
    return actions_bar(page, true);
}

bool shown(const QQuickItem* it) {
    return it && it->isVisible() && it->width() > 0.0 && it->height() > 0.0;
}

// Kirigami's own action bar below the page in its column (the `globalFooter` of the page's
// `ColumnView` attached object), which Kestic does not show.
QQuickItem* column_footer(QQuickItem* page) {
    const QObjectList children = page->children();
    for (QObject* child : children) {
        const QVariant footer = child->property("globalFooter");
        if (footer.isValid()) {
            return footer.value<QQuickItem*>();
        }
    }
    return nullptr;
}

// The shown buttons of the page's actions and the ⋮ of its actions, wherever they are drawn.
QList<QQuickItem*> action_buttons(QQuickWindow* w, QQuickItem* page) {
    const QList<QObject*> actions = page_actions(page);
    QList<QQuickItem*> items;
    collect_visual_descendants(w->contentItem(), items);
    QList<QQuickItem*> buttons;
    for (QQuickItem* it : std::as_const(items)) {
        if (!shown(it) || !it->inherits("QQuickAbstractButton")) {
            continue;
        }
        auto* act = it->property("action").value<QObject*>();
        if (act && actions.contains(act)) {
            buttons << it;
        }
    }
    return buttons;
}

// The ⋮ of the action bar `bar`, when it shows one.
QQuickItem* overflow_in(QQuickItem* bar) {
    QList<QQuickItem*> items;
    collect_visual_descendants(bar, items);
    for (QQuickItem* it : std::as_const(items)) {
        if (shown(it) && it->inherits("QQuickAbstractButton")
            && QQmlProperty::read(it, QStringLiteral("icon.name")).toString() == QLatin1String("overflow-menu-symbolic")) {
            return it;
        }
    }
    return nullptr;
}

QString rect_text(const QRectF& r) {
    return QStringLiteral("%1,%2 %3×%4").arg(r.x()).arg(r.y()).arg(r.width()).arg(r.height());
}

bool inside(const QRectF& inner, const QRectF& outer) {
    return inner.left() >= outer.left() - kPx && inner.right() <= outer.right() + kPx
        && inner.top() >= outer.top() - kPx && inner.bottom() <= outer.bottom() + kPx;
}

// The id of the backup called `name` of the test, or an empty string.
QString backup_named(QQuickWindow* w, const QString& name) {
    wait_until([&] { return !backup_id_at(w, 2).isEmpty(); }, 30000);
    QAbstractItemModel* backups = model_named(w, "backupsModel");
    const int row = backups ? m3::row_by_name(backups, name) : -1;
    return row >= 0 ? backup_id_at(w, row) : QString();
}

QString home_id(QQuickWindow* w) {
    return backup_named(w, QStringLiteral("Home"));
}

// The other screenshot of a step: `out_path` with `-<step>` before the extension.

QString step_shot(const QString& out_path, const QString& step) {
    QString path = out_path;
    path.insert(path.lastIndexOf(QLatin1Char('.')), QLatin1Char('-') + step);
    return path;
}

// AC-M6-39-1 for one page of the wide window: (a) its visible actions in its header bar at the
// top of its column, right-aligned, text beside the icon; (b) no action bar below it; (c) no bar
// for a page without visible actions. Counts a shown header in `headers`.
int wide_page_checks(QQuickWindow* w, QQuickItem* page, int& headers) {
    const QString name = page->objectName();
    QQuickItem* header = actions_header(page);
    CHECK(1300, !shown(column_footer(page)) && !shown(actions_footer(page)),
        qPrintable(QStringLiteral("(b) %1 shows an action bar below its column").arg(name)));
    if (visible_action_count(page) == 0) {
        CHECK(1301, !shown(header),
            qPrintable(QStringLiteral("(c) %1 has no visible action, yet shows a header bar").arg(name)));
        return 0;
    }
    CHECK(1302, shown(header), qPrintable(QStringLiteral("(a) %1 shows no header bar for its actions").arg(name)));
    headers += 1;
    const QRectF column = scene_rect(page);
    const QRectF bar = scene_rect(header);
    CHECK(1303, std::abs(bar.top() - column.top()) <= kPx,
        qPrintable(QStringLiteral("(a) the header of %1 is not at the top of its column: bar %2, column %3")
            .arg(name, rect_text(bar), rect_text(column))));
    CHECK(1304, std::abs(bar.left() - column.left()) <= kPx && std::abs(bar.right() - column.right()) <= kPx,
        qPrintable(QStringLiteral("(a) the header of %1 does not span its column: bar %2, column %3")
            .arg(name, rect_text(bar), rect_text(column))));
    // A page whose actions all sit behind ⋮ shows only that button.
    const QList<QQuickItem*> buttons = action_buttons(w, page);
    QQuickItem* more = overflow_in(header);
    CHECK(1305, !buttons.isEmpty() || more != nullptr, qPrintable(QStringLiteral("(a) %1 shows no action button").arg(name)));
    double right = -1.0;
    for (QQuickItem* b : buttons) {
        const QRectF r = scene_rect(b);
        CHECK(1306, inside(r, bar),
            qPrintable(QStringLiteral("(a)/(b) the button «%1» of %2 lies outside its header bar: button %3, bar %4")
                .arg(b->property("text").toString(), name, rect_text(r), rect_text(bar))));
        CHECK(1307, b->property("display").toInt() == 2,
            qPrintable(QStringLiteral("(a) the button «%1» of %2 does not show its text beside the icon (display %3)")
                .arg(b->property("text").toString(), name).arg(b->property("display").toInt())));
        CHECK(1308, !b->property("text").toString().isEmpty()
                && !QQmlProperty::read(b, QStringLiteral("icon.name")).toString().isEmpty(),
            qPrintable(QStringLiteral("(a) a button of %1 lacks its text or icon").arg(name)));
        right = std::max(right, r.right());
    }
    if (more) {
        right = std::max(right, scene_rect(more).right());
    }
    // The title is the breadcrumb's, not the header's.
    const QString title = page->property("title").toString();
    QList<QQuickItem*> in_bar;
    collect_visual_descendants(header, in_bar);
    const auto titled = std::count_if(in_bar.cbegin(), in_bar.cend(), [&](QQuickItem* it) {
        return shown(it) && !title.isEmpty() && it->property("text").toString() == title;
    });
    CHECK(1363, titled == 0, qPrintable(QStringLiteral("(a) the header of %1 shows its title «%2»").arg(name, title)));
    const double padding = header->property("rightPadding").toDouble();
    CHECK(1309, right >= bar.right() - padding - kPx,
        qPrintable(QStringLiteral("(a) the actions of %1 are not right-aligned: they end at %2, the bar at %3 (padding %4)")
            .arg(name).arg(right).arg(bar.right()).arg(padding)));
    return 0;
}

// One step of the wide scene: every shown page checked, `expected_headers` header bars seen.
int wide_step(QQuickWindow* w, const QString& out_path, const QString& step, int expected_headers) {
    settle(w);
    const QList<QQuickItem*> pages = shown_pages(w);
    CHECK(1310, !pages.isEmpty(), qPrintable(QStringLiteral("step %1 shows no page").arg(step)));
    int headers = 0;
    for (QQuickItem* page : pages) {
        CHECK_RC(wide_page_checks(w, page, headers));
    }
    CHECK(1311, headers == expected_headers,
        qPrintable(QStringLiteral("step %1: %2 header bars, expected %3").arg(step).arg(headers).arg(expected_headers)));
    return shot(w, step_shot(out_path, step), 1312);
}

// AC-M6-39-1 (a)–(c) on the pages of the wide window with and without actions: Overview, the
// Backups list with the detail of «Home», the detail with the source editor beside it, Destinations,
// History, the Restore list with the snapshots and the snapshots with a snapshot open.
int wide_scene(QQuickWindow* w, QObject*, const QString& lang, const QString& out_path) {
    const QString home = home_id(w);
    CHECK(1313, !home.isEmpty(), "the backup «Home» is listed");
    switch_tab(w, 0);
    CHECK_RC(wide_step(w, out_path, QStringLiteral("overview"), 1));
    switch_tab(w, 1);
    CHECK_RC(wide_step(w, out_path, QStringLiteral("backups"), 1));
    QMetaObject::invokeMethod(w, "openBackupSourcePage", Q_ARG(QVariant, home));
    CHECK(1314, wait_until([&] { return lookup(w, "backupSourceEditPage") != nullptr; }, 5000), "the source editor opened");
    CHECK_RC(wide_step(w, out_path, QStringLiteral("editor"), 2));
    QObject* close = lookup<QObject>(w, "closeSourceAction");
    CHECK(1360, close != nullptr, "closeSourceAction missing");
    trigger(close);
    CHECK(1361, wait_until([&] { return lookup(w, "backupSourceEditPage") == nullptr; }, 5000), "the source editor closed");
    switch_tab(w, 2);
    CHECK_RC(wide_step(w, out_path, QStringLiteral("destinations"), 1));
    switch_tab(w, 3);
    CHECK(1315, wait_until([&] { return lookup(w, "runDetailPage") != nullptr; }, 5000), "the run detail opened");
    CHECK_RC(wide_step(w, out_path, QStringLiteral("history"), 1));
    if (lang == QLatin1String("de")) {
        const QList<QObject*> summaries = objects_named(w, "runRowSummary");
        CHECK(1391, !summaries.isEmpty(), "DE history shows no runRowSummary");
        for (QObject* label : summaries) {
            const QString text = label->property("text").toString();
            CHECK(1392, !text.contains(QLatin1String("Completed")),
                qPrintable(QStringLiteral("DE history row contains English Completed: %1").arg(text)));
        }
    }
    QMetaObject::invokeMethod(w, "showRestoreSnapshots", Q_ARG(QVariant, home), Q_ARG(QVariant, QString()),
        Q_ARG(QVariant, QStringLiteral("Home")));
    QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
    CHECK(1316, snaps && wait_until([&] { return snaps->rowCount() > 0; }, 30000), "the snapshots of «Home» are listed");
    CHECK_RC(wide_step(w, out_path, QStringLiteral("restore"), 1));
    QMetaObject::invokeMethod(w, "openSnapshotBrowser", Q_ARG(QVariant, role_value(snaps, 0, "destinationId")),
        Q_ARG(QVariant, role_value(snaps, 0, "snapshotId")));
    CHECK(1317, wait_until([&] { return lookup(w, "restoreBrowsePage") != nullptr; }, 5000), "the snapshot opened");
    CHECK_RC(wide_step(w, out_path, QStringLiteral("browse"), 2));
    return shot(w, out_path, 1318);
}

// AC-M6-39-1 (c): without backups the Overview has actions, none of them visible: no bar.
int empty_scene(QQuickWindow* w, QObject* backend, const QString&, const QString& out_path) {
    CHECK(1319, wait_until([&] { return backend->property("daemon_reachable").toBool(); }, 30000), "the daemon answered");
    switch_tab(w, 0);
    QQuickItem* overview = page_at(w, 0);
    CHECK(1320, overview && overview->objectName() == QLatin1String("overviewPage"), "the Overview is shown");
    CHECK(1321, !page_actions(overview).isEmpty() && visible_action_count(overview) == 0,
        "the Overview without backups has actions, none of them visible");
    CHECK_RC(wide_step(w, out_path, QStringLiteral("overview"), 0));
    return shot(w, out_path, 1322);
}

// AC-M6-39-2 for one step of the narrow window: (a) the actions of the page in the footer below
// it, above the tab bar, no header bar; (b) ☰ in the breadcrumb row, with the crumbs when there
// are some.
int narrow_step(QQuickWindow* w, const QString& out_path, const QString& step) {
    settle(w);
    const QList<QQuickItem*> pages = shown_pages(w);
    CHECK(1323, pages.size() == 1, qPrintable(QStringLiteral("step %1 shows %2 pages, not one").arg(step).arg(pages.size())));
    QQuickItem* page = pages.constFirst();
    CHECK(1324, visible_action_count(page) > 0, qPrintable(QStringLiteral("step %1: the page has no visible action").arg(step)));
    QQuickItem* header = actions_header(page);
    CHECK(1325, !header || !header->property("actionsShown").toBool(),
        qPrintable(QStringLiteral("(a) step %1 shows the actions in the header").arg(step)));
    QQuickItem* footer = actions_footer(page);
    CHECK(1326, shown(footer), qPrintable(QStringLiteral("(a) step %1 shows no footer").arg(step)));
    const QRectF bar = scene_rect(footer);
    const QRectF column = scene_rect(page);
    QQuickItem* tabs = lookup(w, "bottomNavBar");
    CHECK(1327, shown(tabs), "the tab bar is at the bottom");
    CHECK(1328, std::abs(bar.bottom() - column.bottom()) <= kPx && column.bottom() <= scene_rect(tabs).top() + kPx,
        qPrintable(QStringLiteral("(a) step %1: the footer %2 is not at the bottom of the page %3, above the tab bar %4")
            .arg(step, rect_text(bar), rect_text(column), rect_text(scene_rect(tabs)))));
    const QList<QQuickItem*> buttons = action_buttons(w, page);
    CHECK(1329, !buttons.isEmpty(), qPrintable(QStringLiteral("(a) step %1 shows no action button").arg(step)));
    for (QQuickItem* b : buttons) {
        CHECK(1330, inside(scene_rect(b), bar),
            qPrintable(QStringLiteral("(a) step %1: «%2» is not in the footer").arg(step, b->property("text").toString())));
    }

    // (b) ☰ shares the one row above the page: with the crumbs from the second level on, alone
    // on a top page, which has no breadcrumb.
    QQuickItem* menu = lookup(w, "mainMenuButton");
    QQuickItem* crumbs = lookup(w, "breadcrumbToolBar");
    QQuickItem* window_header = lookup(w, "mainHeaderArea");
    CHECK(1331, shown(menu) && window_header, "(b) ☰ is shown");
    CHECK(1332, !shown(lookup(w, "topNavBar")), "(b) no tab bar at the top");
    const bool has_crumbs = stack_depth(w) > 1;
    CHECK(1364, shown(crumbs) == has_crumbs,
        qPrintable(QStringLiteral("(b) step %1: breadcrumb row shown %2 at depth %3").arg(step).arg(shown(crumbs)).arg(stack_depth(w))));
    QQuickItem* menu_row = nullptr;
    for (QQuickItem* p = menu->parentItem(); p && !menu_row; p = p->parentItem()) {
        menu_row = p->inherits("QQuickToolBar") ? p : nullptr;
    }
    CHECK(1333, menu_row != nullptr && (menu_row == crumbs) == has_crumbs,
        qPrintable(QStringLiteral("(b) step %1: ☰ is in the breadcrumb row only when there is one").arg(step)));
    const QRectF row = scene_rect(menu_row);
    const QRectF m = scene_rect(menu);
    CHECK(1334, inside(m, row) && m.right() >= row.right() - m.width() && m.right() <= w->width() + kPx,
        qPrintable(QStringLiteral("(b) step %1: ☰ %2 is not at the right end of its row %3 in the window")
            .arg(step, rect_text(m), rect_text(row))));
    const QRectF area = scene_rect(window_header);
    CHECK(1335, std::abs(area.bottom() - row.bottom()) <= kPx && std::abs(area.top() - row.top()) <= kPx,
        qPrintable(QStringLiteral("(b) step %1: the row of ☰ %2 is not the only row above the page %3")
            .arg(step, rect_text(row), rect_text(area))));
    if (has_crumbs) {
        QQuickItem* current = find_visual_item(w, QStringLiteral("breadcrumbCurrentLabel"));
        CHECK(1336, shown(current), qPrintable(QStringLiteral("(b) step %1 shows no breadcrumb").arg(step)));
        CHECK(1337, std::abs(scene_rect(current).center().y() - m.center().y()) <= 2.0,
            qPrintable(QStringLiteral("(b) step %1: ☰ %2 and the breadcrumb %3 are not in one row")
                .arg(step, rect_text(m), rect_text(scene_rect(current)))));
        // The crumb of the page shown stays readable left of ☰, however long the trail.
        const QRectF c = scene_rect(current);
        CHECK(1367, c.right() <= m.left() + kPx && c.width() >= m.width(),
            qPrintable(QStringLiteral("(b) step %1: the current crumb %2 is hidden or squeezed beside ☰ %3")
                .arg(step, rect_text(c), rect_text(m))));
    }
    return shot(w, step_shot(out_path, step), 1338);
}

// AC-M6-39-2 (a), (b): the Overview, the detail of «Home», the snapshots of «Home» and the
// retention of the backup with the long name.
int narrow_scene(QQuickWindow* w, QObject*, const QString&, const QString& out_path) {
    const QString home = home_id(w);
    CHECK(1339, !home.isEmpty(), "the backup «Home» is listed");
    switch_tab(w, 0);
    CHECK_RC(narrow_step(w, out_path, QStringLiteral("overview")));
    switch_tab(w, 1);
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, home));
    CHECK(1340, wait_until([&] { return stack_depth(w) == 2; }, 5000), "the detail of «Home» opened");
    CHECK_RC(narrow_step(w, out_path, QStringLiteral("detail")));
    QMetaObject::invokeMethod(w, "showRestoreSnapshots", Q_ARG(QVariant, home), Q_ARG(QVariant, QString()),
        Q_ARG(QVariant, QStringLiteral("Home")));
    QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
    CHECK(1341, snaps && wait_until([&] { return snaps->rowCount() > 0; }, 30000), "the snapshots of «Home» are listed");
    CHECK_RC(narrow_step(w, out_path, QStringLiteral("restore")));
    // A long backup name in the trail does not push ☰ out of the window.
    const QString long_name = backup_named(w, QString::fromUtf8(kLongName));
    CHECK(1365, !long_name.isEmpty(), "the backup with the long name is listed");
    switch_tab(w, 1);
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, long_name));
    QMetaObject::invokeMethod(w, "openBackupRetentionPage", Q_ARG(QVariant, long_name));
    CHECK(1366, wait_until([&] { return stack_depth(w) == 3; }, 5000), "the retention of the long-named backup opened");
    CHECK_RC(narrow_step(w, out_path, QStringLiteral("long")));
    QQuickItem* long_crumb = find_visual_item(w, QStringLiteral("breadcrumbButton_1"));
    CHECK(1368, long_crumb && long_crumb->property("text").toString().endsWith(QChar(0x2026)),
        "(b) the long name is wider than its room in the breadcrumb row and ends in «…»");
    return shot(w, out_path, 1342);
}

// The shown buttons with the text `label` and the other shown items with that text.
std::pair<QList<QQuickItem*>, QList<QQuickItem*>> items_labelled(QQuickWindow* w, const QString& label) {
    QList<QQuickItem*> items;
    collect_visual_descendants(w->contentItem(), items);
    QList<QQuickItem*> buttons;
    QList<QQuickItem*> others;
    for (QQuickItem* it : std::as_const(items)) {
        if (!shown(it)) {
            continue;
        }
        QString text = it->property("text").toString();
        text.remove(QLatin1Char('&'));
        if (text != label) {
            continue;
        }
        (it->inherits("QQuickAbstractButton") ? buttons : others) << it;
    }
    return { buttons, others };
}

bool lies_within(const QQuickItem* it, const QQuickItem* outer) {
    for (const QQuickItem* p = it; p; p = p->parentItem()) {
        if (p == outer) {
            return true;
        }
    }
    return false;
}

// AC-M6-39-3: the detail of «Home» opened from the Overview: (a) «Back Up Now» once in the
// window, the page action; (b) the focus on it.
int backup_now_scene(QQuickWindow* w, QObject*, const QString& lang, const QString& out_path) {
    const QString home = home_id(w);
    CHECK(1343, !home.isEmpty(), "the backup «Home» is listed");
    switch_tab(w, 0);
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, home));
    CHECK(1344, wait_until([&] { return lookup(w, "backupDetailPage") != nullptr && !pages_moving(w); }, 5000),
        "the detail of «Home» opened");
    QQuickItem* button = nullptr;
    wait_until([&] {
        button = action_button(w, QStringLiteral("detailBackupNowAction"));
        return button && lies_within(w->activeFocusItem(), button);
    }, 3000);
    settle(w);
    CHECK(1345, button != nullptr, "the button of «Back Up Now» is shown");
    const QString label = loc(lang, "Back Up Now", "Jetzt sichern");
    const auto [buttons, others] = items_labelled(w, label);
    CHECK(1346, buttons.size() == 1 && buttons.constFirst() == button,
        qPrintable(QStringLiteral("(a) %1 buttons «%2» in the window, expected only the page action").arg(buttons.size()).arg(label)));
    for (QQuickItem* other : others) {
        CHECK(1347, lies_within(other, button),
            qPrintable(QStringLiteral("(a) «%1» is shown again outside the page action: %2").arg(label, describe_focus_item(other))));
    }
    CHECK(1348, lies_within(w->activeFocusItem(), button),
        qPrintable(QStringLiteral("(b) the detail opens with the focus on %1, not on «%2»")
            .arg(describe_focus_item(w->activeFocusItem()), label)));
    return shot(w, out_path, 1349);
}

// AC-M6-39-4: narrow, a snapshot of «Home» open for browsing with its files selected: (a) the
// file list takes the free height of the column and shows more than two rows.
int browse_scene(QQuickWindow* w, QObject*, const QString&, const QString& out_path) {
    const QString home = home_id(w);
    CHECK(1350, !home.isEmpty(), "the backup «Home» is listed");
    QMetaObject::invokeMethod(w, "showRestoreSnapshots", Q_ARG(QVariant, home), Q_ARG(QVariant, QString()),
        Q_ARG(QVariant, QStringLiteral("Home")));
    QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
    CHECK(1351, snaps && wait_until([&] { return snaps->rowCount() > 0; }, 30000), "the snapshots of «Home» are listed");
    settle(w);
    QMetaObject::invokeMethod(w, "openSnapshotBrowser", Q_ARG(QVariant, role_value(snaps, 0, "destinationId")),
        Q_ARG(QVariant, role_value(snaps, 0, "snapshotId")));
    QQuickItem* page = nullptr;
    QQuickItem* list = nullptr;
    QAbstractItemModel* model = nullptr;
    CHECK(1352, wait_until([&] {
        page = lookup(w, "restoreBrowsePage");
        list = lookup(w, "browseListView");
        model = model_named(w, "snapshotBrowseModel");
        return page && list && model && model->property("state").toString() == QLatin1String("done") && model->rowCount() >= 5;
    }, 30000), "the snapshot opened with its files");
    // With a selection, the selection bar takes its row at the bottom too.
    QMetaObject::invokeMethod(model, "selectAll");
    CHECK(1362, wait_until([&] { return model->property("selection_count").toInt() > 0; }, 5000), "the files are selected");
    settle(w);
    CHECK(1353, w->property("narrowMode").toBool(), "the window is narrow");
    // The free height: the page between its header (path and filter) and its footer (selection
    // bar and, narrow, the actions).
    const QRectF column = scene_rect(page);
    auto* header = page->property("header").value<QQuickItem*>();
    auto* footer = page->property("footer").value<QQuickItem*>();
    const double top_edge = shown(header) ? scene_rect(header).bottom() : column.top();
    const double bottom_edge = shown(footer) ? scene_rect(footer).top() : column.bottom();
    const QRectF l = scene_rect(list);
    CHECK(1354, l.height() >= bottom_edge - top_edge - kPx,
        qPrintable(QStringLiteral("(a) the file list %1 is lower than the free height %2..%3 of its column")
            .arg(rect_text(l)).arg(top_edge).arg(bottom_edge)));
    int whole_rows = 0;
    QList<QQuickItem*> items;
    collect_visual_descendants(list, items);
    auto* heading = list->property("headerItem").value<QQuickItem*>();
    const double top = heading ? scene_rect(heading).bottom() : l.top();
    for (QQuickItem* it : std::as_const(items)) {
        if (it->objectName() == QLatin1String("browseEntryRow") && shown(it)) {
            const QRectF r = scene_rect(it);
            whole_rows += (r.top() >= top - kPx && r.bottom() <= l.bottom() + kPx) ? 1 : 0;
        }
    }
    CHECK(1355, whole_rows > 2,
        qPrintable(QStringLiteral("(a) the file list %1 shows %2 whole rows").arg(rect_text(l)).arg(whole_rows)));
    return shot(w, out_path, 1356);
}

// The shown items named `name` in the window.
QList<QQuickItem*> shown_named(QQuickWindow* w, const char* name) {
    QList<QQuickItem*> found;
    const QList<QObject*> named = objects_named(w, name);
    for (QObject* o : named) {
        auto* it = qobject_cast<QQuickItem*>(o);
        if (it && it->isVisible() && it->height() > 0.0) {
            found.append(it);
        }
    }
    return found;
}

// The overall headline of the Overview.
QString headline(QQuickWindow* w) {
    QQuickItem* label = lookup(w, "overallHeadlineLabel");
    return label ? label->property("text").toString() : QString();
}

// The row of the backup `name` in the backups model once the daemon listed `count` backups.
int listed_row(QQuickWindow* w, int count, const QString& name) {
    QAbstractItemModel* backups = model_named(w, "backupsModel");
    wait_until([&] { return backups && backups->rowCount() == count; }, 30000);
    return backups ? m3::row_by_name(backups, name) : -1;
}

// AC-M6-43-1: «Home» and «Photos» are backed up, «Photos» later: (a) the headline names the
// last success of «Home», the older one (`KESTIC_SMOKE_OLDEST_SUCCESS`, Unix seconds).
int last_safe_scene(QQuickWindow* w, QObject*, const QString& lang, const QString& out_path) {
    const qint64 oldest = qEnvironmentVariable("KESTIC_SMOKE_OLDEST_SUCCESS").toLongLong();
    CHECK(4300, oldest > 0, "KESTIC_SMOKE_OLDEST_SUCCESS not set");
    CHECK(4301, listed_row(w, 2, QStringLiteral("Home")) >= 0, "the backups «Home» and «Photos» are listed");
    switch_tab(w, 0);
    const QString time = QDateTime::fromSecsSinceEpoch(oldest).toString(QStringLiteral("HH:mm"));
    const QString expected = loc(lang, "All data backed up · last today ", "Alle Daten gesichert · zuletzt heute ") + time;
    CHECK(4302, wait_until([&] { return headline(w) == expected; }, 10000),
        qPrintable(QStringLiteral("(a) the headline is «%1», expected «%2»").arg(headline(w), expected)));
    settle(w);
    CHECK(4303, has_visible_text(w->contentItem(), expected), "(a) the headline is shown");
    return shot(w, out_path, 4304);
}

// The settings window, opened like the main menu does.
QQuickWindow* settings_window(QQuickWindow* w) {
    QMetaObject::invokeMethod(w, "openSettingsWindow");
    auto* sw = w->findChild<QQuickWindow*>(QStringLiteral("settingsWindow"));
    if (!sw || !wait_until([&] { return sw->isVisible(); }, 3000)) {
        return nullptr;
    }
    finish_incubation(sw);
    wait_until([&] {
        QQuickItem* box = lookup(sw, "manualOnlyHintSpinBox");
        return box && box->height() > 0.0;
    }, 2000);
    return sw;
}

// Sets «Manual only: hint after» in the settings window `sw` to `days` like the field does and
// waits until the daemon sent the value back.
bool save_hint_days(QQuickWindow* sw, QObject* backend, int days) {
    QQuickItem* box = lookup(sw, "manualOnlyHintSpinBox");
    if (!box) {
        return false;
    }
    box->setProperty("value", days);
    QMetaObject::invokeMethod(sw, "saveSettingsFromUi");
    return wait_until([&] { return backend->property("manual_only_hint_days").toInt() == days; }, 10000);
}

// AC-M6-42-1 (e, f): the newer of two snapshots of «Home» was forgotten outside Kestic. The card
// names it with the time of the older one, offers «Back Up Now», and the headline does not say
// «All data backed up».
int snapshot_missing_scene(QQuickWindow* w, QObject*, const QString& lang, const QString& out_path) {
    const int row = listed_row(w, 1, QStringLiteral("Home"));
    CHECK(4370, row >= 0, "the backup «Home» is listed");
    switch_tab(w, 0);
    QAbstractItemModel* backups = model_named(w, "backupsModel");
    const QString expected = loc(lang,
        "Latest snapshot missing from the destination. The destination was changed outside Kestic. "
        "Kestic backs up again on the next run. · Newest snapshot in the destination: 9 days ago",
        "Letzter Snapshot fehlt im Ziel. Das Ziel wurde außerhalb von Kestic verändert. "
        "Kestic sichert beim nächsten Lauf neu. · Neuester Snapshot im Ziel: vor 9 Tagen");
    CHECK(4371, wait_until([&] { return role_value(backups, row, "statusText").toString() == expected; }, 10000),
        qPrintable(QStringLiteral("(e, f) the card reads «%1», expected «%2»")
            .arg(role_value(backups, row, "statusText").toString(), expected)));
    settle(w);
    CHECK(4372, has_visible_text(w->contentItem(), role_value(backups, row, "statusText").toString()),
        "(e) the text is shown on the card");
    const QList<QQuickItem*> buttons = shown_named(w, "overviewBackUpNowButton");
    CHECK(4373, buttons.size() == 1, "(e) the card shows «Back Up Now»");
    CHECK(4374, buttons.constFirst()->isEnabled(), "(e) «Back Up Now» can be clicked");
    const QString attention = loc(lang, "1 backup needs attention", "1 Backup braucht Aufmerksamkeit");
    CHECK(4375, headline(w) == attention,
        qPrintable(QStringLiteral("(e) the headline is «%1», expected «%2»").arg(headline(w), attention)));
    return shot(w, out_path, 4376);
}

// AC-M6-43-2, -5: «Manual» (manual only) was last backed up five days ago. With the default
// threshold (a) of 7 days its card shows its last backup; the field «Manual only: hint after
// days» in the settings is set to 3 (c), after which the card shows (a) «Not backed up for 5
// days», (b) not «overdue», and the headline names nothing overdue.
int manual_hint_scene(QQuickWindow* w, QObject* backend, const QString& lang, const QString& out_path) {
    const int row = listed_row(w, 1, QStringLiteral("Manual"));
    CHECK(4310, row >= 0, "the backup «Manual» is listed");
    switch_tab(w, 0);
    QAbstractItemModel* backups = model_named(w, "backupsModel");
    const QString before = role_value(backups, row, "statusText").toString();
    CHECK(4311, before.startsWith(loc(lang, "Backed up · ", "Gesichert · ")),
        qPrintable(QStringLiteral("(c) below the threshold the card reads «%1»").arg(before)));

    QQuickWindow* sw = settings_window(w);
    CHECK(4312, sw != nullptr, "the settings window opened");
    QQuickItem* box = lookup(sw, "manualOnlyHintSpinBox");
    CHECK(4313, box != nullptr && box->isVisible(), "(a) the field «Manual only: hint after days» is shown");
    CHECK(4314, box->property("value").toInt() == 7,
        qPrintable(QStringLiteral("(a) the field holds %1, expected the default 7").arg(box->property("value").toInt())));
    const QString label = loc(lang, "Manual only: hint after days:", "Nur manuell: Hinweis nach Tagen:");
    CHECK(4315, wait_until([&] { return has_visible_text(sw->contentItem(), label); }, 3000), "(a) the field has its label");
    CHECK(4316, save_hint_days(sw, backend, 3), "(b) the daemon saved the threshold 3");
    settle(w);
    CHECK_RC(shot(sw, step_shot(out_path, QStringLiteral("settings")), 4317));
    sw->close();

    const QString hint = loc(lang, "Not backed up for 5 days", "Seit 5 Tagen nicht gesichert");
    CHECK(4318, wait_until([&] { return role_value(backups, row, "statusText").toString() == hint; }, 10000),
        qPrintable(QStringLiteral("(a, c) the card reads «%1», expected «%2»")
            .arg(role_value(backups, row, "statusText").toString(), hint)));
    settle(w);
    CHECK(4319, has_visible_text(w->contentItem(), hint), "(a) the hint is shown on the card");
    CHECK(4320, !role_value(backups, row, "isOverdue").toBool(), "(b) «Manual» is not overdue");
    const QString overdue = loc(lang, "verdue", "berfällig");
    CHECK(4321, !headline(w).contains(overdue, Qt::CaseInsensitive),
        qPrintable(QStringLiteral("(b) the headline «%1» names something overdue").arg(headline(w))));
    const int rc = shot(w, out_path, 4322);

    QQuickWindow* again = settings_window(w);
    CHECK(4323, again != nullptr && save_hint_days(again, backend, 7), "the threshold is back at 7");
    again->close();
    return rc;
}

// The text of the one shown item named `name`, or an empty string.
QString only_shown_text(QQuickWindow* w, const char* name) {
    const QList<QQuickItem*> items = shown_named(w, name);
    return items.size() == 1 ? items.constFirst()->property("text").toString() : QString();
}

// AC-M6-43-4: «Laptop» waits for AC power, «Photos» has lost its source, so its «Back Up Now»
// is disabled, and «NAS» still holds backups, so «Remove Destination…» is disabled: (a) each
// reason is a line of text on the card and the page, not only a tooltip.
int reasons_scene(QQuickWindow* w, QObject*, const QString& lang, const QString& out_path) {
    const int laptop = listed_row(w, 3, QStringLiteral("Laptop"));
    QAbstractItemModel* backups = model_named(w, "backupsModel");
    const int photos = m3::row_by_name(backups, QStringLiteral("Photos"));
    CHECK2(4330, laptop >= 0, photos >= 0, "the backups «Laptop» and «Photos» are listed");
    switch_tab(w, 0);
    settle(w);
    QQuickItem* content = w->contentItem();
    const QString waiting = loc(lang, "Waiting: AC power", "Wartet: Netzstrom");
    CHECK(4331, role_value(backups, laptop, "statusText").toString() == waiting,
        qPrintable(QStringLiteral("«Laptop» reads «%1»").arg(role_value(backups, laptop, "statusText").toString())));
    const QStringList reasons = role_value(backups, laptop, "pendingReasonsText").toString().split(QLatin1Char('\n'), Qt::SkipEmptyParts);
    CHECK(4332, !reasons.isEmpty(), "«Laptop» has a reason to wait");
    for (const QString& reason : reasons) {
        CHECK(4333, has_visible_text(content, reason),
            qPrintable(QStringLiteral("(a) the reason «%1» of «Laptop» is no line on its card").arg(reason)));
    }
    const QString unavailable = role_value(backups, photos, "availabilityReason").toString();
    CHECK(4334, !role_value(backups, photos, "available").toBool() && !unavailable.isEmpty(),
        "«Photos» cannot start and has a reason");
    // The card of «Photos» says the reason once: as a reason to wait, not again below it.
    const QString photos_waits = role_value(backups, photos, "pendingReasonsText").toString();
    CHECK(4335, photos_waits.contains(unavailable, Qt::CaseInsensitive) && has_visible_text(content, photos_waits),
        qPrintable(QStringLiteral("(a) the card of «Photos» shows «%1» as a line of text, it reads «%2»").arg(unavailable, photos_waits)));
    CHECK(4344, shown_named(w, "cardBackUpNowReasonLabel").isEmpty(),
        "the card of «Photos» does not repeat the reason below its reasons to wait");
    CHECK_RC(shot(w, out_path, 4336));

    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, backup_id_at(w, photos)));
    CHECK(4337, wait_until([&] { return lookup(w, "backupDetailPage") != nullptr && !pages_moving(w); }, 5000),
        "the detail of «Photos» opened");
    settle(w);
    QQuickItem* now = action_button(w, QStringLiteral("detailBackupNowAction"));
    CHECK(4338, now != nullptr && !now->isEnabled(), "«Back Up Now» of «Photos» is disabled");
    CHECK(4339, only_shown_text(w, "backupDetailMorePendingReasonsLabel").contains(unavailable, Qt::CaseInsensitive),
        qPrintable(QStringLiteral("(a) the detail of «Photos» shows «%1» as a line of text, it reads «%2»")
            .arg(unavailable, only_shown_text(w, "backupDetailMorePendingReasonsLabel"))));
    CHECK(4345, only_shown_text(w, "backupDetailUnavailableReason").contains(unavailable, Qt::CaseInsensitive),
        qPrintable(QStringLiteral("(a) the disabled «Back Up Now» of «Photos» names «%1» as a line of text, it reads «%2»")
            .arg(unavailable, only_shown_text(w, "backupDetailUnavailableReason"))));
    CHECK_RC(shot(w, step_shot(out_path, QStringLiteral("detail")), 4340));

    switch_tab(w, 2);
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, destination_id_at(w, 0)));
    CHECK(4341, wait_until([&] { return !shown_named(w, "destRemoveReasonLabel").isEmpty() && !pages_moving(w); }, 5000),
        "(a) the detail of «NAS» says why «Remove Destination…» is disabled");
    settle(w);
    const QString remove = only_shown_text(w, "destRemoveReasonLabel");
    CHECK(4342, !remove.isEmpty() && has_visible_text(content, remove), "(a) the reason is a line of text");
    return shot(w, step_shot(out_path, QStringLiteral("destination")), 4343);
}

// AC-M6-43-3: of «Home», «Laptop» and «Photos» only «Home» can start: (a) «Only 1 of 3 backups
// can start now.» stands by «Back Up All Now»; (b) after it, the banner names for each skipped
// backup its reason and the action that fixes it.
int start_all_scene(QQuickWindow* w, QObject* backend, const QString& lang, const QString& out_path) {
    CHECK(4350, listed_row(w, 3, QStringLiteral("Home")) >= 0, "the three backups are listed");
    switch_tab(w, 0);
    settle(w);
    const QString hint = loc(lang, "Only 1 of 3 backups can start now.", "Nur 1 von 3 Backups können jetzt starten.");
    CHECK(4351, only_shown_text(w, "backUpAllHintLabel") == hint,
        qPrintable(QStringLiteral("(a) the hint by «Back Up All Now» is «%1»").arg(only_shown_text(w, "backUpAllHintLabel"))));
    QQuickItem* all = action_button(w, QStringLiteral("backUpAllAction"));
    QQuickItem* hint_label = shown_named(w, "backUpAllHintLabel").constFirst();
    CHECK(4352, all != nullptr && scene_rect(hint_label).bottom() > scene_rect(all).top()
            && scene_rect(hint_label).top() < scene_rect(all).bottom(),
        "(a) the hint stands in the row of «Back Up All Now»");
    CHECK(4353, shown_named(w, "startAllSkippedBanner").isEmpty(), "(a) no banner before the click");
    QMetaObject::invokeMethod(backend, "startAllBackups");
    CHECK(4354, wait_until([&] { return !shown_named(w, "startAllSkippedBanner").isEmpty(); }, 10000),
        "(b) the banner «skipped» is shown");
    settle(w);
    const QList<QQuickItem*> skipped = shown_named(w, "startAllSkippedBanner");
    const QString text = skipped.size() == 1 ? skipped.constFirst()->property("plainText").toString() : QString();
    const QRegularExpression photos(loc(lang, "Photos \\([^;()]+; connect the source\\)", "Photos \\([^;()]+; Quelle anschließen\\)"));
    const QRegularExpression laptop(loc(lang, "Laptop \\([^;()]+; start it with ‘Back Up Now’ on its card\\)",
        "Laptop \\([^;()]+; auf der Karte mit „Jetzt sichern“ starten\\)"));
    CHECK(4355, photos.match(text).hasMatch(),
        qPrintable(QStringLiteral("(b) the banner «%1» names no reason and fix for «Photos»").arg(text)));
    CHECK(4356, laptop.match(text).hasMatch(),
        qPrintable(QStringLiteral("(b) the banner «%1» names no reason and fix for «Laptop»").arg(text)));
    QQuickItem* banner = shown_named(w, "startAllSkippedBanner").constFirst();
    CHECK(4358, wait_until([&] { return banner->opacity() >= 1.0; }, 3000), "the banner faded in");
    return shot(w, out_path, 4357);
}

} // namespace

void run_header_scene(QQuickWindow* window, QObject* backend, const QString& scene,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path, const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, QObject*, const QString&, const QString&)> kScenarios[] = {
        { "m6-header-wide", wide_scene },
        { "m6-header-empty", empty_scene },
        { "m6-header-narrow", narrow_scene },
        { "m6-header-backup-now", backup_now_scene },
        { "m6-header-browse", browse_scene },
        { "m6-overview-last-safe", last_safe_scene },
        { "m6-overview-manual-hint", manual_hint_scene },
        { "m6-overview-snapshot-missing", snapshot_missing_scene },
        { "m6-overview-reasons", reasons_scene },
        { "m6-overview-start-all", start_all_scene },
    };
    int rc = -1;
    if (auto* fn = find_scenario(kScenarios, scene)) {
        rc = wait_until([&] { return backend->property("daemon_reachable").toBool(); }, 30000)
            ? fn(window, backend, lang, out_path)
            : 1357;
    }
    exit_scenario("M6", scene, rc, 1359, *warnings);
}

} // namespace kestic::smoke
