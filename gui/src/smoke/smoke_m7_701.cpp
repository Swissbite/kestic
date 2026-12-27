// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"

#include <QAbstractItemModel>
#include <QCoreApplication>
#include <QFile>
#include <QMetaMethod>
#include <QMetaObject>
#include <QQuickItem>
#include <QQuickWindow>
#include <QSignalSpy>
#include <QTest>
#include <QVariant>

extern "C" void kestic_smoke_simulate_offline_drive(const char* backup_id, const char* drive_name);
extern "C" bool kestic_smoke_daemon_listening();

namespace kestic::smoke {

namespace {

using m3::loc;

int stale_state_checks(
    QQuickWindow* w,
    QObject* backend,
    const QString& out_path,
    const QString& lang)
{
    CHECK(wait_until([&] { return child_item(w, "overviewPage") != nullptr; }, 5000),
          "overviewPage missing");
    CHECK(backend != nullptr, "appBackend missing");
    CHECK(wait_until([&] {
        return backend->property("daemon_reachable").toBool()
            && backend->property("backups_count").toInt() == 1;
    }, 10000), "initial daemon state with 1 backup did not arrive");

    const QString headline_before = backend->property("overall_headline").toString();
    CHECK(!headline_before.isEmpty(), "overall_headline should be non-empty before disconnect");

    CHECK(wait_until([&] { return kestic_smoke_daemon_listening(); }, 5000),
          "background signal listener did not subscribe to NameOwnerChanged");
    QMetaObject::invokeMethod(backend, "confirmQuit");
    CHECK(wait_until([&] {
        return !backend->property("daemon_reachable").toBool()
            && backend->property("blocking_kind").toString() == QLatin1String("daemon_unreachable");
    }, 10000), "AC-M7-701-1: daemon_unreachable did not arrive after ConfirmQuit");

    CHECK(backend->property("backups_count").toInt() == 1,
          "AC-M7-701-1(a): cached backups_count must remain 1 instead of being wiped");
    CHECK(!backend->property("daemon_usable").toBool(),
          "Issue #732 (#701): daemon_usable must be false while unreachable");
    CHECK_EQ(backend->property("overall_headline").toString(), headline_before,
             "AC-M7-701-1(a): cached overall_headline must remain readable");

    const QString msg = backend->property("blocking_message").toString();
    const QString expected_marker = loc(lang, "As of:", "Stand:");
    CHECK(msg.contains(expected_marker),
          "AC-M7-701-1(b): blocking_message missing 'As of:' / 'Stand:'");

    QQuickItem* banner = child_item(w, "blockingStatusBanner");
    CHECK(banner != nullptr && banner->isVisible(),
          "AC-M7-701-1(b): blockingStatusBanner must be visible");
    CHECK(wait_until([&] { return banner->opacity() >= 1.0; }, 2000),
          "blockingStatusBanner did not finish fading in");

    if (!out_path.isEmpty()) {
        CHECK_RC(shot(w, out_path));
    }
    return 0;
}

int offline_drive_checks(
    QQuickWindow* w,
    QObject* backend,
    const QString& out_path,
    const QString& lang)
{
    const QString backup_id = qEnvironmentVariable("KESTIC_SMOKE_BACKUP_ID");
    CHECK(!backup_id.isEmpty(), "KESTIC_SMOKE_BACKUP_ID not set");
    CHECK(wait_until([&] { return child_item(w, "overviewPage") != nullptr; }, 5000),
          "overviewPage missing");
    CHECK(backend != nullptr, "appBackend missing");
    CHECK(wait_until([&] {
        return backend->property("daemon_reachable").toBool()
            && backend->property("backups_count").toInt() == 1;
    }, 10000), "daemon state did not arrive");

    // Open Restore tab and load the real snapshots first (in narrow mode, click the backup row).
    QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, 4));
    QQuickItem* snap_page = nullptr;
    if (!wait_until([&] {
            finish_incubation(w);
            snap_page = child_item(w, "restoreSnapshotsPage");
            return snap_page != nullptr;
        }, 2000)) {
        CHECK(tab_to(w, "restoreBackupListItem", 25) != nullptr,
              "Tab did not reach restoreBackupListItem");
        send_key(w, Qt::Key_Return);
    }
    CHECK(wait_until([&] {
        snap_page = child_item(w, "restoreSnapshotsPage");
        return snap_page != nullptr && !backend->property("restore_snapshots_loading").toBool();
    }, 10000), "restoreSnapshotsPage did not load");

