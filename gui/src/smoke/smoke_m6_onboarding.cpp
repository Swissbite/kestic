// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S01 onboarding wizard smoke scenes: first-backup setup, cancel, outdated restic,
// UX refinements, source-is-other-repo warning, and connect missing-repo feedback.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m4_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"
#include <QCoreApplication>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QMetaProperty>
#include <QPointer>
#include <QQuickItem>
#include <QRegularExpression>
#include <QUrl>

namespace kestic::smoke {

namespace {

using a11y::call;
using a11y::settle;

int s01_onboarding_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString name = qEnvironmentVariable("KESTIC_SMOKE_DEST_NAME");
    const QString folder = qEnvironmentVariable("KESTIC_SMOKE_FOLDER");
    const QString password = qEnvironmentVariable("KESTIC_SMOKE_NEW_PASSWORD");
    CHECK(17000, !name.isEmpty() && !folder.isEmpty() && !password.isEmpty(), "KESTIC_SMOKE_* not set");

    QQuickItem* setup_btn = nullptr;
    CHECK(17001, wait_until([&] {
        finish_incubation(w);
        return (setup_btn = lookup(w, "setupFirstBackupButton")) && setup_btn->isVisible();
    }, 5000), "welcome setupFirstBackupButton not visible");
    CHECK(17002, click_ui_item(w, setup_btn, "Set Up First Backup"), "click setupFirstBackupButton");

    QObject* wizard = nullptr;
    CHECK(17003, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (wizard = lookup<QObject>(w, "newBackupWizard")) != nullptr;
    }, 5000), "newBackupWizard did not open");
    CHECK(17004, wizard->property("integratedDestFlow").toBool(), "must use integrated destination flow");
    CHECK(17005, wizard->property("totalSteps").toInt() == 5, "AC-M6-01-1: exactly 5 steps");
    CHECK_EQ(17006, wizard->property("sourcePath").toString(), QDir::homePath(), "AC-M6-01-2(a): default source is $HOME");
    settle(w);
    CHECK(17007, save_screenshot(w, m4::screenshot_variant(out_path, "-step1")), "step 1 screenshot");

    const bool is_wide = w->width() >= 700;
    QQuickItem* next = lookup(w, "wizBackupNextButton");
    CHECK(17008, next && click_ui_item(w, next, "Step 1 Next"), "advance to step 2");
    QQuickItem* drive_card = nullptr;
    QQuickItem* folder_card = nullptr;
    QQuickItem* sftp_card = nullptr;
    QQuickItem* rest_card = nullptr;
    QQuickItem* cloud_card = nullptr;
    QQuickItem* rclone_card = nullptr;
    QQuickItem* needs_section = nullptr;
    CHECK(17009, wait_until([&] {
        finish_incubation(w);
        drive_card = lookup(w, "wizBackupDestTypeCard_drive");
        folder_card = lookup(w, "wizBackupDestTypeCard_folder");
        sftp_card = lookup(w, "wizBackupDestTypeCard_sftp");
        rest_card = lookup(w, "wizBackupDestTypeCard_rest");
        cloud_card = lookup(w, "wizBackupDestTypeCard_cloud");
        rclone_card = lookup(w, "wizBackupDestTypeCard_rclone");
        needs_section = lookup(w, "wizBackupDestNeedsInstallationSection");
        return drive_card && folder_card && sftp_card && rest_card && cloud_card
            && rclone_card && rclone_card->isVisible() && needs_section && needs_section->isVisible();
    }, 5000), "step 2 target type cards visible");
    settle(w);
    const qreal needs_y = needs_section->mapToScene(QPointF(0, 0)).y();
    CHECK(17010,
        drive_card->mapToScene(QPointF(0, 0)).y() < needs_y
            && folder_card->mapToScene(QPointF(0, 0)).y() < needs_y
            && sftp_card->mapToScene(QPointF(0, 0)).y() < needs_y
            && rest_card->mapToScene(QPointF(0, 0)).y() < needs_y
            && cloud_card->mapToScene(QPointF(0, 0)).y() < needs_y
            && rclone_card->mapToScene(QPointF(0, 0)).y() > needs_y,
        "AC-M6-01-3(a): all ready cards appear before Needs Installation and rclone");
    m4::scroll_into_view(rclone_card);
    settle(w);
    CHECK(17011, click_ui_item(w, rclone_card, "rclone card"), "select rclone card");
    QQuickItem* pkg_label = nullptr;
    CHECK(17012, wait_until([&] {
        finish_incubation(w);
        pkg_label = lookup(w, "wizBackupDestInstallPackageLabel");
        return pkg_label && pkg_label->isVisible()
            && pkg_label->property("text").toString().contains(QLatin1String("rclone"));
    }, 3000), "AC-M6-01-3(b): rclone shows package name rclone");
    m4::scroll_into_view(folder_card);
    settle(w);
    CHECK(17013, save_screenshot(w, m4::screenshot_variant(out_path, "-step2")), "step 2 screenshot");
    CHECK(17014, click_ui_item(w, folder_card, "folder card"), "select folder card");
    CHECK(17015, click_ui_item(w, next, "Step 2 Next"), "advance to step 3");

    CHECK(17016, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("dest_details");
    }, 3000), "step 3 dest_details");
    QQuickItem* name_field = lookup(w, "wizBackupDestNameField");
    QQuickItem* loc_field = lookup(w, "wizBackupDestLocationField");
    QQuickItem* test_btn = lookup(w, "wizBackupDestTestButton");
    CHECK(17017, name_field && loc_field && test_btn, "step 3 fields present");
    CHECK(17018, enter_text_field(w, name_field, name, "Dest Name"), "enter Dest Name");
    CHECK(17019, enter_text_field(w, loc_field, folder, "Dest Location"), "enter Dest Location");
    CHECK(17020, click_ui_item(w, test_btn, "Test Connection"), "run connection test");
    QObject* draft = wizard->property("draft").value<QObject*>();
    CHECK(17021, wait_until([&] { return draft && draft->property("connectionAccepted").toBool(); }, 10000), "connection test enables Next");
    settle(w);
    CHECK(17022, save_screenshot(w, m4::screenshot_variant(out_path, "-step3")), "step 3 screenshot");
    CHECK(17023, click_ui_item(w, next, "Step 3 Next"), "advance to step 4");

    CHECK(17024, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("dest_security");
    }, 3000), "step 4 dest_security");
    QQuickItem* pw_field = lookup(w, "wizBackupDestPasswordField");
    QQuickItem* pw_confirm = lookup(w, "wizBackupDestPasswordConfirmField");
    QQuickItem* stored = lookup(w, "wizBackupDestStoredCheck");
    CHECK(17025, pw_field && pw_confirm && stored, "step 4 password and kit fields visible");
    CHECK(17026, enter_text_field(w, pw_field, password, "Backup Password"), "enter Backup Password");
    CHECK(17027, enter_text_field(w, pw_confirm, password, "Repeat Password"), "enter Repeat Password");
    settle(w);
    CHECK(17028, !next->isEnabled(), "AC-M6-01-6(a): Next disabled before kit confirmation");
    m4::scroll_into_view(stored);
    settle(w);
    CHECK(17029, click_ui_item(w, stored, "Stored Check"), "confirm kit stored");
    CHECK(17030, wait_until([&] { return next->isEnabled(); }, 3000), "Next enabled after kit confirmation");
    settle(w);
    CHECK(17031, save_screenshot(w, m4::screenshot_variant(out_path, "-step4")), "step 4 screenshot");
    CHECK(17032, !QFile::exists(folder + QStringLiteral("/config")), "AC-M6-01-8(a): no repo created at step 4");
    CHECK(17033, click_ui_item(w, next, "Step 4 Next"), "advance to step 5");

    CHECK(17034, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("summary");
    }, 3000), "step 5 summary");
    QQuickItem* start_now = lookup(w, "wizBackupStartNowButton");
    QQuickItem* save_later = lookup(w, "wizBackupSaveLaterButton");
    QQuickItem* estimate = lookup(w, "wizBackupEstimateLabel");
    CHECK(17035, start_now && start_now->isVisible() && start_now->isEnabled(), "AC-M6-01-1: Back Up Now ready");
    CHECK(17036, save_later && save_later->isVisible() && save_later->isEnabled(), "AC-M6-01-9: Save Later ready");
    CHECK(17037, wait_until([&] {
        return wizard->property("draftDryRunState").toString() == QLatin1String("done")
            && estimate && estimate->isVisible()
            && !estimate->property("text").toString().isEmpty();
    }, 15000), "AC-M6-01-5: dry-run size estimate displayed");
    settle(w);
    if (is_wide) {
        QQuickItem* cancel_btn = lookup(w, "wizardCancelButton");
        CHECK(17038, cancel_btn && qAbs(save_later->mapToScene(QPointF(0, 0)).y() - cancel_btn->mapToScene(QPointF(0, 0)).y()) < 2.0,
            "wide layout keeps footer buttons on one row");
    }
    CHECK(17039, save_screenshot(w, m4::screenshot_variant(out_path, "-step5")), "step 5 screenshot");
    CHECK(17040, click_ui_item(w, save_later, "Save, Back Up Later"), "click Save, Back Up Later");
    CHECK(17041, wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 30000), "wizard closes after save");
    settle(w);
    CHECK(17042, save_screenshot(w, out_path), "overview screenshot");
    Q_UNUSED(lang);
    return 0;
}

