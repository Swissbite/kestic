// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_m6.h"
#include <QColor>
#include <QElapsedTimer>
#include <functional>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QPointer>
#include <QQmlContext>
#include <QQmlExpression>
#include <QLocale>
#include <QIcon>
#include <QSettings>
#include <QStandardPaths>

namespace kestic::smoke {

namespace {

// What the scripted main-window scenarios below work on.
struct Scene {
    QQuickWindow* window;
    QObject* backend;
    QQuickItem* top_nav;
    std::shared_ptr<QStringList> warnings;
    QString out_path;
};

// Walks through the empty app: Destinations -> Add Destination wizard -> Overview -> Set Up
// First Backup wizard (integrated destination flow) -> Backups -> History.
void scene_destinations_empty(const Scene& s) {
    SMOKE_CLICK("M1", 36, s.window, visible_button(s.top_nav, "Ziele|Destinations"), "Ziele tab");
    run_steps(s.window, {
        {250, [s] {
            QQuickWindow* w = s.window;
            SMOKE_CHECK("M1", 12000, has_visible_text(w->contentItem(), QString::fromUtf8("Noch keine Ziele")),
                "DestinationsPage empty PlaceholderMessage not visible");
            QQuickItem* add_btn = visible_button(w->contentItem(), "Ziel hinzufügen|Add Destination");
            SMOKE_CHECK("M1", 12001, add_btn, "visible Add Destination button not found");
            SMOKE_CHECK("M1", 10, save_screenshot(w, s.out_path), "could not save the screenshot");
            SMOKE_CLICK("M1", 37, w, add_btn, "Placeholder Add Destination");
        }},
        {350, [s] {
            QQuickWindow* w = s.window;
            QQuickItem* wiz = child_item(w, "addDestinationWizard");
            SMOKE_CHECK5("M1", 12002, wiz, wiz->isVisible(), w->property("inWizardLayer").toBool(), !s.top_nav->isVisible(),
                wiz->width() >= w->width() - 20, "AddDestinationWizard must open full-width without tab bar");
            SMOKE_CLICK("M1", 12003, w, visible_button(wiz, "Abbrechen|Cancel"), "Cancel AddDestinationWizard");
        }},
        {350, [s] { SMOKE_CLICK("M1", 38, s.window, visible_button(s.top_nav, "Übersicht|Overview"), "Overview tab"); }},
        {250, [s] { SMOKE_CLICK("M1", 12004, s.window, child_item(s.window, "setupFirstBackupButton"), "Set Up First Backup"); }},
        {350, [s] {
            QQuickWindow* w = s.window;
            QQuickItem* nbw = child_item(w, "newBackupWizard");
            SMOKE_CHECK5("M1", 39, nbw, w->property("inWizardLayer").toBool(), !s.top_nav->isVisible(),
                nbw->property("integratedDestFlow").toBool(), nbw->width() >= w->width() - 20,
                "Setup First Backup must open full-width with integrated destination flow");
            SMOKE_CLICK("M1", 12005, w, child_item(w, "wizBackupNextButton"), "First Backup Step 1 Next");
        }},
        {80, [s] {
            QQuickWindow* w = s.window;
            QQuickItem* nbw = child_item(w, "newBackupWizard");
            SMOKE_CHECK2("M1", 40, !child_item(w, "addDestinationWizard"), nbw->property("currentStage").toString() == QLatin1String("dest_type"),
                "expected inline dest_type stage without nested AddDestinationWizard");
            SMOKE_CLICK("M1", 12006, w, child_item(w, "wizBackupNextButton"), "First Backup Step 2 Next");
        }},
        {80, [s] {
            QQuickWindow* w = s.window;
            QQuickItem* nbw = child_item(w, "newBackupWizard");
            QQuickItem* dest_name_field = child_item(w, "wizBackupDestNameField");
            SMOKE_CHECK3("M1", 12007, nbw->property("currentStage").toString() == QLatin1String("dest_details"), dest_name_field,
                dest_name_field->isVisible(), "expected inline dest_details stage in First Backup wizard");
            SMOKE_CLICK("M1", 12008, w, visible_button(nbw, "Abbrechen|Cancel"), "Cancel First Backup Wizard");
        }},
        {350, [s] { SMOKE_CLICK("M1", 41, s.window, visible_button(s.top_nav, "Backups"), "Backups tab"); }},
        {250, [s] {
            SMOKE_CHECK("M1", 12009, has_visible_text(s.window->contentItem(), QString::fromUtf8("Noch keine Backups angelegt")),
                "BackupsPage empty PlaceholderMessage not visible");
            SMOKE_CLICK("M1", 42, s.window, visible_button(s.top_nav, "Verlauf|History"), "History tab");
        }},
        {250, [s] {
            SMOKE_CHECK("M1", 12010, has_visible_text(s.window->contentItem(), QString::fromUtf8("Noch keine Läufe")),
                "HistoryPage empty PlaceholderMessage not visible");
            smoke_finish("M1", s.warnings.get());
        }},
    });
}

// Adds a local destination with the wizard, a backup to it, runs the backup with real restic.
void scene_e2e_wizard_backup(const Scene& s) {
    const QString repo_dir = qEnvironmentVariable("KESTIC_SMOKE_REPO_DIR");
    const QString src_dir = qEnvironmentVariable("KESTIC_SMOKE_SRC_DIR");
    SMOKE_CHECK("E2E", 50, !repo_dir.isEmpty(), "KESTIC_SMOKE_REPO_DIR not set");
    SMOKE_CHECK("E2E", 12011, !src_dir.isEmpty(), "KESTIC_SMOKE_SRC_DIR not set");
    const QString repo_password = qEnvironmentVariable("KESTIC_SMOKE_REPO_PASSWORD");
    SMOKE_CHECK("E2E", 12012, !repo_password.isEmpty(), "KESTIC_SMOKE_REPO_PASSWORD not set");
    SMOKE_CLICK("E2E", 51, s.window, visible_button(s.top_nav, "Destinations"), "E2E Destinations tab");
    run_steps(s.window, {
        {250, [s] { SMOKE_CLICK("E2E", 52, s.window, visible_button(s.window->contentItem(), "Add Destination"), "E2E Add Destination"); }},
        {350, [s] { SMOKE_CLICK("E2E", 53, s.window, child_item(s.window, "wizDestNextButton"), "E2E Dest Step 1 Next"); }},
        {80, [s, repo_dir] {
            QQuickWindow* w = s.window;
            QQuickItem* next_btn = child_item(w, "wizDestNextButton");
            SMOKE_ENTER_TEXT("E2E", 54, w, child_item(w, "wizDestNameField"), QStringLiteral("E2E Local Repo"), "Dest Name");
            SMOKE_ENTER_TEXT("E2E", 12244, w, child_item(w, "wizDestLocationField"), repo_dir, "Dest Location");
            SMOKE_CHECK("E2E", 55, next_btn->isEnabled(), "Next must be enabled once details are valid");
            SMOKE_CLICK("E2E", 56, w, child_item(w, "wizDestTestButton"), "E2E Test Connection");
            SMOKE_CHECK("E2E", 57, wait_for_connection_test(w, QStringLiteral("wizDest")), "the connection test never answered");
            SMOKE_CHECK("E2E", 12013, next_btn->isEnabled(), "Test Connection did not enable Next");
            SMOKE_CLICK("E2E", 12014, w, next_btn, "E2E Dest Step 2 Next");
        }},
        {80, [s, repo_password] {
            QQuickWindow* w = s.window;
            SMOKE_ENTER_TEXT("E2E", 58, w, child_item(w, "wizDestPasswordField"), repo_password, "Repo Password");
            SMOKE_ENTER_TEXT("E2E", 12245, w, child_item(w, "wizDestPasswordConfirmField"), repo_password, "Repeat Password");
            SMOKE_CLICK("E2E", 59, w, child_item(w, "wizDestNextButton"), "E2E Dest Step 3 Next");
        }},
        {80, [s] {
            QQuickWindow* w = s.window;
            // The last step shows the recovery kit; saving needs the confirmation that it is stored.
            SMOKE_CHECK("E2E", 16100, wait_until([w] {
                QQuickItem* stored = child_item(w, "wizDestStoredCheck");
                return stored && stored->isVisible();
            }, 15000), "the kit step of AddDestinationWizard did not open");
            SMOKE_CLICK("E2E", 16101, w, child_item(w, "wizDestStoredCheck"), "E2E Kit stored");
            SMOKE_CLICK("E2E", 16102, w, child_item(w, "wizDestNextButton"), "E2E Save Destination");
        }},
        {400, [s] {
            QQuickWindow* w = s.window;
            // The wizard closes once the daemon has created the repository.
            wait_until([w] { return !child_object(w, "addDestinationWizard"); }, 30000);
            SMOKE_CHECK("E2E", 60, !child_object(w, "addDestinationWizard"), "AddDestinationWizard did not close after Save Destination");
            auto* dm = model_named(w, "destinationsModel");
            SMOKE_CHECK("E2E", 61, dm, "destinationsModel missing");
            SMOKE_CHECK("E2E", 12015, dm->rowCount() == 1, "destinationsModel must hold exactly one destination");
            SMOKE_CHECK("E2E", 12016, role_value(dm, 0, "name").toString() == QLatin1String("E2E Local Repo"),
                "destinationsModel does not contain E2E Local Repo");
            SMOKE_CLICK("E2E", 62, w, visible_button(s.top_nav, "Backups"), "E2E Backups tab");
        }},
        {250, [s] { SMOKE_CLICK("E2E", 63, s.window, visible_button(s.window->contentItem(), "New Backup"), "E2E New Backup"); }},
        {350, [s, src_dir] {
            QQuickWindow* w = s.window;
            SMOKE_ENTER_TEXT("E2E", 64, w, child_item(w, "wizBackupSourceField"), src_dir, "Backup Source");
            SMOKE_CLICK("E2E", 12246, w, child_item(w, "wizBackupNextButton"), "E2E Backup Step 1 Next");
        }},
        {80, [s] {
            QQuickWindow* w = s.window;
            QQuickItem* nbw = child_item(w, "newBackupWizard");
            SMOKE_CHECK2("E2E", 65, nbw, has_visible_text(nbw, QStringLiteral("E2E Local Repo")), "E2E Local Repo not listed in NewBackupWizard");
            SMOKE_CLICK("E2E", 66, w, child_item(w, "wizBackupNextButton"), "E2E Backup Step 2 Next");
        }},
        {80, [s] {
            QQuickWindow* w = s.window;
            SMOKE_CLICK("E2E", 67, w, child_item(w, "wizBackupStartNowButton"), "E2E Back Up Now");
            poll_backup_run(w, "E2E", 68, 71, [s] {
                run_steps(s.window, {
                    {0, [s] { SMOKE_CLICK("E2E", 69, s.window, visible_button(s.top_nav, "Overview"), "E2E Overview tab"); }},
                    {250, [s] {
                        QQuickItem* ov = child_item(s.window, "overviewContent");
                        SMOKE_CHECK_VISIBLE("E2E", 70, ov, "overviewContent not visible after backup");
                        smoke_finish("E2E", s.warnings.get(), s.window, s.out_path);
                    }},
                });
            });
        }},
    });
}

// The first-backup wizard of the empty app with its integrated destination flow, then a real
// restic run.
void scene_e2e_first_backup(const Scene& s) {
    const QString repo_dir = qEnvironmentVariable("KESTIC_SMOKE_REPO_DIR");
    const QString src_dir = qEnvironmentVariable("KESTIC_SMOKE_SRC_DIR");
    SMOKE_CHECK("E2E first-backup", 80, !repo_dir.isEmpty(), "KESTIC_SMOKE_REPO_DIR not set");
    SMOKE_CHECK("E2E first-backup", 12017, !src_dir.isEmpty(), "KESTIC_SMOKE_SRC_DIR not set");
    const QString repo_password = qEnvironmentVariable("KESTIC_SMOKE_REPO_PASSWORD");
    SMOKE_CHECK("E2E first-backup", 12018, !repo_password.isEmpty(), "KESTIC_SMOKE_REPO_PASSWORD not set");
    SMOKE_CLICK("E2E first-backup", 81, s.window, child_item(s.window, "setupFirstBackupButton"), "E2E First Backup Welcome Button");
    run_steps(s.window, {
        {350, [s, src_dir] {
            QQuickWindow* w = s.window;
            QQuickItem* nbw = child_item(w, "newBackupWizard");
            SMOKE_CHECK2("E2E first-backup", 82, nbw, nbw->property("integratedDestFlow").toBool(), "wizard must use the integrated destination flow");
            SMOKE_ENTER_TEXT("E2E first-backup", 12247, w, child_item(w, "wizBackupSourceField"), src_dir, "First Backup Source");
            SMOKE_CLICK("E2E first-backup", 12019, w, child_item(w, "wizBackupNextButton"), "First Backup Step 1 Next");
        }},
        {80, [s] { SMOKE_CLICK("E2E first-backup", 83, s.window, child_item(s.window, "wizBackupNextButton"), "First Backup Step 2 Next"); }},
        {80, [s, repo_dir] {
            QQuickWindow* w = s.window;
            QQuickItem* next_btn = child_item(w, "wizBackupNextButton");
            SMOKE_ENTER_TEXT("E2E first-backup", 84, w, child_item(w, "wizBackupDestNameField"), QStringLiteral("First Local Repo"), "First Dest Name");
            SMOKE_ENTER_TEXT("E2E first-backup", 12248, w, child_item(w, "wizBackupDestLocationField"), repo_dir, "First Dest Location");
            SMOKE_CLICK("E2E first-backup", 12249, w, child_item(w, "wizBackupDestTestButton"), "First Dest Test Connection");
            SMOKE_CHECK("E2E first-backup", 12020, wait_for_connection_test(w, QStringLiteral("wizBackupDest")),
                "the connection test never answered");
            SMOKE_CHECK("E2E first-backup", 12021, next_btn->isEnabled(), "Test Connection did not enable Next");
            SMOKE_CLICK("E2E first-backup", 12022, w, next_btn, "First Backup Step 3 Next");
        }},
        {80, [s, repo_password] {
            QQuickWindow* w = s.window;
            SMOKE_ENTER_TEXT("E2E first-backup", 85, w, child_item(w, "wizBackupDestPasswordField"), repo_password, "First Repo Password");
            SMOKE_ENTER_TEXT("E2E first-backup", 12250, w, child_item(w, "wizBackupDestPasswordConfirmField"), repo_password, "First Repeat Password");
            SMOKE_CLICK("E2E first-backup", 16070, w, child_item(w, "wizBackupDestStoredCheck"), "First Backup Kit Stored");
            SMOKE_CLICK("E2E first-backup", 12251, w, child_item(w, "wizBackupNextButton"), "First Backup Step 4 Next");
        }},
        {80, [s] {
            QQuickWindow* w = s.window;
            QPointer<QObject> wizard = child_item(w, "newBackupWizard");
            SMOKE_CLICK("E2E first-backup", 86, w, child_item(w, "wizBackupStartNowButton"), "First Backup Back Up Now");
            // Saving creates the repository, activates the recovery kit, and shows the closing screen.
            if (!wait_until([w] {
                    QQuickItem* close_btn = child_item(w, "wizBackupCloseButton");
                    return !w->property("inWizardLayer").toBool() || (close_btn && close_btn->isVisible());
                }, 60000)) {
                SMOKE_CHECK("E2E first-backup", 16079, false,
                    QStringLiteral("the wizard stays open, kit outcome «%1»: %2")
                        .arg(wizard ? wizard->property("kitOutcome").toString() : QString(),
                            wizard ? wizard->property("kitOutcomeDetail").toString() : QString()));
            }
            if (w->property("inWizardLayer").toBool()) {
                SMOKE_CLICK("E2E first-backup", 160801, w, child_item(w, "wizBackupCloseButton"), "Close to Overview");
                SMOKE_CHECK("E2E first-backup", 160811, wait_until([w] { return !w->property("inWizardLayer").toBool(); }, 5000), "wizard did not close");
            }
            poll_backup_run(w, "E2E first-backup", 87, 89, [s] {
                QQuickItem* ov = child_item(s.window, "overviewContent");
                SMOKE_CHECK_VISIBLE("E2E first-backup", 88, ov, "overviewContent not visible");
                smoke_finish("E2E first-backup", s.warnings.get(), s.window, s.out_path);
            });
        }},
    });
}

// Re-initialises a missing repository from the destination editor, then opens the nested
// Add Destination wizard from the New Backup wizard.
void scene_e2e_edit_reinit(const Scene& s) {
    QQuickWindow* w = s.window;
    SMOKE_CHECK("E2E edit-reinit", 90, wait_until([&] { return child_item(w, "destinationEditPage") != nullptr; }, 3000),
        "DestinationEditPage missing");
    QQuickItem* edit_page = child_item(w, "destinationEditPage");
    SMOKE_CLICK("E2E edit-reinit", 12023, w, child_item(w, "destEditTestButton"), "Edit Dest Test Connection");
    SMOKE_CHECK("E2E edit-reinit", 12024, wait_for_connection_test(w, QStringLiteral("destEdit")),
        "the connection test never answered");
    const QString kind = s.backend->property("connection_test_error_kind").toString();
    SMOKE_CHECK("E2E edit-reinit", 91, !s.backend->property("connection_test_ok").toBool(),
        "expected the connection test to fail for a missing repository");
    SMOKE_CHECK("E2E edit-reinit", 12025, kind == QLatin1String("repository_missing"),
        QStringLiteral("expected repository_missing, got kind='%1'").arg(kind));
    QObject* switch_init_act = child_object(w, "destEditSwitchToInitAction");
    SMOKE_CHECK_VISIBLE("E2E edit-reinit", 92, switch_init_act, "destEditSwitchToInitAction missing or not visible");
    trigger(switch_init_act);
    QCoreApplication::processEvents();
    SMOKE_CHECK("E2E edit-reinit", 93, wait_for_connection_test(w, QStringLiteral("destEdit")),
        "the connection test never answered");
    SMOKE_CHECK("E2E edit-reinit", 12026, s.backend->property("connection_test_ok").toBool(), "switching to init did not pass connection test");
    SMOKE_CHECK("E2E edit-reinit", 12027, edit_page->property("setupMode").toString() == QLatin1String("init"),
        "switching to init did not change setupMode to init");
    QObject* save_act = child_object(w, "saveDestinationAction");
    SMOKE_CHECK_ENABLED("E2E edit-reinit", 94, save_act, "saveDestinationAction missing or not enabled after init test");
    trigger(save_act);
    run_steps(w, {
        {350, [s] { QMetaObject::invokeMethod(s.window, "openNewBackupWizard", Q_ARG(QVariant, false)); }},
        {350, [s] {
            QQuickWindow* win = s.window;
            QQuickItem* nbw = child_item(win, "newBackupWizard");
            SMOKE_CHECK2("E2E nested-wizard", 95, nbw, !nbw->property("integratedDestFlow").toBool(), "wizard must not use the integrated destination flow");
            SMOKE_CLICK("E2E nested-wizard", 12028, win, child_item(win, "wizBackupNextButton"), "Nested Wizard Step 1 Next");
        }},
        {120, [s] {
            QQuickWindow* win = s.window;
            QQuickItem* add = visible_button(child_item(win, "newBackupWizard"), "Add New Destination|Neues Ziel hinzufügen");
            SMOKE_CLICK("E2E nested-wizard", 96, win, add, "Nested Add New Destination");
        }},
        {350, [s] {
            QQuickWindow* win = s.window;
            QQuickItem* add_wiz = child_item(win, "addDestinationWizard");
            QQuickItem* dest_next = child_item(win, "wizDestNextButton");
            SMOKE_CHECK3("E2E nested-wizard", 97, add_wiz, add_wiz->isVisible(), dest_next, "nested AddDestinationWizard or wizDestNextButton missing");
            SMOKE_CHECK("E2E nested-wizard", 12029, add_wiz->width() >= win->width() - 20,
                QStringLiteral("nested AddDestinationWizard not full-width (w=%1 win=%2)").arg(add_wiz->width()).arg(win->width()));
            const QPointF c = dest_next->mapToScene(QPointF(dest_next->width() / 2.0, dest_next->height() / 2.0));
            const QString clipped = QStringLiteral("wizDestNextButton clipped at (%1,%2) in (%3x%4)")
                                        .arg(c.x()).arg(c.y()).arg(win->width()).arg(win->height());
            SMOKE_CHECK4("E2E nested-wizard", 98, c.x() >= 0.0, c.x() <= win->width(), c.y() >= 0.0, c.y() <= win->height(), clipped);
            smoke_finish("E2E nested-wizard", s.warnings.get(), win, s.out_path);
        }},
    });
}

// Keyboard-only walk through every page, dialog and wizard (NFR-09, `AC-M0-11-*`).
void scene_keyboard_navigation(const Scene& s) {
    QQuickWindow* window = s.window;
    QObject* backend = s.backend;
    const auto& warnings = s.warnings;
    const QString& out_path = s.out_path;

    // A page that goes away while QML still builds part of it asynchronously (the overview's
    // kit hints, list delegates) leaves that creation unfinished, and the engine warns about it
    // when it is destroyed. Opening a page can replace another, so every step below that opens,
    // replaces or closes a page, a wizard or the settings window first finishes those creations.

    // 1. OverviewPage -> Tab reaches overviewBackupCard -> Return opens BackupDetailPage
    SMOKE_CHECK("M1 keyboard", 167, finish_incubation(window),
        "asynchronous QML creation did not finish before the first overview is replaced");
    QMetaObject::invokeMethod(window, "switchTab", Q_ARG(QVariant, 0));
    QCoreApplication::processEvents();
    QQuickItem* card = tab_to(window, "overviewBackupCard", 20);
    SMOKE_CHECK("M1 keyboard", 101, card, "Tab did not reach overviewBackupCard on OverviewPage");
    SMOKE_CHECK("M1 keyboard", 177, finish_incubation(window),
        "asynchronous QML creation did not finish before the backup card replaces the overview");
    send_key(window, Qt::Key_Return);
    SMOKE_CHECK("M1 keyboard", 102, child_item(window, "backupDetailPage"),
        "Return on overviewBackupCard did not open BackupDetailPage");

    // 2. BackupDetailPage -> Tab reaches all 5 rows -> Return on showSnapshotsButton switches to Restore tab with RestoreSnapshotsPage focused
    const QStringList detail_rows = {
        QStringLiteral("showSnapshotsButton"),
        QStringLiteral("editSourceRow"),
        QStringLiteral("editExcludesRow"),
        QStringLiteral("editDestinationRow"),
        QStringLiteral("viewFullConfigRow"),
    };
    for (const QString& row_name : detail_rows) {
        SMOKE_CHECK("M1 keyboard", 103, tab_until_object(window, row_name, 25),
            QStringLiteral("BackupDetailPage row missing from Tab chain: %1").arg(row_name));
    }
    QQuickItem* detail_page = child_item(window, "backupDetailPage");
    QQuickItem* snap_btn = tab_to(window, "showSnapshotsButton", 25);
    SMOKE_CHECK2("M1 keyboard", 104, detail_page, snap_btn,
        "BackupDetailPage missing or could not Tab back to showSnapshotsButton");
    const QString detail_bid = detail_page->property("backupId").toString();
    SMOKE_CHECK("M1 keyboard", 178, finish_incubation(window),
        "asynchronous QML creation did not finish before RestoreSnapshotsPage opens");
    send_key(window, Qt::Key_Return);
    QQuickItem* restore_snaps = nullptr;
    wait_until([&] {
        finish_incubation(window);
        restore_snaps = child_item(window, "restoreSnapshotsPage");
        return restore_snaps != nullptr && window->property("activeTab").toInt() == 4;
    }, 3000);
    SMOKE_CHECK("M1 keyboard", 105, restore_snaps && window->property("activeTab").toInt() == 4,
        "Return on showSnapshotsButton did not switch to RestoreSnapshotsPage on Restore tab");
    SMOKE_CHECK("M1 keyboard", 168, restore_snaps->property("backupId").toString() == detail_bid,
        "RestoreSnapshotsPage opened with wrong backupId");
    const bool focus_in_snaps = wait_until([&] {
        QQuickItem* f = window->activeFocusItem();
        return f != nullptr && (f == restore_snaps || restore_snaps->isAncestorOf(f));
    }, 3000);
    SMOKE_CHECK("M1 keyboard", 106, focus_in_snaps,
        "Keyboard focus did not land inside RestoreSnapshotsPage");
    QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, detail_bid));
    wait_until([&] {
        finish_incubation(window);
        return child_item(window, "backupDetailPage") != nullptr && window->property("activeTab").toInt() == 1;
    }, 3000);

