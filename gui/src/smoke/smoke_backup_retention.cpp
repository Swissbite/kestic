// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_common.h"

#include <QJSValue>
#include <QRegularExpression>

namespace kestic::smoke {

namespace {

void retention_edit_and_preview(const M2Scene& s, const QString& bid) {
    QQuickWindow* window = s.window;
    QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, bid));
    QMetaObject::invokeMethod(window, "openBackupRetentionPage", Q_ARG(QVariant, bid));
    wait_until([&] { return child_item(window, "backupRetentionPage") != nullptr; }, 2000);

    QQuickItem* ret_page = child_item(window, "backupRetentionPage");
    QQuickItem* preset_combo = child_item(window, "retentionPresetCombo");
    QQuickItem* semantics_info = child_item(window, "retentionSemanticsInfo");
    SMOKE_CHECK4("M2", 241, ret_page, preset_combo, semantics_info, semantics_info->isVisible(), "BackupRetentionPage controls missing");

    // AC-M2-06-8: clean Escape closes; dirty Escape prompts.
    press_until(window, Qt::Key_Escape, [&] { return !child_item(window, "backupRetentionPage"); }, 1000);
    SMOKE_CHECK("M2", 242, !child_item(window, "backupRetentionPage"),
        "clean Escape did not close BackupRetentionPage");
    QMetaObject::invokeMethod(window, "openBackupRetentionPage", Q_ARG(QVariant, bid));
    wait_until([&] { return child_item(window, "backupRetentionPage") != nullptr; }, 2000);
    ret_page = child_item(window, "backupRetentionPage");
    SMOKE_CHECK("M2", 243, ret_page, "could not reopen BackupRetentionPage");

    ret_page->setProperty("keepLastOn", true);
    ret_page->setProperty("keepLastNum", 1);
    ret_page->setProperty("keepLastAll", false);
    ret_page->setProperty("keepDailyOn", true);
    ret_page->setProperty("keepDailyNum", 1);
    ret_page->setProperty("keepDailyAll", false);
    ret_page->setProperty("keepWeeklyOn", false);
    ret_page->setProperty("keepMonthlyOn", false);
    ret_page->setProperty("keepYearlyOn", false);
    QMetaObject::invokeMethod(ret_page, "onFieldEdited");
    wait_until([&] { return ret_page->property("dirty").toBool(); }, 1000);
    SMOKE_CHECK("M2", 244, ret_page->property("dirty").toBool(), "BackupRetentionPage did not become dirty after changing rules");
    QObject* unsaved_dlg = child_object(window, "unsavedRetentionDialog");
    press_until(window, Qt::Key_Escape, [&] { return is_open(unsaved_dlg); }, 1000);
    SMOKE_CHECK_OPENED("M2", 245, unsaved_dlg, "dirty Escape did not open unsavedRetentionDialog");
    press_until(window, Qt::Key_Escape, [&] { return is_closed(unsaved_dlg); }, 1000);

    // AC-M2-06-2: Open Retention Preview page.
    QObject* prev_act = child_object(window, "previewRetentionAction");
    SMOKE_CHECK("M2", 246, prev_act, "previewRetentionAction missing");
    trigger(prev_act);
    wait_until([&] { return child_item(window, "backupPreviewPage") != nullptr; }, 2000);
    QQuickItem* prev_page = child_item(window, "backupPreviewPage");
    SMOKE_CHECK2("M2", 247, prev_page, prev_page->property("mode").toString() == QLatin1String("retention"), "retention preview page missing");
    wait_until([&] { return prev_page->property("retentionPreviewState").toString() != QLatin1String("running"); }, 6000);
    QQuickItem* ret_banner = child_item(window, "retentionPreviewSummaryBanner");
    SMOKE_CHECK3("M2", 12045, prev_page->property("retentionPreviewState").toString() == QLatin1String("done"), ret_banner, ret_banner->isVisible(),
        "retention preview summary banner missing or preview did not complete");

