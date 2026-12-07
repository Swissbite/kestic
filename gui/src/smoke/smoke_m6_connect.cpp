// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Offscreen GUI smoke scenes for M6-S06c: tray restore without destination (AC-M6-06-6),
// welcome connect wizard & routing (AC-M6-06-8), old-daily-key removal dialog (AC-M6-06-9),
// and read-only destination UI (AC-M6-06-10 (b)).

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m4_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"
#include <QAbstractItemModel>
#include <QCoreApplication>
#include <QDir>
#include <QFile>
#include <QQuickItem>
#include <QQuickWindow>

namespace kestic::smoke {
namespace {

bool wait_wizard_open(QQuickWindow* w, QObject** out_wiz) {
    return wait_until([&] {
        finish_incubation(w);
        *out_wiz = lookup<QObject>(w, "addDestinationWizard");
        return !pages_moving(w) && *out_wiz != nullptr;
    }, 5000);
}

bool wizard_closed(QQuickWindow* w) {
    QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
    return !w->property("inWizardLayer").toBool() && lookup(w, "addDestinationWizard") == nullptr;
}

int select_folder_and_fill(QQuickWindow* w, QObject* wizard, const QString& lang, const QString& name,
    const QString& folder, const QString& password, bool recovery, const QString& busy_shot = QString()) {
    QQuickItem* heading = lookup(w, "wizDestTypeHeading");
    CHECK(17201, heading && heading->isVisible(), "wizDestTypeHeading missing");
    CHECK_EQ(17202, heading->property("text").toString(),
        m3::loc(lang, "Where is your existing backup?", "Wo liegt Ihr bestehendes Backup?"),
        "AC-M6-06-8 (a): connect heading");

    QQuickItem* next = lookup(w, "wizDestNextButton");
    QQuickItem* folder_card = nullptr;
    CHECK(17203, wait_until([&] {
        finish_incubation(w);
        folder_card = lookup(w, "wizDestTypeCard_folder");
        return folder_card != nullptr && folder_card->isVisible() && next != nullptr;
    }, 5000), "step 1 controls present");
    m4::scroll_into_view(folder_card);
    a11y::settle(w);
    CHECK(17204, click_ui_item(w, folder_card, "folder card"), "select folder card");
    CHECK(17205, click_ui_item(w, next, "Step 1 Next"), "advance to step 2");

    QQuickItem* name_field = nullptr;
    QQuickItem* loc_field = nullptr;
    QQuickItem* pw_field = nullptr;
    CHECK(17206, wait_until([&] {
        finish_incubation(w);
        name_field = lookup(w, "wizDestNameField");
        loc_field = lookup(w, "wizDestLocationField");
        pw_field = lookup(w, "wizDestRepoPasswordField");
        return wizard->property("step").toInt() == 2 && name_field && loc_field && pw_field && pw_field->isVisible()
            && name_field->width() > 0.0
            && pw_field->mapToScene(QPointF(0, 0)).y() > name_field->mapToScene(QPointF(0, 0)).y();
    }, 5000), "step 2 details in connect mode");
    a11y::settle(w);

    CHECK(17207, enter_text_field(w, name_field, name, "Dest Name"), "enter name");
    m4::scroll_into_view(loc_field);
    a11y::settle(w);
    CHECK(17208, enter_text_field(w, loc_field, folder, "Dest Location"), "enter folder");
    m4::scroll_into_view(pw_field);
    a11y::settle(w);
    CHECK(17209, enter_text_field(w, pw_field, password, "Backup Password"), "enter password");

    if (recovery) {
        QQuickItem* rec = lookup(w, "wizDestRecoveryPassphraseCheck");
        CHECK(17210, rec && rec->isVisible(), "RecoveryPassphraseCheck visible");
        m4::scroll_into_view(rec);
        a11y::settle(w);
        CHECK(17211, click_ui_item(w, rec, "RecoveryPassphraseCheck"), "check recovery passphrase");
    }
    CHECK(17213, wizard->property("draft").value<QObject*>()->property("asRecoveryPassphrase").toBool() == recovery,
        "asRecoveryPassphrase matches recovery flag before Next");

    // Issue #464: busy indicator on AddDestinationWizard step 2 while connecting (real click).
    QQuickItem* busy_row = lookup(w, "wizDestSubmittingRow");
    QQuickItem* busy_ind = lookup(w, "wizDestSubmittingIndicator");
    QQuickItem* busy_lbl = lookup(w, "wizDestSubmittingLabel");
    QQuickItem* details_form = lookup(w, "wizDestDetailsForm");
    CHECK(17214, busy_row && !busy_row->isVisible() && busy_ind && !busy_ind->property("running").toBool(),
        "AddDestinationWizard step 2: busy indicator hidden and stopped when idle");
    CHECK(17215, details_form && details_form->isEnabled() && next->isEnabled(),
        "AddDestinationWizard step 2: controls enabled when idle");

    HoldGate hold(qEnvironmentVariable("KESTIC_SMOKE_HOLD_FILE"));
    CHECK(17212, next->isEnabled() && click_ui_item(w, next, "Step 2 Next"), "click Step 2 Next");

    CHECK(17216, wait_until([&] {
        return busy_row->isVisible() && busy_ind->isVisible() && busy_ind->property("running").toBool()
            && !details_form->isEnabled() && !next->isEnabled()
            && wizard->property("locked").toBool() && m3::count_visible(w, "wizardCancelButton") == 0;
    }, 15000), "AddDestinationWizard step 2: busy indicator visible and controls disabled while connecting");
    const QString connect_text = m3::loc(lang, "Connecting to destination\u2026", "Ziel wird verbunden\u2026");
    CHECK_EQ(17217, busy_lbl ? busy_lbl->property("text").toString() : QString(), connect_text,
        "AddDestinationWizard step 2: submitting label text");
    CHECK_EQ(17218, m3::accessible_name(busy_ind), connect_text,
        "AddDestinationWizard step 2: BusyIndicator Accessible.name");
    send_key(w, Qt::Key_Escape);
    QCoreApplication::processEvents();
    QObject* discard = lookup<QObject>(w, "discardDestDialog");
    CHECK(172191, !wizard_closed(w) && !(discard && is_open(discard)),
        "AddDestinationWizard step 2: Escape blocked while connecting");
    if (!busy_shot.isEmpty()) {
        a11y::settle(w);
        CHECK_RC(shot(w, busy_shot, 17219));
    }
    hold.release();
    return 0;
}

int finish_kit_step_if_shown(QQuickWindow* w, QObject* wizard, const QString& lang,
    const QString& busy_shot = QString()) {
    QQuickItem* stored = nullptr;
    CHECK(17220, wait_until([&] {
        return wizard->property("step").toInt() == 3 && (stored = lookup(w, "wizDestStoredCheck")) && stored->isVisible();
    }, 90000), "step 3 kit check");
    CHECK(17221, click_ui_item(w, stored, "stored check"), "check kit stored");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    QQuickItem* show_cmd = lookup(w, "wizDestShowCommandButton");
    QQuickItem* sheet_item = lookup(w, "wizDestKitSheet");
    QQuickItem* busy_row = lookup(w, "wizDestSubmittingRow");
    QQuickItem* busy_ind = lookup(w, "wizDestSubmittingIndicator");
    QQuickItem* busy_lbl = lookup(w, "wizDestSubmittingLabel");
    CHECK(17223, busy_row && !busy_row->isVisible() && busy_ind && !busy_ind->property("running").toBool(),
        "AddDestinationWizard connect kit step: busy indicator hidden and stopped when idle");
    HoldGate hold(qEnvironmentVariable("KESTIC_SMOKE_HOLD_FILE"));
    CHECK(17222, next && next->isEnabled() && click_ui_item(w, next, "Save Destination"), "click Save Destination");
    CHECK(17224, wait_until([&] {
        return busy_row->isVisible() && busy_ind->isVisible() && busy_ind->property("running").toBool()
            && !next->isEnabled() && sheet_item && !sheet_item->isEnabled()
            && show_cmd && !show_cmd->isEnabled()
            && wizard->property("locked").toBool() && m3::count_visible(w, "wizardCancelButton") == 0;
    }, 5000), "AddDestinationWizard connect kit step: busy indicator visible and controls disabled while saving");
    const QString save_text = m3::loc(lang,
        "Saving destination and activating recovery kit\u2026",
        "Ziel wird gespeichert und Wiederherstellungs-Kit wird aktiviert\u2026");
    CHECK_EQ(17225, busy_lbl ? busy_lbl->property("text").toString() : QString(), save_text,
        "AddDestinationWizard connect kit step: submitting label text");
    CHECK_EQ(17226, m3::accessible_name(busy_ind), save_text,
        "AddDestinationWizard connect kit step: BusyIndicator Accessible.name");
    send_key(w, Qt::Key_Escape);
    QCoreApplication::processEvents();
    CHECK(17228, !wizard_closed(w), "AddDestinationWizard connect kit step: Escape blocked while saving");
    if (!busy_shot.isEmpty()) {
        a11y::settle(w);
        CHECK_RC(shot(w, busy_shot, 17227));
    }
    hold.release();
    return 0;
}

int wait_summary(QQuickWindow* w, QObject* wizard) {
    QQuickItem* repo = nullptr;
    CHECK(17230, wait_until([&] {
        return wizard->property("step").toInt() == 4
            && (repo = lookup(w, "wizDestSummaryRepository")) && repo->isVisible();
    }, 90000), "summary step visible");
    return 0;
}

// AC-M6-06-6 (b, c): started with `--show-restore` and 0 destinations -> opens connect wizard,
// then lands in «Restore» showing all snapshots.
int tray_restore_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString folder = qEnvironmentVariable("KESTIC_SMOKE_FOLDER");
    const QString password = qEnvironmentVariable("KESTIC_SMOKE_REPO_PASSWORD");
    CHECK(17240, !folder.isEmpty() && !password.isEmpty(), "KESTIC_SMOKE_* not set");

