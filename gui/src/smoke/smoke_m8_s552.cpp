// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"

#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QMetaObject>
#include <QPointer>
#include <QQuickItem>
#include <QQuickWindow>
#include <QSignalSpy>
#include <QVariant>

namespace kestic::smoke {

namespace {

bool wait_action_ready(QObject* backend, QObject* action)
{
    const QPointer<QObject> guarded(action);
    return wait_until([&] {
        return !backend->property("mount_busy").toBool()
            && !guarded.isNull()
            && guarded->property("enabled").toBool();
    }, 5000);
}

int mount_checks(
    QQuickWindow* w,
    QObject* backend,
    const QString& out_path,
    const QString& lang)
{
    CHECK(24801, wait_until([&] { return child_item(w, "overviewPage") != nullptr; }, 5000),
          "overviewPage did not appear");
    CHECK(24802, backend != nullptr, "appBackend missing");

    // Switch to Snapshots tab; in wide mode with 1 backup it auto-opens RestoreSnapshotsPage,
    // while in narrow single-column mode we activate the first backup in restoreBackupsListView.
    QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, 4));
    if (!wait_until([&] { return child_item(w, "restoreSnapshotsPage") != nullptr; }, 1500)) {
        QQuickItem* list = nullptr;
        CHECK(24803, wait_until([&] {
            list = child_item(w, "restoreBackupsListView");
            return list != nullptr && list->property("count").toInt() > 0;
        }, 5000), "restoreBackupsListView did not load");
        list->setProperty("currentIndex", 0);
        list->forceActiveFocus(Qt::TabFocusReason);
        send_key(w, Qt::Key_Return);
        CHECK(24823, wait_until([&] {
            return child_item(w, "restoreSnapshotsPage") != nullptr;
        }, 5000), "restoreSnapshotsPage did not appear in narrow mode");
    }

    const QString expected_mount_label =
        (lang == "de") ? QStringLiteral("Als Ordner einhängen…") : QStringLiteral("Mount as Folder…");
    const QString expected_open_in_folder_label =
        (lang == "de") ? QStringLiteral("Im Ordner öffnen") : QStringLiteral("Open in Folder");
    const QString snap_short_id = qEnvironmentVariable("KESTIC_SMOKE_SNAPSHOT_SHORT_ID");
    CHECK(24853, !snap_short_id.isEmpty(), "KESTIC_SMOKE_SNAPSHOT_SHORT_ID missing");
    const QString expected_snap_suffix = QStringLiteral("/ids/") + snap_short_id;
    const QMetaObject* backend_meta = backend->metaObject();
    const int open_sig_idx = backend_meta->indexOfSignal("mountOpenFolderRequested(QString)");
    CHECK(24854, open_sig_idx >= 0, "mountOpenFolderRequested signal missing");
    QSignalSpy open_spy(backend, backend_meta->method(open_sig_idx));

    // Check snapshotContextMenu mountSnapshotMenuItem unmounted label before mounting.
    QQuickItem* snap_list_pre = nullptr;
    CHECK(24855, wait_until([&] {
        snap_list_pre = child_item(w, "restoreSnapshotsListView");
        return snap_list_pre != nullptr && snap_list_pre->property("count").toInt() > 0;
    }, 5000), "restoreSnapshotsListView did not load before context menu check");
    QQuickItem* snap_row = tab_to(w, "restoreSnapshotListItem", 60);
    CHECK(24869, snap_row != nullptr, "Tab did not reach restoreSnapshotListItem");
    send_key(w, Qt::Key_Menu);
    QObject* ctx_menu = nullptr;
    CHECK(24856, wait_until([&] {
        ctx_menu = child_object(w, "snapshotContextMenu");
        return is_open(ctx_menu);
    }, 3000), "snapshotContextMenu did not open when unmounted");
    QObject* ctx_mount_item = child_object(w, "mountSnapshotMenuItem");
    CHECK(24857, ctx_mount_item != nullptr
              && ctx_mount_item->property("text").toString() == expected_mount_label,
          "mountSnapshotMenuItem should show Mount as Folder… when unmounted");
    send_key(w, Qt::Key_Escape);
    CHECK(24858, wait_until([&] { return is_closed(ctx_menu); }, 2000),
          "snapshotContextMenu did not close after unmounted check");