    QQuickItem* list = child_item(w, "restoreSnapshotsListView");
    CHECK(wait_until([&] {
        return list != nullptr && list->property("count").toInt() >= 1;
    }, 10000), "initial snapshots did not load");
    const int initial_count = list->property("count").toInt();

    // Simulate unplugging the removable drive under /media/user/USB-Disk/repo.
    const QByteArray bid_utf8 = backup_id.toUtf8();
    kestic_smoke_simulate_offline_drive(bid_utf8.constData(), "USB-Disk");

    CHECK(wait_until([&] {
        return backend->property("restore_snapshots_stale").toBool()
            && backend->property("restore_snapshots_error_kind").toString() == QLatin1String("destination_unreachable");
    }, 5000), "AC-M7-701-2: stale offline drive state did not apply");

    const QString expected_banner = loc(
        lang,
        "Plug in drive \u2018USB-Disk\u2019 to see the snapshots",
        "Laufwerk \u201EUSB-Disk\u201C einstecken, um die Snapshots zu sehen");
    CHECK_EQ(backend->property("restore_snapshots_error").toString(), expected_banner,
             "AC-M7-701-2(a): offline drive banner text");
    CHECK_EQ(backend->property("restore_snapshots_error_icon").toString(),
             QStringLiteral("drive-removable-media"),
             "AC-M7-701-2(a): offline drive banner icon");

    CHECK(list->property("count").toInt() == initial_count,
          "AC-M7-701-2(b): last-known snapshot list must remain visible");
    CHECK(!list->isEnabled(),
          "AC-M7-701-2(b): stale snapshot list must be disabled");
    CHECK(qFuzzyCompare(list->opacity(), 0.55),
          "AC-M7-701-2(b): stale snapshot list must have opacity 0.55");

    QQuickItem* stale_label = child_item(w, "restoreSnapshotsStaleMarker");
    CHECK(stale_label != nullptr && stale_label->isVisible(),
          "AC-M7-701-2(b): restoreSnapshotsStaleMarker must be visible");
    QObject* delete_act = child_object(w, "restoreDeleteSnapshotsAction");
    CHECK(delete_act != nullptr && !delete_act->property("enabled").toBool(),
          "AC-M7-701-2(b): restoreDeleteSnapshotsAction must be disabled while stale");
    QObject* compare_act = child_object(w, "restoreCompareAction");
    CHECK(compare_act != nullptr && !compare_act->property("enabled").toBool(),
          "AC-M7-701-2(b): restoreCompareAction must be disabled while stale");
    QObject* mount_act = child_object(w, "restoreMountAction");
    CHECK(mount_act != nullptr && !mount_act->property("enabled").toBool(),
          "Issue #732 (#701): restoreMountAction must be disabled while stale");
    const QString marker_prefix = loc(lang, "As of:", "Stand:");
    CHECK(stale_label->property("text").toString().contains(marker_prefix),
          "AC-M7-701-2(b): stale marker must show 'As of:' / 'Stand:'");

    if (!out_path.isEmpty()) {
        CHECK_RC(shot(w, out_path));
    }
    return 0;
}

