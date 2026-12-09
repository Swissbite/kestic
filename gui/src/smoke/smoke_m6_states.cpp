// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S40c smoke scenes: empty states of «History», «Destinations» and the snapshot list, the
// attention emblem on the tab's icon, and the side gaps of the assistant's footer and the filter
// bar of «History». Also the scene `m6-qt-animation-race`, in which Qt prints the line of its
// animation clock race.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m4_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"
#include <cmath>
#include <QAbstractItemModel>
#include <QColor>
#include <QCoreApplication>
#include <QFile>
#include <QImage>
#include <QMetaObject>
#include <QPointF>
#include <QPropertyAnimation>
#include <QQmlComponent>
#include <QQmlContext>
#include <QQmlEngine>
#include <QQmlExpression>
#include <QRect>
#include <QQuickItem>
#include <QRectF>
#include <QStringList>
#include <QUrl>
#include <QVariant>
#include <memory>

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
    for (QQuickItem* item : std::as_const(all)) {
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

    // The same backup in the restore area.
    QMetaObject::invokeMethod(w, "openRestoreSnapshots", Q_ARG(QVariant, backup));
    QQuickItem* restore_placeholder = wait_for_placeholder(w, "restoreSnapshotsEmpty");
    CHECK(15150, restore_placeholder != nullptr, "(c) the empty snapshot list of the restore area shows no placeholder");
    QQuickItem* restore_button = placeholder_button(restore_placeholder);
    CHECK(15151, restore_button != nullptr, "(c) the placeholder of the restore area has no button");
    CHECK_EQ(15152, restore_button->property("text").toString(),
             eval(w, QStringLiteral("Texts.label('back_up_now')")).toString(),
             "(c) the button of the restore area's empty snapshot list");
    CHECK_RC(shot(w, other_shot(out_path, "empty-snapshots", "empty-snapshots-restore"), 15153));
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, backup));
    CHECK(15154, wait_until([&] { return lookup(w, "backupDetailPage") != nullptr && !pages_moving(w); }, 5000),
          "the backup detail did not open again");
    QMetaObject::invokeMethod(w, "openBackupSnapshotsPage", Q_ARG(QVariant, backup), Q_ARG(QVariant, name));
    placeholder = wait_for_placeholder(w, "snapshotsEmptyPlaceholder");
    CHECK(15155, placeholder != nullptr, "(c) the empty snapshot list did not open again");
    button = placeholder_button(placeholder);
    CHECK(15156, button != nullptr, "(c) the placeholder of the snapshot list lost its button");
    CHECK(15117, click_ui_item(w, button, "Back Up Now"), "click on «Back Up Now» failed");
    // The test holds the run, so it stays active. Kirigami hides the button of a placeholder whose
    // action is disabled, so neither list offers «Back Up Now» while the run is active.
    QObject* action = placeholder->property("helpfulAction").value<QObject*>();
    CHECK(15118, action != nullptr, "(c) the placeholder of the snapshot list lost its action");
    CHECK(15157, wait_until([&] { return !action->property("enabled").toBool(); }, 30000),
          "(c) «Back Up Now» started no run, or stays enabled while the run is active");
    settle(w);
    CHECK(15158, placeholder_button(placeholder) == nullptr, "(c) the snapshot list offers «Back Up Now» during the run");
    CHECK(15170, !placeholder->property("explanation").toString().isEmpty(),
          "(c) the snapshot list does not say why «Back Up Now» is missing during the run");
    CHECK_RC(shot(w, other_shot(out_path, "empty-snapshots", "empty-snapshots-running"), 15172));
    QMetaObject::invokeMethod(w, "openRestoreSnapshots", Q_ARG(QVariant, backup));
    restore_placeholder = wait_for_placeholder(w, "restoreSnapshotsEmpty");
    CHECK(15159, restore_placeholder != nullptr, "(c) the restore area's empty snapshot list did not open again");
    QObject* restore_action = restore_placeholder->property("helpfulAction").value<QObject*>();
    CHECK(15167, restore_action != nullptr, "(c) the placeholder of the restore area lost its action");
    CHECK(15168, !restore_action->property("enabled").toBool(),
          "(c) «Back Up Now» of the restore area stays enabled while the run is active");
    CHECK(15169, placeholder_button(restore_placeholder) == nullptr,
          "(c) the restore area offers «Back Up Now» during the run");
    CHECK(15171, !restore_placeholder->property("explanation").toString().isEmpty(),
          "(c) the restore area does not say why «Back Up Now» is missing during the run");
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
    QQuickItem* page = lookup(w, "historyPage");
    CHECK(15160, page != nullptr, "the page «History» is missing");
    QQuickItem* combo = lookup(w, "historyBackupFilter");
    QQuickItem* chip = lookup(w, "historyIssuesChip");
    CHECK(15161, combo != nullptr, "the backup filter of «History» is missing");
    CHECK(15162, chip != nullptr, "the chip «Issues» of «History» is missing");
    // All three filters at once: a backup, «Issues» and a search without hits.
    // Evaluated in the scope of the combo box, where the ids of «History» resolve.
    CHECK(15163, eval(combo, QStringLiteral("(function() { currentIndex = 1;"
                                            " page.selectedBackupId = model[1].backupId;"
                                            " issuesChip.checked = true; page.applyFilter(); return true; })()"))
                     .toBool(),
          "setting the filters of «History» failed");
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
    CHECK(15164, combo->property("currentIndex").toInt() == 0, "(b) «Reset Filter» left the backup filter");
    CHECK_EQ(15165, page->property("selectedBackupId").toString(), QString(), "(b) «Reset Filter» left the selected backup");
    CHECK(15166, !chip->property("checked").toBool(), "(b) «Reset Filter» left «Issues» checked");
    CHECK(15173, search->hasActiveFocus(), "(b) after «Reset Filter» the focus is not in the search field");
    CHECK(15129, list->property("count").toInt() > 0, "(b) after «Reset Filter» «History» lists no run");
    return 0;
}