    // Trigger Mount as Folder… via restoreMountAction.
    QObject* mount_action = child_object(w, "restoreMountAction");
    CHECK(24804, mount_action != nullptr, "restoreMountAction missing");
    CHECK(24847, mount_action->property("text").toString() == expected_mount_label,
          "restoreMountAction should show Mount as Folder… when unmounted");
    CHECK(24805, wait_action_ready(backend, mount_action),
          "restoreMountAction remained disabled or mount_busy");
    QMetaObject::invokeMethod(mount_action, "trigger");

    // Active mount banner appears with literal destination name, Open Folder (snapshots/), Show Command, and Unmount.
    QQuickItem* banner = nullptr;
    CHECK(24806, wait_until([&] {
        banner = lookup<QQuickItem>(w, "activeMountBanner");
        return banner != nullptr && banner->property("visible").toBool()
            && backend->property("active_mount_count").toInt() == 1;
    }, 5000), "activeMountBanner did not appear");
    CHECK(24878, wait_until([&] {
        return !backend->property("mount_busy").toBool() && open_spy.count() >= 1;
    }, 5000), "restoreMountAction did not settle and emit mountOpenFolderRequested");
    CHECK(24815, banner->property("plainText").toString().contains("NAS <1> & Docs"),
          "activeMountBanner plainText missing literal destination name");
    QObject* open_folder = lookup<QObject>(w, "activeMountOpenFolderAction");
    CHECK(24816, open_folder != nullptr && open_folder->property("enabled").toBool(),
          "activeMountOpenFolderAction missing or disabled");
    {
        const QByteArray mounts_raw = backend->property("active_mounts_json").toString().toUtf8();
        const QJsonArray mounts = QJsonDocument::fromJson(mounts_raw).array();
        CHECK(24848, mounts.size() == 1
                  && mounts.at(0).toObject().value("open_path").toString().endsWith("/snapshots"),
              "activeMountBanner open_path must end with /snapshots");
    }
    CHECK(24849, mount_action->property("text").toString() == expected_open_in_folder_label,
          "restoreMountAction should switch to Open in Folder when mounted");

    // Check snapshotContextMenu mountSnapshotMenuItem switches to Open in Folder when mounted,
    // and triggering it emits mountOpenFolderRequested with the snapshot path while banner stays /snapshots.
    open_spy.clear();
    snap_row->forceActiveFocus(Qt::TabFocusReason);
    send_key(w, Qt::Key_Menu);
    CHECK(24859, wait_until([&] { return is_open(ctx_menu); }, 3000),
          "snapshotContextMenu did not open when mounted");
    CHECK(24860, ctx_mount_item->property("text").toString() == expected_open_in_folder_label,
          "mountSnapshotMenuItem should switch to Open in Folder when mounted");
    CHECK(24879, wait_action_ready(backend, ctx_mount_item),
          "mountSnapshotMenuItem remained disabled or mount_busy");
    QMetaObject::invokeMethod(ctx_mount_item, "triggered");
    QMetaObject::invokeMethod(ctx_menu, "close");
    CHECK(24861, wait_until([&] { return open_spy.count() >= 1; }, 5000),
          "mountSnapshotMenuItem did not emit mountOpenFolderRequested");
    CHECK(24862, open_spy.last().at(0).toString().endsWith(expected_snap_suffix),
          "mountSnapshotMenuItem did not request snapshot open_path");
    {
        const QByteArray mounts_raw = backend->property("active_mounts_json").toString().toUtf8();
        const QJsonArray mounts = QJsonDocument::fromJson(mounts_raw).array();
        CHECK(24863, mounts.size() == 1
                  && mounts.at(0).toObject().value("open_path").toString().endsWith("/snapshots"),
              "activeMountBanner open_path must stay /snapshots after context menu snapshot open");
    }

    if (!out_path.isEmpty()) {
        CHECK_RC(shot(w, out_path, 24814));
    }

