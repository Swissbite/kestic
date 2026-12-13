// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Issue #573 smoke scene: Show All Snapshots in BackupDetailPage switches directly to the
// Restore tab with the matching backup selected and RestoreSnapshotsPage active and focused
// (without double-loading the first backup), keeps backupData/Delete… fresh across switches
// after modelsUpdated, enforces V-06 PlainText/LiteralMessage escaping and readable search bar
// width, enforces guardDirtyNavigation (Cancel, Save, Discard), works in narrow mode, and keeps
// error/help actions intact.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include <QAccessible>
#include <QAccessibleInterface>
#include <QFile>
#include <QQuickItem>

namespace kestic::smoke {

namespace {

bool focus_inside(QQuickWindow* w, QQuickItem* container) {
    QQuickItem* f = w->activeFocusItem();
    return container != nullptr && f != nullptr && (f == container || container->isAncestorOf(f));
}

int unify_snapshots_checks(QQuickWindow* w, QObject* backend, const QString& out_path) {
    const QString beta = qEnvironmentVariable("KESTIC_SMOKE_BETA_ID");
    const QString ro = qEnvironmentVariable("KESTIC_SMOKE_RO_ID");
    const QString broken = qEnvironmentVariable("KESTIC_SMOKE_BROKEN_ID");
    CHECK(19101, !beta.isEmpty() && !ro.isEmpty() && !broken.isEmpty(),
          "KESTIC_SMOKE_BETA_ID / RO_ID / BROKEN_ID missing");
    CHECK(19102, wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 10000),
          "backupsModel did not load");

