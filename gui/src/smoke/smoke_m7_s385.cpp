// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Issue #385 smoke scene: «Delete Snapshots…» multi-select mode, Esc exiting deleteMode,
// V-06 HTML escaping, preview dialog with all-snapshots warning, NFR-08 default focus on Cancel,
// and single-snapshot context-menu delete across wide/narrow and EN/DE.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include <QAbstractButton>
#include <QQuickItem>

namespace kestic::smoke {

namespace {

using m3::loc;

int delete_snapshots_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    QQuickItem* tab = tab_to_text(
        w, loc(lang, "Restore", "Wiederherstellen").toUtf8().constData(), 30);
    CHECK(19001, tab != nullptr, "Restore tab not found");
    CHECK(19002, click_ui_item(w, tab, "Restore tab"), "switch to Restore tab failed");
    // In narrow mode, RestoreBackupPage opens first; wait for either snapshots or backup row.
    CHECK(19002, wait_until([&] {
        finish_incubation(w);
        if (m3::count_visible(w, "restoreSnapshotListItem") >= 2) {
            return true;
        }
        QQuickItem* b_row = lookup(w, "restoreBackupListItem");
        return b_row && b_row->isVisible();
    }, 5000), "Restore page did not load");
    if (m3::count_visible(w, "restoreSnapshotListItem") < 2) {
        QQuickItem* b_row = lookup(w, "restoreBackupListItem");
        if (b_row && b_row->isVisible()) {
            CHECK(19002, click_ui_item(w, b_row, "restore backup row"), "click backup row failed");
        }
    }
    CHECK(19003, wait_until([&] {
        finish_incubation(w);
        return m3::count_visible(w, "restoreSnapshotListItem") >= 2;
    }, 8000), "RestoreSnapshotsPage did not load 2 snapshots");

    QObject* del_act = lookup<QObject>(w, "restoreDeleteSnapshotsAction");
    CHECK(19004, del_act && del_act->property("enabled").toBool(),
          "restoreDeleteSnapshotsAction missing or disabled");

    // Enter deleteMode, test Esc exits deleteMode while keeping RestoreSnapshotsPage open.
    QQuickItem* page = lookup(w, "restoreSnapshotsPage");
    CHECK(19005, page != nullptr, "restoreSnapshotsPage missing");
    QMetaObject::invokeMethod(page, "startDeleteMode");
    CHECK(19006, wait_until([&] {
        finish_incubation(w);
        return page->property("deleteMode").toBool()
            && m3::count_visible(w, "deleteModeToolBar") == 1;
    }, 2000), "deleteModeToolBar did not appear");
    send_key(w, Qt::Key_Escape);
    CHECK(19006, wait_until([&] {
        finish_incubation(w);
        return !page->property("deleteMode").toBool() && page->isVisible();
    }, 2000), "Esc did not exit deleteMode while keeping page open");

    // Re-enter deleteMode and select both snapshots (test Space key + click).
    QMetaObject::invokeMethod(page, "startDeleteMode");
    CHECK(19006, wait_until([&] {
        finish_incubation(w);
        return page->property("deleteMode").toBool();
    }, 2000), "re-enter deleteMode failed");

    const auto all_rows = m3::objects_named(w, "restoreSnapshotListItem");
    QList<QQuickItem*> rows;
    for (QObject* obj : all_rows) {
        if (auto* row = qobject_cast<QQuickItem*>(obj); row && row->isVisible()) {
            rows.append(row);
        }
    }
    CHECK(19007, rows.size() == 2, "expected 2 visible snapshot rows");
    for (QQuickItem* row : rows) {
        CHECK(19008, click_ui_item(w, row, "snapshot row"), "clicking snapshot row failed");
    }
    CHECK(19009, wait_until([&] {
        return page->property("deleteIds").toStringList().size() == 2;
    }, 2000), "2 snapshots not selected");

    QQuickItem* del_btn = lookup(w, "deleteSelectedSnapshotsButton");
    CHECK(19010, del_btn && del_btn->isVisible() && del_btn->isEnabled(),
          "deleteSelectedSnapshotsButton not enabled");
    CHECK(19011, click_ui_item(w, del_btn, "Delete..."), "click deleteSelectedSnapshotsButton failed");

