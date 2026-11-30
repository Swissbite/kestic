// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S39 smoke scenes: the page actions in the header of each column in the wide window, in the
// footer and ☰ in the breadcrumb row in the narrow one, «Back Up Now» once on the backup detail,
// and the file list of «Restore» in the narrow window. The Rust tests are in
// `daemon/tests/m6_s39_gui_smoke.rs`.

#include "src/smoke_common.h"
#include "src/smoke_helper.h"
#include "src/smoke_m3_util.h"
#include "src/smoke_m6.h"
#include <QQmlListReference>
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
    // One more round for the layouts of the bars that the new pages brought.
    wait_ms(120);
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
            && QQmlProperty::read(it, QStringLiteral("icon.name")).toString() == QLatin1String("overflow-menu")) {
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

// The other screenshot of a step: `out_path` with `-<step>` before the extension.
// The id of the backup «Home» of the test, or an empty string.
QString home_id(QQuickWindow* w) {
    wait_until([&] { return !backup_id_at(w, 1).isEmpty(); }, 30000);
    QAbstractItemModel* backups = model_named(w, "backupsModel");
    const int row = backups ? m3::row_by_name(backups, QStringLiteral("Home")) : -1;
    return row >= 0 ? backup_id_at(w, row) : QString();
}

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
        // A bar that holds other controls (the search field of the snapshots) is no empty bar.
        CHECK(1301, !shown(header) || header->property("hasLeading").toBool(),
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
int wide_scene(QQuickWindow* w, QObject*, const QString&, const QString& out_path) {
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

    QQuickItem* menu = lookup(w, "mainMenuButton");
    QQuickItem* crumbs = lookup(w, "breadcrumbToolBar");
    CHECK(1331, shown(menu) && shown(crumbs), "(b) ☰ and the breadcrumb row are shown");
    CHECK(1332, !shown(lookup(w, "topNavBar")), "(b) no tab bar at the top");
    bool in_row = false;
    for (QQuickItem* p = menu->parentItem(); p; p = p->parentItem()) {
        in_row = in_row || p == crumbs;
    }
    CHECK(1333, in_row, qPrintable(QStringLiteral("(b) step %1: ☰ is not in the breadcrumb row").arg(step)));
    const QRectF row = scene_rect(crumbs);
    const QRectF m = scene_rect(menu);
    CHECK(1334, inside(m, row) && m.right() >= row.right() - m.width(),
        qPrintable(QStringLiteral("(b) step %1: ☰ %2 is not at the right end of the breadcrumb row %3")
            .arg(step, rect_text(m), rect_text(row))));
    QQuickItem* window_header = lookup(w, "mainHeaderArea");
    CHECK(1335, window_header && std::abs(scene_rect(window_header).bottom() - row.bottom()) <= kPx,
        qPrintable(QStringLiteral("(b) step %1: a row of its own below the breadcrumb row").arg(step)));
    if (stack_depth(w) > 1) {
        QQuickItem* current = find_visual_item(w, QStringLiteral("breadcrumbCurrentLabel"));
        CHECK(1336, shown(current), qPrintable(QStringLiteral("(b) step %1 shows no breadcrumb").arg(step)));
        CHECK(1337, std::abs(scene_rect(current).center().y() - m.center().y()) <= 2.0,
            qPrintable(QStringLiteral("(b) step %1: ☰ %2 and the breadcrumb %3 are not in one row")
                .arg(step, rect_text(m), rect_text(scene_rect(current)))));
    }
    return shot(w, step_shot(out_path, step), 1338);
}

// AC-M6-39-2 (a), (b): the Overview, the detail of «Home» and the snapshots of «Home».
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
    // The free height: the page below its header, down to its selection bar when one shows.
    const QRectF column = scene_rect(page);
    auto* footer = page->property("footer").value<QQuickItem*>();
    const double bottom = shown(footer) ? scene_rect(footer).top() : column.bottom();
    const QRectF l = scene_rect(list);
    CHECK(1354, l.bottom() >= bottom - kPx,
        qPrintable(QStringLiteral("(a) the file list %1 ends above the bottom of its column at %2").arg(rect_text(l)).arg(bottom)));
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

} // namespace

void run_header_scene(QQuickWindow* window, QObject* backend, const QString& scene,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path, const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, QObject*, const QString&, const QString&)> kScenarios[] = {
        { "m6-header-wide", wide_scene },
        { "m6-header-empty", empty_scene },
        { "m6-header-narrow", narrow_scene },
        { "m6-header-backup-now", backup_now_scene },
        { "m6-header-browse", browse_scene },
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
