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
    std::function<void()> open;
};

LayoutInvariantOptions base_options(const QString& screen, const QString& mode, const QString& lang) {
    LayoutInvariantOptions opts;
    opts.screen_name = screen;
    opts.layout_mode = mode;
    opts.lang = lang;
    // Intentional single-line elide for dynamic user paths, single-line NavRow summaries,
    // and the single-line search hit count next to the filter field (AC-M4-01-4 (e)).
    opts.allow_elide_objects = {
        QStringLiteral("overviewBackupCardSubtitle"),
        QStringLiteral("dryRunFilePathLabel"),
        QStringLiteral("diffChangePathLabel"),
        QStringLiteral("editSourceRow"),
        QStringLiteral("editRetentionRow"),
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
    const QString first_run = run_id_at(w, 0);

    // Fetch snapshot id once so dialogs can exercise RestoreDialog as well.
    call(w, "showRestoreSnapshots", { home, QString(), QStringLiteral("Home") });
    QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
    CHECK(72911, snaps && wait_until([&] { return snaps->rowCount() >= 2; }, 30000),
        "Home has at least 2 snapshots");
    const QString snap_dest_id = role_value(snaps, 0, "destinationId").toString();
    const QString snap_id = role_value(snaps, 0, "snapshotId").toString();

    const QList<DialogProbe> dialogs = {
        DialogProbe {
            QStringLiteral("dialog:showCommand"),
            [w] {
                call(w, "openShowCommandDialog", {
                    QStringLiteral("restic -r /srv/backup/repo backup /home/user/Documents --exclude-caches"),
                    QStringLiteral("Home"),
                });
            },
        },
        DialogProbe {
            QStringLiteral("dialog:renameBackup"),
            [w, home] { call(w, "openRenameBackupDialog", { home, QStringLiteral("Home") }); },
        },
        DialogProbe {
            QStringLiteral("dialog:removeBackup"),
            [w, home] { call(w, "openRemoveBackupDialog", { home, QStringLiteral("Home") }); },
        },
        DialogProbe {
            QStringLiteral("dialog:removeDestination"),
            [w, nas] { call(w, "openRemoveDestinationDialog", { nas, QStringLiteral("NAS") }); },
        },
        DialogProbe {
            QStringLiteral("dialog:updatePassword"),
            [w, nas] { call(w, "openUpdatePasswordDialog", { nas, QStringLiteral("NAS") }); },
        },
        DialogProbe {
            QStringLiteral("dialog:changeRepoPassword"),
            [w, nas] { call(w, "openChangeRepoPasswordDialog", { nas, QStringLiteral("NAS"), false }); },
        },
        DialogProbe {
            QStringLiteral("dialog:diagnosticExport"),
            [w] { call(w, "openDiagnosticExportDialog"); },
        },
        DialogProbe {
            QStringLiteral("dialog:handbookUrl"),
            [w] {
                call(w, "openHandbookUrlDialog", { QStringLiteral("https://kestic.daester.net/handbook/en/overview/") });
            },
        },
        DialogProbe {
            QStringLiteral("dialog:restore"),
            [w, snap_dest_id, snap_id] {
                QObject* dlg = lookup<QObject>(w, "restoreDialog");
                if (dlg && !snap_dest_id.isEmpty() && !snap_id.isEmpty()) {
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

    for (const SweepMode& mode : modes) {
        close_extra_windows(w);
        call(w, "closeWizardLayer");
        w->resize(mode.width, mode.height);
        CHECK(72912, wait_until([&] {
            finish_incubation(w);
            return w->width() == mode.width && w->height() == mode.height
                && w->property("narrowMode").toBool() == mode.expect_narrow;
        }, 3000), qPrintable(QStringLiteral("window failed to resize for mode '%1' (%2x%3)")
            .arg(mode.label).arg(mode.width).arg(mode.height)));
        settle_for_layout(w);

        for (const MvpScreen& screen : screens) {
            screen.open();
            const QList<QQuickWindow*> wins = visible_windows();
            QQuickWindow* target_win = wins.size() > 1 ? wins.last() : w;
            if (target_win != w) {
                const int default_w = target_win->objectName() == QLatin1String("aboutWindow")
                    ? static_cast<int>(std::round(grid_unit * 34.0))
                    : 720;
                const int target_w = mode.expect_narrow
                    ? qMax(target_win->minimumWidth(), 360)
                    : qMax(target_win->minimumWidth(), default_w);
                target_win->resize(target_w, qMax(target_win->minimumHeight(), 560));
                wait_until([&] { return target_win->width() == target_w; }, 1500);
            }
            const LayoutInvariantOptions opts = base_options(screen.label, mode.label, lang);
            all_violations.append(check_window_layout_invariants(target_win, opts));
            if (target_win == w && screen.label == QLatin1String("overview")) {
                check_window_chrome(w, screen.label, mode.label, lang, all_violations);
            }
            if (!out_path.isEmpty() && target_win == w && screen.label == QLatin1String("new backup")
                && (mode.label == QLatin1String("narrow") || mode.label == QLatin1String("wide"))) {
                const QString shot_path = QString(out_path).replace(
                    QStringLiteral("-wide-"),
                    QStringLiteral("-%1-").arg(mode.label)
                );
                CHECK_RC(shot(w, shot_path, 72914));
            }
            ++checked_views;
        }

        close_extra_windows(w);
        call(w, "closeWizardLayer");
        wait_until([] { return visible_windows().size() == 1; }, 3000);

        if (!first_run.isEmpty()) {
            call(w, "openRunDetailById", { first_run });
            wait_until([&] { return lookup(w, "runDetailPage") != nullptr; }, 5000);
            settle(w);
            all_violations.append(
                check_window_layout_invariants(w, base_options(QStringLiteral("run detail"), mode.label, lang))
            );
            ++checked_views;
        }

        switch_tab(w, 0);
        for (const DialogProbe& dlg : dialogs) {
            dlg.open();
            const bool opened = wait_until([&] { return active_open_dialog_item(w) != nullptr; }, 5000);
            CHECK(72913, opened, qPrintable(QStringLiteral("[%1 | %2] %3 did not open")
                .arg(mode.label, lang, dlg.label)));
            all_violations.append(
                check_window_layout_invariants(w, base_options(dlg.label, mode.label, lang))
            );
            ++checked_views;
            send_key(w, Qt::Key_Escape);
            if (!wait_until([&] { return active_open_dialog_item(w) == nullptr; }, 3000)) {
                if (QQuickItem* popup_item = active_open_dialog_item(w); popup_item && popup_item->parent()) {
                    QMetaObject::invokeMethod(popup_item->parent(), "close");
                    wait_until([&] { return active_open_dialog_item(w) == nullptr; }, 3000);
                }
            }
        }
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