    const bool de = s.lang == QLatin1String("de");
    const QString summary = ret_banner->property("plainText").toString();
    SMOKE_CHECK("M2", 253, summary == (de ? QStringLiteral("1 Snapshot behalten · 2 Snapshots würden entfernt")
                                         : QStringLiteral("1 snapshot kept · 2 snapshots would be removed")),
        QStringLiteral("(a) unexpected retention preview summary '%1'").arg(summary));
    QQuickItem* kept_result = find_visual_item(window, QStringLiteral("retentionPreviewSnapshotResult"));
    SMOKE_CHECK("M2", 254, kept_result, "(b) retention preview rows missing");
    const QString kept_text = kept_result->property("text").toString();
    SMOKE_CHECK("M2", 12046, kept_text == (de ? QStringLiteral("Behalten — jüngster, täglich") : QStringLiteral("Keep — latest snapshot, daily snapshot")),
        QStringLiteral("(b) unexpected result of the kept snapshot '%1'").arg(kept_text));
    QQuickItem* kept_time = find_visual_item(window, QStringLiteral("retentionPreviewSnapshotTime"));
    SMOKE_CHECK("M2", 255, kept_time, "(c) retention preview time missing");
    const QString time_text = kept_time->property("text").toString();
    static const QRegularExpression local_time(QStringLiteral("^[0-9a-f]{8} · \\d{1,4}[./-]\\d{1,2}[./-]\\d{2,4} \\d{2}:\\d{2}$"));
    SMOKE_CHECK("M2", 12047, local_time.match(time_text).hasMatch(),
        QStringLiteral("(c) snapshot time is not local date and time: '%1'").arg(time_text));

    QQuickItem* current_crumb = find_visual_item(window, QStringLiteral("breadcrumbCurrentLabel"));
    SMOKE_CHECK_VISIBLE("M2", 257, current_crumb, "current breadcrumb missing");
    const qreal crumb_right = current_crumb->mapToScene(QPointF(current_crumb->width(), 0)).x();
    SMOKE_CHECK("M2", 12048, crumb_right <= window->width() + 0.5,
        QStringLiteral("current breadcrumb ends at %1, outside the window").arg(crumb_right));
    SMOKE_CHECK("M2", 12049, current_crumb->property("truncated").toBool() == (window->width() < 600),
        QStringLiteral("current breadcrumb '%1' elided %2 in a window %3 px wide")
            .arg(current_crumb->property("text").toString())
            .arg(current_crumb->property("truncated").toBool())
            .arg(window->width()));
    SMOKE_CHECK("M2", 12050, save_screenshot(window, s.out_path), "could not save the screenshot");
}