    // Show Command displays exact restic mount call without --no-lock.
    QObject* show_cmd = lookup<QObject>(w, "activeMountShowCommandAction");
    CHECK(24807, show_cmd != nullptr, "activeMountShowCommandAction missing");
    QMetaObject::invokeMethod(show_cmd, "trigger");
    CHECK(24808, wait_until([&] {
        auto* dlg = child_object(w, "showCommandDialog");
        return dlg != nullptr && dlg->property("visible").toBool();
    }, 5000), "showCommandDialog did not open");
    QObject* cmd_area = child_object(w, "showCommandTextArea");
    CHECK(24809, cmd_area != nullptr, "showCommandTextArea missing");
    const QString cmd_text = cmd_area->property("text").toString();
    CHECK(24810, cmd_text.contains("restic") && cmd_text.contains("mount") && !cmd_text.contains("--no-lock"),
          "unexpected mount command text");

    // Close ShowCommandDialog with Esc.
    send_key(w, Qt::Key_Escape);
    CHECK(24811, wait_until([&] {
        auto* dlg = child_object(w, "showCommandDialog");
        return dlg == nullptr || !dlg->property("visible").toBool();
    }, 5000), "showCommandDialog did not close");

    // Unmount via activeMountUnmountAction.
    QObject* unmount_action = lookup<QObject>(w, "activeMountUnmountAction");
    CHECK(24812, unmount_action != nullptr, "activeMountUnmountAction missing");
    CHECK(24870, wait_action_ready(backend, unmount_action),
          "activeMountUnmountAction remained disabled or mount_busy");
    QMetaObject::invokeMethod(unmount_action, "trigger");
    CHECK(24813, wait_until([&] {
        return backend->property("active_mount_count").toInt() == 0;
    }, 5000), "activeMountBanner did not clear after unmount");

    // Open the snapshot in RestoreBrowsePage and test restoreBrowseMountAction.
    QQuickItem* snap_list = nullptr;
    CHECK(24824, wait_until([&] {
        snap_list = child_item(w, "restoreSnapshotsListView");
        return snap_list != nullptr && snap_list->property("count").toInt() > 0;
    }, 5000), "restoreSnapshotsListView did not load snapshot");
    snap_list->setProperty("currentIndex", 0);
    snap_list->forceActiveFocus(Qt::TabFocusReason);
    send_key(w, Qt::Key_Return);
    CHECK(24825, wait_until([&] {
        return child_item(w, "restoreBrowsePage") != nullptr;
    }, 5000), "restoreBrowsePage did not open");
    QObject* browse_mount_action = child_object(w, "restoreBrowseMountAction");
    CHECK(24826, browse_mount_action != nullptr && wait_action_ready(backend, browse_mount_action),
          "restoreBrowseMountAction missing, disabled, or mount_busy");
    CHECK(24850, browse_mount_action->property("text").toString() == expected_mount_label
              && browse_mount_action->property("displayHint").toInt() != 0,
          "restoreBrowseMountAction must be Mount as Folder… with AlwaysHide when unmounted");
    open_spy.clear();
    QMetaObject::invokeMethod(browse_mount_action, "trigger");
    CHECK(24827, wait_until([&] {
        return backend->property("active_mount_count").toInt() == 1;
    }, 5000), "restoreBrowseMountAction did not mount");
    CHECK(24864, wait_until([&] { return open_spy.count() >= 1; }, 5000),
          "restoreBrowseMountAction did not emit mountOpenFolderRequested on mount");
    CHECK(24865, open_spy.last().at(0).toString().endsWith(expected_snap_suffix),
          "restoreBrowseMountAction did not request snapshot open_path on mount");
    {
        const QByteArray mounts_raw = backend->property("active_mounts_json").toString().toUtf8();
        const QJsonArray mounts = QJsonDocument::fromJson(mounts_raw).array();
        CHECK(24866, mounts.size() == 1
                  && mounts.at(0).toObject().value("open_path").toString().endsWith("/snapshots"),
              "activeMountBanner open_path must remain /snapshots after browse mount");
    }
    CHECK(24851, wait_until([&] {
        return browse_mount_action->property("text").toString() == expected_open_in_folder_label
            && browse_mount_action->property("displayHint").toInt() == 0;
    }, 5000), "restoreBrowseMountAction did not promote to visible Open in Folder when mounted");
    // Triggering Open in Folder while already mounted opens the snapshot folder directly without remounting.
    open_spy.clear();
    CHECK(24871, wait_action_ready(backend, browse_mount_action),
          "restoreBrowseMountAction remained disabled or mount_busy before Open in Folder");
    QMetaObject::invokeMethod(browse_mount_action, "trigger");
    CHECK(24867, wait_until([&] { return open_spy.count() >= 1; }, 5000),
          "restoreBrowseMountAction Open in Folder did not emit mountOpenFolderRequested");
    CHECK(24868, open_spy.last().at(0).toString().endsWith(expected_snap_suffix),
          "restoreBrowseMountAction Open in Folder did not request snapshot open_path");
    if (!out_path.isEmpty()) {
        QString browse_shot = out_path;
        browse_shot.replace(".png", "-browse-mounted.png");
        CHECK_RC(shot(w, browse_shot, 24852));
    }
    QObject* unmount_from_browse = lookup<QObject>(w, "activeMountUnmountAction");
    CHECK(24828, unmount_from_browse != nullptr, "activeMountUnmountAction missing after browse mount");
    CHECK(24872, wait_action_ready(backend, unmount_from_browse),
          "activeMountUnmountAction remained disabled or mount_busy after browse mount");
    QMetaObject::invokeMethod(unmount_from_browse, "trigger");
    CHECK(24829, wait_until([&] {
        return backend->property("active_mount_count").toInt() == 0;
    }, 5000), "unmount after browse mount failed");

