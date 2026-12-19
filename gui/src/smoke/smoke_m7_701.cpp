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
#include <QMetaObject>
#include <QQuickItem>
#include <QQuickWindow>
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
    CHECK(70101, wait_until([&] { return child_item(w, "overviewPage") != nullptr; }, 5000),
          "overviewPage missing");
    CHECK(70102, backend != nullptr, "appBackend missing");
    CHECK(70103, wait_until([&] {
        return backend->property("daemon_reachable").toBool()
            && backend->property("backups_count").toInt() == 1;
    }, 10000), "initial daemon state with 1 backup did not arrive");

    const QString headline_before = backend->property("overall_headline").toString();
    CHECK(70104, !headline_before.isEmpty(), "overall_headline should be non-empty before disconnect");

    CHECK(70112, wait_until([&] { return kestic_smoke_daemon_listening(); }, 5000),
          "background signal listener did not subscribe to NameOwnerChanged");
    QMetaObject::invokeMethod(backend, "confirmQuit");
    CHECK(70105, wait_until([&] {
        return !backend->property("daemon_reachable").toBool()
            && backend->property("blocking_kind").toString() == QLatin1String("daemon_unreachable");
    }, 10000), "AC-M7-701-1: daemon_unreachable did not arrive after ConfirmQuit");

    CHECK(70106, backend->property("backups_count").toInt() == 1,
          "AC-M7-701-1(a): cached backups_count must remain 1 instead of being wiped");
    CHECK(70113, !backend->property("daemon_usable").toBool(),
          "Issue #732 (#701): daemon_usable must be false while unreachable");
    CHECK_EQ(70107, backend->property("overall_headline").toString(), headline_before,
             "AC-M7-701-1(a): cached overall_headline must remain readable");

    const QString msg = backend->property("blocking_message").toString();
    const QString expected_marker = loc(lang, "As of:", "Stand:");
    CHECK(70108, msg.contains(expected_marker),
          "AC-M7-701-1(b): blocking_message missing 'As of:' / 'Stand:'");

    QQuickItem* banner = child_item(w, "blockingStatusBanner");
    CHECK(70109, banner != nullptr && banner->isVisible(),
          "AC-M7-701-1(b): blockingStatusBanner must be visible");
    CHECK(70110, wait_until([&] { return banner->opacity() >= 1.0; }, 2000),
          "blockingStatusBanner did not finish fading in");

    if (!out_path.isEmpty()) {
        CHECK_RC(shot(w, out_path, 70111));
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
    CHECK(70120, !backup_id.isEmpty(), "KESTIC_SMOKE_BACKUP_ID not set");
    CHECK(70121, wait_until([&] { return child_item(w, "overviewPage") != nullptr; }, 5000),
          "overviewPage missing");
    CHECK(70122, backend != nullptr, "appBackend missing");
    CHECK(70123, wait_until([&] {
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
        CHECK(70135, tab_to(w, "restoreBackupListItem", 25) != nullptr,
              "Tab did not reach restoreBackupListItem");
        send_key(w, Qt::Key_Return);
    }
    CHECK(70124, wait_until([&] {
        snap_page = child_item(w, "restoreSnapshotsPage");
        return snap_page != nullptr && !backend->property("restore_snapshots_loading").toBool();
    }, 10000), "restoreSnapshotsPage did not load");

    QQuickItem* list = child_item(w, "restoreSnapshotsListView");
    CHECK(70125, wait_until([&] {
        return list != nullptr && list->property("count").toInt() >= 1;
    }, 10000), "initial snapshots did not load");
    const int initial_count = list->property("count").toInt();

    // Simulate unplugging the removable drive under /media/user/USB-Disk/repo.
    const QByteArray bid_utf8 = backup_id.toUtf8();
    kestic_smoke_simulate_offline_drive(bid_utf8.constData(), "USB-Disk");

    CHECK(70126, wait_until([&] {
        return backend->property("restore_snapshots_stale").toBool()
            && backend->property("restore_snapshots_error_kind").toString() == QLatin1String("destination_unreachable");
    }, 5000), "AC-M7-701-2: stale offline drive state did not apply");

    const QString expected_banner = loc(
        lang,
        "Plug in drive \u2018USB-Disk\u2019 to see the snapshots",
        "Laufwerk \u201EUSB-Disk\u201C einstecken, um die Snapshots zu sehen");
    CHECK_EQ(70127, backend->property("restore_snapshots_error").toString(), expected_banner,
             "AC-M7-701-2(a): offline drive banner text");
    CHECK_EQ(70128, backend->property("restore_snapshots_error_icon").toString(),
             QStringLiteral("drive-removable-media"),
             "AC-M7-701-2(a): offline drive banner icon");

    CHECK(70129, list->property("count").toInt() == initial_count,
          "AC-M7-701-2(b): last-known snapshot list must remain visible");
    CHECK(70130, !list->isEnabled(),
          "AC-M7-701-2(b): stale snapshot list must be disabled");
    CHECK(70131, qFuzzyCompare(list->opacity(), 0.55),
          "AC-M7-701-2(b): stale snapshot list must have opacity 0.55");

    QQuickItem* stale_label = child_item(w, "restoreSnapshotsStaleMarker");
    CHECK(70132, stale_label != nullptr && stale_label->isVisible(),
          "AC-M7-701-2(b): restoreSnapshotsStaleMarker must be visible");
    QObject* delete_act = child_object(w, "restoreDeleteSnapshotsAction");
    CHECK(70136, delete_act != nullptr && !delete_act->property("enabled").toBool(),
          "AC-M7-701-2(b): restoreDeleteSnapshotsAction must be disabled while stale");
    QObject* compare_act = child_object(w, "restoreCompareAction");
    CHECK(70137, compare_act != nullptr && !compare_act->property("enabled").toBool(),
          "AC-M7-701-2(b): restoreCompareAction must be disabled while stale");
    QObject* mount_act = child_object(w, "restoreMountAction");
    CHECK(70138, mount_act != nullptr && !mount_act->property("enabled").toBool(),
          "Issue #732 (#701): restoreMountAction must be disabled while stale");
    const QString marker_prefix = loc(lang, "As of:", "Stand:");
    CHECK(70133, stale_label->property("text").toString().contains(marker_prefix),
          "AC-M7-701-2(b): stale marker must show 'As of:' / 'Stand:'");

    if (!out_path.isEmpty()) {
        CHECK_RC(shot(w, out_path, 70134));
    }
    return 0;
}

int tray_toggle_checks(QQuickWindow* w, QObject* backend, const QString& out_path)
{
    const QString step_dir = qEnvironmentVariable("KESTIC_SMOKE_TRAY_DIR");
    CHECK(70140, !step_dir.isEmpty(), "KESTIC_SMOKE_TRAY_DIR not set");
    CHECK(70141, wait_until([&] {
        return backend->property("daemon_reachable").toBool()
            && child_item(w, "overviewPage") != nullptr;
    }, 10000), "GUI not ready");
    CHECK(70142, w->isVisible(), "window must start visible");

    // Signal Rust test that GUI is ready and visible.
    {
        QFile f(step_dir + QLatin1String("/ready"));
        CHECK(70143, f.open(QIODevice::WriteOnly), "write ready marker");
    }

    // (b) Visible -> ToggleWindowRequested hides window.
    CHECK(70144, wait_until([&] { return !w->isVisible(); }, 5000),
          "AC-M7-701-3(b): ToggleWindowRequested did not hide visible window");
    {
        QFile f(step_dir + QLatin1String("/hidden"));
        CHECK(70145, f.open(QIODevice::WriteOnly), "write hidden marker");
    }

    // (c) Hidden -> ToggleWindowRequested shows window.
    CHECK(70146, wait_until([&] { return w->isVisible(); }, 5000),
          "AC-M7-701-3(c): ToggleWindowRequested did not show hidden window");

    // (c) Minimized -> ToggleWindowRequested restores window.
    w->showMinimized();
    CHECK(70147, wait_until([&] { return w->visibility() == QWindow::Minimized; }, 2000),
          "window did not minimize");
    {
        QFile f(step_dir + QLatin1String("/minimized"));
        CHECK(70148, f.open(QIODevice::WriteOnly), "write minimized marker");
    }
    CHECK(70149, wait_until([&] {
        return w->isVisible() && w->visibility() != QWindow::Minimized;
    }, 5000), "AC-M7-701-3(c): ToggleWindowRequested did not restore minimized window");

    // (d) Hidden -> ShowWindowRequested («Open Kestic») always shows window.
    w->hide();
    CHECK(70150, wait_until([&] { return !w->isVisible(); }, 2000), "window did not hide");
    {
        QFile f(step_dir + QLatin1String("/show_check"));
        CHECK(70151, f.open(QIODevice::WriteOnly), "write show_check marker");
    }
    CHECK(70152, wait_until([&] { return w->isVisible(); }, 5000),
          "AC-M7-701-3(d): ShowWindowRequested did not show hidden window");

    // (d) Visible -> ShowWindowRequested («Open Kestic») keeps window visible (does not toggle).
    {
        QFile f(step_dir + QLatin1String("/show_visible_check"));
        CHECK(70154, f.open(QIODevice::WriteOnly), "write show_visible_check marker");
    }
    QTest::qWait(300);
    CHECK(70155, w->isVisible(),
          "AC-M7-701-3(d): ShowWindowRequested must keep visible window open");

    // (d) Minimized -> ShowWindowRequested («Open Kestic») restores minimized window.
    w->showMinimized();
    CHECK(70156, wait_until([&] { return w->visibility() == QWindow::Minimized; }, 2000),
          "window did not minimize before ShowWindowRequested");
    {
        QFile f(step_dir + QLatin1String("/show_minimized_check"));
        CHECK(70157, f.open(QIODevice::WriteOnly), "write show_minimized_check marker");
    }
    CHECK(70158, wait_until([&] {
        return w->isVisible() && w->visibility() != QWindow::Minimized;
    }, 5000), "Issue #732 (#701): ShowWindowRequested did not restore minimized window");

    // Minimized -> QuitConfirmationRequested restores minimized window and opens dialog.
    w->showMinimized();
    CHECK(70159, wait_until([&] { return w->visibility() == QWindow::Minimized; }, 2000),
          "window did not minimize before QuitConfirmationRequested");
    CHECK(70160,
          QMetaObject::invokeMethod(backend, "quitConfirmationRequested",
                                    Q_ARG(bool, false), Q_ARG(QString, QString())),
          "failed to emit quitConfirmationRequested");
    CHECK(70161, wait_until([&] {
        return w->isVisible() && w->visibility() != QWindow::Minimized;
    }, 5000), "Issue #732 (#701): QuitConfirmationRequested did not restore minimized window");
    if (QObject* dlg = child_object(w, "quitConfirmDialog")) {
        CHECK(70169, wait_until([&] { return dlg->property("visible").toBool(); }, 2000),
              "Issue #732 (#701): quitConfirmDialog did not open");
        QMetaObject::invokeMethod(dlg, "close");
        CHECK(70170, wait_until([&] { return !dlg->property("visible").toBool(); }, 2000),
              "quitConfirmDialog did not finish closing");
    }

    // Issue #732 (#692): DestinationDraft.loadPrefill must preserve setupMode="connect" in
    // non-expert mode without forcedConnectMode, while subsequent user location edits reset it.
    QObject* draft = create_in_window(
        w, "import net.daester.kestic 1.0\nDestinationDraft { appBackend: root.backendRef }");
    CHECK(70162, draft != nullptr, "DestinationDraft failed to instantiate");
    CHECK(70163, !backend->property("expert_mode").toBool()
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
    CHECK(70164, QMetaObject::invokeMethod(draft, "loadPrefill", Q_ARG(QVariant, prefill)),
          "loadPrefill invocation failed");
    CHECK_EQ(70165, draft->property("setupMode").toString(), QStringLiteral("connect"),
             "Issue #732 (#692): loadPrefill clobbered setupMode back to init");
    CHECK_EQ(70166, draft->property("name").toString(), QStringLiteral("MyNAS"),
             "Issue #732 (#692): loadPrefill clobbered name");
    CHECK_EQ(70167, draft->property("host").toString(), QStringLiteral("nas.example.com"),
             "Issue #732 (#692): loadPrefill host mismatch");
    draft->setProperty("host", QStringLiteral("other.example.com"));
    CHECK_EQ(70168, draft->property("setupMode").toString(), QStringLiteral("init"),
             "Issue #732 (#692): user location edit should reset setupMode to init");
    draft->deleteLater();

    if (!out_path.isEmpty()) {
        CHECK_RC(shot(w, out_path, 70153));
    }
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
        smoke_fail("M7-701", rc, QStringLiteral("stale state check failed"));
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
        smoke_fail("M7-701", rc, QStringLiteral("offline drive check failed"));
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
        smoke_fail("M7-701", rc, QStringLiteral("tray toggle check failed"));
        return;
    }
    smoke_finish("M7-701", warnings.get());
}

} // namespace kestic::smoke
