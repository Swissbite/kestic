// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S09 smoke scenes: destructive-action previews & cancel safety (AC-M6-09-1),
// remove-from-Kestic without preview & config-only removal (AC-M6-09-4), Tab focus-chain
// traversal & Enter/Space activation (AC-M6-09-2), and Accessible.name + non-color status
// across every MVP screen (AC-M6-09-3).

#include "src/smoke/smoke_m6_a11y.h"
#include "src/smoke/smoke_layout_invariants.h"
#include "src/smoke/smoke_m3_util.h"
#include <QAbstractItemModel>
#include <QAccessibleInterface>
#include <QCoreApplication>
#include <QGuiApplication>
#include <QMetaObject>
#include <QMetaType>
#include <QPointer>
#include <QQmlContext>
#include <QQmlEngine>
#include <QQmlProperty>
#include <QQuickItem>
#include <QQuickWindow>
#include <QRectF>
#include <QVariantList>
#include <algorithm>
#include <cmath>
#include <cstdio>

namespace kestic::smoke {

namespace {

using namespace a11y;
using m3::loc;

QObject* restore_model_of(QQuickWindow* w) {
    QObject* dlg = lookup<QObject>(w, "restoreDialog");
    return dlg ? dlg->property("model").value<QObject*>() : nullptr;
}

bool wait_preview_done(QObject* model) {
    return model && wait_until([&] {
        const QString st = model->property("state").toString();
        return st == QLatin1String("done") || st == QLatin1String("error");
    }, 30000);
}

// AC-M6-09-1 (a), (b): Every destructive MVP action shows preview/dry-run and a confirmation with
// clear consequence, and cancelling changes nothing.
int destructive_scene(QQuickWindow* w, QObject* /*backend*/, const QString& /*out_path*/, const QString& lang) {
    const QString home = backup_id(w, QStringLiteral("Home"));
    const QString nas = destination_id(w, QStringLiteral("NAS"));
    CHECK(!home.isEmpty() && !nas.isEmpty(), "Home and NAS exist");

    // 1. Restore with overwrite: preview -> consequence -> Cancel changes nothing.
    switch_tab(w, 4);
    call(w, "showRestoreSnapshots", { home, QString(), QStringLiteral("Home") });
    QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
    CHECK(snaps && wait_until([&] { return snaps->rowCount() >= 2; }, 30000),
        "Home has at least 2 snapshots");
    settle(w);
    call(w, "openSnapshotBrowser",
        { role_value(snaps, 0, "destinationId"), role_value(snaps, 0, "snapshotId") });
    CHECK(wait_until([&] { return lookup(w, "restoreBrowsePage") != nullptr; }, 5000),
        "restoreBrowsePage opens");
    settle(w);
    QAbstractItemModel* browse = model_named(w, "snapshotBrowseModel");
    CHECK(browse && wait_until([&] { return browse->rowCount() > 0; }, 10000),
        "browse model loads");
    int file_row = -1;
    for (int r = 0; r < browse->rowCount(); ++r) {
        if (role_value(browse, r, "name").toString() == QLatin1String("file-1.txt")) {
            file_row = r;
            break;
        }
    }
    CHECK(file_row >= 0, "file-1.txt listed in snapshot browser");
    if (!role_value(browse, file_row, "selected").toBool()) {
        QMetaObject::invokeMethod(browse, "toggleSelected", Q_ARG(int, file_row));
    }
    QObject* restore_sel = lookup<QObject>(w, "restoreSelectionAction");
    CHECK(restore_sel && restore_sel->property("enabled").toBool(), "restoreSelectionAction enabled");
    QMetaObject::invokeMethod(restore_sel, "trigger");
    QObject* dlg = lookup<QObject>(w, "restoreDialog");
    CHECK(dlg && wait_until([&] { return dlg->property("visible").toBool(); }, 5000),
        "restoreDialog opens");
    QObject* r_model = restore_model_of(w);
    CHECK(wait_preview_done(r_model), "initial restore preview done");
    QObject* original_radio = lookup<QObject>(w, "restoreOriginalRadio");
    CHECK(original_radio && click_ui_item(w, qobject_cast<QQuickItem*>(original_radio), "original"),
        "select original location");
    CHECK(wait_until([&] { return r_model->property("target_original").toBool(); }, 3000),
        "target_original set");
    CHECK(wait_preview_done(r_model), "original location preview done");
    QMetaObject::invokeMethod(r_model, "chooseOverwrite", Q_ARG(int, 3));
    CHECK(wait_preview_done(r_model), "overwrite preview done");
    CHECK(r_model->property("overwrites").toBool(), "overwrites flag set");
    QObject* consequence = lookup<QObject>(w, "restoreConsequenceMessage");
    CHECK(consequence && consequence->property("visible").toBool(),
        "AC-M6-09-1 (a) overwrite consequence message visible");
    const QString cons_text = consequence->property("text").toString();
    CHECK(cons_text.contains(loc(lang, "cannot be undone", "nicht rückgängig")),
        "AC-M6-09-1 (a) overwrite consequence states cannot be undone");
    QObject* cancel_btn = lookup<QObject>(w, "restoreCancelAction");
    CHECK(cancel_btn != nullptr, "AC-M6-09-1 (b) restoreCancelAction exists");
    QMetaObject::invokeMethod(cancel_btn, "trigger");
    CHECK(wait_until([&] { return !dlg->property("visible").toBool(); }, 5000),
        "restoreDialog closes on cancel");

    // 2. Scheduled forget (saving retention): dry-run preview -> consequence -> Cancel changes nothing.
    call(w, "openBackupRetentionPage", { home });
    QQuickItem* ret_page = lookup(w, "backupRetentionPage");
    CHECK(ret_page != nullptr, "backupRetentionPage opens");
    ret_page->setProperty("keepLastOn", true);
    ret_page->setProperty("keepLastNum", 1);
    ret_page->setProperty("keepLastAll", false);
    ret_page->setProperty("keepDailyOn", false);
    ret_page->setProperty("keepWeeklyOn", false);
    ret_page->setProperty("keepMonthlyOn", false);
    ret_page->setProperty("keepYearlyOn", false);
    QMetaObject::invokeMethod(ret_page, "onFieldEdited");
    CHECK(wait_until([&] { return ret_page->property("dirty").toBool(); }, 2000),
        "retention page dirty");
    QObject* save_ret = lookup<QObject>(w, "saveRetentionAction");
    CHECK(save_ret && save_ret->property("enabled").toBool(), "saveRetentionAction enabled");
    QMetaObject::invokeMethod(save_ret, "trigger");
    QObject* ret_dlg = lookup<QObject>(w, "confirmRetentionRemoveDialog");
    CHECK(ret_dlg && wait_until([&] { return ret_dlg->property("visible").toBool(); }, 15000),
        "AC-M6-09-1 (a) retention confirmation dialog opens after dry-run");
    const QString ret_title = ret_dlg->property("title").toString();
    CHECK(ret_title.contains(loc(lang, "permanently removed", "endgültig entfernt")),
        "AC-M6-09-1 (a) retention dialog states permanent removal");
    send_key(w, Qt::Key_Escape);
    CHECK(wait_until([&] { return !ret_dlg->property("visible").toBool(); }, 5000),
        "AC-M6-09-1 (b) retention dialog closes on cancel");
    ret_page->setProperty("dirty", false);
    settle(w);
    switch_tab(w, 2);

    // 3. Scheduled prune (maintenance schedule): dry-run preview -> consequence -> Cancel changes nothing.
    call(w, "openDestinationMaintenancePage", { nas });
    QQuickItem* freq_combo = lookup(w, "pruneFrequencyCombo");
    CHECK(freq_combo != nullptr, "pruneFrequencyCombo exists");
    freq_combo->setProperty("currentIndex", 1);
    QMetaObject::invokeMethod(freq_combo, "activated", Q_ARG(int, 1));
    QObject* save_maint = lookup<QObject>(w, "saveMaintenanceAction");
    CHECK(save_maint && save_maint->property("enabled").toBool(), "saveMaintenanceAction enabled");
    QMetaObject::invokeMethod(save_maint, "trigger");
    QObject* prune_dlg = lookup<QObject>(w, "pruneConfirmDialog");
    CHECK(prune_dlg && wait_until([&] { return prune_dlg->property("visible").toBool(); }, 5000),
        "AC-M6-09-1 (a) prune confirmation dialog opens");
    QObject* confirm_prune = lookup<QObject>(w, "confirmPruneSaveAction");
    CHECK(confirm_prune && wait_until([&] { return confirm_prune->property("enabled").toBool(); }, 30000),
        "AC-M6-09-1 (a) prune dry-run preview finishes");
    CHECK(has_visible_text(prune_dlg->property("contentItem").value<QQuickItem*>(),
        loc(lang, "cannot be restored", "nicht wiederherstellen")),
        "AC-M6-09-1 (a) prune dialog states deleted data cannot be restored");
    send_key(w, Qt::Key_Escape);
    CHECK(wait_until([&] { return !prune_dlg->property("visible").toBool(); }, 5000),
        "AC-M6-09-1 (b) prune dialog closes on cancel");
    return 0;
}

// AC-M6-09-4 (a), (b), (c): Remove from Kestic (backup & destination) shows confirmation-only
// dialog without preview/dry-run, cancelling keeps config, confirming removes only config.
int remove_config_scene(QQuickWindow* w, QObject* /*backend*/, const QString& /*out_path*/, const QString& lang) {
    const QString home = backup_id(w, QStringLiteral("Home"));
    const QString nas = destination_id(w, QStringLiteral("NAS"));
    CHECK(!home.isEmpty() && !nas.isEmpty(), "Home and NAS exist");

    // 1. Remove Backup: open -> consequence without preview -> Cancel keeps Home -> Confirm removes Home.
    call(w, "openBackupDetailById", { home });
    QObject* remove_backup_action = lookup<QObject>(w, "backupDetailRemoveAction");
    CHECK(remove_backup_action && remove_backup_action->property("enabled").toBool(),
        "backupDetailRemoveAction enabled on Home");
    QMetaObject::invokeMethod(remove_backup_action, "trigger");
    QObject* rb_dlg = lookup<QObject>(w, "removeBackupDialog");
    CHECK(rb_dlg && wait_until([&] { return rb_dlg->property("visible").toBool(); }, 5000),
        "AC-M6-09-4 (a) removeBackupDialog opens immediately without preview");
    CHECK(has_visible_text(rb_dlg->property("contentItem").value<QQuickItem*>(),
        loc(lang, "Snapshots stay on the destination.", "Snapshots bleiben auf dem Ziel.")),
        "AC-M6-09-4 (a) removeBackupDialog states snapshots stay on destination");
    send_key(w, Qt::Key_Escape);
    CHECK(wait_until([&] { return !rb_dlg->property("visible").toBool(); }, 5000),
        "AC-M6-09-4 (c) cancel closes removeBackupDialog");
    CHECK(!backup_id(w, QStringLiteral("Home")).isEmpty(),
        "AC-M6-09-4 (c) Home still exists after cancel");

    CHECK(remove_backup_action->property("enabled").toBool(),
        "backupDetailRemoveAction still enabled");
    QMetaObject::invokeMethod(remove_backup_action, "trigger");
    CHECK(wait_until([&] { return rb_dlg->property("visible").toBool(); }, 5000),
        "removeBackupDialog reopens");
    QObject* confirm_rb = lookup<QObject>(w, "confirmRemoveBackupAction");
    CHECK(confirm_rb != nullptr, "confirmRemoveBackupAction exists");
    QMetaObject::invokeMethod(confirm_rb, "trigger");
    CHECK(wait_until([&] { return !rb_dlg->property("visible").toBool(); }, 5000),
        "removeBackupDialog closes after confirm");
    CHECK(wait_until([&] {
        QAbstractItemModel* m = model_named(w, "backupsModel");
        if (!m) {
            return false;
        }
        for (int i = 0; i < m->rowCount(); ++i) {
            if (role_value(m, i, "name").toString() == QLatin1String("Home")) {
                return false;
            }
        }
        return true;
    }, 10000), "AC-M6-09-4 (b) Home removed from backupsModel");

    // 2. Remove Destination: open -> consequence without preview -> Cancel keeps NAS -> Confirm removes NAS.
    call(w, "openDestinationDetailById", { nas });
    QObject* remove_dest_action = lookup<QObject>(w, "destRemoveAction");
    CHECK(remove_dest_action && remove_dest_action->property("enabled").toBool(),
        "destRemoveAction enabled on NAS");
    QMetaObject::invokeMethod(remove_dest_action, "trigger");
    QObject* rd_dlg = lookup<QObject>(w, "removeDestinationDialog");
    CHECK(rd_dlg && wait_until([&] { return rd_dlg->property("visible").toBool(); }, 5000),
        "AC-M6-09-4 (a) removeDestinationDialog opens immediately without preview");
    CHECK(has_visible_text(rd_dlg->property("contentItem").value<QQuickItem*>(),
        loc(lang, "Snapshots on this destination stay as they are.",
            "Snapshots auf diesem Ziel bleiben unverändert.")),
        "AC-M6-09-4 (a) removeDestinationDialog states snapshots stay as they are");
    send_key(w, Qt::Key_Escape);
    CHECK(wait_until([&] { return !rd_dlg->property("visible").toBool(); }, 5000),
        "AC-M6-09-4 (c) cancel closes removeDestinationDialog");
    CHECK(!destination_id(w, QStringLiteral("NAS")).isEmpty(),
        "AC-M6-09-4 (c) NAS still exists after cancel");

    CHECK(remove_dest_action->property("enabled").toBool(),
        "destRemoveAction still enabled");
    QMetaObject::invokeMethod(remove_dest_action, "trigger");
    CHECK(wait_until([&] { return rd_dlg->property("visible").toBool(); }, 5000),
        "removeDestinationDialog reopens");
    QObject* confirm_rd = lookup<QObject>(w, "confirmRemoveDestinationAction");
    CHECK(confirm_rd != nullptr, "confirmRemoveDestinationAction exists");
    QMetaObject::invokeMethod(confirm_rd, "trigger");
    CHECK(wait_until([&] { return !rd_dlg->property("visible").toBool(); }, 5000),
        "removeDestinationDialog closes after confirm");
    CHECK(wait_until([&] {
        QAbstractItemModel* m = model_named(w, "destinationsModel");
        if (!m) {
            return false;
        }
        for (int i = 0; i < m->rowCount(); ++i) {
            if (role_value(m, i, "name").toString() == QLatin1String("NAS")) {
                return false;
            }
        }
        return true;
    }, 10000), "AC-M6-09-4 (b) NAS removed from destinationsModel");
    return 0;
}

} // namespace

namespace a11y {

void close_extra_windows(QQuickWindow* main_w) {
    const auto windows = visible_windows();
    for (QQuickWindow* win : windows) {
        if (win != main_w) {
            win->close();
        }
    }
}

namespace {

bool wait_active_page(QQuickWindow* w, const char* item_name, const char* screen_label, int timeout_ms = 5000) {
    const QLatin1String target(item_name);
    const bool ok = wait_until([&] {
        const QList<QQuickItem*> pages = visible_active_pages(w);
        for (QQuickItem* pg : pages) {
            if (pg && pg->objectName() == target && pg->isVisible() && pg->width() > 0.0) {
                return true;
            }
        }
        return false;
    }, timeout_ms);
    if (!ok) {
        std::fprintf(stderr, "all_mvp_screens: '%s' did not activate page '%s'\n", screen_label, item_name);
    }
    return ok;
}

QQuickWindow* find_window_named(const char* object_name) {
    const QLatin1String target(object_name);
    const QList<QQuickWindow*> wins = visible_windows();
    for (QQuickWindow* win : wins) {
        if (win && win->objectName() == target) {
            return win;
        }
    }
    return nullptr;
}

bool close_extra_and_wait(QQuickWindow* w, const char* screen_label) {
    close_extra_windows(w);
    const bool ok = wait_until([] { return visible_windows().size() == 1; }, 5000);
    if (!ok) {
        std::fprintf(stderr, "all_mvp_screens: '%s' timed out closing extra windows\n", screen_label);
    }
    return ok;
}

bool read_bool_prop(QObject* obj, const char* name, bool* out) {
    if (!obj) {
        return false;
    }
    const QVariant v = obj->property(name);
    if (!v.isValid() || v.typeId() != QMetaType::Bool) {
        return false;
    }
    *out = v.toBool();
    return true;
}

bool wait_bool_ready(QQuickWindow* w, const char* page_name, const char* screen_label,
    const char* loading_prop, const char* loaded_prop, int timeout_ms = 15000) {
    bool ok = false;
    const bool done = wait_until([&] {
        QQuickItem* page = lookup(w, page_name);
        bool loading = true;
        if (!page || !read_bool_prop(page, loading_prop, &loading) || loading) {
            return false;
        }
        if (loaded_prop) {
            bool loaded = false;
            if (!read_bool_prop(page, loaded_prop, &loaded) || !loaded) {
                return false;
            }
        }
        ok = true;
        return true;
    }, timeout_ms);
    if (!done || !ok) {
        std::fprintf(stderr, "all_mvp_screens: '%s' timed out waiting for %s (%s%s%s)\n",
            screen_label, page_name, loading_prop,
            loaded_prop ? ", " : "", loaded_prop ? loaded_prop : "");
        return false;
    }
    settle(w);
    return true;
}

bool wait_model_state_done(QQuickWindow* w, const char* page_name, const char* model_name,
    const char* screen_label, int timeout_ms = 30000) {
    QQuickItem* page = lookup(w, page_name);
    QPointer<QObject> model = page
        ? page->findChild<QObject*>(QString::fromLatin1(model_name))
        : nullptr;
    if (!model) {
        std::fprintf(stderr, "all_mvp_screens: '%s' missing model '%s' on page '%s'\n",
            screen_label, model_name, page_name);
        return false;
    }
    QString final_state;
    const bool settled = wait_until([&] {
        if (!model) {
            return false;
        }
        const QString st = model->property("state").toString();
        if (st == QLatin1String("done") || st == QLatin1String("error")
            || st == QLatin1String("cancelled")) {
            final_state = st;
            return true;
        }
        return false;
    }, timeout_ms);
    if (!model || !settled || final_state != QLatin1String("done")) {
        std::fprintf(stderr, "all_mvp_screens: '%s' model '%s' ended in state '%s' (expected 'done')\n",
            screen_label, model_name, qPrintable(final_state));
        return false;
    }
    settle(w);
    return true;
}

} // namespace

QList<MvpScreen> all_mvp_screens(QQuickWindow* w, const QString& home, const QString& nas) {
    QList<MvpScreen> s;
    auto open_tab = [w](int tab, const char* page, const char* label) {
        return [w, tab, page, label] {
            switch_tab(w, tab);
            return wait_active_page(w, page, label);
        };
    };
    s << MvpScreen { QStringLiteral("overview"), open_tab(0, "overviewPage", "overview") };
    s << MvpScreen { QStringLiteral("backups"), [w] {
        switch_tab(w, 1);
        if (!wait_active_page(w, "backupsListPage", "backups")) {
            return false;
        }
        if (!w->property("narrowMode").toBool()) {
            if (!wait_active_page(w, "backupDetailPage", "backups (backupDetailPage)")) {
                return false;
            }
            return wait_bool_ready(w, "backupDetailPage", "backups",
                "snapshotPreviewLoading", "snapshotPreviewLoaded");
        }
        settle(w);
        return true;
    } };
    s << MvpScreen { QStringLiteral("backup detail"), [w, home] {
        call(w, "openBackupDetailById", { home });
        if (!wait_active_page(w, "backupDetailPage", "backup detail")) {
            return false;
        }
        return wait_bool_ready(w, "backupDetailPage", "backup detail",
            "snapshotPreviewLoading", "snapshotPreviewLoaded");
    } };
    const struct {
        const char* label;
        const char* open_fn;
        const char* page;
    } editors[] = {
        { "source", "openBackupSourcePage", "backupSourceEditPage" },
        { "excludes", "openBackupExcludesPage", "backupExcludesEditPage" },
        { "retention", "openBackupRetentionPage", "backupRetentionPage" },
        { "schedule", "openBackupSchedulePage", "backupScheduleEditPage" },
        { "conditions", "openBackupConditionsPage", "backupConditionsEditPage" },
        { "reassign", "openBackupReassignPage", "backupReassignPage" },
        { "full config", "openBackupFullConfigPage", "backupFullConfigPage" },
    };
    for (const auto& ed : editors) {
        const char* label = ed.label;
        const char* fn = ed.open_fn;
        const char* page = ed.page;
        s << MvpScreen { QString::fromLatin1(label), [w, home, label, fn, page] {
            call(w, fn, { home });
            if (!wait_active_page(w, page, label)) {
                return false;
            }
            if (QLatin1String(page) == QLatin1String("backupExcludesEditPage")) {
                const bool done = wait_until([&] {
                    QQuickItem* p = lookup(w, page);
                    bool loading = true;
                    if (!p || !read_bool_prop(p, "asyncChecksLoading", &loading) || loading) {
                        return false;
                    }
                    const QVariant sc = p->property("missingScanCount");
                    return sc.isValid() && sc.toInt() >= 1;
                }, 15000);
                if (!done) {
                    std::fprintf(stderr, "all_mvp_screens: 'excludes' timed out waiting for async checks\n");
                    return false;
                }
                settle(w);
            } else if (QLatin1String(page) == QLatin1String("backupConditionsEditPage")) {
                return wait_bool_ready(w, page, label, "knownNetworksLoading", "knownNetworksLoaded");
            } else if (QLatin1String(page) == QLatin1String("backupSourceEditPage")) {
                return wait_bool_ready(w, page, label, "metadataLoading", nullptr);
            }
            return true;
        } };
    }
    s << MvpScreen { QStringLiteral("backup preview"), [w, home] {
        call(w, "openBackupDryRunPreviewPage", { home, QStringLiteral("{}") });
        if (!wait_active_page(w, "backupPreviewPage", "backup preview")) {
            return false;
        }
        const bool done = wait_until([&] {
            QQuickItem* page = lookup(w, "backupPreviewPage");
            return page && page->property("dryRunState").toString() == QLatin1String("done");
        }, 30000);
        if (!done) {
            std::fprintf(stderr, "all_mvp_screens: 'backup preview' timed out waiting for dryRunState == done\n");
            return false;
        }
        settle(w);
        return true;
    } };
    s << MvpScreen { QStringLiteral("destinations"), open_tab(2, "destinationsListPage", "destinations") };
    s << MvpScreen { QStringLiteral("destination detail"), [w, nas] {
        call(w, "openDestinationDetailById", { nas });
        return wait_active_page(w, "destinationDetailPage", "destination detail");
    } };
    s << MvpScreen { QStringLiteral("destination edit"), [w, nas] {
        call(w, "openDestinationEditPage", { nas });
        return wait_active_page(w, "destinationEditPage", "destination edit");
    } };
    s << MvpScreen { QStringLiteral("maintenance"), [w, nas] {
        call(w, "openDestinationMaintenancePage", { nas });
        return wait_active_page(w, "destinationMaintenancePage", "maintenance");
    } };
    s << MvpScreen { QStringLiteral("adopt backups"), [w, nas] {
        call(w, "openDestinationDetailById", { nas });
        if (!wait_active_page(w, "destinationDetailPage", "adopt backups (detail)")) {
            return false;
        }
        QQuickItem* page = lookup(w, "destinationDetailPage");
        if (!page || !QMetaObject::invokeMethod(page, "openAdoptBackups")) {
            std::fprintf(stderr, "all_mvp_screens: 'adopt backups' failed to invoke openAdoptBackups\n");
            return false;
        }
        if (!wait_active_page(w, "adoptBackupsPage", "adopt backups")) {
            return false;
        }
        return wait_bool_ready(w, "adoptBackupsPage", "adopt backups", "loading", nullptr, 30000);
    } };
    s << MvpScreen { QStringLiteral("recovery kit"), [w, nas] {
        call(w, "openDestinationDetailById", { nas });
        if (!wait_active_page(w, "destinationDetailPage", "recovery kit (detail)")) {
            return false;
        }
        QQuickItem* page = lookup(w, "destinationDetailPage");
        if (!page || !QMetaObject::invokeMethod(page, "openRecoveryKit")) {
            std::fprintf(stderr, "all_mvp_screens: 'recovery kit' failed to invoke openRecoveryKit\n");
            return false;
        }
        if (!wait_active_page(w, "recoveryKitPage", "recovery kit")) {
            return false;
        }
        settle(w);
        return true;
    } };
    s << MvpScreen { QStringLiteral("history"), [w] {
        switch_tab(w, 3);
        if (!wait_active_page(w, "historyPage", "history")) {
            return false;
        }
        if (!w->property("narrowMode").toBool()) {
            if (!wait_active_page(w, "runDetailPage", "history (runDetailPage)")) {
                return false;
            }
            const bool done = wait_until([&] {
                QQuickItem* detail = lookup(w, "runDetailPage");
                bool loaded = false;
                bool loading = true;
                if (!detail || !read_bool_prop(detail, "hasLoadedDetailOnce", &loaded)
                    || !read_bool_prop(detail, "detailLoading", &loading) || !loaded || loading) {
                    return false;
                }
                const QString run_id = detail->property("runId").toString();
                QObject* backend = detail->property("appBackend").value<QObject*>();
                return !run_id.isEmpty() && backend
                    && backend->property("selected_run_id").toString() == run_id;
            }, 15000);
            if (!done) {
                std::fprintf(stderr, "all_mvp_screens: 'history' timed out waiting for runDetailPage load\n");
                return false;
            }
        }
        settle(w);
        return true;
    } };
    s << MvpScreen { QStringLiteral("restore"), [w] {
        switch_tab(w, 4);
        if (!wait_active_page(w, "restorePage", "restore")) {
            return false;
        }
        QQuickItem* restore_page = lookup(w, "restorePage");
        QObject* backend = restore_page ? restore_page->property("appBackend").value<QObject*>() : nullptr;
        if (!backend) {
            if (QQmlContext* ctx = QQmlEngine::contextForObject(w)) {
                backend = ctx->contextProperty(QStringLiteral("appBackend")).value<QObject*>();
            }
        }
        bool loading = true;
        if (!backend || !read_bool_prop(backend, "restore_overview_loading", &loading)) {
            std::fprintf(stderr, "all_mvp_screens: 'restore' missing appBackend.restore_overview_loading\n");
            return false;
        }
        const bool done = wait_until([&] {
            bool cur_loading = true;
            return read_bool_prop(backend, "restore_overview_loading", &cur_loading) && !cur_loading;
        }, 30000);
        if (!done) {
            std::fprintf(stderr, "all_mvp_screens: 'restore' timed out waiting for restore_overview_loading == false\n");
            return false;
        }
        if (!w->property("narrowMode").toBool()) {
            QAbstractItemModel* restore_backups = model_named(w, "restoreBackupsModel");
            if (restore_backups && restore_backups->rowCount() == 1) {
                if (!wait_active_page(w, "restoreSnapshotsPage", "restore (restoreSnapshotsPage)")) {
                    return false;
                }
                QQuickItem* snap_page = lookup(w, "restoreSnapshotsPage");
                bool snap_loading = true;
                bool backend_snaps_loading = true;
                if (!snap_page || !read_bool_prop(snap_page, "loading", &snap_loading)
                    || !read_bool_prop(backend, "restore_snapshots_loading", &backend_snaps_loading)) {
                    std::fprintf(stderr, "all_mvp_screens: 'restore' missing restoreSnapshotsPage loading flags\n");
                    return false;
                }
                const bool snaps_done = wait_until([&] {
                    bool cur_snap = true;
                    bool cur_backend = true;
                    return read_bool_prop(snap_page, "loading", &cur_snap)
                        && read_bool_prop(backend, "restore_snapshots_loading", &cur_backend)
                        && !cur_snap && !cur_backend;
                }, 30000);
                if (!snaps_done) {
                    std::fprintf(stderr, "all_mvp_screens: 'restore' timed out waiting for restoreSnapshotsPage load\n");
                    return false;
                }
            }
        }
        settle(w);
        return true;
    } };
    s << MvpScreen { QStringLiteral("restore snapshots"), [w, home] {
        call(w, "showRestoreSnapshots", { home, QString(), QStringLiteral("Home") });
        if (!wait_active_page(w, "restoreSnapshotsPage", "restore snapshots")) {
            return false;
        }
        QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
        const bool ok = snaps && wait_until([&] { return snaps->rowCount() >= 2; }, 30000);
        if (!ok) {
            std::fprintf(stderr, "all_mvp_screens: 'restore snapshots' expected >= 2 snapshots\n");
            return false;
        }
        settle(w);
        return true;
    } };
    s << MvpScreen { QStringLiteral("browse"), [w] {
        QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
        if (!snaps || snaps->rowCount() < 1) {
            std::fprintf(stderr, "all_mvp_screens: 'browse' requires >= 1 snapshot in restoreSnapshotsModel\n");
            return false;
        }
        call(w, "openSnapshotBrowser",
            { role_value(snaps, 0, "destinationId"), role_value(snaps, 0, "snapshotId") });
        if (!wait_active_page(w, "restoreBrowsePage", "browse")) {
            return false;
        }
        return wait_model_state_done(w, "restoreBrowsePage", "snapshotBrowseModel", "browse");
    } };
    s << MvpScreen { QStringLiteral("restore compare"), [w] {
        QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
        if (!snaps || snaps->rowCount() < 2) {
            std::fprintf(stderr, "all_mvp_screens: 'restore compare' requires >= 2 snapshots in restoreSnapshotsModel\n");
            return false;
        }
        call(w, "openSnapshotCompare",
            { role_value(snaps, 0, "destinationId"),
              role_value(snaps, 1, "snapshotId"),
              role_value(snaps, 0, "snapshotId") });
        if (!wait_active_page(w, "restoreComparePage", "restore compare")) {
            return false;
        }
        return wait_model_state_done(w, "restoreComparePage", "snapshotDiffModel", "restore compare");
    } };
    s << MvpScreen { QStringLiteral("restore search"), [w, home] {
        call(w, "openSnapshotSearch", { home, QStringLiteral("file") });
        if (!wait_active_page(w, "restoreSearchPage", "restore search")) {
            return false;
        }
        return wait_model_state_done(w, "restoreSearchPage", "snapshotSearchModel", "restore search");
    } };
    s << MvpScreen { QStringLiteral("settings"), [w] {
        if (!close_extra_and_wait(w, "settings")) {
            return false;
        }
        call(w, "openSettingsWindow");
        const bool ok = wait_until([] { return find_window_named("settingsWindow") != nullptr; }, 5000);
        if (!ok) {
            std::fprintf(stderr, "all_mvp_screens: 'settings' did not open settingsWindow\n");
        }
        return ok;
    } };
    s << MvpScreen { QStringLiteral("about"), [w] {
        if (!close_extra_and_wait(w, "about")) {
            return false;
        }
        call(w, "openAboutPage");
        const bool ok = wait_until([] { return find_window_named("aboutWindow") != nullptr; }, 5000);
        if (!ok) {
            std::fprintf(stderr, "all_mvp_screens: 'about' did not open aboutWindow\n");
        }
        return ok;
    } };
    s << MvpScreen { QStringLiteral("new backup"), [w] {
        if (!close_extra_and_wait(w, "new backup")) {
            return false;
        }
        call(w, "openNewBackupWizard", { false });
        if (!wait_active_page(w, "newBackupWizard", "new backup")) {
            return false;
        }
        return wait_bool_ready(w, "newBackupWizard", "new backup", "metadataLoading", nullptr);
    } };
    s << MvpScreen { QStringLiteral("add destination"), [w] {
        call(w, "closeWizardLayer");
        if (!wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 5000)) {
            std::fprintf(stderr, "all_mvp_screens: 'add destination' timed out closing previous wizard layer\n");
            return false;
        }
        call(w, "openAddDestinationWizard", { QVariant(), QVariant() });
        if (!wait_active_page(w, "addDestinationWizard", "add destination")) {
            return false;
        }
        if (!wait_bool_ready(w, "wizDestTypeChooser", "add destination",
                "cardsLoading", "cardsLoaded", 15000)) {
            return false;
        }
        QQuickItem* loading_ind = lookup(w, "wizDestCardsLoading");
        QQuickItem* folder_card = lookup(w, "wizDestTypeCard_folder");
        if ((loading_ind && loading_ind->isVisible()) || !folder_card || !folder_card->isVisible()) {
            std::fprintf(stderr, "all_mvp_screens: 'add destination' destination type cards not ready\n");
            return false;
        }
        settle(w);
        return true;
    } };
    return s;
}

} // namespace a11y

