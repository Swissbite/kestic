// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"

#include <QAbstractItemModel>
#include <QCoreApplication>
#include <QFile>
#include <QMetaObject>
#include <QQuickItem>
#include <QQuickWindow>
#include <QVariant>

namespace kestic::smoke {

namespace {

using m3::loc;

int history_maintenance_checks(
    QQuickWindow* w,
    QObject* backend,
    const QString& out_path,
    const QString& lang)
{
    CHECK(70001, wait_until([&] { return child_item(w, "overviewPage") != nullptr; }, 5000),
          "overviewPage did not appear");
    CHECK(70002, backend != nullptr, "appBackend missing");

    a11y::switch_tab(w, 3);
    CHECK(70003, wait_until([&] {
        finish_incubation(w);
        return child_item(w, "historyPage") != nullptr
            && lookup(w, "historyMaintenanceChip") != nullptr;
    }, 5000), "historyPage or historyMaintenanceChip did not appear");

    auto* runs_model = w->property("runsModelRef").value<QAbstractItemModel*>();
    CHECK(70004, runs_model != nullptr && wait_until([&] {
        return runs_model->rowCount() == 5;
    }, 5000), "expected 5 seeded runs in History");

    QQuickItem* maint_chip = lookup(w, "historyMaintenanceChip");
    QQuickItem* issues_chip = lookup(w, "historyIssuesChip");
    QQuickItem* search_field = lookup(w, "historySearchField");
    QQuickItem* backup_combo = lookup(w, "historyBackupFilter");
    CHECK3(70005, maint_chip != nullptr, issues_chip != nullptr, search_field != nullptr,
           "history filter controls missing");
    CHECK(70006, backup_combo != nullptr && maint_chip->isVisible() && maint_chip->property("checkable").toBool(),
          "historyMaintenanceChip not visible or not checkable");
    CHECK_EQ(70007, maint_chip->property("text").toString(), loc(lang, "Maintenance", "Wartung"),
             "historyMaintenanceChip label");

    if (!out_path.isEmpty()) {
        CHECK_RC(shot(w, out_path, 70008));
    }

    // (a) Activate Maintenance chip -> only the 2 maintenance runs remain.
    CHECK(70009, click_ui_item(w, maint_chip, "historyMaintenanceChip"),
          "click on historyMaintenanceChip failed");
    CHECK(70010, wait_until([&] {
        return maint_chip->property("checked").toBool() && runs_model->rowCount() == 2;
    }, 3000), "AC-M7-700-1(a): expected 2 maintenance runs");
    const QString expected_prefix = loc(lang, "Maintenance", "Wartung");
    for (int i = 0; i < runs_model->rowCount(); ++i) {
        const QString title = role_value(runs_model, i, "title").toString();
        CHECK(70011, title.startsWith(expected_prefix),
              qPrintable(QStringLiteral("AC-M7-700-1(a): non-maintenance row shown: %1").arg(title)));
    }

    // (b1) Combine Maintenance + Issues -> only 1 failing maintenance run remains.
    CHECK(70012, click_ui_item(w, issues_chip, "historyIssuesChip"),
          "click on historyIssuesChip failed");
    CHECK(70013, wait_until([&] {
        return issues_chip->property("checked").toBool() && runs_model->rowCount() == 1;
    }, 3000), "AC-M7-700-1(b): Maintenance + Issues should intersect to 1 run");

    // (b2) Clear Issues, combine Maintenance + search text -> intersects.
    CHECK(70014, click_ui_item(w, issues_chip, "historyIssuesChip"),
          "second click on historyIssuesChip failed");
    CHECK(70015, wait_until([&] {
        return !issues_chip->property("checked").toBool() && runs_model->rowCount() == 2;
    }, 3000), "clearing Issues chip should restore 2 maintenance runs");
    search_field->setProperty("text", QStringLiteral("prune-fail-marker"));
    CHECK(70016, wait_until([&] { return runs_model->rowCount() == 0; }, 3000),
          "AC-M7-700-1(b): Maintenance + unmatched search should yield 0 runs");
    search_field->setProperty("text", loc(lang, "password", "Passwort"));
    CHECK(70017, wait_until([&] { return runs_model->rowCount() == 1; }, 3000),
          "AC-M7-700-1(b): Maintenance + matching search should yield 1 run");

    // (b3) Clear search, combine Maintenance + specific backup filter -> 0 runs + empty placeholder.
    search_field->setProperty("text", QString());
    CHECK(70018, wait_until([&] { return runs_model->rowCount() == 2; }, 3000),
          "clearing search should restore 2 maintenance runs");
    auto* backups_model = w->property("backupsModelRef").value<QAbstractItemModel*>();
    QQuickItem* page = lookup(w, "historyPage");
    CHECK2(70019, backups_model != nullptr && backups_model->rowCount() >= 1, page != nullptr,
           "backupsModelRef or historyPage missing");
    const QString backup_id = role_value(backups_model, 0, "backupId").toString();
    CHECK(70020, !backup_id.isEmpty(), "backupId empty");
    backup_combo->setProperty("currentIndex", 1);
    page->setProperty("selectedBackupId", backup_id);
    QMetaObject::invokeMethod(page, "applyFilter");
    CHECK(70021, wait_until([&] {
        QQuickItem* ph = lookup(w, "historyEmptyPlaceholder");
        return runs_model->rowCount() == 0 && ph != nullptr && ph->isVisible();
    }, 3000), "AC-M7-700-1(b): Maintenance + backup filter should yield 0 runs and show placeholder");

    // (c) Trigger Reset Filter -> clears Maintenance chip as well and restores all 5 runs.
    QObject* reset_action = lookup<QObject>(w, "historyResetFilterAction");
    CHECK(70022, reset_action != nullptr, "historyResetFilterAction missing");
    QMetaObject::invokeMethod(reset_action, "trigger");
    CHECK(70023, wait_until([&] {
        return !maint_chip->property("checked").toBool()
            && !issues_chip->property("checked").toBool()
            && backup_combo->property("currentIndex").toInt() == 0
            && search_field->property("text").toString().isEmpty()
            && runs_model->rowCount() == 5;
    }, 3000), "AC-M7-700-1(c): Reset Filter did not clear historyMaintenanceChip and restore all runs");

    return 0;
}

int active_log_autofollow_checks(
    QQuickWindow* w,
    QObject* backend,
    const QString& out_path,
    const QString&)
{
    CHECK(70030, wait_until([&] { return child_item(w, "overviewPage") != nullptr; }, 5000),
          "overviewPage did not appear");
    CHECK(70031, backend != nullptr, "appBackend missing");

    auto* runs_model = w->property("runsModelRef").value<QAbstractItemModel*>();
    CHECK(70032, runs_model != nullptr && wait_until([&] {
        return runs_model->rowCount() >= 1;
    }, 5000), "active run missing in runsModel");

    const QString run_id = role_value(runs_model, 0, "runId").toString();
    CHECK(70033, !run_id.isEmpty(), "runId empty");

    QMetaObject::invokeMethod(w, "openRunDetailById", Q_ARG(QVariant, run_id));
    CHECK(70034, wait_until([&] {
        finish_incubation(w);
        QQuickItem* rd = child_item(w, "runDetailPage");
        return rd != nullptr && !rd->property("detailLoading").toBool()
            && backend->property("selected_run_id").toString() == run_id;
    }, 5000), "runDetailPage did not load active run");

    QQuickItem* rd = child_item(w, "runDetailPage");
    QQuickItem* row_summary = lookup(w, "runRowSummary");
    CHECK(70062, row_summary != nullptr && row_summary->property("text").toString() == QLatin1String("Running"),
          "Issue #732: active History row must show 'Running' without duplicate status text");
    QObject* tab_bar = lookup<QObject>(w, "runDetailTabBar");
    QObject* timer = lookup<QObject>(w, "activeLogRefreshTimer");
    CHECK3(70035, rd != nullptr, tab_bar != nullptr, timer != nullptr,
           "runDetailPage, runDetailTabBar, or activeLogRefreshTimer missing");
    CHECK(70036, !timer->property("running").toBool(),
          "AC-M7-700-2(a): timer must not run on Result tab");
    tab_bar->setProperty("currentIndex", 1);

    QQuickItem* list = lookup(w, "runLogsListView");
    const bool ready = list != nullptr && wait_until([&] {
        return list->property("count").toInt() >= 40
            && timer->property("running").toBool()
            && list->property("atYEnd").toBool()
            && rd->property("logAutoFollow").toBool();
    }, 5000);
    CHECK(70037, ready,
          qPrintable(QStringLiteral("initial active log state not ready: count=%1 timer=%2 atYEnd=%3 autoFollow=%4")
                         .arg(list ? list->property("count").toInt() : -1)
                         .arg(timer->property("running").toBool())
                         .arg(list ? list->property("atYEnd").toBool() : false)
                         .arg(rd->property("logAutoFollow").toBool())));

    // (a) Wait for periodic 1s refresh while at bottom -> new lines arrive and stay atYEnd.
    const int initial_count = list->property("count").toInt();
    CHECK(70038, wait_until([&] {
        return list->property("count").toInt() > initial_count;
    }, 4000), "AC-M7-700-2(a): activeLogRefreshTimer did not fetch new log lines");
    CHECK(70039, wait_until([&] {
        return list->property("atYEnd").toBool() && rd->property("logAutoFollow").toBool();
    }, 2000), "AC-M7-700-2(a): log list did not auto-scroll to end on new lines");

    // Verify timer stops when switching off the Log tab (Commands tab 2, Result tab 0) and resumes on tab 1.
    tab_bar->setProperty("currentIndex", 2);
    CHECK(70040, wait_until([&] { return !timer->property("running").toBool(); }, 1000),
          "AC-M7-700-2(a): timer must stop on Commands tab");
    tab_bar->setProperty("currentIndex", 0);
    CHECK(70041, wait_until([&] { return !timer->property("running").toBool(); }, 1000),
          "AC-M7-700-2(a): timer must stop on Result tab");
    tab_bar->setProperty("currentIndex", 1);
    CHECK(70042, wait_until([&] {
        return timer->property("running").toBool()
            && !rd->property("_updatingLogs").toBool()
            && list->property("atYEnd").toBool()
            && rd->property("logAutoFollow").toBool();
    }, 1000), "AC-M7-700-2(a): timer must resume on Log tab");

    // (b) Scroll up away from bottom -> auto-follow pauses; new lines do not jump to bottom.
    QMetaObject::invokeMethod(list, "positionViewAtBeginning");
    QCoreApplication::processEvents();
    CHECK(70043, wait_until([&] {
        return !list->property("atYEnd").toBool() && !rd->property("logAutoFollow").toBool();
    }, 2000), "AC-M7-700-2(b): scrolling up did not pause auto-follow");

    const int paused_count = list->property("count").toInt();
    CHECK(70044, wait_until([&] {
        return list->property("count").toInt() > paused_count
            && !rd->property("_updatingLogs").toBool();
    }, 4000), "AC-M7-700-2(b): timer did not refresh while paused");
    CHECK2(70045, !list->property("atYEnd").toBool(), !rd->property("logAutoFollow").toBool(),
           "AC-M7-700-2(b): view jumped back to bottom while auto-follow was paused");

    // (c) Scroll back to bottom -> auto-follow re-enables and tracks subsequent new lines.
    QMetaObject::invokeMethod(list, "positionViewAtEnd");
    QCoreApplication::processEvents();
    CHECK(70046, wait_until([&] {
        return list->property("atYEnd").toBool() && rd->property("logAutoFollow").toBool();
    }, 2000), "AC-M7-700-2(c): scrolling back to bottom did not re-enable auto-follow");

    const int resumed_count = list->property("count").toInt();
    CHECK(70047, wait_until([&] {
        return list->property("count").toInt() > resumed_count;
    }, 4000), "AC-M7-700-2(c): timer did not refresh after resuming auto-follow");
    CHECK(70048, wait_until([&] {
        return list->property("atYEnd").toBool() && rd->property("logAutoFollow").toBool();
    }, 2000), "AC-M7-700-2(c): log list did not auto-scroll after resuming auto-follow");

    if (!out_path.isEmpty()) {
        CHECK_RC(shot(w, out_path, 70049));
    }

    // Verify timer stops when window is hidden, page is hidden, or run finishes.
    w->setVisible(false);
    CHECK(70050, wait_until([&] { return !timer->property("running").toBool(); }, 1000),
          "AC-M7-700-2(a): timer must stop when rootWindow is hidden");
    w->setVisible(true);
    CHECK(70051, wait_until([&] { return timer->property("running").toBool(); }, 1000),
          "AC-M7-700-2(a): timer must resume when rootWindow is visible again");

    rd->setProperty("visible", false);
    CHECK(70052, wait_until([&] { return !timer->property("running").toBool(); }, 1000),
          "AC-M7-700-2(a): timer must stop when page is hidden");
    rd->setProperty("visible", true);
    CHECK(70053, wait_until([&] { return timer->property("running").toBool(); }, 1000),
          "AC-M7-700-2(a): timer must resume when page is visible again");

    const QString finish_marker = qEnvironmentVariable("KESTIC_SMOKE_FINISH_RUN");
    CHECK(70054, !finish_marker.isEmpty(), "KESTIC_SMOKE_FINISH_RUN not set");
    {
        QFile marker(finish_marker);
        CHECK(70055, marker.open(QIODevice::WriteOnly), "failed to write finish marker");
    }
    CHECK(70056, wait_until([&] {
        return !rd->property("isRunActive").toBool() && !timer->property("running").toBool();
    }, 3000), "AC-M7-700-2(a): timer must stop when run finishes");

    // Issue #732 (#700): completed run logs must not jump to bottom when filtering or switching tabs.
    QQuickItem* log_search = lookup(w, "runLogSearchField");
    CHECK(70057, log_search != nullptr, "runLogSearchField missing");
    log_search->setProperty("text", QStringLiteral("file-"));
    CHECK(70058, wait_until([&] {
        return !rd->property("_updatingLogs").toBool() && list->property("count").toInt() >= 40;
    }, 3000), "Issue #732: filtered completed run logs did not settle");
    QCoreApplication::processEvents();
    CHECK2(70059, list->property("atYBeginning").toBool(), !list->property("atYEnd").toBool(),
           "Issue #732: completed run log jumped to bottom after filtering");

    tab_bar->setProperty("currentIndex", 0);
    QCoreApplication::processEvents();
    tab_bar->setProperty("currentIndex", 1);
    CHECK(70060, wait_until([&] { return !rd->property("_updatingLogs").toBool(); }, 1000),
          "Issue #732: completed run Log tab did not settle");
    CHECK2(70061, list->property("atYBeginning").toBool(), !list->property("atYEnd").toBool(),
           "Issue #732: completed run log jumped to bottom on Log tab reopen");

    return 0;
}

} // namespace

void run_m7_700_history_maintenance_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang)
{
    if (int rc = history_maintenance_checks(w, backend, out_path, lang); rc != 0) {
        smoke_fail("M7-700", rc, QStringLiteral("history maintenance chip check failed"));
        return;
    }
    smoke_finish("M7-700", warnings.get());
}

void run_m7_700_active_log_autofollow_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang)
{
    if (int rc = active_log_autofollow_checks(w, backend, out_path, lang); rc != 0) {
        smoke_fail("M7-700", rc, QStringLiteral("active log autofollow check failed"));
        return;
    }
    smoke_finish("M7-700", warnings.get());
}

} // namespace kestic::smoke