void retention_command_and_save(const M2Scene& s) {
    QQuickWindow* window = s.window;
    // AC-M6-49-1: the retention preview offers «Show command» for the policy under preview.
    QObject* show_cmd = child_object(window, "showRetentionCommandAction");
    SMOKE_CHECK("M2", 12905, show_cmd && show_cmd->property("visible").toBool() && show_cmd->property("enabled").toBool(),
        "showRetentionCommandAction missing, hidden or disabled");
    trigger(show_cmd);
    const QString shown_cmd = window->property("cmdDialogText").toString();
    SMOKE_CHECK("M2", 12906, shown_cmd.contains(QStringLiteral(" forget ")) && shown_cmd.contains(QStringLiteral("--dry-run --no-lock")),
        QStringLiteral("retention command missing the forget plan: '%1'").arg(shown_cmd));
    SMOKE_CHECK("M2", 12910, shown_cmd.contains(QStringLiteral("--keep-last 1")) && shown_cmd.contains(QStringLiteral("--keep-daily 1")),
        QStringLiteral("retention command does not show the policy under preview: '%1'").arg(shown_cmd));
    SMOKE_CHECK("M2", 12911, !shown_cmd.contains(QStringLiteral("--keep-weekly")),
        QStringLiteral("retention command shows a rule the draft switched off: '%1'").arg(shown_cmd));
    SMOKE_CHECK("M2", 12907, shown_cmd.contains(QStringLiteral("kestic secret get ")) && !shown_cmd.contains(QStringLiteral("<snapshot-id>")),
        QStringLiteral("retention command missing the password helper or unexpectedly includes snapshot removal: '%1'").arg(shown_cmd));
    QObject* cmd_dialog = child_object(window, "showCommandDialog");
    wait_until([&] { return is_open(cmd_dialog); }, 1000);
    QString command_shot = s.out_path;
    command_shot.replace(QStringLiteral(".png"), QStringLiteral("-command.png"));
    SMOKE_CHECK("M2", 12909, save_screenshot(window, command_shot), "could not save the command dialog screenshot");
    if (cmd_dialog) {
        QMetaObject::invokeMethod(cmd_dialog, "close");
    }

    press_until(window, Qt::Key_Escape, [&] { return !child_item(window, "backupPreviewPage"); }, 1000);
    QQuickItem* ret_page = child_item(window, "backupRetentionPage");
    QObject* save_act = child_object(window, "saveRetentionAction");
    SMOKE_CHECK("M2", 248, save_act, "saveRetentionAction missing");
    trigger(save_act);
    QObject* confirm_dlg = child_object(window, "confirmRetentionRemoveDialog");
    wait_until([&] { return confirm_dlg && confirm_dlg->property("visible").toBool(); }, 6000);
    QObject* confirm_act = child_object(window, "confirmRetentionSaveAction");
    SMOKE_CHECK4("M2", 249, confirm_dlg, confirm_dlg->property("visible").toBool(), confirm_act, ret_page->property("pendingRemoveCount").toInt() == 2,
        "confirmRetentionRemoveDialog did not open with pendingRemoveCount=2");
    QVariant pending_var = ret_page->property("pendingRemoveSnapshots");
    if (pending_var.canConvert<QJSValue>()) {
        pending_var = pending_var.value<QJSValue>().toVariant();
    }
    const QStringList pending_removals = pending_var.toStringList();
    SMOKE_CHECK("M2", 256, pending_removals.size() == 2, "confirmation must list the 2 snapshots to remove");
    static const QRegularExpression removal_entry(QStringLiteral("^[0-9a-f]{8} \\(\\d{1,4}[./-]\\d{1,2}[./-]\\d{2,4} \\d{2}:\\d{2}\\)$"));
    for (const QString& entry : pending_removals) {
        SMOKE_CHECK("M2", 12051, removal_entry.match(entry).hasMatch(),
            QStringLiteral("unexpected entry in the confirmation list: '%1'").arg(entry));
    }
    trigger(confirm_act);
    wait_until([ret_page, confirm_dlg] {
        return !ret_page->property("dirty").toBool() && is_closed(confirm_dlg);
    }, 15000);
    SMOKE_CHECK("M2", 250, !ret_page->property("dirty").toBool(), "retention rules still dirty after confirming save");

    ret_page->setProperty("keepLastNum", 5);
    QMetaObject::invokeMethod(ret_page, "onFieldEdited");
    wait_until([&] { return ret_page->property("dirty").toBool(); }, 1000);
    trigger(save_act);
    wait_until([&] { return !ret_page->property("saveBusy").toBool() && !ret_page->property("dirty").toBool(); }, 6000);
    SMOKE_CHECK_CLOSED("M2", 251, confirm_dlg, "confirmRetentionRemoveDialog must NOT open when 0 snapshots would be removed");
    SMOKE_CHECK("M2", 252, !ret_page->property("dirty").toBool(), "keep_last=5 did not save immediately");
}

} // namespace

