// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_layout_invariants.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"

#include <QAbstractItemModel>
#include <QMetaObject>
#include <QQuickItem>
#include <QQuickWindow>
#include <QVariant>
#include <memory>

namespace kestic::smoke {

namespace {

using m3::loc;

int m15_747_run_maintenance_checks(
    QQuickWindow* w,
    QObject* backend,
    const QString& out_path,
    const QString& lang)
{
    CHECK(27401, wait_until([&] { return child_item(w, "overviewPage") != nullptr; }, 5000),
          "overviewPage did not appear");
    CHECK(27402, backend != nullptr, "appBackend missing");
    CHECK(27403, wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000),
          "first destinationId missing");

    const QString dest_id = destination_id_at(w, 0);
    const QString bid = a11y::backup_id(w, QStringLiteral("Home"));
    CHECK(27404, !bid.isEmpty(), "Home backup_id missing");

    QObject* runs_model = child_object(w, "runsModel");
    CHECK(27405, runs_model != nullptr, "runsModel missing");
    auto* runs_item_model = qobject_cast<QAbstractItemModel*>(runs_model);
    CHECK(27406, runs_item_model != nullptr, "runsModel is not QAbstractItemModel");
    const int runs_before = runs_item_model->rowCount();

    // (a) Open DestinationDetailPage and verify permanent Run Maintenance Now... button.
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    CHECK(27407, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && lookup(w, "destinationDetailPage") != nullptr;
    }, 5000), "destinationDetailPage did not appear");

    QQuickItem* maint_btn = lookup(w, "runDestinationMaintenanceButton");
    CHECK(27408, maint_btn != nullptr && maint_btn->isVisible() && maint_btn->isEnabled(),
          "AC-M15-747-1 (a) runDestinationMaintenanceButton visible and enabled");
    const QString expected_btn = loc(lang, "Run Maintenance Now\u2026", "Wartung jetzt ausf\u00fchren\u2026");
    CHECK_EQ(27409, maint_btn->property("text").toString(), expected_btn,
             "AC-M15-747-1 (a) button label");
    CHECK(27410, m3::accessible_name(maint_btn).contains(expected_btn),
          "AC-M15-747-1 (a) button Accessible.name");

    // Verify no duplicate Accessible.name on DestinationDetailPage even when pendingForgetCount > 0.
    const QStringList dup_names = a11y::names_shown_twice(w, QStringLiteral("destinationDetailPage"));
    CHECK(27435, dup_names.isEmpty(),
          "AC-M6-41-8 (a) no duplicate Accessible.name on destinationDetailPage with pendingForgetCount > 0");

    const QString layout_mode = w->width() < 600 ? QStringLiteral("narrow") : QStringLiteral("wide");
    LayoutInvariantOptions page_opts;
    page_opts.screen_name = QStringLiteral("destinationDetailPage");
    page_opts.layout_mode = layout_mode;
    page_opts.lang = lang;
    CHECK_RC(assert_window_layout_invariants(w, page_opts, 27411));

    // (b) Trigger permanent button -> shared runMaintenanceDialog opens with preview & consequence.
    show_on_page(w, "destinationDetailPage", maint_btn);
    CHECK(27412, click_ui_item(w, maint_btn, "runDestinationMaintenanceButton"),
          "failed to click runDestinationMaintenanceButton");

    QObject* dlg = lookup<QObject>(w, "runMaintenanceDialog");
    CHECK(27413, dlg != nullptr && wait_until([&] { return dlg->property("opened").toBool(); }, 5000),
          "AC-M15-747-1 (b) runMaintenanceDialog did not open from permanent button");
    a11y::settle(w);

    // Cancel must have initial activeFocus.
    QQuickItem* focused = w->activeFocusItem();
    CHECK(27436, focused != nullptr && m3::accessible_name(focused).contains(loc(lang, "Cancel", "Abbrechen")),
          "AC-M15-747-1 (b) Cancel button must hold initial focus");

    QObject* confirm_act = lookup<QObject>(w, "confirmRunMaintenanceAction");
    CHECK(27414, confirm_act != nullptr && wait_until([&] {
        return confirm_act->property("enabled").toBool();
    }, 30000), "AC-M15-747-1 (b) maintenance dry-run preview did not settle");

    QQuickItem* dlg_content = dlg->property("contentItem").value<QQuickItem*>();
    CHECK(27415, has_visible_text(dlg_content, loc(lang, "cannot be undone", "nicht r\u00fcckg\u00e4ngig")),
          "AC-M15-747-1 (b) consequence text states cannot be undone");
    CHECK(27416, has_visible_text(dlg_content, loc(lang, "pending retention", "Aufbewahrungs-Bereinigung")),
          "AC-M15-747-1 (b) pending retention cleanup notice visible");

    QQuickItem* preview_lbl = lookup(w, "runMaintenancePreviewSummaryLabel");
    CHECK(27437, preview_lbl != nullptr && preview_lbl->isVisible()
        && preview_lbl->property("text").toString().contains(loc(lang, "Space to free:", "Frei werdender Speicher:")),
          "AC-M15-747-1 (b) runMaintenancePreviewSummaryLabel shows prune dry-run summary");

    LayoutInvariantOptions dlg_opts;
    dlg_opts.screen_name = QStringLiteral("runMaintenanceDialog");
    dlg_opts.layout_mode = layout_mode;
    dlg_opts.lang = lang;
    CHECK_RC(assert_window_layout_invariants(w, dlg_opts, 27417));

    CHECK_RC(shot(w, out_path, 27418));

    // Pressing Return on focused Cancel closes dialog and starts no run.
    send_key(w, Qt::Key_Return);
    CHECK(27422, wait_until([&] { return !dlg->property("visible").toBool(); }, 5000),
          "AC-M15-747-1 (b) runMaintenanceDialog did not close on Return");
    CHECK(27423, runs_item_model->rowCount() == runs_before,
          "AC-M15-747-1 (b) cancelling runMaintenanceDialog must not start a run");

    // Reopen to test Show Command and Escape layering.
    CHECK(27439, click_ui_item(w, maint_btn, "runDestinationMaintenanceButton"),
          "failed to reopen runDestinationMaintenanceButton");
    CHECK(27440, wait_until([&] { return dlg->property("opened").toBool(); }, 5000),
          "runMaintenanceDialog did not reopen");

    // Show Command inside dialog opens ShowCommandDialog with forget, prune, and check.
    QObject* cmd_act = lookup<QObject>(w, "runMaintenanceShowCommandAction");
    CHECK(27419, cmd_act != nullptr, "runMaintenanceShowCommandAction missing");
    QMetaObject::invokeMethod(cmd_act, "trigger");
    QObject* cmd_dlg = lookup<QObject>(w, "showCommandDialog");
    CHECK(27420, cmd_dlg != nullptr && wait_until([&] { return cmd_dlg->property("opened").toBool(); }, 5000),
          "AC-M15-747-1 (b) showCommandDialog did not open");
    const QString cmd_text = cmd_dlg->property("cmdText").toString();
    CHECK(27434, cmd_text.contains(QLatin1String("forget"))
        && cmd_text.contains(QLatin1String("prune"))
        && cmd_text.contains(QLatin1String("check")),
          "AC-M15-747-1 (b) showCommandDialog lists forget, prune, and check commands");
    a11y::settle(w);
    send_key(w, Qt::Key_Escape);
    CHECK(27421, wait_until([&] { return !cmd_dlg->property("opened").toBool(); }, 5000),
          "showCommandDialog did not close on Escape");
    CHECK(27438, dlg->property("visible").toBool(),
          "runMaintenanceDialog stayed open when showCommandDialog closed on Escape");

    a11y::settle(w);
    send_key(w, Qt::Key_Escape);
    CHECK(27441, wait_until([&] { return !dlg->property("visible").toBool(); }, 5000),
          "runMaintenanceDialog did not close on Escape");

    // (b) pendingForgetCount banner action also opens shared runMaintenanceDialog.
    QObject* banner_act = lookup<QObject>(w, "runDestinationMaintenanceAction");
    CHECK(27424, banner_act != nullptr && banner_act->property("enabled").toBool(),
          "runDestinationMaintenanceAction missing or disabled");
    QMetaObject::invokeMethod(banner_act, "trigger");
    CHECK(27425, wait_until([&] { return dlg->property("opened").toBool(); }, 5000),
          "AC-M15-747-1 (b) runMaintenanceDialog did not open from pendingForget banner");
    a11y::settle(w);
    send_key(w, Qt::Key_Escape);
    CHECK(27426, wait_until([&] { return !dlg->property("visible").toBool(); }, 5000),
          "runMaintenanceDialog did not close on Escape after banner trigger");

    // (b) BackupFullConfigPage button also opens shared runMaintenanceDialog and confirming starts maintenance.
    QMetaObject::invokeMethod(w, "openBackupFullConfigPage", Q_ARG(QVariant, bid));
    CHECK(27427, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && lookup(w, "backupFullConfigPage") != nullptr;
    }, 5000), "backupFullConfigPage did not appear");

    QQuickItem* full_cfg_btn = lookup(w, "fullConfigRunMaintenanceButton");
    CHECK(27428, full_cfg_btn != nullptr && full_cfg_btn->isVisible() && full_cfg_btn->isEnabled(),
          "fullConfigRunMaintenanceButton visible and enabled");
    show_on_page(w, "backupFullConfigPage", full_cfg_btn);
    CHECK(27429, click_ui_item(w, full_cfg_btn, "fullConfigRunMaintenanceButton"),
          "failed to click fullConfigRunMaintenanceButton");
    CHECK(27430, wait_until([&] { return dlg->property("visible").toBool(); }, 5000),
          "AC-M15-747-1 (b) runMaintenanceDialog did not open from BackupFullConfigPage");
    CHECK(27431, wait_until([&] { return confirm_act->property("enabled").toBool(); }, 30000),
          "confirmRunMaintenanceAction did not enable");
    QMetaObject::invokeMethod(confirm_act, "trigger");
    CHECK(27432, wait_until([&] { return !dlg->property("visible").toBool(); }, 5000),
          "runMaintenanceDialog did not close on confirm");
    CHECK(27433, wait_until([&] { return runs_item_model->rowCount() > runs_before; }, 30000),
          "AC-M15-747-1 (b) confirming runMaintenanceDialog must start a maintenance run");

    return 0;
}

} // namespace

void run_m15_747_run_maintenance_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang)
{
    if (int rc = m15_747_run_maintenance_checks(w, backend, out_path, lang); rc != 0) {
        smoke_fail("M15-747", rc, QStringLiteral("M15-747 run maintenance check failed"));
        return;
    }
    smoke_finish("M15-747", warnings.get());
}

} // namespace kestic::smoke
