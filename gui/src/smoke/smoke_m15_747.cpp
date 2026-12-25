// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_layout_invariants.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"

#include <QAbstractItemModel>
#include <QColor>
#include <QImage>
#include <QMetaMethod>
#include <QMetaObject>
#include <QQuickItem>
#include <QQuickWindow>
#include <QSet>
#include <QSignalSpy>
#include <QVariant>
#include <cmath>
#include <memory>
#include <qtestmouse.h>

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

double color_luminance(const QColor& c) {
    return 0.2126 * c.redF() + 0.7152 * c.greenF() + 0.0722 * c.blueF();
}

void collect_visible_tooltips(QObject* obj, QSet<QObject*>& seen, QList<QObject*>& out) {
    if (!obj || seen.contains(obj)) {
        return;
    }
    seen.insert(obj);
    if (obj->inherits("QQuickToolTip") && obj->property("visible").toBool()) {
        out.append(obj);
    }
    const QObjectList& qchildren = obj->children();
    for (QObject* ch : qchildren) {
        collect_visible_tooltips(ch, seen, out);
    }
    if (auto* item = qobject_cast<QQuickItem*>(obj)) {
        const QList<QQuickItem*> vchildren = item->childItems();
        for (QQuickItem* vch : vchildren) {
            collect_visible_tooltips(vch, seen, out);
        }
    }
}

QList<QObject*> visible_tooltips(QQuickWindow* w) {
    QSet<QObject*> seen;
    QList<QObject*> result;
    collect_visible_tooltips(w, seen, result);
    if (w && w->contentItem()) {
        collect_visible_tooltips(w->contentItem(), seen, result);
    }
    return result;
}

void collect_visual_named(QQuickItem* root, QLatin1String name, QList<QQuickItem*>& out) {
    if (!root) {
        return;
    }
    if (root->objectName() == name && root->isVisible()) {
        out.append(root);
    }
    const QList<QQuickItem*> children = root->childItems();
    for (QQuickItem* child : children) {
        collect_visual_named(child, name, out);
    }
}

QList<QQuickItem*> overview_cards(QQuickWindow* w) {
    QList<QQuickItem*> cards;
    collect_visual_named(w->contentItem(), QLatin1String("overviewBackupCard"), cards);
    return cards;
}

QObject* first_tooltip_child(QObject* parent_obj) {
    if (!parent_obj) {
        return nullptr;
    }
    const QList<QObject*> children = parent_obj->findChildren<QObject*>(QString(), Qt::FindDirectChildrenOnly);
    for (QObject* ch : children) {
        if (ch->inherits("QQuickToolTip")) {
            return ch;
        }
    }
    return nullptr;
}