    // 1. Open BackupDetailPage for the second backup (Beta) and press Return on showSnapshotsButton.
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, beta));
    CHECK(19103, wait_until([&] {
        finish_incubation(w);
        QQuickItem* detail = lookup(w, "backupDetailPage");
        return detail && detail->isVisible() && detail->property("backupId").toString() == beta
            && !pages_moving(w);
    }, 5000), "BackupDetailPage did not open for Beta");

    QQuickItem* show_btn = tab_to(w, "showSnapshotsButton", 30);
    CHECK(19104, show_btn != nullptr, "Could not Tab to showSnapshotsButton");
    CHECK(19105, finish_incubation(w), "incubation did not finish before Return on showSnapshotsButton");
    send_key(w, Qt::Key_Return);

    QQuickItem* snaps_page = nullptr;
    CHECK(19106, wait_until([&] {
        finish_incubation(w);
        snaps_page = lookup(w, "restoreSnapshotsPage");
        return w->property("activeTab").toInt() == 4
            && snaps_page != nullptr && snaps_page->isVisible()
            && snaps_page->property("backupId").toString() == beta
            && !backend->property("restore_snapshots_loading").toBool()
            && backend->property("restore_snapshots_backup_id").toString() == beta
            && m3::count_visible(w, "restoreSnapshotListItem") >= 1
            && !pages_moving(w);
    }, 10000), "Return on showSnapshotsButton did not open RestoreSnapshotsPage for Beta");

    QQuickItem* restore_page = lookup(w, "restorePage");
    CHECK(19107, restore_page != nullptr && restore_page->property("selectedBackupId").toString() == beta,
          "RestorePage did not select Beta");
    CHECK(19108, wait_until([&] { return focus_inside(w, snaps_page); }, 3000),
          "Keyboard focus did not land inside RestoreSnapshotsPage");

    QObject* del_act = lookup<QObject>(w, "restoreDeleteSnapshotsAction");
    CHECK(19109, del_act != nullptr && del_act->property("enabled").toBool(),
          "restoreDeleteSnapshotsAction missing or disabled on RestoreSnapshotsPage");
    QObject* cmd_act = lookup<QObject>(w, "restoreSnapshotsShowCommandAction");
    CHECK(19110, cmd_act != nullptr && cmd_act->property("enabled").toBool(),
          "restoreSnapshotsShowCommandAction missing or disabled");

    // UI review check: search field stays readable (never crushed to 'Da...') and never overlaps
    // the action buttons beside it in wide mode.
    QQuickItem* search_field = lookup(w, "snapshotSearchField");
    CHECK(19128, search_field != nullptr && search_field->width() >= 200.0,
          "snapshotSearchField was crushed below readable width");
    if (!w->property("narrowMode").toBool()) {
        QQuickItem* header = snaps_page->property("header").value<QQuickItem*>();
        QQuickItem* toolbar = header ? header->findChild<QQuickItem*>(QStringLiteral("pageActionsToolBar")) : nullptr;
        CHECK(19143, toolbar != nullptr, "pageActionsToolBar missing in RestoreSnapshotsPage header");
        const QRectF search_rect = search_field->mapRectToScene(
            QRectF(0, 0, search_field->width(), search_field->height()));
        const QRectF bar_rect = toolbar->mapRectToScene(
            QRectF(0, 0, toolbar->width(), toolbar->height()));
        QList<QQuickItem*> bar_items;
        collect_visual_descendants(toolbar, bar_items);
        for (QQuickItem* it : std::as_const(bar_items)) {
            if (!it->isVisible() || it->width() <= 0 || it->height() <= 0 || !it->inherits("QQuickAbstractButton")) {
                continue;
            }
            const QRectF btn_rect = it->mapRectToScene(QRectF(0, 0, it->width(), it->height()));
            CHECK(19144, search_rect.right() <= btn_rect.left() + 0.5,
                  qPrintable(QStringLiteral("snapshotSearchField (%1..%2) overlaps header button (%3..%4), toolbar=(%5..%6)")
                      .arg(search_rect.left()).arg(search_rect.right())
                      .arg(btn_rect.left()).arg(btn_rect.right())
                      .arg(bar_rect.left()).arg(bar_rect.right())));
        }
    }

    // V-06: data-driven labels on breadcrumb, RestorePage, and RestoreSnapshotsPage use PlainText.
    QQuickItem* crumb_lbl = lookup(w, "breadcrumbCurrentLabel");
    CHECK(19129, crumb_lbl != nullptr && crumb_lbl->property("textFormat").toInt() == Qt::PlainText,
          "breadcrumbCurrentLabel missing Text.PlainText");
    QQuickItem* snap_sub = lookup(w, "restoreSnapshotSubtitle");
    CHECK(19130, snap_sub != nullptr && snap_sub->property("textFormat").toInt() == Qt::PlainText,
          "restoreSnapshotSubtitle missing Text.PlainText");
    if (!w->property("narrowMode").toBool()) {
        QQuickItem* backup_title = lookup(w, "restoreBackupTitle");
        QQuickItem* backup_sub = lookup(w, "restoreBackupSubtitle");
        CHECK(19131, backup_title != nullptr && backup_title->property("textFormat").toInt() == Qt::PlainText
            && backup_sub != nullptr && backup_sub->property("textFormat").toInt() == Qt::PlainText,
            "RestorePage backup title/subtitle missing Text.PlainText");
    }

    CHECK_RC(shot(w, out_path, 19111));

    // 2. Refresh models (fires onModelsUpdated), then switch in-tab to a read-only backup and back.
    //    `backupData` must stay bound to `backupId` so Delete... disables on read-only and re-enables on Beta.
    QMetaObject::invokeMethod(backend, "modelsUpdated");
    QCoreApplication::processEvents();
    QMetaObject::invokeMethod(w, "openRestoreSnapshots", Q_ARG(QVariant, ro));
    CHECK(19132, wait_until([&] {
        finish_incubation(w);
        QQuickItem* p = lookup(w, "restoreSnapshotsPage");
        return p != nullptr && p->property("backupId").toString() == ro
            && !backend->property("restore_snapshots_loading").toBool()
            && backend->property("restore_snapshots_backup_id").toString() == ro
            && m3::count_visible(w, "restoreSnapshotListItem") >= 1;
    }, 10000), "Switching to ReadOnly backup on Restore tab did not load its snapshots");
    CHECK(19133, !del_act->property("enabled").toBool(),
          "restoreDeleteSnapshotsAction stayed enabled on a read-only backup after modelsUpdated");

    QMetaObject::invokeMethod(w, "openRestoreSnapshots", Q_ARG(QVariant, beta));
    CHECK(19134, wait_until([&] {
        finish_incubation(w);
        QQuickItem* p = lookup(w, "restoreSnapshotsPage");
        return p != nullptr && p->property("backupId").toString() == beta
            && !backend->property("restore_snapshots_loading").toBool()
            && backend->property("restore_snapshots_backup_id").toString() == beta
            && del_act->property("enabled").toBool();
    }, 10000), "Switching back to writable Beta did not re-enable restoreDeleteSnapshotsAction");

    // 3. In narrow mode, Esc pops back to RestorePage and re-opening focuses RestoreSnapshotsPage.
    if (w->property("narrowMode").toBool()) {
        auto* stack = w->property("pageStack").value<QObject*>();
        CHECK(19112, stack != nullptr && stack->property("depth").toInt() == 2,
              "narrow mode pageStack depth should be 2 on RestoreSnapshotsPage");
        send_key(w, Qt::Key_Escape);
        CHECK(19113, wait_until([&] {
            finish_incubation(w);
            return stack->property("depth").toInt() == 1 && !pages_moving(w);
        }, 3000), "Esc in narrow mode did not pop RestoreSnapshotsPage back to RestorePage");
        QMetaObject::invokeMethod(w, "openRestoreSnapshots", Q_ARG(QVariant, beta));
        CHECK(19135, wait_until([&] {
            finish_incubation(w);
            QQuickItem* p = lookup(w, "restoreSnapshotsPage");
            return stack->property("depth").toInt() == 2 && p != nullptr && p->isVisible()
                && focus_inside(w, p) && !pages_moving(w);
        }, 3000), "Re-opening RestoreSnapshotsPage in narrow mode did not focus it");
    }

    // 4. guardDirtyNavigation blocks switching to Restore when an editor on Backups is dirty
    //    (Cancel keeps editor, Save persists & switches, Discard drops & switches).
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, beta));
    CHECK(19114, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "backupDetailPage") != nullptr && w->property("activeTab").toInt() == 1
            && !pages_moving(w);
    }, 5000), "BackupDetailPage did not reopen before dirty-guard check");
    QMetaObject::invokeMethod(w, "openBackupExcludesPage", Q_ARG(QVariant, beta));
    QQuickItem* excl_page = nullptr;
    CHECK(19115, wait_until([&] {
        finish_incubation(w);
        excl_page = lookup(w, "backupExcludesEditPage");
        return excl_page != nullptr && excl_page->isVisible() && !pages_moving(w);
    }, 5000), "BackupExcludesEditPage did not open");
    QQuickItem* cache_cb = tab_to(w, "excludeCachesCheckbox", 25);
    CHECK(19116, cache_cb != nullptr, "excludeCachesCheckbox not reachable via Tab");
    send_key(w, Qt::Key_Return);
    CHECK(19117, wait_until([&] { return excl_page->property("dirty").toBool(); }, 2000),
          "BackupExcludesEditPage did not become dirty");

    QMetaObject::invokeMethod(w, "openRestoreSnapshots", Q_ARG(QVariant, beta));
    QObject* guard_dlg = lookup<QObject>(w, "unsavedTabSwitchDialog");
    CHECK(19118, wait_until([&] { return is_open(guard_dlg); }, 2000),
          "guardDirtyNavigation did not open unsavedTabSwitchDialog");
    CHECK(19119, w->property("activeTab").toInt() == 1,
          "activeTab left Backups despite dirty editor");

    // Cancelling with Esc keeps the user on the dirty editor.
    send_key(w, Qt::Key_Escape);
    CHECK(19120, wait_until([&] { return is_closed(guard_dlg); }, 2000),
          "Esc did not close unsavedTabSwitchDialog");
    CHECK(19121, w->property("activeTab").toInt() == 1 && lookup(w, "backupExcludesEditPage") != nullptr,
          "Cancel did not stay on dirty BackupExcludesEditPage");

    // Saving proceeds directly to RestoreSnapshotsPage for Beta.
    QMetaObject::invokeMethod(w, "openRestoreSnapshots", Q_ARG(QVariant, beta));
    CHECK(19136, wait_until([&] { return is_open(guard_dlg); }, 2000),
          "unsavedTabSwitchDialog did not reopen for Save");
    QObject* save_act = guard_dlg->findChild<QObject*>(QStringLiteral("unsavedSaveAction"));
    CHECK(19137, save_act != nullptr && QMetaObject::invokeMethod(save_act, "trigger"),
          "unsavedSaveAction missing or trigger failed");
    CHECK(19138, wait_until([&] {
        finish_incubation(w);
        QQuickItem* p = lookup(w, "restoreSnapshotsPage");
        return w->property("activeTab").toInt() == 4
            && p != nullptr && p->isVisible() && p->property("backupId").toString() == beta
            && !pages_moving(w);
    }, 5000), "Saving dirty editor did not open RestoreSnapshotsPage for Beta");

    // Make editor dirty again and verify Discard also proceeds to RestoreSnapshotsPage.
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, beta));
    CHECK(19139, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "backupDetailPage") != nullptr && w->property("activeTab").toInt() == 1
            && !pages_moving(w);
    }, 5000), "BackupDetailPage did not reopen before Discard check");
    QMetaObject::invokeMethod(w, "openBackupExcludesPage", Q_ARG(QVariant, beta));
    CHECK(19140, wait_until([&] {
        finish_incubation(w);
        excl_page = lookup(w, "backupExcludesEditPage");
        return excl_page != nullptr && excl_page->isVisible() && !pages_moving(w);
    }, 5000), "BackupExcludesEditPage did not reopen for Discard check");
    cache_cb = tab_to(w, "excludeCachesCheckbox", 25);
    CHECK(19141, cache_cb != nullptr, "excludeCachesCheckbox not reachable for Discard check");
    send_key(w, Qt::Key_Return);
    CHECK(19142, wait_until([&] { return excl_page->property("dirty").toBool(); }, 2000),
          "BackupExcludesEditPage did not become dirty for Discard check");
    QMetaObject::invokeMethod(w, "openRestoreSnapshots", Q_ARG(QVariant, beta));
    CHECK(19122, wait_until([&] { return is_open(guard_dlg); }, 2000),
          "unsavedTabSwitchDialog did not reopen for Discard");
    QObject* discard_act = guard_dlg->findChild<QObject*>(QStringLiteral("unsavedDiscardAction"));
    CHECK(19123, discard_act != nullptr && QMetaObject::invokeMethod(discard_act, "trigger"),
          "unsavedDiscardAction missing or trigger failed");
    CHECK(19124, wait_until([&] {
        finish_incubation(w);
        QQuickItem* p = lookup(w, "restoreSnapshotsPage");
        return w->property("activeTab").toInt() == 4
            && p != nullptr && p->isVisible() && p->property("backupId").toString() == beta
            && !pages_moving(w);
    }, 5000), "Discarding dirty editor did not open RestoreSnapshotsPage for Beta");

    // 5. Mouse click on showSnapshotsButton for a broken backup shows LiteralMessage error + Help action.
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, broken));
    CHECK(19125, wait_until([&] {
        finish_incubation(w);
        QQuickItem* detail = lookup(w, "backupDetailPage");
        return detail != nullptr && detail->isVisible()
            && detail->property("backupId").toString() == broken && !pages_moving(w);
    }, 5000), "BackupDetailPage did not open for Broken backup");
    QQuickItem* click_btn = tab_to(w, "showSnapshotsButton", 30);
    CHECK(19126, click_btn != nullptr && click_ui_item(w, click_btn, "showSnapshotsButton"),
          "Clicking showSnapshotsButton failed");
    CHECK(19127, wait_until([&] {
        finish_incubation(w);
        QQuickItem* p = lookup(w, "restoreSnapshotsPage");
        QQuickItem* err = lookup(w, "restoreSnapshotsError");
        QObject* help = lookup<QObject>(w, "restoreSnapshotsHelpAction");
        return w->property("activeTab").toInt() == 4
            && p != nullptr && p->isVisible() && p->property("backupId").toString() == broken
            && !backend->property("restore_snapshots_loading").toBool()
            && err != nullptr && err->isVisible()
            && !err->property("plainText").toString().isEmpty()
            && err->property("text").toString().startsWith(QStringLiteral("<span>"))
            && help != nullptr && help->property("visible").toBool();
    }, 10000), "Broken backup did not show LiteralMessage restoreSnapshotsError and restoreSnapshotsHelpAction");

    return 0;
}