int tray_toggle_checks(QQuickWindow* w, QObject* backend, const QString& out_path)
{
    const QString step_dir = qEnvironmentVariable("KESTIC_SMOKE_TRAY_DIR");
    CHECK(!step_dir.isEmpty(), "KESTIC_SMOKE_TRAY_DIR not set");
    CHECK(wait_until([&] {
        return backend->property("daemon_reachable").toBool()
            && child_item(w, "overviewPage") != nullptr;
    }, 10000), "GUI not ready");
    CHECK(w->isVisible(), "window must start visible");

    // Signal Rust test that GUI is ready and visible.
    {
        QFile f(step_dir + QLatin1String("/ready"));
        CHECK(f.open(QIODevice::WriteOnly), "write ready marker");
    }

    // (b) Visible -> ToggleWindowRequested hides window.
    CHECK(wait_until([&] { return !w->isVisible(); }, 5000),
          "AC-M7-701-3(b): ToggleWindowRequested did not hide visible window");
    {
        QFile f(step_dir + QLatin1String("/hidden"));
        CHECK(f.open(QIODevice::WriteOnly), "write hidden marker");
    }

    // (c) Hidden -> ToggleWindowRequested shows window.
    CHECK(wait_until([&] { return w->isVisible(); }, 5000),
          "AC-M7-701-3(c): ToggleWindowRequested did not show hidden window");

    // (c) Minimized -> ToggleWindowRequested restores window.
    w->showMinimized();
    CHECK(wait_until([&] { return w->visibility() == QWindow::Minimized; }, 2000),
          "window did not minimize");
    {
        QFile f(step_dir + QLatin1String("/minimized"));
        CHECK(f.open(QIODevice::WriteOnly), "write minimized marker");
    }
    CHECK(wait_until([&] {
        return w->isVisible() && w->visibility() != QWindow::Minimized;
    }, 5000), "AC-M7-701-3(c): ToggleWindowRequested did not restore minimized window");

    // (d) Hidden -> ShowWindowRequested («Open Kestic») always shows window.
    w->hide();
    CHECK(wait_until([&] { return !w->isVisible(); }, 2000), "window did not hide");
    {
        QFile f(step_dir + QLatin1String("/show_check"));
        CHECK(f.open(QIODevice::WriteOnly), "write show_check marker");
    }
    CHECK(wait_until([&] { return w->isVisible(); }, 5000),
          "AC-M7-701-3(d): ShowWindowRequested did not show hidden window");

    // (d) Visible -> ShowWindowRequested («Open Kestic») keeps window visible (does not toggle).
    {
        QFile f(step_dir + QLatin1String("/show_visible_check"));
        CHECK(f.open(QIODevice::WriteOnly), "write show_visible_check marker");
    }
    QTest::qWait(300);
    CHECK(w->isVisible(),
          "AC-M7-701-3(d): ShowWindowRequested must keep visible window open");

    // (d) Minimized -> ShowWindowRequested («Open Kestic») restores minimized window.
    w->showMinimized();
    CHECK(wait_until([&] { return w->visibility() == QWindow::Minimized; }, 2000),
          "window did not minimize before ShowWindowRequested");
    {
        QFile f(step_dir + QLatin1String("/show_minimized_check"));
        CHECK(f.open(QIODevice::WriteOnly), "write show_minimized_check marker");
    }
    CHECK(wait_until([&] {
        return w->isVisible() && w->visibility() != QWindow::Minimized;
    }, 5000), "Issue #732 (#701): ShowWindowRequested did not restore minimized window");

    // Minimized -> QuitConfirmationRequested restores minimized window and opens dialog.
    w->showMinimized();
    CHECK(wait_until([&] { return w->visibility() == QWindow::Minimized; }, 2000),
          "window did not minimize before QuitConfirmationRequested");
    CHECK(QMetaObject::invokeMethod(backend, "quitConfirmationRequested",
                                    Q_ARG(bool, false), Q_ARG(QString, QString())),
          "failed to emit quitConfirmationRequested");
    CHECK(wait_until([&] {
        return w->isVisible() && w->visibility() != QWindow::Minimized;
    }, 5000), "Issue #732 (#701): QuitConfirmationRequested did not restore minimized window");
    QObject* dlg = child_object(w, "quitConfirmDialog");
    CHECK(dlg != nullptr && wait_until([&] { return dlg->property("visible").toBool(); }, 2000),
          "Issue #732 (#701): quitConfirmDialog did not open");
    QMetaObject::invokeMethod(dlg, "close");
    CHECK(wait_until([&] { return !dlg->property("visible").toBool(); }, 2000),
          "quitConfirmDialog did not finish closing");

    // Issue #732 (#692): DestinationDraft.loadPrefill must preserve setupMode="connect" in
    // non-expert mode without forcedConnectMode, while subsequent user location edits reset it.
    QObject* draft = create_in_window(
        w, "import net.daester.kestic 1.0\nDestinationDraft { appBackend: root.backendRef }");
    CHECK(draft != nullptr, "DestinationDraft failed to instantiate");
    CHECK(!backend->property("expert_mode").toBool()
              && !draft->property("forcedConnectMode").toBool(),
          "precondition: non-expert mode and forcedConnectMode=false");
    QVariantMap prefill;
    prefill.insert(QStringLiteral("kind"), QStringLiteral("sftp"));
    prefill.insert(QStringLiteral("typeCard"), QStringLiteral("sftp"));
    prefill.insert(QStringLiteral("setupMode"), QStringLiteral("connect"));
    prefill.insert(QStringLiteral("name"), QStringLiteral("MyNAS"));
    prefill.insert(QStringLiteral("host"), QStringLiteral("nas.example.com"));
    prefill.insert(QStringLiteral("port"), QStringLiteral("22"));
    prefill.insert(QStringLiteral("username"), QStringLiteral("anna"));
    prefill.insert(QStringLiteral("sftpPath"), QStringLiteral("backups"));
    CHECK(QMetaObject::invokeMethod(draft, "loadPrefill", Q_ARG(QVariant, prefill)),
          "loadPrefill invocation failed");
    CHECK_EQ(draft->property("setupMode").toString(), QStringLiteral("connect"),
             "Issue #732 (#692): loadPrefill clobbered setupMode back to init");
    CHECK_EQ(draft->property("name").toString(), QStringLiteral("MyNAS"),
             "Issue #732 (#692): loadPrefill clobbered name");
    CHECK_EQ(draft->property("host").toString(), QStringLiteral("nas.example.com"),
             "Issue #732 (#692): loadPrefill host mismatch");
    draft->setProperty("host", QStringLiteral("other.example.com"));
    CHECK_EQ(draft->property("setupMode").toString(), QStringLiteral("init"),
             "Issue #732 (#692): user location edit should reset setupMode to init");
    draft->deleteLater();

    if (!out_path.isEmpty()) {
        CHECK_RC(shot(w, out_path));
    }
    return 0;
}

