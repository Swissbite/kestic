// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Issue #573 smoke scene: Show All Snapshots in BackupDetailPage switches directly to the
// Restore tab with the matching backup selected and RestoreSnapshotsPage active and focused
// (without double-loading the first backup), preserves full actions including Delete…, enforces
// guardDirtyNavigation, works in narrow mode, and keeps error/help actions intact.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include <QQuickItem>

namespace kestic::smoke {

namespace {

bool focus_inside(QQuickWindow* w, QQuickItem* container) {
    QQuickItem* f = w->activeFocusItem();
    return container != nullptr && f != nullptr && (f == container || container->isAncestorOf(f));
}

int unify_snapshots_checks(QQuickWindow* w, QObject* backend, const QString& out_path) {
    const QString beta = qEnvironmentVariable("KESTIC_SMOKE_BETA_ID");
    const QString broken = qEnvironmentVariable("KESTIC_SMOKE_BROKEN_ID");
    CHECK2(19101, !beta.isEmpty(), !broken.isEmpty(), "KESTIC_SMOKE_BETA_ID / BROKEN_ID missing");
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

    CHECK_RC(shot(w, out_path, 19111));

    // In narrow mode, RestoreSnapshotsPage sits at depth 2 and Esc pops back to RestorePage.
    if (w->property("narrowMode").toBool()) {
        auto* stack = w->property("pageStack").value<QObject*>();
        CHECK(19112, stack != nullptr && stack->property("depth").toInt() == 2,
              "narrow mode pageStack depth should be 2 on RestoreSnapshotsPage");
        send_key(w, Qt::Key_Escape);
        CHECK(19113, wait_until([&] {
            finish_incubation(w);
            return stack->property("depth").toInt() == 1 && !pages_moving(w);
        }, 3000), "Esc in narrow mode did not pop RestoreSnapshotsPage back to RestorePage");
    }

    // 2. guardDirtyNavigation blocks switching to Restore when an editor on Backups is dirty.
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

    // Discarding proceeds directly to RestoreSnapshotsPage for Beta.
    QMetaObject::invokeMethod(w, "openRestoreSnapshots", Q_ARG(QVariant, beta));
    CHECK(19122, wait_until([&] { return is_open(guard_dlg); }, 2000),
          "unsavedTabSwitchDialog did not reopen");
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

    // 3. Mouse click on showSnapshotsButton for a broken backup shows error + Help action.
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
            && help != nullptr && help->property("visible").toBool();
    }, 10000), "Broken backup did not show restoreSnapshotsError and restoreSnapshotsHelpAction");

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

} // namespace kestic::smoke