// AC-M6-40-6 (b): after a failed run, the emblem of the tab «Backups» sits on the top right corner of the tab's icon.
int emblem_checks(QQuickWindow* w, const QString& out_path) {
    QObject* backend = child_object(w, "appBackend");
    CHECK(15130, backend != nullptr, "appBackend missing");
    CHECK(15137, wait_until([&] { return backend->property("backups_have_attention").toBool(); }, 15000),
          "«Backups» does not need attention");
    const bool narrow = w->width() < 600;
    const char* name = narrow ? "bottomTabEmblem" : "topTabEmblem";
    const char* nav_name = narrow ? "bottomNavBar" : "topNavBar";
    QQuickItem* nav = shown(w, nav_name);
    CHECK(15139, nav != nullptr, "(b) the navigation bar is missing");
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
    CHECK(15198, e.top() >= scene_rect(nav).top(),
          qPrintable(QStringLiteral("(b) the emblem top %1 is clipped above the nav bar at %2")
                         .arg(e.top()).arg(scene_rect(nav).top())));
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
int margin_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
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
    if (lang == QLatin1String("de")) {
        const QList<QObject*> summaries = objects_named(w, "runRowSummary");
        CHECK(15195, !summaries.isEmpty(), "DE emblem-margins history shows no runRowSummary");
        bool found_de = false;
        for (QObject* label : summaries) {
            const QString text = label->property("text").toString();
            CHECK(15196, !text.contains(QLatin1String("Saved password")),
                qPrintable(QStringLiteral("DE history row contains English failure summary: %1").arg(text)));
            if (text.contains(QStringLiteral("Gespeichertes Passwort stimmt nicht überein"))) {
                found_de = true;
            }
        }
        CHECK(15197, found_de, "DE history row missing German password failure summary");
    }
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

// AC-M6-40-6 (a): every `-symbolic` name in `KESTIC_SMOKE_ICON_NAMES` (comma-separated) draws
// something as a `Kirigami.Icon`; a name the icon theme lacks leaves its square empty (`valid` stays
// true then, so the check looks at the pixels).
int icon_names_checks(QQuickWindow* w, const QString& out_path) {
    const QStringList names = qEnvironmentVariable("KESTIC_SMOKE_ICON_NAMES").split(QLatin1Char(','), Qt::SkipEmptyParts);
    CHECK(15180, names.size() >= 50, qPrintable(QStringLiteral("only %1 icon names to look up").arg(names.size())));
    QObject* sheet = eval(w->contentItem(),
        QStringLiteral("Qt.createQmlObject('import QtQuick; Rectangle { z: 1000; color: \"white\"; anchors.fill: parent }', this)"))
        .value<QObject*>();
    CHECK(15183, sheet != nullptr, "the sheet for the icons could not be created");
    QList<QQuickItem*> icons;
    for (const QString& name : names) {
        const int i = static_cast<int>(icons.size());
        icons << eval(sheet, QStringLiteral("Qt.createQmlObject('import org.kde.kirigami as K; K.Icon { x: %2; y: %3; width: 16;"
                                            " height: 16; source: \"%1\" }', this)")
                                 .arg(name).arg(10 + (i % 20) * 24).arg(100 + (i / 20) * 24))
                     .value<QQuickItem*>();
    }
    settle(w);
    const QImage image = w->grabWindow();
    QStringList empty;
    for (int i = 0; i < names.size(); ++i) {
        bool drawn = false;
        if (icons[i] != nullptr) {
            const QRect square = scene_rect(icons[i]).toRect().intersected(image.rect());
            for (int y = square.top(); y <= square.bottom() && !drawn; ++y) {
                for (int x = square.left(); x <= square.right() && !drawn; ++x) {
                    drawn = image.pixelColor(x, y) != QColor(Qt::white);
                }
            }
        }
        if (!drawn) {
            empty << names[i];
        }
    }
    CHECK(15181, empty.isEmpty(),
          qPrintable(QStringLiteral("(a) the icon theme draws nothing for: %1").arg(empty.join(QStringLiteral(", ")))));
    return shot(w, out_path, 15182);
}

int meta_pending_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const bool de = lang == QLatin1String("de");
    const QString run_id = qEnvironmentVariable("KESTIC_SMOKE_META_RUN_ID");
    CHECK(17501, !run_id.isEmpty(), "KESTIC_SMOKE_META_RUN_ID missing");

    auto shot_named = [&](const QString& kind, int code) {
        QString path = out_path;
        path.replace(QStringLiteral("m6-forms-meta-pending"), kind);
        return shot(w, path, code);
    };

    a11y::switch_tab(w, 1);
    CHECK(17503, wait_until([&] {
        finish_incubation(w);
        QQuickItem* lbl = shown(w, "backupRowMetaPendingLabel");
        return lookup(w, "backupsListPage") != nullptr && lbl != nullptr && lbl->isVisible();
    }, 5000), "backupRowMetaPendingLabel not visible");
    QQuickItem* row_lbl = shown(w, "backupRowMetaPendingLabel");
    CHECK_EQ(17504, row_lbl->property("text").toString(),
             de ? QStringLiteral("Metadaten ausstehend") : QStringLiteral("Metadata pending"),
             "backup row meta pending text");
    CHECK_RC(shot_named(QStringLiteral("m6-forms-meta-pending-backups"), 17505));

    const QString backup_id = backup_id_at(w, 0);
    CHECK(17506, !backup_id.isEmpty(), "no backup in model");
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, backup_id));
    CHECK(17507, wait_until([&] {
        finish_incubation(w);
        QQuickItem* banner = child_item(w, "backupDetailMetaPendingBanner");
        auto* banner_content = banner ? banner->property("contentItem").value<QQuickItem*>() : nullptr;
        return lookup(w, "backupDetailPage") != nullptr && banner != nullptr
            && banner->isVisible() && banner->property("opacity").toReal() >= 1.0 && banner->height() >= 20.0
            && banner_content != nullptr && banner_content->opacity() >= 1.0;
    }, 5000), "backupDetailMetaPendingBanner not visible");
    QQuickItem* banner = child_item(w, "backupDetailMetaPendingBanner");
    CHECK_EQ(17508, banner->property("text").toString(),
             de ? QStringLiteral("Metadaten ausstehend: Backup-Beschreibung wird beim nächsten Kontakt gespeichert")
                : QStringLiteral("Metadata pending: backup description will be saved on next contact"),
             "backup detail meta pending banner text");
    CHECK_RC(shot_named(QStringLiteral("m6-forms-meta-pending-detail"), 17509));

    a11y::switch_tab(w, 3);
    const QString expected_row_title = de
        ? QStringLiteral("Backup-Beschreibung gespeichert")
        : QStringLiteral("Backup description saved");
    CHECK(17511, wait_until([&] {
        finish_incubation(w);
        if (lookup(w, "historyPage") == nullptr) return false;
        const QList<QObject*> titles = objects_named(w, "runRowTitle");
        for (QObject* title : titles) {
            if (title->property("text").toString().contains(expected_row_title)) return true;
        }
        return false;
    }, 5000), "history row for meta run not visible");
    const QList<QObject*> row_titles = objects_named(w, "runRowTitle");
    const QList<QObject*> row_summaries = objects_named(w, "runRowSummary");
    CHECK(17519, !row_titles.isEmpty() && !row_summaries.isEmpty(), "history row labels missing");
    CHECK(17520, row_titles.first()->property("textFormat").toInt() == static_cast<int>(Qt::PlainText),
          "runRowTitle renders plain text");
    CHECK(17526, row_summaries.first()->property("textFormat").toInt() == static_cast<int>(Qt::PlainText),
          "runRowSummary renders plain text");
    CHECK_RC(shot_named(QStringLiteral("m6-forms-meta-pending-history"), 17512));

    QMetaObject::invokeMethod(w, "openRunDetailById", Q_ARG(QVariant, run_id));
    QObject* backend = child_object(w, "appBackend");
    CHECK(17513, wait_until([&] {
        finish_incubation(w);
        return backend != nullptr && lookup(w, "runDetailPage") != nullptr
            && backend->property("selected_run_id").toString() == run_id
            && !backend->property("selected_run_result_summary").toString().isEmpty();
    }, 10000), "meta run detail did not load");
    const QString title = backend->property("selected_run_title").toString();
    CHECK(17514, title.startsWith(de ? QStringLiteral("Beschreibung vom ") : QStringLiteral("Description on ")),
          qPrintable(QStringLiteral("unexpected meta run title: %1").arg(title)));
    const QString status_line = backend->property("selected_run_status_line").toString();
    CHECK(17515, status_line.startsWith(de ? QStringLiteral("Gespeichert · ") : QStringLiteral("Saved · ")),
          qPrintable(QStringLiteral("unexpected meta run status: %1").arg(status_line)));
    CHECK_EQ(17516, backend->property("selected_run_subtitle").toString(),
             QStringLiteral("Documents · Rest"), "meta run subtitle");
    const QString expected_result = de
        ? QStringLiteral("Backup: Documents\nZiel: Rest")
        : QStringLiteral("Backup: Documents\nDestination: Rest");
    CHECK_EQ(17517, backend->property("selected_run_result_summary").toString(),
             expected_result, "meta run result tab");
    return shot(w, out_path, 17518);
}

