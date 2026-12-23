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

QQuickItem* find_visual_child_named(QQuickItem* root, QLatin1String name) {
    if (!root) {
        return nullptr;
    }
    if (root->objectName() == name) {
        return root;
    }
    const QList<QQuickItem*> children = root->childItems();
    for (QQuickItem* child : children) {
        if (QQuickItem* found = find_visual_child_named(child, name)) {
            return found;
        }
    }
    return nullptr;
}

int check_v06_dialog_plain_text_and_preview_unlock(
    QQuickWindow* w,
    QObject* backend,
    const QString& dest_id,
    const QString& bid,
    QObject* dlg,
    QObject* confirm_act,
    QObject* cmd_act,
    QObject* cmd_dlg,
    const QString& lang)
{
    // Issue #772 (#747): Preview failure must NOT permanently disable Confirm.
    CHECK(27442, wait_until([&] {
        return !backend->property("maintenance_preview_loading").toBool();
    }, 30000), "maintenance preview did not finish loading");
    QMetaObject::invokeMethod(
        backend,
        "maintenancePreviewReady",
        Q_ARG(QString, dest_id),
        Q_ARG(QString, QString()),
        Q_ARG(QString, QStringLiteral("Preview timed out")));
    CHECK(27443, wait_until([&] { return dlg->property("previewFailed").toBool(); }, 2000),
          "Issue #772 (#747): runMaintenanceDialog did not record previewFailed");
    CHECK(27444, confirm_act->property("enabled").toBool(),
          "Issue #772 (#747): preview failure must keep confirmRunMaintenanceAction enabled");

    auto find_in_dialog = [](QObject* dialog, const char* name) -> QQuickItem* {
        if (!dialog) {
            return nullptr;
        }
        auto* content = dialog->property("contentItem").value<QQuickItem*>();
        return find_visual_child_named(content, QLatin1String(name));
    };

    // Issue #772 (1.10): Static dialog titles + Text.PlainText body labels with markup names.
    const QString markup_dest = QStringLiteral("NAS <b>&</b> <img src=x>");
    const QString markup_backup = QStringLiteral("Home & <b>Files</b>");
    dlg->setProperty("destName", markup_dest);
    a11y::settle(w);
    CHECK_EQ(27445, dlg->property("title").toString(),
             loc(lang, "Run Maintenance?", "Wartung ausf\u00fchren?"),
             "Issue #772 (1.10): runMaintenanceDialog title must be static");
    QQuickItem* maint_dest_lbl = find_in_dialog(dlg, "runMaintenanceDestinationLabel");
    CHECK(27446, maint_dest_lbl != nullptr && maint_dest_lbl->isVisible()
        && maint_dest_lbl->property("textFormat").toInt() == 0
        && maint_dest_lbl->property("text").toString().contains(markup_dest),
          "Issue #772 (1.10): runMaintenanceDestinationLabel must render markup destination as Text.PlainText");

    QMetaObject::invokeMethod(cmd_act, "trigger");
    CHECK(27447, wait_until([&] { return cmd_dlg->property("opened").toBool(); }, 5000),
          "Issue #772 (1.10): showCommandDialog did not open for markup destination");
    CHECK_EQ(27448, cmd_dlg->property("title").toString(),
             loc(lang, "Command", "Befehl"),
             "Issue #772 (1.10): showCommandDialog title must be static");
    QQuickItem* cmd_ctx_lbl = find_in_dialog(cmd_dlg, "showCommandContextLabel");
    CHECK(27449, cmd_ctx_lbl != nullptr && cmd_ctx_lbl->isVisible()
        && cmd_ctx_lbl->property("textFormat").toInt() == 0
        && cmd_ctx_lbl->property("text").toString() == markup_dest,
          "Issue #772 (1.10): showCommandContextLabel must render markup destination as Text.PlainText");
    a11y::settle(w);
    send_key(w, Qt::Key_Escape);
    CHECK(27450, wait_until([&] { return !cmd_dlg->property("opened").toBool(); }, 5000),
          "showCommandDialog did not close after markup check");
    a11y::settle(w);
    send_key(w, Qt::Key_Escape);
    CHECK(27451, wait_until([&] { return !dlg->property("visible").toBool(); }, 5000),
          "runMaintenanceDialog did not close after markup check");

    // Verify RemoveDestinationDialog static title + Text.PlainText body label.
    QObject* rm_dest_dlg = lookup<QObject>(w, "removeDestinationDialog");
    CHECK(27452, rm_dest_dlg != nullptr, "removeDestinationDialog missing");
    rm_dest_dlg->setProperty("destId", dest_id);
    rm_dest_dlg->setProperty("destName", markup_dest);
    QMetaObject::invokeMethod(rm_dest_dlg, "open");
    CHECK(27453, wait_until([&] { return rm_dest_dlg->property("opened").toBool(); }, 5000),
          "Issue #772 (1.10): removeDestinationDialog did not open");
    CHECK_EQ(27454, rm_dest_dlg->property("title").toString(),
             loc(lang, "Remove Destination?", "Ziel entfernen?"),
             "Issue #772 (1.10): removeDestinationDialog title must be static");
    QQuickItem* rm_dest_lbl = find_in_dialog(rm_dest_dlg, "removeDestinationNameLabel");
    CHECK(27455, rm_dest_lbl != nullptr && rm_dest_lbl->isVisible()
        && rm_dest_lbl->property("textFormat").toInt() == 0
        && rm_dest_lbl->property("text").toString().contains(markup_dest),
          "Issue #772 (1.10): removeDestinationNameLabel must render markup destination as Text.PlainText");
    a11y::settle(w);
    send_key(w, Qt::Key_Escape);
    CHECK(27456, wait_until([&] { return !rm_dest_dlg->property("opened").toBool(); }, 5000),
          "removeDestinationDialog did not close");

    // Verify RemoveBackupDialog static title + Text.PlainText body label.
    QObject* rm_bak_dlg = lookup<QObject>(w, "removeBackupDialog");
    CHECK(27457, rm_bak_dlg != nullptr, "removeBackupDialog missing");
    rm_bak_dlg->setProperty("backupId", bid);
    rm_bak_dlg->setProperty("backupName", markup_backup);
    QMetaObject::invokeMethod(rm_bak_dlg, "open");
    CHECK(27458, wait_until([&] { return rm_bak_dlg->property("opened").toBool(); }, 5000),
          "Issue #772 (1.10): removeBackupDialog did not open");
    CHECK_EQ(27459, rm_bak_dlg->property("title").toString(),
             loc(lang, "Remove Backup?", "Backup entfernen?"),
             "Issue #772 (1.10): removeBackupDialog title must be static");
    QQuickItem* rm_bak_lbl = find_in_dialog(rm_bak_dlg, "removeBackupNameLabel");
    CHECK(27460, rm_bak_lbl != nullptr && rm_bak_lbl->isVisible()
        && rm_bak_lbl->property("textFormat").toInt() == 0
        && rm_bak_lbl->property("text").toString().contains(markup_backup),
          "Issue #772 (1.10): removeBackupNameLabel must render markup backup name as Text.PlainText");
    a11y::settle(w);
    send_key(w, Qt::Key_Escape);
    CHECK(27461, wait_until([&] { return !rm_bak_dlg->property("opened").toBool(); }, 5000),
          "removeBackupDialog did not close");

    return 0;
}