    QObject* wizard = nullptr;
    CHECK(17241, wait_wizard_open(w, &wizard), "AC-M6-06-6 (b): --show-restore opened connect wizard");
    CHECK_EQ(17242, wizard->property("setupMode").toString(), QStringLiteral("connect"),
        "AC-M6-06-6 (b): wizard is in connect mode");

    CHECK_RC(select_folder_and_fill(w, wizard, lang, QStringLiteral("NAS"), folder, password, false,
        m4::screenshot_variant(out_path, "-step2-submitting")));
    CHECK_RC(finish_kit_step_if_shown(w, wizard, lang, m4::screenshot_variant(out_path, "-kit-submitting")));
    CHECK_RC(wait_summary(w, wizard));

    QQuickItem* close_btn = lookup(w, "wizDestCloseButton");
    CHECK(17243, close_btn && click_ui_item(w, close_btn, "Close"), "click Close");
    CHECK(17244, wait_until([&] { return wizard_closed(w); }, 5000), "wizard closed");

    CHECK(17245, wait_until([&] {
        return w->property("activeTab").toInt() == 4 && lookup(w, "restorePage") != nullptr;
    }, 5000), "AC-M6-06-6 (c): landed on Restore tab");

    QAbstractItemModel* groups = qobject_cast<QAbstractItemModel*>(w->property("restoreGroupsModelRef").value<QObject*>());
    CHECK(17246, wait_until([&] {
        return groups && groups->rowCount() > 0;
    }, 30000), "AC-M6-06-6 (c): Restore shows snapshots of connected destination");

