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
    CHECK(24701, wait_until([&] { return child_item(w, "overviewPage") != nullptr; }, 5000),
          "overviewPage did not appear");
    CHECK(24702, backend != nullptr, "appBackend missing");
    CHECK(24703, wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000),
          "first destinationId missing");

    const QString dest_id = destination_id_at(w, 0);
    const QString bid = a11y::backup_id(w, QStringLiteral("Home"));
    CHECK(24704, !bid.isEmpty(), "Home backup_id missing");

    QObject* runs_model = child_object(w, "runsModel");
    CHECK(24705, runs_model != nullptr, "runsModel missing");
    auto* runs_item_model = qobject_cast<QAbstractItemModel*>(runs_model);
    CHECK(24706, runs_item_model != nullptr, "runsModel is not QAbstractItemModel");
    const int runs_before = runs_item_model->rowCount();

    // (a) Open DestinationDetailPage and verify permanent Run Maintenance Now... button.
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    CHECK(24707, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && lookup(w, "destinationDetailPage") != nullptr;
    }, 5000), "destinationDetailPage did not appear");

    QQuickItem* maint_btn = lookup(w, "runDestinationMaintenanceButton");
    CHECK(24708, maint_btn != nullptr && maint_btn->isVisible() && maint_btn->isEnabled(),
          "AC-M15-747-1 (a) runDestinationMaintenanceButton visible and enabled");
    const QString expected_btn = loc(lang, "Run Maintenance Now\u2026", "Wartung jetzt ausf\u00fchren\u2026");
    CHECK_EQ(24709, maint_btn->property("text").toString(), expected_btn,
             "AC-M15-747-1 (a) button label");
    CHECK(24710, m3::accessible_name(maint_btn).contains(expected_btn),
          "AC-M15-747-1 (a) button Accessible.name");

    // Verify no duplicate Accessible.name on DestinationDetailPage even when pendingForgetCount > 0.
    const QStringList dup_names = a11y::names_shown_twice(w, QStringLiteral("destinationDetailPage"));
    CHECK(24735, dup_names.isEmpty(),
          "AC-M6-41-8 (a) no duplicate Accessible.name on destinationDetailPage with pendingForgetCount > 0");

    const QString layout_mode = w->width() < 600 ? QStringLiteral("narrow") : QStringLiteral("wide");
    LayoutInvariantOptions page_opts;
    page_opts.screen_name = QStringLiteral("destinationDetailPage");
    page_opts.layout_mode = layout_mode;
    page_opts.lang = lang;
    CHECK_RC(assert_window_layout_invariants(w, page_opts, 24711));

    // (b) Trigger permanent button -> shared runMaintenanceDialog opens with preview & consequence.
    show_on_page(w, "destinationDetailPage", maint_btn);
    CHECK(24712, click_ui_item(w, maint_btn, "runDestinationMaintenanceButton"),
          "failed to click runDestinationMaintenanceButton");

    QObject* dlg = lookup<QObject>(w, "runMaintenanceDialog");
    CHECK(24713, dlg != nullptr && wait_until([&] { return dlg->property("opened").toBool(); }, 5000),
          "AC-M15-747-1 (b) runMaintenanceDialog did not open from permanent button");
    a11y::settle(w);

    // Cancel must have initial activeFocus.
    QQuickItem* focused = w->activeFocusItem();
    CHECK(24736, focused != nullptr && m3::accessible_name(focused).contains(loc(lang, "Cancel", "Abbrechen")),
          "AC-M15-747-1 (b) Cancel button must hold initial focus");

    QObject* confirm_act = lookup<QObject>(w, "confirmRunMaintenanceAction");
    CHECK(24714, confirm_act != nullptr && wait_until([&] {
        return confirm_act->property("enabled").toBool();
    }, 30000), "AC-M15-747-1 (b) maintenance dry-run preview did not settle");

    QQuickItem* dlg_content = dlg->property("contentItem").value<QQuickItem*>();
    CHECK(24715, has_visible_text(dlg_content, loc(lang, "cannot be undone", "nicht r\u00fcckg\u00e4ngig")),
          "AC-M15-747-1 (b) consequence text states cannot be undone");
    CHECK(24716, has_visible_text(dlg_content, loc(lang, "pending retention", "Aufbewahrungs-Bereinigung")),
          "AC-M15-747-1 (b) pending retention cleanup notice visible");

    QQuickItem* preview_lbl = lookup(w, "runMaintenancePreviewSummaryLabel");
    CHECK(24737, preview_lbl != nullptr && preview_lbl->isVisible()
        && preview_lbl->property("text").toString().contains(loc(lang, "Space to free:", "Frei werdender Speicher:")),
          "AC-M15-747-1 (b) runMaintenancePreviewSummaryLabel shows prune dry-run summary");

    LayoutInvariantOptions dlg_opts;
    dlg_opts.screen_name = QStringLiteral("runMaintenanceDialog");
    dlg_opts.layout_mode = layout_mode;
    dlg_opts.lang = lang;
    CHECK_RC(assert_window_layout_invariants(w, dlg_opts, 24717));

    CHECK_RC(shot(w, out_path, 24718));

    // Pressing Return on focused Cancel closes dialog and starts no run.
    send_key(w, Qt::Key_Return);
    CHECK(24722, wait_until([&] { return !dlg->property("visible").toBool(); }, 5000),
          "AC-M15-747-1 (b) runMaintenanceDialog did not close on Return");
    CHECK(24723, runs_item_model->rowCount() == runs_before,
          "AC-M15-747-1 (b) cancelling runMaintenanceDialog must not start a run");

    // Reopen to test Show Command and Escape layering.
    CHECK(24739, click_ui_item(w, maint_btn, "runDestinationMaintenanceButton"),
          "failed to reopen runDestinationMaintenanceButton");
    CHECK(24740, wait_until([&] { return dlg->property("opened").toBool(); }, 5000),
          "runMaintenanceDialog did not reopen");

    // Show Command inside dialog opens ShowCommandDialog with forget, prune, and check.
    QObject* cmd_act = lookup<QObject>(w, "runMaintenanceShowCommandAction");
    CHECK(24719, cmd_act != nullptr, "runMaintenanceShowCommandAction missing");
    QMetaObject::invokeMethod(cmd_act, "trigger");
    QObject* cmd_dlg = lookup<QObject>(w, "showCommandDialog");
    CHECK(24720, cmd_dlg != nullptr && wait_until([&] { return cmd_dlg->property("opened").toBool(); }, 5000),
          "AC-M15-747-1 (b) showCommandDialog did not open");
    const QString cmd_text = cmd_dlg->property("cmdText").toString();
    CHECK(24734, cmd_text.contains(QLatin1String("forget"))
        && cmd_text.contains(QLatin1String("prune"))
        && cmd_text.contains(QLatin1String("check")),
          "AC-M15-747-1 (b) showCommandDialog lists forget, prune, and check commands");
    a11y::settle(w);
    send_key(w, Qt::Key_Escape);
    CHECK(24721, wait_until([&] { return !cmd_dlg->property("opened").toBool(); }, 5000),
          "showCommandDialog did not close on Escape");
    CHECK(24738, dlg->property("visible").toBool(),
          "runMaintenanceDialog stayed open when showCommandDialog closed on Escape");

    a11y::settle(w);
    send_key(w, Qt::Key_Escape);
    CHECK(24741, wait_until([&] { return !dlg->property("visible").toBool(); }, 5000),
          "runMaintenanceDialog did not close on Escape");

    // (b) pendingForgetCount banner action also opens shared runMaintenanceDialog.
    QObject* banner_act = lookup<QObject>(w, "runDestinationMaintenanceAction");
    CHECK(24724, banner_act != nullptr && banner_act->property("enabled").toBool(),
          "runDestinationMaintenanceAction missing or disabled");
    QMetaObject::invokeMethod(banner_act, "trigger");
    CHECK(24725, wait_until([&] { return dlg->property("opened").toBool(); }, 5000),
          "AC-M15-747-1 (b) runMaintenanceDialog did not open from pendingForget banner");
    a11y::settle(w);
    send_key(w, Qt::Key_Escape);
    CHECK(24726, wait_until([&] { return !dlg->property("visible").toBool(); }, 5000),
          "runMaintenanceDialog did not close on Escape after banner trigger");

    // (b) BackupFullConfigPage button also opens shared runMaintenanceDialog and confirming starts maintenance.
    QMetaObject::invokeMethod(w, "openBackupFullConfigPage", Q_ARG(QVariant, bid));
    CHECK(24727, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && lookup(w, "backupFullConfigPage") != nullptr;
    }, 5000), "backupFullConfigPage did not appear");

    QQuickItem* full_cfg_btn = lookup(w, "fullConfigRunMaintenanceButton");
    CHECK(24728, full_cfg_btn != nullptr && full_cfg_btn->isVisible() && full_cfg_btn->isEnabled(),
          "fullConfigRunMaintenanceButton visible and enabled");
    show_on_page(w, "backupFullConfigPage", full_cfg_btn);
    CHECK(24729, click_ui_item(w, full_cfg_btn, "fullConfigRunMaintenanceButton"),
          "failed to click fullConfigRunMaintenanceButton");
    CHECK(24730, wait_until([&] { return dlg->property("visible").toBool(); }, 5000),
          "AC-M15-747-1 (b) runMaintenanceDialog did not open from BackupFullConfigPage");
    CHECK(24731, wait_until([&] { return confirm_act->property("enabled").toBool(); }, 30000),
          "confirmRunMaintenanceAction did not enable");
    QMetaObject::invokeMethod(confirm_act, "trigger");
    CHECK(24732, wait_until([&] { return !dlg->property("visible").toBool(); }, 5000),
          "runMaintenanceDialog did not close on confirm");
    CHECK(24733, wait_until([&] { return runs_item_model->rowCount() > runs_before; }, 30000),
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