    // AC-M8-625-3: Unmount when folder is busy opens confirmation dialog; Cancel keeps mount;
    // confirming Force Unmount calls ForceUnmountDestination and clears banner.
    const QString busy_marker_path = qEnvironmentVariable("KESTIC_SMOKE_UNMOUNT_BUSY_MARKER");
    CHECK(24830, !busy_marker_path.isEmpty(), "KESTIC_SMOKE_UNMOUNT_BUSY_MARKER missing");
    {
        QFile busy_marker(busy_marker_path);
        CHECK(24831, busy_marker.open(QIODevice::WriteOnly), "failed to create unmount busy marker");
    }
    QObject* busy_mount_action = child_object(w, "restoreMountAction");
    CHECK(24873, busy_mount_action != nullptr && wait_action_ready(backend, busy_mount_action),
          "restoreMountAction missing, disabled, or mount_busy for busy-unmount test");
    QMetaObject::invokeMethod(busy_mount_action, "trigger");
    CHECK(24832, wait_until([&] {
        return backend->property("active_mount_count").toInt() == 1;
    }, 5000), "mount did not become active for busy-unmount test");

    QObject* busy_unmount_action = lookup<QObject>(w, "activeMountUnmountAction");
    CHECK(24833, busy_unmount_action != nullptr, "activeMountUnmountAction missing for busy test");
    CHECK(24874, wait_action_ready(backend, busy_unmount_action),
          "activeMountUnmountAction remained disabled or mount_busy for busy test");
    QMetaObject::invokeMethod(busy_unmount_action, "trigger");

    QObject* busy_dialog = nullptr;
    CHECK(24834, wait_until([&] {
        busy_dialog = child_object(w, "mountBusyDialog");
        return is_open(busy_dialog);
    }, 5000), "mountBusyDialog did not open on MountBusy");
    QQuickItem* busy_err_banner = child_item(w, "mountErrorBanner");
    CHECK(24835, busy_err_banner != nullptr && !busy_err_banner->property("visible").toBool(),
          "mountErrorBanner must stay hidden when MountBusy dialog opens");
    CHECK(24836, backend->property("active_mount_count").toInt() == 1,
          "active mount must remain active when MountBusy dialog opens");

    // Cancel takes initial focus (cancelTakesFocus = true) and Return cancels without unmounting.
    const QString expected_cancel = (lang == "de") ? QStringLiteral("Abbrechen") : QStringLiteral("Cancel");
    CHECK(24843, wait_until([&] {
        QQuickItem* f = a11y::focused(w);
        return f != nullptr && f->property("text").toString().remove(QLatin1Char('&')) == expected_cancel;
    }, 2000), "Cancel button did not receive initial focus on mountBusyDialog");
    send_key(w, Qt::Key_Return);
    CHECK(24837, wait_until([&] { return is_closed(child_object(w, "mountBusyDialog")); }, 2000),
          "mountBusyDialog did not close on Return (Cancel default)");
    CHECK(24838, backend->property("active_mount_count").toInt() == 1,
          "mount must stay active after cancelling force unmount");