int s01_cancel_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    Q_UNUSED(lang);
    const QString name = qEnvironmentVariable("KESTIC_SMOKE_DEST_NAME");
    const QString folder = qEnvironmentVariable("KESTIC_SMOKE_FOLDER");
    const QString password = qEnvironmentVariable("KESTIC_SMOKE_NEW_PASSWORD");
    CHECK(17043, !name.isEmpty() && !folder.isEmpty() && !password.isEmpty(), "KESTIC_SMOKE_* not set");

    QQuickItem* setup_btn = nullptr;
    CHECK(17044, wait_until([&] {
        finish_incubation(w);
        return (setup_btn = lookup(w, "setupFirstBackupButton")) && setup_btn->isVisible();
    }, 5000), "welcome setupFirstBackupButton not visible");
    CHECK(17045, click_ui_item(w, setup_btn, "Set Up First Backup"), "click setupFirstBackupButton");

    QObject* wizard = nullptr;
    CHECK(17046, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (wizard = lookup<QObject>(w, "newBackupWizard")) != nullptr;
    }, 5000), "newBackupWizard did not open");
    QQuickItem* next = lookup(w, "wizBackupNextButton");
    CHECK(17047, next && click_ui_item(w, next, "Step 1 Next"), "advance to step 2");
    QQuickItem* folder_card = nullptr;
    CHECK(17048, wait_until([&] {
        finish_incubation(w);
        return (folder_card = lookup(w, "wizBackupDestTypeCard_folder")) && folder_card->isVisible();
    }, 5000), "folder card visible");
    m4::scroll_into_view(folder_card);
    settle(w);
    CHECK(17049, click_ui_item(w, folder_card, "folder card"), "select folder card");
    CHECK(17050, click_ui_item(w, next, "Step 2 Next"), "advance to step 3");

    CHECK(17051, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("dest_details");
    }, 3000), "step 3 dest_details");
    QQuickItem* name_field = lookup(w, "wizBackupDestNameField");
    QQuickItem* loc_field = lookup(w, "wizBackupDestLocationField");
    QQuickItem* test_btn = lookup(w, "wizBackupDestTestButton");
    CHECK(17052, enter_text_field(w, name_field, name, "Dest Name"), "enter Dest Name");
    CHECK(17053, enter_text_field(w, loc_field, folder, "Dest Location"), "enter Dest Location");
    CHECK(17054, click_ui_item(w, test_btn, "Test Connection"), "run connection test");
    QObject* draft = wizard->property("draft").value<QObject*>();
    CHECK(17055, wait_until([&] { return draft && draft->property("connectionAccepted").toBool(); }, 10000), "connection test enables Next");
    CHECK(17056, click_ui_item(w, next, "Step 3 Next"), "advance to step 4");

    CHECK(17057, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("dest_security");
    }, 3000), "step 4 dest_security");
    QQuickItem* pw_field = lookup(w, "wizBackupDestPasswordField");
    QQuickItem* pw_confirm = lookup(w, "wizBackupDestPasswordConfirmField");
    QQuickItem* stored = lookup(w, "wizBackupDestStoredCheck");
    CHECK(17058, enter_text_field(w, pw_field, password, "Backup Password"), "enter Backup Password");
    CHECK(17059, enter_text_field(w, pw_confirm, password, "Repeat Password"), "enter Repeat Password");
    m4::scroll_into_view(stored);
    settle(w);
    CHECK(17060, click_ui_item(w, stored, "Stored Check"), "confirm kit stored");

    QQuickItem* cancel_btn = lookup(w, "wizardCancelButton");
    CHECK(17061, cancel_btn && click_ui_item(w, cancel_btn, "Cancel"), "click Cancel at step 4");
    QObject* dlg = nullptr;
    CHECK(17062, wait_until([&] {
        finish_incubation(w);
        dlg = lookup<QObject>(w, "discardBackupDialog");
        return dlg && dlg->property("opened").toBool();
    }, 3000), "discard dialog visible");
    CHECK(17063, QMetaObject::invokeMethod(dlg, "discarded"), "invoke discarded");
    CHECK(17064, wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 5000), "wizard closed after discard");
    settle(w);
    CHECK(17065, save_screenshot(w, out_path), "cancel overview screenshot");
    return 0;
}