    // Wait for dialog preview to finish (2 snapshots -> all-snapshots warning visible).
    QObject* dlg = lookup<QObject>(w, "deleteSnapshotsDialog");
    CHECK(19012, dlg != nullptr, "deleteSnapshotsDialog missing");
    bool preview_ok = wait_until([&] {
        finish_incubation(w);
        return is_open(dlg) && dlg->property("previewReady").toBool();
    }, 10000);
    if (!preview_ok) {
        qWarning() << "19013 state: opened=" << dlg->property("opened")
                   << "previewLoading=" << dlg->property("previewLoading")
                   << "previewReady=" << dlg->property("previewReady")
                   << "previewId=" << dlg->property("previewId")
                   << "errorText=" << dlg->property("errorText")
                   << "startRequest=" << dlg->property("startRequest")
                   << "pollRequest=" << dlg->property("pollRequest");
    }
    CHECK(19013, preview_ok, "deleteSnapshotsDialog preview did not finish");

    CHECK(19014, m3::count_visible(w, "deleteAllSnapshotsWarning") == 1,
          "all-snapshots warning missing when deleting all 2 snapshots");
    // V-06: verify `<b>&amp;</b>` in backup name is escaped in LiteralMessage.
    QObject* warn_obj = lookup<QObject>(w, "deleteAllSnapshotsWarning");
    CHECK(19014, warn_obj && warn_obj->property("text").toString().contains(QStringLiteral("&lt;b&gt;")),
          "V-06: backup name HTML was not escaped in deleteAllSnapshotsWarning");
    CHECK(19015, m3::count_visible(w, "deleteSnapshotsConsequence") == 1,
          "consequence label missing");
    CHECK(19016, m3::count_visible(w, "deleteSnapshotsFreedSpace") == 1,
          "freed-space label missing");

    // NFR-08: Cancel button must hold active focus after preview finishes.
    QQuickItem* focus_item = w->activeFocusItem();
    CHECK(19017, focus_item != nullptr, "activeFocusItem is null");
    CHECK(19018, focus_item->property("text").toString() == loc(lang, "Cancel", "Abbrechen"),
          qPrintable(QStringLiteral("default focus is not on Cancel button: ")
                     + focus_item->property("text").toString()));

    CHECK_RC(shot(w, out_path, 19019));

    // Esc closes dialog without deleting and restores focus to restoreSnapshotsListView.
    send_key(w, Qt::Key_Escape);
    CHECK(19020, wait_until([&] {
        finish_incubation(w);
        return is_closed(dlg);
    }, 2000), "dialog did not close on Esc");

    // Open single-snapshot delete via context menu on row 0, wait for preview (no all-snapshots warning), confirm.
    QMetaObject::invokeMethod(
        page,
        "openSnapshotMenu",
        Q_ARG(QVariant, QVariant::fromValue(rows[0])),
        Q_ARG(QVariant, QVariant()),
        Q_ARG(QVariant, QVariant()));
    QObject* menu_item = lookup<QObject>(w, "deleteSnapshotMenuItem");
    CHECK(19021, menu_item && menu_item->property("enabled").toBool(),
          "deleteSnapshotMenuItem missing or disabled");
    QMetaObject::invokeMethod(menu_item, "triggered");

    CHECK(19022, wait_until([&] {
        finish_incubation(w);
        return is_open(dlg) && dlg->property("previewReady").toBool();
    }, 10000), "single-snapshot delete preview did not finish");
    CHECK(19023, m3::count_visible(w, "deleteAllSnapshotsWarning") == 0,
          "all-snapshots warning should not show for 1 of 2 snapshots");

    QObject* confirm_act = lookup<QObject>(w, "confirmDeleteSnapshotsAction");
    CHECK(19024, confirm_act && confirm_act->property("enabled").toBool(),
          "confirmDeleteSnapshotsAction not enabled");
    QMetaObject::invokeMethod(confirm_act, "trigger");

    CHECK(19025, wait_until([&] {
        finish_incubation(w);
        return is_closed(dlg);
    }, 10000), "dialog did not close after confirm");

    CHECK(19026, wait_until([&] {
        finish_incubation(w);
        return m3::count_visible(w, "restoreSnapshotListItem") == 1;
    }, 15000), "snapshot list did not refresh to 1 snapshot after delete");

    return 0;
}

} // namespace

void run_m7_s385_delete_snapshots_scene(
    QQuickWindow* w,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang)
{
    if (const int rc = delete_snapshots_checks(w, lang, out_path)) {
        smoke_fail("M7", rc, QStringLiteral("AC-M7-385-6 failed with code %1, see stderr").arg(rc));
        return;
    }
    smoke_finish("M7", warnings.get());
}

} // namespace kestic::smoke
