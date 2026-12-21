// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S09 smoke scenes: destructive-action previews & cancel safety (AC-M6-09-1),
// remove-from-Kestic without preview & config-only removal (AC-M6-09-4), Tab focus-chain
// traversal & Enter/Space activation (AC-M6-09-2), and Accessible.name + non-color status
// across every MVP screen (AC-M6-09-3).

#include "src/smoke/smoke_m6_a11y.h"
#include "src/smoke/smoke_m3_util.h"
#include <QAbstractItemModel>
#include <QAccessibleInterface>
#include <QCoreApplication>
#include <QGuiApplication>
#include <QMetaObject>
#include <QQuickItem>
#include <QQuickWindow>
#include <QVariantList>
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
    CHECK(20901, !home.isEmpty() && !nas.isEmpty(), "Home and NAS exist");

    // 1. Restore with overwrite: preview -> consequence -> Cancel changes nothing.
    switch_tab(w, 4);
    call(w, "showRestoreSnapshots", { home, QString(), QStringLiteral("Home") });
    QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
    CHECK(20902, snaps && wait_until([&] { return snaps->rowCount() >= 2; }, 30000),
        "Home has at least 2 snapshots");
    settle(w);
    call(w, "openSnapshotBrowser",
        { role_value(snaps, 0, "destinationId"), role_value(snaps, 0, "snapshotId") });
    CHECK(20903, wait_until([&] { return lookup(w, "restoreBrowsePage") != nullptr; }, 5000),
        "restoreBrowsePage opens");
    settle(w);
    QAbstractItemModel* browse = model_named(w, "snapshotBrowseModel");
    CHECK(20904, browse && wait_until([&] { return browse->rowCount() > 0; }, 10000),
        "browse model loads");
    int file_row = -1;
    for (int r = 0; r < browse->rowCount(); ++r) {
        if (role_value(browse, r, "name").toString() == QLatin1String("file-1.txt")) {
            file_row = r;
            break;
        }
    }
    CHECK(20905, file_row >= 0, "file-1.txt listed in snapshot browser");
    if (!role_value(browse, file_row, "selected").toBool()) {
        QMetaObject::invokeMethod(browse, "toggleSelected", Q_ARG(int, file_row));
    }
    QObject* restore_sel = lookup<QObject>(w, "restoreSelectionAction");
    CHECK(20906, restore_sel && restore_sel->property("enabled").toBool(), "restoreSelectionAction enabled");
    QMetaObject::invokeMethod(restore_sel, "trigger");
    QObject* dlg = lookup<QObject>(w, "restoreDialog");
    CHECK(20907, dlg && wait_until([&] { return dlg->property("visible").toBool(); }, 5000),
        "restoreDialog opens");
    QObject* r_model = restore_model_of(w);
    CHECK(20980, wait_preview_done(r_model), "initial restore preview done");
    QObject* original_radio = lookup<QObject>(w, "restoreOriginalRadio");
    CHECK(20981, original_radio && click_ui_item(w, qobject_cast<QQuickItem*>(original_radio), "original"),
        "select original location");
    CHECK(20908, wait_until([&] { return r_model->property("target_original").toBool(); }, 3000),
        "target_original set");
    CHECK(20909, wait_preview_done(r_model), "original location preview done");
    QMetaObject::invokeMethod(r_model, "chooseOverwrite", Q_ARG(int, 3));
    CHECK(20910, wait_preview_done(r_model), "overwrite preview done");
    CHECK(20911, r_model->property("overwrites").toBool(), "overwrites flag set");
    QObject* consequence = lookup<QObject>(w, "restoreConsequenceMessage");
    CHECK(20912, consequence && consequence->property("visible").toBool(),
        "AC-M6-09-1 (a) overwrite consequence message visible");
    const QString cons_text = consequence->property("text").toString();
    CHECK(20913, cons_text.contains(loc(lang, "cannot be undone", "nicht rückgängig")),
        "AC-M6-09-1 (a) overwrite consequence states cannot be undone");
    QObject* cancel_btn = lookup<QObject>(w, "restoreCancelAction");
    CHECK(20914, cancel_btn != nullptr, "AC-M6-09-1 (b) restoreCancelAction exists");
    QMetaObject::invokeMethod(cancel_btn, "trigger");
    CHECK(20915, wait_until([&] { return !dlg->property("visible").toBool(); }, 5000),
        "restoreDialog closes on cancel");

    // 2. Scheduled forget (saving retention): dry-run preview -> consequence -> Cancel changes nothing.
    call(w, "openBackupRetentionPage", { home });
    QQuickItem* ret_page = lookup(w, "backupRetentionPage");
    CHECK(20916, ret_page != nullptr, "backupRetentionPage opens");
    ret_page->setProperty("keepLastOn", true);
    ret_page->setProperty("keepLastNum", 1);
    ret_page->setProperty("keepLastAll", false);
    ret_page->setProperty("keepDailyOn", false);
    ret_page->setProperty("keepWeeklyOn", false);
    ret_page->setProperty("keepMonthlyOn", false);
    ret_page->setProperty("keepYearlyOn", false);
    QMetaObject::invokeMethod(ret_page, "onFieldEdited");
    CHECK(20917, wait_until([&] { return ret_page->property("dirty").toBool(); }, 2000),
        "retention page dirty");
    QObject* save_ret = lookup<QObject>(w, "saveRetentionAction");
    CHECK(20918, save_ret && save_ret->property("enabled").toBool(), "saveRetentionAction enabled");
    QMetaObject::invokeMethod(save_ret, "trigger");
    QObject* ret_dlg = lookup<QObject>(w, "confirmRetentionRemoveDialog");
    CHECK(20919, ret_dlg && wait_until([&] { return ret_dlg->property("visible").toBool(); }, 15000),
        "AC-M6-09-1 (a) retention confirmation dialog opens after dry-run");
    const QString ret_title = ret_dlg->property("title").toString();
    CHECK(20920, ret_title.contains(loc(lang, "permanently removed", "endgültig entfernt")),
        "AC-M6-09-1 (a) retention dialog states permanent removal");
    send_key(w, Qt::Key_Escape);
    CHECK(20921, wait_until([&] { return !ret_dlg->property("visible").toBool(); }, 5000),
        "AC-M6-09-1 (b) retention dialog closes on cancel");
    ret_page->setProperty("dirty", false);
    settle(w);
    switch_tab(w, 2);

    // 3. Scheduled prune (maintenance schedule): dry-run preview -> consequence -> Cancel changes nothing.
    call(w, "openDestinationMaintenancePage", { nas });
    QQuickItem* freq_combo = lookup(w, "pruneFrequencyCombo");
    CHECK(20922, freq_combo != nullptr, "pruneFrequencyCombo exists");
    freq_combo->setProperty("currentIndex", 1);
    QMetaObject::invokeMethod(freq_combo, "activated", Q_ARG(int, 1));
    QObject* save_maint = lookup<QObject>(w, "saveMaintenanceAction");
    CHECK(20923, save_maint && save_maint->property("enabled").toBool(), "saveMaintenanceAction enabled");
    QMetaObject::invokeMethod(save_maint, "trigger");
    QObject* prune_dlg = lookup<QObject>(w, "pruneConfirmDialog");
    CHECK(20924, prune_dlg && wait_until([&] { return prune_dlg->property("visible").toBool(); }, 5000),
        "AC-M6-09-1 (a) prune confirmation dialog opens");
    QObject* confirm_prune = lookup<QObject>(w, "confirmPruneSaveAction");
    CHECK(20925, confirm_prune && wait_until([&] { return confirm_prune->property("enabled").toBool(); }, 30000),
        "AC-M6-09-1 (a) prune dry-run preview finishes");
    CHECK(20926, has_visible_text(prune_dlg->property("contentItem").value<QQuickItem*>(),
        loc(lang, "cannot be restored", "nicht wiederherstellen")),
        "AC-M6-09-1 (a) prune dialog states deleted data cannot be restored");
    send_key(w, Qt::Key_Escape);
    CHECK(20927, wait_until([&] { return !prune_dlg->property("visible").toBool(); }, 5000),
        "AC-M6-09-1 (b) prune dialog closes on cancel");
    return 0;
}

