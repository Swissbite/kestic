// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S26 smoke scenes: the keys of the main window (Ctrl+Q and Ctrl+W, Alt+1 … Alt+5, Alt+Left,
// F2, Ctrl+F) and the menus that open at their button, card or row. The Rust tests are in
// `daemon/tests/m6_s26_gui_smoke.rs`.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include <QAccessible>
#include <QFile>
#include <QSignalSpy>
#include <QGuiApplication>
#include <QKeySequence>
#include <QQmlListReference>
#include <QQmlProperty>
#include <QRectF>
#include <QSet>
#include <QVariantList>
#include <algorithm>
#include <cmath>
#include <tuple>
#include <utility>

namespace kestic::smoke {

namespace {

using m3::loc;

inline void settle(QQuickWindow* w) { settle_pages(w); }
inline QQuickItem* visible_named(QQuickWindow* w, const char* name) { return visible_item(w, name); }

QString top_page_name(QQuickWindow* w) {
    QQuickItem* page = top_page(w);
    return page ? page->objectName() : QString();
}

// Where the open popup `menu` is drawn, in window coordinates.
QRectF popup_rect(QObject* menu) {
    auto* content = menu->property("contentItem").value<QQuickItem*>();
    QQuickItem* drawn = content ? content->parentItem() : nullptr;
    return drawn ? scene_rect(drawn) : QRectF();
}

// The open menu starts at the lower or the upper edge of `anchor` and overlaps it sideways.
bool opens_at(QObject* menu, QQuickItem* anchor) {
    const QRectF m = popup_rect(menu);
    const QRectF a = scene_rect(anchor);
    const double tolerance = 3.0;
    const bool below = std::abs(m.top() - a.bottom()) <= tolerance;
    const bool above = std::abs(m.bottom() - a.top()) <= tolerance;
    return (below || above) && m.left() < a.right() && m.right() > a.left();
}

QString where(QObject* menu, QQuickItem* anchor) {
    const QRectF m = popup_rect(menu);
    const QRectF a = scene_rect(anchor);
    return QStringLiteral("menu %1,%2 %3×%4, anchor %5,%6 %7×%8")
        .arg(m.x()).arg(m.y()).arg(m.width()).arg(m.height())
        .arg(a.x()).arg(a.y()).arg(a.width()).arg(a.height());
}

bool close_menu(QQuickWindow* w, QObject* menu) {
    send_key(w, Qt::Key_Escape);
    return wait_until([&] { return is_closed(menu); }, 2000);
}

// The key sequences a shortcut entry stands for: a standard key or a text such as "F2".
QList<QKeySequence> sequences_of(const QVariant& entry) {
    if (!entry.isValid() || entry.isNull()) {
        return {};
    }
    if (entry.typeId() == QMetaType::QString) {
        return { QKeySequence(entry.toString()) };
    }
    if (entry.typeId() == QMetaType::QKeySequence) {
        return { entry.value<QKeySequence>() };
    }
    bool ok = false;
    const int standard = entry.toInt(&ok);
    return ok ? QKeySequence::keyBindings(static_cast<QKeySequence::StandardKey>(standard)) : QList<QKeySequence> {};
}

// The shortcut entry stands for `key`, or is the standard key `alias` (which the desktop maps to
// `key` where this platform may not).
bool entry_matches(const QVariant& entry, const QKeySequence& key, QKeySequence::StandardKey alias) {
    const bool is_text = entry.typeId() == QMetaType::QString || entry.typeId() == QMetaType::QKeySequence;
    bool ok = false;
    if (alias != QKeySequence::UnknownKey && !is_text && entry.toInt(&ok) == alias && ok) {
        return true;
    }
    const QList<QKeySequence> seqs = sequences_of(entry);
    return std::any_of(seqs.cbegin(), seqs.cend(), [&](const QKeySequence& s) { return s == key; });
}

// The window `o` belongs to: that of the first item or window among it and its parents.
QQuickWindow* window_of(QObject* o) {
    for (QObject* p = o; p; p = p->parent()) {
        if (auto* item = qobject_cast<QQuickItem*>(p)) {
            return item->window();
        }
        if (auto* win = qobject_cast<QQuickWindow*>(p)) {
            return win;
        }
    }
    return nullptr;
}

// The names (or classes) of the first parents of `o`, for messages.
QString owners_of(QObject* o) {
    QStringList owners;
    for (QObject* p = o->parent(); p && owners.size() < 4; p = p->parent()) {
        owners.append(p->objectName().isEmpty() ? QLatin1String(p->metaObject()->className()) : p->objectName());
    }
    return owners.join(QLatin1Char('/'));
}

// Every enabled shortcut and action that `key` (or the standard key `alias`) triggers in the
// window `w`: those of the window and those of any window that act in the whole application.
QStringList enabled_shortcuts_for(QQuickWindow* w, const QKeySequence& key,
    QKeySequence::StandardKey alias = QKeySequence::UnknownKey) {
    QList<QObject*> all;
    collect_all_qobjects(w, all);
    const auto windows = QGuiApplication::topLevelWindows();
    for (QWindow* other : windows) {
        collect_all_qobjects(other, all);
    }
    QList<QQuickItem*> items;
    collect_visual_descendants(w->contentItem(), items);
    for (QQuickItem* it : std::as_const(items)) {
        collect_all_qobjects(it, all);
    }
    QSet<QObject*> seen;
    QStringList hits;
    for (QObject* o : std::as_const(all)) {
        const bool app_wide = o->property("context").toInt() == Qt::ApplicationShortcut;
        if (seen.contains(o) || !o->property("enabled").toBool() || (window_of(o) != w && !app_wide)) {
            continue;
        }
        seen.insert(o);
        bool hit = false;
        if (o->inherits("QQuickShortcut")) {
            hit = entry_matches(o->property("sequence"), key, alias);
            const QVariantList entries = o->property("sequences").toList();
            for (const QVariant& entry : entries) {
                hit = hit || entry_matches(entry, key, alias);
            }
        } else if (o->inherits("QQuickAction")) {
            hit = entry_matches(o->property("shortcut"), key, alias);
        }
        if (hit) {
            hits.append(QStringLiteral("%1 '%2' in %3").arg(QLatin1String(o->metaObject()->className()),
                o->objectName(), owners_of(o)));
        }
    }
    return hits;
}

QString accessible_text(QObject* obj, QAccessible::Text kind) {
    QAccessibleInterface* iface = QAccessible::queryAccessibleInterface(obj);
    return iface ? iface->text(kind) : QString();
}

QAccessible::Role accessible_role(QObject* obj) {
    QAccessibleInterface* iface = QAccessible::queryAccessibleInterface(obj);
    return iface ? iface->role() : QAccessible::NoRole;
}

// The popup layer shows `text` (a tooltip) within `ms`.
bool overlay_shows(QQuickWindow* w, const QString& text, int ms) {
    QQuickItem* overlay = nullptr;
    const auto layers = w->contentItem()->childItems();
    for (QQuickItem* child : layers) {
        if (child->inherits("QQuickOverlay")) {
            overlay = child;
        }
    }
    return overlay && wait_until([&] { return has_visible_text(overlay, text); }, ms);
}

// The pointer rests on `item`.
void hover(QQuickWindow* w, QQuickItem* item) {
    send_mouse(w, item->mapToScene(QPointF(item->width() / 2.0, item->height() / 2.0)), Qt::NoButton,
        QEvent::MouseMove, 20);
}

// The pointer leaves for the window's top left corner.
void unhover(QQuickWindow* w) {
    send_mouse(w, QPointF(1, 1), Qt::NoButton, QEvent::MouseMove, 20);
}

// The shown button of the window's toolbars whose action is called `action_name`.
QQuickItem* button_of(QQuickWindow* w, const char* action_name) {
    QList<QQuickItem*> items;
    collect_visual_descendants(w->contentItem(), items);
    for (QQuickItem* it : std::as_const(items)) {
        QObject* action = it->property("action").value<QObject*>();
        if (it->isVisible() && action && action->objectName() == QLatin1String(action_name)
            && it->inherits("QQuickAbstractButton")) {
            return it;
        }
    }
    return nullptr;
}

// The overflow button ⋮ of the actions of `page` (in the header of its column, or narrow in its footer).
QQuickItem* overflow_button_of(QQuickWindow* w, QQuickItem* page) {
    const QRectF column = scene_rect(page);
    QList<QQuickItem*> items;
    collect_visual_descendants(w->contentItem(), items);
    for (QQuickItem* it : std::as_const(items)) {
        const QPointF at = it->mapToScene(QPointF(it->width() / 2.0, 0));
        if (it->isVisible() && it->inherits("QQuickAbstractButton") && at.x() > column.left() && at.x() < column.right()
            && QQmlProperty::read(it, QStringLiteral("icon.name")).toString() == QLatin1String("overflow-menu-symbolic")) {
            return it;
        }
    }
    return nullptr;
}

// The daemon answered and both backups of the test («Home», «Photos») are listed.
bool wait_ready(QQuickWindow* w, QObject* backend) {
    return wait_until([&] {
        return backend->property("daemon_reachable").toBool() && !backup_id_at(w, 1).isEmpty();
    }, 30000);
}

QString backup_name_at(QQuickWindow* w, int row) {
    return role_value(model_named(w, "backupsModel"), row, "name").toString();
}

// The id of the backup called `name`.
QString backup_id_named(QQuickWindow* w, const char* name) {
    for (int row = 0; row < 2; ++row) {
        if (backup_name_at(w, row) == QLatin1String(name)) {
            return backup_id_at(w, row);
        }
    }
    return QString();
}

void focus_page(QQuickWindow* w, QQuickItem* page) {
    QMetaObject::invokeMethod(w, "focusPageContent", Q_ARG(QVariant, QVariant::fromValue(page)), Q_ARG(QVariant, false));
    wait_until([&] { return holds_focus(w, page); }, 2000);
}

// The tab buttons of `bar` from left to right.
QList<QQuickItem*> tab_buttons(QQuickItem* bar) {
    QList<QQuickItem*> items;
    collect_visual_descendants(bar, items);
    QList<QQuickItem*> buttons;
    for (QQuickItem* it : std::as_const(items)) {
        if (it->isVisible() && it->inherits("QQuickAbstractButton") && it->property("action").value<QObject*>()) {
            buttons.append(it);
        }
    }
    std::sort(buttons.begin(), buttons.end(), [](QQuickItem* a, QQuickItem* b) {
        return a->mapToScene(QPointF(0, 0)).x() < b->mapToScene(QPointF(0, 0)).x();
    });
    return buttons;
}

// The first page of each navigation entry, by `tabIndex`.
QString first_page_of(int tab) {
    switch (tab) {
    case 0: return QStringLiteral("overviewPage");
    case 1: return QStringLiteral("backupsListPage");
    case 2: return QStringLiteral("destinationsListPage");
    case 3: return QStringLiteral("historyPage");
    case 4: return QStringLiteral("restorePage");
    default: return QString();
    }
}

// AC-M6-26-2: Alt+1 … Alt+5 select (a) the n-th entry of the navigation in the order the tab bar
// shows it, with its page; (b) in the wide window (tab bar at the top) and in the narrow one (at
// the bottom).
int nav_checks(QQuickWindow* w, QObject* backend, const QString& out_path) {
    CHECK(2600, wait_ready(w, backend), "the backups never arrived");
    const bool narrow = w->property("narrowMode").toBool();
    QQuickItem* bar = visible_named(w, narrow ? "bottomNavBar" : "topNavBar");
    CHECK(2601, bar != nullptr, "(b) the tab bar of this layout is not shown");
    for (int n = 5; n >= 1; --n) {
        send_key(w, Qt::Key_0 + n, Qt::AltModifier);
        settle(w);
        const QList<QQuickItem*> buttons = tab_buttons(bar);
        CHECK(2602, buttons.size() == 5, qPrintable(QStringLiteral("the tab bar shows %1 tabs").arg(buttons.size())));
        int checked = 0;
        for (QQuickItem* b : buttons) {
            checked += b->property("checked").toBool() ? 1 : 0;
        }
        QQuickItem* nth = buttons.at(n - 1);
        CHECK(2603, nth->property("checked").toBool() && checked == 1,
              qPrintable(QStringLiteral("(a) Alt+%1 did not select tab %1 «%2»").arg(n).arg(nth->property("text").toString())));
        const int tab = nth->property("action").value<QObject*>()->property("tabIndex").toInt();
        CHECK_EQ(2604, QString::number(w->property("activeTab").toInt()), QString::number(tab), "(a) the active tab");
        CHECK_EQ(2605, page_at(w, 0) ? page_at(w, 0)->objectName() : QString(), first_page_of(tab), "(a) the page of the tab");
    }
    return shot(w, out_path, 2606);
}

// Opens a page below the top page of the Backups tab: the full configuration of «Home» (in the
// narrow window after its detail).
bool open_subpage(QQuickWindow* w, const QString& home) {
    if (w->property("narrowMode").toBool()) {
        QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, home));
        settle(w);
    }
    QMetaObject::invokeMethod(w, "openBackupFullConfigPage", Q_ARG(QVariant, home));
    settle(w);
    return top_page_name(w) == QLatin1String("backupFullConfigPage");
}