    // 3. BackupExcludesEditPage -> Simple Mode CheckBox toggles once on Return, dirty Esc -> unsaved dialog -> Esc, then Expert Mode TextArea Tab escape
    QQuickItem* excl_row = tab_to(window, "editExcludesRow", 25);
    SMOKE_CHECK("M1 keyboard", 107, excl_row, "Could not Tab to editExcludesRow");
    SMOKE_CHECK("M1 keyboard", 179, finish_incubation(window),
        "asynchronous QML creation did not finish before BackupExcludesEditPage opens");
    send_key(window, Qt::Key_Return);
    wait_until([&] { return child_item(window, "backupExcludesEditPage") != nullptr; }, 1000);
    QQuickItem* excl_page = child_item(window, "backupExcludesEditPage");
    SMOKE_CHECK("M1 keyboard", 108, excl_page, "Return on editExcludesRow did not open BackupExcludesEditPage");
    QQuickItem* cache_cb = tab_to(window, "excludeCachesCheckbox", 20);
    SMOKE_CHECK("M1 keyboard", 112, cache_cb, "Tab did not reach excludeCachesCheckbox");
    const bool cb0 = cache_cb->property("checked").toBool();
    send_key(window, Qt::Key_Return);
    wait_until([&] { return cache_cb->property("checked").toBool() != cb0; }, 1000);
    const bool cb1 = cache_cb->property("checked").toBool();
    SMOKE_CHECK("M1 keyboard", 113, cb1 != cb0, "Return did not toggle excludeCachesCheckbox (or double-toggled)");
    SMOKE_CHECK("M1 keyboard", 114, excl_page->property("dirty").toBool(),
        "BackupExcludesEditPage did not mark dirty after checkbox toggle");
    QObject* unsaved_dlg = child_object(window, "unsavedExcludesDialog");
    press_until(window, Qt::Key_Escape, [&] { return is_open(unsaved_dlg); }, 1000);
    SMOKE_CHECK_OPENED("M1 keyboard", 115, unsaved_dlg, "Esc on dirty BackupExcludesEditPage did not open unsavedExcludesDialog");
    press_until(window, Qt::Key_Escape, [&] { return is_closed(unsaved_dlg); }, 1000);
    SMOKE_CHECK_CLOSED("M1 keyboard", 116, unsaved_dlg, "Esc did not close unsavedExcludesDialog");
    // Restore checkbox to clean state
    cache_cb->forceActiveFocus(Qt::TabFocusReason);
    QCoreApplication::processEvents();
    send_key(window, Qt::Key_Return);
    wait_until([&] { return cache_cb->property("checked").toBool() == cb0; }, 1000);
    SMOKE_CHECK2("M1 keyboard", 117, cache_cb->property("checked").toBool() == cb0, !excl_page->property("dirty").toBool(),
        "Second Return did not restore excludeCachesCheckbox to clean state");
    // Enable Expert Mode temporarily to verify excludesTextArea Tab-escape
    const bool prev_expert_mode = backend->property("expert_mode").toBool();
    if (!prev_expert_mode) {
        QMetaObject::invokeMethod(backend, "updateExpertMode", Q_ARG(bool, true));
        SMOKE_CHECK("M1 keyboard", 163, wait_until([&] { return backend->property("expert_mode").toBool(); }, 15000),
            "Expert mode did not switch on");
    }
    QQuickItem* excl_area = tab_to(window, "excludesTextArea", 20);
    SMOKE_CHECK("M1 keyboard", 109, excl_area, "Tab did not reach excludesTextArea");
    const QString excl_before = excl_area->property("text").toString();
    press_tab(window);
    SMOKE_CHECK("M1 keyboard", 110, window->activeFocusItem() != excl_area, "Tab remained trapped inside excludesTextArea");
    SMOKE_CHECK("M1 keyboard", 111, excl_area->property("text").toString() == excl_before,
        "Tab inserted a character into excludesTextArea");
    if (!prev_expert_mode) {
        QMetaObject::invokeMethod(backend, "updateExpertMode", Q_ARG(bool, false));
        SMOKE_CHECK("M1 keyboard", 164, wait_until([&] { return !backend->property("expert_mode").toBool(); }, 15000),
            "Expert mode did not switch off");
    }
    SMOKE_CHECK("M1 keyboard", 169, finish_incubation(window),
        "asynchronous QML creation did not finish before BackupExcludesEditPage closes");
    press_until(window, Qt::Key_Escape, [&] { return !child_item(window, "backupExcludesEditPage"); }, 1000);
    SMOKE_CHECK("M1 keyboard", 118, !child_item(window, "backupExcludesEditPage"),
        "Clean Esc did not close BackupExcludesEditPage");