int s01_restic_outdated_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString folder = qEnvironmentVariable("KESTIC_SMOKE_FOLDER");
    const bool restic_missing = qEnvironmentVariable("KESTIC_SMOKE_RESTIC_MISSING") == QLatin1String("1");
    const bool test_download = qEnvironmentVariable("KESTIC_SMOKE_RESTIC_DOWNLOAD") == QLatin1String("1");
    CHECK(17100, !folder.isEmpty(), "KESTIC_SMOKE_FOLDER not set");

    QQuickItem* welcome_banner = nullptr;
    QQuickItem* connect_btn = nullptr;
    QQuickItem* connect_reason = nullptr;
    QQuickItem* setup_btn = nullptr;
    CHECK(17101, wait_until([&] {
        finish_incubation(w);
        welcome_banner = lookup(w, "welcomeResticInfoBanner");
        connect_btn = lookup(w, "connectExistingButton");
        connect_reason = lookup(w, "connectExistingDisabledReason");
        setup_btn = lookup(w, "setupFirstBackupButton");
        return welcome_banner && welcome_banner->isVisible() && connect_btn && setup_btn && setup_btn->isVisible();
    }, 5000), "AC-M6-01-15(a): welcomeResticInfoBanner visible");
    CHECK(17102,
        welcome_banner->property("text").toString().contains(
            m3::loc(lang, "Kestic needs the helper program restic in version 0.18 or newer.",
                "Kestic braucht das Hilfsprogramm restic in Version 0.18 oder neuer.")),
        "AC-M6-01-15(a): welcome banner text");
    QQuickItem* red_banner = lookup(w, "blockingStatusBanner");
    CHECK(17103, !red_banner || !red_banner->isVisible(), "AC-M6-01-15(b): no red error bar on Welcome");
    CHECK(17104, !connect_btn->isEnabled(), "AC-M6-01-15(c): Connect Existing Backup disabled");
    CHECK(17105, connect_reason && connect_reason->isVisible()
        && connect_reason->property("text").toString().contains(
            m3::loc(lang, "0.18", "0.18")),
        "AC-M6-01-15(c): disabled reason visible");
    settle(w);
    CHECK(17106, save_screenshot(w, m4::screenshot_variant(out_path, "-welcome")), "welcome outdated restic screenshot");

    CHECK(17107, click_ui_item(w, setup_btn, "Set Up First Backup"), "open onboarding wizard");
    QObject* wizard = nullptr;
    CHECK(17108, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (wizard = lookup<QObject>(w, "newBackupWizard")) != nullptr;
    }, 5000), "newBackupWizard opened");
    QQuickItem* next = lookup(w, "wizBackupNextButton");
    CHECK(17109, next && next->isEnabled(), "AC-M6-01-11(a): step 1 source Next enabled");
    CHECK(17110, click_ui_item(w, next, "Step 1 Next"), "advance to step 2");

    QQuickItem* wiz_banner = nullptr;
    QQuickItem* folder_card = nullptr;
    CHECK(17111, wait_until([&] {
        finish_incubation(w);
        wiz_banner = lookup(w, "wizResticBanner");
        folder_card = lookup(w, "wizBackupDestTypeCard_folder");
        return wiz_banner && wiz_banner->isVisible() && folder_card && folder_card->isVisible();
    }, 5000), "AC-M6-01-10: wizResticBanner visible on dest_type");
    const QString banner_txt = wiz_banner->property("text").toString();
    if (restic_missing) {
        CHECK(171120, banner_txt.contains(m3::loc(lang, "restic not found", "restic nicht gefunden")),
            "AC-M6-01-10(a): missing restic text");
    } else {
        CHECK(17112, banner_txt.contains(m3::loc(lang, "restic 0.16.4 found, at least 0.18.0 required",
                "restic 0.16.4 gefunden, mindestens 0.18.0 nötig")),
            "AC-M6-01-10(a): found and required version text");
    }
    CHECK(17113, banner_txt.contains(m3::loc(lang, "older versions do not report errors",
            "Ältere Versionen melden Fehler")),
        "AC-M6-01-10(b): 1-sentence explanation");
    QObject* dl_action = lookup<QObject>(w, "wizDownloadResticAction");
    CHECK(17114, dl_action && dl_action->property("enabled").toBool(), "AC-M6-01-10(c): Download restic action offered");
    settle(w);
    CHECK(17115, save_screenshot(w, m4::screenshot_variant(out_path, "-step2")), "step 2 restic banner screenshot");

    m4::scroll_into_view(folder_card);
    settle(w);
    CHECK(17116, click_ui_item(w, folder_card, "folder card"), "select folder card");
    CHECK(17117, click_ui_item(w, next, "Step 2 Next"), "advance to step 3");

    CHECK(17118, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("dest_details");
    }, 3000), "step 3 dest_details");
    QQuickItem* loc_field = lookup(w, "wizBackupDestLocationField");
    QQuickItem* test_btn = lookup(w, "wizBackupDestTestButton");
    QQuickItem* test_reason = lookup(w, "wizBackupDestTestDisabledReason");
    QQuickItem* name_field_wait = lookup(w, "wizBackupDestNameField");
    wait_until([&] { return name_field_wait && name_field_wait->hasActiveFocus(); }, 1000);
    m4::scroll_into_view(loc_field);
    settle(w);
    CHECK(17119, enter_text_field(w, loc_field, folder, "Dest Location"), "AC-M6-01-11(a): fill Dest Location");
    CHECK(17120, test_btn && !test_btn->isEnabled(), "AC-M6-01-11(b): Test Connection disabled");
    CHECK(17121, test_reason && test_reason->isVisible(), "AC-M6-01-11(b): disabled reason visible");
    CHECK(17122, !next->isEnabled(), "AC-M6-01-11(b): Next disabled without restic");

    if (test_download) {
        QObject* backend = lookup<QObject>(w, "appBackend");
        QObject* dl_action_step3 = lookup<QObject>(w, "wizDownloadResticAction");
        CHECK(17123, dl_action_step3 && QMetaObject::invokeMethod(dl_action_step3, "trigger"),
            "AC-M6-01-11(c): trigger in-place restic install via banner action");
        CHECK(17124, wait_until([&] {
            return backend && backend->property("restic_valid").toBool()
                && wizard->property("currentStage").toString() == QLatin1String("dest_details");
        }, 30000), "AC-M6-01-11(c): restic becomes valid at same step without restart");
        CHECK(17125, wait_until([&] {
            return test_btn->isEnabled() && next->isEnabled();
        }, 3000), "AC-M6-01-11(c): Test and Next enabled after download");
    }
    settle(w);
    CHECK(17126, save_screenshot(w, out_path), "restic outdated step 3 screenshot");
    return 0;
}