// AC-M6-26-3: Alt+Left (a) goes back one page exactly like a click on «Back»; (b) does nothing on
// the top page, where «Back» is not shown.
int back_checks(QQuickWindow* w, QObject* backend, const QString& out_path) {
    CHECK(2610, wait_ready(w, backend), "the backups never arrived");
    const QString home = backup_id_named(w, "Home");
    switch_tab(w, 1);
    QQuickItem* back = lookup(w, "breadcrumbBackButton");
    CHECK(2611, back && !back->isVisible(), "«Back» is shown on the top page");
    const int top_depth = stack_depth(w);
    QQuickItem* focus = w->activeFocusItem();
    send_key(w, Qt::Key_Left, Qt::AltModifier);
    settle(w);
    CHECK_EQ(2612, QString::number(stack_depth(w)), QString::number(top_depth), "(b) Alt+Left changed the pages on the top page");
    CHECK_EQ(2613, QString::number(w->property("activeTab").toInt()), QStringLiteral("1"), "(b) Alt+Left changed the tab");
    CHECK(2614, w->activeFocusItem() == focus, "(b) Alt+Left moved the focus on the top page");

    CHECK(2615, open_subpage(w, home), "the full configuration did not open");
    const QStringList hits = enabled_shortcuts_for(w, QKeySequence(Qt::ALT | Qt::Key_Left), QKeySequence::Back);
    CHECK(2622, hits.size() == 1, qPrintable(QStringLiteral("(a) %1 shortcuts react to Alt+Left: %2")
        .arg(hits.size()).arg(hits.join(QStringLiteral("; ")))));
    const int sub_depth = stack_depth(w);
    CHECK(2616, back->isVisible() && click_ui_item(w, back, "Back"), "«Back» is not shown on the subpage");
    settle(w);
    const int clicked_depth = stack_depth(w);
    const QString clicked_top = top_page_name(w);
    CHECK(2617, clicked_depth == sub_depth - 1, "«Back» did not go back one page");

    CHECK(2618, open_subpage(w, home), "the full configuration did not open again");
    send_key(w, Qt::Key_Left, Qt::AltModifier);
    settle(w);
    CHECK_EQ(2619, QString::number(stack_depth(w)), QString::number(clicked_depth), "(a) Alt+Left and «Back» leave different depths");
    CHECK_EQ(2620, top_page_name(w), clicked_top, "(a) Alt+Left and «Back» show different pages");
    return shot(w, out_path, 2621);
}

// The rename dialog is open for `backup_id`.
bool rename_open_for(QQuickWindow* w, QObject* dialog, const QString& backup_id) {
    return wait_until([&] { return is_open(dialog); }, 2000) && w->property("renameBackupId").toString() == backup_id;
}