    // Re-trigger Unmount and confirm Force Unmount.
    QObject* reopen_unmount_action = lookup<QObject>(w, "activeMountUnmountAction");
    CHECK(24844, reopen_unmount_action != nullptr, "activeMountUnmountAction missing on reopen");
    CHECK(24875, wait_action_ready(backend, reopen_unmount_action),
          "activeMountUnmountAction remained disabled or mount_busy on reopen");
    QMetaObject::invokeMethod(reopen_unmount_action, "trigger");
    CHECK(24839, wait_until([&] {
        return is_open(child_object(w, "mountBusyDialog"));
    }, 5000), "mountBusyDialog did not reopen");
    if (!out_path.isEmpty()) {
        QString dialog_shot = out_path;
        dialog_shot.replace(".png", "-busy-dialog.png");
        CHECK_RC(shot(w, dialog_shot, 24840));
    }
    QObject* force_action = child_object(w, "mountBusyForceAction");
    CHECK(24841, force_action != nullptr, "mountBusyForceAction missing");
    QMetaObject::invokeMethod(force_action, "trigger");
    CHECK(24842, wait_until([&] {
        return backend->property("active_mount_count").toInt() == 0;
    }, 5000), "ForceUnmountDestination did not clear active mount");

    // AC-M8-552-5 (c): Trigger FuseUnavailable error, close banner, and re-trigger to verify binding survives close.
    const QString marker_path = qEnvironmentVariable("KESTIC_SMOKE_FUSE_FAIL_MARKER");
    CHECK(24817, !marker_path.isEmpty(), "KESTIC_SMOKE_FUSE_FAIL_MARKER missing");
    {
        QFile marker(marker_path);
        CHECK(24818, marker.open(QIODevice::WriteOnly), "failed to create fuse fail marker");
    }
    QObject* retry_mount_action = child_object(w, "restoreMountAction");
    CHECK(24845, retry_mount_action != nullptr, "restoreMountAction missing for FuseUnavailable check");
    CHECK(24876, wait_action_ready(backend, retry_mount_action),
          "restoreMountAction remained disabled or mount_busy for FuseUnavailable check");
    QMetaObject::invokeMethod(retry_mount_action, "trigger");
    QQuickItem* err_banner = nullptr;
    CHECK(24819, wait_until([&] {
        err_banner = child_item(w, "mountErrorBanner");
        return err_banner != nullptr && err_banner->property("visible").toBool();
    }, 5000), "mountErrorBanner did not appear on FuseUnavailable");
    CHECK(24820, err_banner->property("plainText").toString().contains("FUSE"),
          "mountErrorBanner did not mention FUSE");

    err_banner->setProperty("visible", false);
    CHECK(24821, wait_until([&] {
        return backend->property("mount_error_text").toString().isEmpty();
    }, 5000), "mountErrorBanner close did not clear mount_error_text");

    QObject* retrigger_mount_action = child_object(w, "restoreMountAction");
    CHECK(24846, retrigger_mount_action != nullptr, "restoreMountAction missing on re-trigger");
    CHECK(24877, wait_action_ready(backend, retrigger_mount_action),
          "restoreMountAction remained disabled or mount_busy on re-trigger");
    QMetaObject::invokeMethod(retrigger_mount_action, "trigger");
    CHECK(24822, wait_until([&] {
        QQuickItem* banner_again = child_item(w, "mountErrorBanner");
        return banner_again != nullptr && banner_again->property("visible").toBool();
    }, 5000), "mountErrorBanner did not reappear after closing");

    Q_UNUSED(lang);
    return 0;
}

} // namespace

void run_m8_s552_mount_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang)
{
    if (int rc = mount_checks(w, backend, out_path, lang); rc != 0) {
        smoke_fail("M8-552", rc, QStringLiteral("mount GUI check failed"));
        return;
    }
    smoke_finish("M8-552", warnings.get());
}

} // namespace kestic::smoke