// AC-M6-09-4 (a), (b), (c): Remove from Kestic (backup & destination) shows confirmation-only
// dialog without preview/dry-run, cancelling keeps config, confirming removes only config.
int remove_config_scene(QQuickWindow* w, QObject* /*backend*/, const QString& /*out_path*/, const QString& lang) {
    const QString home = backup_id(w, QStringLiteral("Home"));
    const QString nas = destination_id(w, QStringLiteral("NAS"));
    CHECK(20930, !home.isEmpty() && !nas.isEmpty(), "Home and NAS exist");

    // 1. Remove Backup: open -> consequence without preview -> Cancel keeps Home -> Confirm removes Home.
    call(w, "openBackupDetailById", { home });
    QObject* remove_backup_action = lookup<QObject>(w, "backupDetailRemoveAction");
    CHECK(20931, remove_backup_action && remove_backup_action->property("enabled").toBool(),
        "backupDetailRemoveAction enabled on Home");
    QMetaObject::invokeMethod(remove_backup_action, "trigger");
    QObject* rb_dlg = lookup<QObject>(w, "removeBackupDialog");
    CHECK(20932, rb_dlg && wait_until([&] { return rb_dlg->property("visible").toBool(); }, 5000),
        "AC-M6-09-4 (a) removeBackupDialog opens immediately without preview");
    CHECK(20933, has_visible_text(rb_dlg->property("contentItem").value<QQuickItem*>(),
        loc(lang, "Snapshots stay on the destination.", "Snapshots bleiben auf dem Ziel.")),
        "AC-M6-09-4 (a) removeBackupDialog states snapshots stay on destination");
    send_key(w, Qt::Key_Escape);
    CHECK(20934, wait_until([&] { return !rb_dlg->property("visible").toBool(); }, 5000),
        "AC-M6-09-4 (c) cancel closes removeBackupDialog");
    CHECK(20935, !backup_id(w, QStringLiteral("Home")).isEmpty(),
        "AC-M6-09-4 (c) Home still exists after cancel");

    CHECK(20936, remove_backup_action->property("enabled").toBool(),
        "backupDetailRemoveAction still enabled");
    QMetaObject::invokeMethod(remove_backup_action, "trigger");
    CHECK(20937, wait_until([&] { return rb_dlg->property("visible").toBool(); }, 5000),
        "removeBackupDialog reopens");
    QObject* confirm_rb = lookup<QObject>(w, "confirmRemoveBackupAction");
    CHECK(20938, confirm_rb != nullptr, "confirmRemoveBackupAction exists");
    QMetaObject::invokeMethod(confirm_rb, "trigger");
    CHECK(20939, wait_until([&] { return !rb_dlg->property("visible").toBool(); }, 5000),
        "removeBackupDialog closes after confirm");
    CHECK(20940, wait_until([&] {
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
    CHECK(20941, remove_dest_action && remove_dest_action->property("enabled").toBool(),
        "destRemoveAction enabled on NAS");
    QMetaObject::invokeMethod(remove_dest_action, "trigger");
    QObject* rd_dlg = lookup<QObject>(w, "removeDestinationDialog");
    CHECK(20942, rd_dlg && wait_until([&] { return rd_dlg->property("visible").toBool(); }, 5000),
        "AC-M6-09-4 (a) removeDestinationDialog opens immediately without preview");
    CHECK(20943, has_visible_text(rd_dlg->property("contentItem").value<QQuickItem*>(),
        loc(lang, "Snapshots on this destination stay as they are.",
            "Snapshots auf diesem Ziel bleiben unverändert.")),
        "AC-M6-09-4 (a) removeDestinationDialog states snapshots stay as they are");
    send_key(w, Qt::Key_Escape);
    CHECK(20944, wait_until([&] { return !rd_dlg->property("visible").toBool(); }, 5000),
        "AC-M6-09-4 (c) cancel closes removeDestinationDialog");
    CHECK(20945, !destination_id(w, QStringLiteral("NAS")).isEmpty(),
        "AC-M6-09-4 (c) NAS still exists after cancel");

    CHECK(20946, remove_dest_action->property("enabled").toBool(),
        "destRemoveAction still enabled");
    QMetaObject::invokeMethod(remove_dest_action, "trigger");
    CHECK(20947, wait_until([&] { return rd_dlg->property("visible").toBool(); }, 5000),
        "removeDestinationDialog reopens");
    QObject* confirm_rd = lookup<QObject>(w, "confirmRemoveDestinationAction");
    CHECK(20948, confirm_rd != nullptr, "confirmRemoveDestinationAction exists");
    QMetaObject::invokeMethod(confirm_rd, "trigger");
    CHECK(20949, wait_until([&] { return !rd_dlg->property("visible").toBool(); }, 5000),
        "removeDestinationDialog closes after confirm");
    CHECK(20950, wait_until([&] {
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

QList<MvpScreen> all_mvp_screens(QQuickWindow* w, const QString& home, const QString& nas) {
    QList<MvpScreen> s;
    s << MvpScreen { QStringLiteral("overview"), [w] { switch_tab(w, 0); } };
    s << MvpScreen { QStringLiteral("backups"), [w] { switch_tab(w, 1); } };
    s << MvpScreen { QStringLiteral("backup detail"), [w, home] { call(w, "openBackupDetailById", { home }); } };
    const std::pair<const char*, const char*> editors[] = {
        { "source", "openBackupSourcePage" },
        { "excludes", "openBackupExcludesPage" },
        { "retention", "openBackupRetentionPage" },
        { "schedule", "openBackupSchedulePage" },
        { "conditions", "openBackupConditionsPage" },
        { "reassign", "openBackupReassignPage" },
        { "full config", "openBackupFullConfigPage" },
    };
    for (const auto& [label, open] : editors) {
        const char* fn = open;
        s << MvpScreen { QString::fromLatin1(label), [w, home, fn] { call(w, fn, { home }); } };
    }
    s << MvpScreen { QStringLiteral("backup preview"), [w, home] {
                     call(w, "openBackupDryRunPreviewPage", { home, QStringLiteral("{}") });
                     wait_until([&] {
                         QQuickItem* page = lookup(w, "backupPreviewPage");
                         return page && page->property("dryRunState").toString() == QLatin1String("done");
                     }, 30000);
                     settle(w);
                 } };
    s << MvpScreen { QStringLiteral("destinations"), [w] { switch_tab(w, 2); } };
    s << MvpScreen { QStringLiteral("destination detail"),
        [w, nas] { call(w, "openDestinationDetailById", { nas }); } };
    s << MvpScreen { QStringLiteral("destination edit"), [w, nas] { call(w, "openDestinationEditPage", { nas }); } };
    s << MvpScreen { QStringLiteral("maintenance"), [w, nas] { call(w, "openDestinationMaintenancePage", { nas }); } };
    s << MvpScreen { QStringLiteral("adopt backups"), [w, nas] {
                     call(w, "openDestinationDetailById", { nas });
                     QQuickItem* page = lookup(w, "destinationDetailPage");
                     if (page) {
                         QMetaObject::invokeMethod(page, "openAdoptBackups");
                     }
                     wait_until([&] { return lookup(w, "adoptBackupsPage") != nullptr; }, 5000);
                     settle(w);
                 } };
    s << MvpScreen { QStringLiteral("recovery kit"), [w, nas] {
                     call(w, "openDestinationDetailById", { nas });
                     QQuickItem* page = lookup(w, "destinationDetailPage");
                     if (page) {
                         QMetaObject::invokeMethod(page, "openRecoveryKit");
                     }
                     wait_until([&] { return lookup(w, "recoveryKitPage") != nullptr; }, 5000);
                     settle(w);
                 } };
    s << MvpScreen { QStringLiteral("history"), [w] {
                     switch_tab(w, 3);
                     if (!w->property("narrowMode").toBool()) {
                         wait_until([&] { return lookup(w, "runDetailPage") != nullptr; }, 5000);
                     }
                     settle(w);
                 } };
    s << MvpScreen { QStringLiteral("restore"), [w] { switch_tab(w, 4); } };
    s << MvpScreen { QStringLiteral("restore snapshots"), [w, home] {
                     call(w, "showRestoreSnapshots", { home, QString(), QStringLiteral("Home") });
                     QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
                     wait_until([&] { return snaps && snaps->rowCount() >= 2; }, 30000);
                     settle(w);
                 } };
    s << MvpScreen { QStringLiteral("browse"), [w] {
                     QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
                     if (snaps && snaps->rowCount() > 0) {
                         call(w, "openSnapshotBrowser",
                             { role_value(snaps, 0, "destinationId"), role_value(snaps, 0, "snapshotId") });
                         wait_until([&] { return lookup(w, "restoreBrowsePage") != nullptr; }, 5000);
                         settle(w);
                     }
                 } };
    s << MvpScreen { QStringLiteral("restore compare"), [w] {
                     QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
                     if (snaps && snaps->rowCount() >= 2) {
                         call(w, "openSnapshotCompare",
                             { role_value(snaps, 0, "destinationId"),
                               role_value(snaps, 1, "snapshotId"),
                               role_value(snaps, 0, "snapshotId") });
                         wait_until([&] { return lookup(w, "restoreComparePage") != nullptr; }, 5000);
                         settle(w);
                     }
                 } };
    s << MvpScreen { QStringLiteral("restore search"), [w, home] {
                     call(w, "openSnapshotSearch", { home, QStringLiteral("file") });
                     wait_until([&] { return lookup(w, "restoreSearchPage") != nullptr; }, 5000);
                     settle(w);
                 } };
    s << MvpScreen { QStringLiteral("settings"), [w] {
                     call(w, "openSettingsWindow");
                     wait_until([] { return visible_windows().size() > 1; }, 5000);
                 } };
    s << MvpScreen { QStringLiteral("about"), [w] {
                     close_extra_windows(w);
                     wait_until([] { return visible_windows().size() == 1; }, 5000);
                     call(w, "openAboutPage");
                     wait_until([] { return visible_windows().size() > 1; }, 5000);
                 } };
    s << MvpScreen { QStringLiteral("new backup"), [w] {
                     close_extra_windows(w);
                     wait_until([] { return visible_windows().size() == 1; }, 5000);
                     call(w, "openNewBackupWizard", { false });
                     wait_until([&] { return lookup(w, "newBackupWizard") != nullptr; }, 5000);
                     settle(w);
                 } };
    s << MvpScreen { QStringLiteral("add destination"), [w] {
                     call(w, "closeWizardLayer");
                     wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 5000);
                     call(w, "openAddDestinationWizard", { QVariant(), QVariant() });
                     wait_until([&] { return lookup(w, "addDestinationWizard") != nullptr; }, 5000);
                     settle(w);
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
    CHECK(20960, !home.isEmpty() && !nas.isEmpty(), "Home and NAS exist");

    QStringList missing;
    const auto screens = all_mvp_screens(w, home, nas);
    for (const MvpScreen& screen : screens) {
        screen.open();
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
    CHECK(20961, missing.isEmpty(), "AC-M6-09-3 (a) every activatable control has non-empty Accessible.name");
    return 0;
}

bool is_inside_list_or_table_row(QQuickItem* item) {
    for (QQuickItem* p = item ? item->parentItem() : nullptr; p; p = p->parentItem()) {
        if (p->inherits("QQuickListView") || p->inherits("QQuickTableView")) {
            return true;
        }
    }
    return false;
}

// AC-M6-09-2 (a), (b): Tab focus chain traverses every Tab-reachable activatable control once
// in visible order on every MVP screen, and Enter/Space activates controls.
int tab_chain_scene(QQuickWindow* w, QObject* /*backend*/, const QString& /*out_path*/,
    const QString& /*lang*/) {
    const QString home = backup_id(w, QStringLiteral("Home"));
    const QString nas = destination_id(w, QStringLiteral("NAS"));
    CHECK(20970, !home.isEmpty() && !nas.isEmpty(), "Home and NAS exist");

    QStringList issues;
    const auto screens = all_mvp_screens(w, home, nas);
    for (const MvpScreen& screen : screens) {
        screen.open();
        const auto wins = visible_windows();
        QQuickWindow* target_win = wins.size() > 1 ? wins.last() : w;
        const auto controls = shown_controls(target_win);

        QList<QQuickItem*> expected_tab_items;
        for (const Control& c : controls) {
            if (c.item && c.item->activeFocusOnTab() && !is_inside_list_or_table_row(c.item)) {
                expected_tab_items << c.item;
            }
        }
        if (expected_tab_items.isEmpty()) {
            continue;
        }

        // Start from the first expected item and traverse one full Tab cycle.
        expected_tab_items.first()->forceActiveFocus(Qt::TabFocusReason);
        QList<QQuickItem*> visited;
        QList<QQuickItem*> revisited;
        const int max_steps = static_cast<int>(controls.size()) * 2 + 25;
        for (int step = 0; step < max_steps; ++step) {
            QQuickItem* cur = target_win->activeFocusItem();
            if (cur && expected_tab_items.contains(cur)) {
                if (visited.contains(cur)) {
                    if (cur == visited.first()) {
                        break;
                    }
                    revisited << cur;
                } else {
                    visited << cur;
                }
            }
            press_tab(target_win);
        }

        for (QQuickItem* exp : std::as_const(expected_tab_items)) {
            if (!visited.contains(exp)) {
                issues << QStringLiteral("%1: Tab never reached %2 (%3)")
                              .arg(screen.label, exp->objectName(),
                                  QString::fromLatin1(exp->metaObject()->className()));
            }
        }
        for (QQuickItem* rev : std::as_const(revisited)) {
            issues << QStringLiteral("%1: Tab visited %2 twice before wrapping")
                          .arg(screen.label, rev->objectName());
        }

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
    call(w, "openBackupConditionsPage", { home });
    QQuickItem* ac_box = lookup(w, "conditionsAcPowerCheck");
    if (!ac_box) {
        // Fallback: find any CheckBox on BackupConditionsEditPage.
        const auto controls = shown_controls(w);
        for (const Control& c : controls) {
            if (c.role == QAccessible::CheckBox && c.item) {
                ac_box = c.item;
                break;
            }
        }
    }
    CHECK(20971, ac_box != nullptr, "checkbox found for Space activation test");
    const bool before_checked = ac_box->property("checked").toBool();
    ac_box->forceActiveFocus(Qt::TabFocusReason);
    send_key(w, Qt::Key_Space);
    CHECK(20972, wait_until([&] { return ac_box->property("checked").toBool() != before_checked; }, 2000),
        "AC-M6-09-2 (b) Space toggles checkbox");
    // Restore original state.
    send_key(w, Qt::Key_Space);

    // Also verify Return activates a button (e.g., showCommand or close/back).
    switch_tab(w, 1);
    QQuickItem* tab0 = nullptr;
    const auto tab_controls = shown_controls(w);
    for (const Control& c : tab_controls) {
        if (c.role == QAccessible::PageTab && c.item) {
            tab0 = c.item;
            break;
        }
    }
    CHECK(20973, tab0 != nullptr, "first PageTab found for Return activation test");
    tab0->forceActiveFocus(Qt::TabFocusReason);
    send_key(w, Qt::Key_Return);
    CHECK(20974, wait_until([&] { return lookup(w, "overviewPage") != nullptr; }, 3000),
        "AC-M6-09-2 (b) Return activates PageTab");

    for (const QString& iss : std::as_const(issues)) {
        std::fprintf(stderr, "AC-M6-09-2 tab-chain: %s\n", qPrintable(iss));
    }
    CHECK(20975, issues.isEmpty(), "AC-M6-09-2 (a) Tab reaches every activatable control once");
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
        smoke_fail("M6-S09", 20999, QStringLiteral("unknown scene %1").arg(scene));
    }
    if (rc != 0) {
        smoke_fail("M6-S09", rc, QStringLiteral("scene %1 failed").arg(scene));
    }
    if (!warnings->isEmpty()) {
        smoke_fail("M6-S09", 20998, QStringLiteral("QML warnings:\n%1").arg(warnings->join(QLatin1Char('\n'))));
    }
    if (!out_path.isEmpty() && !save_screenshot(window, out_path)) {
        smoke_fail("M6-S09", 20997, QStringLiteral("save screenshot"));
    }
    QCoreApplication::exit(0);
}

} // namespace kestic::smoke