// AC-M6-26-4: F2 on the detail of «Photos» opens (a) the dialog of ⋮ «Rename…» for «Photos».
int rename_detail_checks(QQuickWindow* w, QObject* dialog, const QString& photos, const QString& out_path) {
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, photos));
    settle(w);
    QQuickItem* detail = page_at(w, stack_depth(w) - 1);
    CHECK(2630, detail && detail->objectName() == QLatin1String("backupDetailPage")
          && detail->property("backupId").toString() == photos, "the detail of «Photos» did not open");
    focus_page(w, detail);
    CHECK(2631, holds_focus(w, detail), "the detail has no focus");
    send_key(w, Qt::Key_F2);
    CHECK(2632, rename_open_for(w, dialog, photos), "(a) F2 on the detail did not open «Rename…» for its backup");
    CHECK_RC(shot(w, out_path, 2626));
    CHECK_EQ(2633, w->property("renameBackupCurrentName").toString(), QStringLiteral("Photos"), "(a) the dialog names the backup");
    CHECK(2634, close_menu(w, dialog), "Esc did not close «Rename…»");
    QObject* action = nullptr;
    const auto actions = objects_named(w, "backupDetailRenameAction");
    for (QObject* o : actions) {
        if (o->parent() == detail || detail->isAncestorOf(qobject_cast<QQuickItem*>(o->parent()))) {
            action = o;
        }
    }
    CHECK(2635, action != nullptr, "the detail has no ⋮ «Rename…»");
    trigger(action);
    CHECK(2636, rename_open_for(w, dialog, photos), "(a) ⋮ «Rename…» opens another dialog than F2");
    CHECK(2637, close_menu(w, dialog), "Esc did not close «Rename…»");
    return 0;
}

// AC-M6-26-7: with the focus on the row of «Photos» in «Backups» (the detail beside it shows
// «Home» in the wide window), F2 opens (a) «Rename…» for «Photos».
int rename_row_checks(QQuickWindow* w, QObject* dialog, const QString& home, const QString& photos,
    const QString& out_path) {
    switch_tab(w, 1);
    QQuickItem* list = lookup(w, "backupsListView");
    CHECK(2640, list && wait_until([&] { return holds_focus(w, list); }, 3000), "the backup list has no focus");
    const int photos_row = backup_name_at(w, 0) == QLatin1String("Photos") ? 0 : 1;
    press_until(w, photos_row == 1 ? Qt::Key_Down : Qt::Key_Up,
        [&] { return list->property("currentIndex").toInt() == photos_row; }, 1000);
    CHECK(2641, list->property("currentIndex").toInt() == photos_row && holds_focus(w, list),
          "the arrow key did not reach the row of «Photos»");
    if (!w->property("narrowMode").toBool()) {
        QQuickItem* detail = page_at(w, 1);
        CHECK(2642, detail && detail->property("backupId").toString() == home, "the detail beside the list does not show «Home»");
    }
    send_key(w, Qt::Key_F2);
    CHECK(2643, rename_open_for(w, dialog, photos), "(a) F2 on the row did not open «Rename…» for «Photos»");
    CHECK_RC(shot(w, out_path, 2628));
    CHECK(2644, close_menu(w, dialog), "Esc did not close «Rename…»");
    return 0;
}

// The rename dialog, the ids of «Home» and «Photos», once the backups arrived; null without them.
QObject* rename_setup(QQuickWindow* w, QObject* backend, QString* home, QString* photos) {
    if (!wait_ready(w, backend)) {
        return nullptr;
    }
    *home = backup_id_named(w, "Home");
    *photos = backup_id_named(w, "Photos");
    return lookup<QObject>(w, "renameBackupDialog");
}

int rename_detail_scene(QQuickWindow* w, QObject* backend, const QString& out_path) {
    QString home;
    QString photos;
    QObject* dialog = rename_setup(w, backend, &home, &photos);
    CHECK(2625, dialog != nullptr, "the backups or the rename dialog are missing");
    // The screenshot shows the dialog that F2 opened.
    return rename_detail_checks(w, dialog, photos, out_path);
}

int rename_row_scene(QQuickWindow* w, QObject* backend, const QString& out_path) {
    QString home;
    QString photos;
    QObject* dialog = rename_setup(w, backend, &home, &photos);
    CHECK(2627, dialog != nullptr, "the backups or the rename dialog are missing");
    // The screenshot shows the dialog that F2 opened.
    return rename_row_checks(w, dialog, home, photos, out_path);
}

// Presses Ctrl+F where `field_name` (or no field, for nullptr) should take it: (a) exactly one
// enabled shortcut reacts to Ctrl+F, none without a field; (b) Ctrl+F focuses that field.
// The codes of `expect_find`: the count of shortcuts, the field shown, the field focused.
struct FindCodes {
    int count;
    int shown;
    int focused;
};

int expect_find(QQuickWindow* w, FindCodes codes, const char* field_name, const char* where_text) {
    const QStringList hits = enabled_shortcuts_for(w, QKeySequence(Qt::CTRL | Qt::Key_F));
    CHECK(codes.count, hits.size() == (field_name ? 1 : 0),
          qPrintable(QStringLiteral("(a) %1: %2 shortcuts react to Ctrl+F: %3")
              .arg(QLatin1String(where_text)).arg(hits.size()).arg(hits.join(QStringLiteral("; ")))));
    if (!field_name) {
        return 0;
    }
    QQuickItem* field = visible_named(w, field_name);
    CHECK(codes.shown, field != nullptr, qPrintable(QStringLiteral("%1: %2 is not shown").arg(QLatin1String(where_text), QLatin1String(field_name))));
    send_key(w, Qt::Key_F, Qt::ControlModifier);
    CHECK(codes.focused, wait_until([&] { return holds_focus(w, field); }, 2000),
          qPrintable(QStringLiteral("(b) %1: Ctrl+F did not focus %2 (focus: %3)")
              .arg(QLatin1String(where_text), QLatin1String(field_name), describe_focus_item(w->activeFocusItem()))));
    return 0;
}

// The run detail shows its tab `index` (0 result, 1 log) and has the focus on its tab bar.
bool show_run_tab(QQuickWindow* w, int index) {
    QQuickItem* tabs = visible_named(w, "runDetailTabBar");
    if (!tabs) {
        return false;
    }
    tabs->setProperty("currentIndex", index);
    tabs->forceActiveFocus(Qt::TabFocusReason);
    settle(w);
    return holds_focus(w, tabs);
}

// AC-M6-26-6 in «History»: the list (with the run detail beside it in the wide window) and the
// run detail on its tabs «Result» and «Log».
int find_history_checks(QQuickWindow* w) {
    const bool narrow = w->property("narrowMode").toBool();
    switch_tab(w, 3);
    CHECK(2650, wait_until([&] { return !run_id_at(w, 0).isEmpty(); }, 10000), "the history shows no run");
    focus_page(w, page_at(w, 0));
    CHECK_RC(expect_find(w, { 2651, 2652, 2653 }, "historySearchField", "history list"));
    // The empty field under the pointer still names its key, as Kirigami's own hint did.
    QQuickItem* field = visible_named(w, "historySearchField");
    field->setProperty("hoverEnabled", true);
    hover(w, field);
    CHECK(2609, overlay_shows(w, QKeySequence(QKeySequence::Find).toString(QKeySequence::NativeText), 3000),
          "the empty search field does not show Ctrl+F under the pointer");
    unhover(w);
    if (narrow) {
        QMetaObject::invokeMethod(w, "openRunDetailById", Q_ARG(QVariant, run_id_at(w, 0)));
        settle(w);
    }
    CHECK(2654, show_run_tab(w, 1), "the run detail does not show its log");
    CHECK_RC(expect_find(w, { 2655, 2656, 2657 }, "runLogSearchField", "run detail, log"));
    CHECK(2658, show_run_tab(w, 0), "the run detail does not show its result");
    // Wide, the frontmost column without a search field passes Ctrl+F to the list beside it.
    CHECK_RC(expect_find(w, { 2659, 2660, 2661 }, narrow ? nullptr : "historySearchField", "run detail, result"));
    return 0;
}