// m2-dry-run-preview
void scene_dry_run_preview(const M2Scene& s) {
    QQuickWindow* window = s.window;
    const QString bid = backup_id_at(window, 0);
    SMOKE_CHECK("M2", 230, !bid.isEmpty(), "no backup found");
    QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, bid));
    QMetaObject::invokeMethod(window, "openBackupDryRunPreviewPage", Q_ARG(QVariant, bid), Q_ARG(QVariant, QString()));
    wait_until([&] { return child_item(window, "backupPreviewPage") != nullptr; }, 2000);

    QQuickItem* preview_page = child_item(window, "backupPreviewPage");
    SMOKE_CHECK("M2", 231, preview_page, "BackupPreviewPage did not open");
    wait_until([&] { return preview_page->property("dryRunState").toString() != QLatin1String("running"); }, 12000);
    SMOKE_CHECK("M2", 232, preview_page->property("dryRunState").toString() == QLatin1String("done"),
        "dry-run preview did not complete with state=done");
    QQuickItem* files_view = child_item(window, "dryRunFilesListView");
    QObject* cmd_act = child_object(window, "showDryRunCommandAction");
    SMOKE_CHECK5("M2", 233, files_view, files_view->isVisible(), files_view->property("count").toInt() >= 1, cmd_act, cmd_act->property("visible").toBool(),
        "dry-run files list or Show Command action missing");
    const bool is_de_ch = s.lang == QLatin1String("de_CH") || s.lang == QLatin1String("de_LI");
    const bool is_de = !is_de_ch && (s.lang == QLatin1String("de") || s.lang.startsWith(QLatin1String("de_")));
    const QString expected_size = is_de_ch ? QStringLiteral("1'234.5 GB")
        : (is_de ? QStringLiteral("1.234,5 GB") : QStringLiteral("1,234.5 GB"));
    const QString expected_files = is_de_ch ? QStringLiteral("1'234")
        : (is_de ? QStringLiteral("1.234") : QStringLiteral("1,234"));
    const QString expected_changes = is_de_ch
        ? QStringLiteral("1'000 neu · 234 geändert · 5'678 unverändert")
        : (is_de
            ? QStringLiteral("1.000 neu · 234 geändert · 5.678 unverändert")
            : QStringLiteral("1,000 new · 234 changed · 5,678 unchanged"));
    const QString expected_heading = is_de_ch
        ? QStringLiteral("Dateien (1'000)")
        : (is_de ? QStringLiteral("Dateien (1.000)") : QStringLiteral("Files (1,000)"));
    const QVariant real_result = preview_page->property("dryRunResult");
    QVariantMap fake_result = real_result.value<QJSValue>().toVariant().toMap();
    fake_result.insert(QStringLiteral("total_bytes"), 1234500000000.0);
    fake_result.insert(QStringLiteral("total_files"), 1234);
    fake_result.insert(QStringLiteral("files_new"), 1000);
    fake_result.insert(QStringLiteral("files_changed"), 234);
    fake_result.insert(QStringLiteral("files_unmodified"), 5678);
    QVariantList fake_files;
    fake_files.reserve(1000);
    for (int i = 0; i < 1000; ++i) {
        fake_files.append(QStringLiteral("/tmp/f"));
    }
    fake_result.insert(QStringLiteral("files"), fake_files);
    preview_page->setProperty("dryRunResult", fake_result);
    QQuickItem* total_size = child_item(window, "dryRunTotalSize");
    QQuickItem* total_files = child_item(window, "dryRunTotalFiles");
    QQuickItem* changes = child_item(window, "dryRunChanges");
    QQuickItem* files_heading = child_item(window, "dryRunFilesHeading");
    wait_until([&] { return total_size && total_size->property("text").toString() == expected_size; }, 1000);
    SMOKE_CHECK2("M2", 234, total_size, total_size->property("text").toString() == expected_size,
        "dry-run total size is not formatted by formatBytes");
    SMOKE_CHECK2("M2", 235, total_files, total_files->property("text").toString() == expected_files,
        "dry-run total files is not formatted by formatCount");
    SMOKE_CHECK2("M2", 236, changes, changes->property("text").toString() == expected_changes,
        "dry-run change counts are not formatted by formatCount");
    SMOKE_CHECK2("M2", 237, files_heading, files_heading->property("text").toString() == expected_heading,
        "dry-run files heading count is not formatted by formatCount");
    preview_page->setProperty("dryRunResult", real_result);
    QCoreApplication::processEvents();
    smoke_finish("M2", s.warnings.get(), window, s.out_path);
}

