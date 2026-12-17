// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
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

bool is_form_layout(QQuickItem* item) {
    return item != nullptr
        && QLatin1String(item->metaObject()->className()).contains(QLatin1String("FormLayout"));
}

QQuickItem* find_visible_form_layout(QQuickItem* root) {
    if (root == nullptr) {
        return nullptr;
    }
    if (is_form_layout(root) && root->isVisible()) {
        return root;
    }
    const QList<QQuickItem*> children = root->childItems();
    for (QQuickItem* child : children) {
        if (QQuickItem* found = find_visible_form_layout(child)) {
            return found;
        }
    }
    return nullptr;
}

int s547_cleanup_checks(
    QQuickWindow* w,
    QObject* backend,
    const QString& out_path,
    const QString& lang)
{
    CHECK(19701, wait_until([&] { return child_item(w, "overviewPage") != nullptr; }, 5000),
          "overviewPage did not appear");
    CHECK(19702, backend != nullptr, "appBackend missing");

    CHECK(19703, wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000),
          "first destinationId missing");
    const QString dest_id = destination_id_at(w, 0);
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    CHECK(19705, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && lookup(w, "destinationDetailPage") != nullptr;
    }, 5000), "destinationDetailPage did not appear");

    // (a) Open DestinationMaintenancePage and verify opt-in untagged retention controls.
    QQuickItem* edit_maint_row = lookup(w, "editMaintenanceRow");
    CHECK(19706, edit_maint_row != nullptr, "editMaintenanceRow missing");
    show_on_page(w, "destinationDetailPage", edit_maint_row);
    CHECK(19719, click_ui_item(w, edit_maint_row, "editMaintenanceRow"),
          "failed to click editMaintenanceRow");
    CHECK(19707, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && lookup(w, "destinationMaintenancePage") != nullptr;
    }, 5000), "destinationMaintenancePage did not appear");

    QQuickItem* untagged_switch = lookup(w, "untaggedRetentionSwitch");
    CHECK(19708, untagged_switch != nullptr, "untaggedRetentionSwitch missing");
    CHECK(19709, !untagged_switch->property("checked").toBool(),
          "untaggedRetentionSwitch must default to off");
    QQuickItem* maint_page = lookup(w, "destinationMaintenancePage");
    QQuickItem* untagged_hint_wrapper = lookup(w, "untaggedRetentionHintWrapper");
    QQuickItem* untagged_hint = lookup(w, "untaggedRetentionHint");
    CHECK(19739,
          maint_page != nullptr && untagged_hint_wrapper != nullptr && untagged_hint != nullptr
              && untagged_hint_wrapper->property("implicitWidth").toReal() == 0
              && untagged_hint->width() > 0 && untagged_hint->width() <= maint_page->width(),
          "untaggedRetentionHint missing, not V-07 bounded, or exceeds DestinationMaintenancePage width");
    if (!w->property("narrowMode").toBool()) {
        QQuickItem* form = find_visible_form_layout(maint_page);
        CHECK(19729, form != nullptr && form->property("wideMode").toBool(),
              "DestinationMaintenancePage FormLayout collapsed out of wideMode in wide layout");
    }
    show_on_page(w, "destinationMaintenancePage", untagged_switch);

    CHECK(19720, click_ui_item(w, untagged_switch, "untaggedRetentionSwitch"),
          "failed to click untaggedRetentionSwitch");
    CHECK(19710, wait_until([&] {
        finish_incubation(w);
        auto* warn = lookup(w, "untaggedRetentionWarning");
        auto* preset = lookup(w, "untaggedRetentionPresetCombo");
        auto* tag_field = lookup(w, "untaggedTagFilterField");
        return warn != nullptr && warn->isVisible()
            && preset != nullptr && preset->isVisible()
            && tag_field != nullptr && tag_field->isVisible();
    }, 5000), "untagged retention warning/preset/tag fields did not become visible");
    QQuickItem* tag_field = lookup(w, "untaggedTagFilterField");
    show_on_page(w, "destinationMaintenancePage", tag_field);
    CHECK(19724, enter_text_field(w, tag_field, QStringLiteral("legacy"), "untaggedTagFilterField"),
          "failed to enter text into untaggedTagFilterField");

    // Save with tag_filter and verify page.dirty returns to false.
    QObject* save_act = lookup<QObject>(w, "saveMaintenanceAction");
    CHECK(19715, save_act != nullptr && save_act->property("enabled").toBool(),
          "saveMaintenanceAction not enabled after enabling unassigned retention");
    QMetaObject::invokeMethod(save_act, "trigger");
    CHECK(19716, wait_until([&] {
        finish_incubation(w);
        QQuickItem* maint_page = lookup(w, "destinationMaintenancePage");
        return maint_page != nullptr && !maint_page->property("dirty").toBool();
    }, 10000), "destinationMaintenancePage stayed dirty after saving tag_filter");
    maint_page = lookup(w, "destinationMaintenancePage");
    CHECK(19725, maint_page != nullptr
              && maint_page->property("savedUntaggedJson").toString().contains(QStringLiteral("\"legacy\"")),
          "savedUntaggedJson did not persist untagged tag_filter");

    // Pop back to DestinationDetailPage and open ForeignCleanupDialog.
    QMetaObject::invokeMethod(w, "popSubPage");
    CHECK(19711, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w)
            && lookup(w, "destinationDetailPage") != nullptr
            && lookup(w, "foreignCleanupRow") != nullptr;
    }, 5000), "did not return to destinationDetailPage");

    QQuickItem* cleanup_row = lookup(w, "foreignCleanupRow");
    show_on_page(w, "destinationDetailPage", cleanup_row);
    CHECK(19717, click_ui_item(w, cleanup_row, "foreignCleanupRow"),
          "failed to click foreignCleanupRow");
    CHECK(19712, wait_until([&] {
        finish_incubation(w);
        QObject* dialog = lookup<QObject>(w, "foreignCleanupDialog");
        auto* check = lookup(w, "foreignBackupCheck_foraaaaa");
        return is_open(dialog)
            && dialog->property("opacity").toDouble() >= 0.99
            && !dialog->property("loadingInventory").toBool()
            && check != nullptr && check->isVisible();
    }, 15000), "foreignBackupCheck_foraaaaa did not appear in ForeignCleanupDialog");

    QQuickItem* foreign_check = lookup(w, "foreignBackupCheck_foraaaaa");
    const QString check_text = foreign_check ? foreign_check->property("text").toString() : QString();
    CHECK3(19721,
           check_text.contains(QStringLiteral("foraaaaa")),
           check_text.contains(QStringLiteral("other-laptop")),
           check_text.contains(loc(lang, "2 snapshots", "2 Snapshots")),
           "foreignBackupCheck_foraaaaa missing backup_id, hostname, or snapshot count");

    // V-06: hostnames with HTML markup render as literal PlainText in CheckDelegate + tooltip.
    QQuickItem* evil_check = lookup(w, "foreignBackupCheck_forbbbbb");
    CHECK(19730, evil_check != nullptr && evil_check->isVisible(),
          "foreignBackupCheck_forbbbbb missing");
    QQuickItem* evil_content = evil_check->property("contentItem").value<QQuickItem*>();
    CHECK(19731,
          evil_content != nullptr
              && evil_content->property("textFormat").toInt() == int(Qt::PlainText)
              && evil_content->property("text").toString().contains(QStringLiteral("<b>evil&amp;host</b>")),
          "foreignBackupCheck_forbbbbb contentItem must render literal PlainText markup");

    QObject* preview_act = lookup<QObject>(w, "foreignCleanupConfirmAction");
    CHECK(19726, preview_act != nullptr && !preview_act->property("enabled").toBool(),
          "foreignCleanupConfirmAction (Preview) must be disabled before selecting foreign backup");

    a11y::settle(w);
    CHECK(19718, click_ui_item(w, foreign_check, "foreignBackupCheck_foraaaaa"),
          "failed to click foreignBackupCheck_foraaaaa");
    CHECK(19727, foreign_check->property("checked").toBool(),
          "foreignBackupCheck_foraaaaa not checked after click");
    CHECK(19732, click_ui_item(w, evil_check, "foreignBackupCheck_forbbbbb"),
          "failed to click foreignBackupCheck_forbbbbb");
    CHECK(19733, evil_check->property("checked").toBool(),
          "foreignBackupCheck_forbbbbb not checked after click");
    CHECK(19713, preview_act->property("enabled").toBool(),
          "foreignCleanupConfirmAction (Preview) not enabled after selecting foreign backup");
    QQuickItem* preview_btn = action_button(w, QStringLiteral("foreignCleanupConfirmAction"));
    CHECK(19722, preview_btn != nullptr && click_ui_item(w, preview_btn, "foreignCleanupConfirmAction"),
          "failed to click foreignCleanupConfirmAction (Preview) button");

    CHECK(19714, wait_until([&] {
        finish_incubation(w);
        QObject* confirm = lookup<QObject>(w, "foreignCleanupConfirmAction");
        QQuickItem* preview_group = lookup(w, "foreignPreviewGroup_foraaaaa");
        QQuickItem* evil_preview = lookup(w, "foreignPreviewGroup_forbbbbb");
        QQuickItem* focus_item = w->activeFocusItem();
        return confirm != nullptr && confirm->property("enabled").toBool()
            && preview_group != nullptr && preview_group->isVisible()
            && evil_preview != nullptr && evil_preview->isVisible()
            && lookup(w, "foreignCleanupBackButton") != nullptr
            && lookup(w, "foreignCleanupBackButton")->isVisible()
            && focus_item != nullptr
            && focus_item->property("text").toString().remove(QLatin1Char('&')).contains(
                loc(lang, "Cancel", "Abbrechen"));
    }, 15000), "foreignCleanupConfirmAction / preview group / cancel focus did not settle after preview");

    QQuickItem* preview_group = lookup(w, "foreignPreviewGroup_foraaaaa");
    const QString preview_text = preview_group ? preview_group->property("text").toString() : QString();
    CHECK3(19723,
           preview_text.contains(QStringLiteral("foraaaaa")),
           preview_text.contains(QStringLiteral("other-laptop")),
           preview_text.contains(loc(lang, "2 snapshots", "2 Snapshots")),
           "foreignPreviewGroup_foraaaaa missing backup_id, hostname, or snapshot count");

    QQuickItem* evil_preview = lookup(w, "foreignPreviewGroup_forbbbbb");
    CHECK(19734,
          evil_preview != nullptr
              && evil_preview->property("textFormat").toInt() == int(Qt::PlainText)
              && evil_preview->property("text").toString().contains(QStringLiteral("<b>evil&amp;host</b>")),
          "foreignPreviewGroup_forbbbbb must render literal PlainText markup");

    // AC-M6-40-11: KDE footer button order places Destructive action left of Reject (Cancel) in wide mode.
    if (!w->property("narrowMode").toBool()) {
        QQuickItem* del_btn = action_button(w, QStringLiteral("foreignCleanupConfirmAction"));
        QQuickItem* cancel_btn = action_button(w, QStringLiteral("foreignCleanupCancelAction"));
        CHECK(19735,
              del_btn != nullptr && cancel_btn != nullptr
                  && del_btn->mapToScene(QPointF(0, 0)).x() < cancel_btn->mapToScene(QPointF(0, 0)).x(),
              "ForeignCleanupDialog footer must place Delete left of Cancel in wide KDE layout");
    }

    if (!out_path.isEmpty()) {
        CHECK(19728, save_screenshot(w, out_path), "save_screenshot failed");
    }

    // NFR-09: Activating Back button hides it and restores focus cleanly inside the dialog.
    QQuickItem* back_btn = lookup(w, "foreignCleanupBackButton");
    CHECK(19736, back_btn != nullptr && click_ui_item(w, back_btn, "foreignCleanupBackButton"),
          "failed to click foreignCleanupBackButton");
    QObject* dialog = lookup<QObject>(w, "foreignCleanupDialog");
    CHECK(19737, wait_until([&] {
        finish_incubation(w);
        QQuickItem* focus_item = w->activeFocusItem();
        return dialog != nullptr
            && !dialog->property("inPreviewStep").toBool()
            && !back_btn->isVisible()
            && focus_item != nullptr
            && a11y::inside(focus_item, dialog);
    }, 5000), "focus did not stay inside ForeignCleanupDialog after clicking Back");

    // Outside-close cleanup: closing resets in-flight flags/requests cleanly.
    dialog->setProperty("executing", true);
    dialog->setProperty("executeRequest", 99999);
    QMetaObject::invokeMethod(dialog, "close");
    CHECK(19738, wait_until([&] {
        finish_incubation(w);
        return !is_open(dialog)
            && !dialog->property("previewLoading").toBool()
            && !dialog->property("loadingInventory").toBool()
            && !dialog->property("executing").toBool()
            && dialog->property("startRequest").toInt() == 0
            && dialog->property("pollRequest").toInt() == 0
            && dialog->property("executeRequest").toInt() == 0
            && dialog->property("inventoryRequest").toInt() == 0;
    }, 5000), "ForeignCleanupDialog did not clean up in-flight state on close");

    return 0;
}

} // namespace

void run_m8_s547_cleanup_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang)
{
    if (int rc = s547_cleanup_checks(w, backend, out_path, lang); rc != 0) {
        smoke_fail("M8-547", rc, QStringLiteral("M8-547 cleanup check failed"));
        return;
    }
    smoke_finish("M8-547", warnings.get());
}

} // namespace kestic::smoke