// AC-M6-26-6 in «Restore»: the backup list with the snapshots of «Home» (narrow: one after the
// other), and the snapshots with a snapshot open for browsing.
int find_restore_checks(QQuickWindow* w, const QString& home) {
    const bool narrow = w->property("narrowMode").toBool();
    switch_tab(w, 4);
    if (narrow) {
        CHECK_RC(expect_find(w, { 2662, 2663, 2664 }, nullptr, "restore backup list"));
    }
    QMetaObject::invokeMethod(w, "openRestoreSnapshots", Q_ARG(QVariant, home));
    settle(w);
    if (!narrow) {
        focus_page(w, page_at(w, 0));
    }
    CHECK(2607, wait_until([&] { return !id_at(w, "restoreSnapshotsModel", "snapshotId", 0).isEmpty(); }, 15000),
          "the snapshots of «Home» never arrived");
    CHECK_RC(expect_find(w, { 2666, 2667, 2668 }, "snapshotSearchField", "snapshot list"));
    const QString snapshot = id_at(w, "restoreSnapshotsModel", "snapshotId", 0);
    const QString destination = role_value(model_named(w, "restoreSnapshotsModel"), 0, "destinationId").toString();
    QMetaObject::invokeMethod(w, "openSnapshotBrowser", Q_ARG(QVariant, destination), Q_ARG(QVariant, snapshot));
    settle(w);
    QQuickItem* browse = visible_named(w, "restoreBrowsePage");
    CHECK(2608, browse != nullptr, "the snapshot did not open for browsing");
    focus_page(w, browse);
    CHECK_RC(expect_find(w, { 2693, 2694, 2695 }, narrow ? nullptr : "snapshotSearchField", "browsing a snapshot"));
    return 0;
}

// AC-M6-26-6: (a) exactly one enabled shortcut reacts to Ctrl+F wherever a search field is shown;
// (b) it focuses the search field of the page with the focus, else that of the frontmost column.
int find_checks(QQuickWindow* w, QObject* backend, const QString& out_path) {
    CHECK(2645, wait_ready(w, backend), "the backups never arrived");
    switch_tab(w, 0);
    CHECK_RC(expect_find(w, { 2646, 2647, 2648 }, nullptr, "overview"));
    CHECK_RC(find_history_checks(w));
    CHECK_RC(find_restore_checks(w, backup_id_named(w, "Home")));
    return shot(w, out_path, 2649);
}

// The visible item called `name` whose property `key` is `value`.
QQuickItem* visible_with(QQuickWindow* w, const char* name, const char* key, const QString& value) {
    const auto named = objects_named(w, name);
    for (QObject* o : named) {
        auto* it = qobject_cast<QQuickItem*>(o);
        if (it && it->isVisible() && it->property(key).toString() == value) {
            return it;
        }
    }
    return nullptr;
}

// The menu called `name` of `page`.
QObject* menu_of(QQuickItem* page, const char* name) {
    return page ? page->findChild<QObject*>(QLatin1String(name)) : nullptr;
}

// The menu called `name` of the page of the first column.
QObject* visible_menu(QQuickWindow* w, const char* name) {
    return menu_of(page_at(w, 0), name);
}

// The codes of `opens_menu_at`: menu and anchor found, the menu opened, at its anchor, its
// screenshot, closed again.
struct MenuCodes {
    int found;
    int opened;
    int placed;
    int shot;
    int closed;
};

// `menu` opens at `anchor` after `open` and closes again with Esc; a screenshot of the open menu
// goes to `shot_path` unless it is empty.
int opens_menu_at(QQuickWindow* w, const MenuCodes& codes, QObject* menu, QQuickItem* anchor, const char* how,
    const std::function<void()>& open, const QString& shot_path = QString()) {
    CHECK(codes.found, menu && anchor, qPrintable(QStringLiteral("%1: menu or anchor missing").arg(QLatin1String(how))));
    open();
    // `opened` holds once the menu's opening transition is over and it stands at its place.
    CHECK(codes.opened, wait_until([&] { return is_open(menu); }, 2000),
          qPrintable(QStringLiteral("%1 does not open the menu").arg(QLatin1String(how))));
    CHECK(codes.placed, opens_at(menu, anchor),
          qPrintable(QStringLiteral("(a) %1 opens the menu away from its button, card or row: %2").arg(QLatin1String(how), where(menu, anchor))));
    if (!shot_path.isEmpty()) {
        CHECK_RC(shot(w, shot_path, codes.shot));
    }
    CHECK(codes.closed, close_menu(w, menu), "Esc did not close the menu");
    return 0;
}

// The button opens `menu` at itself on a click (`click`) and on Enter (`enter`, with a
// screenshot to `shot_path`).
int button_menu_checks(QQuickWindow* w, const MenuCodes& click, const MenuCodes& enter, QObject* menu,
    QQuickItem* button, const char* what, const QString& shot_path = QString()) {
    CHECK_RC(opens_menu_at(w, click, menu, button, what, [&] { click_ui_item(w, button, what); }));
    CHECK_RC(opens_menu_at(w, enter, menu, button, what, [&] {
        button->forceActiveFocus(Qt::TabFocusReason);
        send_key(w, Qt::Key_Return);
    }, shot_path));
    unhover(w);
    return 0;
}

// The keyboard focus on `button` shows the tooltip `name` at the button.
struct TipCodes {
    int shown;
    int placed;
};

int focus_tooltip_checks(QQuickWindow* w, TipCodes codes, QQuickItem* button, const QString& name) {
    QObject* tip = lookup<QObject>(w, "keyboardFocusToolTip");
    CHECK(codes.shown, tip && wait_until([&] { return is_open(tip) && tip->property("text").toString() == name; }, 3000),
          qPrintable(QStringLiteral("(b) no tooltip «%1» with the keyboard focus").arg(name)));
    const QRectF t = popup_rect(tip);
    const QRectF b = scene_rect(button);
    const bool beside = t.left() < b.right() + b.width() && t.right() > b.left() - b.width();
    const bool near = std::abs(t.bottom() - b.top()) < b.height() || std::abs(t.top() - b.bottom()) < b.height();
    CHECK(codes.placed, beside && near, qPrintable(QStringLiteral("(b) the tooltip «%1» is not at its button: %2")
        .arg(name, where(tip, button))));
    return 0;
}

// The icon-only button `button` has (b) its name as `text` and as accessible name, shows it as a
// tooltip under the pointer and with the keyboard focus.
// The codes of `icon_button_checks`: button found, its name, the tooltip under the pointer, the
// tooltip with the keyboard focus.
struct IconCodes {
    int found;
    int name;
    int hovered;
    TipCodes focus;
};

int icon_button_checks(QQuickWindow* w, const IconCodes& codes, QQuickItem* button, const QString& name) {
    CHECK(codes.found, button != nullptr, qPrintable(QStringLiteral("no button «%1»").arg(name)));
    CHECK_EQ(codes.name, accessible_text(button, QAccessible::Name), name, "(b) the accessible name");
    // The offscreen platform has no hover effects; the desktop has.
    button->setProperty("hoverEnabled", true);
    hover(w, button);
    CHECK(codes.hovered, overlay_shows(w, name, 3000), qPrintable(QStringLiteral("(b) no tooltip «%1» under the pointer").arg(name)));
    unhover(w);
    button->forceActiveFocus(Qt::TabFocusReason);
    return focus_tooltip_checks(w, codes.focus, button, name);
}

// AC-M6-26-5 on the card of «Home» in «Overview»: (b) its ⋮; (a) the ⋮ opens the menu at itself
// (click and Enter); (c) Menu key and Shift+F10 open it at the focused card.
int card_menu_checks(QQuickWindow* w, const QString& lang, const QString& home, const QString& out_path) {
    switch_tab(w, 0);
    QQuickItem* card = nullptr;
    CHECK(2670, wait_until([&] { return (card = visible_with(w, "overviewBackupCard", "backupId", home)) != nullptr; }, 5000),
          "the card of «Home» is not shown");
    QQuickItem* button = card->findChild<QQuickItem*>(QStringLiteral("overviewCardMenuButton"));
    QObject* menu = nullptr;
    const auto menus = objects_named(w, "overviewCardMenu");
    for (QObject* o : menus) {
        if (o->parent() == button) {
            menu = o;
        }
    }
    CHECK(2671, button && menu, "the card has no ⋮ with its menu");
    const QString name = loc(lang, "More actions for Home", "Weitere Aktionen für Home");
    CHECK_EQ(2672, button->property("text").toString(), name, "(b) the text of ⋮");
    CHECK(2673, button->property("display").toInt() == 0, "(b) ⋮ shows more than its icon");
    CHECK(2674, accessible_role(button) == QAccessible::ButtonMenu, "(b) ⋮ is no menu button");
    show_on_page(w, "overviewPage", button);
    CHECK_RC(icon_button_checks(w, { 2675, 2676, 2677, { 2678, 2679 } }, button, name));
    CHECK_RC(button_menu_checks(w, { 2680, 2681, 2682, 2683, 2684 }, { 2685, 2686, 2687, 2688, 2689 }, menu, button, "the ⋮ of the card"));
    for (const auto& [key, mods, how] : { std::tuple { Qt::Key_Menu, Qt::KeyboardModifiers(Qt::NoModifier), "Menu key" },
                                          std::tuple { Qt::Key_F10, Qt::KeyboardModifiers(Qt::ShiftModifier), "Shift+F10" } }) {
        card->forceActiveFocus(Qt::TabFocusReason);
        CHECK(2785, card->hasActiveFocus(), "the card takes no focus");
        CHECK_RC(opens_menu_at(w, { 2786, 2787, 2788, 2789, 2790 }, menu, card, how, [&, key = key, mods = mods] { send_key(w, key, mods); },
            key == Qt::Key_Menu ? other_shot(out_path, "m6-keys-menus", "m6-keys-card-menu") : QString()));
    }
    return 0;
}