int s01_ux_wizard_steps_1_to_4(
    QQuickWindow* w,
    const QString& lang,
    const QString& folder,
    const QString& password,
    bool expect_other_repo,
    bool expert_mode,
    QObject*& wizard
) {
    QQuickItem* setup_btn = nullptr;
    CHECK(17131, wait_until([&] {
        finish_incubation(w);
        return (setup_btn = lookup(w, "setupFirstBackupButton")) && setup_btn->isVisible();
    }, 5000), "welcome setupFirstBackupButton not visible");
    CHECK(17132, click_ui_item(w, setup_btn, "Set Up First Backup"), "click setupFirstBackupButton");

    CHECK(17133, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (wizard = lookup<QObject>(w, "newBackupWizard")) != nullptr;
    }, 5000), "newBackupWizard did not open");
    QQuickItem* step_label = lookup(w, "wizBackupStepLabel");
    CHECK(17134, step_label && step_label->property("text").toString().contains(m3::loc(lang, "Source", "Quelle")),
        "AC-M6-01-12(f): step 1 label names Source");

    if (expect_other_repo) {
        QQuickItem* warn = nullptr;
        CHECK(17135, wait_until([&] {
            finish_incubation(w);
            warn = lookup(w, "wizOtherRepoWarningBanner");
            return warn && warn->isVisible();
        }, 5000), "AC-M6-01-16(b): other repo warning visible");
        QObject* exclude_action = lookup<QObject>(w, "wizExcludeOtherRepoAction");
        CHECK(17136, exclude_action && QMetaObject::invokeMethod(exclude_action, "trigger"),
            "AC-M6-01-16(b): trigger one-click exclude");
        CHECK(17137, wait_until([&] { return !warn->isVisible(); }, 3000),
            "AC-M6-01-16(b): other repo warning dismissed after exclude");
    }

    QQuickItem* next = lookup(w, "wizBackupNextButton");
    CHECK(17138, next && click_ui_item(w, next, "Step 1 Next"), "advance to step 2");
    QQuickItem* folder_card = nullptr;
    CHECK(17139, wait_until([&] {
        finish_incubation(w);
        folder_card = lookup(w, "wizBackupDestTypeCard_folder");
        return folder_card && folder_card->isVisible();
    }, 5000), "folder card visible");
    CHECK(17140, step_label->property("text").toString().contains(m3::loc(lang, "Destination Type", "Ziel-Typ")),
        "AC-M6-01-12(f): step 2 label names Destination Type");
    m4::scroll_into_view(folder_card);
    settle(w);
    CHECK(17141, click_ui_item(w, folder_card, "folder card"), "select folder card");
    CHECK(17142, click_ui_item(w, next, "Step 2 Next"), "advance to step 3");

    CHECK(17143, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("dest_details");
    }, 3000), "step 3 dest_details");
    QQuickItem* mode_combo = lookup(w, "wizBackupDestSetupModeCombo");
    CHECK(17144, mode_combo && (mode_combo->isVisible() == expert_mode),
        "AC-M6-01-12(d): setupModeCombo visibility matches expert_mode");
    QQuickItem* name_field = lookup(w, "wizBackupDestNameField");
    QQuickItem* loc_field = lookup(w, "wizBackupDestLocationField");
    wait_until([&] { return name_field && name_field->hasActiveFocus(); }, 1000);
    m4::scroll_into_view(loc_field);
    settle(w);
    CHECK(17145, enter_text_field(w, loc_field, folder, "Dest Location"), "enter Dest Location");
    const QString expected_prefill = QFileInfo(folder).fileName();
    CHECK_EQ(17146, name_field->property("text").toString(), expected_prefill,
        "AC-M6-01-12(e): Name prefilled from folder basename");
    CHECK(17147, next->isEnabled() && click_ui_item(w, next, "Step 3 Next"), "AC-M6-01-12(a): Next runs test");
    CHECK(17148, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("dest_security");
    }, 10000), "AC-M6-01-12(a): Next advanced to step 4 after connection test");
    QObject* backend = lookup<QObject>(w, "appBackend");
    if (!expert_mode) {
        CHECK(17149, backend && backend->property("connection_test_message").toString().contains(
                m3::loc(lang, "No backup here yet – Kestic will create a new one.",
                    "Hier liegt noch kein Backup – Kestic legt ein neues an.")),
            "AC-M6-01-12(c): auto-mode sentence for empty repo");
    }

    QQuickItem* pw_warn = lookup(w, "wizBackupDestPasswordWarningLabel");
    CHECK(17150, pw_warn && pw_warn->isVisible()
        && pw_warn->property("text").toString().contains(
            m3::loc(lang, "Without this password the backups cannot be opened again – not even by Kestic.",
                "Ohne dieses Passwort lassen sich die Backups nicht mehr öffnen – auch nicht von Kestic.")),
        "AC-M6-01-13(c): password warning sentence visible");
    QQuickItem* pw_field = lookup(w, "wizBackupDestPasswordField");
    QQuickItem* pw_confirm = lookup(w, "wizBackupDestPasswordConfirmField");
    QQuickItem* stored = lookup(w, "wizBackupDestStoredCheck");
    wait_until([&] { return pw_field && pw_field->hasActiveFocus(); }, 1000);
    CHECK(17151, enter_text_field(w, pw_field, password, "Backup Password"), "enter Backup Password");
    CHECK(17152, enter_text_field(w, pw_confirm, password, "Repeat Password"), "enter Repeat Password");
    m4::scroll_into_view(stored);
    settle(w);
    CHECK(17153, click_ui_item(w, stored, "Stored Check"), "confirm kit stored");
    CHECK(17154, click_ui_item(w, next, "Step 4 Next"), "advance to step 5");
    return 0;
}

