// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S40c smoke scenes: empty states of «History», «Destinations» and the snapshot list, the
// attention emblem on the tab's icon, and the side gaps of the assistant's footer and the filter
// bar of «History».

#include "src/smoke_common.h"
#include "src/smoke_helper.h"
#include "src/smoke_m6.h"
#include "src/smoke_m6_a11y.h"
#include <cmath>
#include <QAbstractItemModel>
#include <QMetaObject>
#include <QPointF>
#include <QQmlContext>
#include <QQmlExpression>
#include <QQuickItem>
#include <QRectF>
#include <QStringList>
#include <QVariant>

namespace kestic::smoke {

namespace {

using a11y::settle;

QVariant eval(QObject* obj, const QString& expr) {
    QQmlExpression e(qmlContext(obj), obj, expr);
    return e.evaluate();
}

QRectF scene_rect(QQuickItem* item) {
    return item->mapRectToScene(QRectF(0, 0, item->width(), item->height()));
}

qreal large_spacing(QQuickWindow* w) {
    return eval(w, QStringLiteral("Kirigami.Units.largeSpacing")).toReal();
}

bool german(const QString& lang) {
    return lang == QLatin1String("de");
}

// The shown item called `name`, or nullptr.
QQuickItem* shown(QQuickWindow* w, const char* name) {
    const auto o_list = objects_named(w, name);
    for (QObject* o : o_list) {
        auto* item = qobject_cast<QQuickItem*>(o);
        if (item != nullptr && item->isVisible() && item->width() > 0) {
            return item;
        }
    }
    return nullptr;
}

// The shown button of the placeholder `placeholder` that carries an action, or nullptr.
QQuickItem* placeholder_button(QQuickItem* placeholder) {
    QList<QQuickItem*> all;
    collect_visual_descendants(placeholder, all);
    for (QQuickItem* item : all) {
        if (item->isVisible() && item->inherits("QQuickAbstractButton")
            && item->property("action").value<QObject*>() != nullptr) {
            return item;
        }
    }
    return nullptr;
}

// Waits until the placeholder `name` is shown and stands still; returns it or nullptr.
QQuickItem* wait_for_placeholder(QQuickWindow* w, const char* name) {
    QQuickItem* placeholder = nullptr;
    wait_until([&] {
        finish_incubation(w);
        placeholder = shown(w, name);
        return placeholder != nullptr && !pages_moving(w);
    }, 15000);
    settle(w);
    return placeholder;
}

// AC-M6-40-5 (a), (d) without any destination, backup or run.
int empty_start_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    a11y::switch_tab(w, 3);
    QQuickItem* history = wait_for_placeholder(w, "historyEmptyPlaceholder");
    CHECK(15100, history != nullptr, "(a) «History» shows no placeholder without runs");
    CHECK_EQ(15101, history->property("text").toString(),
             german(lang) ? QStringLiteral("Noch keine Läufe") : QStringLiteral("No runs yet"),
             "(a) the placeholder of «History» without runs");
    CHECK(15102, placeholder_button(history) == nullptr, "(a) «History» without runs offers to reset a filter");
    CHECK_RC(shot(w, other_shot(out_path, "empty-start", "empty-start-history"), 15103));

