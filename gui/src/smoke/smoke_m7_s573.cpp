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
#include <QCoreApplication>
#include <QFile>
#include <QPointer>
#include <QQmlListReference>
#include <QQuickItem>
#include <algorithm>
#include <cmath>
#include <functional>
#include <memory>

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

int restore_placeholder_checks(QQuickWindow* w, QObject* backend, const QString& lang, const QString& out_path) {
    CHECK(19301, wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 10000),
          "backupsModel did not load");
    QObject* tab = lookup<QObject>(w, "restoreTabAction");
    CHECK(19302, tab != nullptr, "restoreTabAction missing");
    trigger(tab);
    QQuickItem* restore_page = nullptr;
    CHECK(19303, wait_until([&] {
        finish_incubation(w);
        restore_page = lookup(w, "restorePage");
        return w->property("activeTab").toInt() == 4 && restore_page != nullptr && restore_page->isVisible()
            && !pages_moving(w);
    }, 5000), "Restore tab did not open");

    CHECK(19304, restore_page->property("selectedBackupId").toString().isEmpty(),
          "AC (a): backup must not be preselected when >= 2 backups exist");
    CHECK(19305, !backend->property("restore_overview_loading").toBool()
        && !backend->property("restore_snapshots_loading").toBool(),
          "AC (a): opening Restore tab must not start snapshot loading");

    QAbstractItemModel* backups = model_named(w, "restoreBackupsModel");
    CHECK(19306, backups != nullptr && backups->rowCount() >= 2, "expected >= 2 backups");
    for (int r = 0; r < backups->rowCount(); ++r) {
        CHECK(19307, !role_value(backups, r, "subtitle").toString().isEmpty()
            && !role_value(backups, r, "subtitle").toString().contains(QLatin1String("Loading"))
            && !role_value(backups, r, "subtitle").toString().contains(QLatin1String("Laden")),
              "Backup row subtitle must show destination name, not Loading");
    }
    QAbstractItemModel* groups = model_named(w, "restoreGroupsModel");
    CHECK(19308, groups != nullptr && groups->rowCount() == 1
        && role_value(groups, 0, "group").toString() == QLatin1String("check_overview"),
          "Other snapshots must show clickable check_overview row before load");

    auto* stack = w->property("pageStack").value<QObject*>();
    CHECK(19309, stack != nullptr, "pageStack missing");
    const bool narrow = w->property("narrowMode").toBool();
    if (!narrow) {
        QQuickItem* placeholder = lookup(w, "restorePlaceholderPage");
        QQuickItem* msg = lookup(w, "restorePlaceholderMessage");
        QQuickItem* crumb = lookup(w, "breadcrumbToolBar");
        QObject* refresh = lookup<QObject>(w, "restoreRefreshAction");
        CHECK(19310, stack->property("depth").toInt() == 2 && placeholder != nullptr && placeholder->isVisible(),
              "AC (a): restorePlaceholderPage must be at depth 1 in wide mode");
        CHECK(19311, msg != nullptr
            && msg->property("text").toString() == m3::loc(lang, "Select a backup", "Backup auswählen")
            && msg->property("explanation").toString() == m3::loc(lang,
                "Choose a backup on the left to browse its snapshots.",
                "Wählen Sie links ein Backup aus, um seine Snapshots anzuzeigen."),
              "AC (a): placeholder copy mismatch");
        CHECK(19312, crumb != nullptr && !crumb->isVisible(),
              "AC (a): breadcrumbToolBar must be suppressed on restorePlaceholderPage");
        CHECK(19313, refresh != nullptr && refresh->property("visible").toBool(),
              "AC (a): restoreRefreshAction must stay visible beside restorePlaceholderPage");
        CHECK_RC(shot(w, out_path, 19314));

        // Resizing into narrowMode pops restorePlaceholderPage automatically.
        w->setWidth(400);
        CHECK(19315, wait_until([&] {
            finish_incubation(w);
            return w->property("narrowMode").toBool() && stack->property("depth").toInt() == 1
                && lookup(w, "restorePlaceholderPage") == nullptr;
        }, 3000), "Resizing to narrowMode must pop restorePlaceholderPage");
        w->setWidth(1000);
        CHECK(19316, wait_until([&] {
            finish_incubation(w);
            return !w->property("narrowMode").toBool() && stack->property("depth").toInt() == 2
                && lookup(w, "restorePlaceholderPage") != nullptr;
        }, 3000), "Resizing back to wide mode must restore restorePlaceholderPage");
    } else {
        CHECK(19317, stack->property("depth").toInt() == 1 && lookup(w, "restorePlaceholderPage") == nullptr,
              "Narrow mode must not push restorePlaceholderPage");
        CHECK_RC(shot(w, out_path, 19318));
    }

    // NFR-09: Tab reaches both the backup list and the check_overview row.
    CHECK(19319, tab_to(w, "restoreBackupListItem", 30) != nullptr,
          "NFR-09: Tab did not reach restoreBackupListItem");
    CHECK(19320, tab_to(w, "restoreGroupListItem", 30) != nullptr,
          "NFR-09: Tab did not reach check_overview restoreGroupListItem");
    return 0;
}