    // 4. NavigationTabButton Return + HistoryPage Issues Chip single toggle + RunDetailPage tabs & TextArea & Show Command Esc
    QQuickItem* hist_tab = tab_to_text(window, "History", 25);
    SMOKE_CHECK("M1 keyboard", 119, hist_tab, "Tab did not reach History NavigationTabButton");
    SMOKE_CHECK("M1 keyboard", 170, finish_incubation(window),
        "asynchronous QML creation did not finish before the History tab replaces the pages");
    send_key(window, Qt::Key_Return);
    SMOKE_CHECK("M1 keyboard", 120, wait_until([&] { return window->property("activeTab").toInt() == 3; }, 2000),
        "Return on History NavigationTabButton did not switch activeTab to 3");
    QQuickItem* issues_chip = tab_to(window, "historyIssuesChip", 25);
    SMOKE_CHECK("M1 keyboard", 121, issues_chip, "Tab did not reach historyIssuesChip");
    const bool chip0 = issues_chip->property("checked").toBool();
    send_key(window, Qt::Key_Return);
    SMOKE_CHECK("M1 keyboard", 122, wait_until([&] { return issues_chip->property("checked").toBool() != chip0; }, 2000),
        "Return did not toggle historyIssuesChip (or double-toggled)");
    send_key(window, Qt::Key_Return);
    SMOKE_CHECK("M1 keyboard", 123, wait_until([&] { return issues_chip->property("checked").toBool() == chip0; }, 2000),
        "Second Return did not restore historyIssuesChip");
    QQuickItem* run_row = tab_to(window, "runListItem", 25);
    SMOKE_CHECK("M1 keyboard", 124, run_row, "Tab did not reach runListItem on HistoryPage");
    SMOKE_CHECK("M1 keyboard", 180, finish_incubation(window),
        "asynchronous QML creation did not finish before RunDetailPage opens");
    send_key(window, Qt::Key_Return);
    SMOKE_CHECK("M1 keyboard", 125, wait_until([&] { return child_item(window, "runDetailPage") != nullptr; }, 2000),
        "Return on runListItem did not open RunDetailPage");
    // The run's detail (its commands and logs among it) arrives from the daemon after the page opened.
    wait_until([&] {
        QQuickItem* rd = child_item(window, "runDetailPage");
        return rd != nullptr
            && !rd->property("detailLoading").toBool()
            && !backend->property("selected_run_title").toString().isEmpty();
    }, 10000);
    // The selected row must use the selection text colour, or it is unreadable on a
    // light selection in the dark theme.
    {
        QQuickItem* title = child_item(run_row, "runRowTitle");
        SMOKE_CHECK3("M1 keyboard", 155, title, run_row->property("highlighted").toBool(), title->property("color").value<QColor>() == run_row->property("selectedTextColor").value<QColor>(),
            "selected run row title does not use the selection text colour");
    }