int check_show_command_after_pending_forget_cleared(
    QQuickWindow* w,
    const QString& dest_id,
    QObject* dlg,
    QObject* cmd_act,
    QObject* cmd_dlg)
{
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    CHECK(27462, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && lookup(w, "destinationDetailPage") != nullptr;
    }, 5000), "destinationDetailPage did not reopen");

    // Wait for confirmed maintenance run to finish and clear pending_forget (pendingForgetCount == 0).
    QQuickItem* maint_btn = lookup(w, "runDestinationMaintenanceButton");
    CHECK(27463, wait_until([&] {
        QVariant dest_var;
        QMetaObject::invokeMethod(w, "findDestinationData",
            Q_RETURN_ARG(QVariant, dest_var), Q_ARG(QVariant, dest_id));
        const QVariantMap d = dest_var.toMap();
        return !d.isEmpty()
            && d.value(QStringLiteral("pendingForgetCount")).toInt() == 0
            && !d.value(QStringLiteral("busy")).toBool()
            && maint_btn != nullptr && maint_btn->isEnabled();
    }, 30000), "Issue #772 (#747): maintenance run did not clear pendingForgetCount to 0");

    show_on_page(w, "destinationDetailPage", maint_btn);
    CHECK(27464, click_ui_item(w, maint_btn, "runDestinationMaintenanceButton"),
          "failed to reopen runDestinationMaintenanceButton after pending_forget cleared");
    CHECK(27465, wait_until([&] { return dlg->property("opened").toBool(); }, 5000),
          "runMaintenanceDialog did not reopen after pending_forget cleared");
    CHECK(27466, dlg->property("pendingForgetCount").toInt() == 0,
          "Issue #772 (#747): pendingForgetCount must be 0 after maintenance");

    QMetaObject::invokeMethod(cmd_act, "trigger");
    CHECK(27467, wait_until([&] { return cmd_dlg->property("opened").toBool(); }, 5000),
          "Issue #772 (#747): showCommandDialog did not open when pendingForgetCount == 0");
    const QString cmd_zero = cmd_dlg->property("cmdText").toString();
    CHECK(27468, !cmd_zero.contains(QLatin1String("forget"))
        && cmd_zero.contains(QLatin1String("prune"))
        && cmd_zero.contains(QLatin1String("check")),
          "Issue #772 (#747): Show Command must omit forget and keep prune+check when pendingForgetCount == 0");

    a11y::settle(w);
    send_key(w, Qt::Key_Escape);
    CHECK(27469, wait_until([&] { return !cmd_dlg->property("opened").toBool(); }, 5000),
          "showCommandDialog did not close");
    a11y::settle(w);
    send_key(w, Qt::Key_Escape);
    CHECK(27470, wait_until([&] { return !dlg->property("visible").toBool(); }, 5000),
          "runMaintenanceDialog did not close");
    return 0;
}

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

    CHECK_RC(check_v06_dialog_plain_text_and_preview_unlock(
        w, backend, dest_id, bid, dlg, confirm_act, cmd_act, cmd_dlg, lang));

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

    CHECK_RC(check_show_command_after_pending_forget_cleared(w, dest_id, dlg, cmd_act, cmd_dlg));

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