    a11y::switch_tab(w, 2);
    QQuickItem* destinations = wait_for_placeholder(w, "destinationsEmptyPlaceholder");
    CHECK(15104, destinations != nullptr, "(d) «Destinations» shows no placeholder without destinations");
    const QString explanation = destinations->property("explanation").toString();
    // One name per destination type of «Add Destination».
    const QStringList types = german(lang)
        ? QStringList { QStringLiteral("externen Laufwerk"), QStringLiteral("USB-Stick"), QStringLiteral("Ordner"),
                        QStringLiteral("SSH"), QStringLiteral("REST-Server"), QStringLiteral("Cloud-Speicher"),
                        QStringLiteral("rclone") }
        : QStringList { QStringLiteral("external drive"), QStringLiteral("USB stick"), QStringLiteral("folder"),
                        QStringLiteral("SSH"), QStringLiteral("REST server"), QStringLiteral("cloud storage"),
                        QStringLiteral("rclone") };
    for (const QString& type : types) {
        CHECK(15105, explanation.contains(type),
              qPrintable(QStringLiteral("(d) the placeholder of «Destinations» does not name «%1»: %2").arg(type, explanation)));
    }
    return shot(w, out_path, 15106);
}

int run_count(QQuickWindow* w) {
    QAbstractItemModel* runs = model_named(w, "runsModel");
    return runs != nullptr ? runs->rowCount() : -1;
}

// AC-M6-40-5 (c): the empty snapshot list of the backup `KESTIC_SMOKE_BACKUP_ID` offers «Back Up
// Now», which starts a run.
int empty_snapshots_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    const QString backup = qEnvironmentVariable("KESTIC_SMOKE_BACKUP_ID");
    CHECK(15110, !backup.isEmpty(), "KESTIC_SMOKE_BACKUP_ID is not set");
    CHECK(15111, wait_until([&] { return !backup_id_at(w, 0).isEmpty() && run_count(w) >= 0; }, 10000),
          "no backup is listed");
    a11y::switch_tab(w, 1);
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, backup));
    CHECK(15119, wait_until([&] { return lookup(w, "backupDetailPage") != nullptr && !pages_moving(w); }, 5000),
          "the backup detail did not open");
    const QVariant name = eval(w, QStringLiteral("backupNameOf(\"%1\")").arg(backup));
    QMetaObject::invokeMethod(w, "openBackupSnapshotsPage", Q_ARG(QVariant, backup), Q_ARG(QVariant, name));
    QQuickItem* placeholder = wait_for_placeholder(w, "snapshotsEmptyPlaceholder");
    CHECK(15112, placeholder != nullptr, "(c) the empty snapshot list shows no placeholder");
    QQuickItem* button = placeholder_button(placeholder);
    CHECK(15113, button != nullptr, "(c) the placeholder of the snapshot list has no button");
    CHECK_EQ(15114, button->property("text").toString(), eval(w, QStringLiteral("Texts.label('back_up_now')")).toString(),
             "(c) the button of the empty snapshot list");
    CHECK(15115, button->isEnabled(), "(c) «Back Up Now» is locked");
    CHECK_RC(shot(w, out_path, 15116));
    const int runs_before = run_count(w);
    CHECK(15117, click_ui_item(w, button, "Back Up Now"), "click on «Back Up Now» failed");
    CHECK(15118, wait_until([&] { return run_count(w) > runs_before; }, 30000), "(c) «Back Up Now» started no run");
    return 0;
}

// AC-M6-40-5 (b): a filter of «History» without hits offers to reset it.
int empty_filter_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    a11y::switch_tab(w, 3);
    QQuickItem* list = lookup(w, "runsListView");
    CHECK(15120, wait_until([&] { return list != nullptr && list->property("count").toInt() > 0; }, 15000),
          "«History» lists no run");
    QQuickItem* search = lookup(w, "historySearchField");
    CHECK(15121, search != nullptr, "the search field of «History» is missing");
    search->setProperty("text", QStringLiteral("zzz-no-such-run"));
    QQuickItem* placeholder = wait_for_placeholder(w, "historyEmptyPlaceholder");
    CHECK(15122, placeholder != nullptr, "(b) «History» shows no placeholder for a filter without hits");
    CHECK_EQ(15123, placeholder->property("text").toString(),
             german(lang) ? QStringLiteral("Keine passenden Läufe") : QStringLiteral("No matching runs"),
             "(b) the placeholder of a filter without hits");
    QQuickItem* button = placeholder_button(placeholder);
    CHECK(15124, button != nullptr, "(b) the placeholder of a filter without hits has no button");
    CHECK_EQ(15125, button->property("text").toString(),
             german(lang) ? QStringLiteral("Filter zurücksetzen") : QStringLiteral("Reset Filter"),
             "(b) the button of a filter without hits");
    CHECK_RC(shot(w, out_path, 15126));
    CHECK(15127, click_ui_item(w, button, "Reset Filter"), "click on «Reset Filter» failed");
    settle(w);
    CHECK_EQ(15128, search->property("text").toString(), QString(), "(b) «Reset Filter» left the search");
    CHECK(15129, list->property("count").toInt() > 0, "(b) after «Reset Filter» «History» lists no run");
    return 0;
}

