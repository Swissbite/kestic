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
    const QString& out_path)
{
    const QString alpha = qEnvironmentVariable("KESTIC_SMOKE_ALPHA_ID");
    const QString dest = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString alpha_run = qEnvironmentVariable("KESTIC_SMOKE_ALPHA_RUN_ID");
    CHECK(66101, !alpha.isEmpty() && !dest.isEmpty() && !alpha_run.isEmpty(),
          "KESTIC_SMOKE_ALPHA_ID / DEST_ID / ALPHA_RUN_ID missing");
    CHECK(66102, wait_until([&] {
        return lookup(w, "overviewPage") != nullptr
            && !backup_id_at(w, 0).isEmpty()
            && !destination_id_at(w, 0).isEmpty();
    }, 10000), "models did not load on overviewPage");

    auto* stack = w->property("pageStack").value<QObject*>();
    CHECK(66103, stack != nullptr, "pageStack missing");
    auto* cv = stack->property("columnView").value<QQuickItem*>();
    CHECK(66104, cv != nullptr, "pageStack.columnView missing");
    const int initial_scroll_duration = cv->property("scrollDuration").toInt();
    const bool narrow = w->property("narrowMode").toBool();

    auto stack_page = [&](int idx) -> QQuickItem* {
        const QQmlListReference pages(stack, "items");
        return idx >= 0 && idx < pages.count() ? qobject_cast<QQuickItem*>(pages.at(idx)) : nullptr;
    };

    auto check_cross_tab_jump = [&](const char* label,
                                    int expected_tab,
                                    int expected_depth,
                                    const char* root_name,
                                    const char* middle_name,
                                    const char* target_name,
                                    const std::function<bool()>& perform_jump) -> int {
        CHECK(66110, perform_jump(), label);

        QQuickItem* root_page = stack_page(0);
        QQuickItem* target_page = stack_page(expected_depth - 1);
        QQuickItem* middle_page = expected_depth == 3 ? stack_page(1) : nullptr;
        CHECK(66111, target_page != nullptr && target_page->objectName() == QLatin1String(target_name),
              qPrintable(QStringLiteral("%1: target page %2 missing").arg(QLatin1String(label), QLatin1String(target_name))));
        CHECK(66112, root_page != nullptr && root_page->objectName() == QLatin1String(root_name),
              qPrintable(QStringLiteral("%1: root page %2 missing").arg(QLatin1String(label), QLatin1String(root_name))));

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
            if (!cv_guard || !target_guard) {
                return;
            }
            const bool moving = cv_guard->property("moving").toBool();
            const qreal opacity = target_guard->opacity();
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
            samples->frame_min_opacity = std::min(samples->frame_min_opacity, opacity);
            samples->frame_max_x_err = std::max(samples->frame_max_x_err, std::abs(content_x - target_x));
        };

        const QMetaObject::Connection sync_conn = QObject::connect(
            w,
            &QQuickWindow::beforeSynchronizing,
            target_page,
            [sample_frame]() { sample_frame(true); },
            Qt::DirectConnection);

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

        CHECK(66113, w->property("activeTab").toInt() == expected_tab,
              qPrintable(QStringLiteral("%1: unexpected activeTab %2 (expected %3)")
                  .arg(QLatin1String(label)).arg(w->property("activeTab").toInt()).arg(expected_tab)));
        CHECK(66114, stack->property("depth").toInt() == expected_depth,
              qPrintable(QStringLiteral("%1: unexpected depth %2 (expected %3)")
                  .arg(QLatin1String(label)).arg(stack->property("depth").toInt()).arg(expected_depth)));
        CHECK(66115, stack->property("currentIndex").toInt() == expected_depth - 1,
              qPrintable(QStringLiteral("%1: unexpected currentIndex %2 (expected %3)")
                  .arg(QLatin1String(label)).arg(stack->property("currentIndex").toInt()).arg(expected_depth - 1)));

        if (narrow) {
            CHECK(66116, cv->property("scrollDuration").toInt() == 0,
                  qPrintable(QStringLiteral("%1: narrow cross-tab jump scrollDuration=%2 (expected 0)")
                      .arg(QLatin1String(label)).arg(cv->property("scrollDuration").toInt())));
            CHECK(66117, samples->sync_frames >= 4,
                  qPrintable(QStringLiteral("%1: expected >= 4 synced frames, saw %2")
                      .arg(QLatin1String(label)).arg(samples->sync_frames)));
            CHECK(66118, !samples->frame_saw_moving && !pages_moving(w),
                  qPrintable(QStringLiteral("%1: narrow cross-tab jump moved during rendered frame (frameSawMoving=%2, moving=%3)")
                      .arg(QLatin1String(label)).arg(samples->frame_saw_moving).arg(pages_moving(w))));
            CHECK(66119, samples->frame_min_opacity >= 0.999 && target_page->opacity() >= 0.999,
                  qPrintable(QStringLiteral("%1: narrow cross-tab jump faded target page (min_opacity=%2, current=%3)")
                      .arg(QLatin1String(label)).arg(samples->frame_min_opacity).arg(target_page->opacity())));
            CHECK(66120,
                  samples->first_frame_target_x > 0.0
                      && std::abs(samples->first_frame_content_x - samples->first_frame_target_x) <= 1.0
                      && samples->frame_max_x_err <= 1.0,
                  qPrintable(QStringLiteral("%1: viewport contentX=%2 did not lock to target x=%3 (max_err=%4)")
                      .arg(QLatin1String(label))
                      .arg(samples->first_frame_content_x)
                      .arg(samples->first_frame_target_x)
                      .arg(samples->frame_max_x_err)));
            CHECK(66121, !root_page->isEnabled(),
                  qPrintable(QStringLiteral("%1: intermediate root page %2 should be disabled in narrow mode")
                      .arg(QLatin1String(label), QLatin1String(root_name))));
            if (middle_name != nullptr) {
                CHECK(66122, middle_page != nullptr && middle_page->objectName() == QLatin1String(middle_name)
                          && !middle_page->isEnabled(),
                      qPrintable(QStringLiteral("%1: intermediate middle page %2 should be disabled in narrow mode")
                          .arg(QLatin1String(label), QLatin1String(middle_name))));
            }
        } else {
            CHECK(66123, target_page->isVisible() && target_page->opacity() >= 0.999,
                  qPrintable(QStringLiteral("%1: target page not visible/opaque in wide mode").arg(QLatin1String(label))));
            if (expected_depth == 2) {
                CHECK(66124, std::abs(cv->property("contentX").toReal()) <= 1.0,
                      qPrintable(QStringLiteral("%1: wide depth-2 contentX=%2 should be 0")
                          .arg(QLatin1String(label)).arg(cv->property("contentX").toReal())));
            } else if (expected_depth == 3 && middle_name != nullptr) {
                CHECK(66125, middle_page != nullptr && middle_page->objectName() == QLatin1String(middle_name)
                    && std::abs(cv->property("contentX").toReal() - middle_page->x()) <= 1.0,
                      qPrintable(QStringLiteral("%1: wide depth-3 contentX did not align to middle page").arg(QLatin1String(label))));
            }
        }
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

    // (a) Overview -> Backups + BackupDetail
    if (const int rc = check_cross_tab_jump("(a) openBackupDetailById", 1, 2,
            "backupsListPage", nullptr, "backupDetailPage", [&]() {
                return QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, alpha));
            })) {
        return rc;
    }

    // (b) BackupDetail -> Destinations + DestinationDetail
    if (const int rc = check_cross_tab_jump("(b) openDestinationDetailById", 2, 2,
            "destinationsListPage", nullptr, "destinationDetailPage", [&]() {
                return QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest));
            })) {
        return rc;
    }

    // (c) BackupDetail «Show All Snapshots» -> Snapshots + RestoreSnapshots
    CHECK(66148, open_alpha_backup(), "failed to reopen Alpha BackupDetailPage before (c)");
    CHECK(66149, wait_until([&] {
        finish_incubation(w);
        QQuickItem* btn = lookup(w, "showSnapshotsButton");
        return btn && btn->isVisible();
    }, 5000), "showSnapshotsButton did not appear");
    if (const int rc = check_cross_tab_jump("(c) showSnapshotsButton", 4, 2,
            "restorePage", nullptr, "restoreSnapshotsPage", [&]() {
                QQuickItem* btn = lookup(w, "showSnapshotsButton");
                return btn && click_ui_item(w, btn, "showSnapshotsButton");
            })) {
        return rc;
    }

    // (d) BackupDetail «View Last Run» -> History + RunDetail
    CHECK(66168, open_alpha_backup(), "failed to reopen Alpha BackupDetailPage before (d)");
    CHECK(66169, wait_until([&] {
        finish_incubation(w);
        QQuickItem* row = lookup(w, "viewLastRunRow");
        return row && row->isVisible();
    }, 5000), "viewLastRunRow did not appear");
    if (const int rc = check_cross_tab_jump("(d) viewLastRunRow", 3, 2,
            "historyPage", nullptr, "runDetailPage", [&]() {
                QQuickItem* row = lookup(w, "viewLastRunRow");
                return row && click_ui_item(w, row, "viewLastRunRow");
            })) {
        return rc;
    }
    CHECK_RC(shot(w, out_path, 66185));

    if (narrow) {
        CHECK(66186, QMetaObject::invokeMethod(w, "popSubPage"), "popSubPage failed from runDetailPage");
        CHECK(66187, wait_until([&] {
            finish_incubation(w);
            QQuickItem* hp = stack_page(0);
            return stack->property("depth").toInt() == 1
                && hp != nullptr && hp->objectName() == QLatin1String("historyPage") && hp->isEnabled()
                && !pages_moving(w)
                && std::abs(cv->property("contentX").toReal()) <= 1.0;
        }, 5000), "Back from runDetailPage did not return to enabled historyPage at contentX=0");

        CHECK(66188, QMetaObject::invokeMethod(w, "openRunDetailById", Q_ARG(QVariant, alpha_run)),
              "within-tab openRunDetailById failed");
        CHECK(66189, wait_until([&] {
            finish_incubation(w);
            QQuickItem* rd = lookup(w, "runDetailPage");
            return w->property("activeTab").toInt() == 3
                && stack->property("depth").toInt() == 2
                && rd != nullptr && rd->isVisible()
                && !pages_moving(w);
        }, 5000), "within-tab openRunDetailById did not open runDetailPage");
        CHECK(66190, cv->property("scrollDuration").toInt() == initial_scroll_duration,
              qPrintable(QStringLiteral("within-tab scrollDuration=%1 did not restore to %2")
                  .arg(cv->property("scrollDuration").toInt()).arg(initial_scroll_duration)));
    }

    // (e) BackupDetail snapshot preview row -> Snapshots + RestoreSnapshots + RestoreBrowse
    CHECK(66198, open_alpha_backup(), "failed to reopen Alpha BackupDetailPage before (e)");
    CHECK(66199, wait_until([&] {
        finish_incubation(w);
        QQuickItem* row0 = lookup(w, "snapshotPreviewRow0");
        return row0 && row0->isVisible();
    }, 10000), "snapshotPreviewRow0 did not appear");
    if (const int rc = check_cross_tab_jump("(e) snapshotPreviewRow0", 4, 3,
            "restorePage", "restoreSnapshotsPage", "restoreBrowsePage", [&]() {
                QQuickItem* row0 = lookup(w, "snapshotPreviewRow0");
                return row0 && click_ui_item(w, row0, "snapshotPreviewRow0");
            })) {
        return rc;
    }

    if (narrow) {
        CHECK(66220, QMetaObject::invokeMethod(w, "popSubPage"), "popSubPage failed from restoreBrowsePage");
        CHECK(66221, wait_until([&] {
            finish_incubation(w);
            QQuickItem* snaps = stack_page(1);
            return stack->property("depth").toInt() == 2
                && snaps != nullptr && snaps->objectName() == QLatin1String("restoreSnapshotsPage")
                && snaps->isEnabled()
                && !pages_moving(w);
        }, 5000), "Back from restoreBrowsePage did not return to restoreSnapshotsPage");

        CHECK(66222, QMetaObject::invokeMethod(w, "popSubPage"), "popSubPage failed from restoreSnapshotsPage");
        CHECK(66223, wait_until([&] {
            finish_incubation(w);
            QQuickItem* rp = stack_page(0);
            return stack->property("depth").toInt() == 1
                && rp != nullptr && rp->objectName() == QLatin1String("restorePage") && rp->isEnabled()
                && !pages_moving(w)
                && std::abs(cv->property("contentX").toReal()) <= 1.0;
        }, 5000), "Second Back did not return to restorePage at contentX=0");
    } else {
        // Wide mode: clicking root breadcrumb returns cleanly to depth 2 and restores scrollDuration.
        CHECK(66230, QMetaObject::invokeMethod(w, "navigateToBreadcrumbIndex", Q_ARG(QVariant, 0)),
              "wide navigateToBreadcrumbIndex(0) failed");
        CHECK(66231, wait_until([&] {
            finish_incubation(w);
            return stack->property("depth").toInt() == 2 && !pages_moving(w);
        }, 5000), "wide navigateToBreadcrumbIndex(0) did not settle at depth 2");
        CHECK(66232, cv->property("scrollDuration").toInt() == initial_scroll_duration,
              qPrintable(QStringLiteral("wide breadcrumb scrollDuration=%1 did not restore to %2")
                  .arg(cv->property("scrollDuration").toInt()).arg(initial_scroll_duration)));
        CHECK(66233, QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, 1)),
              "wide switchTab(1) failed");
        CHECK(66234, wait_until([&] {
            finish_incubation(w);
            return w->property("activeTab").toInt() == 1 && stack->property("depth").toInt() == 2
                && !pages_moving(w);
        }, 5000), "wide switchTab(1) did not settle at depth 2");
        CHECK(66235, cv->property("scrollDuration").toInt() == initial_scroll_duration,
              qPrintable(QStringLiteral("wide switchTab(1) scrollDuration=%1 did not stay %2")
                  .arg(cv->property("scrollDuration").toInt()).arg(initial_scroll_duration)));
    }

    return 0;
}

void run_m8_s661_cross_tab_transition_scene(
    QQuickWindow* w,
    QObject*,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString&)
{
    if (const int rc = cross_tab_transition_checks(w, out_path)) {
        smoke_fail("M8-661", rc, QStringLiteral("Issue #661 smoke failed with code %1, see stderr").arg(rc));
        return;
    }
    smoke_finish("M8-661", warnings.get());
}

} // namespace kestic::smoke