int meta_cleared_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    a11y::switch_tab(w, 1);
    CHECK(17521, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "backupsListPage") != nullptr && !backup_id_at(w, 0).isEmpty();
    }, 5000), "backupsListPage did not load");
    QQuickItem* row_lbl = shown(w, "backupRowMetaPendingLabel");
    CHECK(17522, row_lbl == nullptr || !row_lbl->isVisible(), "backupRowMetaPendingLabel must hide once cleared");

    const QString backup_id = backup_id_at(w, 0);
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, backup_id));
    CHECK(17523, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "backupDetailPage") != nullptr;
    }, 5000), "backupDetailPage did not load");
    QQuickItem* banner = child_item(w, "backupDetailMetaPendingBanner");
    CHECK(17524, banner == nullptr || !banner->isVisible(), "backupDetailMetaPendingBanner must hide once cleared");
    return shot(w, out_path, 17525);
}

// Checks DestinationDetailPage while `UnlockDestination` is held: busy row/indicator running and
// localized, `destUnlockAction` and colliding actions disabled.
int check_dest_unlock_held(QQuickWindow* w, QQuickItem* detail_page, const QString& lang) {
    QQuickItem* row = lookup(w, "destUnlockingRow");
    QQuickItem* ind = lookup(w, "destUnlockingIndicator");
    QQuickItem* lbl = lookup(w, "destUnlockingLabel");
    QObject* unlock_act = lookup<QObject>(w, "destUnlockAction");
    QObject* maint_act = lookup<QObject>(w, "runDestinationMaintenanceAction");
    QObject* edit_act = lookup<QObject>(w, "destEditConnectionAction");
    QObject* pw_act = lookup<QObject>(w, "destUpdatePasswordAction");
    QObject* remove_act = lookup<QObject>(w, "destRemoveAction");
    QQuickItem* adopt_row = lookup(w, "adoptBackupsRow");
    QQuickItem* kit_row = lookup(w, "recoveryKitRow");
    CHECK(17540, row && ind && lbl && unlock_act && maint_act && edit_act && pw_act && remove_act
        && adopt_row && kit_row && wait_until([&] {
            return detail_page->property("unlocking").toBool()
                && row->isVisible() && ind->isVisible() && ind->property("running").toBool()
                && ind->width() > 0.0 && ind->height() > 0.0
                && !unlock_act->property("enabled").toBool()
                && !maint_act->property("enabled").toBool()
                && !edit_act->property("enabled").toBool()
                && !pw_act->property("enabled").toBool()
                && !remove_act->property("enabled").toBool()
                && !adopt_row->isEnabled() && !kit_row->isEnabled();
        }, 5000),
        "DestinationDetailPage: busy indicator running and colliding actions disabled while unlocking");
    const QString expected = m3::loc(lang, "Removing lock\u2026", "Sperre wird entfernt\u2026");
    CHECK_EQ(17541, lbl->property("text").toString(), expected, "DestinationDetailPage: unlocking label text");
    CHECK_EQ(17542, m3::accessible_name(ind), expected, "DestinationDetailPage: BusyIndicator Accessible.name");
    CHECK_EQ(17543, m3::accessible_name(lbl), expected, "DestinationDetailPage: unlocking label Accessible.name");
    return 0;
}

// Issue #493 (1): DestinationDetailPage unlock busy state on error, wide destination switch,
// success and Escape while held.
int dest_unlock_busy_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString other_dest_id = qEnvironmentVariable("KESTIC_SMOKE_OTHER_DEST_ID");
    const QString hold_file = qEnvironmentVariable("KESTIC_SMOKE_HOLD_FILE");
    const QString repo_cfg = qEnvironmentVariable("KESTIC_SMOKE_REPO_CONFIG");
    const bool leave_on_escape = qEnvironmentVariable("KESTIC_SMOKE_UNLOCK_ESCAPE") == QLatin1String("1");
    CHECK(17530, !dest_id.isEmpty() && !hold_file.isEmpty(), "dest-unlock-busy env vars missing");
    CHECK(17531, wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000), "models did not load");

    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    QQuickItem* detail = nullptr;
    CHECK(17532, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (detail = lookup(w, "destinationDetailPage")) != nullptr;
    }, 5000), "destinationDetailPage did not open");
    settle(w);

    QQuickItem* banner = lookup(w, "destStaleLockBanner");
    QQuickItem* row = lookup(w, "destUnlockingRow");
    QQuickItem* ind = lookup(w, "destUnlockingIndicator");
    QObject* unlock_act = lookup<QObject>(w, "destUnlockAction");
    QObject* edit_act = lookup<QObject>(w, "destEditConnectionAction");
    QObject* pw_act = lookup<QObject>(w, "destUpdatePasswordAction");
    QObject* remove_act = lookup<QObject>(w, "destRemoveAction");
    QQuickItem* adopt_row = lookup(w, "adoptBackupsRow");
    QQuickItem* kit_row = lookup(w, "recoveryKitRow");
    CHECK(17533, banner && row && ind && unlock_act && edit_act && pw_act && remove_act
        && adopt_row && kit_row && wait_until([&] {
        return banner->isVisible() && unlock_act->property("enabled").toBool()
            && !row->isVisible() && !ind->isVisible() && !ind->property("running").toBool()
            && adopt_row->isEnabled() && kit_row->isEnabled()
            && action_button(w, QStringLiteral("destUnlockAction")) != nullptr;
    }, 5000), "DestinationDetailPage: stale-lock banner ready and busy row hidden when idle");

    // Error path: hide repo config so UnlockDestination fails, then verify unlocking clears and
    // destUnlockAction + colliding actions re-enable.
    if (!repo_cfg.isEmpty()) {
        const QString hidden = repo_cfg + QStringLiteral(".hidden");
        CHECK(17534, QFile::rename(repo_cfg, hidden), "failed to move repo config aside for error check");
        HoldGate hold_err(hold_file);
        CHECK(17535, click_ui_item(w, action_button(w, QStringLiteral("destUnlockAction")), "Unlock"),
            "destUnlockAction button takes no click (error path)");
        const int held_rc = check_dest_unlock_held(w, detail, lang);
        hold_err.release();
        if (held_rc != 0) {
            QFile::rename(hidden, repo_cfg);
            return held_rc;
        }
        const bool recovered = wait_until([&] {
            return !detail->property("unlocking").toBool()
                && !row->isVisible() && !ind->isVisible() && !ind->property("running").toBool()
                && banner->isVisible() && unlock_act->property("enabled").toBool()
                && adopt_row->isEnabled() && kit_row->isEnabled();
        }, 15000);
        CHECK(17536, QFile::rename(hidden, repo_cfg), "failed to restore repo config after error check");
        CHECK(17537, recovered, "DestinationDetailPage: unlocking did not clear after UnlockDestination error");
        settle(w);
    }

    // Success (or Escape-while-unlocking) path.
    HoldGate hold(hold_file);
    QQuickItem* unlock_btn = action_button(w, QStringLiteral("destUnlockAction"));
    CHECK(17538, unlock_btn && click_ui_item(w, unlock_btn, "Unlock"), "destUnlockAction button takes no click");
    CHECK_RC(check_dest_unlock_held(w, detail, lang));
    settle(w);
    CHECK_RC(shot(w, out_path, 17544));
    if (leave_on_escape) {
        send_key(w, Qt::Key_Escape);
        CHECK(17545, wait_until([&] {
            return lookup(w, "destinationDetailPage") == nullptr;
        }, 3000), "DestinationDetailPage: Escape closes cleanly while unlocking");
        hold.release();
        return 0;
    }

    // In wide split view, reusing DestinationDetailPage for another destination must not leak
    // the busy indicator or disabled actions onto the other destination, and switching back must
    // restore the busy state while the unlock is still in flight.
    if (!other_dest_id.isEmpty()) {
        QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, other_dest_id));
        CHECK(17548, wait_until([&] {
            return detail->property("destinationId").toString() == other_dest_id
                && !detail->property("unlocking").toBool()
                && !row->isVisible() && !ind->isVisible() && !ind->property("running").toBool()
                && edit_act->property("enabled").toBool()
                && pw_act->property("enabled").toBool()
                && remove_act->property("enabled").toBool()
                && adopt_row->isEnabled() && kit_row->isEnabled();
        }, 5000), "DestinationDetailPage: switching to another destination leaked unlock busy state");
        QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
        CHECK(17549, wait_until([&] {
            return detail->property("destinationId").toString() == dest_id;
        }, 5000), "DestinationDetailPage: failed to switch back to unlocking destination");
        CHECK_RC(check_dest_unlock_held(w, detail, lang));
        settle(w);
    }

    for (int step = 0; step < 6; ++step) {
        send_key(w, Qt::Key_Tab);
        QCoreApplication::processEvents();
        CHECK(17546, lookup(w, "destinationDetailPage") == detail && ind->property("running").toBool()
            && w->activeFocusItem() != nullptr && w->activeFocusItem()->isEnabled(),
            "DestinationDetailPage: Tab stays clean and skips disabled controls while unlocking");
    }

    hold.release();
    CHECK(17547, wait_until([&] {
        return !detail->property("unlocking").toBool()
            && !row->isVisible() && !ind->isVisible() && !ind->property("running").toBool()
            && !banner->isVisible() && adopt_row->isEnabled() && kit_row->isEnabled();
    }, 15000), "DestinationDetailPage: unlocking clears, banner hides and actions re-enable on success");
    return 0;
}

