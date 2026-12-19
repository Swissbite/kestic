// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S41 smoke scenes on the pages: what a screen reader gets from the controls of each screen
// (names with the visible text, status and date in rows, the status at the default focus of a
// detail, choices as state, unique names) and the announcements of state changes. Each scene
// visits all of its screens and fails once with the full list of what it found. The Rust tests
// are in `daemon/tests/m6_s41_gui_smoke.rs`.

#include "src/smoke/smoke_m6_a11y.h"
#include "src/smoke/smoke_m3_util.h"
#include <QAccessibleInterface>
#include <QGuiApplication>
#include <QHash>
#include <QQmlEngine>
#include <QQmlIncubationController>
#include <QQmlListReference>
#include <QRectF>
#include <QRegularExpression>
#include <QVariantList>
#include <cstdio>
#include <functional>
#include <utility>

namespace kestic::smoke::a11y {

namespace {

QStringList& captured() {
    static QStringList list;
    return list;
}

void capture_update(QAccessibleEvent* event) {
    if (event->type() == QAccessible::Announcement) {
        const auto* announce = static_cast<QAccessibleAnnouncementEvent*>(event);
        const bool assertive = announce->politeness() == QAccessible::AnnouncementPoliteness::Assertive;
        captured() << (assertive ? QStringLiteral("!") : QString()) + announce->message();
    }
}

bool activatable(QAccessible::Role role) {
    switch (role) {
    case QAccessible::PushButton:
    case QAccessible::CheckBox:
    case QAccessible::RadioButton:
    case QAccessible::PageTab:
    case QAccessible::MenuItem:
    case QAccessible::ButtonMenu:
    case QAccessible::ButtonDropDown:
    case QAccessible::ComboBox:
    case QAccessible::Link:
    case QAccessible::ListItem:
        return true;
    default:
        return false;
    }
}

bool shown(QQuickItem* item) {
    if (!item || !item->isVisible() || !item->isEnabled() || item->width() <= 0.0 || item->height() <= 0.0
        || !item->window()) {
        return false;
    }
    const QRectF rect = item->mapRectToScene(QRectF(0.0, 0.0, item->width(), item->height()));
    const QRectF window(0.0, 0.0, item->window()->width(), item->window()->height());
    return rect.intersects(window);
}

void walk(QAccessibleInterface* iface, QList<Control>& out, int depth) {
    if (!iface || depth > 200) {
        return;
    }
    QObject* obj = iface->object();
    auto* item = qobject_cast<QQuickItem*>(obj);
    if (item && !item->isVisible()) {
        return;
    }
    const QAccessible::Role role = iface->role();
    // A page reports the role of a tab, but no one activates it.
    const bool page = obj && obj->inherits("QQuickPage");
    if (activatable(role) && !page && shown(item) && !iface->state().disabled && !iface->state().invisible) {
        out << Control { obj, item, role, iface->text(QAccessible::Name) };
    }
    for (int i = 0; i < iface->childCount(); ++i) {
        walk(iface->child(i), out, depth + 1);
    }
}

// The visible text of a control: the label of a row that opens a subpage, else the text of a
// button that shows it (not an icon-only one). Empty when it shows none.
QString visible_text(const Control& c) {
    const QString label = c.object->property("labelText").toString();
    if (!label.isEmpty()) {
        return label;
    }
    const QVariant display = c.object->property("display");
    // AbstractButton.IconOnly
    if (display.isValid() && display.toInt() == 0) {
        return QString();
    }
    if (c.role == QAccessible::ComboBox) {
        return QString();
    }
    const QString text = c.object->property("text").toString();
    return text.contains(QLatin1Char('<')) ? QString() : text;
}

QString normalized(QString text) {
    text.remove(QLatin1Char('&'));
    text = text.simplified();
    while (text.endsWith(QStringLiteral("…")) || text.endsWith(QStringLiteral("..."))) {
        text.chop(text.endsWith(QStringLiteral("…")) ? 1 : 3);
        text = text.trimmed();
    }
    return text;
}

} // namespace

QString text_of(QObject* obj, QAccessible::Text kind) {
    QAccessibleInterface* iface = obj ? QAccessible::queryAccessibleInterface(obj) : nullptr;
    return iface ? iface->text(kind) : QString();
}

QAccessible::Role role_of(QObject* obj) {
    QAccessibleInterface* iface = obj ? QAccessible::queryAccessibleInterface(obj) : nullptr;
    return iface ? iface->role() : QAccessible::NoRole;
}

QAccessible::State state_of(QObject* obj) {
    QAccessibleInterface* iface = obj ? QAccessible::queryAccessibleInterface(obj) : nullptr;
    return iface ? iface->state() : QAccessible::State();
}

QList<Control> shown_controls(QQuickWindow* window) {
    QList<Control> out;
    walk(QAccessible::queryAccessibleInterface(window), out, 0);
    return out;
}

QStringList names_without_text(QQuickWindow* window, const QString& where) {
    QStringList found;
    const auto controls = shown_controls(window);
    for (const Control& c : controls) {
        const QString text = normalized(visible_text(c));
        if (!text.isEmpty() && !normalized(c.name).contains(text, Qt::CaseInsensitive)) {
            found << QStringLiteral("%1: %2 \"%3\" lacks \"%4\"")
                         .arg(where, c.object->objectName(), c.name, text);
        }
    }
    return found;
}

void collect_progress_bars(QQuickItem* item, QList<QQuickItem*>& out) {
    if (!item || !item->isVisible()) {
        return;
    }
    if (item->inherits("QQuickProgressBar") && shown(item)) {
        out << item;
    }
    const auto children = item->childItems();
    for (QQuickItem* child : children) {
        collect_progress_bars(child, out);
    }
}

QStringList progress_bars_without_a11y(QQuickWindow* window, const QString& where) {
    QStringList found;
    QList<QQuickItem*> bars;
    collect_progress_bars(window ? window->contentItem() : nullptr, bars);
    for (QQuickItem* bar : std::as_const(bars)) {
        const QString obj_name = bar->objectName().isEmpty() ? QStringLiteral("ProgressBar") : bar->objectName();
        if (role_of(bar) != QAccessible::ProgressBar) {
            found << QStringLiteral("%1: %2 has role %3, expected ProgressBar")
                         .arg(where, obj_name)
                         .arg(static_cast<int>(role_of(bar)));
        }
        const QString acc_name = name_of(bar).trimmed();
        if (acc_name.isEmpty()) {
            found << QStringLiteral("%1: %2 has empty Accessible.name").arg(where, obj_name);
        } else if (!bar->property("indeterminate").toBool()) {
            const int step = bar->property("value").toInt();
            const int total = bar->property("to").toInt();
            if (total > 0) {
                const int pct = qRound((static_cast<double>(step) / total) * 100.0);
                if (!acc_name.contains(QString::number(pct)) || !acc_name.contains(QLatin1Char('%'))) {
                    found << QStringLiteral("%1: determinate %2 \"%3\" lacks %4%")
                                 .arg(where, obj_name, acc_name)
                                 .arg(pct);
                }
            } else if (!acc_name.contains(QLatin1Char('%'))) {
                found << QStringLiteral("%1: determinate %2 \"%3\" lacks percent")
                             .arg(where, obj_name, acc_name);
            }
        }
    }
    return found;
}

QStringList names_shown_twice(QQuickWindow* window, const QString& where) {
    QHash<QString, QStringList> by_name;
    const auto controls = shown_controls(window);
    for (const Control& c : controls) {
        if (!c.name.isEmpty()) {
            by_name[c.name] << c.object->objectName();
        }
    }
    QStringList found;
    for (auto it = by_name.constBegin(); it != by_name.constEnd(); ++it) {
        if (it.value().size() > 1) {
            found << QStringLiteral("%1: \"%2\" %3x (%4)")
                         .arg(where, it.key())
                         .arg(it.value().size())
                         .arg(it.value().join(QLatin1Char(',')));
        }
    }
    return found;
}

// Whether no QML object of `w` is still being created asynchronously.
bool incubated(QQuickWindow* w) {
    QQmlEngine* engine = qmlEngine(w);
    QQmlIncubationController* controller = engine ? engine->incubationController() : nullptr;
    return !controller || controller->incubatingObjectCount() == 0;
}

// Lets the window create its asynchronous objects at its own pace: forcing them all at once
// makes the date picker of the schedule throw away delegates it is still creating.
void settle(QQuickWindow* w) {
    wait_until([&] { return incubated(w) && !pages_moving(w); }, 5000);
    if (QQuickItem* top = top_page(w)) {
        wait_settled(w, top);
    }
    wait_until([&] { return incubated(w); }, 5000);
}

void call(QQuickWindow* w, const char* fn, const QVariantList& args) {
    switch (args.size()) {
    case 0:
        QMetaObject::invokeMethod(w, fn);
        break;
    case 1:
        QMetaObject::invokeMethod(w, fn, Q_ARG(QVariant, args.at(0)));
        break;
    case 2:
        QMetaObject::invokeMethod(w, fn, Q_ARG(QVariant, args.at(0)), Q_ARG(QVariant, args.at(1)));
        break;
    default:
        QMetaObject::invokeMethod(w, fn, Q_ARG(QVariant, args.at(0)), Q_ARG(QVariant, args.at(1)),
            Q_ARG(QVariant, args.at(2)));
        break;
    }
    settle(w);
}

QString backup_id(QQuickWindow* w, const QString& name) {
    QAbstractItemModel* backups = model_named(w, "backupsModel");
    int row = -1;
    wait_until([&] {
        row = backups ? m3::row_by_name(backups, name) : -1;
        return row >= 0;
    }, 30000);
    return row >= 0 ? backup_id_at(w, row) : QString();
}

QString destination_id(QQuickWindow* w, const QString& name) {
    QAbstractItemModel* destinations = model_named(w, "destinationsModel");
    int row = -1;
    wait_until([&] {
        row = destinations ? m3::row_by_name(destinations, name) : -1;
        return row >= 0;
    }, 30000);
    return row >= 0 ? destination_id_at(w, row) : QString();
}

QQuickItem* focused(QQuickWindow* w) {
    return w ? w->activeFocusItem() : nullptr;
}

bool inside(QQuickItem* item, QObject* ancestor) {
    if (!ancestor) {
        return false;
    }
    QQuickItem* root = qobject_cast<QQuickItem*>(ancestor);
    if (!root) {
        root = ancestor->property("contentItem").value<QQuickItem*>();
        // The popup item of a Controls.Popup is the parent of its content item.
        if (root && root->parentItem()) {
            root = root->parentItem();
        }
    }
    for (QQuickItem* p = item; p; p = p->parentItem()) {
        if (p == root) {
            return true;
        }
    }
    return false;
}

void start_capture() {
    captured().clear();
    QAccessible::setActive(true);
    QAccessible::installUpdateHandler(capture_update);
}

QStringList announcements() {
    return captured();
}

} // namespace kestic::smoke::a11y