int s01_ux_summary_excludes_dialog(
    QQuickWindow* w,
    QObject* wizard,
    const QString& lang,
    const QString& out_path,
    bool expert_mode,
    bool& finished_early
) {
    finished_early = false;
    CHECK(17155, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("summary");
    }, 3000), "step 5 summary");
    QQuickItem* excl_label = lookup(w, "wizSummaryExcludesLabel");
    CHECK(17156, excl_label && excl_label->isVisible()
        && excl_label->property("text").toString().contains(
            m3::loc(lang, "Downloads · Trash · Cache", "Downloads · Papierkorb · Zwischenspeicher")),
        "AC-M6-01-14(a): summary excludes line");
    QQuickItem* raw_excl = lookup(w, "wizBackupExcludesArea");
    CHECK(17157, raw_excl && (raw_excl->isVisible() == expert_mode),
        "AC-M6-01-14(c): raw excludes text visibility matches expert_mode");

    QQuickItem* change_excl = lookup(w, "wizSummaryExcludesChangeButton");
    CHECK(171581, change_excl != nullptr, "AC-M6-01-14(b): Change button present");
    m4::scroll_into_view(change_excl);
    settle(w);
    CHECK(17158, click_ui_item(w, change_excl, "Change Excludes"), "AC-M6-01-14(b): click Change");
    QObject* excl_dlg = nullptr;
    CHECK(17159, wait_until([&] {
        finish_incubation(w);
        excl_dlg = lookup<QObject>(w, "wizExcludeFoldersDialog");
        return excl_dlg && excl_dlg->property("opened").toBool();
    }, 3000), "AC-M6-01-14(b): folder list dialog opened");
    QObject* list = lookup<QObject>(w, "wizExcludeFoldersList");
    const int count_before = list ? list->property("count").toInt() : 0;
    CHECK(171591, count_before >= 2, "AC-M6-01-14(b): default excluded folders listed");
    list->setProperty("currentIndex", 1);
    QQuickItem* rm_btn = lookup(w, "wizExcludeRemoveSelectedButton");
    CHECK(171592, rm_btn && click_ui_item(w, rm_btn, "Remove excluded folder"), "AC-M6-01-14(b): remove folder");
    CHECK(171593, wait_until([&] { return list->property("count").toInt() == count_before - 1; }, 3000),
        "AC-M6-01-14(b): list updates when folder removed");
    QQuickWindow* picker_win = qobject_cast<QQuickWindow*>(lookup<QObject>(w, "wizExcludeFolderPickerDialog"));
    QObject* picker_dlg = picker_win;
    CHECK(171594, picker_win != nullptr, "AC-M6-01-14(b): wizExcludeFolderPickerDialog present");
    QMetaObject::invokeMethod(wizard, "addExcludedFolderUrl",
        Q_ARG(QVariant, QStringLiteral("file:///tmp/extra-dir")));
    CHECK(171595, wait_until([&] { return list->property("count").toInt() == count_before; }, 3000),
        "AC-M6-01-14(b): list updates when local folder added");
    CHECK(171596, excl_label->property("text").toString().contains(QLatin1String("extra-dir")),
        "AC-M6-01-14(b): summary label shows added folder basename");
    QMetaObject::invokeMethod(wizard, "addExcludedFolderUrl",
        Q_ARG(QVariant, QStringLiteral("smb://host/share")));
    CHECK(171597, list->property("count").toInt() == count_before,
        "AC-M6-01-14(b): non-local URL rejected");
    QQuickItem* wiz_add_btn = lookup(w, "wizExcludeAddFolderButton");
    if (qEnvironmentVariable("KESTIC_SMOKE_WIZ_PICKER") == QLatin1String("1")) {
        CHECK(54951, wiz_add_btn != nullptr, "AC-M8-549-4: wizExcludeAddFolderButton present");
        CHECK(54952, click_ui_item(w, wiz_add_btn, "Open exclude folder picker"),
            "AC-M8-549-4: click wizExcludeAddFolderButton");
        CHECK(54953, wait_until([&] {
            return picker_win->isVisible() && !picker_dlg->property("loading").toBool();
        }, 3000), "AC-M8-549-4: wizExcludeFolderPickerDialog opens and loads");
        picker_win->requestActivate();
        wait_until([&] { return picker_win->isActive(); }, 1000);
        tab_to(picker_win, [&] {
            return picker_win->activeFocusItem()
                && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
        });
        send_key(picker_win, Qt::Key_Down);
        QQuickItem* picker_list = lookup(picker_win, "excludePickerFolderList");
        CHECK(54954, wait_until([&] { return picker_list && picker_list->property("currentIndex").toInt() == 1; }, 1000),
            "AC-M8-549-4: Down selects Projects folder row");
        send_key(picker_win, Qt::Key_Return);
        CHECK(54955, wait_until([&] {
            return !picker_dlg->property("loading").toBool()
                && picker_dlg->property("breadcrumbs").toList().size() == 2;
        }, 2000), "AC-M8-549-4: subfolder loads in wizard picker via Return");
        tab_to(picker_win, [&] {
            return picker_win->activeFocusItem()
                && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
        });
        CHECK(54956, lookup(picker_win, "excludePickerRow_0") != nullptr, "AC-M8-549-4: subfolder row present in wizard picker");
        send_key(picker_win, Qt::Key_Space);
        CHECK(54957, wait_until([&] { return picker_dlg->property("selectedCount").toInt() == 1; }, 1000),
            "AC-M8-549-4: Space increments selectedCount to 1");
        send_key(picker_win, Qt::Key_Backspace);
        CHECK(54958, wait_until([&] {
            return !picker_dlg->property("loading").toBool()
                && picker_dlg->property("breadcrumbs").toList().size() == 1;
        }, 2000), "AC-M8-549-4: Backspace returns to root");
        QQuickItem* confirm_btn = lookup(picker_win, "excludePickerConfirmAction");
        CHECK(54959, confirm_btn && confirm_btn->isEnabled(), "AC-M8-549-4: excludePickerConfirmAction enabled");
        tab_to(picker_win, [&] { return picker_win->activeFocusItem() == confirm_btn; });
        send_key(picker_win, Qt::Key_Space);
        CHECK(54961, wait_until([&] { return !picker_win->isVisible(); }, 3000),
            "AC-M8-549-4: wizExcludeFolderPickerDialog closes");
        CHECK(54962, wait_until([&] { return list->property("count").toInt() == count_before + 1; }, 2000),
            "AC-M8-549-4: wizard exclude list includes selected subfolder");
        CHECK(54963, wait_until([&] { return w->activeFocusItem() == wiz_add_btn; }, 1000),
            "AC-M8-549-4(c): focus returns to wizExcludeAddFolderButton");
        settle(w);
        if (!out_path.isEmpty()) {
            CHECK(54964, save_screenshot(w, out_path), "wizard exclude picker screenshot");
        }
        finished_early = true;
        return 0;
    }
    CHECK(54911, wiz_add_btn && click_ui_item(w, wiz_add_btn, "Add exclude folder"),
        "Issue #549: click wizExcludeAddFolderButton");
    CHECK(54912, wait_until([&] {
        return picker_win->isVisible() && !picker_dlg->property("loading").toBool();
    }, 3000), "Issue #549: wizExcludeFolderPickerDialog opens and loads");
    picker_win->requestActivate();
    wait_until([&] { return picker_win->isActive(); }, 1000);
    send_key(picker_win, Qt::Key_Escape);
    CHECK(54915, wait_until([&] { return !picker_win->isVisible(); }, 3000), "wizExcludeFolderPickerDialog closes on Esc");
    CHECK(54919, excl_dlg->property("opened").toBool(),
        "AC-M8-549-4(c): Esc on wizExcludeFolderPickerDialog keeps wizExcludeFoldersDialog open");
    QMetaObject::invokeMethod(wizard, "addExcludedFolderUrl",
        Q_ARG(QVariant, QStringLiteral("file://") + wizard->property("sourcePath").toString() + QStringLiteral("/.cache")));
    CHECK(54916, list->property("count").toInt() == count_before,
        "Issue #549: addExcludedFolderUrl normalizes and deduplicates $HOME/.cache");
    const QStringList multi_folders{QStringLiteral("/tmp/extra-multi-1"), QStringLiteral("/tmp/extra-multi-2"), QStringLiteral("/tmp/extra-multi-1")};
    QMetaObject::invokeMethod(wizard, "addExcludedFolders", Q_ARG(QVariant, multi_folders));
    CHECK(54917, wait_until([&] { return list->property("count").toInt() == count_before + 2; }, 3000),
        "Issue #549: addExcludedFolders adds multiple folders with deduplication");
    QMetaObject::invokeMethod(wizard, "removeExcludedFolder", Q_ARG(QVariant, count_before + 1));
    QMetaObject::invokeMethod(wizard, "removeExcludedFolder", Q_ARG(QVariant, count_before));
    CHECK(54918, wait_until([&] { return list->property("count").toInt() == count_before; }, 3000),
        "Issue #549: clean up extra multi-selected folders");
    CHECK(17160, QMetaObject::invokeMethod(excl_dlg, "close"), "close folder list dialog");
    CHECK(171600, wait_until([&] { return !excl_dlg->property("visible").toBool(); }, 3000),
        "folder list dialog finishes closing");
    CHECK(171601, !excl_label->property("text").toString().contains(QLatin1String("Downloads")),
        "AC-M6-01-14(b): summary excludes label updated after removal");
    return 0;
}