namespace {

// AC-M6-09-3 (a), (b): Every activatable control on every MVP screen has a non-empty
// Accessible.name (including IconOnly buttons and ComboBoxes), and status is never color-only.
int names_all_screens_scene(QQuickWindow* w, QObject* /*backend*/, const QString& /*out_path*/,
    const QString& /*lang*/) {
    const QString home = backup_id(w, QStringLiteral("Home"));
    const QString nas = destination_id(w, QStringLiteral("NAS"));
    CHECK(!home.isEmpty() && !nas.isEmpty(), "Home and NAS exist");

    QStringList missing;
    const auto screens = all_mvp_screens(w, home, nas);
    for (const MvpScreen& screen : screens) {
        CHECK(screen.open(), qPrintable(QStringLiteral("AC-M6-09-3: failed to open screen '%1'").arg(screen.label)));
        const auto wins = visible_windows();
        for (QQuickWindow* win : wins) {
            const auto controls = shown_controls(win);
            for (const Control& c : controls) {
                if (c.name.trimmed().isEmpty()) {
                    const QString cls = QString::fromLatin1(c.object->metaObject()->className());
                    const bool kirigami_internal = c.object->objectName().isEmpty()
                        && (cls.startsWith(QLatin1String("NavigationTabButton"))
                            || cls.startsWith(QLatin1String("PrivateActionToolButton"))
                            || cls == QLatin1String("InlineActionIcon"));
                    const bool inline_action_btn = c.object->objectName().isEmpty()
                        && (cls.startsWith(QLatin1String("ToolButton_"))
                            || cls.startsWith(QLatin1String("Button_")))
                        && !c.object->property("text").toString().trimmed().isEmpty();
                    if (!kirigami_internal && !inline_action_btn) {
                        missing << QStringLiteral("%1: %2 (%3) has empty Accessible.name")
                                       .arg(screen.label, c.object->objectName(), cls);
                    }
                }
            }
            // (b) Status indicators on overview cards and list rows carry text, never color alone.
            if (screen.label == QLatin1String("overview") || screen.label == QLatin1String("backups")
                || screen.label == QLatin1String("destinations") || screen.label == QLatin1String("history")) {
                for (const Control& c : controls) {
                    const QString obj = c.object->objectName();
                    if (obj == QLatin1String("overviewBackupCard") || obj == QLatin1String("backupListItem")
                        || obj == QLatin1String("destinationListItem") || obj == QLatin1String("runListItem")) {
                        const QString st = c.object->property("statusText").toString();
                        const QString desc = description_of(c.object);
                        if (st.trimmed().isEmpty()
                            || (!c.name.contains(st, Qt::CaseInsensitive)
                                && !desc.contains(st, Qt::CaseInsensitive))) {
                            missing << QStringLiteral("%1: %2 statusText '%3' missing from accessible text")
                                           .arg(screen.label, obj, st);
                        }
                    }
                }
            }
        }
        // Also verify cancelDryRunButton deterministically while dryRunState is "running".
        if (screen.label == QLatin1String("backup preview")) {
            QQuickItem* page = lookup(w, "backupPreviewPage");
            const QString state = page ? page->property("dryRunState").toString() : QStringLiteral("<null>");
            if (!page || state != QLatin1String("done")) {
                missing << QStringLiteral("backup preview: dryRunState is '%1', expected 'done'").arg(state);
            } else {
                page->setProperty("dryRunState", QStringLiteral("running"));
                settle(w);
                QQuickItem* cancel_btn = lookup(w, "cancelDryRunButton");
                if (!cancel_btn || !cancel_btn->isVisible() || !cancel_btn->isEnabled()
                    || name_of(cancel_btn).trimmed().isEmpty()) {
                    missing << QStringLiteral("backup preview (running): cancelDryRunButton missing or has empty Accessible.name");
                }
                page->setProperty("dryRunState", QStringLiteral("done"));
                settle(w);
            }
        }
    }
    close_extra_windows(w);
    call(w, "closeWizardLayer");

    for (const QString& m : std::as_const(missing)) {
        std::fprintf(stderr, "AC-M6-09-3 empty name: %s\n", qPrintable(m));
    }
    CHECK(missing.isEmpty(), "AC-M6-09-3 (a) every activatable control has non-empty Accessible.name");
    return 0;
}

bool is_container_internal_listview(QQuickItem* item) {
    if (!item || !item->inherits("QQuickListView")) {
        return false;
    }
    QQuickItem* parent = item->parentItem();
    return parent && (parent->inherits("QQuickTabBar") || parent->inherits("QQuickDialogButtonBox"));
}

bool is_inside_list_or_table_row(QQuickItem* item) {
    for (QQuickItem* p = item ? item->parentItem() : nullptr; p; p = p->parentItem()) {
        if (is_container_internal_listview(p)) {
            continue;
        }
        if (p->inherits("QQuickListView") || p->inherits("QQuickTableView")) {
            return true;
        }
    }
    return false;
}

bool is_composite_tab_owner(QQuickItem* item) {
    return item && !is_container_internal_listview(item)
        && (item->inherits("QQuickListView") || item->inherits("QQuickTableView")
            || item->inherits("QQuickSpinBox") || item->inherits("QQuickComboBox"));
}

bool shown_in_window(QQuickItem* item, QQuickWindow* win) {
    if (!item || !win || !item->isVisible() || !item->isEnabled()
        || item->width() <= 0.0 || item->height() <= 0.0) {
        return false;
    }
    bool in_vertical_flickable = false;
    for (QQuickItem* p = item; p; p = p->parentItem()) {
        if (!p->isVisible() || p->opacity() <= 0.01) {
            return false;
        }
        if (p != item && p->inherits("QQuickFlickable")
            && p->property("contentHeight").toDouble() > p->height() + 1.0) {
            in_vertical_flickable = true;
        }
    }
    const QRectF item_rect = item->mapRectToScene(QRectF(0.0, 0.0, item->width(), item->height()));
    const QRectF win_rect(0.0, 0.0, win->width(), win->height());
    if (in_vertical_flickable) {
        // Items below the fold in a scrollable Flickable become visible when Tab scrolls to them.
        return item_rect.right() > win_rect.left() && item_rect.left() < win_rect.right();
    }
    return item_rect.intersects(win_rect);
}

QQuickItem* enclosing_action_toolbar(QQuickItem* item) {
    for (QQuickItem* p = item; p; p = p->parentItem()) {
        const QLatin1String cls(p->metaObject()->className());
        if (cls.contains(QLatin1String("ActionToolBar"))
            || p->objectName() == QLatin1String("pageActionsToolBar")) {
            return p;
        }
    }
    return nullptr;
}

QQuickItem* enclosing_inline_message(QQuickItem* item) {
    for (QQuickItem* p = item; p; p = p->parentItem()) {
        if (QLatin1String(p->metaObject()->className()).contains(QLatin1String("InlineMessage"))) {
            return p;
        }
    }
    return nullptr;
}

bool is_keyboard_list(QQuickItem* item) {
    return item && QLatin1String(item->metaObject()->className()).startsWith(QLatin1String("KeyboardList"));
}

bool expects_populated_view_tab_stop(QQuickItem* item) {
    if (!item || is_container_internal_listview(item)) {
        return false;
    }
    const bool is_kb_list = is_keyboard_list(item);
    const bool is_list = is_kb_list || item->inherits("QQuickListView");
    const bool is_table = item->inherits("QQuickTableView");
    if (!is_list && !is_table) {
        return false;
    }
    if (!is_kb_list && !item->activeFocusOnTab() && item->objectName().isEmpty()) {
        return false;
    }
    const int n = is_table ? item->property("rows").toInt() : item->property("count").toInt();
    if (n <= 0) {
        return false;
    }
    if (item->objectName() == QLatin1String("reassignDestinationsList") && n <= 1) {
        return false;
    }
    return true;
}

// Upstream Kirigami ToolBarLayout with Qt::AlignRight orders initially-visible actions
// right-to-left, while pages whose leading actions flip visible dynamically after creation
// (backupPreviewPage, restoreSnapshotsPage) instantiate delegates left-to-right.
bool right_toolbar_expects_ltr(QQuickItem* tb) {
    if (enclosing_inline_message(tb) != nullptr) {
        return false;
    }
    for (QQuickItem* p = tb; p; p = p->parentItem()) {
        const QString name = p->objectName();
        if (name == QLatin1String("backupPreviewPage")
            || name == QLatin1String("restoreSnapshotsPage")) {
            return true;
        }
    }
    return false;
}

bool action_object_name_is_empty(QQuickItem* item) {
    QObject* act = item ? item->property("action").value<QObject*>() : nullptr;
    return !act || act->objectName().isEmpty();
}

bool is_overflow_toolbar_button(QQuickItem* item, QQuickItem* tb) {
    if (!item || !tb || !item->objectName().isEmpty() || enclosing_action_toolbar(item) != tb) {
        return false;
    }
    if (QQuickItem* layout = tb->property("contentItem").value<QQuickItem*>()) {
        if (QQuickItem* more = layout->property("moreButton").value<QQuickItem*>()) {
            return more == item;
        }
    }
    return QLatin1String(item->metaObject()->className()).startsWith(QLatin1String("PrivateActionToolButton"))
        && action_object_name_is_empty(item)
        && QQmlProperty::read(item, QStringLiteral("icon.name")).toString()
            == QLatin1String("overflow-menu-symbolic");
}

bool is_inline_message_close_button(QQuickItem* item, QQuickItem* im) {
    if (!item || !im || !item->objectName().isEmpty() || enclosing_inline_message(item) != im
        || enclosing_action_toolbar(item) != nullptr) {
        return false;
    }
    return action_object_name_is_empty(item)
        && QQmlProperty::read(item, QStringLiteral("icon.name")).toString()
            == QLatin1String("dialog-close");
}

bool same_visual_row(const QRectF& ra, const QRectF& rb) {
    return (ra.top() < rb.bottom() - 2.0 && rb.top() < ra.bottom() - 2.0)
        || std::abs(ra.center().y() - rb.center().y()) <= 12.0;
}

bool belongs_to_active_page_or_chrome(QQuickItem* item, QQuickWindow* win, const QList<QQuickItem*>& active_pages) {
    if (win->objectName() != QLatin1String("mainWindow") && active_pages.isEmpty()) {
        return true;
    }
    QQuickItem* owning_page = nullptr;
    for (QQuickItem* p = item; p; p = p->parentItem()) {
        if (active_pages.contains(p)) {
            return true;
        }
        if (!owning_page && p->inherits("QQuickPage")) {
            owning_page = p;
        }
    }
    if (!owning_page) {
        return true;
    }
    return false;
}

QQuickItem* match_expected_tab_item(QQuickItem* cur, const QList<QQuickItem*>& expected) {
    if (!cur) {
        return nullptr;
    }
    if (expected.contains(cur)) {
        return cur;
    }
    for (QQuickItem* p = cur->parentItem(); p; p = p->parentItem()) {
        if (is_composite_tab_owner(p) && expected.contains(p)) {
            return p;
        }
    }
    return nullptr;
}

QQuickWindow* target_window_for_screen(QQuickWindow* main_w, const QString& label) {
    if (label == QLatin1String("settings")) {
        return find_window_named("settingsWindow");
    }
    if (label == QLatin1String("about")) {
        return find_window_named("aboutWindow");
    }
    return main_w;
}

QRectF scene_box(QQuickItem* item) {
    return item->mapRectToScene(QRectF(0.0, 0.0, item->width(), item->height()));
}

int tab_region_for_item(QQuickItem* item, const QList<QQuickItem*>& sorted_pages) {
    if (sorted_pages.isEmpty()) {
        return 0;
    }
    for (QQuickItem* p = item; p; p = p->parentItem()) {
        const int idx = sorted_pages.indexOf(p);
        if (idx >= 0) {
            return 1 + idx;
        }
    }
    const double item_top = scene_box(item).top();
    double first_page_top = scene_box(sorted_pages.first()).top();
    for (QQuickItem* pg : sorted_pages) {
        first_page_top = std::min(first_page_top, scene_box(pg).top());
    }
    return item_top < first_page_top - 1.0 ? 0 : 100;
}

bool visual_order_ok(const QRectF& ra, const QRectF& rb) {
    return same_visual_row(ra, rb) ? (rb.left() >= ra.left() - 2.0) : (rb.top() >= ra.top() - 2.0);
}

QList<QQuickItem*> collect_expected_tab_items(QQuickWindow* target_win,
    const QList<Control>& controls, const QList<QQuickItem*>& sorted_pages) {
    QList<QQuickItem*> expected;
    auto has_composite_ancestor = [](QQuickItem* item, const QList<QQuickItem*>& list) {
        for (QQuickItem* p = item->parentItem(); p; p = p->parentItem()) {
            if (is_composite_tab_owner(p) && list.contains(p)) {
                return true;
            }
        }
        return false;
    };
    auto add_if_eligible = [&](QQuickItem* item) {
        if (!item || (!item->activeFocusOnTab() && !expects_populated_view_tab_stop(item))
            || is_container_internal_listview(item)
            || is_inside_list_or_table_row(item)
            || !shown_in_window(item, target_win)
            || !belongs_to_active_page_or_chrome(item, target_win, sorted_pages)
            || expected.contains(item)) {
            return;
        }
        expected << item;
    };

    for (const Control& c : controls) {
        add_if_eligible(c.item);
    }
    QList<QQuickItem*> visual;
    collect_visual_descendants(target_win->contentItem(), visual);
    for (QQuickItem* item : std::as_const(visual)) {
        add_if_eligible(item);
    }
    // Remove internal children of composite controls (ListView/TableView/SpinBox/ComboBox).
    QList<QQuickItem*> deduped;
    for (QQuickItem* item : std::as_const(expected)) {
        if (!has_composite_ancestor(item, expected)) {
            deduped << item;
        }
    }
    std::sort(deduped.begin(), deduped.end(), [&](QQuickItem* a, QQuickItem* b) {
        const int reg_a = tab_region_for_item(a, sorted_pages);
        const int reg_b = tab_region_for_item(b, sorted_pages);
        if (reg_a != reg_b) {
            return reg_a < reg_b;
        }
        QQuickItem* tb_a = enclosing_action_toolbar(a);
        if (tb_a && tb_a == enclosing_action_toolbar(b)
            && (tb_a->property("alignment").toInt() & Qt::AlignRight)) {
            const bool a_overflow = is_overflow_toolbar_button(a, tb_a);
            const bool b_overflow = is_overflow_toolbar_button(b, tb_a);
            if (a_overflow != b_overflow) {
                return b_overflow;
            }
            return right_toolbar_expects_ltr(tb_a)
                ? (scene_box(a).left() < scene_box(b).left())
                : (scene_box(a).left() > scene_box(b).left());
        }
        const QRectF ra = scene_box(a);
        const QRectF rb = scene_box(b);
        return same_visual_row(ra, rb) ? (ra.left() < rb.left()) : (ra.top() < rb.top());
    });
    return deduped;
}

void check_tab_visual_order(const QString& screen_label, const QList<QQuickItem*>& visited,
    const QList<QQuickItem*>& sorted_pages, QStringList& issues, int& overflow_matches,
    int& right_tb_pairs) {
    for (int i = 1; i < visited.size(); ++i) {
        QQuickItem* a = visited.at(i - 1);
        QQuickItem* b = visited.at(i);
        const int reg_a = tab_region_for_item(a, sorted_pages);
        const int reg_b = tab_region_for_item(b, sorted_pages);
        if (reg_b < reg_a) {
            issues << QStringLiteral("%1: Tab jumped backwards across regions from %2 (r%3) to %4 (r%5)")
                          .arg(screen_label, a->objectName()).arg(reg_a)
                          .arg(b->objectName()).arg(reg_b);
            continue;
        }
        if (reg_a != reg_b) {
            continue;
        }
        const QRectF ra = scene_box(a);
        const QRectF rb = scene_box(b);
        QQuickItem* tb_a = enclosing_action_toolbar(a);
        QQuickItem* im_a = enclosing_inline_message(a);
        if (tb_a && tb_a == enclosing_action_toolbar(b)
            && (tb_a->property("alignment").toInt() & Qt::AlignRight)) {
            // Right-aligned ActionToolBar matches collect_expected_tab_items:
            // fixed direction per toolbar followed by the optional trailing overflow button.
            const bool a_overflow = is_overflow_toolbar_button(a, tb_a);
            const bool b_overflow = is_overflow_toolbar_button(b, tb_a);
            if (a_overflow || b_overflow) {
                ++overflow_matches;
            }
            if (!same_visual_row(ra, rb)) {
                issues << QStringLiteral("%1: right-aligned ActionToolBar items not on same row from %2 (%3,%4) to %5 (%6,%7)")
                              .arg(screen_label, a->objectName())
                              .arg(ra.left(), 0, 'f', 0).arg(ra.top(), 0, 'f', 0)
                              .arg(b->objectName())
                              .arg(rb.left(), 0, 'f', 0).arg(rb.top(), 0, 'f', 0);
            } else if (a_overflow) {
                issues << QStringLiteral("%1: right-aligned ActionToolBar overflow button was not last (%2 -> %3)")
                              .arg(screen_label, a->objectName(), b->objectName());
            } else if (b_overflow) {
                if (rb.left() < ra.left() - 2.0) {
                    issues << QStringLiteral("%1: right-aligned ActionToolBar overflow button not at right (%2 %3 -> %4 %5)")
                                  .arg(screen_label, a->objectName()).arg(ra.left(), 0, 'f', 0)
                                  .arg(b->objectName()).arg(rb.left(), 0, 'f', 0);
                }
            } else {
                ++right_tb_pairs;
                const bool expect_ltr = right_toolbar_expects_ltr(tb_a);
                const bool ok = expect_ltr ? (rb.left() >= ra.left() - 2.0) : (rb.left() <= ra.left() + 2.0);
                if (!ok) {
                    issues << QStringLiteral("%1: right-aligned ActionToolBar out of expected %2 order from %3 (%4) to %5 (%6)")
                                  .arg(screen_label,
                                      expect_ltr ? QStringLiteral("left-to-right") : QStringLiteral("right-to-left"),
                                      a->objectName()).arg(ra.left(), 0, 'f', 0)
                                  .arg(b->objectName()).arg(rb.left(), 0, 'f', 0);
                }
            }
        } else if (im_a && im_a == enclosing_inline_message(b)) {
            // Upstream Kirigami InlineMessage orders its right-aligned actions before its close button.
            const bool a_close = is_inline_message_close_button(a, im_a);
            const bool b_close = is_inline_message_close_button(b, im_a);
            if (a_close) {
                issues << QStringLiteral("%1: InlineMessage close button preceded action (%2 -> %3)")
                              .arg(screen_label, a->objectName(), b->objectName());
            } else if (b_close) {
                const QRectF im_box = scene_box(im_a);
                const bool single_line = im_box.height() <= ra.height() * 1.8;
                const bool y_ok = single_line
                    ? same_visual_row(ra, rb)
                    : (rb.top() >= im_box.top() - 2.0 && rb.bottom() <= ra.bottom() + 2.0);
                if (!y_ok || rb.left() < ra.left() - 2.0 || rb.right() < ra.right() - 2.0) {
                    issues << QStringLiteral("%1: InlineMessage close button out of alignment from %2 (%3,%4) to %5 (%6,%7)")
                                  .arg(screen_label, a->objectName())
                                  .arg(ra.left(), 0, 'f', 0).arg(ra.top(), 0, 'f', 0)
                                  .arg(b->objectName())
                                  .arg(rb.left(), 0, 'f', 0).arg(rb.top(), 0, 'f', 0);
                }
            } else if (!same_visual_row(ra, rb) || rb.left() > ra.left() + 2.0) {
                issues << QStringLiteral("%1: InlineMessage actions out of order from %2 (%3,%4) to %5 (%6,%7)")
                              .arg(screen_label, a->objectName())
                              .arg(ra.left(), 0, 'f', 0).arg(ra.top(), 0, 'f', 0)
                              .arg(b->objectName())
                              .arg(rb.left(), 0, 'f', 0).arg(rb.top(), 0, 'f', 0);
            }
        } else if (!visual_order_ok(ra, rb)) {
            issues << QStringLiteral("%1: Tab out of visual order from %2 (%3,%4) to %5 (%6,%7)")
                          .arg(screen_label, a->objectName())
                          .arg(ra.left(), 0, 'f', 0).arg(ra.top(), 0, 'f', 0)
                          .arg(b->objectName())
                          .arg(rb.left(), 0, 'f', 0).arg(rb.top(), 0, 'f', 0);
        }
    }
}

// AC-M6-09-2 (a), (b): Tab focus chain traverses every Tab-reachable activatable control once
// in visible order on every MVP screen, wraps around, and Enter/Space activates controls.
int tab_chain_scene(QQuickWindow* w, QObject* /*backend*/, const QString& /*out_path*/,
    const QString& /*lang*/) {
    const QString home = backup_id(w, QStringLiteral("Home"));
    const QString nas = destination_id(w, QStringLiteral("NAS"));
    CHECK(!home.isEmpty() && !nas.isEmpty(), "Home and NAS exist");

    QStringList issues;
    int visited_list_views = 0;
    int overflow_matches = 0;
    int right_tb_pairs = 0;
    const auto screens = all_mvp_screens(w, home, nas);
    for (const MvpScreen& screen : screens) {
        CHECK(screen.open(), qPrintable(QStringLiteral("AC-M6-09-2: failed to open screen '%1'").arg(screen.label)));
        QQuickWindow* target_win = target_window_for_screen(w, screen.label);
        CHECK(target_win != nullptr,
            qPrintable(QStringLiteral("AC-M6-09-2: missing window for screen '%1'").arg(screen.label)));
        const auto controls = shown_controls(target_win);
        QList<QQuickItem*> sorted_pages = visible_active_pages(target_win);
        std::sort(sorted_pages.begin(), sorted_pages.end(), [](QQuickItem* a, QQuickItem* b) {
            return scene_box(a).left() < scene_box(b).left();
        });
        const QList<QQuickItem*> expected_tab_items = collect_expected_tab_items(target_win, controls, sorted_pages);
        if (expected_tab_items.isEmpty()) {
            issues << QStringLiteral("%1: no Tab-focusable controls found").arg(screen.label);
            continue;
        }

        // Start from the visually first expected item and traverse one full Tab cycle.
        expected_tab_items.first()->forceActiveFocus(Qt::TabFocusReason);
        QQuickItem* initial_focus = target_win->activeFocusItem();
        if (!initial_focus) {
            issues << QStringLiteral("%1: initial activeFocusItem is null").arg(screen.label);
            continue;
        }
        QList<QQuickItem*> visited;
        QList<QQuickItem*> revisited;
        QQuickItem* prev_raw_cur = nullptr;
        QQuickItem* prev_matched = nullptr;
        bool wrapped = false;
        const int max_steps = static_cast<int>(expected_tab_items.size()) * 2
            + static_cast<int>(controls.size()) + 25;
        for (int step = 0; step < max_steps; ++step) {
            QQuickItem* cur = target_win->activeFocusItem();
            if (!cur) {
                issues << QStringLiteral("%1: Tab moved focus to null at step %2").arg(screen.label).arg(step);
                break;
            }
            QQuickItem* matched = match_expected_tab_item(cur, expected_tab_items);
            if (!matched) {
                issues << QStringLiteral("%1: Tab stopped on unexpected control %2 (%3)")
                              .arg(screen.label, cur->objectName(),
                                  QString::fromLatin1(cur->metaObject()->className()));
            } else if (matched == prev_matched) {
                if (cur != prev_raw_cur) {
                    issues << QStringLiteral("%1: Tab moved within composite control %2 to %3")
                                  .arg(screen.label, matched->objectName(), cur->objectName());
                }
            } else if (visited.contains(matched)) {
                if (matched == visited.first()) {
                    wrapped = true;
                    break;
                }
                revisited << matched;
            } else {
                visited << matched;
                if (expects_populated_view_tab_stop(matched)) {
                    ++visited_list_views;
                }
            }
            if (expected_tab_items.size() == 1 && step > 0 && cur == initial_focus) {
                wrapped = true;
                break;
            }
            prev_raw_cur = cur;
            prev_matched = matched;
            press_tab(target_win);
        }

        if (!wrapped) {
            issues << QStringLiteral("%1: Tab focus chain did not wrap back to %2")
                          .arg(screen.label, visited.isEmpty() ? QStringLiteral("<none>") : visited.first()->objectName());
        }
        for (QQuickItem* exp : std::as_const(expected_tab_items)) {
            if (!visited.contains(exp)) {
                if (expects_populated_view_tab_stop(exp)) {
                    issues << QStringLiteral("%1: Tab never reached populated view %2 (%3)")
                                  .arg(screen.label, exp->objectName(),
                                      QString::fromLatin1(exp->metaObject()->className()));
                } else {
                    issues << QStringLiteral("%1: Tab never reached %2 (%3)")
                                  .arg(screen.label, exp->objectName(),
                                      QString::fromLatin1(exp->metaObject()->className()));
                }
            }
        }
        for (QQuickItem* rev : std::as_const(revisited)) {
            issues << QStringLiteral("%1: Tab visited %2 twice before wrapping")
                          .arg(screen.label, rev->objectName());
        }
        check_tab_visual_order(screen.label, visited, sorted_pages, issues, overflow_matches, right_tb_pairs);

        // Also verify cancelDryRunButton is reachable via Tab while dryRunState is "running".
        if (screen.label == QLatin1String("backup preview")) {
            QQuickItem* page = lookup(w, "backupPreviewPage");
            const QString state = page ? page->property("dryRunState").toString() : QStringLiteral("<null>");
            if (!page || state != QLatin1String("done")) {
                issues << QStringLiteral("backup preview: dryRunState is '%1', expected 'done'").arg(state);
            } else {
                page->setProperty("dryRunState", QStringLiteral("running"));
                settle(w);
                QQuickItem* cancel_btn = lookup(w, "cancelDryRunButton");
                const auto running_controls = shown_controls(w);
                QQuickItem* first_tab = nullptr;
                for (const Control& c : running_controls) {
                    if (c.item && c.item->activeFocusOnTab() && !is_inside_list_or_table_row(c.item)) {
                        first_tab = c.item;
                        break;
                    }
                }
                bool reached_cancel = false;
                if (cancel_btn && cancel_btn->isVisible() && cancel_btn->activeFocusOnTab() && first_tab) {
                    first_tab->forceActiveFocus(Qt::TabFocusReason);
                    const int limit = static_cast<int>(running_controls.size()) * 2 + 25;
                    for (int step = 0; step < limit; ++step) {
                        if (w->activeFocusItem() == cancel_btn) {
                            reached_cancel = true;
                            break;
                        }
                        press_tab(w);
                    }
                }
                if (!reached_cancel) {
                    issues << QStringLiteral("backup preview (running): Tab never reached cancelDryRunButton");
                }
                page->setProperty("dryRunState", QStringLiteral("done"));
                settle(w);
            }
        }
    }
    close_extra_windows(w);
    call(w, "closeWizardLayer");

    // (b) Enter/Space activates controls (test CheckBox Space toggle & TabBar Return/Space).
    switch_tab(w, 0);
    CHECK(wait_active_page(w, "overviewPage", "overview (activation test)"),
        "overviewPage active before openBackupConditionsPage");
    call(w, "openBackupConditionsPage", { home });
    CHECK(wait_active_page(w, "backupConditionsEditPage", "conditions"),
        "backupConditionsEditPage active for Space activation test");
    CHECK(wait_bool_ready(w, "backupConditionsEditPage", "conditions",
              "knownNetworksLoading", "knownNetworksLoaded"),
        "backupConditionsEditPage finished loading known networks");
    QQuickItem* ac_box = lookup(w, "requireAcCheck");
    CHECK2(ac_box != nullptr, ac_box && ac_box->isVisible() && ac_box->isEnabled(),
        "requireAcCheck visible and enabled for Space activation test");
    const bool before_checked = ac_box->property("checked").toBool();
    ac_box->forceActiveFocus(Qt::TabFocusReason);
    send_key(w, Qt::Key_Space);
    CHECK(wait_until([&] { return ac_box->property("checked").toBool() != before_checked; }, 2000),
        "AC-M6-09-2 (b) Space toggles checkbox");
    // Restore original state and verify it reverted.
    send_key(w, Qt::Key_Space);
    CHECK(wait_until([&] { return ac_box->property("checked").toBool() == before_checked; }, 2000),
        "AC-M6-09-2 (b) second Space restores checkbox");

    // Also verify Return activates a PageTab.
    switch_tab(w, 1);
    CHECK(wait_active_page(w, "backupsListPage", "backups (activation test)"),
        "backupsListPage active before Return activation test");
    QQuickItem* tab0 = nullptr;
    const auto tab_controls = shown_controls(w);
    for (const Control& c : tab_controls) {
        if (c.role == QAccessible::PageTab && c.item) {
            tab0 = c.item;
            break;
        }
    }
    CHECK(tab0 != nullptr, "first PageTab found for Return activation test");
    tab0->forceActiveFocus(Qt::TabFocusReason);
    send_key(w, Qt::Key_Return);
    CHECK(wait_until([&] { return lookup(w, "overviewPage") != nullptr; }, 3000),
        "AC-M6-09-2 (b) Return activates PageTab");

    CHECK(visited_list_views > 0, "AC-M6-09-2 (a) Tab traversal covered at least one ListView/TableView");
    CHECK(right_tb_pairs > 0, "AC-M6-09-2 (a) right-aligned ActionToolBar direction check exercised");
    CHECK(overflow_matches > 0, "AC-M6-09-2 (a) ActionToolBar overflow button identification exercised");
    for (const QString& iss : std::as_const(issues)) {
        std::fprintf(stderr, "AC-M6-09-2 tab-chain: %s\n", qPrintable(iss));
    }
    CHECK(issues.isEmpty(), "AC-M6-09-2 (a) Tab reaches every activatable control once");
    return 0;
}

} // namespace