namespace kestic::smoke {

namespace {

using namespace a11y;
using m3::loc;

// Prints each finding of a scene and fails with `code` when there is one.
int report(int code, const char* what, const QStringList& found) {
    for (const QString& f : found) {
        std::fprintf(stderr, "M6-S41 %s: %s\n", what, qPrintable(f));
    }
    CHECK(code, found.isEmpty(), what);
    return 0;
}

// One screen of a scene: its label and how to get there from the screen before.
struct Screen {
    QString label;
    std::function<void()> open;
};

// The screens of AC-M6-41-1 and -8: each tab, the backup detail with each editor and its
// snapshots, the destination detail with its pages, the run detail, the restore pages, the
// settings, «About» and the first step of both assistants.
QList<Screen> all_screens(QQuickWindow* w, const QString& home, const QString& nas) {
    QList<Screen> s;
    s << Screen { QStringLiteral("overview"), [w] { switch_tab(w, 0); } };
    s << Screen { QStringLiteral("backups"), [w] { switch_tab(w, 1); } };
    s << Screen { QStringLiteral("backup detail"), [w, home] { call(w, "openBackupDetailById", { home }); } };
    const std::pair<const char*, const char*> editors[] = {
        { "source", "openBackupSourcePage" },
        { "excludes", "openBackupExcludesPage" },
        { "retention", "openBackupRetentionPage" },
        { "schedule", "openBackupSchedulePage" },
        { "conditions", "openBackupConditionsPage" },
        { "reassign", "openBackupReassignPage" },
        { "full config", "openBackupFullConfigPage" },
    };
    for (const auto& [label, open] : editors) {
        const char* fn = open;
        s << Screen { QString::fromLatin1(label), [w, home, fn] { call(w, fn, { home }); } };
    }
    s << Screen { QStringLiteral("destinations"), [w] { switch_tab(w, 2); } };
    s << Screen { QStringLiteral("destination detail"),
        [w, nas] { call(w, "openDestinationDetailById", { nas }); } };
    s << Screen { QStringLiteral("destination edit"), [w, nas] { call(w, "openDestinationEditPage", { nas }); } };
    s << Screen { QStringLiteral("maintenance"), [w, nas] { call(w, "openDestinationMaintenancePage", { nas }); } };
    s << Screen { QStringLiteral("history"), [w] {
                     switch_tab(w, 3);
                     wait_until([&] { return lookup(w, "runDetailPage") != nullptr; }, 5000);
                     settle(w);
                 } };
    s << Screen { QStringLiteral("restore"), [w] { switch_tab(w, 4); } };
    s << Screen { QStringLiteral("restore snapshots"), [w, home] {
                     call(w, "showRestoreSnapshots", { home, QString(), QStringLiteral("Home") });
                     QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
                     wait_until([&] { return snaps && snaps->rowCount() > 0; }, 30000);
                     settle(w);
                 } };
    s << Screen { QStringLiteral("browse"), [w] {
                     QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
                     if (snaps && snaps->rowCount() > 0) {
                         call(w, "openSnapshotBrowser",
                             { role_value(snaps, 0, "destinationId"), role_value(snaps, 0, "snapshotId") });
                         wait_until([&] { return lookup(w, "restoreBrowsePage") != nullptr; }, 5000);
                         settle(w);
                     }
                 } };
    s << Screen { QStringLiteral("settings"), [w] {
                     call(w, "openSettingsWindow");
                     wait_until([] { return visible_windows().size() > 1; }, 5000);
                 } };
    s << Screen { QStringLiteral("about"), [w] {
                     const auto windows = visible_windows();
                     for (QQuickWindow* win : windows) {
                         if (win != w) {
                             win->close();
                         }
                     }
                     call(w, "openAboutPage");
                     wait_until([] { return visible_windows().size() > 1; }, 5000);
                 } };
    s << Screen { QStringLiteral("new backup"), [w] {
                     const auto windows = visible_windows();
                     for (QQuickWindow* win : windows) {
                         if (win != w) {
                             win->close();
                         }
                     }
                     call(w, "openNewBackupWizard", { false });
                 } };
    s << Screen { QStringLiteral("add destination"), [w] {
                     call(w, "closeWizardLayer");
                     call(w, "openAddDestinationWizard", { QVariant(), QVariant() });
                 } };
    return s;
}

// Runs `check` on every shown window of every screen of `screens`; returns all findings.
QStringList over_screens(const QList<Screen>& screens,
    const std::function<QStringList(QQuickWindow*, const QString&)>& check) {
    QStringList found;
    for (const Screen& screen : screens) {
        screen.open();
        const auto windows = visible_windows();
        for (QQuickWindow* win : windows) {
            found << check(win, screen.label);
        }
    }
    return found;
}

// Opens the screen called `label` of `screens`.
void open_screen(const QList<Screen>& screens, const QString& label) {
    for (const Screen& screen : screens) {
        if (screen.label == label) {
            screen.open();
        }
    }
}

// AC-M6-41-1 (a) on every screen, (b) on the rows that open a subpage and the start-date button.
int names_scene(QQuickWindow* w, QObject*, const QString&, const QString& out_path) {
    const QString home = backup_id(w, QStringLiteral("Home"));
    const QString nas = destination_id(w, QStringLiteral("NAS"));
    CHECK2(1400, !home.isEmpty(), !nas.isEmpty(), "«Home» and «NAS» are listed");
    QStringList described;
    const auto rows = [&](const QString& where, const QStringList& names) {
        for (const QString& name : names) {
            QObject* row = lookup<QObject>(w, qPrintable(name));
            if (!row || description_of(row).isEmpty()) {
                described << QStringLiteral("%1: %2 has no description").arg(where, name);
            }
        }
    };
    QList<Screen> screens = all_screens(w, home, nas);
    // The detail rows exist while their detail page is open.
    screens.insert(3, Screen { QStringLiteral("backup rows"), [&, w, home] {
                                  call(w, "openBackupDetailById", { home });
                                  rows(QStringLiteral("backup detail"),
                                      { QStringLiteral("editSourceRow"), QStringLiteral("editExcludesRow"),
                                          QStringLiteral("editRetentionRow"), QStringLiteral("editScheduleRow"),
                                          QStringLiteral("editConditionsRow"), QStringLiteral("editDestinationRow"),
                                          QStringLiteral("viewFullConfigRow") });
                              } });
    screens.insert(8, Screen { QStringLiteral("schedule button"), [&, w, home] {
                                  call(w, "openBackupSchedulePage", { home });
                                  rows(QStringLiteral("schedule"), { QStringLiteral("scheduleStartDatePickerButton") });
                              } });
    QStringList pb_found;
    const QStringList found = over_screens(screens, [&](QQuickWindow* win, const QString& where) {
        pb_found << progress_bars_without_a11y(win, where);
        return names_without_text(win, where);
    });
    const auto windows = visible_windows();
    for (QQuickWindow* win : windows) {
        if (win != w) {
            win->close();
        }
    }
    call(w, "openDestinationDetailById", { nas });
    rows(QStringLiteral("destination detail"), { QStringLiteral("editMaintenanceRow") });
    CHECK_RC(report(1401, "AC-M6-41-1 (a) name lacks the visible text", found));
    CHECK_RC(report(1402, "AC-M6-41-1 (b) no description of the effect", described));
    CHECK_RC(report(1404, "AC-M7-702-1 ProgressBar accessibility", pb_found));
    return shot(w, out_path, 1403);
}

// AC-M6-41-8 (a) on every screen of the wide window, (b) the filter fields.
int unique_scene(QQuickWindow* w, QObject*, const QString& lang, const QString& out_path) {
    const QString home = backup_id(w, QStringLiteral("Home"));
    const QString nas = destination_id(w, QStringLiteral("NAS"));
    CHECK2(1410, !home.isEmpty(), !nas.isEmpty(), "«Home» and «NAS» are listed");
    QStringList filters;
    const auto filter_named = [&](const char* field, const QString& expected) {
        QObject* f = lookup<QObject>(w, field);
        const QString name = f ? name_of(f) : QString();
        if (name != expected) {
            filters << QStringLiteral("%1 is named \"%2\", not \"%3\"").arg(QString::fromLatin1(field), name, expected);
        }
    };
    const QList<Screen> screens = all_screens(w, home, nas);
    const QStringList found = over_screens(screens, names_shown_twice);
    call(w, "closeWizardLayer");
    open_screen(screens, QStringLiteral("history"));
    filter_named("historySearchField", loc(lang, "Filter runs", "Läufe filtern"));
    for (const char* label : { "restore", "restore snapshots", "browse" }) {
        open_screen(screens, QString::fromLatin1(label));
    }
    filter_named("browseFilterField", loc(lang, "Filter files", "Dateien filtern"));
    CHECK_RC(report(1411, "AC-M6-41-8 (a) name shown twice", found));
    CHECK_RC(report(1412, "AC-M6-41-8 (b) filter field not named for what it filters", filters));
    return shot(w, out_path, 1413);
}

// What a screen reader reads for a row: its name and its description.
QString read_out(QObject* obj) {
    return name_of(obj) + QStringLiteral(" | ") + description_of(obj);
}

// The rows called `name` that are shown, waiting up to 5 s for the first one.
QList<QObject*> shown_rows(QQuickWindow* w, const char* name) {
    QList<QObject*> rows;
    wait_until([&] {
        finish_incubation(w);
        rows.clear();
        const auto objects = objects_named(w, name);
        for (QObject* obj : objects) {
            auto* item = qobject_cast<QQuickItem*>(obj);
            if (item && item->isVisible()) {
                rows << obj;
            }
        }
        return !rows.isEmpty();
    }, 5000);
    return rows;
}

// Each shown row called `name` whose name and description lack the text of its property `prop`.
QStringList rows_lacking(QQuickWindow* w, const char* name, const char* prop) {
    QStringList found;
    const QList<QObject*> rows = shown_rows(w, name);
    if (rows.isEmpty()) {
        found << QStringLiteral("no %1 is shown").arg(QString::fromLatin1(name));
    }
    for (QObject* row : rows) {
        const QString expected = row->property(prop).toString();
        if (expected.isEmpty() || !read_out(row).contains(expected)) {
            found << QStringLiteral("%1 reads \"%2\", without \"%3\"")
                         .arg(QString::fromLatin1(name), read_out(row), expected);
        }
    }
    return found;
}

// Each shown row called `name` whose name and description lack the roles `roles` of its row in
// `model`.
QStringList rows_lacking_roles(QQuickWindow* w, const char* name, const char* model, const QStringList& roles) {
    QStringList found;
    QAbstractItemModel* m = model_named(w, model);
    const QList<QObject*> rows = shown_rows(w, name);
    if (rows.isEmpty() || !m) {
        found << QStringLiteral("no %1 is shown").arg(QString::fromLatin1(name));
    }
    for (QObject* row : rows) {
        const int index = row->property("index").toInt();
        for (const QString& role : roles) {
            const QString expected = m ? role_value(m, index, qPrintable(role)).toString() : QString();
            if (expected.isEmpty() || !read_out(row).contains(expected)) {
                found << QStringLiteral("%1 reads \"%2\", without its %3 \"%4\"")
                             .arg(QString::fromLatin1(name), read_out(row), role, expected);
            }
        }
    }
    return found;
}

// AC-M6-41-2 (a) the status of cards and rows, (b) the emblem of the tabs, (c) the date of
// snapshot and run rows.
int rows_scene(QQuickWindow* w, QObject* backend, const QString& lang, const QString& out_path) {
    const QString home = backup_id(w, QStringLiteral("Home"));
    CHECK(1420, !home.isEmpty(), "«Home» is listed");
    CHECK(1421, wait_until([&] { return backend->property("destinations_have_attention").toBool(); }, 30000),
        "«Destinations» needs attention");
    QStringList status;
    QStringList emblem;
    QStringList dates;
    switch_tab(w, 0);
    status << rows_lacking(w, "overviewBackupCard", "statusText");
    const QString attention = loc(lang, "needs attention", "braucht Aufmerksamkeit");
    const auto controls = shown_controls(w);
    for (const Control& c : controls) {
        QObject* action = c.object->property("action").value<QObject*>();
        const QString tab = action ? action->objectName() : QString();
        const bool needs = (tab == QLatin1String("backupsTabAction")
                               && backend->property("backups_have_attention").toBool())
            || (tab == QLatin1String("destinationsTabAction")
                && backend->property("destinations_have_attention").toBool());
        if (c.role == QAccessible::PageTab && needs && !read_out(c.object).contains(attention)) {
            emblem << QStringLiteral("the tab %1 reads \"%2\"").arg(tab, read_out(c.object));
        }
        if (c.role == QAccessible::PageTab && !needs && read_out(c.object).contains(attention)) {
            emblem << QStringLiteral("the tab %1 reads \"%2\" without an emblem").arg(tab, read_out(c.object));
        }
    }
    switch_tab(w, 1);
    status << rows_lacking(w, "backupListItem", "statusText");
    switch_tab(w, 2);
    status << rows_lacking(w, "destinationListItem", "statusText");
    switch_tab(w, 3);
    status << rows_lacking_roles(w, "runListItem", "runsModel", { QStringLiteral("statusText") });
    dates << rows_lacking_roles(w, "runListItem", "runsModel",
        { QStringLiteral("dayGroup"), QStringLiteral("timeShort") });
    switch_tab(w, 4);
    call(w, "showRestoreSnapshots", { home, QString(), QStringLiteral("Home") });
    QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
    wait_until([&] { return snaps && snaps->rowCount() > 0; }, 30000);
    settle(w);
    dates << rows_lacking_roles(w, "restoreSnapshotListItem", "restoreSnapshotsModel", { QStringLiteral("dateTime") });
    CHECK_RC(report(1422, "AC-M6-41-2 (a) the status is not read out", status));
    CHECK_RC(report(1423, "AC-M6-41-2 (b) the emblem is not read out", emblem));
    CHECK_RC(report(1424, "AC-M6-41-2 (c) the date with its day is not read out", dates));
    return shot(w, out_path, 1425);
}

// AC-M6-41-3: each detail opened from another tab, so that it takes the focus.
int detail_focus_scene(QQuickWindow* w, QObject*, const QString&, const QString& out_path) {
    const QString home = backup_id(w, QStringLiteral("Home"));
    const QString nas = destination_id(w, QStringLiteral("NAS"));
    const QString gone = backup_id(w, QStringLiteral("Gone"));
    CHECK2(1430, !home.isEmpty() && !gone.isEmpty(), !nas.isEmpty(), "«Home», «Gone» and «NAS» are listed");
    QAbstractItemModel* runs = model_named(w, "runsModel");
    CHECK(1431, wait_until([&] { return runs && runs->rowCount() > 0; }, 30000), "History holds a run");
    struct Detail {
        const char* label;
        const char* open;
        QString id;
        const char* page;
        const char* model;
        int row;
    };
    const Detail details[] = {
        { "backup", "openBackupDetailById", home, "backupDetailPage", "backupsModel",
            m3::row_by_name(model_named(w, "backupsModel"), QStringLiteral("Home")) },
        { "backup that cannot run", "openBackupDetailById", gone, "backupDetailPage", "backupsModel",
            m3::row_by_name(model_named(w, "backupsModel"), QStringLiteral("Gone")) },
        { "destination", "openDestinationDetailById", nas, "destinationDetailPage", "destinationsModel",
            m3::row_by_name(model_named(w, "destinationsModel"), QStringLiteral("NAS")) },
        { "run", "openRunDetailById", run_id_at(w, 0), "runDetailPage", "runsModel", 0 },
    };
    QStringList found;
    for (const Detail& d : details) {
        switch_tab(w, 0);
        const QString status = role_value(model_named(w, d.model), d.row, "statusText").toString();
        call(w, d.open, { d.id });
        QQuickItem* page = nullptr;
        wait_until([&] {
            page = top_page(w);
            return page && page->objectName() == QLatin1String(d.page) && inside(focused(w), page);
        }, 3000);
        QQuickItem* now = focused(w);
        if (!page || !inside(now, page)) {
            found << QStringLiteral("%1: the focus is on %2, outside the page")
                         .arg(QString::fromLatin1(d.label), now ? now->objectName() : QStringLiteral("nothing"));
            continue;
        }
        if (status.isEmpty() || !description_of(now).contains(status)) {
            found << QStringLiteral("%1: %2 is described \"%3\", not by \"%4\"")
                         .arg(QString::fromLatin1(d.label), now->objectName(), description_of(now), status);
        }
    }
    CHECK_RC(report(1432, "AC-M6-41-3 (a) the default focus lacks the status", found));
    return shot(w, out_path, 1433);
}

// The finding when `obj` does not expose its choice: checkable (or selectable) and whether it is
// chosen.
QString choice_finding(const QString& what, QObject* obj, bool chosen, bool as_selection) {
    if (!obj) {
        return QStringLiteral("%1 is missing").arg(what);
    }
    const QAccessible::State s = state_of(obj);
    const bool can = as_selection ? s.selectable : s.checkable;
    const bool is = as_selection ? s.selected : s.checked;
    if (!can || is != chosen) {
        return QStringLiteral("%1: %2 %3, %4 %5, chosen %6")
            .arg(what, QString::fromLatin1(as_selection ? "selectable" : "checkable"))
            .arg(can)
            .arg(QString::fromLatin1(as_selection ? "selected" : "checked"))
            .arg(is)
            .arg(chosen);
    }
    return QString();
}

// AC-M6-41-6: cards, options, chips and selected rows.
int choices_scene(QQuickWindow* w, QObject*, const QString&, const QString& out_path) {
    const QString home = backup_id(w, QStringLiteral("Home"));
    const QString nas = destination_id(w, QStringLiteral("NAS"));
    CHECK2(1440, !home.isEmpty(), !nas.isEmpty(), "«Home» and «NAS» are listed");
    QStringList found;
    const auto check = [&found](const QString& what, QObject* obj, bool chosen, bool as_selection) {
        const QString f = choice_finding(what, obj, chosen, as_selection);
        if (!f.isEmpty()) {
            found << f;
        }
    };
    const auto rows = [&](const char* name, const char* prop, const QString& chosen_id) {
        const auto rows = shown_rows(w, name);
        for (QObject* row : rows) {
            const bool chosen = row->property(prop).toString() == chosen_id;
            check(QStringLiteral("%1 %2").arg(QString::fromLatin1(name), name_of(row)), row, chosen, true);
        }
    };

    call(w, "openAddDestinationWizard", { QVariant(), QVariant() });
    QQuickItem* folder = nullptr;
    CHECK(1441, wait_until([&] { return (folder = lookup(w, "wizDestTypeCard_folder")) != nullptr; }, 3000),
        "the card «Folder» is shown");
    CHECK(1442, click_ui_item(w, folder, "folder card"), "the card «Folder» is chosen");
    settle(w);
    for (const char* card : { "folder", "drive", "sftp", "rest", "cloud" }) {
        const QByteArray name = QByteArray("wizDestTypeCard_") + card;
        check(QString::fromLatin1(name), lookup<QObject>(w, name.constData()), qstrcmp(card, "folder") == 0, false);
    }
    call(w, "closeWizardLayer");

    call(w, "openNewBackupWizard", { false });
    QObject* wizard = lookup<QObject>(w, "newBackupWizard");
    if (wizard) {
        wizard->setProperty("selectedDestId", nas);
    }
    settle(w);
    rows("wizBackupDestItem", "destinationId", nas);
    call(w, "closeWizardLayer");

    switch_tab(w, 1);
    QObject* backups_page = top_page(w);
    if (backups_page && stack_depth(w) > 1) {
        backups_page = page_at(w, 0);
    }
    rows("backupListItem", "backupId", backups_page ? backups_page->property("selectedBackupId").toString() : QString());
    switch_tab(w, 2);
    call(w, "openDestinationDetailById", { nas });
    rows("destinationListItem", "destinationId", nas);
    switch_tab(w, 3);
    QObject* chip = nullptr;
    wait_until([&] { return (chip = lookup<QObject>(w, "historyIssuesChip")) != nullptr; }, 3000);
    check(QStringLiteral("chip «Issues»"), chip, false, false);
    if (auto* chip_item = qobject_cast<QQuickItem*>(chip)) {
        click_ui_item(w, chip_item, "Issues");
        settle(w);
        check(QStringLiteral("chip «Issues» checked"), chip, true, false);
        click_ui_item(w, chip_item, "Issues");
        settle(w);
    }
    QObject* history = page_at(w, 0);
    rows("runListItem", "runId", history ? history->property("selectedRunId").toString() : QString());
    // Last: the changed weekdays keep the editor open.
    call(w, "openBackupSchedulePage", { home });
    QQuickItem* schedule = top_page(w);
    CHECK(1443, schedule && schedule->objectName() == QLatin1String("backupScheduleEditPage"),
        "the schedule editor is shown");
    schedule->setProperty("scheduleKind", QStringLiteral("specific_weekdays"));
    schedule->setProperty("selectedWeekdays", QVariantList { QStringLiteral("monday") });
    settle(w);
    check(QStringLiteral("Monday"), lookup<QObject>(w, "weekdayButton_monday"), true, false);
    check(QStringLiteral("Tuesday"), lookup<QObject>(w, "weekdayButton_tuesday"), false, false);

    CHECK_RC(report(1444, "AC-M6-41-6 (a) the choice is not a state", found));
    return shot(w, out_path, 1445);
}

// The overview card of the backup called `name`.
QObject* card_of(QQuickWindow* w, const QString& name) {
    const auto objects = objects_named(w, "overviewBackupCard");
    for (QObject* card : objects) {
        if (card->property("name").toString() == name) {
            return card;
        }
    }
    return nullptr;
}

// Whether an announcement since `from` contains `name` and `text`, assertive when `assertive`.
bool announced(int from, const QString& name, const QString& text, bool assertive) {
    const QStringList all = announcements();
    for (int i = from; i < all.size(); ++i) {
        const QString& a = all.at(i);
        if (a.startsWith(QLatin1Char('!')) == assertive && a.contains(name) && a.contains(text)) {
            return true;
        }
    }
    return false;
}

// AC-M6-41-10: «Home» runs and ends, «Broken» fails, the start of «Gone» is refused.
int announce_scene(QQuickWindow* w, QObject* backend, const QString& lang, const QString& out_path) {
    const QString home = backup_id(w, QStringLiteral("Home"));
    const QString broken = backup_id(w, QStringLiteral("Broken"));
    const QString gone = backup_id(w, QStringLiteral("Gone"));
    CHECK3(1450, !home.isEmpty(), !broken.isEmpty(), !gone.isEmpty(), "«Home», «Broken» and «Gone» are listed");
    switch_tab(w, 0);
    start_capture();
    QStringList said;
    QStringList shown;
    const auto start = [&](const QString& id) {
        QMetaObject::invokeMethod(backend, "startBackup", Q_ARG(QString, id));
    };
    const auto until = [&](const QString& name, const QString& text, bool assertive, int from) {
        if (!wait_until([&] { return announced(from, name, text, assertive); }, 30000)) {
            said << QStringLiteral("no %1announcement with \"%2\" and \"%3\" (heard: %4)")
                        .arg(assertive ? QStringLiteral("assertive ") : QString(), name, text,
                            announcements().join(QStringLiteral(" / ")));
        }
    };
    start(home);
    until(QStringLiteral("Home"), loc(lang, "started", "gestartet"), false, 0);
    until(QStringLiteral("Home"), loc(lang, "finished", "beendet"), false, 0);
    const int before_broken = static_cast<int>(announcements().size());
    start(broken);
    until(QStringLiteral("Broken"), loc(lang, "failed", "fehlgeschlagen"), true,
        before_broken);
    QObject* broken_card = card_of(w, QStringLiteral("Broken"));
    if (!broken_card || !broken_card->property("hasError").toBool()) {
        shown << QStringLiteral("the card of «Broken» shows no error");
    }
    const int before_gone = static_cast<int>(announcements().size());
    start(gone);
    QObject* banner = lookup<QObject>(w, "manualRunBlockedBanner");
    wait_until([&] { return banner && banner->property("visible").toBool(); }, 30000);
    const QString banner_text = banner ? banner->property("plainText").toString() : QString();
    if (!banner || !banner->property("visible").toBool() || !banner_text.contains(QStringLiteral("Gone"))) {
        shown << QStringLiteral("the page shows no banner about «Gone» (banner \"%1\")").arg(banner_text);
    }
    // The refusal is announced with the text of the banner.
    until(QStringLiteral("Gone"), banner_text, true, before_gone);
    CHECK_RC(report(1451, "AC-M6-41-10 (a) a state change is not announced", said));
    CHECK_RC(report(1452, "AC-M6-41-10 (b) the error is not shown on the page", shown));
    // The banner fades in, then its text; the screenshot waits until both are opaque.
    auto* banner_item = qobject_cast<QQuickItem*>(banner);
    wait_until([&] {
        const QList<QQuickItem*> parts = banner_item->childItems();
        return banner_item->opacity() > 0.99 && !parts.isEmpty() && parts.first()->opacity() > 0.99;
    }, 3000);
    return shot(w, out_path, 1453);
}

// AC-M7-702-1: verifies ProgressBars across 7 files in indeterminate and determinate states
// (WizardProgress is verified in names_scene across all wizard screens).
int progress_bars_scene(QQuickWindow* w, QObject* backend, const QString& lang, const QString& home) {
    QStringList found;
    const auto pct_str = [&](int n) {
        return lang == QLatin1String("de")
            ? QStringLiteral("%1\u00a0%").arg(n)
            : QStringLiteral("%1%").arg(n);
    };
    const auto check_bar = [&](const QString& where, QQuickItem* bar, const QString& expected_text) {
        if (!bar) {
            found << QStringLiteral("%1: ProgressBar not found").arg(where);
            return;
        }
        if (role_of(bar) != QAccessible::ProgressBar) {
            found << QStringLiteral("%1: role is %2, expected ProgressBar")
                         .arg(where)
                         .arg(static_cast<int>(role_of(bar)));
        }
        const QString acc_name = name_of(bar).trimmed();
        if (acc_name.isEmpty()) {
            found << QStringLiteral("%1: empty Accessible.name").arg(where);
        } else if (!expected_text.isEmpty() && !acc_name.contains(expected_text)) {
            found << QStringLiteral("%1: \"%2\" lacks \"%3\"").arg(where, acc_name, expected_text);
        }
    };

    // 1. MainHeaderArea (restoreRunProgress)
    QObject* restore_model = lookup<QObject>(w, "restorePreviewModel");
    if (restore_model) {
        restore_model->setProperty("run_state", QStringLiteral("running"));
        restore_model->setProperty("run_text", QStringLiteral("Restoring…"));
        restore_model->setProperty("run_percent", -1.0);
        settle(w);
        check_bar(QStringLiteral("MainHeaderArea indeterminate"), lookup<QQuickItem>(w, "restoreRunProgress"),
            QStringLiteral("Restoring"));
        restore_model->setProperty("run_target", QStringLiteral("/tmp/a · 40% · b"));
        restore_model->setProperty("run_text", QStringLiteral("Restoring files… · Folder: /tmp/a · 40% · b"));
        restore_model->setProperty("run_percent", 40.0);
        settle(w);
        QQuickItem* rbar = lookup<QQuickItem>(w, "restoreRunProgress");
        check_bar(QStringLiteral("MainHeaderArea 40% with spoofed path"), rbar, pct_str(40));
        if (rbar && !name_of(rbar).endsWith(QStringLiteral(" · ") + pct_str(40))) {
            found << QStringLiteral("MainHeaderArea 40% with spoofed path: \"%1\" did not append \" · %2\"")
                         .arg(name_of(rbar), pct_str(40));
        }
        restore_model->setProperty("run_state", QString());
        restore_model->setProperty("run_text", QString());
        restore_model->setProperty("run_target", QString());
        restore_model->setProperty("run_percent", -1.0);
        settle(w);
    } else {
        found << QStringLiteral("MainHeaderArea: restoreModel not found");
    }

    // 2. OverviewPage (backupCardProgressBar)
    switch_tab(w, 0);
    if (auto* card_bar = lookup<QQuickItem>(w, "backupCardProgressBar")) {
        card_bar->setProperty("visible", true);
        card_bar->setProperty("indeterminate", true);
        settle(w);
        check_bar(QStringLiteral("OverviewPage indeterminate"), card_bar, QString());
        card_bar->setProperty("indeterminate", false);
        card_bar->setProperty("value", 35.0);
        settle(w);
        check_bar(QStringLiteral("OverviewPage determinate"), card_bar, pct_str(35));
        card_bar->setProperty("visible", false);
    } else {
        found << QStringLiteral("OverviewPage: backupCardProgressBar not found");
    }

    // 3. BackupDetailPage (backupDetailProgressBar)
    call(w, "openBackupDetailById", { home });
    if (auto* detail_bar = lookup<QQuickItem>(w, "backupDetailProgressBar")) {
        detail_bar->setProperty("visible", true);
        detail_bar->setProperty("indeterminate", true);
        settle(w);
        check_bar(QStringLiteral("BackupDetailPage indeterminate"), detail_bar, QString());
        detail_bar->setProperty("indeterminate", false);
        detail_bar->setProperty("value", 55.0);
        settle(w);
        check_bar(QStringLiteral("BackupDetailPage determinate"), detail_bar, pct_str(55));
        detail_bar->setProperty("visible", false);
    } else {
        found << QStringLiteral("BackupDetailPage: backupDetailProgressBar not found");
    }

    // 4. BackupRetentionPage (retentionSaveProgress)
    call(w, "openBackupRetentionPage", { home });
    if (QQuickItem* ret = top_page(w)) {
        ret->setProperty("saveBusy", true);
        settle(w);
        check_bar(QStringLiteral("BackupRetentionPage indeterminate"),
            lookup<QQuickItem>(w, "retentionSaveProgress"),
            loc(lang, "Saving retention rules", "Aufbewahrungsregeln werden gespeichert"));
        ret->setProperty("saveBusy", false);
    } else {
        found << QStringLiteral("BackupRetentionPage: top_page is null");
    }

    // 5. BackupPreviewPage (dryRunProgressBar + retentionPreviewProgressBar)
    call(w, "openBackupDryRunPreviewPage", { home, QString() });
    if (QQuickItem* prev = top_page(w)) {
        prev->setProperty("dryRunState", QStringLiteral("running"));
        settle(w);
        check_bar(QStringLiteral("BackupPreviewPage dryRun"),
            lookup<QQuickItem>(w, "dryRunProgressBar"),
            loc(lang, "Calculating files to back up", "Zu sichernde Dateien werden berechnet"));
        prev->setProperty("mode", QStringLiteral("retention"));
        prev->setProperty("retentionPreviewState", QStringLiteral("running"));
        settle(w);
        check_bar(QStringLiteral("BackupPreviewPage retention"),
            lookup<QQuickItem>(w, "retentionPreviewProgressBar"),
            loc(lang, "Calculating retention preview", "Aufbewahrungsvorschau wird berechnet"));
        prev->setProperty("retentionPreviewState", QString());
        prev->setProperty("dryRunState", QString());
    } else {
        found << QStringLiteral("BackupPreviewPage: top_page is null");
    }

    // 6. SettingsDialog (resticInstallProgressBar)
    call(w, "openSettingsWindow");
    wait_until([] { return visible_windows().size() > 1; }, 5000);
    QQuickWindow* settings_win = nullptr;
    const auto windows = visible_windows();
    for (QQuickWindow* win : windows) {
        if (win != w) {
            settings_win = win;
        }
    }
    backend->setProperty("restic_install_state", QStringLiteral("running"));
    backend->setProperty("restic_install_phase_text", QString());
    backend->setProperty("restic_install_progress", -1.0);
    settle(w);
    if (settings_win) {
        check_bar(QStringLiteral("SettingsDialog empty phase fallback"),
            lookup<QQuickItem>(settings_win, "resticInstallProgressBar"), QString());
        backend->setProperty("restic_install_phase_text", QStringLiteral("Downloading restic…"));
        settle(w);
        check_bar(QStringLiteral("SettingsDialog indeterminate"),
            lookup<QQuickItem>(settings_win, "resticInstallProgressBar"), QStringLiteral("Downloading restic"));
        backend->setProperty("restic_install_progress", 0.45);
        settle(w);
        check_bar(QStringLiteral("SettingsDialog determinate"),
            lookup<QQuickItem>(settings_win, "resticInstallProgressBar"), pct_str(45));
        settings_win->close();
    } else {
        found << QStringLiteral("SettingsDialog: window did not open");
    }

    // 7. OnboardingResticBanner (onboardingResticProgressBar)
    switch_tab(w, 0);
    if (auto* banner_bar = lookup<QQuickItem>(w, "onboardingResticProgressBar")) {
        backend->setProperty("restic_install_phase_text", QString());
        backend->setProperty("restic_install_progress", -1.0);
        settle(w);
        check_bar(QStringLiteral("OnboardingResticBanner empty phase fallback"), banner_bar, QString());
        backend->setProperty("restic_install_phase_text", QStringLiteral("Downloading restic…"));
        settle(w);
        check_bar(QStringLiteral("OnboardingResticBanner indeterminate"), banner_bar,
            QStringLiteral("Downloading restic"));
        backend->setProperty("restic_install_progress", 0.65);
        settle(w);
        check_bar(QStringLiteral("OnboardingResticBanner determinate"), banner_bar, pct_str(65));
    } else {
        found << QStringLiteral("OnboardingResticBanner: onboardingResticProgressBar not found");
    }
    backend->setProperty("restic_install_state", QString());
    backend->setProperty("restic_install_phase_text", QString());
    backend->setProperty("restic_install_progress", -1.0);

    return report(70201, "AC-M7-702-1 ProgressBar accessibility", found);
}

// Combined M6-S41 read-only page a11y suite (AC-M6-41-1, AC-M6-41-8 and AC-M7-702-1).
int pages_suite_scene(QQuickWindow* w, QObject* backend, const QString& lang, const QString& out_path) {
    CHECK_RC(names_scene(w, backend, lang, QString()));
    const QString home = backup_id(w, QStringLiteral("Home"));
    CHECK_RC(progress_bars_scene(w, backend, lang, home));
    return unique_scene(w, backend, lang, out_path);
}

} // namespace

int run_a11y_page_scene(QQuickWindow* window, QObject* backend, const QString& scene, const QString& out_path,
    const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, QObject*, const QString&, const QString&)> kScenes[] = {
        { "m6-a11y-names", names_scene },
        { "m6-a11y-rows", rows_scene },
        { "m6-a11y-detail-focus", detail_focus_scene },
        { "m6-a11y-choices", choices_scene },
        { "m6-a11y-unique", unique_scene },
        { "m6-a11y-pages-suite", pages_suite_scene },
        { "m6-a11y-announce", announce_scene },
    };
    if (auto* fn = find_scenario(kScenes, scene)) {
        return fn(window, backend, lang, out_path);
    }
    return -1;
}

void run_a11y_scene(QQuickWindow* window, QObject* backend, const QString& scene,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path, const QString& lang) {
    QAccessible::setActive(true);
    int rc = 1798;
    if (wait_until([&] { return backend->property("daemon_reachable").toBool(); }, 30000)) {
        rc = run_a11y_page_scene(window, backend, scene, out_path, lang);
        if (rc == -1) {
            rc = run_a11y_dialog_scene(window, backend, scene, out_path, lang);
        }
    }
    exit_scenario("M6", scene, rc, 1799, *warnings);
}

} // namespace kestic::smoke