// AC-M6-26-5 (a) on «Pause…» and «Pause Schedules…», the page's ⋮ of the backup detail and the
// main menu ☰; (b) the page's ⋮ has a name, a tooltip with the keyboard focus and the role of a
// menu button.
int toolbar_menu_checks(QQuickWindow* w, const QString& home, const QString& out_path) {
    CHECK_RC(button_menu_checks(w, { 2700, 2701, 2702, 2703, 2704 }, { 2705, 2706, 2707, 2708, 2709 }, visible_menu(w, "globalPauseMenu"), button_of(w, "pauseSchedulesAction"),
        "«Pause Schedules…»"));
    QQuickItem* main_menu = lookup(w, "mainMenuButton");
    CHECK_RC(button_menu_checks(w, { 2710, 2711, 2712, 2713, 2714 }, { 2715, 2716, 2717, 2718, 2719 }, lookup<QObject>(w, "hamburgerMenu"), main_menu, "☰"));

    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, home));
    settle(w);
    QQuickItem* detail = visible_with(w, "backupDetailPage", "backupId", home);
    CHECK(2720, detail != nullptr, "the detail of «Home» did not open");
    // The page takes its default focus first, as before a user acts on it.
    wait_until([&] { return holds_focus(w, detail); }, 3000);
    QMetaObject::invokeMethod(w, "cancelFocusRestoreTimer");
    CHECK_RC(button_menu_checks(w, { 2721, 2722, 2723, 2724, 2725 }, { 2726, 2727, 2728, 2729, 2730 }, menu_of(detail, "backupPauseMenu"), button_of(w, "backupDetailPauseAction"), "«Pause…»",
        other_shot(out_path, "m6-keys-menus", "m6-keys-pause-menu")));
    QQuickItem* more = overflow_button_of(w, detail);
    CHECK(2731, more != nullptr, "the detail has no ⋮");
    const QString name = accessible_text(more, QAccessible::Name);
    CHECK(2732, !name.isEmpty(), "(b) the page's ⋮ has no name");
    CHECK(2733, accessible_role(more) == QAccessible::ButtonMenu, "(b) the page's ⋮ is no menu button");
    more->forceActiveFocus(Qt::TabFocusReason);
    CHECK_RC(focus_tooltip_checks(w, { 2734, 2735 }, more, name));
    CHECK_RC(shot(w, other_shot(out_path, "m6-keys-menus", "m6-keys-page-more"), 2736));
    CHECK_RC(button_menu_checks(w, { 2737, 2738, 2739, 2740, 2741 }, { 2742, 2743, 2744, 2745, 2746 }, more->property("menu").value<QObject*>(), more, "the page's ⋮"));
    return 0;
}

// AC-M6-26-5 (c) Menu key and Shift+F10 open the context menu of the focused snapshot row (a) at
// the row.
int snapshot_row_checks(QQuickWindow* w, const QString& home) {
    switch_tab(w, 4);
    if (w->property("narrowMode").toBool() || lookup(w, "restoreSnapshotsPage") == nullptr) {
        QMetaObject::invokeMethod(w, "openRestoreSnapshots", Q_ARG(QVariant, home));
        settle(w);
    }
    CHECK(2770, wait_until([&] { return !id_at(w, "restoreSnapshotsModel", "snapshotId", 0).isEmpty(); }, 15000),
          "the snapshots of «Home» never arrived");
    QQuickItem* row = tab_to(w, "restoreSnapshotListItem", 60);
    CHECK(2771, row != nullptr, "Tab does not reach the snapshot list");
    QObject* menu = lookup<QObject>(w, "snapshotContextMenu");
    CHECK_RC(opens_menu_at(w, { 2772, 2773, 2774, 2775, 2776 }, menu, row, "Menu key on a snapshot", [&] { send_key(w, Qt::Key_Menu); }));
    CHECK_RC(opens_menu_at(w, { 2777, 2778, 2779, 2780, 2781 }, menu, row, "Shift+F10 on a snapshot", [&] { send_key(w, Qt::Key_F10, Qt::ShiftModifier); }));
    return 0;
}

// AC-M6-26-5 (c) Menu key and Shift+F10 open the context menu of the focused row of «Home» in
// «Backups» (a) at the row, with the entries of ⋮ in the backup's detail; «Rename…» renames
// «Home».
int backup_row_checks(QQuickWindow* w, const QString& lang, const QString& home, const QString& out_path) {
    switch_tab(w, 1);
    QQuickItem* list = page_at(w, 0)->property("primaryList").value<QQuickItem*>();
    CHECK(2696, list && wait_until([&] { return holds_focus(w, list); }, 3000), "the backup list has no focus");
    QQuickItem* row = list->property("currentItem").value<QQuickItem*>();
    CHECK(2697, row && row->property("backupId").toString() == home, "the focus is not on the row of «Home»");
    // The page has taken its default focus, as before a user acts on it.
    QMetaObject::invokeMethod(w, "cancelFocusRestoreTimer");
    QObject* menu = menu_of(page_at(w, 0), "backupRowMenu");
    CHECK_RC(opens_menu_at(w, { 2761, 2762, 2763, 2764, 2765 }, menu, row, "Menu key on a backup",
        [&] { send_key(w, Qt::Key_Menu); }, other_shot(out_path, "m6-keys-menus", "m6-keys-row-menu")));
    CHECK_RC(opens_menu_at(w, { 2766, 2767, 2768, 2769, 2747 }, menu, row, "Shift+F10 on a backup",
        [&] { send_key(w, Qt::Key_F10, Qt::ShiftModifier); }));
    send_key(w, Qt::Key_Menu);
    CHECK(2748, wait_until([&] { return is_open(menu); }, 2000), "the Menu key does not open the menu again");
    // The entries of ⋮ in the backup's detail, in its order (the error entry is hidden for «Home»).
    QStringList entries;
    for (const char* name : { "backupRowPreviewItem", "backupRowRenameItem", "backupRowShowCommandItem", "backupRowRemoveItem" }) {
        auto* item = menu->findChild<QQuickItem*>(QLatin1String(name));
        entries.append(item && item->isVisible() ? item->property("text").toString() : QString());
    }
    CHECK_EQ(2749, entries.join(QLatin1Char('|')),
             loc(lang, "Preview: What Would Be Backed Up?|Rename…|Show Command|Remove from Kestic…",
                 "Vorschau: Was würde gesichert?|Umbenennen…|Befehl anzeigen|Aus Kestic entfernen…"),
             "(c) the menu of the row has the entries of ⋮");
    auto* rename = menu->findChild<QQuickItem*>(QStringLiteral("backupRowRenameItem"));
    click_ui_item(w, rename, "Rename…");
    QObject* dialog = lookup<QObject>(w, "renameBackupDialog");
    CHECK(2782, rename_open_for(w, dialog, home), "(c) «Rename…» of the row does not rename «Home»");
    CHECK(2783, close_menu(w, dialog), "Esc did not close «Rename…»");
    return 0;
}