// Issue #493 (2): Adopting one of two backups clears stale rows immediately and shows
// `adoptLoadingIndicator` while `ListAdoptableBackups` reloads, then renders only the remaining
// backup without leaving or re-entering `AdoptBackupsPage`.
int adopt_reload_checks(QQuickWindow* w, const QString& /*lang*/, const QString& out_path) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString first_id = qEnvironmentVariable("KESTIC_SMOKE_ADOPT_FIRST");
    const QString second_id = qEnvironmentVariable("KESTIC_SMOKE_ADOPT_SECOND");
    const QString hold_file = qEnvironmentVariable("KESTIC_SMOKE_HOLD_FILE");
    const QString list_hold_file = qEnvironmentVariable("KESTIC_SMOKE_LIST_HOLD_FILE");
    CHECK(17550, !dest_id.isEmpty() && !first_id.isEmpty() && !second_id.isEmpty()
        && !hold_file.isEmpty() && !list_hold_file.isEmpty(),
        "adopt-reload env vars missing");
    CHECK(17551, wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000), "models did not load");

    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    CHECK(17552, wait_until([&] { return lookup(w, "destinationDetailPage") != nullptr; }, 5000),
        "no destination detail");
    settle(w);
    QQuickItem* adopt_row = lookup(w, "adoptBackupsRow");
    m4::scroll_into_view(adopt_row);
    settle(w);
    CHECK(17553, click_ui_item(w, adopt_row, "Take backups over"), "Take backups over row takes no click");
    QQuickItem* adopt_page = nullptr;
    CHECK(17554, wait_until([&] { return (adopt_page = lookup(w, "adoptBackupsPage")) != nullptr; }, 5000),
        "no AdoptBackupsPage");

    const QByteArray first_row_name = QStringLiteral("adoptRow_%1").arg(first_id).toUtf8();
    const QByteArray second_row_name = QStringLiteral("adoptRow_%1").arg(second_id).toUtf8();
    const QByteArray first_check_name = QStringLiteral("adoptCheck_%1").arg(first_id).toUtf8();
    const QByteArray second_check_name = QStringLiteral("adoptCheck_%1").arg(second_id).toUtf8();
    QQuickItem* waiting_row = lookup(w, "adoptWaitingMessage");
    QQuickItem* loading_ind = lookup(w, "adoptLoadingIndicator");
    QQuickItem* orphaned_line = lookup(w, "adoptOrphanedLine");
    QObject* action = lookup<QObject>(w, "adoptSelectedAction");
    CHECK(17555, waiting_row && loading_ind && orphaned_line && action && wait_until([&] {
        return !adopt_page->property("loading").toBool() && !loading_ind->isVisible()
            && lookup(w, first_row_name.constData()) != nullptr
            && lookup(w, second_row_name.constData()) != nullptr
            && orphaned_line->isVisible();
    }, 20000), "AdoptBackupsPage: initial two adoptable backups and orphaned line did not load");
    settle(w);

    QQuickItem* first_check = lookup(w, first_check_name.constData());
    CHECK(17556, first_check && click_ui_item(w, first_check, "first backup checkbox"),
        "first backup checkbox takes no click");
    CHECK(17557, wait_until([&] { return action->property("enabled").toBool(); }, 2000),
        "Take Over Selected stayed disabled");
    CHECK(17558, click_ui_item(w, action_button(w, QStringLiteral("adoptSelectedAction")), "Take Over Selected"),
        "Take Over Selected takes no click");
    QObject* dialog = lookup<QObject>(w, "confirmAdoptDialog");
    CHECK(17559, dialog && wait_until([&] { return is_open(dialog); }, 2000), "confirmation dialog did not open");
    settle(w);

    HoldGate hold_adopt(hold_file);
    HoldGate hold_list(list_hold_file);
    QQuickItem* confirm_btn = action_button(w, QStringLiteral("confirmAdoptAction"));
    CHECK(17560, confirm_btn && click_ui_item(w, confirm_btn, "Take Over"), "Take Over button takes no click");
    CHECK(17561, wait_until([&] {
        return is_closed(dialog) && waiting_row->isVisible() && !loading_ind->isVisible();
    }, 5000), "AdoptBackupsPage: waiting state did not appear");

    // Release AdoptBackups while keeping ListAdoptableBackups held: stale rows and orphaned line
    // must disappear immediately and adoptLoadingIndicator must be visible and running while reloading.
    hold_adopt.release();
    CHECK(17562, wait_until([&] {
        return !waiting_row->isVisible() && adopt_page->property("loading").toBool()
            && loading_ind->isVisible() && loading_ind->property("running").toBool()
            && loading_ind->width() > 0.0 && loading_ind->height() > 0.0
            && lookup(w, first_row_name.constData()) == nullptr
            && lookup(w, second_row_name.constData()) == nullptr
            && !orphaned_line->isVisible()
            && m3::count_visible(w, "adoptEmptyMessage") == 0
            && !action->property("enabled").toBool();
    }, 60000), "AdoptBackupsPage: stale rows/orphaned line did not clear or loading indicator did not show during reload");
    settle(w);
    CHECK_RC(shot(w, out_path, 17563));

    // Release ListAdoptableBackups: page updates in place to show only the remaining backup.
    hold_list.release();
    CHECK(17564, wait_until([&] {
        QQuickItem* sr = lookup(w, second_row_name.constData());
        QQuickItem* sc = lookup(w, second_check_name.constData());
        return !adopt_page->property("loading").toBool()
            && !loading_ind->isVisible() && !loading_ind->property("running").toBool()
            && lookup(w, first_row_name.constData()) == nullptr
            && sr && sr->isVisible() && sc && sc->isEnabled()
            && orphaned_line->isVisible()
            && m3::count_visible(w, "adoptEmptyMessage") == 0;
    }, 30000), "AdoptBackupsPage: reloaded list did not show only the remaining un-adopted backup");
    settle(w);
    return shot(w, m4::screenshot_variant(out_path, "-after"), 17565);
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
    if (scene == QLatin1String("m6-forms-icon-names")) {
        return icon_names_checks(w, out_path);
    }
    if (scene == QLatin1String("m6-forms-emblem-margins")) {
        CHECK_RC(emblem_checks(w, out_path));
        return margin_checks(w, lang, out_path);
    }
    if (scene == QLatin1String("m6-forms-meta-pending")) {
        return meta_pending_checks(w, lang, out_path);
    }
    if (scene == QLatin1String("m6-forms-meta-cleared")) {
        return meta_cleared_checks(w, lang, out_path);
    }
    if (scene == QLatin1String("m6-forms-dest-unlock-busy")) {
        return dest_unlock_busy_checks(w, lang, out_path);
    }
    if (scene == QLatin1String("m6-forms-adopt-reload")) {
        return adopt_reload_checks(w, lang, out_path);
    }
    return -1;
}