int s01_ux_submit_and_closing(QQuickWindow* w, QObject* wizard, const QString& lang, const QString& out_path) {
    QQuickItem* start_now = lookup(w, "wizBackupStartNowButton");
    QQuickItem* save_later = lookup(w, "wizBackupSaveLaterButton");
    QQuickItem* show_cmd_btn = lookup(w, "wizBackupShowCommandButton");
    QQuickItem* backup_name_field = lookup(w, "wizBackupNameField");
    QQuickItem* excl_change = lookup(w, "wizSummaryExcludesChangeButton");
    QQuickItem* submitting_row = lookup(w, "wizBackupSubmittingRow");
    QQuickItem* submitting_indicator = lookup(w, "wizBackupSubmittingIndicator");
    QQuickItem* submitting_label = lookup(w, "wizBackupSubmittingLabel");
    CHECK(171602, submitting_row && !submitting_row->isVisible(),
        "NewBackupWizard summary: busy row hidden when idle");
    CHECK(171603, submitting_indicator && !submitting_indicator->property("running").toBool(),
        "NewBackupWizard summary: busy indicator not running when idle");
    CHECK(171604, show_cmd_btn && show_cmd_btn->isEnabled(),
        "NewBackupWizard summary: Show Command enabled when idle");

    wizard->setProperty("submittingStartImmediately", false);
    wizard->setProperty("submitting", true);
    m4::scroll_into_view(submitting_row);
    CHECK(171605, wait_until([&] {
        return submitting_row->isVisible()
            && submitting_indicator->isVisible()
            && submitting_indicator->property("running").toBool()
            && !show_cmd_btn->isEnabled()
            && !start_now->isEnabled()
            && save_later && !save_later->isEnabled()
            && backup_name_field && !backup_name_field->isEnabled()
            && excl_change && !excl_change->isEnabled();
    }, 3000), "NewBackupWizard summary: busy indicator visible and controls disabled while submitting");
    const QString save_later_text = m3::loc(lang,
        "Creating destination and saving backup\u2026",
        "Ziel wird angelegt und Backup wird gespeichert\u2026");
    CHECK_EQ(171606, submitting_label ? submitting_label->property("text").toString() : QString(),
        save_later_text, "NewBackupWizard summary: submitting status text for Save, Back Up Later");
    CHECK_EQ(171607, m3::accessible_name(submitting_indicator), save_later_text,
        "NewBackupWizard summary: BusyIndicator Accessible.name matches status text");
    m4::scroll_into_view(submitting_row);
    settle(w);
    CHECK(171608, save_screenshot(w, m4::screenshot_variant(out_path, "-submitting")),
        "submitting busy indicator screenshot");

    wizard->setProperty("kitActivationDone", true);
    CHECK_EQ(1716081, submitting_label ? submitting_label->property("text").toString() : QString(),
        m3::loc(lang, "Saving backup\u2026", "Backup wird gespeichert\u2026"),
        "NewBackupWizard summary: post-kit status text for Save, Back Up Later");
    wizard->setProperty("submittingStartImmediately", true);
    CHECK_EQ(1716082, submitting_label ? submitting_label->property("text").toString() : QString(),
        m3::loc(lang, "Saving and starting backup\u2026", "Backup wird gespeichert und gestartet\u2026"),
        "NewBackupWizard summary: post-kit status text for Back Up Now");
    wizard->setProperty("kitActivationDone", false);

    wizard->setProperty("saveErrorText", QStringLiteral("Simulated error"));
    wizard->setProperty("submitting", false);
    CHECK(171609, wait_until([&] {
        return !submitting_row->isVisible()
            && !submitting_indicator->property("running").toBool()
            && show_cmd_btn->isEnabled()
            && backup_name_field->isEnabled()
            && excl_change->isEnabled();
    }, 3000), "NewBackupWizard summary: busy indicator hides and controls re-enable on error");
    wizard->setProperty("saveErrorText", QString());

    CHECK(17161, start_now && start_now->isEnabled() && click_ui_item(w, start_now, "Back Up Now"),
        "AC-M6-01-17: click Back Up Now");
    CHECK(171611, wait_until([&] {
        return submitting_row->isVisible()
            && submitting_indicator->isVisible()
            && submitting_indicator->property("running").toBool()
            && !show_cmd_btn->isEnabled();
    }, 3000), "NewBackupWizard summary: busy indicator visible while Back Up Now submits");
    const QString start_now_text = m3::loc(lang,
        "Creating destination and starting backup\u2026",
        "Ziel wird angelegt und Backup wird gestartet\u2026");
    CHECK_EQ(171612, submitting_label ? submitting_label->property("text").toString() : QString(),
        start_now_text, "NewBackupWizard summary: submitting status text for Back Up Now");
    QQuickItem* closing_screen = nullptr;
    CHECK(17162, wait_until([&] {
        finish_incubation(w);
        closing_screen = lookup(w, "wizClosingRunningScreen");
        return closing_screen && closing_screen->isVisible();
    }, 30000), "AC-M6-01-17(a): closing screen First backup is running visible");
    CHECK(171620, !submitting_row->isVisible() && !submitting_indicator->property("running").toBool(),
        "NewBackupWizard summary: busy indicator hidden after transition to closing screen");
    QQuickItem* closing_heading = lookup(w, "wizClosingRunningHeading");
    CHECK_EQ(171621, closing_heading ? closing_heading->property("text").toString() : QString(),
        m3::loc(lang, "First Backup Is Running", "Erstes Backup läuft"),
        "AC-M6-01-17(a): closing heading text");
    QQuickItem* next_label = lookup(w, "wizClosingNextBackupLabel");
    CHECK(17163, next_label && next_label->isVisible()
        && next_label->property("text").toString().contains(m3::loc(lang, "today 12:00", "heute 12:00")),
        "AC-M6-01-17(a): relative next scheduled run shown");
    settle(w);
    CHECK(17164, save_screenshot(w, m4::screenshot_variant(out_path, "-closing")), "closing screen screenshot");
    QQuickItem* close_btn = lookup(w, "wizBackupCloseButton");
    CHECK(17165, close_btn && click_ui_item(w, close_btn, "Go to Overview"), "AC-M6-01-17(b): click Go to Overview");
    CHECK(17166, wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 5000),
        "AC-M6-01-17(b): wizard closed to overview");
    CHECK(17167, w->property("activeTab").toInt() == 0, "AC-M6-01-17(b): Overview tab active");
    settle(w);
    CHECK(17168, save_screenshot(w, out_path), "ux refinements overview screenshot");
    return 0;
}