// AC-M6-26-5 (d) the buttons that remove the two excluded folders of «Home»; Tab moves the
// keyboard tooltip from the first to the second.
int exclude_button_checks(QQuickWindow* w, const QString& home, const QStringList& folders) {
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, home));
    settle(w);
    QMetaObject::invokeMethod(w, "openBackupExcludesPage", Q_ARG(QVariant, home));
    settle(w);
    QList<QQuickItem*> buttons;
    const auto removers = objects_named(w, "removeExcludeFolderButton");
    for (QObject* o : removers) {
        auto* it = qobject_cast<QQuickItem*>(o);
        if (it && it->isVisible()) {
            buttons.append(it);
        }
    }
    std::sort(buttons.begin(), buttons.end(), [](QQuickItem* a, QQuickItem* b) {
        return a->mapToScene(QPointF(0, 0)).y() < b->mapToScene(QPointF(0, 0)).y();
    });
    CHECK(2750, buttons.size() == 2 && folders.size() == 2, "the excluded folders have no two remove buttons");
    for (int i = 0; i < 2; ++i) {
        const QString name = buttons.at(i)->property("text").toString();
        CHECK(2751, name.contains(folders.at(i)), qPrintable(QStringLiteral("(d) the button's text '%1' does not name the folder").arg(name)));
        CHECK(2752, buttons.at(i)->property("display").toInt() == 0, "(d) the button shows more than its icon");
    }
    CHECK_RC(icon_button_checks(w, { 2753, 2754, 2755, { 2756, 2757 } }, buttons.at(0), buttons.at(0)->property("text").toString()));
    press_tab(w);
    CHECK(2758, buttons.at(1)->hasActiveFocus(), "Tab does not move from the first remove button to the second");
    return focus_tooltip_checks(w, { 2759, 2760 }, buttons.at(1), buttons.at(1)->property("text").toString());
}

int menus_checks(QQuickWindow* w, QObject* backend, const QString& lang, const QString& out_path) {
    CHECK(2795, wait_ready(w, backend), "the backups never arrived");
    const QString home = backup_id_named(w, "Home");
    CHECK_RC(card_menu_checks(w, lang, home, out_path));
    CHECK_RC(toolbar_menu_checks(w, home, out_path));
    CHECK_RC(snapshot_row_checks(w, home));
    CHECK_RC(backup_row_checks(w, lang, home, out_path));
    CHECK_RC(exclude_button_checks(w, home, qEnvironmentVariable("KESTIC_SMOKE_EXCLUDED_FOLDERS").split(QLatin1Char('\n'))));
    return shot(w, out_path, 2796);
}

} // namespace

// AC-M6-26-1 (a): Ctrl+Q or Ctrl+W (`KESTIC_SMOKE_CLOSE_KEY`) closes the window, which ends the
// GUI; the scene fails when the GUI still runs 5 s later.
void run_close_keys_scene(QQuickWindow* window, QObject* backend, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path) {
    wait_then(window, 30000, 2690, QStringLiteral("the state never arrived"),
        [=]() { return backend->property("daemon_reachable").toBool(); },
        [=]() {
            if (!warnings->isEmpty() || !save_screenshot(window, out_path)) {
                smoke_finish("M6", warnings.get(), window, out_path);
                return;
            }
            // One shortcut each: two for the same key would make Qt trigger neither.
            for (const auto& [seq, alias, code] : { std::tuple { QKeySequence(Qt::CTRL | Qt::Key_Q), QKeySequence::Quit, 2784 },
                                                    std::tuple { QKeySequence(Qt::CTRL | Qt::Key_W), QKeySequence::Close, 2791 } }) {
                const QStringList hits = enabled_shortcuts_for(window, seq, alias);
                if (hits.size() != 1) {
                    smoke_fail("M6", code, QStringLiteral("(a) %1 shortcuts react to %2: %3")
                        .arg(hits.size()).arg(seq.toString(), hits.join(QStringLiteral("; "))));
                    return;
                }
            }
            const QString key = qEnvironmentVariable("KESTIC_SMOKE_CLOSE_KEY");
            if (key != QLatin1String("q") && key != QLatin1String("w")) {
                smoke_fail("M6", 2691, QStringLiteral("KESTIC_SMOKE_CLOSE_KEY is '%1'").arg(key));
                return;
            }
            send_key(window, key == QLatin1String("q") ? Qt::Key_Q : Qt::Key_W, Qt::ControlModifier);
            // The GUI ends on its own once its window closed; this wait only fails, when it did not.
            wait_then(window, 5000, 2692, QStringLiteral("(a) Ctrl+%1 did not close the GUI").arg(key.toUpper()),
                []() { return false; }, []() {});
        });
}

namespace {

// AC-M6-25-1 (c): «Configure Kestic», section «Background Service», still explains that closing
// the window does not quit Kestic (the text the test expects in `KESTIC_SMOKE_EXPLANATION`).
int close_explanation_checks(QQuickWindow* w) {
    QMetaObject::invokeMethod(w, "openSettingsWindow");
    auto* sw = w->findChild<QQuickWindow*>(QStringLiteral("settingsWindow"));
    CHECK(2560, sw && wait_until([&] { return sw->isVisible(); }, 3000), "the settings window did not open");
    finish_incubation(sw);
    QQuickItem* label = lookup(sw, "closeWindowExplanation");
    CHECK(2561, label && label->isVisible(), "(c) the settings show no explanation of closing the window");
    const QString text = label->property("text").toString();
    const QString expected = qEnvironmentVariable("KESTIC_SMOKE_EXPLANATION");
    CHECK(2562, !expected.isEmpty() && text == expected,
          qPrintable(QStringLiteral("(c) the explanation reads '%1', not '%2'").arg(text, expected)));
    sw->close();
    CHECK(2563, wait_until([&] { return !sw->isVisible(); }, 3000), "the settings window did not close");
    return 0;
}

// AC-M6-25-1 (a): with unsaved exclude rules, closing the window asks first and keeps it open.
int close_guard_checks(QQuickWindow* w) {
    const QString bid = backup_id_at(w, 0);
    CHECK(2564, !bid.isEmpty(), "no backup found");
    QMetaObject::invokeMethod(w, "openBackupExcludesPage", Q_ARG(QVariant, bid));
    CHECK(2565, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "backupExcludesEditPage") != nullptr;
    }, 5000), "the exclude rules page did not open");
    QQuickItem* page = lookup(w, "backupExcludesEditPage");
    page->setProperty("excludeCaches", !page->property("excludeCaches").toBool());
    CHECK(2566, wait_until([&] { return page->property("dirty").toBool(); }, 2000), "the exclude rules did not change");
    w->close();
    QObject* dialog = lookup<QObject>(w, "unsavedTabSwitchDialog");
    CHECK(2567, wait_until([&] { return is_open(dialog); }, 3000), "(a) closing with unsaved changes did not ask");
    CHECK(2568, w->isVisible(), "(a) the window closed although it asks about unsaved changes");
    return 0;
}

} // namespace

// AC-M6-25-1: `KESTIC_SMOKE_CLOSE_HOW` says how the window closes: «cross» (its ×, after checking
// the explanation in the settings), «q» or «w» (Ctrl+Q or Ctrl+W); the scene fails when the GUI
// still runs 5 s later. «guard» closes with unsaved changes: the window asks and stays, and the
// scene ends the GUI without closing the window. The test watches the calls of `WindowClosed`.
void run_close_hint_scene(QQuickWindow* window, QObject* backend, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path) {
    wait_then(window, 30000, 2569, QStringLiteral("the state never arrived"),
        [=]() { return backend->property("daemon_reachable").toBool() && !backup_id_at(window, 0).isEmpty(); },
        [=]() {
            const QString how = qEnvironmentVariable("KESTIC_SMOKE_CLOSE_HOW");
            int rc = 0;
            if (how == QLatin1String("guard")) {
                rc = close_guard_checks(window);
            } else if (how == QLatin1String("cross")) {
                rc = close_explanation_checks(window);
            } else if (how != QLatin1String("q") && how != QLatin1String("w") && how != QLatin1String("tray-quit")) {
                smoke_fail("M6", 2570, QStringLiteral("KESTIC_SMOKE_CLOSE_HOW is '%1'").arg(how));
                return;
            }
            if (rc != 0) {
                QCoreApplication::exit(rc);
                return;
            }
            if (!warnings->isEmpty() || !save_screenshot(window, out_path)) {
                smoke_finish("M6", warnings.get(), window, out_path);
                return;
            }
            if (how == QLatin1String("guard")) {
                QCoreApplication::exit(0);
                return;
            }
            if (how == QLatin1String("tray-quit")) {
                QObject* dialog = lookup<QObject>(window, "quitConfirmDialog");
                QObject* confirm = lookup<QObject>(window, "confirmQuitAction");
                if (dialog == nullptr || confirm == nullptr) {
                    smoke_fail("M6", 2572, QStringLiteral("the question before quitting or its «Quit Kestic» is missing"));
                    return;
                }
                QMetaObject::invokeMethod(dialog, "open");
                trigger(confirm);
            } else if (how == QLatin1String("cross")) {
                window->close();
            } else {
                send_key(window, how == QLatin1String("q") ? Qt::Key_Q : Qt::Key_W, Qt::ControlModifier);
            }
            // The GUI ends on its own once its window closed; this wait only fails, when it did not.
            wait_then(window, 5000, 2571, QStringLiteral("(a) closing with '%1' did not end the GUI").arg(how),
                []() { return false; }, []() {});
        });
}