// A QtCore animation ends and, in the same pass of the event loop, a QML `Timer` starts while no
// QML animation runs. Qt then stops its animation driver twice and prints
// «QUnifiedTimer::stopAnimationDriver: driver is not running», the one line the smoke harness
// ignores. The race runs three times, each after the window stands still.
void run_qt_animation_race_scene(QQuickWindow* window, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path) {
    wait_until([&] { return !pages_moving(window); }, 3000);
    QQmlComponent component(qmlEngine(window));
    component.setData("import QtQml\nTimer { interval: 50 }", QUrl());
    const std::unique_ptr<QObject> timer(component.create());
    SMOKE_CHECK("M6", 15190, timer != nullptr, QStringLiteral("the QML Timer: %1").arg(component.errorString()));
    QObject target;
    target.setProperty("value", 0);
    for (int round = 0; round < 3; ++round) {
        QPropertyAnimation animation(&target, "value");
        animation.setStartValue(0);
        animation.setEndValue(10);
        animation.setDuration(30);
        QObject::connect(&animation, &QAbstractAnimation::finished, timer.get(),
            [&timer] { QMetaObject::invokeMethod(timer.get(), "start"); });
        animation.start();
        SMOKE_CHECK("M6", 15191, wait_until([&] {
            return animation.state() == QAbstractAnimation::Stopped && !timer->property("running").toBool();
        }, 3000), "the animation and the Timer after it did not end");
        wait_until([] { return false; }, 100);
    }
    smoke_finish("M6", warnings.get(), window, out_path);
}