int check_overview_and_select_checks(QQuickWindow* w, QObject* backend, const QString& lang, const QString& out_path) {
    CHECK(19250, wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 10000),
          "backupsModel did not load");
    QObject* tab = lookup<QObject>(w, "restoreTabAction");
    CHECK(19251, tab != nullptr, "restoreTabAction missing");
    trigger(tab);
    QQuickItem* restore_page = nullptr;
    CHECK(19252, wait_until([&] {
        finish_incubation(w);
        restore_page = lookup(w, "restorePage");
        return w->property("activeTab").toInt() == 4 && restore_page != nullptr && restore_page->isVisible()
            && !pages_moving(w);
    }, 5000), "Restore tab did not open");

    // 1. Activate check_overview via Return when 0 other snapshots exist: overview loads,
    //    subtitles update to snapshot counts, and keyboard focus stays inside restorePage.
    QQuickItem* check_row = tab_to(w, "restoreGroupListItem", 30);
    CHECK(19253, check_row != nullptr, "Tab did not reach check_overview row");
    send_key(w, Qt::Key_Return);
    CHECK(19254, wait_until([&] {
        finish_incubation(w);
        QAbstractItemModel* backups = model_named(w, "restoreBackupsModel");
        QAbstractItemModel* groups = model_named(w, "restoreGroupsModel");
        return !backend->property("restore_overview_loading").toBool()
            && backups != nullptr && backups->rowCount() >= 2
            && role_value(backups, 0, "subtitle").toString() == m3::loc(lang, "0 snapshots", "0 Snapshots")
            && groups != nullptr && groups->rowCount() == 0;
    }, 20000), "check_overview did not update subtitles and hide empty Other snapshots");
    CHECK(19255, wait_until([&] { return focus_inside(w, restore_page); }, 2000),
          "NFR-09: focus dropped out of restorePage when Other snapshots became empty");

    // 1b. Trigger Refresh via keyboard (Tab to header Refresh button, Return): focus stays inside restorePage.
    QQuickItem* refresh_btn = tab_to_text(w, m3::loc(lang, "Refresh", "Aktualisieren").toUtf8().constData(), 30);
    CHECK(19259, refresh_btn != nullptr, "Tab did not reach Refresh button");
    send_key(w, Qt::Key_Return);
    CHECK(19260, wait_until([&] {
        finish_incubation(w);
        return !backend->property("restore_overview_loading").toBool();
    }, 20000), "Refresh did not finish");
    CHECK(19263, wait_until([&] { return focus_inside(w, restore_page); }, 2000),
          "NFR-09: focus dropped out of restorePage after keyboard Refresh");

    // 2. Activate the first backup via Return (both wide and narrow mode): opens RestoreSnapshotsPage.
    QQuickItem* backup_row = tab_to(w, "restoreBackupListItem", 30);
    CHECK(19256, backup_row != nullptr, "Tab did not reach restoreBackupListItem");
    send_key(w, Qt::Key_Return);
    CHECK(19257, wait_until([&] {
        finish_incubation(w);
        QQuickItem* p = lookup(w, "restoreSnapshotsPage");
        return p != nullptr && p->isVisible() && !backend->property("restore_snapshots_loading").toBool()
            && !pages_moving(w);
    }, 10000), "AC (b): Return on backup row did not open RestoreSnapshotsPage");
    CHECK_RC(shot(w, out_path, 19258));
    return 0;
}

int select_one_backup_without_overview_checks(QQuickWindow* w, QObject* backend, const QString& out_path) {
    CHECK(19264, wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 10000),
          "backupsModel did not load");
    QObject* tab = lookup<QObject>(w, "restoreTabAction");
    CHECK(19265, tab != nullptr, "restoreTabAction missing");
    trigger(tab);
    CHECK(19266, wait_until([&] {
        finish_incubation(w);
        QQuickItem* rp = lookup(w, "restorePage");
        return w->property("activeTab").toInt() == 4 && rp != nullptr && rp->isVisible()
            && !pages_moving(w);
    }, 5000), "Restore tab did not open");

    QQuickItem* backup_row = tab_to(w, "restoreBackupListItem", 30);
    CHECK(19267, backup_row != nullptr, "Tab did not reach restoreBackupListItem");
    send_key(w, Qt::Key_Return);
    CHECK(19268, wait_until([&] {
        finish_incubation(w);
        QQuickItem* p = lookup(w, "restoreSnapshotsPage");
        return p != nullptr && p->isVisible() && !backend->property("restore_snapshots_loading").toBool()
            && !pages_moving(w);
    }, 10000), "Return on Alpha did not open RestoreSnapshotsPage");
    CHECK(19269, !backend->property("restore_overview_loading").toBool(),
          "Selecting Alpha must not start loadRestoreOverview");
    QAbstractItemModel* groups = model_named(w, "restoreGroupsModel");
    CHECK(19270, groups != nullptr && groups->rowCount() == 1
        && role_value(groups, 0, "group").toString() == QLatin1String("check_overview"),
          "Other snapshots must stay on check_overview when selecting a single backup");
    QAbstractItemModel* backups = model_named(w, "restoreBackupsModel");
    CHECK(19271, backups != nullptr && backups->rowCount() >= 2
        && role_value(backups, 1, "subtitle").toString() == QLatin1String("Dest Beta"),
          "Beta subtitle must stay its destination name when selecting Alpha");
    CHECK_RC(shot(w, out_path, 19272));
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

void run_m7_s579_restore_placeholder_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang)
{
    if (const int rc = restore_placeholder_checks(w, backend, lang, out_path)) {
        smoke_fail("M7", rc, QStringLiteral("Issue #579 smoke failed with code %1, see stderr").arg(rc));
        return;
    }
    smoke_finish("M7", warnings.get());
}

void run_m7_s579_check_overview_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang)
{
    if (const int rc = check_overview_and_select_checks(w, backend, lang, out_path)) {
        smoke_fail("M7", rc, QStringLiteral("Issue #579 check_overview smoke failed with code %1, see stderr").arg(rc));
        return;
    }
    smoke_finish("M7", warnings.get());
}