namespace {

// The item that has to hold the focus after «Details» of a notification: the button of the
// recovery action of the run («fix»), or the line with the run status («status»).
QQuickItem* notification_focus_target(QQuickWindow* w, const QString& expect) {
    return expect == QLatin1String("fix") ? action_button(w, QStringLiteral("runFixAction"))
                                          : lookup(w, "runStatusLineLabel");
}

bool focus_within(QQuickWindow* w, QQuickItem* target) {
    QQuickItem* focus = w->activeFocusItem();
    return target != nullptr && focus != nullptr && (focus == target || target->isAncestorOf(focus));
}

// Waits until the run detail of `run_id` shows its status, then checks where the focus is.
void check_notification_focus(QQuickWindow* window, QObject* backend, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& run_id, const QString& expect) {
    if (expect == QLatin1String("destination")) {
        const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
        const bool expect_stale = qEnvironmentVariable("KESTIC_SMOKE_EXPECT_STALE_LOCK") == QLatin1String("1");
        wait_then(window, 30000, 14811, QStringLiteral("(--fix) destinationDetailPage never opened"),
            [=]() {
                QQuickItem* page = lookup(window, "destinationDetailPage");
                if (backend->property("selected_run_id").toString() != run_id
                    || page == nullptr || pages_moving(window)
                    || page->property("currentData").isNull()
                    || (!dest_id.isEmpty() && page->property("destinationId").toString() != dest_id)) {
                    return false;
                }
                if (expect_stale) {
                    QQuickItem* banner = lookup(window, "destStaleLockBanner");
                    QQuickItem* unlock_btn = action_button(window, QStringLiteral("destUnlockAction"));
                    return banner != nullptr && banner->isVisible()
                        && unlock_btn != nullptr && unlock_btn->property("enabled").toBool();
                }
                return true;
            },
            [=]() { smoke_finish("M6", warnings.get(), window, out_path); });
        return;
    }
    wait_then(window, 30000, 14801, QStringLiteral("the run detail of %1 never opened").arg(run_id),
        [=]() {
            return backend->property("selected_run_id").toString() == run_id
                && !backend->property("selected_run_status_line").toString().isEmpty()
                && lookup(window, "runDetailPage") != nullptr && !pages_moving(window);
        },
        [=]() {
            if (expect == QLatin1String("dialog")) {
                const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
                const QString dest_name = qEnvironmentVariable("KESTIC_SMOKE_DEST_NAME");
                wait_then(window, 10000, 14809, QStringLiteral("(--fix) the dialog to update the saved password never opened"),
                    [=]() {
                        QObject* dlg = lookup<QObject>(window, "updatePasswordDialog");
                        if (!is_open(dlg)) {
                            return false;
                        }
                        if (!dest_id.isEmpty()
                            && window->property("pwdDialogDestId").toString() != dest_id) {
                            return false;
                        }
                        if (!dest_name.isEmpty()
                            && window->property("pwdDialogDestName").toString() != dest_name) {
                            return false;
                        }
                        return true;
                    },
                    [=]() { smoke_finish("M6", warnings.get(), window, out_path); });
                return;
            }
            wait_until([=]() { return focus_within(window, notification_focus_target(window, expect)); }, 5000);
            QQuickItem* target = notification_focus_target(window, expect);
            if (target == nullptr) {
                smoke_fail("M6", 14802, QStringLiteral("the expected focus target '%1' is missing").arg(expect));
                return;
            }
            if (!focus_within(window, target)) {
                smoke_fail("M6", 14803, QStringLiteral("the focus is on %1, not on '%2' (%3)")
                    .arg(describe_focus_item(window->activeFocusItem()), expect, describe_focus_item(target)));
                return;
            }
            // The error message shows with an animation; the focus has to stay once it ended.
            wait_until([=]() {
                QQuickItem* message = lookup(window, "runDetailErrorMessage");
                return message != nullptr && message->opacity() >= 1.0
                    && message->height() >= message->implicitHeight() && !pages_moving(window);
            }, 5000);
            // quiet window: the focus has to stay where it is, there is no event to wait for.
            wait_ms(300);
            if (!focus_within(window, notification_focus_target(window, expect))) {
                smoke_fail("M6", 14807, QStringLiteral("the focus moved on to %1")
                    .arg(describe_focus_item(window->activeFocusItem())));
                return;
            }
            smoke_finish("M6", warnings.get(), window, out_path);
        });
}

// Waits until the backup detail of `backup_id` is the page on top.
void check_backup_detail(QQuickWindow* window, const std::shared_ptr<QStringList>& warnings, const QString& out_path,
    const QString& backup_id) {
    wait_then(window, 30000, 14808, QStringLiteral("the backup detail of %1 never opened").arg(backup_id),
        [=]() {
            QQuickItem* page = lookup(window, "backupDetailPage");
            return page != nullptr && page->property("backupId").toString() == backup_id && !pages_moving(window);
        },
        [=]() { smoke_finish("M6", warnings.get(), window, out_path); });
}

} // namespace

// AC-M6-25-3 and AC-M6-25-5: «Details» of a notification opens the run detail of
// `KESTIC_SMOKE_RUN_ID` with the focus on its recovery action (`KESTIC_SMOKE_EXPECT_FOCUS=fix`)
// or on the run status (`status`), or, with `--fix`, with the dialog of that action open
// (`dialog`), or the backup detail of `KESTIC_SMOKE_BACKUP_ID`. `KESTIC_SMOKE_OPEN_FIRST` names a
// run whose detail is open before. Without
// `KESTIC_SMOKE_NOTIFY_MARKER` the GUI was started with `--show-run` or `--show-backup`; with it,
// the GUI writes that marker once it shows the overview and waits until the daemon asks it to
// show the detail.
void run_notify_details_scene(QQuickWindow* window, QObject* backend, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path) {
    const QString expect = qEnvironmentVariable("KESTIC_SMOKE_EXPECT_FOCUS");
    const QString run_id = qEnvironmentVariable("KESTIC_SMOKE_RUN_ID");
    const QString backup_id = qEnvironmentVariable("KESTIC_SMOKE_BACKUP_ID");
    const QString marker = qEnvironmentVariable("KESTIC_SMOKE_NOTIFY_MARKER");
    const QString open_first = qEnvironmentVariable("KESTIC_SMOKE_OPEN_FIRST");
    const bool run_case = (expect == QLatin1String("fix") || expect == QLatin1String("status")
                              || expect == QLatin1String("dialog")
                              || expect == QLatin1String("destination"))
        && !run_id.isEmpty();
    if (run_case == !backup_id.isEmpty()) {
        smoke_fail("M6", 14800, QStringLiteral("KESTIC_SMOKE_EXPECT_FOCUS '%1', KESTIC_SMOKE_RUN_ID '%2', KESTIC_SMOKE_BACKUP_ID '%3'")
            .arg(expect, run_id, backup_id));
        return;
    }
    const std::function<void()> check = [=]() {
        if (run_case) {
            check_notification_focus(window, backend, warnings, out_path, run_id, expect);
        } else {
            check_backup_detail(window, warnings, out_path, backup_id);
        }
    };
    if (marker.isEmpty()) {
        check();
        return;
    }
    wait_then(window, 30000, 14804, QStringLiteral("the overview never showed a backup"),
        [=]() { return backend->property("daemon_reachable").toBool() && !backup_id_at(window, 0).isEmpty(); },
        [=]() {
            if (lookup(window, "runDetailPage") != nullptr || lookup(window, "backupDetailPage") != nullptr) {
                smoke_fail("M6", 14805, QStringLiteral("a detail is open before the daemon asked for it"));
                return;
            }
            const auto write_marker = [=]() {
                QFile file(marker);
                if (!file.open(QIODevice::WriteOnly)) {
                    smoke_fail("M6", 14806, QStringLiteral("the marker %1 could not be written").arg(marker));
                    return;
                }
                file.close();
                check();
            };
            if (open_first.isEmpty()) {
                write_marker();
                return;
            }
            // Another run's detail is open when the daemon asks for this one.
            QMetaObject::invokeMethod(window, "openRunDetailById", Q_ARG(QVariant, open_first));
            wait_then(window, 30000, 14810, QStringLiteral("the run detail of %1 never opened").arg(open_first),
                [=]() {
                    return backend->property("selected_run_id").toString() == open_first
                        && !backend->property("selected_run_status_line").toString().isEmpty() && !pages_moving(window);
                },
                write_marker);
        });
}