    a11y::settle(w);
    return shot(w, out_path, 17247);
}

// AC-M6-06-8 (a, b): Welcome «Connect Existing Backup…» -> Overview «Backups found on ‹NAS›».
int welcome_found_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString folder = qEnvironmentVariable("KESTIC_SMOKE_FOLDER");
    const QString password = qEnvironmentVariable("KESTIC_SMOKE_REPO_PASSWORD");
    CHECK(17250, !folder.isEmpty() && !password.isEmpty(), "KESTIC_SMOKE_* not set");

    QQuickItem* connect_btn = nullptr;
    CHECK(17251, wait_until([&] {
        finish_incubation(w);
        return (connect_btn = lookup(w, "connectExistingButton")) && connect_btn->isVisible() && connect_btn->isEnabled();
    }, 5000), "connectExistingButton visible");
    CHECK(17252, click_ui_item(w, connect_btn, "Connect Existing Backup"), "click Connect Existing Backup");

    QObject* wizard = nullptr;
    CHECK(17253, wait_wizard_open(w, &wizard), "wizard opened");
    CHECK_RC(select_folder_and_fill(w, wizard, lang, QStringLiteral("NAS"), folder, password, false));
    CHECK_RC(finish_kit_step_if_shown(w, wizard, lang));
    CHECK_RC(wait_summary(w, wizard));

