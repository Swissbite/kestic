// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Multi-screen programmatic layout-invariant sweep across narrow, breakpoint, and wide
// window sizes in DE and EN, plus the throwaway overlay self-check.

#include "src/smoke/smoke_layout_invariants.h"
#include "src/smoke/smoke_m6_a11y.h"
#include <QAbstractItemModel>
#include <QCoreApplication>
#include <QQuickItem>
#include <QQuickWindow>
#include <QVariantList>
#include <cmath>
#include <cstdio>
#include <functional>

namespace kestic::smoke {

namespace {

using namespace a11y;

struct SweepMode {
    QString label;
    int width;
    int height;
    bool expect_narrow;
};

struct DialogProbe {
    QString label;
    QString expected_dialog_name;
    std::function<void()> open;
};

struct ScreenExpectation {
    const char* label;
    const char* window_name; // nullptr means main window
    const char* item_name;   // expected visible page/item objectName
};

const ScreenExpectation kScreenExpectations[] = {
    { "overview", nullptr, "overviewPage" },
    { "backups", nullptr, "backupsListPage" },
    { "backup detail", nullptr, "backupDetailPage" },
    { "source", nullptr, "backupSourceEditPage" },
    { "excludes", nullptr, "backupExcludesEditPage" },
    { "retention", nullptr, "backupRetentionPage" },
    { "schedule", nullptr, "backupScheduleEditPage" },
    { "conditions", nullptr, "backupConditionsEditPage" },
    { "reassign", nullptr, "backupReassignPage" },
    { "full config", nullptr, "backupFullConfigPage" },
    { "backup preview", nullptr, "backupPreviewPage" },
    { "destinations", nullptr, "destinationsListPage" },
    { "destination detail", nullptr, "destinationDetailPage" },
    { "destination edit", nullptr, "destinationEditPage" },
    { "maintenance", nullptr, "destinationMaintenancePage" },
    { "adopt backups", nullptr, "adoptBackupsPage" },
    { "recovery kit", nullptr, "recoveryKitPage" },
    { "history", nullptr, "historyPage" },
    { "restore", nullptr, "restorePage" },
    { "restore snapshots", nullptr, "restoreSnapshotsPage" },
    { "browse", nullptr, "restoreBrowsePage" },
    { "restore compare", nullptr, "restoreComparePage" },
    { "restore search", nullptr, "restoreSearchPage" },
    { "settings", "settingsWindow", nullptr },
    { "about", "aboutWindow", "mainAboutPage" },
    { "new backup", nullptr, "newBackupWizard" },
    { "add destination", nullptr, "addDestinationWizard" },
};

const ScreenExpectation* expectation_for(const QString& label) {
    for (const ScreenExpectation& exp : kScreenExpectations) {
        if (label == QLatin1String(exp.label)) {
            return &exp;
        }
    }
    return nullptr;
}

QQuickWindow* find_visible_window(const char* object_name) {
    const QList<QQuickWindow*> wins = visible_windows();
    const QLatin1String target(object_name);
    for (QQuickWindow* win : wins) {
        if (win->objectName() == target) {
            return win;
        }
    }
    return nullptr;
}

bool has_active_page(QQuickWindow* win, const char* item_name) {
    const QLatin1String target(item_name);
    const QList<QQuickItem*> pages = visible_active_pages(win);
    for (QQuickItem* pg : pages) {
        if (pg && pg->objectName() == target && pg->isVisible() && pg->width() > 0.0) {
            return true;
        }
    }
    return false;
}

LayoutInvariantOptions base_options(const QString& screen, const QString& mode, const QString& lang) {
    LayoutInvariantOptions opts;
    opts.screen_name = screen;
    opts.layout_mode = mode;
    opts.lang = lang;
    // Intentional single-line elide for dynamic user paths, single-line NavRow summary labels,
    // and the single-line search hit count next to the filter field (AC-M4-01-4 (e)).
    opts.allow_elide_objects = {
        QStringLiteral("overviewBackupCardSubtitle"),
        QStringLiteral("dryRunFilePathLabel"),
        QStringLiteral("diffChangePathLabel"),
        QStringLiteral("editSourceRowLabel"),
        QStringLiteral("editRetentionRowLabel"),
        QStringLiteral("restoreOriginalDirLabel"),
        QStringLiteral("searchCountLabel"),
    };
    return opts;
}

void check_window_chrome(
    QQuickWindow* w,
    const QString& screen,
    const QString& mode,
    const QString& lang,
    QList<LayoutViolation>& out
) {
    LayoutInvariantOptions opts = base_options(screen + QStringLiteral(" [chrome]"), mode, lang);
    if (QQuickItem* header = qvariant_cast<QQuickItem*>(w->property("header"));
        header && header->isVisible() && header->width() > 0.0 && header->height() > 0.0) {
        out.append(check_page_layout_invariants(w, header, header, opts));
    }
    if (QQuickItem* footer = qvariant_cast<QQuickItem*>(w->property("footer"));
        footer && footer->isVisible() && footer->width() > 0.0 && footer->height() > 0.0) {
        out.append(check_page_layout_invariants(w, footer, footer, opts));
    }
}

int self_check_scene(QQuickWindow* w) {
    const QString err = layout_invariants_self_check(w);
    CHECK(72901, err.isEmpty(), qPrintable(err));
    return 0;
}

int layout_sweep_scene(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString home = backup_id(w, QStringLiteral("Home"));
    const QString nas = destination_id(w, QStringLiteral("NAS"));
    CHECK(72910, !home.isEmpty() && !nas.isEmpty(), "Home and NAS exist");

    CHECK(72909, wait_until([&] { return !run_id_at(w, 0).isEmpty(); }, 5000),
        "runsModel contains at least one run");
    const QString first_run = run_id_at(w, 0);

    const double raw_grid_unit = eval_qml(w, QStringLiteral("Kirigami.Units.gridUnit")).toDouble();
    const double grid_unit = raw_grid_unit > 0.0 ? raw_grid_unit : 18.0;
    const int narrow_w = qMax(432, w->minimumWidth());
    const int narrow_h = qMax(600, w->minimumHeight());
    const int breakpoint_w = static_cast<int>(std::round(grid_unit * 34.5));

    const QList<SweepMode> modes = {
        SweepMode { QStringLiteral("narrow"), narrow_w, narrow_h, true },
        SweepMode { QStringLiteral("breakpoint"), breakpoint_w, 740, true },
        SweepMode { QStringLiteral("wide"), 1180, 740, false },
    };

    const QList<MvpScreen> screens = all_mvp_screens(w, home, nas);

    // Fetch snapshot id once so dialogs can exercise RestoreDialog as well.
    switch_tab(w, 4);
    call(w, "showRestoreSnapshots", { home, QString(), QStringLiteral("Home") });
    QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
    CHECK(72911, snaps && wait_until([&] { return snaps->rowCount() >= 2; }, 30000),
        "Home has at least 2 snapshots");
    const QString snap_dest_id = role_value(snaps, 0, "destinationId").toString();
    const QString snap_id = role_value(snaps, 0, "snapshotId").toString();
    CHECK(72908, !snap_dest_id.isEmpty() && !snap_id.isEmpty(), "snapshot destinationId and snapshotId exist");

    const QList<DialogProbe> dialogs = {
        DialogProbe {
            QStringLiteral("dialog:showCommand"),
            QStringLiteral("showCommandDialog"),
            [w] {
                call(w, "openShowCommandDialog", {
                    QStringLiteral("restic -r /srv/backup/repo backup /home/user/Documents --exclude-caches"),
                    QStringLiteral("Home"),
                });
            },
        },
        DialogProbe {
            QStringLiteral("dialog:renameBackup"),
            QStringLiteral("renameBackupDialog"),
            [w, home] { call(w, "openRenameBackupDialog", { home, QStringLiteral("Home") }); },
        },
        DialogProbe {
            QStringLiteral("dialog:removeBackup"),
            QStringLiteral("removeBackupDialog"),
            [w, home] { call(w, "openRemoveBackupDialog", { home, QStringLiteral("Home") }); },
        },
        DialogProbe {
            QStringLiteral("dialog:removeDestination"),
            QStringLiteral("removeDestinationDialog"),
            [w, nas] { call(w, "openRemoveDestinationDialog", { nas, QStringLiteral("NAS") }); },
        },
        DialogProbe {
            QStringLiteral("dialog:updatePassword"),
            QStringLiteral("updatePasswordDialog"),
            [w, nas] { call(w, "openUpdatePasswordDialog", { nas, QStringLiteral("NAS") }); },
        },
        DialogProbe {
            QStringLiteral("dialog:changeRepoPassword"),
            QStringLiteral("changeRepoPasswordDialog"),
            [w, nas] { call(w, "openChangeRepoPasswordDialog", { nas, QStringLiteral("NAS"), false }); },
        },
        DialogProbe {
            QStringLiteral("dialog:diagnosticExport"),
            QStringLiteral("diagnosticExportDialog"),
            [w] { call(w, "openDiagnosticExportDialog"); },
        },
        DialogProbe {
            QStringLiteral("dialog:handbookUrl"),
            QStringLiteral("handbookUrlDialog"),
            [w] {
                call(w, "openHandbookUrlDialog", { QStringLiteral("https://kestic.daester.net/handbook/en/overview/") });
            },
        },
        DialogProbe {
            QStringLiteral("dialog:restore"),
            QStringLiteral("restoreDialog"),
            [w, snap_dest_id, snap_id] {
                QObject* dlg = lookup<QObject>(w, "restoreDialog");
                if (dlg) {
                    QMetaObject::invokeMethod(
                        dlg,
                        "openFor",
                        Q_ARG(QVariant, snap_dest_id),
                        Q_ARG(QVariant, snap_id),
                        Q_ARG(QVariant, QVariantList {}),
                        Q_ARG(QVariant, QVariant())
                    );
                }
            },
        },
    };

    QList<LayoutViolation> all_violations;
    int checked_views = 0;
    int new_backup_shots_saved = 0;

    for (const SweepMode& mode : modes) {
        close_extra_windows(w);
        CHECK(72921, wait_until([] { return visible_windows().size() == 1; }, 3000),
            "extra windows closed before mode switch");
        call(w, "closeWizardLayer");
        CHECK(72922, wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 3000),
            "wizard layer closed before mode switch");
        w->resize(mode.width, mode.height);
        CHECK(72912, wait_until([&] {
            return finish_incubation(w) && w->width() == mode.width && w->height() == mode.height
                && w->property("narrowMode").toBool() == mode.expect_narrow;
        }, 3000), qPrintable(QStringLiteral("window failed to resize for mode '%1' (%2x%3)")
            .arg(mode.label).arg(mode.width).arg(mode.height)));
        settle_for_layout(w);

        for (const MvpScreen& screen : screens) {
            screen.open();
            const ScreenExpectation* exp = expectation_for(screen.label);
            QQuickWindow* target_win = w;
            if (exp && exp->window_name) {
                CHECK(72923, wait_until([&] {
                    target_win = find_visible_window(exp->window_name);
                    return target_win != nullptr;
                }, 5000), qPrintable(QStringLiteral("[%1 | %2] expected window '%3' for '%4'")
                    .arg(mode.label, lang, QLatin1String(exp->window_name), screen.label)));
                const int default_w = target_win->objectName() == QLatin1String("aboutWindow")
                    ? static_cast<int>(std::round(grid_unit * 34.0))
                    : 720;
                const int target_w = mode.expect_narrow
                    ? qMax(target_win->minimumWidth(), 360)
                    : qMax(target_win->minimumWidth(), default_w);
                const int target_h = qMax(target_win->minimumHeight(), 560);
                target_win->resize(target_w, target_h);
                CHECK(72924, wait_until([&] {
                    return target_win->width() == target_w && target_win->height() == target_h;
                }, 2000), qPrintable(QStringLiteral("[%1 | %2] secondary window '%3' failed to resize to %4x%5")
                    .arg(mode.label, lang, target_win->objectName()).arg(target_w).arg(target_h)));
            }
            if (exp && exp->item_name) {
                CHECK(72925, wait_until([&] {
                    return has_active_page(target_win, exp->item_name);
                }, 5000), qPrintable(QStringLiteral("[%1 | %2] screen '%3' did not show '%4'")
                    .arg(mode.label, lang, screen.label, QLatin1String(exp->item_name))));
            }

            const LayoutInvariantOptions opts = base_options(screen.label, mode.label, lang);
            all_violations.append(check_window_layout_invariants(target_win, opts));

            // Check main window chrome on top-level overview and on a deep subpage (breadcrumbs +
            // narrow menuInBreadcrumb), plus chrome of secondary windows (Settings, About).
            if ((target_win == w && (screen.label == QLatin1String("overview") || screen.label == QLatin1String("source")))
                || target_win != w) {
                check_window_chrome(target_win, screen.label, mode.label, lang, all_violations);
            }
            if (!out_path.isEmpty() && target_win == w && screen.label == QLatin1String("new backup")
                && (mode.label == QLatin1String("narrow") || mode.label == QLatin1String("wide"))) {
                const QString shot_path = QString(out_path).replace(
                    QStringLiteral("-wide-"),
                    QStringLiteral("-%1-").arg(mode.label)
                );
                CHECK_RC(shot(w, shot_path, 72914));
                ++new_backup_shots_saved;
            }
            ++checked_views;
        }

        close_extra_windows(w);
        CHECK(72926, wait_until([] { return visible_windows().size() == 1; }, 3000),
            "extra windows closed after MVP screens");
        call(w, "closeWizardLayer");
        CHECK(72927, wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 3000),
            "wizard layer closed after MVP screens");