void run_m7_s579_select_one_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString&)
{
    if (const int rc = select_one_backup_without_overview_checks(w, backend, out_path)) {
        smoke_fail("M7", rc, QStringLiteral("Issue #579 select_one smoke failed with code %1, see stderr").arg(rc));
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

static int unreachable_refresh_checks(
    QQuickWindow* w,
    QObject* backend,
    const QString& out_path,
    const QString& lang)
{
    const QString restart_req = qEnvironmentVariable("KESTIC_SMOKE_RESTART_REQ");
    const QString restart_done = qEnvironmentVariable("KESTIC_SMOKE_RESTART_DONE");

    if (!wait_until([&] {
            return lookup(w, "overviewPage") != nullptr
                && backend->property("has_unreachable_destination").toBool()
                && lookup(w, "overviewCheckConnectionButton") != nullptr
                && lookup(w, "overviewBackUpNowButton") != nullptr;
        }, 15000)) {
        return 55501;
    }

    QQuickItem* check_btn = lookup(w, "overviewCheckConnectionButton");
    QQuickItem* backup_btn = lookup(w, "overviewBackUpNowButton");
    QObject* check_action = w->findChild<QObject*>(QStringLiteral("overviewCheckConnectionAction"));
    if (!check_btn || !check_btn->isVisible() || !check_btn->isEnabled()) {
        return 55502;
    }
    if (!backup_btn || !backup_btn->isVisible() || backup_btn->isEnabled()) {
        return 55503;
    }
    if (!check_action || !check_action->property("visible").toBool() || !check_action->property("enabled").toBool()) {
        return 55504;
    }
    const QString expected_label = (lang == QLatin1String("de"))
        ? QStringLiteral("Verbindung pr\u00fcfen")
        : QStringLiteral("Check Connection");
    if (check_btn->property("text").toString() != expected_label) {
        return 55505;
    }

    if (!out_path.isEmpty() && !save_screenshot(w, out_path)) {
        return 55506;
    }

    if (!restart_req.isEmpty() && !restart_done.isEmpty()) {
        QFile req(restart_req);
        if (!req.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
            return 55507;
        }
        req.write("go");
        req.close();
        if (!wait_until([&] { return QFile::exists(restart_done); }, 10000)) {
            return 55508;
        }

        if (!QMetaObject::invokeMethod(check_btn, "clicked")) {
            return 55509;
        }
        if (!wait_until([&] {
                QQuickItem* b = lookup(w, "overviewBackUpNowButton");
                QQuickItem* c = lookup(w, "overviewCheckConnectionButton");
                return !backend->property("has_unreachable_destination").toBool()
                    && b && b->isEnabled()
                    && (!c || !c->isVisible());
            }, 15000)) {
            return 55510;
        }
    }
    return 0;
}

void run_m8_s555_unreachable_refresh_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang)
{
    if (const int rc = unreachable_refresh_checks(w, backend, out_path, lang)) {
        smoke_fail("M8", rc, QStringLiteral("Issue #555 smoke failed with code %1, see stderr").arg(rc));
        return;
    }
    smoke_finish("M8", warnings.get());
}

static int cross_tab_transition_checks(
    QQuickWindow* w,
    QObject* backend,
    const QString& out_path,
    const QString& lang)
{
    const QString alpha = qEnvironmentVariable("KESTIC_SMOKE_ALPHA_ID");
    const QString dest = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString alpha_run = qEnvironmentVariable("KESTIC_SMOKE_ALPHA_RUN_ID");
    const QString older_run = qEnvironmentVariable("KESTIC_SMOKE_OLDER_RUN_ID");
    const QString run_detail_hold = qEnvironmentVariable("KESTIC_SMOKE_RUN_DETAIL_HOLD");
    const QString snapshots_hold = qEnvironmentVariable("KESTIC_SMOKE_SNAPSHOTS_HOLD");
    const QString ls_hold = qEnvironmentVariable("KESTIC_SMOKE_LS_HOLD");
    const QString loading_shot = qEnvironmentVariable("KESTIC_SMOKE_LOADING_SHOT");
    const QString run_prefix = m3::loc(lang, "Run on ", "Lauf vom ");
    const QString run_fallback = m3::loc(lang, "Run Details", "Laufdetails");
    const QString loading_text = m3::loc(lang, "Loading\u2026", "Wird geladen\u2026");
    const QString loading_snaps_text = m3::loc(lang, "Loading snapshots\u2026", "Snapshots werden geladen\u2026");

    CHECK(66101, !alpha.isEmpty() && !dest.isEmpty() && !alpha_run.isEmpty(),
          "KESTIC_SMOKE_ALPHA_ID / DEST_ID / ALPHA_RUN_ID missing");
    CHECK(66102, wait_until([&] {
        return lookup(w, "overviewPage") != nullptr
            && !backup_id_at(w, 0).isEmpty()
            && !destination_id_at(w, 0).isEmpty();
    }, 10000), "models did not load on overviewPage");

    auto* stack = w->property("pageStack").value<QObject*>();
    auto* wiz_stack = lookup<QObject>(w, "wizardPageStack");
    CHECK2(66103, stack != nullptr, wiz_stack != nullptr, "pageStack or wizardPageStack missing");
    auto* cv = stack->property("columnView").value<QQuickItem*>();
    auto* wiz_cv = wiz_stack->property("columnView").value<QQuickItem*>();
    CHECK2(66104, cv != nullptr, wiz_cv != nullptr, "pageStack or wizardPageStack columnView missing");
    // Issue #677: both PageRow stacks disable ColumnView slide/cross-fade globally.
    CHECK(66105, cv->property("scrollDuration").toInt() == 0,
          qPrintable(QStringLiteral("pageStack scrollDuration=%1 (expected 0)").arg(cv->property("scrollDuration").toInt())));
    CHECK(66106, wiz_cv->property("scrollDuration").toInt() == 0,
          qPrintable(QStringLiteral("wizardPageStack scrollDuration=%1 (expected 0)").arg(wiz_cv->property("scrollDuration").toInt())));

    const bool narrow = w->property("narrowMode").toBool();
    const int narrow_w = qMax(432, w->minimumWidth());
    if (narrow && w->width() != narrow_w) {
        w->resize(narrow_w, 600);
        CHECK(66107, wait_until([&] {
            finish_incubation(w);
            return w->width() == narrow_w && w->property("narrowMode").toBool();
        }, 3000), "window did not resize to narrow width");
    }

    auto stack_page = [&](int idx) -> QQuickItem* {
        const QQmlListReference pages(stack, "items");
        return idx >= 0 && idx < pages.count() ? qobject_cast<QQuickItem*>(pages.at(idx)) : nullptr;
    };

    auto assert_fits_width = [&](QQuickItem* item, const char* label, int code) -> int {
        CHECK(code, item != nullptr && item->isVisible() && item->width() > 0.0,
              qPrintable(QStringLiteral("%1 missing or invisible").arg(QLatin1String(label))));
        const QRectF r = item->mapRectToScene(QRectF(0, 0, item->width(), item->height()));
        CHECK(code, r.left() >= -0.5 && r.right() <= w->width() + 0.5,
              qPrintable(QStringLiteral("%1 clipped horizontally: [%2, %3] outside [0, %4]")
                  .arg(QLatin1String(label)).arg(r.left()).arg(r.right()).arg(w->width())));
        return 0;
    };

    auto assert_loading_placeholder = [&](const char* name, const QString& expected, int code) -> int {
        QQuickItem* ph = lookup(w, name);
        CHECK(code, ph != nullptr && ph->isVisible() && ph->opacity() >= 0.999,
              qPrintable(QStringLiteral("%1 not visible/opaque").arg(QLatin1String(name))));
        CHECK_RC(assert_fits_width(ph, name, code));
        CHECK_EQ(code, ph->property("text").toString(), expected, name);
        QList<QQuickItem*> children;
        collect_visual_descendants(ph, children);
        bool saw_bar = false;
        for (QQuickItem* it : std::as_const(children)) {
            if (it->inherits("QQuickProgressBar") && it->isVisible() && it->property("indeterminate").toBool()) {
                saw_bar = true;
            }
            if (it->inherits("QQuickText") && it->isVisible() && !it->property("text").toString().isEmpty()) {
                CHECK(code, !it->property("truncated").toBool(),
                      qPrintable(QStringLiteral("%1 text truncated").arg(QLatin1String(name))));
            }
        }
        CHECK(code, saw_bar, qPrintable(QStringLiteral("%1 missing visible indeterminate ProgressBar").arg(QLatin1String(name))));
        return 0;
    };

    auto check_transition = [&](const char* label,
                                int expected_tab,
                                int expected_depth,
                                const char* root_name,
                                const char* middle_name,
                                const char* target_name,
                                const std::function<bool()>& perform_jump,
                                const std::function<int(QQuickItem*)>& on_frame_0 = {}) -> int {
        CHECK(66110, perform_jump(), label);

        QQuickItem* root_page = stack_page(0);
        QQuickItem* target_page = stack_page(expected_depth - 1);
        QQuickItem* middle_page = expected_depth == 3 ? stack_page(1) : nullptr;
        CHECK(66111, target_page != nullptr && target_page->objectName() == QLatin1String(target_name),
              qPrintable(QStringLiteral("%1: target page %2 missing").arg(QLatin1String(label), QLatin1String(target_name))));
        CHECK(66112, root_page != nullptr && root_page->objectName() == QLatin1String(root_name),
              qPrintable(QStringLiteral("%1: root page %2 missing").arg(QLatin1String(label), QLatin1String(root_name))));
        if (on_frame_0) {
            CHECK_RC(on_frame_0(target_page));
        }

        struct FrameSamples {
            int sync_frames = 0;
            bool frame_saw_moving = false;
            qreal frame_min_opacity = 1.0;
            qreal frame_max_x_err = 0.0;
            qreal first_frame_target_x = 0.0;
            qreal first_frame_content_x = 0.0;
        };
        const auto samples = std::make_shared<FrameSamples>();
        const QPointer<QQuickItem> cv_guard(cv);
        const QPointer<QQuickItem> target_guard(target_page);
        const auto sample_frame = [samples, cv_guard, target_guard](bool is_sync) {
            if (!cv_guard || !target_guard) return;
            const bool moving = cv_guard->property("moving").toBool();
            const qreal target_x = target_guard->x();
            const qreal content_x = cv_guard->property("contentX").toReal();
            if (is_sync) {
                if (samples->sync_frames == 0) {
                    samples->first_frame_target_x = target_x;
                    samples->first_frame_content_x = content_x;
                }
                samples->sync_frames += 1;
            }
            samples->frame_saw_moving = samples->frame_saw_moving || moving;
            samples->frame_min_opacity = std::min(samples->frame_min_opacity, target_guard->opacity());
            samples->frame_max_x_err = std::max(samples->frame_max_x_err, std::abs(content_x - target_x));
        };
        const QMetaObject::Connection sync_conn = QObject::connect(
            w, &QQuickWindow::beforeSynchronizing, target_page,
            [sample_frame]() { sample_frame(true); }, Qt::DirectConnection);
        (void)w->grabWindow();
        sample_frame(false);
        QCoreApplication::processEvents();
        for (int i = 0; i < 3; ++i) {
            // quiet window: sample 4 rendered frames across the 150-200 ms Kirigami transition window
            wait_ms(20);
            (void)w->grabWindow();
            sample_frame(false);
        }
        QObject::disconnect(sync_conn);

        CHECK(66113, w->property("activeTab").toInt() == expected_tab, label);
        CHECK(66114, stack->property("depth").toInt() == expected_depth, label);
        CHECK(66115, stack->property("currentIndex").toInt() == expected_depth - 1, label);
        CHECK(66116, cv->property("scrollDuration").toInt() == 0, label);
        if (narrow) {
            CHECK(66117, samples->sync_frames >= 4,
                  qPrintable(QStringLiteral("%1: expected >= 4 synced frames, saw %2").arg(QLatin1String(label)).arg(samples->sync_frames)));
            CHECK(66118, !samples->frame_saw_moving && !pages_moving(w), label);
            CHECK(66119, samples->frame_min_opacity >= 0.999 && target_page->opacity() >= 0.999, label);
            CHECK(66120, samples->first_frame_target_x > 0.0
                  && std::abs(samples->first_frame_content_x - samples->first_frame_target_x) <= 1.0
                  && samples->frame_max_x_err <= 1.0, label);
            CHECK(66121, !root_page->isEnabled(), label);
            if (middle_name != nullptr) {
                CHECK(66122, middle_page != nullptr && middle_page->objectName() == QLatin1String(middle_name)
                      && !middle_page->isEnabled(), label);
            }
        } else {
            CHECK(66123, target_page->isVisible() && target_page->opacity() >= 0.999, label);
            if (expected_depth == 2) {
                CHECK(66124, std::abs(cv->property("contentX").toReal()) <= 1.0, label);
            } else if (expected_depth == 3 && middle_name != nullptr) {
                CHECK(66125, middle_page != nullptr && middle_page->objectName() == QLatin1String(middle_name)
                      && std::abs(cv->property("contentX").toReal() - middle_page->x()) <= 1.0, label);
            }
        }
        return 0;
    };

    auto assert_run_header_frame0 = [&](QQuickItem* rd, const char* label, const QString& expected_run_id) -> int {
        const QString title = rd->property("title").toString();
        CHECK(66170, title.startsWith(run_prefix) && title != run_fallback,
              qPrintable(QStringLiteral("%1: frame-0 title was '%2' (expected '%3...')").arg(QLatin1String(label), title, run_prefix)));
        CHECK_EQ(66172, backend->property("selected_run_id").toString(), expected_run_id,
                 qPrintable(QStringLiteral("%1: frame-0 selected_run_id").arg(QLatin1String(label))));
        CHECK(66171, !backend->property("selected_run_status_line").toString().isEmpty()
              && !backend->property("selected_run_subtitle").toString().isEmpty()
              && !backend->property("selected_run_result_summary").toString().isEmpty(),
              qPrintable(QStringLiteral("%1: frame-0 header/summary fields empty").arg(QLatin1String(label))));
        CHECK_EQ(66173, backend->property("selected_run_status_icon").toString(), QStringLiteral("state-ok"),
                 qPrintable(QStringLiteral("%1: frame-0 status icon").arg(QLatin1String(label))));
        CHECK_EQ(66174, backend->property("selected_run_status_color").toString(), QStringLiteral("positive"),
                 qPrintable(QStringLiteral("%1: frame-0 status color").arg(QLatin1String(label))));
        CHECK_EQ(66175, backend->property("selected_run_backup_id").toString(), alpha,
                 qPrintable(QStringLiteral("%1: frame-0 backup id").arg(QLatin1String(label))));
        CHECK(66176, !backend->property("selected_run_log_path").toString().isEmpty(),
              qPrintable(QStringLiteral("%1: frame-0 log path empty").arg(QLatin1String(label))));
        return 0;
    };

    auto open_alpha_backup = [&]() -> bool {
        QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, alpha));
        return wait_until([&] {
            finish_incubation(w);
            QQuickItem* detail = lookup(w, "backupDetailPage");
            return detail && detail->isVisible() && detail->property("backupId").toString() == alpha
                && !pages_moving(w);
        }, 5000);
    };

    auto pop_and_check_root = [&](const char* root_name, const char* focus_obj, int code) -> int {
        send_key(w, Qt::Key_Escape);
        CHECK(code, wait_until([&] {
            finish_incubation(w);
            QQuickItem* rp = stack_page(0);
            QQuickItem* f = w->activeFocusItem();
            return stack->property("depth").toInt() == 1
                && stack->property("currentIndex").toInt() == 0
                && rp != nullptr && rp->objectName() == QLatin1String(root_name) && rp->isEnabled()
                && std::abs(cv->property("contentX").toReal()) <= 1.0
                && f != nullptr && f->objectName() == QLatin1String(focus_obj);
        }, 5000), qPrintable(QStringLiteral("Esc did not return to %1 with focus on %2").arg(QLatin1String(root_name), QLatin1String(focus_obj))));
        return 0;
    };

    // (a) Overview -> Backups + BackupDetail
    CHECK_RC(check_transition("(a) openBackupDetailById", 1, 2,
        "backupsListPage", nullptr, "backupDetailPage", [&]() {
            return QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, alpha));
        }));
    // (b) BackupDetail -> Destinations + DestinationDetail
    CHECK_RC(check_transition("(b) openDestinationDetailById", 2, 2,
        "destinationsListPage", nullptr, "destinationDetailPage", [&]() {
            return QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest));
        }));
    // (c) BackupDetail «Show All Snapshots» -> Snapshots + RestoreSnapshots
    CHECK(66148, open_alpha_backup(), "failed to reopen Alpha BackupDetailPage before (c)");
    CHECK(66149, wait_until([&] { finish_incubation(w); auto* b = lookup(w, "showSnapshotsButton"); return b && b->isVisible(); }, 5000),
          "showSnapshotsButton did not appear");
    CHECK_RC(check_transition("(c) showSnapshotsButton", 4, 2,
        "restorePage", nullptr, "restoreSnapshotsPage", [&]() {
            QQuickItem* btn = lookup(w, "showSnapshotsButton");
            return btn && click_ui_item(w, btn, "showSnapshotsButton");
        }));
    // (d) BackupDetail «View Last Run» -> History + RunDetail (frame-0 real title)
    CHECK(66168, open_alpha_backup(), "failed to reopen Alpha BackupDetailPage before (d)");
    CHECK(66169, wait_until([&] { finish_incubation(w); auto* r = lookup(w, "viewLastRunRow"); return r && r->isVisible(); }, 5000),
          "viewLastRunRow did not appear");
    CHECK_RC(check_transition("(d) viewLastRunRow", 3, 2,
        "historyPage", nullptr, "runDetailPage", [&]() {
            QQuickItem* row = lookup(w, "viewLastRunRow");
            return row && click_ui_item(w, row, "viewLastRunRow");
        }, [&](QQuickItem* rd) { return assert_run_header_frame0(rd, "(d) viewLastRunRow", alpha_run); }));
    CHECK_RC(shot(w, out_path, 66185));

    // (e) BackupDetail snapshot preview row -> Snapshots + RestoreSnapshots + RestoreBrowse
    CHECK(66198, open_alpha_backup(), "failed to reopen Alpha BackupDetailPage before (e)");
    CHECK(66199, wait_until([&] { finish_incubation(w); auto* r = lookup(w, "snapshotPreviewRow0"); return r && r->isVisible(); }, 10000),
          "snapshotPreviewRow0 did not appear");
    CHECK_RC(check_transition("(e) snapshotPreviewRow0", 4, 3,
        "restorePage", "restoreSnapshotsPage", "restoreBrowsePage", [&]() {
            QQuickItem* row0 = lookup(w, "snapshotPreviewRow0");
            return row0 && click_ui_item(w, row0, "snapshotPreviewRow0");
        }));

    if (narrow) {
        CHECK(66220, QMetaObject::invokeMethod(w, "popSubPage"), "popSubPage failed from restoreBrowsePage");
        CHECK(66221, wait_until([&] {
            finish_incubation(w);
            QQuickItem* snaps = stack_page(1);
            return stack->property("depth").toInt() == 2
                && stack->property("currentIndex").toInt() == 1
                && snaps != nullptr && snaps->objectName() == QLatin1String("restoreSnapshotsPage")
                && snaps->isEnabled()
                && std::abs(cv->property("contentX").toReal() - snaps->x()) <= 1.0
                && !pages_moving(w);
        }, 5000), "Back from restoreBrowsePage did not return to restoreSnapshotsPage");
        CHECK(66222, QMetaObject::invokeMethod(w, "popSubPage"), "popSubPage failed from restoreSnapshotsPage");
        CHECK(66223, wait_until([&] {
            finish_incubation(w);
            QQuickItem* rp = stack_page(0);
            return stack->property("depth").toInt() == 1
                && stack->property("currentIndex").toInt() == 0
                && rp != nullptr && rp->objectName() == QLatin1String("restorePage") && rp->isEnabled()
                && !pages_moving(w)
                && std::abs(cv->property("contentX").toReal()) <= 1.0;
        }, 5000), "Second Back did not return to restorePage at contentX=0");
    }

    if (!narrow) {
        CHECK(66230, QMetaObject::invokeMethod(w, "navigateToBreadcrumbIndex", Q_ARG(QVariant, 0)),
              "wide navigateToBreadcrumbIndex(0) failed");
        CHECK(66231, wait_until([&] { finish_incubation(w); return stack->property("depth").toInt() == 2 && !pages_moving(w); }, 5000),
              "wide navigateToBreadcrumbIndex(0) did not settle at depth 2");
        CHECK(66232, cv->property("scrollDuration").toInt() == 0, "wide breadcrumb scrollDuration must stay 0");
        CHECK(66233, QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, 1)), "wide switchTab(1) failed");
        CHECK(66234, wait_until([&] {
            finish_incubation(w);
            return w->property("activeTab").toInt() == 1 && stack->property("depth").toInt() == 2 && !pages_moving(w);
        }, 5000), "wide switchTab(1) did not settle at depth 2");
        CHECK(66235, cv->property("scrollDuration").toInt() == 0, "wide switchTab(1) scrollDuration must stay 0");
        return 0;
    }

    // Narrow-mode same-tab pushes (#677): History -> RunDetail with held GetRunDetail.
    CHECK(66300, !run_detail_hold.isEmpty() && !snapshots_hold.isEmpty()
          && !ls_hold.isEmpty() && !older_run.isEmpty(), "hold/older_run env vars missing");
    CHECK(66301, QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, 3)), "switchTab(3) failed");
    CHECK(66302, wait_until([&] {
        finish_incubation(w);
        return w->property("activeTab").toInt() == 3 && stack->property("depth").toInt() == 1
            && lookup(w, "historyPage") != nullptr;
    }, 5000), "History tab did not settle at depth 1");
    QAbstractItemModel* runs_model = model_named(w, "runsModel");
    CHECK(66303, runs_model != nullptr && runs_model->rowCount() >= 2, "expected >= 2 runs in runsModel");
    const QString prev_run_id = backend->property("selected_run_id").toString();
    const QString row1_run_id = role_value(runs_model, 1, "runId").toString();
    CHECK(66303, !row1_run_id.isEmpty() && row1_run_id != prev_run_id, "row 1 must differ from previously opened run");
    CHECK(66303, tab_to(w, "runListItem", 25) != nullptr, "Tab did not reach runListItem");
    send_key(w, Qt::Key_Down);
    QFile rd_hold(run_detail_hold);
    CHECK(66304, rd_hold.open(QIODevice::WriteOnly), "failed to create run_detail hold file");
    rd_hold.close();
    CHECK_RC(check_transition("same-tab History -> RunDetail", 3, 2,
        "historyPage", nullptr, "runDetailPage", [&]() {
            send_key(w, Qt::Key_Return);
            return lookup(w, "runDetailPage") != nullptr;
        }, [&](QQuickItem* rd) {
            CHECK_RC(assert_run_header_frame0(rd, "same-tab History -> RunDetail", row1_run_id));
            CHECK(66305, rd->property("detailLoading").toBool(), "detailLoading should be true while held");
            CHECK(66306, !rd->property("showLoadingIndicator").toBool(), "spinner must be suppressed on frame 0");
            QAbstractItemModel* logs_m = model_named(w, "runLogsModel");
            CHECK(66316, logs_m != nullptr && logs_m->rowCount() == 0, "stale log rows visible on frame 0");
            CHECK_EQ(66317, backend->property("selected_run_commands_json").toString(), QStringLiteral("[]"), "frame-0 commands_json");
            CHECK_EQ(66318, backend->property("selected_run_unreadable_json").toString(), QStringLiteral("[]"), "frame-0 unreadable_json");
            CHECK_EQ(66319, backend->property("selected_run_clean_up_json").toString(), QStringLiteral("[]"), "frame-0 clean_up_json");
            CHECK(66320, backend->property("selected_run_error_summary").toString().isEmpty()
                  && backend->property("selected_run_error_kind").toString().isEmpty()
                  && backend->property("selected_run_error_action").toString().isEmpty()
                  && backend->property("selected_run_error_raw").toString().isEmpty()
                  && backend->property("selected_run_transparent_command").toString().isEmpty(),
                  "detail-only error/command fields not cleared on frame 0");
            return 0;
        }));
    QObject* rd_tabs = lookup<QObject>(w, "runDetailTabBar");
    CHECK(66307, rd_tabs != nullptr, "runDetailTabBar missing");
    rd_tabs->setProperty("currentIndex", 1);
    QCoreApplication::processEvents();
    CHECK(66308, lookup(w, "runLogEmptyPlaceholder") && !lookup(w, "runLogEmptyPlaceholder")->isVisible(),
          "runLogEmptyPlaceholder flashed while loading");
    rd_tabs->setProperty("currentIndex", 2);
    QCoreApplication::processEvents();
    CHECK(66309, lookup(w, "runCommandsEmptyPlaceholder") && !lookup(w, "runCommandsEmptyPlaceholder")->isVisible(),
          "runCommandsEmptyPlaceholder flashed while loading");
    CHECK(66310, wait_until([&] {
        QQuickItem* rd = lookup(w, "runDetailPage");
        return rd && rd->property("showLoadingIndicator").toBool();
    }, 2000), "delayed loading indicator did not activate");
    CHECK_RC(assert_loading_placeholder("runCommandsLoadingPlaceholder", loading_text, 66311));
    rd_tabs->setProperty("currentIndex", 1);
    QCoreApplication::processEvents();
    CHECK_RC(assert_loading_placeholder("runLogLoadingPlaceholder", loading_text, 66312));
    QFile::remove(run_detail_hold);
    CHECK(66313, wait_until([&] {
        QQuickItem* rd = lookup(w, "runDetailPage");
        const QString cmds = backend->property("selected_run_commands_json").toString();
        return rd && !rd->property("detailLoading").toBool() && !rd->property("showLoadingIndicator").toBool()
            && !cmds.isEmpty() && cmds != QLatin1String("[]");
    }, 10000), "RunDetail did not finish loading commands after releasing hold");
    rd_tabs->setProperty("currentIndex", 0);
    QCoreApplication::processEvents();
    CHECK(66314, wait_until([&] { return focus_inside(w, lookup(w, "runDetailPage")); }, 3000),
          "focus did not land inside runDetailPage");
    CHECK_RC(pop_and_check_root("historyPage", "runListItem", 66315));

    // Backups -> BackupDetail: fresh push, then wide->narrow reuse + resize guard.
    CHECK(66320, QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, 1)), "switchTab(1) failed");
    CHECK(66321, wait_until([&] {
        finish_incubation(w);
        return w->property("activeTab").toInt() == 1 && stack->property("depth").toInt() == 1;
    }, 5000), "Backups tab did not settle at depth 1");
    CHECK(66322, tab_to(w, "backupListItem", 25) != nullptr, "Tab did not reach backupListItem");
    CHECK_RC(check_transition("same-tab Backups -> BackupDetail (push)", 1, 2,
        "backupsListPage", nullptr, "backupDetailPage", [&]() {
            send_key(w, Qt::Key_Return);
            return lookup(w, "backupDetailPage") != nullptr;
        }));
    CHECK(66323, wait_until([&] { return focus_inside(w, lookup(w, "backupDetailPage")); }, 3000),
          "focus did not land inside backupDetailPage (push)");
    CHECK_RC(pop_and_check_root("backupsListPage", "backupListItem", 66324));

    w->resize(1000, 600);
    CHECK(66325, wait_until([&] { finish_incubation(w); return !w->property("narrowMode").toBool(); }, 3000),
          "window did not switch to wide mode");
    CHECK(66326, QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, 1)), "wide switchTab(1) failed");
    CHECK(66327, wait_until([&] {
        finish_incubation(w);
        return w->property("activeTab").toInt() == 1 && stack->property("depth").toInt() == 2
            && stack->property("currentIndex").toInt() == 0;
    }, 5000), "wide Backups tab did not settle at depth 2, index 0");
    w->resize(narrow_w, 600);
    CHECK(66328, wait_until([&] { finish_incubation(w); return w->property("narrowMode").toBool(); }, 3000),
          "window did not return to narrow mode");
    CHECK(66329, wait_until([&] {
        return std::abs(cv->property("contentX").toReal()) <= 1.0
            && stack_page(0) && stack_page(0)->isEnabled();
    }, 2000), "wide->narrow resize oscillated contentX or disabled backupsListPage");
    CHECK(66330, tab_to(w, "backupListItem", 25) != nullptr, "Tab did not reach backupListItem after resize");
    CHECK_RC(check_transition("same-tab Backups -> BackupDetail (reuse)", 1, 2,
        "backupsListPage", nullptr, "backupDetailPage", [&]() {
            send_key(w, Qt::Key_Return);
            return lookup(w, "backupDetailPage") != nullptr;
        }));
    CHECK(66331, wait_until([&] { return focus_inside(w, lookup(w, "backupDetailPage")); }, 3000),
          "focus did not land inside backupDetailPage (reuse)");
    CHECK_RC(pop_and_check_root("backupsListPage", "backupListItem", 66332));

    // Destinations -> DestinationDetail.
    CHECK(66340, QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, 2)), "switchTab(2) failed");
    CHECK(66341, wait_until([&] {
        finish_incubation(w);
        return w->property("activeTab").toInt() == 2 && stack->property("depth").toInt() == 1;
    }, 5000), "Destinations tab did not settle at depth 1");
    CHECK(66342, tab_to(w, "destinationListItem", 25) != nullptr, "Tab did not reach destinationListItem");
    CHECK_RC(check_transition("same-tab Destinations -> DestinationDetail", 2, 2,
        "destinationsListPage", nullptr, "destinationDetailPage", [&]() {
            send_key(w, Qt::Key_Return);
            return lookup(w, "destinationDetailPage") != nullptr;
        }));
    CHECK(66343, wait_until([&] { return focus_inside(w, lookup(w, "destinationDetailPage")); }, 3000),
          "focus did not land inside destinationDetailPage");
    CHECK_RC(pop_and_check_root("destinationsListPage", "destinationListItem", 66344));

    // Snapshots -> RestoreSnapshots with held `restic snapshots` (432 px loading state + shot).
    QFile sn_hold(snapshots_hold);
    CHECK(66350, sn_hold.open(QIODevice::WriteOnly), "failed to create snapshots hold file");
    sn_hold.close();
    CHECK(66351, QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, 4)), "switchTab(4) failed");
    CHECK(66352, wait_until([&] {
        finish_incubation(w);
        return w->property("activeTab").toInt() == 4 && stack->property("depth").toInt() == 1;
    }, 5000), "Snapshots tab did not settle at depth 1");
    CHECK(66353, tab_to(w, "restoreBackupListItem", 25) != nullptr, "Tab did not reach restoreBackupListItem");
    CHECK_RC(check_transition("same-tab Restore -> RestoreSnapshots", 4, 2,
        "restorePage", nullptr, "restoreSnapshotsPage", [&]() {
            send_key(w, Qt::Key_Return);
            return lookup(w, "restoreSnapshotsPage") != nullptr;
        }));
    CHECK(66354, backend->property("restore_snapshots_loading").toBool(),
          "restore_snapshots_loading should be true while held");
    CHECK_RC(assert_loading_placeholder("restoreSnapshotsLoading", loading_snaps_text, 66355));
    if (!loading_shot.isEmpty()) {
        CHECK_RC(shot(w, loading_shot, 66356));
    }
    QFile::remove(snapshots_hold);
    CHECK(66357, wait_until([&] {
        finish_incubation(w);
        QQuickItem* ph = lookup(w, "restoreSnapshotsLoading");
        return !backend->property("restore_snapshots_loading").toBool()
            && ph != nullptr && !ph->isVisible()
            && m3::count_visible(w, "restoreSnapshotListItem") >= 1;
    }, 15000), "RestoreSnapshots did not finish loading after releasing hold");
    CHECK(66358, wait_until([&] { return focus_inside(w, lookup(w, "restoreSnapshotsPage")); }, 3000),
          "focus did not land inside restoreSnapshotsPage");

    // RestoreSnapshots -> RestoreBrowse with held `restic ls` (QueryStatus.qml 432 px loading check).
    QFile browse_hold(ls_hold);
    CHECK(66360, browse_hold.open(QIODevice::WriteOnly), "failed to create ls hold file");
    browse_hold.close();
    QQuickItem* snap_row = tab_to(w, "restoreSnapshotListItem", 20);
    CHECK(66361, snap_row != nullptr, "Tab did not reach restoreSnapshotListItem");
    CHECK_RC(check_transition("same-tab RestoreSnapshots -> RestoreBrowse", 4, 3,
        "restorePage", "restoreSnapshotsPage", "restoreBrowsePage", [&]() {
            send_key(w, Qt::Key_Return);
            return lookup(w, "restoreBrowsePage") != nullptr;
        }));
    CHECK_RC(assert_loading_placeholder("browseLoadingPlaceholder", loading_text, 66362));
    QFile::remove(ls_hold);
    CHECK(66363, wait_until([&] {
        finish_incubation(w);
        QQuickItem* ph = lookup(w, "browseLoadingPlaceholder");
        return ph != nullptr && !ph->isVisible() && m3::count_visible(w, "browseEntryRow") >= 1;
    }, 15000), "RestoreBrowse did not finish loading after releasing ls hold");
    send_key(w, Qt::Key_Escape);
    CHECK(66364, wait_until([&] {
        finish_incubation(w);
        return stack->property("depth").toInt() == 2 && stack->property("currentIndex").toInt() == 1
            && lookup(w, "restoreSnapshotsPage") != nullptr;
    }, 5000), "Esc from restoreBrowsePage did not return to restoreSnapshotsPage");
    CHECK_RC(pop_and_check_root("restorePage", "restoreBackupListItem", 66359));

    return 0;
}

void run_m8_s661_cross_tab_transition_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang)
{
    if (const int rc = cross_tab_transition_checks(w, backend, out_path, lang)) {
        smoke_fail("M8-661", rc, QStringLiteral("Issue #661/#677 smoke failed with code %1, see stderr").arg(rc));
        return;
    }
    smoke_finish("M8-661", warnings.get());
}

} // namespace kestic::smoke