    // RunDetailPage TabBar arrow navigation + Tab 1 Log controls + Tab 2 Commands TextArea escape + Show Command Esc
    QQuickItem* first_subtab = tab_to_text(window, "Result", 25);
    QObject* tab_bar = child_object(window, "runDetailTabBar");
    SMOKE_CHECK2("M1 keyboard", 126, first_subtab, tab_bar, "Tab did not reach Result TabButton on RunDetailPage");
    send_key(window, Qt::Key_Right);
    SMOKE_CHECK("M1 keyboard", 127, tab_bar->property("currentIndex").toInt() == 1,
        "Right arrow on RunDetail TabBar did not switch to Log tab (1)");
    SMOKE_CHECK4("M1 keyboard", 128, tab_to(window, "runLogSearchField", 10), tab_to(window, "runLogFilterCombo", 10), tab_to_text(window, "Copy Log", 10), tab_to_text(window, "Open Log File", 10),
        "Tab chain on RunDetail Log tab did not reach all toolbar controls");
    // Next Tab enters runLogsListView item
    QQuickItem* logs_view = child_item(window, "runLogsListView");
    press_tab(window);
    if (logs_view && logs_view->isVisible()) {
        QQuickItem* f = window->activeFocusItem();
        bool inside_logs = false;
        for (QQuickItem* p = f; p; p = p->parentItem()) {
            if (p == logs_view) {
                inside_logs = true;
                break;
            }
        }
        SMOKE_CHECK("M1 keyboard", 129, inside_logs, "Tab from Open Log File did not enter runLogsListView");
    }
    SMOKE_CHECK("M1 keyboard", 130, tab_to_text(window, "Log", 25), "Could not Tab back to Log TabButton");
    send_key(window, Qt::Key_Right);
    SMOKE_CHECK("M1 keyboard", 131, tab_bar->property("currentIndex").toInt() == 2,
        "Right arrow on RunDetail TabBar did not switch to Commands tab (2)");
    QQuickItem* run_cmd_area = tab_to(window, "runCommandTextArea", 10);
    SMOKE_CHECK("M1 keyboard", 132, run_cmd_area, "Tab did not reach runCommandTextArea on Commands tab");
    const QString cmd_before = run_cmd_area->property("text").toString();
    SMOKE_CHECK("M1 keyboard", 185, !cmd_before.isEmpty() && !cmd_before.contains(QLatin1Char('\n')),
        QStringLiteral("#548-2 (c): runCommandTextArea must hold a single unwrapped command without newlines: '%1'").arg(cmd_before));
    press_tab(window);
    SMOKE_CHECK2("M1 keyboard", 133, window->activeFocusItem() != run_cmd_area, run_cmd_area->property("text").toString() == cmd_before,
        "Tab was trapped or inserted \\t in runCommandTextArea");