        call(w, "openRunDetailById", { first_run });
        CHECK(72928, wait_until([&] {
            return has_active_page(w, "runDetailPage");
        }, 5000), qPrintable(QStringLiteral("[%1 | %2] runDetailPage did not open").arg(mode.label, lang)));
        settle(w);
        all_violations.append(
            check_window_layout_invariants(w, base_options(QStringLiteral("run detail"), mode.label, lang))
        );
        ++checked_views;

        switch_tab(w, 0);
        for (const DialogProbe& dlg : dialogs) {
            dlg.open();
            QQuickItem* popup_item = nullptr;
            const bool opened = wait_until([&] {
                popup_item = active_open_dialog_item(w);
                return popup_item && popup_item->parent()
                    && popup_item->parent()->objectName() == dlg.expected_dialog_name;
            }, 5000);
            CHECK(72913, opened, qPrintable(QStringLiteral("[%1 | %2] %3 (%4) did not open")
                .arg(mode.label, lang, dlg.label, dlg.expected_dialog_name)));
            all_violations.append(
                check_window_layout_invariants(w, base_options(dlg.label, mode.label, lang))
            );
            ++checked_views;
            send_key(w, Qt::Key_Escape);
            if (!wait_until([&] { return active_open_dialog_item(w) == nullptr; }, 3000)) {
                if (QQuickItem* open_item = active_open_dialog_item(w); open_item && open_item->parent()) {
                    QMetaObject::invokeMethod(open_item->parent(), "close");
                }
                CHECK(72929, wait_until([&] { return active_open_dialog_item(w) == nullptr; }, 3000),
                    qPrintable(QStringLiteral("[%1 | %2] %3 did not close").arg(mode.label, lang, dlg.label)));
            }
        }
    }

