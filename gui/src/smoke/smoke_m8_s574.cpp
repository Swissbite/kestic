// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"

#include <QFile>
#include <QMetaObject>
#include <QQuickItem>
#include <QQuickWindow>
#include <QVariant>

namespace kestic::smoke {

namespace {

using m3::loc;

QString backup_id_by_name(QQuickWindow* w, const QString& name) {
    auto* m = w->property("backupsModelRef").value<QAbstractItemModel*>();
    if (!m) return {};
    const int rows = m->rowCount();
    for (int i = 0; i < rows; ++i) {
        if (role_value(m, i, "name").toString() == name) {
            return role_value(m, i, "backupId").toString();
        }
    }
    return {};
}

int snapshots_preview_checks(
    QQuickWindow* w,
    QObject* backend,
    const QString& out_path,
    const QString& lang)
{
    CHECK(19601, wait_until([&] { return child_item(w, "overviewPage") != nullptr; }, 5000),
          "overviewPage did not appear");
    CHECK(19602, backend != nullptr, "appBackend missing");

    // AC (a): second tab is «Snapshots» in both EN and DE, and fits on one line even at 26 gridUnit.
    QQuickItem* snap_tab = tab_to_text(w, "Snapshots", 30);
    CHECK(19603, snap_tab != nullptr, "AC (a): Snapshots tab missing");
    CHECK_EQ(19604, snap_tab->property("text").toString(), QStringLiteral("Snapshots"),
             "AC (a): Snapshots tab text");
    const bool de = lang == QLatin1String("de");
    const QStringList required_tabs = de
        ? QStringList { QStringLiteral("Übersicht"), QStringLiteral("Snapshots"),
                        QStringLiteral("Backups"), QStringLiteral("Ziele"), QStringLiteral("Verlauf") }
        : QStringList { QStringLiteral("Overview"), QStringLiteral("Snapshots"),
                        QStringLiteral("Backups"), QStringLiteral("Destinations"), QStringLiteral("History") };
    QQuickItem* top_nav = child_item(w, "topNavBar");
    QQuickItem* bottom_nav = child_item(w, "bottomNavBar");
    QQuickItem* active_nav = (bottom_nav && bottom_nav->isVisible()) ? bottom_nav : top_nav;
    CHECK(19605, active_nav != nullptr && verify_tab_bar_labels(active_nav, 5, required_tabs),
          "AC (a): tab bar labels missing, truncated, or wrapped onto two lines");

    const QString alpha = backup_id_by_name(w, QStringLiteral("Alpha"));
    const QString offline = backup_id_by_name(w, QStringLiteral("Offline"));
    CHECK(19606, !alpha.isEmpty() && !offline.isEmpty(), "Alpha/Offline backup IDs missing");

    // AC (b): open Alpha in BackupDetailPage and observe calm loading state while snapshots is held.
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, alpha));
    const QString hold_marker = qEnvironmentVariable("KESTIC_SMOKE_HOLD_SNAPSHOTS");
    if (!hold_marker.isEmpty()) {
        CHECK(19607, wait_until([&] {
            finish_incubation(w);
            auto* loading = lookup(w, "snapshotPreviewLoadingRow");
            return loading != nullptr && loading->isVisible();
        }, 5000), "AC (b): calm loading row did not become visible while snapshots held");
        QFile::remove(hold_marker);
    }

    CHECK(19608, wait_until([&] {
        finish_incubation(w);
        auto* detail = child_item(w, "backupDetailPage");
        return detail != nullptr
            && detail->property("backupId").toString() == alpha
            && lookup(w, "snapshotPreviewRow0") != nullptr
            && lookup(w, "snapshotPreviewRow1") != nullptr;
    }, 10000), "AC (b): 2 snapshot preview rows did not appear for Alpha");

    CHECK(19609, lookup(w, "snapshotPreviewRow2") == nullptr,
          "AC (b): at most 2 preview rows should be shown");

    QQuickItem* show_btn = lookup(w, "showSnapshotsButton");
    CHECK(19610, show_btn != nullptr, "showSnapshotsButton missing");
    CHECK_EQ(19611, show_btn->property("labelText").toString(),
             loc(lang, "Show all 3 snapshots", "Alle 3 Snapshots anzeigen"),
             "AC (b): Show all 3 snapshots label");