    if (QObject* show_cmd = child_object(window, "runDetailShowCommandAction")) {
        trigger(show_cmd);
        QObject* cmd_dlg = child_object(window, "showCommandDialog");
        SMOKE_CHECK_OPENED("M1 keyboard", 134, cmd_dlg, "showCommandDialog failed to open");
        press_until(window, Qt::Key_Escape, [&] { return is_closed(cmd_dlg); }, 1000);
        SMOKE_CHECK_CLOSED("M1 keyboard", 135, cmd_dlg, "Esc did not close showCommandDialog");
    } else {
        SMOKE_FAIL("M1 keyboard", 136, "runDetailShowCommandAction missing");
    }

    // 5. Wizards: NewBackupWizard Step 3 TextArea Tab escape + Esc, AddDestinationWizard clean & dirty Esc
    SMOKE_CHECK("M1 keyboard", 181, finish_incubation(window),
        "asynchronous QML creation did not finish before NewBackupWizard opens");
    QMetaObject::invokeMethod(window, "openNewBackupWizard", Q_ARG(QVariant, false));
    wait_until([&] { return child_object(window, "newBackupWizard") != nullptr; }, 1000);
    if (QObject* nbw = child_object(window, "newBackupWizard")) {
        nbw->setProperty("stepIndex", 2);
        QCoreApplication::processEvents();
    } else {
        SMOKE_FAIL("M1 keyboard", 137, "NewBackupWizard failed to open");
    }
    QQuickItem* wiz_excl = tab_to(window, "wizBackupExcludesArea", 15);
    SMOKE_CHECK("M1 keyboard", 138, wiz_excl, "Tab did not reach wizBackupExcludesArea in NewBackupWizard Step 3");
    press_tab(window);
    SMOKE_CHECK2("M1 keyboard", 139, window->activeFocusItem() != wiz_excl, !wiz_excl->property("text").toString().contains(QLatin1Char('\t')),
        "Tab trapped or inserted \\t in wizBackupExcludesArea");
    SMOKE_CHECK("M1 keyboard", 171, finish_incubation(window),
        "asynchronous QML creation did not finish before NewBackupWizard closes");
    press_until(window, Qt::Key_Escape, [&] { return !window->property("inWizardLayer").toBool(); }, 1000);
    SMOKE_CHECK("M1 keyboard", 140, !window->property("inWizardLayer").toBool(), "Esc did not close clean NewBackupWizard");

    SMOKE_CHECK("M1 keyboard", 182, finish_incubation(window),
        "asynchronous QML creation did not finish before AddDestinationWizard opens");
    QMetaObject::invokeMethod(window, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QVariant()));
    wait_until([&] { return window->property("inWizardLayer").toBool(); }, 1000);
    SMOKE_CHECK("M1 keyboard", 141, window->property("inWizardLayer").toBool(), "AddDestinationWizard did not open");
    SMOKE_CHECK("M1 keyboard", 172, finish_incubation(window),
        "asynchronous QML creation did not finish before the clean AddDestinationWizard closes");
    press_until(window, Qt::Key_Escape, [&] { return !window->property("inWizardLayer").toBool(); }, 1000);
    SMOKE_CHECK("M1 keyboard", 142, !window->property("inWizardLayer").toBool(), "Esc did not close clean AddDestinationWizard");
    SMOKE_CHECK("M1 keyboard", 183, finish_incubation(window),
        "asynchronous QML creation did not finish before AddDestinationWizard opens again");
    QMetaObject::invokeMethod(window, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QVariant()));
    wait_until([&] { return child_object(window, "addDestinationWizard") != nullptr; }, 1000);
    QObject* wiz = child_object(window, "addDestinationWizard");
    SMOKE_CHECK("M1 keyboard", 165, wiz, "addDestinationWizard missing");
    wiz->setProperty("destName", QStringLiteral("Unsaved Name"));
    QCoreApplication::processEvents();
    QObject* discard_dlg = child_object(window, "discardDestDialog");
    press_until(window, Qt::Key_Escape, [&] { return is_open(discard_dlg); }, 1000);
    SMOKE_CHECK_OPENED("M1 keyboard", 143, discard_dlg, "Esc on dirty AddDestinationWizard did not open discardDestDialog");
    press_until(window, Qt::Key_Escape, [&] { return is_closed(discard_dlg); }, 1000);
    SMOKE_CHECK_CLOSED("M1 keyboard", 144, discard_dlg, "Esc did not close discardDestDialog");
    SMOKE_CHECK("M1 keyboard", 173, finish_incubation(window),
        "asynchronous QML creation did not finish before the dirty AddDestinationWizard closes");
    QMetaObject::invokeMethod(window, "closeWizardLayer");
    wait_until([&] { return !window->property("inWizardLayer").toBool(); }, 1000);

    // 6. SettingsDialog: Tab -> expertModeSwitch single toggle on Return -> resticSourceDialog -> Esc closes dialog, second Esc closes SettingsWindow
    SMOKE_CHECK("M1 keyboard", 184, finish_incubation(window),
        "asynchronous QML creation did not finish before SettingsDialog opens");
    QMetaObject::invokeMethod(window, "openSettingsWindow");
    auto* sw = window->findChild<QQuickWindow*>(QStringLiteral("settingsWindow"));
    wait_until([&] { return sw && sw->isVisible(); }, 1000);
    SMOKE_CHECK_VISIBLE("M1 keyboard", 145, sw, "SettingsDialog failed to open");
    const bool exp0 = backend->property("expert_mode").toBool();
    QQuickItem* exp_sw = tab_to(sw, "expertModeSwitch", 10);
    SMOKE_CHECK("M1 keyboard", 146, exp_sw, "Tab did not reach expertModeSwitch in SettingsDialog");
    send_key(sw, Qt::Key_Return);
    wait_until([&] { return backend->property("expert_mode").toBool() != exp0; }, 10000);
    SMOKE_CHECK("M1 keyboard", 147, backend->property("expert_mode").toBool() != exp0,
        "Return did not toggle expertModeSwitch in SettingsDialog (or double-toggled)");
    send_key(sw, Qt::Key_Return);
    wait_until([&] { return backend->property("expert_mode").toBool() == exp0; }, 10000);
    SMOKE_CHECK("M1 keyboard", 148, backend->property("expert_mode").toBool() == exp0,
        "Second Return did not restore expertModeSwitch in SettingsDialog");
    SMOKE_CHECK("M1 keyboard", 149, tab_to(sw, "changeResticSourceButton", 10),
        "Tab did not reach changeResticSourceButton in SettingsDialog");
    QObject* restic_dlg = child_object(sw, "resticSourceDialog");
    press_until(sw, Qt::Key_Return, [&] { return is_open(restic_dlg); }, 1000);
    SMOKE_CHECK_OPENED("M1 keyboard", 150, restic_dlg, "Return on changeResticSourceButton did not open resticSourceDialog");
    press_until(sw, Qt::Key_Escape, [&] { return is_closed(restic_dlg); }, 1000);
    SMOKE_CHECK3("M1 keyboard", 151, !restic_dlg->property("visible").toBool(), !restic_dlg->property("opened").toBool(), sw->isVisible(),
        "First Esc in SettingsDialog did not close resticSourceDialog while keeping SettingsDialog open");
    SMOKE_CHECK("M1 keyboard", 174, finish_incubation(window),
        "asynchronous QML creation did not finish before SettingsDialog closes");
    press_until(sw, Qt::Key_Escape, [&] { return !sw->isVisible(); }, 1000);
    SMOKE_CHECK("M1 keyboard", 152, !sw->isVisible(), "Second Esc in SettingsDialog did not close SettingsDialog window");

    // Return to Overview and focus overviewBackupCard so the artifact screenshot also captures the visible 2px focus ring
    window->requestActivate();
    SMOKE_CHECK("M1 keyboard", 175, finish_incubation(window),
        "asynchronous QML creation did not finish before the overview replaces the History pages");
    QMetaObject::invokeMethod(window, "switchTab", Q_ARG(QVariant, 0));
    QCoreApplication::processEvents();
    QPointer<QQuickItem> final_card(tab_to(window, "overviewBackupCard", 20));
    SMOKE_CHECK("M1 keyboard", 153, !final_card.isNull(), "Could not re-focus overviewBackupCard on OverviewPage");
    // quiet window: verify overviewBackupCard keeps activeFocus across idle state sync
    wait_ms(120);
    SMOKE_CHECK2("M1 keyboard", 154, !final_card.isNull(), final_card->property("activeFocus").toBool(),
        "overviewBackupCard lost activeFocus across idle state sync");
    SMOKE_CHECK("M1 keyboard", 176, finish_incubation(window),
        "asynchronous QML creation did not finish before the screenshot and the end of the run");

    smoke_finish("M1 keyboard", warnings.get(), window, out_path);
}

} // namespace