    if (!out_path.isEmpty()) {
        CHECK(72930, new_backup_shots_saved == 2,
            qPrintable(QStringLiteral("expected 2 new-backup screenshots (narrow+wide), saved %1")
                .arg(new_backup_shots_saved)));
    }
    if (!all_violations.isEmpty()) {
        std::fprintf(stderr, "m8-729-layout-sweep (%s): checked %d views, %lld violations (gridUnit=%.1f narrow=%d breakpoint=%d)\n",
            qPrintable(lang), checked_views, static_cast<long long>(all_violations.size()),
            grid_unit, narrow_w, breakpoint_w);
        for (const LayoutViolation& v : std::as_const(all_violations)) {
            std::fprintf(stderr, "LAYOUT VIOLATION: %s\n", qPrintable(v.format()));
        }
    }
    CHECK(72920, all_violations.isEmpty(),
        qPrintable(QStringLiteral("layout sweep (%1) found %2 violation(s)")
            .arg(lang).arg(all_violations.size())));
    return 0;
}

} // namespace

void run_layout_sweep_scene(
    QQuickWindow* window,
    QObject* /*backend*/,
    const QString& scene,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang
) {
    int rc = -1;
    if (scene == QLatin1String("m8-729-self-check")) {
        rc = self_check_scene(window);
    } else if (scene == QLatin1String("m8-729-layout-sweep")) {
        rc = layout_sweep_scene(window, lang, out_path);
    }
    if (rc == 0 && scene != QLatin1String("m8-729-layout-sweep") && !out_path.isEmpty()
        && !save_screenshot(window, out_path)) {
        rc = 72997;
    }
    exit_scenario("M8-729", scene, rc, 72999, *warnings);
}

} // namespace kestic::smoke