// AC-M7-702-2: Ctrl+R and F5 refresh RestoreSnapshotsPage, RunDetailPage, or checkAvailability.
int refresh_checks(QQuickWindow* w, QObject* backend, const QString& out_path) {
    CHECK(70210,
        wait_until([&] { return backend->property("daemon_reachable").toBool() && !backup_id_at(w, 0).isEmpty(); },
            30000),
        "backups loaded");
    const QMetaObject* meta = backend->metaObject();
    const auto sig = [&](const char* name) {
        const int idx = meta->indexOfSignal(name);
        return meta->method(idx);
    };

    const QStringList r_hits = enabled_shortcuts_for(w, QKeySequence(Qt::CTRL | Qt::Key_R));
    CHECK(70211, r_hits.size() == 1, qPrintable(QStringLiteral("expected 1 Ctrl+R shortcut, got %1").arg(r_hits.size())));
    const QStringList f5_hits = enabled_shortcuts_for(w, QKeySequence(Qt::Key_F5));
    CHECK(70212, f5_hits.size() == 1, qPrintable(QStringLiteral("expected 1 F5 shortcut, got %1").arg(f5_hits.size())));

    // (c) On OverviewPage and DestinationsPage, Ctrl+R and F5 trigger appBackend.checkAvailability(true) -> modelsUpdated().
    QSignalSpy models_spy(backend, sig("modelsUpdated()"));
    for (int tab : { 0, 2 }) {
        switch_tab(w, tab);
        for (const auto& [key, mods, label] : {
                 std::tuple { Qt::Key_R, Qt::KeyboardModifiers(Qt::ControlModifier), "Ctrl+R on non-special tab" },
                 std::tuple { Qt::Key_F5, Qt::KeyboardModifiers(Qt::NoModifier), "F5 on non-special tab" } }) {
            models_spy.clear();
            send_key(w, key, mods);
            CHECK(70213, wait_until([&] { return models_spy.count() >= 1; }, 10000), label);
        }
    }

    // (b) On RunDetailPage, wait for initial load, then Ctrl+R and F5 reload run details -> daemonCallDone(ok=true).
    switch_tab(w, 3);
    CHECK(70214, wait_until([&] {
        QQuickItem* rd = lookup<QQuickItem>(w, "runDetailPage");
        return rd && rd->property("hasLoadedDetailOnce").toBool();
    }, 10000), "runDetailPage initial load finished");
    wait_settled(w, top_page(w));
    QSignalSpy call_spy(backend, sig("daemonCallDone(int,bool,QString)"));
    for (const auto& [key, mods, label] : {
             std::tuple { Qt::Key_R, Qt::KeyboardModifiers(Qt::ControlModifier), "Ctrl+R on runDetailPage" },
             std::tuple { Qt::Key_F5, Qt::KeyboardModifiers(Qt::NoModifier), "F5 on runDetailPage" } }) {
        call_spy.clear();
        send_key(w, key, mods);
        CHECK(70215, wait_until([&] { return call_spy.count() >= 1; }, 10000), label);
        CHECK(70216, call_spy.last().at(1).toBool(), "runDetailPage reload succeeded");
    }

    // (a) On RestoreSnapshotsPage, Ctrl+R and F5 reload snapshots and restore overview.
    const QString photos = backup_id_at(w, 0);
    CHECK(70217, !photos.isEmpty(), "backup id available");
    switch_tab(w, 4);
    QMetaObject::invokeMethod(w, "showRestoreSnapshots", Q_ARG(QVariant, photos), Q_ARG(QVariant, QString()),
        Q_ARG(QVariant, QStringLiteral("Photos")));
    QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
    CHECK(70218, wait_until([&] {
        QQuickItem* rp = lookup<QQuickItem>(w, "restoreSnapshotsPage");
        return rp && !rp->property("loading").toBool() && snaps && snaps->rowCount() > 0;
    }, 30000), "restoreSnapshotsPage loaded");
    wait_settled(w, top_page(w));
    QSignalSpy overview_spy(backend, sig("restoreOverviewUpdated()"));
    QSignalSpy snaps_spy(backend, sig("restoreSnapshotsUpdated()"));
    for (const auto& [key, mods, label] : {
             std::tuple { Qt::Key_R, Qt::KeyboardModifiers(Qt::ControlModifier), "Ctrl+R on restoreSnapshotsPage" },
             std::tuple { Qt::Key_F5, Qt::KeyboardModifiers(Qt::NoModifier), "F5 on restoreSnapshotsPage" } }) {
        overview_spy.clear();
        snaps_spy.clear();
        send_key(w, key, mods);
        CHECK(70219, wait_until([&] {
            QQuickItem* rp = lookup<QQuickItem>(w, "restoreSnapshotsPage");
            return overview_spy.count() >= 1 && snaps_spy.count() >= 1
                && rp && !rp->property("loading").toBool() && snaps && snaps->rowCount() > 0;
        }, 10000), label);
    }

    return shot(w, out_path, 70220);
}

void run_keys_scene(QQuickWindow* window, QObject* backend, const QString& scene,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path, const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, QObject*, const QString&, const QString&)> kScenarios[] = {
        { "m6-keys-nav", [](QQuickWindow* w, QObject* b, const QString&, const QString& out) { return nav_checks(w, b, out); } },
        { "m6-keys-back", [](QQuickWindow* w, QObject* b, const QString&, const QString& out) { return back_checks(w, b, out); } },
        { "m6-keys-rename-detail", [](QQuickWindow* w, QObject* b, const QString&, const QString& out) {
            return rename_detail_scene(w, b, out);
        } },
        { "m6-keys-rename-row", [](QQuickWindow* w, QObject* b, const QString&, const QString& out) {
            return rename_row_scene(w, b, out);
        } },
        { "m6-keys-find", [](QQuickWindow* w, QObject* b, const QString&, const QString& out) { return find_checks(w, b, out); } },
        { "m6-keys-menus", menus_checks },
        { "m6-keys-nav-back-rename", [](QQuickWindow* w, QObject* b, const QString&, const QString& out) {
            CHECK_RC(rename_row_scene(w, b, QString()));
            CHECK_RC(rename_detail_scene(w, b, QString()));
            CHECK_RC(back_checks(w, b, QString()));
            return nav_checks(w, b, out);
        } },
        { "m6-keys-menus-and-find", [](QQuickWindow* w, QObject* b, const QString& l, const QString& out) {
            CHECK_RC(find_checks(w, b, QString()));
            return menus_checks(w, b, l, out);
        } },
        { "m6-keys-refresh", [](QQuickWindow* w, QObject* b, const QString&, const QString& out) {
            return refresh_checks(w, b, out);
        } },
    };
    int rc = -1;
    if (auto* fn = find_scenario(kScenarios, scene)) {
        rc = fn(window, backend, lang, out_path);
    }
    exit_scenario("M6", scene, rc, 2699, *warnings);
}

} // namespace kestic::smoke