void run_m6_49_show_command_scene(QQuickWindow* window, QObject* backend,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path, const QString& lang) {
    Q_UNUSED(lang);
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString backup_id = qEnvironmentVariable("KESTIC_SMOKE_BACKUP_ID");
    SMOKE_CHECK("M6", 17700, !dest_id.isEmpty() && !backup_id.isEmpty(),
        "KESTIC_SMOKE_DEST_ID and KESTIC_SMOKE_BACKUP_ID must be set");
    SMOKE_CHECK("M6", 17701, wait_until([&] {
        finish_incubation(window);
        QString txt;
        QMetaObject::invokeMethod(backend, "getCommandText", Q_RETURN_ARG(QString, txt),
            Q_ARG(QString, QStringLiteral("cat_config")),
            Q_ARG(QString, QString()),
            Q_ARG(QString, dest_id));
        return !txt.isEmpty();
    }, 15000), "daemon state did not load destination");

    QObject* cmd_dlg = window->findChild<QObject*>(QStringLiteral("showCommandDialog"));
    SMOKE_CHECK("M6", 17702, cmd_dlg != nullptr, "showCommandDialog missing");
    auto trigger_and_check = [&](int c_missing, int c_open, int c_text, QObject* action_or_btn,
        const char* method, const QStringList& expected_substrings, const char* label) {
        SMOKE_CHECK("M6", c_missing, action_or_btn != nullptr,
            QStringLiteral("%1 missing").arg(QLatin1String(label)));
        QMetaObject::invokeMethod(action_or_btn, method);
        SMOKE_CHECK("M6", c_open, wait_until([&] {
            return cmd_dlg->property("opened").toBool();
        }, 3000), QStringLiteral("showCommandDialog did not open for %1").arg(QLatin1String(label)));
        const QString text = cmd_dlg->property("cmdText").toString();
        for (const QString& sub : expected_substrings) {
            SMOKE_CHECK("M6", c_text, text.contains(sub),
                QStringLiteral("%1 missing `%2` in: %3").arg(QLatin1String(label), sub, text));
        }
        QMetaObject::invokeMethod(cmd_dlg, "close");
        wait_until([&] { return !cmd_dlg->property("opened").toBool(); }, 2000);
    };

    // 1. SettingsDialog: `version` at restic status.
    QObject* settings_win = window->findChild<QObject*>(QStringLiteral("settingsWindow"));
    SMOKE_CHECK("M6", 17703, settings_win != nullptr, "settingsWindow missing");
    QMetaObject::invokeMethod(settings_win, "show");
    SMOKE_CHECK("M6", 17704, wait_until([&] {
        return settings_win->property("visible").toBool();
    }, 3000), "settingsWindow did not open");
    QObject* restic_btn = settings_win->findChild<QObject*>(QStringLiteral("resticShowCommandButton"));
    SMOKE_CHECK("M6", 17705, restic_btn != nullptr, "resticShowCommandButton missing");
    QMetaObject::invokeMethod(restic_btn, "click");
    QObject* settings_dlg = settings_win->findChild<QObject*>(QStringLiteral("settingsShowCommandDialog"));
    SMOKE_CHECK("M6", 17706, settings_dlg != nullptr && wait_until([&] {
        return settings_dlg->property("opened").toBool();
    }, 3000), "settingsShowCommandDialog did not open");
    SMOKE_CHECK("M6", 17707, settings_dlg->property("cmdText").toString().contains(QLatin1String(" version --json")),
        "settingsShowCommandDialog did not show version --json");
    QMetaObject::invokeMethod(settings_dlg, "close");
    QMetaObject::invokeMethod(settings_win, "close");

    // 2. DestinationMaintenancePage: `prune`, `check`, and `prune_dry_run` in preview.
    QMetaObject::invokeMethod(window, "openDestinationMaintenancePage", Q_ARG(QVariant, dest_id));
    QObject* maint_action = nullptr;
    SMOKE_CHECK("M6", 17708, wait_until([&] {
        finish_incubation(window);
        maint_action = window->findChild<QObject*>(QStringLiteral("maintenanceShowCommandAction"));
        return maint_action != nullptr && !pages_moving(window);
    }, 10000), "maintenanceShowCommandAction missing");
    trigger_and_check(17709, 17710, 17711, maint_action, "trigger",
        { QStringLiteral(" prune"), QStringLiteral(" check") }, "maintenanceShowCommandAction");
    trigger_and_check(17712, 17713, 17714, window->findChild<QObject*>(QStringLiteral("prunePreviewShowCommandAction")),
        "trigger", { QStringLiteral(" prune"), QStringLiteral("--dry-run") }, "prunePreviewShowCommandAction");
    QMetaObject::invokeMethod(window, "popSubPage");

    // 3. DestinationDetailPage: stale-lock banner (`list_locks`, `cat_lock`, `unlock`),
    //    plus RecoveryKitPage (`key_list`, `key_add`, `key_remove`) and AdoptBackupsPage (`tag`, `dump`, `meta_backup`, `meta_forget`).
    QMetaObject::invokeMethod(window, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    QObject* dest_detail = nullptr;
    SMOKE_CHECK("M6", 17715, wait_until([&] {
        finish_incubation(window);
        dest_detail = window->findChild<QObject*>(QStringLiteral("destinationDetailPage"));
        return dest_detail != nullptr && !pages_moving(window);
    }, 10000), "destinationDetailPage missing");
    trigger_and_check(17716, 17717, 17718, window->findChild<QObject*>(QStringLiteral("destLockShowCommandAction")),
        "trigger", { QStringLiteral(" list locks"), QStringLiteral(" cat lock '<lock-id>'"), QStringLiteral(" unlock") },
        "destLockShowCommandAction");

    QMetaObject::invokeMethod(dest_detail, "openRecoveryKit");
    QObject* kit_action = nullptr;
    SMOKE_CHECK("M6", 17719, wait_until([&] {
        finish_incubation(window);
        kit_action = window->findChild<QObject*>(QStringLiteral("recoveryKitShowCommandAction"));
        return kit_action != nullptr && !pages_moving(window);
    }, 10000), "recoveryKitShowCommandAction missing");
    trigger_and_check(17720, 17721, 17722, kit_action, "trigger",
        { QStringLiteral(" key list "), QStringLiteral(" key add "), QStringLiteral(" key remove ") },
        "recoveryKitShowCommandAction");
    QMetaObject::invokeMethod(window, "popSubPage");

    QMetaObject::invokeMethod(dest_detail, "openAdoptBackups");
    QObject* adopt_action = nullptr;
    SMOKE_CHECK("M6", 17723, wait_until([&] {
        finish_incubation(window);
        adopt_action = window->findChild<QObject*>(QStringLiteral("adoptShowCommandAction"));
        return adopt_action != nullptr && !pages_moving(window);
    }, 10000), "adoptShowCommandAction missing");
    trigger_and_check(17724, 17725, 17726, adopt_action, "trigger",
        { QStringLiteral(" snapshots"), QStringLiteral(" dump "), QStringLiteral(" tag "),
          QStringLiteral(" backup --stdin "), QStringLiteral(" forget --tag 'kestic-meta:") },
        "adoptShowCommandAction");
    QMetaObject::invokeMethod(window, "popSubPage");
    QMetaObject::invokeMethod(window, "popSubPage");

    // 4. BackupSnapshotsPage: `snapshots`.
    QMetaObject::invokeMethod(window, "openBackupSnapshotsPage",
        Q_ARG(QVariant, backup_id), Q_ARG(QVariant, QStringLiteral("Docs")));
    QObject* snap_action = nullptr;
    SMOKE_CHECK("M6", 17727, wait_until([&] {
        finish_incubation(window);
        snap_action = window->findChild<QObject*>(QStringLiteral("backupSnapshotsShowCommandAction"));
        return snap_action != nullptr && !pages_moving(window);
    }, 10000), "backupSnapshotsShowCommandAction missing");
    trigger_and_check(17728, 17729, 17730, snap_action, "trigger", { QStringLiteral(" snapshots") },
        "backupSnapshotsShowCommandAction");
    QMetaObject::invokeMethod(window, "popSubPage");

    // 5. Restore pages (`RestoreSnapshotsPage`, `RestoreBrowsePage`,
    //    `RestoreSearchPage`, `RestoreComparePage`) and `RestoreDialog`.
    a11y::switch_tab(window, 4);
    SMOKE_CHECK("M6", 17731, wait_until([&] {
        finish_incubation(window);
        return window->findChild<QObject*>(QStringLiteral("restorePage")) != nullptr && !pages_moving(window);
    }, 10000), "restorePage missing");

    QMetaObject::invokeMethod(window, "openRestoreSnapshots", Q_ARG(QVariant, backup_id));
    QObject* r_snap_action = nullptr;
    SMOKE_CHECK("M6", 17735, wait_until([&] {
        finish_incubation(window);
        r_snap_action = window->findChild<QObject*>(QStringLiteral("restoreSnapshotsShowCommandAction"));
        return r_snap_action != nullptr && !pages_moving(window);
    }, 10000), "restoreSnapshotsShowCommandAction missing");
    trigger_and_check(17736, 17737, 17738, r_snap_action, "trigger", { QStringLiteral(" snapshots") },
        "restoreSnapshotsShowCommandAction");

    QMetaObject::invokeMethod(window, "openSnapshotBrowser",
        Q_ARG(QVariant, dest_id), Q_ARG(QVariant, QStringLiteral("snap1")));
    QObject* browse_action = nullptr;
    SMOKE_CHECK("M6", 17739, wait_until([&] {
        finish_incubation(window);
        browse_action = window->findChild<QObject*>(QStringLiteral("restoreBrowseShowCommandAction"));
        return browse_action != nullptr && !pages_moving(window);
    }, 10000), "restoreBrowseShowCommandAction missing");
    trigger_and_check(17740, 17741, 17742, browse_action, "trigger", { QStringLiteral(" ls ") },
        "restoreBrowseShowCommandAction");
    QMetaObject::invokeMethod(window, "popSubPage");

    QMetaObject::invokeMethod(window, "openSnapshotSearch",
        Q_ARG(QVariant, backup_id), Q_ARG(QVariant, QStringLiteral("file")));
    QObject* search_btn = nullptr;
    SMOKE_CHECK("M6", 17743, wait_until([&] {
        finish_incubation(window);
        search_btn = window->findChild<QObject*>(QStringLiteral("restoreSearchShowCommandButton"));
        return search_btn != nullptr && !pages_moving(window);
    }, 10000), "restoreSearchShowCommandButton missing");
    trigger_and_check(17744, 17745, 17746, search_btn, "click", { QStringLiteral(" find ") },
        "restoreSearchShowCommandButton");
    QMetaObject::invokeMethod(window, "popSubPage");

    QMetaObject::invokeMethod(window, "openSnapshotCompare",
        Q_ARG(QVariant, dest_id), Q_ARG(QVariant, QStringLiteral("snap1")), Q_ARG(QVariant, QStringLiteral("snap2")));
    QObject* compare_btn = nullptr;
    SMOKE_CHECK("M6", 17747, wait_until([&] {
        finish_incubation(window);
        compare_btn = window->findChild<QObject*>(QStringLiteral("restoreCompareShowCommandButton"));
        return compare_btn != nullptr && !pages_moving(window);
    }, 10000), "restoreCompareShowCommandButton missing");
    trigger_and_check(17748, 17749, 17750, compare_btn, "click", { QStringLiteral(" diff ") },
        "restoreCompareShowCommandButton");
    QMetaObject::invokeMethod(window, "popSubPage");

    QObject* restore_dlg = window->findChild<QObject*>(QStringLiteral("restoreDialog"));
    SMOKE_CHECK("M6", 17751, restore_dlg != nullptr, "restoreDialog missing");
    restore_dlg->setProperty("destinationId", dest_id);
    trigger_and_check(17752, 17753, 17754, window->findChild<QObject*>(QStringLiteral("restoreShowCommandAction")),
        "trigger", { QStringLiteral(" restore ") }, "restoreShowCommandAction");

    // 6. Wizard summaries (`AddDestinationWizard` and `NewBackupWizard`).
    QMetaObject::invokeMethod(window, "openAddDestinationWizard",
        Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QStringLiteral("init")));
    QObject* wiz_dest_btn = nullptr;
    SMOKE_CHECK("M6", 17755, wait_until([&] {
        finish_incubation(window);
        wiz_dest_btn = window->findChild<QObject*>(QStringLiteral("wizDestShowCommandButton"));
        return wiz_dest_btn != nullptr;
    }, 10000), "wizDestShowCommandButton missing");
    if (QObject* wiz = window->findChild<QObject*>(QStringLiteral("addDestinationWizard"))) {
        QObject* draft = wiz->property("draft").value<QObject*>();
        if (draft) {
            draft->setProperty("kind", QStringLiteral("local"));
            draft->setProperty("name", QStringLiteral("WizDest"));
            draft->setProperty("location", QStringLiteral("/tmp/wiz-repo"));
        }
    }
    trigger_and_check(17756, 17757, 17758, wiz_dest_btn, "click",
        { QStringLiteral(" init"), QStringLiteral(" key add --new-password-file '<password-file>'") },
        "wizDestShowCommandButton");
    QMetaObject::invokeMethod(window, "closeWizardLayer");

    QMetaObject::invokeMethod(window, "openNewBackupWizard", Q_ARG(QVariant, false));
    QObject* wiz_backup_btn = nullptr;
    SMOKE_CHECK("M6", 17759, wait_until([&] {
        finish_incubation(window);
        wiz_backup_btn = window->findChild<QObject*>(QStringLiteral("wizBackupShowCommandButton"));
        return wiz_backup_btn != nullptr;
    }, 10000), "wizBackupShowCommandButton missing");
    if (QObject* wiz = window->findChild<QObject*>(QStringLiteral("newBackupWizard"))) {
        wiz->setProperty("selectedDestId", dest_id);
        wiz->setProperty("sourcePath", QStringLiteral("/tmp/wiz-src"));
        wiz->setProperty("backupName", QStringLiteral("WizBackup"));
    }
    // Leave ShowCommandDialog open with the wizard summary commands for the screenshot.
    QMetaObject::invokeMethod(wiz_backup_btn, "click");
    SMOKE_CHECK("M6", 17760, wait_until([&] { return cmd_dlg->property("opened").toBool(); }, 3000),
        "final showCommandDialog did not open from wizBackupShowCommandButton");
    const QString final_text = cmd_dlg->property("cmdText").toString();
    SMOKE_CHECK("M6", 17761, final_text.contains(QLatin1String(" backup "))
        && final_text.contains(QLatin1String(" forget ")),
        QStringLiteral("wizBackupShowCommandButton incomplete: %1").arg(final_text));
    QObject* final_area = window->findChild<QObject*>(QStringLiteral("showCommandTextArea"));
    SMOKE_CHECK("M6", 17762, final_area != nullptr, "showCommandTextArea missing on final dialog");
    const QString final_wrapped = final_area->property("text").toString();
    QString final_unfolded = final_wrapped;
    final_unfolded.replace(QStringLiteral("\\\n"), QString());
    SMOKE_CHECK("M6", 17763,
        final_wrapped.contains(QStringLiteral(" \\\n"))
            && !final_wrapped.endsWith(QLatin1Char('\\'))
            && final_unfolded == final_text,
        QStringLiteral("#548-1: wrapped wizard ShowCommandDialog mismatch:\nwrapped:\n%1\nraw:\n%2")
            .arg(final_wrapped, final_text));
    settle(window);
    smoke_finish("M6", warnings.get(), window, out_path);
}