int view_last_run_checks(QQuickWindow* w, QObject* backend, const QString& out_path, const QString& lang) {
    const QString alpha = qEnvironmentVariable("KESTIC_SMOKE_ALPHA_ID");
    const QString alpha_run = qEnvironmentVariable("KESTIC_SMOKE_ALPHA_RUN_ID");
    const QString active_run = qEnvironmentVariable("KESTIC_SMOKE_ACTIVE_RUN_ID");
    const QString never = qEnvironmentVariable("KESTIC_SMOKE_NEVER_ID");
    const QString hold_marker = qEnvironmentVariable("KESTIC_SMOKE_HOLD_MARKER");
    CHECK(19201,
          !alpha.isEmpty() && !alpha_run.isEmpty() && !active_run.isEmpty()
              && active_run != alpha_run && !never.isEmpty() && !hold_marker.isEmpty(),
          "KESTIC_SMOKE_* environment variables missing or active_run == alpha_run");
    CHECK(19202, wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 10000),
          "backupsModel did not load");

    // AC-3: backup that has never run hides viewLastRunRow cleanly.
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, never));
    CHECK(19203, wait_until([&] {
        finish_incubation(w);
        QQuickItem* detail = lookup(w, "backupDetailPage");
        return detail && detail->isVisible() && detail->property("backupId").toString() == never
            && !pages_moving(w);
    }, 5000), "BackupDetailPage did not open for NeverRun");
    QQuickItem* never_row = lookup(w, "viewLastRunRow");
    CHECK(19204, never_row != nullptr && !never_row->isVisible(),
          "viewLastRunRow must be hidden when backup has never run");

    // AC-1 & AC-2: while Alpha has an active run AND a prior completed run, viewLastRunRow is
    // visible, accessible, placed below the status block and before Snapshots, and Return opens
    // RunDetailPage for active_run (not alpha_run).
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, alpha));
    CHECK(19205, wait_until([&] {
        finish_incubation(w);
        QQuickItem* detail = lookup(w, "backupDetailPage");
        return detail && detail->isVisible() && detail->property("backupId").toString() == alpha
            && !pages_moving(w);
    }, 5000), "BackupDetailPage did not open for Alpha");

    QQuickItem* view_row = tab_to(w, "viewLastRunRow", 30);
    CHECK(19206, view_row != nullptr && view_row->isVisible(),
          "Could not Tab to visible viewLastRunRow");
    const QString expected_label = (lang == QLatin1String("de"))
        ? QStringLiteral("Letzten Lauf anzeigen")
        : QStringLiteral("View last run");
    CHECK(19207, view_row->property("labelText").toString() == expected_label,
          qPrintable(QStringLiteral("Unexpected viewLastRunRow label: %1")
              .arg(view_row->property("labelText").toString())));
    QAccessibleInterface* iface = QAccessible::queryAccessibleInterface(view_row);
    CHECK(19214, iface != nullptr && iface->text(QAccessible::Name) == expected_label
              && !iface->text(QAccessible::Description).isEmpty(),
          "viewLastRunRow missing Accessible.name or Accessible.description (NFR-09)");

    QQuickItem* status_line = lookup(w, "backupDetailStatusLine");
    QQuickItem* snaps_btn = lookup(w, "showSnapshotsButton");
    CHECK(19215, status_line != nullptr && snaps_btn != nullptr,
          "backupDetailStatusLine or showSnapshotsButton missing");
    const QRectF status_rect = status_line->mapRectToScene(QRectF(0, 0, status_line->width(), status_line->height()));
    const QRectF row_rect = view_row->mapRectToScene(QRectF(0, 0, view_row->width(), view_row->height()));
    const QRectF snaps_rect = snaps_btn->mapRectToScene(QRectF(0, 0, snaps_btn->width(), snaps_btn->height()));
    CHECK(19216, row_rect.top() >= status_rect.bottom() - 0.5 && row_rect.bottom() <= snaps_rect.top() + 0.5,
          "viewLastRunRow is not positioned between status block and Snapshots");

    // Return opens RunDetailPage on active_run while it is still running.
    send_key(w, Qt::Key_Return);
    CHECK(19210, wait_until([&] {
        finish_incubation(w);
        QQuickItem* rd = lookup(w, "runDetailPage");
        QQuickItem* tab_bar = lookup(w, "runDetailTabBar");
        return w->property("activeTab").toInt() == 3
            && rd != nullptr && rd->isVisible()
            && rd->property("runId").toString() == active_run
            && backend->property("selected_run_id").toString() == active_run
            && tab_bar != nullptr && tab_bar->property("currentIndex").toInt() == 0
            && !pages_moving(w);
    }, 5000), "Return on viewLastRunRow did not open RunDetailPage for active_run on Result tab");

    // Release the held backup and verify RunDetailPage refreshes live to the finished Ok state.
    QFile::remove(hold_marker);
    CHECK(19217, wait_until([&] {
        return backend->property("selected_run_status_icon").toString() == QLatin1String("state-ok");
    }, 15000), "RunDetailPage did not refresh from Running to finished Ok state");

    // Reopen Alpha (now idle with lastRunId == active_run), capture screenshot, and verify click.
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, alpha));
    CHECK(19211, wait_until([&] {
        finish_incubation(w);
        QQuickItem* detail = lookup(w, "backupDetailPage");
        return detail != nullptr && detail->isVisible()
            && detail->property("backupId").toString() == alpha && !pages_moving(w);
    }, 5000), "BackupDetailPage did not reopen for click test");
    QQuickItem* click_row = tab_to(w, "viewLastRunRow", 30);
    CHECK(19218, click_row != nullptr && click_row->isVisible(),
          "viewLastRunRow not visible after run completed");
    CHECK(19208, finish_incubation(w), "incubation did not finish before BackupDetailPage shot");
    CHECK_RC(shot(w, out_path, 19209));
    CHECK(19212, click_ui_item(w, click_row, "viewLastRunRow"),
          "Clicking viewLastRunRow failed");
    CHECK(19213, wait_until([&] {
        finish_incubation(w);
        QQuickItem* rd = lookup(w, "runDetailPage");
        QQuickItem* tab_bar = lookup(w, "runDetailTabBar");
        return w->property("activeTab").toInt() == 3
            && rd != nullptr && rd->isVisible()
            && rd->property("runId").toString() == active_run
            && backend->property("selected_run_id").toString() == active_run
            && tab_bar != nullptr && tab_bar->property("currentIndex").toInt() == 0
            && !pages_moving(w);
    }, 5000), "Click on viewLastRunRow did not open RunDetailPage on Result tab");

    return 0;
}

} // namespace

void run_m7_s573_unify_snapshots_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString&)
{
    if (const int rc = unify_snapshots_checks(w, backend, out_path)) {
        smoke_fail("M7", rc, QStringLiteral("Issue #573 smoke failed with code %1, see stderr").arg(rc));
        return;
    }
    smoke_finish("M7", warnings.get());
}

void run_m8_s556_view_last_run_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang)
{
    if (const int rc = view_last_run_checks(w, backend, out_path, lang)) {
        smoke_fail("M8", rc, QStringLiteral("Issue #556 smoke failed with code %1, see stderr").arg(rc));
        return;
    }
    smoke_finish("M8", warnings.get());
}

} // namespace kestic::smoke