    QQuickItem* close_btn = lookup(w, "wizDestCloseButton");
    CHECK(17254, close_btn && click_ui_item(w, close_btn, "Close"), "click Close");
    CHECK(17255, wait_until([&] { return wizard_closed(w); }, 5000), "wizard closed");

    QQuickItem* found_view = nullptr;
    CHECK(17256, wait_until([&] {
        return w->property("activeTab").toInt() == 0
            && (found_view = lookup(w, "foundBackupsView")) && found_view->isVisible();
    }, 30000), "AC-M6-06-8 (b): landed on Overview foundBackupsView");
    CHECK(17257, m3::count_visible(w, "welcomeView") == 0, "AC-M6-06-8 (b): did not return to Welcome");

    a11y::settle(w);
    return shot(w, out_path, 17258);
}

// AC-M6-06-9 (a, b, c): connecting with recovery passphrase opens oldDailyKeyDialog.
int recovery_key_offer_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString folder = qEnvironmentVariable("KESTIC_SMOKE_FOLDER");
    const QString password = qEnvironmentVariable("KESTIC_SMOKE_REPO_PASSWORD");
    const QString action = qEnvironmentVariable("KESTIC_SMOKE_KEY_ACTION");
    CHECK(17260, !folder.isEmpty() && !password.isEmpty(), "KESTIC_SMOKE_* not set");

    QQuickItem* connect_btn = nullptr;
    CHECK(17261, wait_until([&] {
        finish_incubation(w);
        return (connect_btn = lookup(w, "connectExistingButton")) && connect_btn->isVisible() && connect_btn->isEnabled();
    }, 5000), "connectExistingButton visible");
    CHECK(17262, click_ui_item(w, connect_btn, "Connect Existing Backup"), "click Connect Existing Backup");

    QObject* wizard = nullptr;
    CHECK(17263, wait_wizard_open(w, &wizard), "wizard opened");
    CHECK_RC(select_folder_and_fill(w, wizard, lang, QStringLiteral("NAS"), folder, password, true));

    QObject* dialog = nullptr;
    CHECK(17264, wait_until([&] {
        dialog = lookup<QObject>(w, "oldDailyKeyDialog");
        return dialog != nullptr && is_open(dialog);
    }, 90000), "AC-M6-06-9: oldDailyKeyDialog opened");

    QQuickItem* warn = lookup(w, "oldDailyKeyWarning");
    CHECK(17265, warn && warn->isVisible(), "AC-M6-06-9 (b): warning visible");
    CHECK_EQ(17266, warn->property("text").toString(),
        m3::loc(lang,
            "Every computer and every script using this password will no longer have access.",
            "Jeder Computer und jedes Skript, das dieses Passwort verwendet, hat danach keinen Zugriff mehr."),
        "AC-M6-06-9 (b): warning text");

    QQuickItem* key0 = lookup(w, "oldDailyKeyEntry_0");
    QQuickItem* key1 = lookup(w, "oldDailyKeyEntry_1");
    CHECK(17267, key0 && key0->isVisible() && key1 && key1->isVisible(),
        "AC-M6-06-9 (a): lists keys from restic key list");
    CHECK(17268, key0->property("text").toString().contains(QStringLiteral("@")),
        "AC-M6-06-9 (a): key entry shows user@host");

    QObject* keep_act = lookup<QObject>(w, "oldDailyKeyKeepAction");
    CHECK(17269, keep_act && keep_act->property("highlighted").toBool(),
        "AC-M6-06-9 (c): Keep is highlighted as default button");
    CHECK_EQ(17270, keep_act->property("text").toString(),
        m3::loc(lang, "Keep", "Behalten"), "AC-M6-06-9 (c): Keep label");

    a11y::settle(w);
    CHECK_RC(shot(w, out_path, 17271));

    // Issue #464: real RemoveOldDailyKey call shows busy indicator, blocks Escape/close, and
    // restores focus to Keep on failure.
    QQuickItem* busy_row = lookup(w, "oldDailyKeyBusyRow");
    QQuickItem* busy_ind = lookup(w, "oldDailyKeyBusyIndicator");
    QQuickItem* busy_lbl = lookup(w, "oldDailyKeyBusyLabel");
    auto* footer = dialog->property("footer").value<QQuickItem*>();
    QQuickItem* keep_btn = footer ? visible_button(footer, "Keep|Behalten") : nullptr;
    QQuickItem* remove_btn = footer ? visible_button(footer, "Remove Old Key|Alten Schlüssel entfernen") : nullptr;
    CHECK(17277, busy_row && !busy_row->isVisible() && busy_ind && !busy_ind->property("running").toBool(),
        "oldDailyKeyDialog: busy indicator hidden and stopped when idle");
    CHECK(17278, keep_btn && keep_btn->isEnabled() && remove_btn && remove_btn->isEnabled()
        && dialog->property("showCloseButton").toBool(),
        "oldDailyKeyDialog: footer buttons and close button enabled when idle");

    const QString keys_dir = QDir(folder).filePath(QStringLiteral("keys"));
    const bool simulate_fail = (action != QLatin1String("remove"));
    if (simulate_fail) {
        CHECK(17272, QFile::setPermissions(keys_dir,
            QFileDevice::ReadOwner | QFileDevice::ExeOwner | QFileDevice::ReadGroup | QFileDevice::ExeGroup),
            "make keys dir read-only to test failed RemoveOldDailyKey");
    }

    HoldGate hold(qEnvironmentVariable("KESTIC_SMOKE_HOLD_FILE"));
    CHECK(172797, click_ui_item(w, remove_btn, "Remove Old Key"), "click Remove Old Key button");
    CHECK(17279, wait_until([&] {
        return busy_row->isVisible() && busy_ind->isVisible() && busy_ind->property("running").toBool()
            && !keep_btn->isEnabled() && !remove_btn->isEnabled()
            && !dialog->property("showCloseButton").toBool() && dialog->property("closePolicy").toInt() == 0;
    }, 5000), "oldDailyKeyDialog: busy indicator visible, closePolicy NoAutoClose, buttons disabled while busy");
    const QString remove_text = m3::loc(lang, "Removing old key\u2026", "Alter Schlüssel wird entfernt\u2026");
    CHECK_EQ(172791, busy_lbl ? busy_lbl->property("text").toString() : QString(), remove_text,
        "oldDailyKeyDialog: busy label text");
    CHECK_EQ(172792, m3::accessible_name(busy_ind), remove_text,
        "oldDailyKeyDialog: BusyIndicator Accessible.name");
    send_key(w, Qt::Key_Escape);
    QCoreApplication::processEvents();
    CHECK(172795, is_open(dialog), "oldDailyKeyDialog: Escape blocked while busy");
    a11y::settle(w);
    CHECK_RC(shot(w, m4::screenshot_variant(out_path, "-busy"), 172793));
    hold.release();

    if (simulate_fail) {
        QQuickItem* err_msg = nullptr;
        CHECK(172794, wait_until([&] {
            err_msg = lookup(w, "oldDailyKeyError");
            return !dialog->property("busy").toBool() && !busy_row->isVisible()
                && !busy_ind->property("running").toBool() && err_msg && err_msg->isVisible()
                && keep_btn->isEnabled() && dialog->property("showCloseButton").toBool();
        }, 30000), "oldDailyKeyDialog: error shown and busy indicator hidden after failed removal");
        QFile::setPermissions(keys_dir,
            QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner);
        CHECK(172796, wait_until([&] { return keep_btn->hasActiveFocus(); }, 2000),
            "oldDailyKeyDialog: Keep button regains active focus after failed removal");
        send_key(w, Qt::Key_Return);
    }
    CHECK(17273, wait_until([&] { return !is_open(dialog); }, 30000), "oldDailyKeyDialog closed");
    if (!simulate_fail) {
        QCoreApplication::processEvents();
        CHECK(172798, w->activeFocusItem() != keep_btn,
            "oldDailyKeyDialog: Keep button does not reclaim focus while closing after success");
    }

    CHECK_RC(wait_summary(w, wizard));
    QQuickItem* close_btn = lookup(w, "wizDestCloseButton");
    CHECK(17274, close_btn && click_ui_item(w, close_btn, "Close"), "click Close");
    CHECK(17275, wait_until([&] { return wizard_closed(w); }, 5000), "wizard closed");
    CHECK(17276, wait_until([&] { return w->property("activeTab").toInt() == 4; }, 5000),
        "AC-M6-06-8 (b): landed in Restore when no other-host Kestic backups");
    return 0;
}

