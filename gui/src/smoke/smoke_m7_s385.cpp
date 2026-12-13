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
    CHECK(19031, wait_until([&] {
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
            CHECK(19032, click_ui_item(w, b_row, "restore backup row"), "click backup row failed");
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
    CHECK(19033, wait_until([&] {
        finish_incubation(w);
        return !page->property("deleteMode").toBool() && page->isVisible();
    }, 2000), "Esc did not exit deleteMode while keeping page open");

    // Re-enter deleteMode and select both snapshots.
    QMetaObject::invokeMethod(page, "startDeleteMode");
    CHECK(19034, wait_until([&] {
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
    CHECK(19013, wait_until([&] {
        finish_incubation(w);
        return is_open(dlg) && dlg->property("previewReady").toBool();
    }, 10000), "deleteSnapshotsDialog preview did not finish");

    CHECK(19014, m3::count_visible(w, "deleteAllSnapshotsWarning") == 1,
          "all-snapshots warning missing when deleting all 2 snapshots");
    // V-06: verify `<b>&amp;</b>` in backup name is escaped in LiteralMessage.
    QObject* warn_obj = lookup<QObject>(w, "deleteAllSnapshotsWarning");
    CHECK(19035, warn_obj && warn_obj->property("text").toString().contains(QStringLiteral("&lt;b&gt;")),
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

namespace {

QList<QQuickItem*> visible_snapshot_rows(QQuickWindow* w) {
    QList<QQuickItem*> rows;
    const QList<QObject*> all = m3::objects_named(w, "restoreSnapshotListItem");
    for (QObject* obj : all) {
        if (auto* row = qobject_cast<QQuickItem*>(obj); row && row->isVisible()) {
            rows.append(row);
        }
    }
    return rows;
}

int open_restore_snapshots_page(QQuickWindow* w, const QString& lang) {
    QQuickItem* tab = tab_to_text(
        w, loc(lang, "Restore", "Wiederherstellen").toUtf8().constData(), 30);
    CHECK(19501, tab != nullptr, "Restore tab not found");
    CHECK(19502, click_ui_item(w, tab, "Restore tab"), "switch to Restore tab failed");
    CHECK(19503, wait_until([&] {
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
            CHECK(19504, click_ui_item(w, b_row, "restore backup row"), "click backup row failed");
        }
    }
    CHECK(19505, wait_until([&] {
        finish_incubation(w);
        return m3::count_visible(w, "restoreSnapshotListItem") >= 2;
    }, 8000), "RestoreSnapshotsPage did not load 2 snapshots");
    return 0;
}

int hide_actions_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    if (const int rc = open_restore_snapshots_page(w, lang)) {
        return rc;
    }
    QQuickItem* page = lookup(w, "restoreSnapshotsPage");
    CHECK(19506, page != nullptr, "restoreSnapshotsPage missing");
    QObject* cmp_act = lookup<QObject>(w, "restoreCompareAction");
    QObject* del_act = lookup<QObject>(w, "restoreDeleteSnapshotsAction");
    QObject* ref_act = lookup<QObject>(w, "restoreSnapshotsRefreshAction");
    CHECK(19507, cmp_act && cmp_act->property("visible").toBool() && cmp_act->property("enabled").toBool(),
          "AC (a): restoreCompareAction should be visible and enabled on active RestoreSnapshotsPage");
    CHECK(19508, del_act && del_act->property("visible").toBool() && del_act->property("enabled").toBool(),
          "AC (a): restoreDeleteSnapshotsAction should be visible and enabled on active RestoreSnapshotsPage");
    CHECK(19509, ref_act && ref_act->property("visible").toBool(),
          "AC (a): restoreSnapshotsRefreshAction should be visible");

    // AC (b): open RestoreBrowsePage -> Compare/Delete hide, Refresh remains visible.
    QList<QQuickItem*> rows = visible_snapshot_rows(w);
    CHECK(19510, rows.size() >= 2, "expected at least 2 visible snapshot rows");
    CHECK(19511, click_ui_item(w, rows[0], "snapshot row 0"), "click snapshot row 0 failed");
    CHECK(19512, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "restoreBrowsePage") != nullptr;
    }, 8000), "restoreBrowsePage did not open");
    CHECK(19513, !cmp_act->property("visible").toBool(),
          "AC (b): restoreCompareAction stayed visible while RestoreBrowsePage is open");
    CHECK(19514, !del_act->property("visible").toBool(),
          "AC (b): restoreDeleteSnapshotsAction stayed visible while RestoreBrowsePage is open");
    CHECK(19515, ref_act->property("visible").toBool(),
          "AC (b): restoreSnapshotsRefreshAction hid while RestoreBrowsePage is open");
    QQuickItem* search_field = lookup(w, "snapshotSearchField");
    CHECK(19535, search_field != nullptr, "snapshotSearchField missing");
    const bool wide = !w->property("narrowMode").toBool();
    if (wide) {
        CHECK(19536, search_field->isVisible(),
              "AC (b): snapshotSearchField hid in wide mode while RestoreBrowsePage is open");
    }
    CHECK_RC(shot(w, out_path, 19516));

    // AC (a): returning via Esc restores Compare and Delete.
    send_key(w, Qt::Key_Escape);
    CHECK(19517, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "restoreBrowsePage") == nullptr
            && cmp_act->property("visible").toBool()
            && del_act->property("visible").toBool();
    }, 5000), "AC (a): returning from RestoreBrowsePage did not restore Compare/Delete actions");

    // AC (b): open RestoreSearchPage -> Compare/Delete hide, Refresh (and Search in wide) remain visible.
    QMetaObject::invokeMethod(page, "searchRequested",
        Q_ARG(QVariant, page->property("backupId")),
        Q_ARG(QVariant, QVariant(QStringLiteral("a.bin"))));
    CHECK(19518, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "restoreSearchPage") != nullptr;
    }, 8000), "restoreSearchPage did not open");
    CHECK(19519, !cmp_act->property("visible").toBool() && !del_act->property("visible").toBool()
          && ref_act->property("visible").toBool() && (!wide || search_field->isVisible()),
          "AC (b): Compare/Delete did not hide or Refresh/Search hid while RestoreSearchPage is open");
    QMetaObject::invokeMethod(w, "popSubPage");
    CHECK(19520, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "restoreSearchPage") == nullptr
            && cmp_act->property("visible").toBool()
            && del_act->property("visible").toBool();
    }, 5000), "popSubPage from RestoreSearchPage failed");

    // AC (b) & (c): open RestoreBrowsePage, then trigger context-menu Compare while Browse is open
    // -> closes RestoreBrowsePage and opens RestoreComparePage; Compare/Delete stay hidden.
    rows = visible_snapshot_rows(w);
    CHECK(19537, click_ui_item(w, rows[0], "snapshot row 0"), "open browse before compare failed");
    CHECK(19538, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "restoreBrowsePage") != nullptr;
    }, 8000), "restoreBrowsePage did not open before compare");
    QMetaObject::invokeMethod(page, "openSnapshotMenu",
        Q_ARG(QVariant, QVariant::fromValue(rows[0])), Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QVariant()));
    QObject* cmp_item = lookup<QObject>(w, "compareWithPreviousMenuItem");
    CHECK(19521, cmp_item && cmp_item->property("enabled").toBool(), "compareWithPreviousMenuItem disabled");
    QMetaObject::invokeMethod(cmp_item, "triggered");
    CHECK(19522, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "restoreBrowsePage") == nullptr && lookup(w, "restoreComparePage") != nullptr;
    }, 8000), "AC (c): context-menu Compare did not replace RestoreBrowsePage with RestoreComparePage");
    CHECK(19523, !cmp_act->property("visible").toBool() && !del_act->property("visible").toBool()
          && ref_act->property("visible").toBool() && (!wide || search_field->isVisible()),
          "AC (b): Compare/Delete did not hide or Refresh/Search hid while RestoreComparePage is open");

    // AC (c): context menu Delete while RestoreBrowsePage is open closes the sub-page without stealing focus.
    QMetaObject::invokeMethod(w, "popSubPage");
    CHECK(19534, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "restoreComparePage") == nullptr;
    }, 5000), "popSubPage from RestoreComparePage failed");
    rows = visible_snapshot_rows(w);
    CHECK(19524, click_ui_item(w, rows[0], "snapshot row 0"), "re-open browse failed");
    CHECK(19525, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "restoreBrowsePage") != nullptr;
    }, 8000), "restoreBrowsePage did not re-open");
    QMetaObject::invokeMethod(page, "openSnapshotMenu",
        Q_ARG(QVariant, QVariant::fromValue(rows[0])), Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QVariant()));
    QObject* del_item = lookup<QObject>(w, "deleteSnapshotMenuItem");
    CHECK(19526, del_item && del_item->property("enabled").toBool(), "deleteSnapshotMenuItem disabled");
    QMetaObject::invokeMethod(del_item, "triggered");
    QObject* dlg = lookup<QObject>(w, "deleteSnapshotsDialog");
    CHECK(19527, dlg && wait_until([&] {
        finish_incubation(w);
        return lookup(w, "restoreBrowsePage") == nullptr && is_open(dlg);
    }, 5000), "AC (c): context-menu Delete did not close RestoreBrowsePage");
    QCoreApplication::processEvents();
    QQuickItem* focus_after_del = w->activeFocusItem();
    CHECK(19539, !focus_after_del || focus_after_del->objectName() != QLatin1String("restoreSnapshotListItem"),
          "AC (c): popSubPage stole focus back to restoreSnapshotListItem behind deleteSnapshotsDialog");
    send_key(w, Qt::Key_Return);
    QCoreApplication::processEvents();
    CHECK(19540, lookup(w, "restoreBrowsePage") == nullptr,
          "AC (c): Key_Return behind deleteSnapshotsDialog re-opened RestoreBrowsePage");
    if (is_open(dlg)) {
        send_key(w, Qt::Key_Escape);
        CHECK(19528, wait_until([&] {
            finish_incubation(w);
            return is_closed(dlg);
        }, 3000), "deleteSnapshotsDialog did not close on Esc");
    }

    // AC (c): startDeleteMode and startCompare while RestoreBrowsePage is open pop it; drill-down clears modes.
    rows = visible_snapshot_rows(w);
    CHECK(19529, click_ui_item(w, rows[0], "snapshot row 0"), "open browse for mode check failed");
    CHECK(19530, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "restoreBrowsePage") != nullptr;
    }, 8000), "restoreBrowsePage did not open for mode check");
    QMetaObject::invokeMethod(page, "startDeleteMode");
    CHECK(19531, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "restoreBrowsePage") == nullptr && page->property("deleteMode").toBool();
    }, 5000), "AC (c): startDeleteMode did not close RestoreBrowsePage");

    // Drill-down via context menu Browse clears deleteMode.
    rows = visible_snapshot_rows(w);
    QMetaObject::invokeMethod(page, "openSnapshotMenu",
        Q_ARG(QVariant, QVariant::fromValue(rows[0])), Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QVariant()));
    QObject* browse_item = lookup<QObject>(w, "browseSnapshotMenuItem");
    CHECK(19532, browse_item != nullptr, "browseSnapshotMenuItem missing");
    QMetaObject::invokeMethod(browse_item, "triggered");
    CHECK(19533, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "restoreBrowsePage") != nullptr && !page->property("deleteMode").toBool();
    }, 8000), "AC (c): drill-down did not clear deleteMode");

    // startCompare while RestoreBrowsePage is open pops it; drill-down clears compareMode & compareSnapshotCheck.
    QMetaObject::invokeMethod(page, "startCompare");
    CHECK(19541, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "restoreBrowsePage") == nullptr
            && page->property("compareMode").toBool()
            && m3::count_visible(w, "compareSnapshotCheck") >= 2;
    }, 5000), "AC (c): startCompare did not close RestoreBrowsePage");
    rows = visible_snapshot_rows(w);
    QMetaObject::invokeMethod(page, "openSnapshotMenu",
        Q_ARG(QVariant, QVariant::fromValue(rows[0])), Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QVariant()));
    QMetaObject::invokeMethod(browse_item, "triggered");
    CHECK(19542, wait_until([&] {
        finish_incubation(w);
        return lookup(w, "restoreBrowsePage") != nullptr
            && !page->property("compareMode").toBool()
            && m3::count_visible(w, "compareSnapshotCheck") == 0;
    }, 8000), "AC (c): drill-down did not clear compareMode");

    return 0;
}

} // namespace

void run_m8_s577_hide_actions_scene(
    QQuickWindow* w,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang)
{
    if (const int rc = hide_actions_checks(w, lang, out_path)) {
        smoke_fail("M8", rc, QStringLiteral("AC-M8-577 failed with code %1, see stderr").arg(rc));
        return;
    }
    smoke_finish("M8", warnings.get());
}

} // namespace kestic::smoke