int s01_ux_refinements_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString folder = qEnvironmentVariable("KESTIC_SMOKE_FOLDER");
    const QString password = qEnvironmentVariable("KESTIC_SMOKE_NEW_PASSWORD");
    const bool expect_other_repo = qEnvironmentVariable("KESTIC_SMOKE_OTHER_REPO") == QLatin1String("1");
    const bool expert_mode = qEnvironmentVariable("KESTIC_SMOKE_EXPERT") == QLatin1String("1");
    CHECK(17130, !folder.isEmpty() && !password.isEmpty(), "KESTIC_SMOKE_* not set");

    QObject* wizard = nullptr;
    CHECK_RC(s01_ux_wizard_steps_1_to_4(w, lang, folder, password, expect_other_repo, expert_mode, wizard));
    bool finished_early = false;
    CHECK_RC(s01_ux_summary_excludes_dialog(w, wizard, lang, out_path, expert_mode, finished_early));
    if (finished_early) {
        return 0;
    }
    return s01_ux_submit_and_closing(w, wizard, lang, out_path);
}

int s01_source_other_repo_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    Q_UNUSED(lang);
    QQuickItem* setup_btn = nullptr;
    CHECK(17170, wait_until([&] {
        finish_incubation(w);
        return (setup_btn = lookup(w, "setupFirstBackupButton")) && setup_btn->isVisible();
    }, 5000), "welcome setupFirstBackupButton not visible");
    CHECK(17171, click_ui_item(w, setup_btn, "Set Up First Backup"), "open NewBackupWizard");

    QObject* wizard = nullptr;
    CHECK(17172, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (wizard = lookup<QObject>(w, "newBackupWizard")) != nullptr;
    }, 5000), "newBackupWizard opened");
    QQuickItem* warn = nullptr;
    CHECK(17173, wait_until([&] {
        finish_incubation(w);
        warn = lookup(w, "wizOtherRepoWarningBanner");
        return warn && warn->isVisible();
    }, 5000), "AC-M6-01-16(b): other repo warning visible");
    CHECK(17174, warn->property("text").toString().contains(QLatin1String("OtherRepo")),
        "AC-M6-01-16(a,b): warns only for OtherRepo, not OwnRepo");
    settle(w);
    CHECK(17175, save_screenshot(w, out_path), "source other-repo warning screenshot");
    QObject* exclude_action = lookup<QObject>(w, "wizExcludeOtherRepoAction");
    CHECK(17176, exclude_action && QMetaObject::invokeMethod(exclude_action, "trigger"),
        "AC-M6-01-16(b): trigger one-click exclude");
    CHECK(17177, wait_until([&] { return !warn->isVisible(); }, 3000),
        "AC-M6-01-16(b): other repo warning dismissed after exclude");
    return 0;
}