int check_shadow_and_tokens(
    QQuickWindow* w,
    QObject* tip,
    double small_spacing,
    bool expect_dark,
    const QImage& before_img,
    const QString& out_path)
{
    CHECK(27508, tip->property("opened").toBool() && tip->property("opacity").toDouble() >= 0.99,
          "Issue #787 (1c): tooltip must be fully opened before sampling shadow and screenshot");

    QObject* bg = tip->property("background").value<QObject*>();
    CHECK(27509, bg != nullptr, "Issue #787 (1a): WrappedToolTip background missing");
    const QColor bg_color = bg->property("color").value<QColor>();
    const double bg_lum = color_luminance(bg_color);
    if (expect_dark) {
        CHECK(27510, bg_lum < 0.2,
              qPrintable(QStringLiteral("Issue #787 (1a): expected dark tooltip background (lum=%1, color=%2)")
                             .arg(bg_lum).arg(bg_color.name())));
    } else {
        CHECK(27511, bg_lum > 0.7,
              qPrintable(QStringLiteral("Issue #787 (1a): expected light tooltip background (lum=%1, color=%2)")
                             .arg(bg_lum).arg(bg_color.name())));
    }

    QObject* shadow = bg->property("shadow").value<QObject*>();
    CHECK(27512, shadow != nullptr, "Issue #787 (1a): WrappedToolTip background.shadow missing");
    const QColor shadow_color = shadow->property("color").value<QColor>();
    CHECK(27513,
          shadow_color.redF() <= 0.05 && shadow_color.greenF() <= 0.05 && shadow_color.blueF() <= 0.05,
          qPrintable(QStringLiteral("Issue #787 (1a): shadow.color must be near-black (got %1 r=%2 g=%3 b=%4)")
                         .arg(shadow_color.name(QColor::HexArgb))
                         .arg(shadow_color.redF()).arg(shadow_color.greenF()).arg(shadow_color.blueF())));
    CHECK(27514,
          shadow_color.alphaF() >= 0.15 && shadow_color.alphaF() <= 0.25,
          qPrintable(QStringLiteral("Issue #787 (1a): shadow.color alpha must be ~0.2 (got %1)")
                         .arg(shadow_color.alphaF())));

    // #787-1 (b): V-07 Kirigami.Units spacing tokens.
    CHECK(27515, std::abs(tip->property("margins").toDouble() - small_spacing) < 0.5,
          qPrintable(QStringLiteral("Issue #787 (1b): margins=%1 must match smallSpacing=%2")
                         .arg(tip->property("margins").toDouble()).arg(small_spacing)));
    CHECK(27516, std::abs(tip->property("padding").toDouble() - small_spacing) < 0.5,
          qPrintable(QStringLiteral("Issue #787 (1b): padding=%1 must match smallSpacing=%2")
                         .arg(tip->property("padding").toDouble()).arg(small_spacing)));
    const double expected_y = -tip->property("implicitHeight").toDouble() - std::round(small_spacing / 2.0);
    CHECK(27517, std::abs(tip->property("y").toDouble() - expected_y) < 0.5,
          qPrintable(QStringLiteral("Issue #787 (1b): y=%1 must match -implicitHeight - round(smallSpacing/2)=%2")
                         .arg(tip->property("y").toDouble()).arg(expected_y)));

    // #787-1 (c): Capture screenshot while open and verify dark-mode halo does not brighten pixels.
    if (!out_path.isEmpty()) {
        CHECK_RC(shot(w, out_path, 27518));
    }
    if (expect_dark) {
        auto* bg_item = qobject_cast<QQuickItem*>(bg);
        CHECK(27519, bg_item != nullptr, "Issue #787 (1c): tooltip background is not a QQuickItem");
        const QImage after_img = w->grabWindow();
        const qreal dpr = after_img.devicePixelRatio();
        const QRectF scene_rect = bg_item->mapRectToScene(QRectF(0.0, 0.0, bg_item->width(), bg_item->height()));
        const int x0 = std::max(0, static_cast<int>(std::ceil((scene_rect.left() + 6.0) * dpr)));
        const int x1 = std::min(after_img.width() - 1, static_cast<int>(std::floor((scene_rect.right() - 6.0) * dpr)));
        const int y0 = std::max(0, static_cast<int>(std::ceil((scene_rect.bottom() + 2.0) * dpr)));
        const int y1 = std::min(after_img.height() - 1, static_cast<int>(std::floor((scene_rect.bottom() + 6.0) * dpr)));
        CHECK(27520, x1 > x0 && y1 >= y0, "Issue #787 (1c): tooltip shadow sample strip out of bounds");
        double before_sum = 0.0;
        double after_sum = 0.0;
        int count = 0;
        for (int y = y0; y <= y1; ++y) {
            for (int x = x0; x <= x1; ++x) {
                before_sum += color_luminance(before_img.pixelColor(x, y));
                after_sum += color_luminance(after_img.pixelColor(x, y));
                ++count;
            }
        }
        const double before_avg = before_sum / static_cast<double>(count);
        const double after_avg = after_sum / static_cast<double>(count);
        CHECK(27521, after_avg <= before_avg + 0.02,
              qPrintable(QStringLiteral("Issue #787 (1c): dark shadow brightened background (before=%1, after=%2)")
                             .arg(before_avg).arg(after_avg)));
    }

    // Verify Kirigami.Theme.Complementary parent also yields a dark ~0.2 alpha shadow.
    QObject* comp_probe = create_in_window(
        w,
        "import QtQuick\n"
        "import org.kde.kirigami as Kirigami\n"
        "import net.daester.kestic 1.0\n"
        "Item {\n"
        "    Kirigami.Theme.colorSet: Kirigami.Theme.Complementary\n"
        "    Kirigami.Theme.inherit: false\n"
        "    property alias tip: probeTip\n"
        "    WrappedToolTip { id: probeTip; visible: false; text: \"probe\" }\n"
        "}");
    CHECK(27522, comp_probe != nullptr, "Issue #787 (1a): Complementary WrappedToolTip probe failed");
    QObject* comp_tip = comp_probe->property("tip").value<QObject*>();
    QObject* comp_bg = comp_tip ? comp_tip->property("background").value<QObject*>() : nullptr;
    QObject* comp_shadow = comp_bg ? comp_bg->property("shadow").value<QObject*>() : nullptr;
    CHECK(27523, comp_shadow != nullptr, "Issue #787 (1a): Complementary tooltip shadow missing");
    const QColor comp_sc = comp_shadow->property("color").value<QColor>();
    CHECK(27524,
          comp_sc.redF() <= 0.05 && comp_sc.greenF() <= 0.05 && comp_sc.blueF() <= 0.05
              && comp_sc.alphaF() >= 0.15 && comp_sc.alphaF() <= 0.25,
          qPrintable(QStringLiteral("Issue #787 (1a): Complementary shadow.color must be dark ~0.2 alpha (got %1)")
                         .arg(comp_sc.name(QColor::HexArgb))));
    comp_probe->deleteLater();
    QCoreApplication::processEvents();
    return 0;
}

