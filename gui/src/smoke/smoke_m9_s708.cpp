// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_layout_invariants.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"

#include <QMetaObject>
#include <QQuickItem>
#include <QQuickWindow>
#include <QVariant>
#include <memory>

namespace kestic::smoke {

namespace {

using m3::loc;

QQuickItem* find_overview_card(QQuickWindow* w, const QString& backup_name) {
    const QList<QObject*> cards = objects_named(w, "overviewBackupCard");
    for (QObject* obj : std::as_const(cards)) {
        auto* card = qobject_cast<QQuickItem*>(obj);
        if (card != nullptr && card->property("name").toString() == backup_name) {
            return card;
        }
    }
    return nullptr;
}

int check_schedule_ui(
    QQuickWindow* w,
    const QString& usb_bid,
    const QString& nas_bid,
    const QString& out_path,
    const QString& lang,
    const QString& layout_mode)
{
    QMetaObject::invokeMethod(w, "openBackupSchedulePage", Q_ARG(QVariant, usb_bid));
    CHECK(27810, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && lookup(w, "backupScheduleEditPage") != nullptr;
    }, 5000), "backupScheduleEditPage did not open for USB backup");

    QQuickItem* sched_page = lookup(w, "backupScheduleEditPage");
    CHECK(27811, sched_page != nullptr && sched_page->property("destinationIsRemovable").toBool(),
          "USB backup schedule page must know destinationIsRemovable");

    QQuickItem* combo = lookup(w, "scheduleFrequencyCombo");
    CHECK(27812, combo != nullptr && combo->property("count").toInt() == 6,
          "Removable destination must offer 6 schedule frequency options including on_connect");

    // Select «When drive is connected» (index 5).
    QMetaObject::invokeMethod(combo, "activated", Q_ARG(int, 5));
    a11y::settle(w);
    CHECK_EQ(27813, sched_page->property("scheduleKind").toString(), QStringLiteral("on_connect"),
             "Selecting index 5 must switch scheduleKind to on_connect");

    QQuickItem* min_iv = lookup(w, "scheduleMinIntervalHoursSpinBox");
    QQuickItem* rem_check = lookup(w, "unpluggedReminderCheck");
    QQuickItem* overdue_check = lookup(w, "useGlobalOverdueCheck");
    CHECK(27814, min_iv != nullptr && min_iv->isVisible(),
          "scheduleMinIntervalHoursSpinBox must be visible for on_connect");
    CHECK(27815, rem_check != nullptr && rem_check->isVisible(),
          "unpluggedReminderCheck must be visible for removable destination");
    CHECK(27816, overdue_check != nullptr && !overdue_check->isVisible(),
          "useGlobalOverdueCheck must be hidden for on_connect");

    // Check 0-hour cooldown validation disables Save and highlights field.
    min_iv->setProperty("value", 0);
    a11y::settle(w);
    QObject* save_act = lookup<QObject>(w, "saveScheduleAction");
    QQuickItem* min_iv_border = lookup(w, "scheduleMinIntervalHoursInvalidBorder");
    CHECK(27829, save_act != nullptr && !save_act->property("enabled").toBool(),
          "saveScheduleAction must be disabled when minIntervalHours is 0");
    CHECK(27830, min_iv_border != nullptr && min_iv_border->isVisible(),
          "scheduleMinIntervalHoursInvalidBorder must be visible when minIntervalHours is 0");

    // Set cooldown to 12 hours and enable unplugged reminder after 10 days.
    min_iv->setProperty("value", 12);
    CHECK(27817, click_ui_item(w, rem_check, "unpluggedReminderCheck"),
          "failed to toggle unpluggedReminderCheck");
    a11y::settle(w);
    QQuickItem* rem_days = lookup(w, "unpluggedReminderDaysSpinBox");
    CHECK(27818, rem_days != nullptr && rem_days->isVisible(),
          "unpluggedReminderDaysSpinBox must appear when unpluggedReminderCheck is checked");
    rem_days->setProperty("value", 10);
    a11y::settle(w);

    LayoutInvariantOptions sched_opts;
    sched_opts.screen_name = QStringLiteral("backupScheduleEditPage");
    sched_opts.layout_mode = layout_mode;
    sched_opts.lang = lang;
    sched_opts.allow_elide_objects << QStringLiteral("overviewBackupCardSubtitle");
    CHECK_RC(assert_window_layout_invariants(w, sched_opts, 27819));
    CHECK_RC(shot(w, other_shot(out_path, "m9-s708-usb-plugin-", "m9-s708-schedule-"), 27820));