int s01_connect_missing_repo_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString folder = qEnvironmentVariable("KESTIC_SMOKE_FOLDER");
    const QString password = qEnvironmentVariable("KESTIC_SMOKE_NEW_PASSWORD");
    CHECK(17180, !folder.isEmpty() && !password.isEmpty(), "KESTIC_SMOKE_* not set");

    QQuickItem* connect_btn = nullptr;
    CHECK(17181, wait_until([&] {
        finish_incubation(w);
        return (connect_btn = lookup(w, "connectExistingButton")) && connect_btn->isVisible() && connect_btn->isEnabled();
    }, 5000), "connectExistingButton visible");
    CHECK(17182, click_ui_item(w, connect_btn, "Connect Existing Backup"), "open AddDestinationWizard in connect mode");

    QObject* wizard = nullptr;
    CHECK(17183, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (wizard = lookup<QObject>(w, "addDestinationWizard")) != nullptr;
    }, 5000), "addDestinationWizard opened");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    QQuickItem* folder_card = lookup(w, "wizDestTypeCard_folder");
    CHECK(17184, folder_card && next, "step 1 controls present");
    m4::scroll_into_view(folder_card);
    settle(w);
    CHECK(17185, click_ui_item(w, folder_card, "folder card"), "select folder card");
    CHECK(17186, click_ui_item(w, next, "Step 1 Next"), "advance to step 2");

    QQuickItem* name_field = nullptr;
    QQuickItem* loc_field = nullptr;
    QQuickItem* pw_field = nullptr;
    CHECK(17187, wait_until([&] {
        finish_incubation(w);
        name_field = lookup(w, "wizDestNameField");
        loc_field = lookup(w, "wizDestLocationField");
        pw_field = lookup(w, "wizDestRepoPasswordField");
        return wizard->property("step").toInt() == 2 && name_field && loc_field && pw_field && pw_field->isVisible();
    }, 3000), "step 2 details in connect mode");
    wait_until([&] { return name_field->hasActiveFocus(); }, 1000);
    m4::scroll_into_view(loc_field);
    settle(w);
    CHECK(17188, enter_text_field(w, loc_field, folder, "Dest Location"), "enter empty folder");
    m4::scroll_into_view(pw_field);
    settle(w);
    CHECK(17189, enter_text_field(w, pw_field, password, "Backup Password"), "enter password");
    CHECK(17190, next->isEnabled() && click_ui_item(w, next, "Step 2 Next"), "AC-M6-01-12(d): click Next to test");
    QQuickItem* feedback = lookup(w, "wizDestFeedbackBanner");
    CHECK(17191, wait_until([&] {
        return feedback && feedback->isVisible()
            && feedback->property("plainText").toString().contains(m3::loc(lang, "No backup here.", "Hier liegt kein Backup."));
    }, 10000), "AC-M6-01-12(d): feedback says No backup here.");
    CHECK(17192, wizard->property("step").toInt() == 2 && !next->isEnabled(),
        "AC-M6-01-12(d): Next stays disabled after missing-repo failure");
    settle(w);
    CHECK(17193, save_screenshot(w, out_path), "connect missing repo screenshot");
    return 0;
}

} // namespace

int onboarding_scene_checks(QQuickWindow* w, const QString& scene, const QString& lang, const QString& out_path) {
    static const NamedScenario<int (*)(QQuickWindow*, const QString&, const QString&)> kScenarios[] = {
        { "m6-kit-s01-onboarding", s01_onboarding_checks },
        { "m6-kit-s01-cancel", s01_cancel_checks },
        { "m6-kit-s01-restic-outdated", s01_restic_outdated_checks },
        { "m6-kit-s01-ux-refinements", s01_ux_refinements_checks },
        { "m6-kit-s01-source-other-repo", s01_source_other_repo_checks },
        { "m6-kit-s01-connect-missing", s01_connect_missing_repo_checks },
    };
    if (auto* fn = find_scenario(kScenarios, scene)) {
        return fn(w, lang, out_path);
    }
    return -1;
}

} // namespace kestic::smoke