// AC-M6-40-6 (b): after a failed run, the emblem of the tab «Backups» sits on the top right corner of the tab's icon.
int emblem_checks(QQuickWindow* w, const QString& out_path) {
    QObject* backend = child_object(w, "appBackend");
    CHECK(15130, backend != nullptr, "appBackend missing");
    CHECK(15137, wait_until([&] { return backend->property("backups_have_attention").toBool(); }, 15000),
          "«Backups» does not need attention");
    const char* name = w->width() < 600 ? "bottomTabEmblem" : "topTabEmblem";
    QQuickItem* emblem = nullptr;
    CHECK(15131, wait_until([&] {
        emblem = shown(w, name);
        return emblem != nullptr;
    }, 3000), "(b) the tab «Backups» shows no emblem");
    settle(w);
    CHECK(15138, emblem->isVisible(), "(b) the emblem of the tab «Backups» went away");
    auto* icon = eval(emblem, QStringLiteral("tabIcon")).value<QQuickItem*>();
    CHECK2(15132, icon != nullptr, icon->isVisible() && icon->width() > 0, "(b) the tab of the emblem has no icon");
    const QRectF e = scene_rect(emblem);
    const QRectF i = scene_rect(icon);
    CHECK(15133, e.contains(i.topRight()),
          qPrintable(QStringLiteral("(b) the emblem at (%1, %2) does not cover the icon's corner at (%3, %4)")
                         .arg(e.left()).arg(e.top()).arg(i.right()).arg(i.top())));
    CHECK(15134, e.intersects(i), "(b) the emblem lies beside the tab's icon");
    CHECK(15135, e.width() < i.width(), "(b) the emblem is not smaller than the tab's icon");
    return shot(w, other_shot(out_path, "emblem-margins", "emblem-margins-tab"), 15136);
}

bool near(qreal actual, qreal expected) {
    return std::abs(actual - expected) < 1.0;
}

// AC-M6-40-6 (c): the footer of «Add Destination» and the filter bar of «History» keep a large
// gap to the window's edge.
int margin_checks(QQuickWindow* w, const QString& out_path) {
    const qreal gap = large_spacing(w);
    CHECK(15140, gap > 0, "Kirigami.Units.largeSpacing is 0");

    a11y::switch_tab(w, 3);
    QQuickItem* combo = nullptr;
    QQuickItem* search = nullptr;
    QQuickItem* bar = nullptr;
    CHECK(15141, wait_until([&] {
        finish_incubation(w);
        combo = shown(w, "historyBackupFilter");
        search = shown(w, "historySearchField");
        bar = shown(w, "historyFilterBar");
        return combo != nullptr && search != nullptr && bar != nullptr && !pages_moving(w);
    }, 10000), "the filter bar of «History» is not shown");
    settle(w);
    const qreal combo_left = scene_rect(combo).left();
    const qreal search_gap = scene_rect(bar).right() - scene_rect(search).right();
    CHECK(15142, near(combo_left, gap),
          qPrintable(QStringLiteral("(c) the filter of «History» stands %1 px from the window's edge, not %2").arg(combo_left).arg(gap)));
    CHECK(15143, near(search_gap, gap),
          qPrintable(QStringLiteral("(c) the search of «History» ends %1 px before the bar's edge, not %2").arg(search_gap).arg(gap)));
    CHECK_RC(shot(w, other_shot(out_path, "emblem-margins", "emblem-margins-history"), 15144));

    QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QVariant()));
    QQuickItem* cancel = nullptr;
    CHECK(15145, wait_until([&] {
        finish_incubation(w);
        cancel = shown(w, "wizardCancelButton");
        return cancel != nullptr && !pages_moving(w);
    }, 5000), "«Add Destination» shows no «Cancel»");
    settle(w);
    const qreal cancel_gap = w->width() - scene_rect(cancel).right();
    CHECK(15146, near(cancel_gap, gap),
          qPrintable(QStringLiteral("(c) «Cancel» ends %1 px before the window's edge, not %2").arg(cancel_gap).arg(gap)));
    return shot(w, out_path, 15147);
}

} // namespace

int states_scene_checks(QQuickWindow* w, const QString& scene, const QString& lang, const QString& out_path) {
    if (scene == QLatin1String("m6-forms-empty-start")) {
        return empty_start_checks(w, lang, out_path);
    }
    if (scene == QLatin1String("m6-forms-empty-snapshots")) {
        return empty_snapshots_checks(w, lang, out_path);
    }
    if (scene == QLatin1String("m6-forms-empty-filter")) {
        return empty_filter_checks(w, lang, out_path);
    }
    if (scene == QLatin1String("m6-forms-emblem-margins")) {
        CHECK_RC(emblem_checks(w, out_path));
        return margin_checks(w, out_path);
    }
    return -1;
}

} // namespace kestic::smoke