int m15_787_tooltip_checks(QQuickWindow* w, const QString& out_path, const QString& lang) {
    CHECK(27501, wait_until([&] {
        finish_incubation(w);
        return overview_cards(w).size() >= 2 && !pages_moving(w);
    }, 15000), "Issue #787: two overviewBackupCard delegates did not appear");

    const QList<QQuickItem*> cards = overview_cards(w);
    QQuickItem* card1 = cards.at(0);
    QQuickItem* card2 = cards.at(1);
    QQuickItem* card1_next = find_visual_child_named(card1, QLatin1String("cardNextScheduledLabel"));
    QQuickItem* card1_status = find_visual_child_named(card1, QLatin1String("cardStatusLabel"));
    QQuickItem* card2_next = find_visual_child_named(card2, QLatin1String("cardNextScheduledLabel"));
    QQuickItem* card1_menu = find_visual_child_named(card1, QLatin1String("overviewCardMenuButton"));
    CHECK(27502, card1_next && card1_status && card2_next && card1_menu,
          "Issue #787: expected labels and menu button on both cards");

    QObject* tip1_next = first_tooltip_child(card1_next);
    QObject* tip1_status = first_tooltip_child(card1_status);
    QObject* tip2_next = first_tooltip_child(card2_next);
    CHECK(27503, tip1_next && tip1_status && tip2_next,
          "Issue #787: WrappedToolTip instances missing on card labels");

    QObject* units = create_in_window(
        w,
        "import QtQuick\n"
        "import org.kde.kirigami as Kirigami\n"
        "QtObject { property real small: Kirigami.Units.smallSpacing; property int tipDelay: Kirigami.Units.toolTipDelay }");
    CHECK(27504, units != nullptr, "Issue #787: failed to read Kirigami.Units");
    const double small_spacing = units->property("small").toDouble();
    const int tip_delay_ms = units->property("tipDelay").toInt();
    units->deleteLater();

    // Ensure window is active and pointer is parked away from all cards before baseline grab.
    w->requestActivate();
    CHECK(27505, wait_until([&] { return w->isActive(); }, 2000), "Issue #787: main window not active");
    QTest::mouseMove(w, QPoint(2, w->height() - 2), 20);
    CHECK(27506, wait_until([&] { return visible_tooltips(w).isEmpty(); }, 3000),
          "Issue #787: unexpected tooltip open at baseline");
    a11y::settle(w);
    const QImage before_img = w->grabWindow();

    // Focus Card 1 -> Card 1's next-scheduled tooltip opens.
    show_on_page(w, "overviewPage", card1);
    card1->forceActiveFocus(Qt::TabFocusReason);
    CHECK(27507, wait_until([&] {
        const QList<QObject*> open = visible_tooltips(w);
        return open.size() == 1 && open.constFirst() == tip1_next && tip1_next->property("opened").toBool();
    }, 5000), "Issue #787 (2a): focusing Card 1 did not open its tooltip");
    a11y::settle(w);

    const bool expect_dark = qEnvironmentVariableIntValue("KESTIC_SMOKE_EXPECT_DARK") == 1;
    CHECK_RC(check_shadow_and_tokens(w, tip1_next, small_spacing, expect_dark, before_img, out_path));

    const QString layout_mode = w->width() < 600 ? QStringLiteral("narrow") : QStringLiteral("wide");
    LayoutInvariantOptions opts;
    opts.screen_name = QStringLiteral("overviewPage");
    opts.layout_mode = layout_mode;
    opts.lang = lang;
    opts.allow_elide_objects = { QStringLiteral("overviewBackupCardSubtitle") };
    CHECK_RC(assert_window_layout_invariants(w, opts, 27525));

    // #787-2 (a): While Card 1 still has keyboard focus, hover Card 2 -> ONLY Card 2's tooltip is open.
    show_on_page(w, "overviewPage", card2_next);
    const QPointF c2_center = card2_next->mapToScene(QPointF(card2_next->width() / 2.0, card2_next->height() / 2.0));
    QTest::mouseMove(w, c2_center.toPoint(), 20);
    CHECK(27526, wait_until([&] {
        return tip2_next->property("visible").toBool() && tip2_next->property("opened").toBool();
    }, 5000), "Issue #787 (2a): hovering Card 2 did not open Card 2's tooltip");
    CHECK(27527, visible_tooltips(w).size() == 1 && !tip1_next->property("visible").toBool(),
          "Issue #787 (2a): only 1 WrappedToolTip may be open (Card 1's tooltip must close when Card 2's opens)");

    // Same-card sibling exclusivity: hover Card 1's own status label -> closes Card 2's tooltip.
    show_on_page(w, "overviewPage", card1_status);
    const QPointF c1_status_center = card1_status->mapToScene(QPointF(card1_status->width() / 2.0, card1_status->height() / 2.0));
    QTest::mouseMove(w, c1_status_center.toPoint(), 20);
    CHECK(27528, wait_until([&] {
        return tip1_status->property("visible").toBool() && tip1_status->property("opened").toBool();
    }, 5000), "Issue #787 (2a): hovering Card 1 status label did not open status tooltip");
    CHECK(27529, visible_tooltips(w).size() == 1 && !tip2_next->property("visible").toBool() && !tip1_next->property("visible").toBool(),
          "Issue #787 (2a): hovering Card 1 status must keep only 1 WrappedToolTip open");

    // #787-2 (b): Pointer leaves -> all tooltips close; re-hovering Card 1's next label while Card 1
    // still holds keyboard focus reopens Card 1's tooltip (binding not destroyed).
    QTest::mouseMove(w, QPoint(2, w->height() - 2), 20);
    CHECK(27530, wait_until([&] { return visible_tooltips(w).isEmpty(); }, 3000),
          "Issue #787 (2b): tooltips did not close when pointer left");
    show_on_page(w, "overviewPage", card1_next);
    const QPointF c1_next_center = card1_next->mapToScene(QPointF(card1_next->width() / 2.0, card1_next->height() / 2.0));
    QTest::mouseMove(w, c1_next_center.toPoint(), 20);
    CHECK(27531, wait_until([&] {
        const QList<QObject*> open = visible_tooltips(w);
        return open.size() == 1 && open.constFirst() == tip1_next;
    }, 5000), "Issue #787 (2b): re-hovering Card 1 did not reopen Card 1's tooltip (visible binding broken)");

    // Non-short-circuit binding check: keep pointer resting on Card 1 while moving keyboard focus to
    // Card 2 (closing Card 1's tooltip), then return focus to Card 1 without moving the pointer.
    QQuickItem* neutral_btn = find_visual_child_named(card1, QLatin1String("overviewBackUpNowButton"));
    CHECK(27543, neutral_btn != nullptr, "Issue #787 (2b): overviewBackUpNowButton missing");
    neutral_btn->forceActiveFocus(Qt::OtherFocusReason);
    QTest::mouseMove(w, QPoint(2, w->height() - 2), 20);
    CHECK(27544, wait_until([&] { return visible_tooltips(w).isEmpty(); }, 3000),
          "Issue #787 (2b): tooltips did not clear before hover+focus sequence");
    show_on_page(w, "overviewPage", card1_next);
    const QPointF c1_hover_keep = card1_next->mapToScene(QPointF(card1_next->width() / 2.0, card1_next->height() / 2.0));
    QTest::mouseMove(w, c1_hover_keep.toPoint(), 20);
    CHECK(27545, wait_until([&] {
        const QList<QObject*> open = visible_tooltips(w);
        return open.size() == 1 && open.constFirst() == tip1_next;
    }, 5000), "Issue #787 (2b): hovering unfocused Card 1 did not open its tooltip");
    card2->forceActiveFocus(Qt::TabFocusReason);
    CHECK(27546, wait_until([&] {
        const QList<QObject*> open = visible_tooltips(w);
        return open.size() == 1 && open.constFirst() == tip2_next && !tip1_next->property("visible").toBool();
    }, 5000), "Issue #787 (2b): focusing Card 2 while hovering Card 1 did not switch tooltip to Card 2");
    card1->forceActiveFocus(Qt::TabFocusReason);
    CHECK(27547, wait_until([&] {
        const QList<QObject*> open = visible_tooltips(w);
        return open.size() == 1 && open.constFirst() == tip1_next;
    }, 5000), "Issue #787 (2b): returning keyboard focus to hovered Card 1 did not reopen Card 1's tooltip");

    // Move pointer off, move focus to Card 2, then back to Card 1 -> reopens via keyboard focus too.
    QTest::mouseMove(w, QPoint(2, w->height() - 2), 20);
    show_on_page(w, "overviewPage", card2);
    card2->forceActiveFocus(Qt::TabFocusReason);
    CHECK(27532, wait_until([&] {
        const QList<QObject*> open = visible_tooltips(w);
        return open.size() == 1 && open.constFirst() == tip2_next;
    }, 5000), "Issue #787 (2b): focusing Card 2 did not switch open tooltip exclusively to Card 2");
    show_on_page(w, "overviewPage", card1);
    card1->forceActiveFocus(Qt::TabFocusReason);
    CHECK(27533, wait_until([&] {
        const QList<QObject*> open = visible_tooltips(w);
        return open.size() == 1 && open.constFirst() == tip1_next;
    }, 5000), "Issue #787 (2b): re-focusing Card 1 did not reopen Card 1's tooltip");

    // Reparented keyboardFocusToolTip on icon-only button closes Card 1's tooltip exclusively.
    card1_menu->forceActiveFocus(Qt::TabFocusReason);
    QObject* focus_tip = lookup<QObject>(w, "keyboardFocusToolTip");
    CHECK(27534, focus_tip != nullptr && wait_until([&] {
        const QList<QObject*> open = visible_tooltips(w);
        return open.size() == 1 && open.constFirst() == focus_tip;
    }, 5000), "Issue #787 (2a): keyboardFocusToolTip must open exclusively when focusing icon-only button");

    // #787-2 (c): Open a HOVER-only tooltip (no card/button focus) so closing on deactivation
    // strictly requires hostWindow.active handling (not focus loss).
    neutral_btn->forceActiveFocus(Qt::OtherFocusReason);
    show_on_page(w, "overviewPage", card2_next);
    const QPointF c2_hover_open = card2_next->mapToScene(QPointF(card2_next->width() / 2.0, card2_next->height() / 2.0));
    QTest::mouseMove(w, c2_hover_open.toPoint(), 20);
    CHECK(27548, wait_until([&] {
        const QList<QObject*> open = visible_tooltips(w);
        return open.size() == 1 && open.constFirst() == tip2_next;
    }, 5000), "Issue #787 (2c): hover-only tooltip on Card 2 did not open before deactivation");

    // Use an independent top-level window (no transientParent) so Qt genuinely deactivates `w`.
    QQuickWindow other_win;
    other_win.resize(200, 120);
    other_win.show();
    other_win.requestActivate();
    CHECK(27535, wait_until([&] { return other_win.isVisible(); }, 2000),
          "Issue #787 (2c): auxiliary window did not show");
    CHECK(27536, wait_until([&] { return other_win.isActive() && !w->isActive(); }, 3000),
          "Issue #787 (2c): activating auxiliary window did not deactivate main window");
    CHECK(27537, wait_until([&] { return visible_tooltips(w).isEmpty(); }, 2000),
          "Issue #787 (2c): hover-only tooltip did not close when host window lost active focus");

    // Hovering Card 1 while main window is inactive must not even transiently emit opened/visibleChanged.
    const QMetaObject* tip_mo = tip1_next->metaObject();
    const int open_sig = tip_mo->indexOfSignal("opened()");
    const int vis_sig = tip_mo->indexOfSignal("visibleChanged()");
    CHECK(27549, open_sig >= 0 && vis_sig >= 0, "Issue #787 (2c): tooltip signals missing");
    QSignalSpy open_spy(tip1_next, tip_mo->method(open_sig));
    QSignalSpy vis_spy(tip1_next, tip_mo->method(vis_sig));
    CHECK(27551, open_spy.isValid() && vis_spy.isValid(), "Issue #787 (2c): failed to attach tooltip QSignalSpy");
    show_on_page(w, "overviewPage", card1_next);
    const QPointF c1_inactive = card1_next->mapToScene(QPointF(card1_next->width() / 2.0, card1_next->height() / 2.0));
    QTest::mouseMove(w, c1_inactive.toPoint(), 20);
    // quiet window: verify tooltip delay elapses with zero transient opens while host window is inactive
    wait_ms(std::max(tip_delay_ms + 150, 700));
    CHECK(27538, visible_tooltips(w).isEmpty() && !tip1_next->property("opened").toBool(),
          "Issue #787 (2c): tooltip opened while host window was inactive");
    CHECK(27550, open_spy.isEmpty() && vis_spy.isEmpty(),
          qPrintable(QStringLiteral("Issue #787 (2c): tooltip emitted opened=%1 visibleChanged=%2 while window was inactive")
                         .arg(open_spy.size()).arg(vis_spy.size())));

    // Close auxiliary window and reactivate main window while pointer stays on Card 1; focusing Card 1
    // must open Card 1's tooltip cleanly.
    other_win.close();
    CHECK(27539, wait_until([&] { return !other_win.isVisible(); }, 2000),
          "Issue #787 (2c): auxiliary window did not close");
    w->requestActivate();
    CHECK(27540, wait_until([&] { return w->isActive(); }, 2000),
          "Issue #787 (2c): main window did not reactivate");
    card1->forceActiveFocus(Qt::TabFocusReason);
    CHECK(27541, wait_until([&] {
        const QList<QObject*> open = visible_tooltips(w);
        return open.size() == 1 && open.constFirst() == tip1_next;
    }, 5000), "Issue #787 (2c): tooltip did not reopen after host window became active again");

    // #787-2 (d): Switching away while a tooltip is open tears down page cleanly without warnings.
    QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, 1));
    CHECK(27542, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && lookup(w, "backupsListPage") != nullptr;
    }, 5000), "Issue #787 (2d): switching to backupsListPage while tooltip open failed");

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

void run_m15_787_tooltip_scene(
    QQuickWindow* w,
    QObject*,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang)
{
    if (int rc = m15_787_tooltip_checks(w, out_path, lang); rc != 0) {
        smoke_fail("M15-787", rc, QStringLiteral("M15-787 tooltip check failed"));
        return;
    }
    smoke_finish("M15-787", warnings.get());
}

} // namespace kestic::smoke