    // Save schedule and verify it persists cleanly.
    CHECK(27821, save_act != nullptr && save_act->property("enabled").toBool(),
          "saveScheduleAction must be enabled after editing on_connect + reminder");
    QMetaObject::invokeMethod(save_act, "trigger");
    CHECK(27822, wait_until([&] {
        return !sched_page->property("dirty").toBool();
    }, 10000), "backupScheduleEditPage did not finish saving");
    QMetaObject::invokeMethod(w, "popSubPage");
    CHECK(27828, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && lookup(w, "backupScheduleEditPage") == nullptr;
    }, 5000), "backupScheduleEditPage did not pop");

    // Non-removable backup must NOT offer on_connect or unplugged reminder.
    QMetaObject::invokeMethod(w, "openBackupSchedulePage", Q_ARG(QVariant, nas_bid));
    CHECK(27823, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && lookup(w, "backupScheduleEditPage") != nullptr;
    }, 5000), "backupScheduleEditPage did not open for NAS backup");

    QQuickItem* nas_sched = lookup(w, "backupScheduleEditPage");
    QQuickItem* nas_combo = lookup(w, "scheduleFrequencyCombo");
    QQuickItem* nas_rem = lookup(w, "unpluggedReminderCheck");
    CHECK(27824, nas_sched != nullptr && !nas_sched->property("destinationIsRemovable").toBool(),
          "NAS backup must not be marked destinationIsRemovable");
    CHECK(27825, nas_combo != nullptr && nas_combo->property("count").toInt() == 5,
          "Non-removable destination must offer only 5 frequency options");
    CHECK(27826, nas_rem != nullptr && !nas_rem->isVisible(),
          "unpluggedReminderCheck must be hidden for non-removable destination");

    QMetaObject::invokeMethod(w, "popSubPage");
    CHECK(27827, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && lookup(w, "backupScheduleEditPage") == nullptr;
    }, 5000), "failed to pop NAS schedule page");
    return 0;
}