// AC-M6-06-10 (b): read-only connect UI + status display + disabled write actions.
int read_only_ui_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString folder = qEnvironmentVariable("KESTIC_SMOKE_FOLDER");
    const QString password = qEnvironmentVariable("KESTIC_SMOKE_REPO_PASSWORD");
    CHECK(17280, !folder.isEmpty() && !password.isEmpty(), "KESTIC_SMOKE_* not set");

    QQuickItem* connect_btn = nullptr;
    CHECK(17281, wait_until([&] {
        finish_incubation(w);
        return (connect_btn = lookup(w, "connectExistingButton")) && connect_btn->isVisible() && connect_btn->isEnabled();
    }, 5000), "connectExistingButton visible");
    CHECK(17282, click_ui_item(w, connect_btn, "Connect Existing Backup"), "click Connect Existing Backup");

    QObject* wizard = nullptr;
    CHECK(17283, wait_wizard_open(w, &wizard), "wizard opened");
    CHECK_RC(select_folder_and_fill(w, wizard, lang, QStringLiteral("ReadOnlyNAS"), folder, password, true));
    CHECK_RC(wait_summary(w, wizard));

    QQuickItem* ro_notice = lookup(w, "wizDestSummaryReadOnlyNotice");
    CHECK(17284, ro_notice && ro_notice->isVisible(), "read-only notice visible on summary");
    CHECK(17285, lookup(w, "oldDailyKeyDialog") == nullptr || !is_open(lookup<QObject>(w, "oldDailyKeyDialog")),
        "no old-daily-key dialog for read-only destination");

    QQuickItem* close_btn = lookup(w, "wizDestCloseButton");
    CHECK(17286, close_btn && click_ui_item(w, close_btn, "Close"), "click Close");
    CHECK(17287, wait_until([&] { return wizard_closed(w); }, 5000), "wizard closed");

    QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, 2));
    QAbstractItemModel* dests = qobject_cast<QAbstractItemModel*>(w->property("destinationsModelRef").value<QObject*>());
    CHECK(17288, wait_until([&] {
        return dests && dests->rowCount() == 1;
    }, 5000), "DestinationsModel has 1 row");

    const QString status = role_value(dests, 0, "statusText").toString();
    CHECK(17289, status.contains(m3::loc(lang, "Read-only", "Nur lesen")),
        qPrintable(QStringLiteral("AC-M6-06-10 (b): statusText «%1» does not say Read-only").arg(status)));

    const QString dest_id = role_value(dests, 0, "destinationId").toString();
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    QQuickItem* banner = nullptr;
    CHECK(17290, wait_until([&] {
        finish_incubation(w);
        banner = lookup(w, "destReadOnlyBanner");
        return !pages_moving(w) && banner && banner->isVisible();
    }, 5000), "AC-M6-06-10 (b): destReadOnlyBanner visible");

    QQuickItem* maint_row = lookup(w, "editMaintenanceRow");
    QQuickItem* kit_row = lookup(w, "recoveryKitRow");
    QQuickItem* adopt_row = lookup(w, "adoptBackupsRow");
    CHECK(17291, maint_row && !maint_row->isEnabled(), "editMaintenanceRow disabled on read-only");
    CHECK(17292, kit_row && !kit_row->isEnabled(), "recoveryKitRow disabled on read-only");
    CHECK(17293, !kit_row->property("labelText").toString().contains(m3::loc(lang, "Kit missing", "Kit fehlt")),
        "AC-M6-06-10 (a): no Kit missing hint on read-only");
    CHECK(17294, adopt_row && !adopt_row->isEnabled(), "adoptBackupsRow disabled on read-only");

    a11y::settle(w);
    return shot(w, out_path, 17295);
}

} // namespace

void run_connect_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, const QString&, const QString&)> kScenarios[] = {
        { "m6-connect-tray-restore", tray_restore_checks },
        { "m6-connect-welcome-found", welcome_found_checks },
        { "m6-connect-recovery-key-offer", recovery_key_offer_checks },
        { "m6-connect-read-only", read_only_ui_checks },
    };
    int rc = -1;
    if (auto* fn = find_scenario(kScenarios, scene)) {
        rc = fn(window, lang, out_path);
    }
    exit_scenario("M6", scene, rc, 17299, *warnings);
}

} // namespace kestic::smoke