// m2-retention-editor-preview-confirm
void scene_retention_editor_preview_confirm(const M2Scene& s) {
    const QString bid = backup_id_at(s.window, 0);
    SMOKE_CHECK("M2", 240, !bid.isEmpty(), "no backup found");
    retention_edit_and_preview(s, bid);
    if (g_smoke_failed) return;
    retention_command_and_save(s);
    if (g_smoke_failed) return;
    smoke_finish("M2", s.warnings.get());
}

// m2-keyboard-nav
void scene_keyboard_nav(const M2Scene& s) {
    QQuickWindow* window = s.window;
    const QString bid = backup_id_at(window, 0);
    SMOKE_CHECK("M2", 260, !bid.isEmpty(), "no backup found");
    QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, bid));
    QMetaObject::invokeMethod(window, "openBackupExcludesPage", Q_ARG(QVariant, bid));
    wait_until([&] { return child_item(window, "backupExcludesEditPage") != nullptr; }, 2000);

    const QStringList excl_objs = {
        QStringLiteral("addExcludeFolderButton"), QStringLiteral("excludeCachesCheckbox"),
        QStringLiteral("excludeTrashCheckbox"), QStringLiteral("excludeLargerThanCheckbox"),
        QStringLiteral("excludesTextArea"), QStringLiteral("ignoreCaseCheckbox"),
        QStringLiteral("excludeIfPresentField"), QStringLiteral("testExcludePathField"),
        QStringLiteral("testExcludePathButton"),
    };
    for (const QString& obj : excl_objs) {
        SMOKE_CHECK("M2", 261, tab_until_object(window, obj, 30), QStringLiteral("Tab did not reach %1").arg(obj));
    }
    QQuickItem* excl_area = tab_to(window, "excludesTextArea", 30);
    const QString before_txt = excl_area ? excl_area->property("text").toString() : QString();
    press_tab(window);
    SMOKE_CHECK3("M2", 262, excl_area, window->activeFocusItem() != excl_area, excl_area->property("text").toString() == before_txt,
        "Tab trapped or inserted character inside excludesTextArea");
    press_until(window, Qt::Key_Escape, [&] { return !child_item(window, "backupExcludesEditPage"); }, 1000);

    QMetaObject::invokeMethod(window, "openBackupRetentionPage", Q_ARG(QVariant, bid));
    wait_until([&] { return child_item(window, "backupRetentionPage") != nullptr; }, 2000);
    const QStringList ret_objs = {
        QStringLiteral("retentionPresetCombo"), QStringLiteral("keepLastCheck"),
        QStringLiteral("keepDailyCheck"), QStringLiteral("keepDailySpin"),
        QStringLiteral("keepDailyUnlimitedCheck"), QStringLiteral("withinAllCheck"),
        QStringLiteral("withinDailyCheck"),
    };
    for (const QString& obj : ret_objs) {
        SMOKE_CHECK("M2", 263, tab_until_object(window, obj, 50), QStringLiteral("Retention Tab did not reach %1").arg(obj));
    }
    QQuickItem* wd_cb = window->activeFocusItem();
    SMOKE_CHECK("M2", 264, wd_cb, "active focus missing on withinDailyCheck");
    const bool wd0 = wd_cb->property("checked").toBool();
    send_key(window, Qt::Key_Return);
    SMOKE_CHECK("M2", 265, wait_until([&] { return wd_cb->property("checked").toBool() != wd0; }, 1000),
        "Return did not toggle withinDailyCheck");
    SMOKE_CHECK2("M2", 266, tab_to(window, "withinDailySpin", 10), tab_to(window, "withinDailyUnitCombo", 10),
        "Tab did not reach withinDailySpin / withinDailyUnitCombo after enabling withinDailyCheck");
    QObject* unsaved_ret = child_object(window, "unsavedRetentionDialog");
    press_until(window, Qt::Key_Escape, [&] { return is_open(unsaved_ret); }, 1000);
    SMOKE_CHECK_OPENED("M2", 267, unsaved_ret, "Escape on dirty BackupRetentionPage did not open unsavedRetentionDialog");
    smoke_finish("M2", s.warnings.get(), window, s.out_path);
}