    CHECK_RC(shot(w, out_path, 19612));

    // AC (b): Offline backup falls back silently to only Show all snapshots without error banner.
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, offline));
    CHECK(19613, wait_until([&] {
        finish_incubation(w);
        auto* detail = child_item(w, "backupDetailPage");
        auto* loading = lookup(w, "snapshotPreviewLoadingRow");
        return detail != nullptr
            && detail->property("backupId").toString() == offline
            && (loading == nullptr || !loading->isVisible());
    }, 10000), "AC (b): Offline backup preview did not settle");

    CHECK(19614, lookup(w, "snapshotPreviewRow0") == nullptr,
          "AC (b): Offline backup must fall back silently without preview rows");
    QQuickItem* offline_show_btn = lookup(w, "showSnapshotsButton");
    CHECK(19615, offline_show_btn != nullptr, "offline showSnapshotsButton missing");
    CHECK_EQ(19616, offline_show_btn->property("labelText").toString(),
             loc(lang, "Show all snapshots", "Alle Snapshots anzeigen"),
             "AC (b): Offline fallback shows Show all snapshots");

    // AC (b): revisiting Alpha uses the cached preview (no duplicate restic snapshots call).
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, alpha));
    CHECK(19617, wait_until([&] {
        finish_incubation(w);
        auto* detail = child_item(w, "backupDetailPage");
        return detail != nullptr
            && detail->property("backupId").toString() == alpha
            && lookup(w, "snapshotPreviewRow0") != nullptr;
    }, 5000), "AC (b): Alpha cached preview did not reappear");

    // AC (b): clicking the first preview row opens RestoreBrowsePage directly (Snapshots > Alpha > Date).
    QQuickItem* row0 = lookup(w, "snapshotPreviewRow0");
    CHECK(19618, row0 != nullptr && click_ui_item(w, row0, "snapshotPreviewRow0"),
          "AC (b): clicking snapshotPreviewRow0 failed");
    CHECK(19619, wait_until([&] {
        finish_incubation(w);
        return w->property("activeTab").toInt() == 4
            && child_item(w, "restoreBrowsePage") != nullptr;
    }, 10000), "AC (b): clicking preview row did not open RestoreBrowsePage on Snapshots tab");

    QQuickItem* crumb_bar = lookup(w, "breadcrumbToolBar");
    QQuickItem* crumb0 = lookup(w, "breadcrumbButton_0");
    QQuickItem* crumb1 = lookup(w, "breadcrumbButton_1");
    QQuickItem* crumb_cur = lookup(w, "breadcrumbCurrentLabel");
    CHECK(19620, crumb_bar != nullptr && crumb_bar->isVisible()
        && crumb0 != nullptr && crumb0->property("text").toString() == QStringLiteral("Snapshots")
        && crumb1 != nullptr && crumb1->property("text").toString() == QStringLiteral("Alpha")
        && crumb_cur != nullptr && !crumb_cur->property("text").toString().isEmpty(),
        "AC (a)/(b): breadcrumb must show Snapshots > Alpha > <Date>");

    QQuickItem* browse_page = child_item(w, "restoreBrowsePage");
    auto* browse_model = browse_page ? browse_page->property("browseModel").value<QAbstractItemModel*>() : nullptr;
    CHECK(19621, browse_model != nullptr && wait_until([&] {
        return browse_model->property("state").toString() == QLatin1String("done")
            && browse_model->rowCount() >= 1
            && !backend->property("restore_snapshots_loading").toBool();
    }, 10000), "AC (b): RestoreBrowsePage did not finish listing snapshot files or RestoreSnapshotsPage did not settle");

    return 0;
}

} // namespace

void run_m8_s574_snapshots_preview_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang)
{
    if (int rc = snapshots_preview_checks(w, backend, out_path, lang); rc != 0) {
        smoke_fail("M8-574", rc, QStringLiteral("snapshots preview check failed"));
        return;
    }
    smoke_finish("M8-574", warnings.get());
}

} // namespace kestic::smoke