void run_m6_s09_scene(QQuickWindow* window, QObject* backend, const QString& scene,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path, const QString& lang) {
    int rc = 99;
    if (scene == QLatin1String("m6-s09-destructive")) {
        rc = destructive_scene(window, backend, out_path, lang);
    } else if (scene == QLatin1String("m6-s09-remove-config")) {
        rc = remove_config_scene(window, backend, out_path, lang);
    } else if (scene == QLatin1String("m6-s09-names")) {
        rc = names_all_screens_scene(window, backend, out_path, lang);
    } else if (scene == QLatin1String("m6-s09-tab-chain")) {
        rc = tab_chain_scene(window, backend, out_path, lang);
    } else {
        smoke_fail("M6-S09", QStringLiteral("unknown scene %1").arg(scene));
    }
    if (rc != 0) {
        smoke_fail("M6-S09", QStringLiteral("scene %1 failed").arg(scene));
    }
    if (!warnings->isEmpty()) {
        smoke_fail("M6-S09", QStringLiteral("QML warnings:\n%1").arg(warnings->join(QLatin1Char('\n'))));
    }
    if (!out_path.isEmpty() && !save_screenshot(window, out_path)) {
        smoke_fail("M6-S09", QStringLiteral("save screenshot"));
    }
    QCoreApplication::exit(0);
}

} // namespace kestic::smoke