int check_usb_connected_and_eject(
    QQuickWindow* w,
    const QString& usb_bid,
    const QString& usb_did,
    const QString& out_path,
    const QString& lang,
    const QString& layout_mode)
{
    QQuickItem* usb_card = nullptr;
    CHECK(27847, wait_until([&] {
        finish_incubation(w);
        usb_card = find_overview_card(w, QStringLiteral("Photos"));
        return usb_card != nullptr;
    }, 5000), "Photos overview card missing");
    QQuickItem* card_eject = child_item(usb_card, "overviewSafelyRemoveButton");
    CHECK(27831, card_eject != nullptr && card_eject->isVisible() && card_eject->isEnabled(),
          "overviewSafelyRemoveButton must be visible and enabled after USB backup completes");

    LayoutInvariantOptions ov_opts;
    ov_opts.screen_name = QStringLiteral("overviewPage");
    ov_opts.layout_mode = layout_mode;
    ov_opts.lang = lang;
    ov_opts.allow_elide_objects << QStringLiteral("overviewBackupCardSubtitle");
    CHECK_RC(assert_window_layout_invariants(w, ov_opts, 27832));
    CHECK_RC(shot(w, other_shot(out_path, "m9-s708-usb-plugin-", "m9-s708-connected-"), 27833));

    // BackupDetailPage exposes Safely Remove action when connected.
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, usb_bid));
    CHECK(27834, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && lookup(w, "backupDetailPage") != nullptr;
    }, 5000), "backupDetailPage did not open");
    QObject* detail_eject = lookup<QObject>(w, "backupDetailSafelyRemoveAction");
    CHECK(27835, detail_eject != nullptr && detail_eject->property("visible").toBool()
        && detail_eject->property("enabled").toBool(),
          "backupDetailSafelyRemoveAction must be visible and enabled when drive is connected");

    // DestinationDetailPage exposes Safely Remove action and triggers UDisks2 eject.
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, usb_did));
    CHECK(27836, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && lookup(w, "destinationDetailPage") != nullptr;
    }, 5000), "destinationDetailPage did not open");
    QObject* dest_eject = lookup<QObject>(w, "destSafelyRemoveAction");
    CHECK(27837, dest_eject != nullptr && dest_eject->property("visible").toBool()
        && dest_eject->property("enabled").toBool(),
          "destSafelyRemoveAction must be visible and enabled when drive is connected");

    QMetaObject::invokeMethod(dest_eject, "trigger");
    QQuickItem* dest_page = lookup(w, "destinationDetailPage");
    CHECK(27838, wait_until([&] {
        const QVariant data = dest_page->property("currentData");
        if (!data.isValid()) return false;
        const QVariantMap map = data.toMap();
        return !map.value(QStringLiteral("reachable")).toBool()
            && map.value(QStringLiteral("statusColorKind")).toString() == QStringLiteral("text")
            && map.value(QStringLiteral("statusIcon")).toString() == QStringLiteral("drive-removable-media")
            && map.value(QStringLiteral("statusText")).toString() == loc(lang, "Drive not plugged in", "Laufwerk nicht eingesteckt");
    }, 10000), "DestinationDetailPage did not switch to calm unplugged state after eject");
    CHECK(27848, !dest_eject->property("visible").toBool(),
          "destSafelyRemoveAction must be hidden once drive is ejected");

    // Return to OverviewPage and verify calm unplugged status (no red Overdue badge).
    a11y::switch_tab(w, 0);
    CHECK(27839, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && child_item(w, "overviewPage") != nullptr;
    }, 5000), "overviewPage did not reappear");
    a11y::settle(w);

    usb_card = find_overview_card(w, QStringLiteral("Photos"));
    CHECK(27840, usb_card != nullptr, "Photos card missing after eject");
    CHECK_EQ(27841, usb_card->property("statusIcon").toString(),
             QStringLiteral("drive-removable-media"),
             "Unplugged USB backup must show drive-removable-media icon");
    CHECK_EQ(27842, usb_card->property("statusColorKind").toString(),
             QStringLiteral("text"),
             "Unplugged USB backup must use calm text color (never negative/overdue)");
    CHECK_EQ(27843, usb_card->property("statusText").toString(),
             loc(lang, "Drive not plugged in", "Laufwerk nicht eingesteckt"),
             "Unplugged USB backup must show calm unplugged status");
    card_eject = child_item(usb_card, "overviewSafelyRemoveButton");
    CHECK(27844, card_eject != nullptr && !card_eject->isVisible(),
          "overviewSafelyRemoveButton must be hidden once drive is ejected");

    CHECK_RC(assert_window_layout_invariants(w, ov_opts, 27845));
    CHECK_RC(shot(w, out_path, 27846));
    return 0;
}

int run_usb_plugin_checks(
    QQuickWindow* w,
    QObject* backend,
    const QString& out_path,
    const QString& lang)
{
    CHECK(27801, wait_until([&] { return child_item(w, "overviewPage") != nullptr; }, 5000),
          "overviewPage did not appear");
    CHECK(27802, backend != nullptr, "appBackend missing");

    const QString usb_bid = a11y::backup_id(w, QStringLiteral("Photos"));
    const QString nas_bid = a11y::backup_id(w, QStringLiteral("Home"));
    CHECK(27803, !usb_bid.isEmpty() && !nas_bid.isEmpty(),
          "Photos and Home backup IDs missing");

    auto* dest_model = w->property("destinationsModelRef").value<QAbstractItemModel*>();
    QString usb_did;
    if (dest_model) {
        for (int i = 0; i < dest_model->rowCount(); ++i) {
            if (role_value(dest_model, i, "isRemovable").toBool()) {
                usb_did = role_value(dest_model, i, "destinationId").toString();
                break;
            }
        }
    }
    CHECK(27804, !usb_did.isEmpty(), "Removable destination ID missing");

    const QString layout_mode = w->width() < 600 ? QStringLiteral("narrow") : QStringLiteral("wide");

    CHECK_RC(check_schedule_ui(w, usb_bid, nas_bid, out_path, lang, layout_mode));
    CHECK_RC(check_usb_connected_and_eject(w, usb_bid, usb_did, out_path, lang, layout_mode));
    return 0;
}

} // namespace

void run_m9_s708_usb_plugin_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang)
{
    if (int rc = run_usb_plugin_checks(w, backend, out_path, lang); rc != 0) {
        smoke_fail("M9-S708", rc, QStringLiteral("USB plug-in backup GUI check failed"));
        return;
    }
    smoke_finish("M9-S708", warnings.get(), w, out_path);
}

} // namespace kestic::smoke