// m2-exit3-unreadable-and-add-exclude
void scene_exit3_unreadable_and_add_exclude(const M2Scene& s) {
    QQuickWindow* window = s.window;
    QAbstractItemModel* rm = model_named(window, "runsModel");
    SMOKE_CHECK2("M2", 270, rm, rm->rowCount() >= 1, "no run found in runsModel");
    const QString rid = rm->data(rm->index(0, 0), 0).toString();
    QMetaObject::invokeMethod(window, "switchTab", Q_ARG(QVariant, 3));
    QMetaObject::invokeMethod(window, "openRunDetailById", Q_ARG(QVariant, rid));
    wait_until([&] {
        QQuickItem* shown = find_visual_item(window, QStringLiteral("runDetailErrorMessage"));
        return shown && shown->isVisible();
    }, 10000);

    QQuickItem* cause = find_visual_item(window, QStringLiteral("runDetailErrorMessage"));
    SMOKE_CHECK_VISIBLE("M2", 275, cause, "cause of the run missing on the Exit 3 RunDetailPage");
    SMOKE_CHECK("M2", 12052, cause->property("type").toInt() == 2, "cause of a run with a warning must be shown as a warning");
    const QString cause_text = cause->property("text").toString();
    const bool de_run = s.lang == QLatin1String("de");
    SMOKE_CHECK("M2", 13091, cause_text.contains(de_run ? QStringLiteral("nicht lesen durfte") : QStringLiteral("could not read")),
        "cause of the run must say which files Kestic could not read");
    SMOKE_CHECK("M2", 13092, !cause_text.contains(de_run ? QStringLiteral("unvollständig") : QStringLiteral("incomplete")),
        "cause of the run must not say the snapshot is incomplete");

    QQuickItem* add_btn = find_visual_item(window, QStringLiteral("addUnreadableExcludeButton"));
    SMOKE_CHECK_VISIBLE("M2", 271, add_btn, "addUnreadableExcludeButton missing or not visible on Exit 3 RunDetailPage");
    SMOKE_CHECK("M2", 272, click_ui_item(window, add_btn, "Add to Exclude Rules"), "failed to click addUnreadableExcludeButton");
    QObject* dlg = child_object(window, "addExcludePromptDialog");
    wait_until([&] { return dlg && dlg->property("visible").toBool(); }, 10000);
    QObject* confirm_act = child_object(window, "confirmAddExcludeAction");
    SMOKE_CHECK3("M2", 273, dlg, dlg->property("visible").toBool(), confirm_act, "addExcludePromptDialog did not open");
    SMOKE_CHECK("M2", 12053, save_screenshot(window, s.out_path), "could not save the screenshot");
    trigger(confirm_act);
    wait_until([&] { return is_closed(dlg); }, 10000);
    SMOKE_CHECK_CLOSED("M2", 274, dlg, "addExcludePromptDialog did not close after confirmAddExcludeAction");

    QQuickItem* list = find_visual_item(window, QStringLiteral("unreadableFilesList"));
    SMOKE_CHECK_VISIBLE("M2", 276, list, "unreadableFilesList missing");
    SMOKE_CHECK("M2", 277, list->property("activeFocusOnTab").toBool(), "the list of unreadable files is a Tab stop");
    SMOKE_CHECK("M2", 278, add_btn->property("focusPolicy").toInt() == Qt::NoFocus,
        "the button of a row is no Tab stop of its own");
    window->requestActivate();
    QCoreApplication::processEvents();
    list->forceActiveFocus(Qt::TabFocusReason);
    wait_until([&] { return list->property("currentIndex").toInt() == 0; }, 1000);
    QQuickItem* row = list->property("currentItem").value<QQuickItem*>();
    SMOKE_CHECK2("M2", 279, row, row && row->property("focusPolicy").toInt() == Qt::ClickFocus,
        "a row of the list takes the focus by click only");
    send_key(window, Qt::Key_Return);
    SMOKE_CHECK("M2", 269, wait_until([&] { return dlg->property("visible").toBool(); }, 10000),
        "Enter on an unreadable file asks to add it to the exclude rules");
    QMetaObject::invokeMethod(dlg, "reject");
    wait_until([&] { return is_closed(dlg); }, 600);
    smoke_finish("M2", s.warnings.get());
}