int issue_732_checks(QQuickWindow* w, QObject* backend, const QString& out_path)
{
    const QString sftp_dest_id = qEnvironmentVariable("KESTIC_SMOKE_SFTP_DEST_ID");
    const QString backup_id = qEnvironmentVariable("KESTIC_SMOKE_BACKUP_ID");
    const QString active_run_id = qEnvironmentVariable("KESTIC_SMOKE_RUN_ID");
    CHECK3(!sftp_dest_id.isEmpty(), !backup_id.isEmpty(), !active_run_id.isEmpty(),
           "KESTIC_SMOKE_SFTP_DEST_ID, KESTIC_SMOKE_BACKUP_ID, or KESTIC_SMOKE_RUN_ID missing");
    CHECK(wait_until([&] {
        return backend != nullptr
            && backend->property("daemon_reachable").toBool()
            && backend->property("daemon_usable").toBool()
            && child_item(w, "overviewPage") != nullptr;
    }, 10000), "GUI did not reach ready state for issue #732 checks");

    // 1. DestinationsPage: SFTP maps to "network-server", Local maps to "folder".
    a11y::switch_tab(w, 2);
    QQuickItem* dest_list = nullptr;
    CHECK(wait_until([&] {
        finish_incubation(w);
        dest_list = child_item(w, "destinationsListView");
        if (!child_item(w, "destinationsListPage") || !dest_list) {
            return false;
        }
        auto* content = dest_list->property("contentItem").value<QQuickItem*>();
        if (!content) {
            return false;
        }
        int found = 0;
        const auto children = content->childItems();
        for (QQuickItem* item : children) {
            if (item && item->objectName() == QLatin1String("destinationListItem")) {
                ++found;
            }
        }
        return found == 2;
    }, 5000), "destinationsListPage or 2 destinationListItem delegates did not appear");
    bool saw_sftp = false;
    bool saw_local = false;
    auto* dest_content = dest_list->property("contentItem").value<QQuickItem*>();
    const auto dest_rows = dest_content ? dest_content->childItems() : QList<QQuickItem*>();
    for (QQuickItem* row : dest_rows) {
        if (!row || row->objectName() != QLatin1String("destinationListItem")) {
            continue;
        }
        const QString kind = row->property("kindName").toString();
        QQuickItem* icon = child_item(row, "destinationRowIcon");
        CHECK(icon != nullptr, "destinationRowIcon missing in destinationListItem");
        const QString src = icon->property("source").toString();
        if (kind == QLatin1String("sftp")) {
            CHECK_EQ(src, QStringLiteral("network-server"),
                     "Issue #732: SFTP destination must use network-server icon");
            saw_sftp = true;
        } else if (kind == QLatin1String("local")) {
            CHECK_EQ(src, QStringLiteral("folder"),
                     "Issue #732: Local destination must use folder icon");
            saw_local = true;
        }
    }
    CHECK2(saw_sftp, saw_local, "expected both sftp and local destination rows");
    if (!out_path.isEmpty()) {
        CHECK_RC(shot(w, out_path));
    }

    // 2. BackupDetailPage: errorAction === "unlock_repository" navigates to DestinationDetailPage.
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, backup_id));
    CHECK(wait_until([&] {
        finish_incubation(w);
        return child_item(w, "backupDetailPage") != nullptr
            && child_object(w, "backupErrorRecoveryAction") != nullptr;
    }, 5000), "backupDetailPage or backupErrorRecoveryAction did not appear");
    QObject* recovery_act = child_object(w, "backupErrorRecoveryAction");
    CHECK(recovery_act != nullptr && recovery_act->property("visible").toBool()
              && recovery_act->property("enabled").toBool(),
          "Issue #732: backupErrorRecoveryAction must be visible and enabled while reachable");
    QMetaObject::invokeMethod(recovery_act, "trigger");
    CHECK(wait_until([&] {
        finish_incubation(w);
        QQuickItem* dd = child_item(w, "destinationDetailPage");
        return dd != nullptr && dd->property("destinationId").toString() == sftp_dest_id;
    }, 5000), "Issue #732: unlock_repository action did not open destinationDetailPage");

    // 3. Active RunDetailPage stops polling when daemon disconnects.
    QMetaObject::invokeMethod(w, "openRunDetailById", Q_ARG(QVariant, active_run_id));
    CHECK(wait_until([&] {
        finish_incubation(w);
        QQuickItem* rd = child_item(w, "runDetailPage");
        return rd != nullptr && !rd->property("detailLoading").toBool()
            && backend->property("selected_run_id").toString() == active_run_id;
    }, 5000), "runDetailPage did not load active run");
    QQuickItem* rd = child_item(w, "runDetailPage");
    QObject* tab_bar = lookup<QObject>(w, "runDetailTabBar");
    QObject* timer = lookup<QObject>(w, "activeLogRefreshTimer");
    CHECK3(rd != nullptr, tab_bar != nullptr, timer != nullptr,
           "runDetailPage controls missing");
    tab_bar->setProperty("currentIndex", 1);
    CHECK(wait_until([&] {
        return rd->property("isRunActive").toBool() && timer->property("running").toBool();
    }, 3000), "active run timer did not start on Log tab");

    CHECK(wait_until([&] { return kestic_smoke_daemon_listening(); }, 5000),
          "background signal listener not subscribed");
    QMetaObject::invokeMethod(backend, "confirmQuit");
    CHECK(wait_until([&] {
        return !backend->property("daemon_reachable").toBool()
            && !backend->property("daemon_usable").toBool();
    }, 10000), "daemon did not become unreachable after confirmQuit");
    CHECK2(!rd->property("isRunActive").toBool(), !timer->property("running").toBool(),
           "Issue #732: RunDetailPage activeLogRefreshTimer must stop when daemon is unreachable");

    // 4. BackupDetailPage error recovery action is disabled while unreachable.
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, backup_id));
    CHECK(wait_until([&] {
        finish_incubation(w);
        return child_item(w, "backupDetailPage") != nullptr
            && child_object(w, "backupErrorRecoveryAction") != nullptr;
    }, 5000), "backupDetailPage did not reopen while unreachable");
    QObject* recovery_stale = child_object(w, "backupErrorRecoveryAction");
    CHECK(recovery_stale != nullptr && !recovery_stale->property("enabled").toBool(),
          "Issue #732: backupErrorRecoveryAction must be disabled while daemon is unreachable");

    // 5. SettingsDialog: applyResticSourceAction disabled and Enter in customResticPathField blocked.
    finish_incubation(w);
    QMetaObject::invokeMethod(w, "openSettingsWindow");
    auto* settings_win = w->findChild<QQuickWindow*>(QStringLiteral("settingsWindow"));
    CHECK(settings_win != nullptr
              && wait_until([&] { return settings_win->isVisible() && settings_win->height() > 0; }, 3000),
          "settingsWindow did not open");
    QTest::qWait(50);
    QObject* source_dlg = child_object(settings_win, "resticSourceDialog");
    QObject* apply_act = child_object(settings_win, "applyResticSourceAction");
    QQuickItem* custom_field = child_item(settings_win, "customResticPathField");
    CHECK3(source_dlg != nullptr, apply_act != nullptr, custom_field != nullptr,
           "resticSourceDialog controls missing");
    settings_win->setProperty("pendingProviderKind", QStringLiteral("custom"));
    settings_win->setProperty("pendingCustomPath", QStringLiteral("/usr/bin/restic"));
    QMetaObject::invokeMethod(source_dlg, "open");
    CHECK(wait_until([&] { return source_dlg->property("opened").toBool(); }, 2000),
          "resticSourceDialog did not open");
    CHECK(!apply_act->property("enabled").toBool(),
          "Issue #732: applyResticSourceAction must be disabled while daemon is unreachable");
    CHECK(backend->property("last_action_error").toString().isEmpty(),
          "precondition: last_action_error must be empty before customResticPathField Enter");
    const int sig_idx = backend->metaObject()->indexOfSignal("daemonCallDone(int,bool,QString)");
    CHECK(sig_idx >= 0, "daemonCallDone signal missing on appBackend");
    QSignalSpy daemon_calls(backend, backend->metaObject()->method(sig_idx));
    CHECK(daemon_calls.isValid(), "QSignalSpy on daemonCallDone must be valid");
    QMetaObject::invokeMethod(custom_field, "accepted");
    QTest::qWait(200);
    CHECK3(source_dlg->property("opened").toBool(),
           daemon_calls.isEmpty(),
           backend->property("last_action_error").toString().isEmpty(),
           "Issue #732: pressing Enter in customResticPathField must not dispatch a daemon call while unreachable");
    QMetaObject::invokeMethod(source_dlg, "close");
    CHECK(wait_until([&] { return !source_dlg->property("visible").toBool(); }, 2000),
          "resticSourceDialog did not close");
    settings_win->close();
    CHECK(wait_until([&] { return !settings_win->isVisible(); }, 2000),
          "settingsWindow did not close");

    return 0;
}

} // namespace

void run_m7_701_stale_state_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang)
{
    const int rc = stale_state_checks(w, backend, out_path, lang);
    if (rc != 0) {
        smoke_fail("M7-701", QStringLiteral("stale state check failed"));
        return;
    }
    smoke_finish("M7-701", warnings.get());
}

void run_m7_701_offline_drive_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang)
{
    const int rc = offline_drive_checks(w, backend, out_path, lang);
    if (rc != 0) {
        smoke_fail("M7-701", QStringLiteral("offline drive check failed"));
        return;
    }
    smoke_finish("M7-701", warnings.get());
}

void run_m7_701_tray_toggle_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& /*lang*/)
{
    const int rc = tray_toggle_checks(w, backend, out_path);
    if (rc != 0) {
        smoke_fail("M7-701", QStringLiteral("tray toggle check failed"));
        return;
    }
    smoke_finish("M7-701", warnings.get());
}

void run_m7_701_issue_732_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& /*lang*/)
{
    const int rc = issue_732_checks(w, backend, out_path);
    if (rc != 0) {
        smoke_fail("M7-701", QStringLiteral("issue 732 regression check failed"));
        return;
    }
    smoke_finish("M7-701", warnings.get());
}

} // namespace kestic::smoke