void install_m1_smoke_check(
    QQmlApplicationEngine& engine,
    rust::Str scenario,
    rust::Str screenshot_path,
    rust::Str layout_mode,
    rust::Str expected_lang
) {
    const QString scen = QString::fromUtf8(scenario.data(), static_cast<qsizetype>(scenario.size()));
    const QString out_path = QString::fromUtf8(screenshot_path.data(), static_cast<qsizetype>(screenshot_path.size()));
    const QString mode = QString::fromUtf8(layout_mode.data(), static_cast<qsizetype>(layout_mode.size()));
    const QString lang = QString::fromUtf8(expected_lang.data(), static_cast<qsizetype>(expected_lang.size()));
    // Numbers and sizes follow the formats locale; the smoke stands in for a system whose formats
    // match its language, because the test image has only the en_US glibc locale.
    QLocale::setDefault(QLocale(lang));
    // Plasma's platform theme takes the icon theme from `[Icons] Theme` in kdeglobals (Breeze
    // Dark brings breeze-dark); the offscreen run has no platform theme, so the smoke applies it.
    // Only the user's file (the test's isolated config folder), never one below /etc/xdg.
    const QString kdeglobals = QStandardPaths::writableLocation(QStandardPaths::GenericConfigLocation)
        + QStringLiteral("/kdeglobals");
    if (QFile::exists(kdeglobals)) {
        const QString icon_theme = QSettings(kdeglobals, QSettings::IniFormat).value(QStringLiteral("Icons/Theme")).toString();
        if (!icon_theme.isEmpty()) {
            QIcon::setThemeName(icon_theme);
        }
    }
    auto warnings = std::make_shared<QStringList>();
    // Time since before the window loaded: a main thread that waits while loading shows here.
    auto since_load = std::make_shared<QElapsedTimer>();
    since_load->start();
    finish_incubation_on_quit(engine);

    QObject::connect(
        &engine,
        &QQmlEngine::warnings,
        &engine,
        [warnings](const QList<QQmlError>& qml_warnings) {
            for (const auto& err : qml_warnings) {
                warnings->append(err.toString());
            }
        }
    );

    QTimer::singleShot(0, &engine, [&engine, warnings, scen, out_path, mode, lang, since_load]() {
        SMOKE_CHECK("M1", 2, wait_until([&] { return !engine.rootObjects().isEmpty(); }, 5000), "no root objects loaded");
        auto* window = qobject_cast<QQuickWindow*>(engine.rootObjects().constFirst());
        SMOKE_CHECK("M1", 4, window, "root object is not a QQuickWindow");
        QObject* backend = child_object(window, "appBackend");
        SMOKE_CHECK("M1", 5, backend, "appBackend not found");

        if (mode == QLatin1String("narrow")) {
            QMetaObject::invokeMethod(window, "resizeToMinWidthForSmoke");
        }

        using SetupFn = void (*)(QQuickWindow*, QObject*);
        static const NamedScenario<SetupFn> kSetups[] = {
            { "backups-detail-show-cmd", [](QQuickWindow* w, QObject*) {
                wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 5000);
                QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, 1));
            } },
            { "destinations-reassign", [](QQuickWindow* w, QObject*) {
                wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 5000);
                const QString bid = backup_id_at(w, 0);
                if (!bid.isEmpty()) {
                    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, bid));
                    QMetaObject::invokeMethod(w, "openBackupReassignPage", Q_ARG(QVariant, bid));
                }
            } },
            { "snapshots-previous", [](QQuickWindow* w, QObject*) {
                QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, 1));
                wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 5000);
                const QString bid = backup_id_at(w, 0);
                if (!bid.isEmpty()) {
                    QMetaObject::invokeMethod(w, "openRestoreSnapshots", Q_ARG(QVariant, bid));
                }
            } },
            { "history-run-detail", [](QQuickWindow* w, QObject*) {
                QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, 3));
                wait_until([&] { return !run_id_at(w, 0).isEmpty(); }, 5000);
                const QString rid = run_id_at(w, 0);
                if (!rid.isEmpty()) {
                    QMetaObject::invokeMethod(w, "openRunDetailById", Q_ARG(QVariant, rid));
                }
            } },
            { "manual-run-blocked", [](QQuickWindow* w, QObject* b) {
                wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 5000);
                const QString bid = backup_id_at(w, 0);
                if (!bid.isEmpty()) {
                    QMetaObject::invokeMethod(b, "startBackup", Q_ARG(QString, bid));
                }
            } },
            { "wizard-validation", [](QQuickWindow* w, QObject*) {
                QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QVariant()));
            } },
            { "e2e-edit-reinit-and-nested-wizard", [](QQuickWindow* w, QObject*) {
                wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000);
                const QString did = destination_id_at(w, 0);
                if (!did.isEmpty()) {
                    QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, 2));
                    QMetaObject::invokeMethod(w, "openDestinationEditPage", Q_ARG(QVariant, did));
                }
            } },
            { "settings", [](QQuickWindow* w, QObject*) {
                QMetaObject::invokeMethod(w, "openSettingsWindow");
            } },
        };
        if (auto* setup = find_scenario(kSetups, scen)) {
            setup(window, backend);
        }

        // Wait for initial QML creation and page transition after navigation setup.
        wait_until([&] { return child_item(window, "topNavBar") != nullptr; }, 2000);
        finish_incubation(window);
        wait_until([&] { return !pages_moving(window); }, 2000);

        if (!warnings->isEmpty()) {
            smoke_finish("M1", warnings.get());
            return;
        }

            SMOKE_CHECK("M1", 11, window->title() == QLatin1String("Kestic"),
                QStringLiteral("expected title 'Kestic', got '%1'").arg(window->title()));

            // Common M1 invariants across main window scenarios
            auto* top_nav = child_item(window, "topNavBar");
            auto* bottom_nav = child_item(window, "bottomNavBar");
            SMOKE_CHECK2("M1", 12, top_nav, bottom_nav, "NavigationTabBars missing");

            const bool de = lang == QLatin1String("de") || lang.startsWith(QLatin1String("de_"));
            const QString overview_label = de ? QStringLiteral("Übersicht") : QStringLiteral("Overview");
            const QString restore_label = QStringLiteral("Snapshots");
            const QStringList required_tabs = de
                ? QStringList {
                    overview_label,
                    restore_label,
                    QStringLiteral("Backups"),
                    QStringLiteral("Ziele"),
                    QStringLiteral("Verlauf"),
                }
                : QStringList {
                    overview_label,
                    restore_label,
                    QStringLiteral("Backups"),
                    QStringLiteral("Destinations"),
                    QStringLiteral("History"),
                };

            const bool in_wizard = window->property("inWizardLayer").toBool();
            if (in_wizard) {
                SMOKE_CHECK2("M1", 13, !top_nav->isVisible(), !bottom_nav->isVisible(), "NavigationTabBar must be hidden inside wizard layer");
            } else if (mode == QLatin1String("narrow")) {
                SMOKE_CHECK2("M1", 12030, !top_nav->isVisible(), bottom_nav->isVisible(), "expected bottomNavBar visible in narrow mode");
                SMOKE_CHECK("M1", 14, verify_tab_bar_labels(bottom_nav, 5, required_tabs), "bottomNavBar tab labels missing or truncated");
            } else {
                SMOKE_CHECK("M1", 15, verify_tab_bar_labels(top_nav, 5, required_tabs), "topNavBar tab labels missing or truncated");
            }

            // AC-M4-01-6 (a): «Restore» sits between «Overview» and «Backups» in the tab bar.
            if (!in_wizard) {
                QList<QQuickItem*> nav_items;
                collect_visual_descendants(mode == QLatin1String("narrow") ? bottom_nav : top_nav, nav_items);
                auto tab_x = [&](const QString& label) -> qreal {
                    for (QQuickItem* it : std::as_const(nav_items)) {
                        if (it->isVisible() && it->property("truncated").isValid()
                                && it->property("text").toString() == label) {
                            return it->mapToScene(QPointF(0, 0)).x();
                        }
                    }
                    return -1;
                };
                const qreal overview_x = tab_x(overview_label);
                const qreal restore_x = tab_x(restore_label);
                const qreal backups_x = tab_x(QStringLiteral("Backups"));
                SMOKE_CHECK("M1", 16, overview_x >= 0, "Overview tab missing");
                SMOKE_CHECK("M1", 19, restore_x > overview_x, "Restore tab must follow Overview");
                SMOKE_CHECK("M1", 18, backups_x > restore_x, "Restore tab must come before Backups");
            }

            {
                QObject* hamburger = child_object(window, "hamburgerMenu");
                SMOKE_CHECK("M1", 156, hamburger, "hamburgerMenu missing");
                QList<QObject*> objs;
                collect_all_qobjects(hamburger, objs);
                const QStringList forbidden_items {
                    QStringLiteral("New Backup"),
                    QStringLiteral("Neues Backup"),
                    QStringLiteral("Add Destination"),
                    QStringLiteral("Ziel hinzufügen"),
                    QStringLiteral("Quit Kestic"),
                    QStringLiteral("Kestic beenden"),
                };
                for (QObject* o : std::as_const(objs)) {
                    const QString txt = o->property("text").toString();
                    for (const QString& forbidden : forbidden_items) {
                        SMOKE_CHECK("M1", 17, !txt.contains(forbidden), QStringLiteral("forbidden hamburger item '%1'").arg(txt));
                    }
                }
            }

            QQuickWindow* screenshot_target = window;

            struct DispatchCtx {
                QQmlApplicationEngine& engine;
                QQuickWindow* window;
                QObject* backend;
                QQuickItem* top_nav;
                const std::shared_ptr<QStringList>& warnings;
                const QString& scen;
                const QString& out_path;
                const QString& lang;
                qint64 since_load_ms;
                QQuickWindow*& screenshot_target;
                bool& finished;
            };
            using DispatchFn = void (*)(const DispatchCtx&);
            static const NamedScenario<DispatchFn> kPrefixDispatch[] = {
                { "m2-", [](const DispatchCtx& d) {
                    run_m2_smoke_scenario(d.engine, d.window, d.backend, d.warnings, d.scen, d.out_path, d.lang);
                    d.finished = true;
                } },
                { "m3-", [](const DispatchCtx& d) {
                    run_m3_smoke_scenario(d.engine, d.window, d.backend, d.warnings, d.scen, d.out_path, d.lang);
                    d.finished = true;
                } },
                { "m4-", [](const DispatchCtx& d) {
                    run_m4_smoke_scenario(d.engine, d.window, d.backend, d.warnings, d.scen, d.out_path, d.lang);
                    d.finished = true;
                } },
                { "m5-", [](const DispatchCtx& d) {
                    run_m5_smoke_scenario(d.engine, d.window, d.backend, d.warnings, d.scen, d.out_path, d.lang);
                    d.finished = true;
                } },
                { "m6-", [](const DispatchCtx& d) {
                    run_m6_smoke_scenario(d.window, d.backend, d.warnings, d.scen, d.out_path, d.lang, d.since_load_ms);
                    d.finished = true;
                } },
                { "m7-s385-", [](const DispatchCtx& d) {
                    run_m6_smoke_scenario(d.window, d.backend, d.warnings, d.scen, d.out_path, d.lang, d.since_load_ms);
                    d.finished = true;
                } },
                { "m7-s573-", [](const DispatchCtx& d) {
                    run_m6_smoke_scenario(d.window, d.backend, d.warnings, d.scen, d.out_path, d.lang, d.since_load_ms);
                    d.finished = true;
                } },
                { "m7-s579-", [](const DispatchCtx& d) {
                    run_m6_smoke_scenario(d.window, d.backend, d.warnings, d.scen, d.out_path, d.lang, d.since_load_ms);
                    d.finished = true;
                } },
                { "m7-700-", [](const DispatchCtx& d) {
                    run_m6_smoke_scenario(d.window, d.backend, d.warnings, d.scen, d.out_path, d.lang, d.since_load_ms);
                    d.finished = true;
                } },
                { "m7-701-", [](const DispatchCtx& d) {
                    run_m6_smoke_scenario(d.window, d.backend, d.warnings, d.scen, d.out_path, d.lang, d.since_load_ms);
                    d.finished = true;
                } },
                { "m7-", [](const DispatchCtx& d) {
                    run_m3_smoke_scenario(d.engine, d.window, d.backend, d.warnings, d.scen, d.out_path, d.lang);
                    d.finished = true;
                } },
                { "m8-", [](const DispatchCtx& d) {
                    run_m6_smoke_scenario(d.window, d.backend, d.warnings, d.scen, d.out_path, d.lang, d.since_load_ms);
                    d.finished = true;
                } },
                { "m9-", [](const DispatchCtx& d) {
                    run_m6_smoke_scenario(d.window, d.backend, d.warnings, d.scen, d.out_path, d.lang, d.since_load_ms);
                    d.finished = true;
                } },
                { "m15-", [](const DispatchCtx& d) {
                    run_m6_smoke_scenario(d.window, d.backend, d.warnings, d.scen, d.out_path, d.lang, d.since_load_ms);
                    d.finished = true;
                } },
                { "blocking-", [](const DispatchCtx& d) {
                    const QString expected_kind = d.scen.mid(QStringLiteral("blocking-").size());
                    const QString actual_kind = d.backend->property("blocking_kind").toString();
                    SMOKE_CHECK("M1", 22, actual_kind == expected_kind,
                        QStringLiteral("expected blocking_kind='%1', got '%2'").arg(expected_kind, actual_kind));
                    if (expected_kind == QLatin1String("restic_unavailable")) {
                        QObject* dl_action = child_object(d.window, "downloadResticAction");
                        SMOKE_CHECK_ENABLED("M1", 23, dl_action, "Download restic action must be offered while restic is unusable");
                    }
                } },
            };
            static const NamedScenario<DispatchFn> kExactDispatch[] = {
                { "welcome", [](const DispatchCtx& d) {
                    wait_until([&] { return !d.backend->property("state_loading").toBool(); }, 5000);
                    QQuickItem* wv = child_item(d.window, "welcomeView");
                    SMOKE_CHECK_VISIBLE("M1", 20, wv, "welcomeView should be visible when unconfigured");
                } },
                { "overview", [](const DispatchCtx& d) {
                    QQuickItem* ov = child_item(d.window, "overviewContent");
                    SMOKE_CHECK_VISIBLE("M1", 21, ov, "overviewContent should be visible");
                } },
                { "backups-detail-show-cmd", [](const DispatchCtx& d) {
                    wait_until([&] {
                        QObject* act = child_object(d.window, "backupDetailShowCommandAction");
                        return act && act->property("enabled").toBool();
                    }, 5000);
                    QObject* show_cmd = child_object(d.window, "backupDetailShowCommandAction");
                    SMOKE_CHECK_ENABLED("M1", 24, show_cmd, "Show Command action on BackupDetailPage must be enabled even when expert_mode=false");
                    trigger(show_cmd);
                    SMOKE_CHECK("M1", 166, wait_until([&] { return child_object(d.window, "showCommandTextArea") != nullptr; }, 2000),
                        "Show Command dialog did not open");
                    QObject* cmd_area = child_object(d.window, "showCommandTextArea");
                    const QString cmd_text = cmd_area ? cmd_area->property("text").toString() : QString();
                    QString unfolded = cmd_text;
                    unfolded.replace(QStringLiteral("\\\n"), QString());
                    SMOKE_CHECK2("M1", 25, cmd_area,
                        cmd_text.contains(QStringLiteral(" \\\n"))
                            && !cmd_text.endsWith(QLatin1Char('\\'))
                            && unfolded.contains(QStringLiteral("RESTIC_PASSWORD_COMMAND"))
                            && unfolded.contains(QStringLiteral(" backup "))
                            && unfolded.contains(QStringLiteral("--dry-run --no-lock"))
                            && unfolded.contains(QStringLiteral("<snapshot-id>")),
                        QStringLiteral("Show Command dialog missing expected backup/forget commands: '%1'").arg(cmd_text));
                    smoke_finish("M1", nullptr, d.screenshot_target, d.out_path);
                    d.finished = true;
                } },
                { "destinations-reassign", [](const DispatchCtx& d) {
                    QObject* switch_act = child_object(d.window, "switchDestinationAction");
                    SMOKE_CHECK_DISABLED("M1", 26, switch_act, "Switch Destination must be disabled before selecting a destination");
                    QObject* page = child_object(d.window, "backupReassignPage");
                    QObject* current_dest = child_object(d.window, "reassignCurrentDestLabel");
                    QObject* dlg = child_object(d.window, "confirmReassignDialog");
                    QObject* question = child_object(d.window, "confirmReassignQuestionLabel");
                    QObject* detail = child_object(d.window, "confirmReassignDetailLabel");
                    const QString expected_title = d.lang.startsWith(QLatin1String("de"))
                        ? QStringLiteral("Ziel wechseln?")
                        : QStringLiteral("Switch Destination?");
                    SMOKE_CHECK2("M1", 73301, current_dest,
                        current_dest->property("textFormat").toInt() == Qt::PlainText,
                        "V-06: reassignCurrentDestLabel must use Text.PlainText");
                    SMOKE_CHECK5("M1", 73302, page && dlg,
                        dlg->property("title").toString() == expected_title,
                        dlg->property("subtitle").toString().isEmpty(),
                        question && question->property("textFormat").toInt() == Qt::PlainText,
                        detail && detail->property("textFormat").toInt() == Qt::PlainText,
                        "V-06: confirmReassignDialog must keep static title, empty subtitle, and plain-text child labels");
                    page->setProperty("selectedDestName", QStringLiteral("USB & <b>Disk</b>"));
                    QMetaObject::invokeMethod(dlg, "open");
                    SMOKE_CHECK_OPENED("M1", 73303, dlg, "confirmReassignDialog did not open");
                    SMOKE_CHECK2("M1", 73304,
                        question->property("text").toString().contains(QStringLiteral("USB & <b>Disk</b>")),
                        detail->property("text").toString().contains(QStringLiteral("USB & <b>Disk</b>")),
                        "V-06: confirmReassignDialog child labels must hold literal destination name");
                } },
                { "snapshots-previous", [](const DispatchCtx& d) {
                    QQuickItem* snap_list = child_item(d.window, "restoreSnapshotsListView");
                    SMOKE_CHECK("M1", 27, snap_list, "restoreSnapshotsListView not found");
                    const QString earlier_header_prefix = (d.lang == QLatin1String("de_CH") || d.lang == QLatin1String("de_LI"))
                        ? QString::fromUtf8("Frühere Snapshots auf «")
                        : (d.lang == QLatin1String("de") || d.lang.startsWith(QLatin1String("de_")))
                            ? QString::fromUtf8("Frühere Snapshots auf „")
                            : QStringLiteral("Earlier snapshots on ‘");
                    const bool found_prev_header = wait_until([&] {
                        QList<QQuickItem*> snap_items;
                        collect_visual_descendants(snap_list, snap_items);
                        for (QQuickItem* it : std::as_const(snap_items)) {
                            if (it->objectName() == QLatin1String("restoreSnapshotSectionHeader")
                                && it->property("text").toString().contains(earlier_header_prefix)) {
                                return true;
                            }
                        }
                        return false;
                    }, 5000);
                    SMOKE_CHECK("M1", 28, found_prev_header, "previous destination snapshots section header not found");
                } },
                { "history-run-detail", [](const DispatchCtx& d) {
                    QObject* tab_bar = child_object(d.window, "runDetailTabBar");
                    QObject* show_cmd = child_object(d.window, "runDetailShowCommandAction");
                    SMOKE_CHECK4("M1", 29, tab_bar, tab_bar->property("count").toInt() == 3, show_cmd, show_cmd->property("enabled").toBool(),
                        "RunDetailPage 3 tabs or Show Command missing");
                } },
                { "manual-run-blocked", [](const DispatchCtx& d) {
                    QQuickItem* banner = child_item(d.window, "manualRunBlockedBanner");
                    // The refusal arrives once the daemon answered.
                    wait_until([&] { return banner && banner->isVisible(); }, 10000);
                    SMOKE_CHECK3("M1", 30, banner, banner->isVisible(), !d.backend->property("manual_run_blocked_message").toString().isEmpty(),
                        "ManualRunBlocked inline banner not shown");
                } },
                { "wizard-validation", [](const DispatchCtx& d) {
                    QObject* wiz = child_object(d.window, "addDestinationWizard");
                    QObject* next_btn = child_object(d.window, "wizDestNextButton");
                    SMOKE_CHECK2("M1", 31, wiz, next_btn, "AddDestinationWizard not opened");
                    wiz->setProperty("step", 2);
                    QCoreApplication::processEvents();
                    QQuickItem* name_err = child_item(d.window, "wizDestNameError");
                    QQuickItem* loc_err = child_item(d.window, "wizDestLocationError");
                    // The empty name is only refused after an input or a try to go on.
                    SMOKE_CHECK5("M1", 32, name_err, !name_err->isVisible(), loc_err, loc_err->isVisible(), !next_btn->property("enabled").toBool(),
                        "wizard validation errors / disabled Next not enforced");
                } },
                { "quit-dialog", [](const DispatchCtx& d) {
                    QObject* dlg = child_object(d.window, "quitConfirmDialog");
                    SMOKE_CHECK_VISIBLE("M1", 33, dlg, "quitConfirmDialog must open when --confirm-quit is passed");
                    QObject* msg = child_object(d.window, "quitConfirmMessageLabel");
                    SMOKE_CHECK2("M1", 73305, msg, msg->property("textFormat").toInt() == Qt::PlainText,
                        "V-06: quitConfirmMessageLabel must use Text.PlainText");
                } },
                { "settings", [](const DispatchCtx& d) {
                    auto* sw = d.window->findChild<QQuickWindow*>(QStringLiteral("settingsWindow"));
                    SMOKE_CHECK_VISIBLE("M1", 34, sw, "settingsWindow not visible");
                    QObject* dl_btn = child_object(sw, "downloadResticButton");
                    SMOKE_CHECK_VISIBLE("M1", 35, dl_btn, "Download restic button must be offered while restic is unusable");
                    SMOKE_CHECK_ENABLED("M1", 157, dl_btn, "Download restic button must be enabled while restic is unusable");
                    d.screenshot_target = sw;
                } },
                { "destinations-empty", [](const DispatchCtx& d) {
                    scene_destinations_empty({d.window, d.backend, d.top_nav, d.warnings, d.out_path});
                    d.finished = true;
                } },
                { "e2e-wizard-backup", [](const DispatchCtx& d) {
                    scene_e2e_wizard_backup({d.window, d.backend, d.top_nav, d.warnings, d.out_path});
                    d.finished = true;
                } },
                { "e2e-first-backup", [](const DispatchCtx& d) {
                    scene_e2e_first_backup({d.window, d.backend, d.top_nav, d.warnings, d.out_path});
                    d.finished = true;
                } },
                { "e2e-edit-reinit-and-nested-wizard", [](const DispatchCtx& d) {
                    scene_e2e_edit_reinit({d.window, d.backend, d.top_nav, d.warnings, d.out_path});
                    d.finished = true;
                } },
                { "keyboard-navigation", [](const DispatchCtx& d) {
                    scene_keyboard_navigation({d.window, d.backend, d.top_nav, d.warnings, d.out_path});
                    d.finished = true;
                } },
            };

            bool finished = false;
            const DispatchCtx ctx{engine, window, backend, top_nav, warnings, scen, out_path, lang, since_load->elapsed(), screenshot_target, finished};
            if (auto* fn = find_scenario_by_prefix(kPrefixDispatch, scen)) {
                fn(ctx);
            } else if (auto* fn = find_scenario(kExactDispatch, scen)) {
                fn(ctx);
            }
            if (!finished) {
                smoke_finish("M1", nullptr, screenshot_target, out_path);
            }
    });
}

} // namespace kestic::smoke