// m2-drive-unmounted-nested-and-full-config
void scene_drive_unmounted_nested_and_full_config(const M2Scene& s) {
    QQuickWindow* window = s.window;
    QObject* backend = s.backend;
    const QString drive_bid = backup_id_at(window, 0);
    const QString nested_bid = backup_id_at(window, 1);
    SMOKE_CHECK2("M2", 280, !drive_bid.isEmpty(), !nested_bid.isEmpty(), "expected at least 2 backups for drive + nested smoke");

    SMOKE_CHECK("M2", 297, finish_incubation(window),
        "asynchronous QML creation did not finish before the drive backup replaces the overview");
    QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, drive_bid));
    wait_until([&] { return action_button(window, QStringLiteral("detailBackupNowAction")) != nullptr; }, 2000);
    QObject* detail_act = child_object(window, "detailBackupNowAction");
    QQuickItem* detail_btn = action_button(window, QStringLiteral("detailBackupNowAction"));
    QQuickItem* reason_lbl = child_item(window, "backupDetailUnavailableReason");
    SMOKE_CHECK3("M2", 281, detail_act, detail_btn, reason_lbl, "BackupDetailPage controls missing for drive backup");
    SMOKE_CHECK3("M2", 282, !detail_act->property("enabled").toBool(), !detail_btn->isEnabled(), reason_lbl->isVisible(),
        "Back Up Now must be disabled and unavailable reason visible for unmounted drive");
    const QString reason_txt = reason_lbl->property("text").toString();
    const QString expected_reason = (s.lang == QLatin1String("de"))
        ? QStringLiteral("Laufwerk nicht eingehängt")
        : QStringLiteral("drive not mounted");
    SMOKE_CHECK("M2", 283, reason_txt.contains(expected_reason), QStringLiteral("unexpected unmounted drive reason '%1'").arg(reason_txt));

    {
        backend->setProperty("last_action_error", QString());
        int request = 0;
        QMetaObject::invokeMethod(backend, "removeBackup", Qt::DirectConnection,
            Q_RETURN_ARG(int, request), Q_ARG(QString, QStringLiteral("aaaaaaaa")));
        wait_until([backend] { return !backend->property("last_action_error").toString().isEmpty(); }, 15000);
        const bool removed = backend->property("last_action_error").toString().isEmpty();
        const QString not_found_text = backend->property("last_action_error").toString();
        const QString expected_not_found = (s.lang == QLatin1String("de"))
            ? QStringLiteral("Der Eintrag existiert nicht mehr.")
            : QStringLiteral("The item no longer exists.");
        SMOKE_CHECK2("M2", 289, request > 0, !removed, "removing an unknown backup must fail");
        SMOKE_CHECK("M2", 12054, not_found_text == expected_not_found, QStringLiteral("unexpected NotFound error text '%1'").arg(not_found_text));
    }

    SMOKE_CHECK("M2", 16424, finish_incubation(window),
        "asynchronous QML creation did not finish before the nested backup replaces the drive backup");
    QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, nested_bid));
    wait_until([&] {
        QQuickItem* shown = find_visual_item(window, QStringLiteral("nestedSourceWarningBanner"));
        return shown && shown->isVisible();
    }, 2000);
    QQuickItem* nested_banner = find_visual_item(window, QStringLiteral("nestedSourceWarningBanner"));
    SMOKE_CHECK_VISIBLE("M2", 284, nested_banner, "nestedSourceWarningBanner not visible on BackupDetailPage");
    SMOKE_CHECK("M2", 16425, finish_incubation(window),
        "asynchronous QML creation did not finish before BackupSourceEditPage opens");
    QMetaObject::invokeMethod(window, "openBackupSourcePage", Q_ARG(QVariant, nested_bid));
    wait_until([&] {
        QQuickItem* shown = find_visual_item(window, QStringLiteral("sourceNestedWarningBanner"));
        return shown && shown->isVisible();
    }, 10000);
    QQuickItem* src_nested_banner = find_visual_item(window, QStringLiteral("sourceNestedWarningBanner"));
    SMOKE_CHECK_VISIBLE("M2", 285, src_nested_banner, "sourceNestedWarningBanner not visible on BackupSourceEditPage");

    SMOKE_CHECK("M2", 16426, finish_incubation(window),
        "asynchronous QML creation did not finish before BackupSourceEditPage closes");
    press_until(window, Qt::Key_Escape, [&] { return !child_item(window, "backupSourceEditPage"); }, 1000);
    SMOKE_CHECK("M2", 16427, finish_incubation(window),
        "asynchronous QML creation did not finish before BackupFullConfigPage opens");
    QMetaObject::invokeMethod(window, "openBackupFullConfigPage", Q_ARG(QVariant, nested_bid));
    wait_until([&] { return child_item(window, "backupFullConfigPage") != nullptr; }, 2000);
    QQuickItem* full_page = child_item(window, "backupFullConfigPage");
    QQuickItem* dest_row = child_item(window, "fullConfigDestinationRow");
    QQuickItem* excl_row = child_item(window, "fullConfigExcludesRow");
    QQuickItem* ret_row = child_item(window, "fullConfigRetentionRow");
    SMOKE_CHECK4("M2", 286, full_page, dest_row, excl_row, ret_row, "BackupFullConfigPage summary rows missing");
    const QString dest_val = dest_row->property("rowValue").toString();
    const QString excl_val = excl_row->property("rowValue").toString();
    const QString ret_val = ret_row->property("rowValue").toString();
    SMOKE_CHECK("M2", 287, dest_val.contains(QStringLiteral("KWallet")),
        "Full Config page missing KWallet hint, expert rules, or retention summary");
    SMOKE_CHECK("M2", 12055, dest_val.contains(QStringLiteral("Secret Service")), "Full Config page missing Secret Service hint");
    SMOKE_CHECK2("M2", 12056, excl_val.contains(QStringLiteral("*.tmp")), !ret_val.isEmpty(),
        "Full Config page missing KWallet hint, expert rules, or retention summary");
    const QString repo_password = qEnvironmentVariable("KESTIC_SMOKE_REPO_PASSWORD");
    SMOKE_CHECK("M2", 288, !repo_password.isEmpty(), "KESTIC_SMOKE_REPO_PASSWORD not set");
    QList<QQuickItem*> full_items;
    collect_visual_descendants(full_page, full_items);
    for (QQuickItem* it : std::as_const(full_items)) {
        SMOKE_CHECK("M2", 12057, !it->property("text").toString().contains(repo_password),
            "plaintext password leaked on BackupFullConfigPage");
    }
    SMOKE_CHECK("M2", 298, finish_incubation(window),
        "asynchronous QML creation did not finish before the screenshot and the end of the run");
    smoke_finish("M2", s.warnings.get(), window, s.out_path);
}

} // namespace kestic::smoke