namespace {

int run_log_json_dark_checks(QQuickWindow* w, const QString& lang) {
    const QString run_id = qEnvironmentVariable("KESTIC_SMOKE_RUN_ID");
    QMetaObject::invokeMethod(w, "openRunDetailById", Q_ARG(QVariant, run_id));
    QObject* backend = child_object(w, "appBackend");
    const bool loaded = wait_until([&] {
        finish_incubation(w);
        return backend && lookup(w, "runDetailPage") != nullptr && lookup(w, "runDetailTabBar") != nullptr
            && backend->property("selected_run_id").toString() == run_id
            && !backend->property("selected_run_title").toString().isEmpty();
    }, 10000);
    if (!loaded) {
        smoke_fail("M6", 12870, "the run detail page did not load");
        return 12870;
    }
    lookup<QObject>(w, "runDetailTabBar")->setProperty("currentIndex", 1);
    finish_incubation(w);

    QAbstractItemModel* logs = model_named(w, "runLogsModel");
    if (!(logs != nullptr && wait_until([&] { return logs->rowCount() == 4; }, 5000))) {
        smoke_fail("M6", 12871, "expected 4 log rows");
        return 12871;
    }
    for (int r = 0; r < logs->rowCount(); ++r) {
        const QString text = role_value(logs, r, "lineText").toString();
        if (text.contains(QLatin1Char('{')) || text.contains(QLatin1Char('['))
            || text.contains(QLatin1String("short_id")) || text.contains(QLatin1String("message_type"))) {
            smoke_fail("M6", 12872, QStringLiteral("(510-1a) row %1 shows raw JSON: %2").arg(r).arg(text));
            return 12872;
        }
    }
    auto check_eq = [&](int code, const QString& actual, const QString& expected, const char* what) -> bool {
        if (actual != expected) {
            smoke_fail("M6", code, QStringLiteral("%1: expected '%2', got '%3'").arg(QLatin1String(what), expected, actual));
            return false;
        }
        return true;
    };
    if (!check_eq(12873, role_value(logs, 0, "lineText").toString(),
                  m3::loc(lang, "Snapshots listed: 2 snapshots", "Snapshots abgerufen: 2 Snapshots"),
                  "(510-1a) snapshots summary")) return 12873;
    if (!check_eq(12874, role_value(logs, 1, "lineText").toString(),
                  m3::loc(lang, "Locks listed: 1 lock", "Sperren abgerufen: 1 Sperre"),
                  "(510-1a) locks summary")) return 12874;
    if (!check_eq(12875, role_value(logs, 2, "lineText").toString(),
                  m3::loc(lang, "restic output: empty list", "restic-Ausgabe: leere Liste"),
                  "(510-1b) empty list summary")) return 12875;
    for (int r = 0; r < 3; ++r) {
        if (!check_eq(12882, role_value(logs, r, "level").toString(), QStringLiteral("info"),
                      "(510-1a) JSON array row level")) return 12882;
    }

    // (510-1c): rawLine is preserved, Open Log File points to the raw log file, and expert-mode
    // tooltip renders rawLine as PlainText without HTML/ampersand mangling.
    const QString raw_snap = role_value(logs, 0, "rawLine").toString();
    if (!raw_snap.contains(QLatin1String("<b>tag</b>"))
        || !raw_snap.contains(QLatin1String("R&D backup"))
        || !raw_snap.contains(QLatin1String("short_id"))) {
        smoke_fail("M6", 12883, "(510-1c) rawLine did not preserve raw snapshot JSON");
        return 12883;
    }
    QQuickItem* open_log = find_visible_item_by_text(
        w->contentItem(), { m3::loc(lang, "Open Log File", "Protokolldatei öffnen") });
    if (!open_log || !open_log->isEnabled()) {
        smoke_fail("M6", 12884, "(510-1c) Open Log File button missing or disabled");
        return 12884;
    }
    QFile raw_log_file(backend->property("selected_run_log_path").toString());
    if (!raw_log_file.open(QIODevice::ReadOnly)
        || !QString::fromUtf8(raw_log_file.readAll()).contains(QLatin1String("\"short_id\":\"1a2b3c4d\""))) {
        smoke_fail("M6", 12885, "(510-1c) log file does not hold raw snapshot JSON");
        return 12885;
    }

    QQuickItem* list = lookup(w, "runLogsListView");
    if (!list) {
        smoke_fail("M6", 12876, "runLogsListView missing");
        return 12876;
    }
    auto find_log_row = [&](int idx) -> QQuickItem* {
        finish_incubation(w);
        QMetaObject::invokeMethod(list, "positionViewAtIndex", Q_ARG(int, idx), Q_ARG(int, 0));
        QCoreApplication::processEvents();
        auto* content = qvariant_cast<QQuickItem*>(list->property("contentItem"));
        const QList<QQuickItem*> items = content ? content->childItems() : QList<QQuickItem*>();
        for (QQuickItem* item : items) {
            if (item->property("index").isValid() && item->property("index").toInt() == idx
                && item->property("lineText").isValid()) {
                return item;
            }
        }
        return nullptr;
    };
    QQuickItem* snap_row = nullptr;
    if (!wait_until([&] {
        snap_row = find_log_row(0);
        return snap_row != nullptr;
    }, 5000)) {
        smoke_fail("M6", 12886, "snapshot log row missing");
        return 12886;
    }
    const bool prev_expert = backend->property("expert_mode").toBool();
    backend->setProperty("expert_mode", true);
    list->setProperty("currentIndex", 0);
    list->forceActiveFocus();
    QObject* raw_tip = child_object(snap_row, "runLogRawToolTip");
    if (!raw_tip || !wait_until([&] { return raw_tip->property("visible").toBool(); }, 3000)) {
        smoke_fail("M6", 12887, "(510-1c) expert-mode raw tooltip did not open");
        return 12887;
    }
    QObject* tip_label = child_object(raw_tip, "runLogRawToolTipLabel");
    if (!tip_label || tip_label->property("textFormat").toInt() != Qt::PlainText
        || tip_label->property("text").toString() != raw_snap) {
        smoke_fail("M6", 12888, "(510-1c) expert-mode tooltip must use PlainText and preserve rawLine verbatim");
        return 12888;
    }
    backend->setProperty("expert_mode", prev_expert);
    list->setProperty("currentIndex", -1);
    lookup<QObject>(w, "runDetailTabBar")->setProperty("currentIndex", 1);
    wait_until([&] { return !raw_tip->property("visible").toBool(); }, 1000);

    QQuickItem* err_row = nullptr;
    if (!wait_until([&] {
        err_row = find_log_row(3);
        return err_row != nullptr;
    }, 5000)) {
        smoke_fail("M6", 12877, "error row missing");
        return 12877;
    }
    QObject* err_label = child_object(err_row, "runLogTextLabel");
    QObject* sev_label = child_object(err_row, "runLogSeverityLabel");
    QObject* sev_icon = child_object(err_row, "runLogSeverityIcon");
    if (!err_label || !sev_label || !sev_icon) {
        smoke_fail("M6", 12878, "error row labels or icon missing");
        return 12878;
    }
    QQmlExpression neg_expr(qmlContext(err_row), err_row, QStringLiteral("Kirigami.Theme.negativeTextColor"));
    QQmlExpression bg_expr(qmlContext(err_row), err_row, QStringLiteral("Kirigami.Theme.backgroundColor"));
    QQmlExpression plain_expr(qmlContext(err_row), err_row, QStringLiteral("Kirigami.Theme.textColor"));
    QQmlExpression dark_neg_expr(qmlContext(err_row), err_row,
        QStringLiteral("Kirigami.ColorUtils.linearInterpolation(Kirigami.Theme.negativeTextColor, Kirigami.Theme.textColor, 0.6)"));
    QQmlExpression hover_expr(qmlContext(err_row), err_row, QStringLiteral("Kirigami.Theme.hoverColor"));
    QQmlExpression hl_expr(qmlContext(err_row), err_row, QStringLiteral("Kirigami.Theme.highlightedTextColor"));
    const QColor neg = neg_expr.evaluate().value<QColor>();
    const QColor bg = bg_expr.evaluate().value<QColor>();
    const QColor plain_text = plain_expr.evaluate().value<QColor>();
    const QColor expected_dark_neg = dark_neg_expr.evaluate().value<QColor>();
    const QColor hover_color = hover_expr.evaluate().value<QColor>();
    const QColor hl_text = hl_expr.evaluate().value<QColor>();
    const QColor text_color = err_label->property("color").value<QColor>();
    const QColor sev_color = sev_label->property("color").value<QColor>();
    const QColor icon_color = sev_icon->property("color").value<QColor>();
    auto rel_lum = [](const QColor& c) {
        auto lin = [](double v) { return v <= 0.03928 ? v / 12.92 : std::pow((v + 0.055) / 1.055, 2.4); };
        return 0.2126 * lin(c.redF()) + 0.7152 * lin(c.greenF()) + 0.0722 * lin(c.blueF());
    };
    auto contrast_of = [&](const QColor& a, const QColor& b) {
        const double l1 = std::max(rel_lum(a), rel_lum(b));
        const double l2 = std::min(rel_lum(a), rel_lum(b));
        return (l1 + 0.05) / (l2 + 0.05);
    };
    const double contrast = contrast_of(text_color, bg);
    const bool is_dark = rel_lum(bg) < 0.2;
    const bool expected_dark = qEnvironmentVariable("KESTIC_SMOKE_ICON_THEME") == QLatin1String("breeze-dark");
    if (is_dark != expected_dark) {
        smoke_fail("M6", 12889, "(510-2b) dark theme background did not match KESTIC_SMOKE_ICON_THEME");
        return 12889;
    }
    if (is_dark) {
        if (!(neg.isValid() && expected_dark_neg.isValid()
              && text_color.rgb() == expected_dark_neg.rgb()
              && sev_color.rgb() == expected_dark_neg.rgb()
              && icon_color.rgb() == expected_dark_neg.rgb()
              && text_color.rgb() != plain_text.rgb()
              && text_color.rgb() != neg.rgb()
              && contrast >= 4.5)) {
            smoke_fail("M6", 12879, QStringLiteral("(510-2a/b) dark error color/contrast invalid (%1, neg=%2 expected=%3 text=%4 sev=%5 icon=%6 bg=%7)")
                .arg(contrast).arg(neg.name(), expected_dark_neg.name(), text_color.name(), sev_color.name(), icon_color.name(), bg.name()));
            return 12879;
        }
        // Hovered dark error row must still meet >= 4.5:1 against 30% hoverColor tint.
        const QColor hovered_bg = QColor::fromRgbF(
            bg.redF() * 0.7 + hover_color.redF() * 0.3,
            bg.greenF() * 0.7 + hover_color.greenF() * 0.3,
            bg.blueF() * 0.7 + hover_color.blueF() * 0.3);
        const double hover_contrast = contrast_of(text_color, hovered_bg);
        if (hover_contrast < 4.5) {
            smoke_fail("M6", 12891, QStringLiteral("(510-2b) hovered dark error contrast %1 < 4.5").arg(hover_contrast));
            return 12891;
        }
    } else if (!(neg.isValid() && text_color == neg && sev_color == neg && icon_color == neg)) {
        smoke_fail("M6", 12890, "(510-2a) error row must use Kirigami.Theme.negativeTextColor");
        return 12890;
    }
    if (text_color == bg) {
        smoke_fail("M6", 12880, "(510-2b) error text color must differ from background");
        return 12880;
    }
    // Pressed (`down`) error row must switch to highlightedTextColor and invert icon.
    err_row->setProperty("down", true);
    QCoreApplication::processEvents();
    if (err_label->property("color").value<QColor>() != hl_text || !sev_icon->property("selected").toBool()) {
        smoke_fail("M6", 12892, "(510-2a) pressed error row must use highlightedTextColor and selected icon");
        return 12892;
    }
    err_row->setProperty("down", false);
    QCoreApplication::processEvents();
    return 0;
}

} // namespace

// AC-M7-510-1 and AC-M7-510-2: raw JSON arrays summarized in Info rows, error lines use
// Kirigami.Theme.negativeTextColor with readable contrast in Breeze Light and Breeze Dark.
void run_m6_log_json_dark_scene(QQuickWindow* window, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    const int rc = run_log_json_dark_checks(window, lang);
    if (rc != 0) {
        return;
    }
    settle(window);
    smoke_finish("M6", warnings.get(), window, out_path);
}

} // namespace kestic::smoke
