// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_layout_invariants.h"

#include <QClipboard>
#include <QDir>
#include <QGuiApplication>
#include <QJSValue>
#include <QRegularExpression>
#include <QSignalSpy>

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
    SMOKE_CHECK4("M2", ret_page, preset_combo, semantics_info, semantics_info->isVisible(), "BackupRetentionPage controls missing");

    // AC-M2-06-8: clean Escape closes; dirty Escape prompts.
    press_until(window, Qt::Key_Escape, [&] { return !child_item(window, "backupRetentionPage"); }, 1000);
    SMOKE_CHECK("M2", !child_item(window, "backupRetentionPage"),
        "clean Escape did not close BackupRetentionPage");
    QMetaObject::invokeMethod(window, "openBackupRetentionPage", Q_ARG(QVariant, bid));
    wait_until([&] { return child_item(window, "backupRetentionPage") != nullptr; }, 2000);
    ret_page = child_item(window, "backupRetentionPage");
    SMOKE_CHECK("M2", ret_page, "could not reopen BackupRetentionPage");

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
    SMOKE_CHECK("M2", ret_page->property("dirty").toBool(), "BackupRetentionPage did not become dirty after changing rules");
    QObject* unsaved_dlg = child_object(window, "unsavedRetentionDialog");
    press_until(window, Qt::Key_Escape, [&] { return is_open(unsaved_dlg); }, 1000);
    SMOKE_CHECK_OPENED("M2", unsaved_dlg, "dirty Escape did not open unsavedRetentionDialog");
    SMOKE_CHECK("M2", press_until(window, Qt::Key_Escape, [&] { return is_closed(unsaved_dlg); }, 1000),
        "Escape did not close unsavedRetentionDialog");
    SMOKE_CHECK_CLOSED("M2", unsaved_dlg, "unsavedRetentionDialog still open after Escape");

    // AC-M2-06-2: Open Retention Preview page.
    QObject* prev_act = child_object(window, "previewRetentionAction");
    SMOKE_CHECK("M2", prev_act, "previewRetentionAction missing");
    trigger(prev_act);
    wait_until([&] { return child_item(window, "backupPreviewPage") != nullptr; }, 2000);
    QQuickItem* prev_page = child_item(window, "backupPreviewPage");
    SMOKE_CHECK2("M2", prev_page, prev_page->property("mode").toString() == QLatin1String("retention"), "retention preview page missing");
    wait_until([&] { return prev_page->property("retentionPreviewState").toString() != QLatin1String("running"); }, 6000);
    QQuickItem* ret_banner = child_item(window, "retentionPreviewSummaryBanner");
    SMOKE_CHECK3("M2", prev_page->property("retentionPreviewState").toString() == QLatin1String("done"), ret_banner, ret_banner->isVisible(),
        "retention preview summary banner missing or preview did not complete");

    const bool de = s.lang == QLatin1String("de");
    const QString summary = ret_banner->property("plainText").toString();
    SMOKE_CHECK("M2", summary == (de ? QStringLiteral("1 Snapshot behalten · 2 Snapshots würden entfernt")
                                         : QStringLiteral("1 snapshot kept · 2 snapshots would be removed")),
        QStringLiteral("(a) unexpected retention preview summary '%1'").arg(summary));
    QQuickItem* kept_result = find_visual_item(window, QStringLiteral("retentionPreviewSnapshotResult"));
    SMOKE_CHECK("M2", kept_result, "(b) retention preview rows missing");
    const QString kept_text = kept_result->property("text").toString();
    SMOKE_CHECK("M2", kept_text == (de ? QStringLiteral("Behalten — jüngster, täglich") : QStringLiteral("Keep — latest snapshot, daily snapshot")),
        QStringLiteral("(b) unexpected result of the kept snapshot '%1'").arg(kept_text));
    QQuickItem* kept_time = find_visual_item(window, QStringLiteral("retentionPreviewSnapshotTime"));
    SMOKE_CHECK("M2", kept_time, "(c) retention preview time missing");
    const QString time_text = kept_time->property("text").toString();
    static const QRegularExpression local_time(QStringLiteral("^[0-9a-f]{8} · \\d{1,4}[./-]\\d{1,2}[./-]\\d{2,4} \\d{2}:\\d{2}$"));
    SMOKE_CHECK("M2", local_time.match(time_text).hasMatch(),
        QStringLiteral("(c) snapshot time is not local date and time: '%1'").arg(time_text));

    QQuickItem* current_crumb = find_visual_item(window, QStringLiteral("breadcrumbCurrentLabel"));
    SMOKE_CHECK_VISIBLE("M2", current_crumb, "current breadcrumb missing");
    const qreal crumb_right = current_crumb->mapToScene(QPointF(current_crumb->width(), 0)).x();
    SMOKE_CHECK("M2", crumb_right <= window->width() + 0.5,
        QStringLiteral("current breadcrumb ends at %1, outside the window").arg(crumb_right));
    SMOKE_CHECK("M2", current_crumb->property("truncated").toBool() == (window->width() < 600),
        QStringLiteral("current breadcrumb '%1' elided %2 in a window %3 px wide")
            .arg(current_crumb->property("text").toString())
            .arg(current_crumb->property("truncated").toBool())
            .arg(window->width()));
    SMOKE_CHECK("M2", save_screenshot(window, s.out_path), "could not save the screenshot");
}

void retention_command_and_save(const M2Scene& s) {
    QQuickWindow* window = s.window;
    // AC-M6-49-1: the retention preview offers «Show command» for the policy under preview.
    QObject* show_cmd = child_object(window, "showRetentionCommandAction");
    SMOKE_CHECK("M2", show_cmd && show_cmd->property("visible").toBool() && show_cmd->property("enabled").toBool(),
        "showRetentionCommandAction missing, hidden or disabled");
    trigger(show_cmd);
    const QString shown_cmd = window->property("cmdDialogText").toString();
    SMOKE_CHECK("M2", shown_cmd.contains(QStringLiteral(" forget ")) && shown_cmd.contains(QStringLiteral("--dry-run --no-lock")),
        QStringLiteral("retention command missing the forget plan: '%1'").arg(shown_cmd));
    SMOKE_CHECK("M2", shown_cmd.contains(QStringLiteral("--keep-last 1")) && shown_cmd.contains(QStringLiteral("--keep-daily 1")),
        QStringLiteral("retention command does not show the policy under preview: '%1'").arg(shown_cmd));
    SMOKE_CHECK("M2", !shown_cmd.contains(QStringLiteral("--keep-weekly")),
        QStringLiteral("retention command shows a rule the draft switched off: '%1'").arg(shown_cmd));
    SMOKE_CHECK("M2", shown_cmd.contains(QStringLiteral("kestic secret get ")) && !shown_cmd.contains(QStringLiteral("<snapshot-id>")),
        QStringLiteral("retention command missing the password helper or unexpectedly includes snapshot removal: '%1'").arg(shown_cmd));
    QObject* cmd_dialog = child_object(window, "showCommandDialog");
    SMOKE_CHECK("M2", wait_until([&] { return is_open(cmd_dialog); }, 1000),
        "showCommandDialog did not open");
    QString command_shot = s.out_path;
    command_shot.replace(QStringLiteral(".png"), QStringLiteral("-command.png"));
    SMOKE_CHECK("M2", save_screenshot(window, command_shot), "could not save the command dialog screenshot");
    if (cmd_dialog) {
        QMetaObject::invokeMethod(cmd_dialog, "close");
        SMOKE_CHECK("M2", wait_until([&] { return is_closed(cmd_dialog); }, 1000),
            "showCommandDialog did not close");
        SMOKE_CHECK_CLOSED("M2", cmd_dialog, "showCommandDialog still open after close");
    }

    SMOKE_CHECK("M2", press_until(window, Qt::Key_Escape, [&] { return !child_item(window, "backupPreviewPage"); }, 1000),
        "Escape did not close backupPreviewPage");
    QQuickItem* ret_page = child_item(window, "backupRetentionPage");
    QObject* save_act = child_object(window, "saveRetentionAction");
    SMOKE_CHECK("M2", save_act, "saveRetentionAction missing");
    // AC-M2-06-3: save retention -> must show confirmation dialog listing each snapshot to remove with local date and time.
    trigger(save_act);
    QObject* confirm_dlg = child_object(window, "confirmRetentionRemoveDialog");
    wait_until([&] { return confirm_dlg && confirm_dlg->property("visible").toBool(); }, 6000);
    QObject* confirm_act = child_object(window, "confirmRetentionSaveAction");
    SMOKE_CHECK4("M2", confirm_dlg, confirm_dlg->property("visible").toBool(), confirm_act, ret_page->property("pendingRemoveCount").toInt() == 2,
        "confirmRetentionRemoveDialog did not open with pendingRemoveCount=2");
    QVariant pending_var = ret_page->property("pendingRemoveSnapshots");
    if (pending_var.canConvert<QJSValue>()) {
        pending_var = pending_var.value<QJSValue>().toVariant();
    }
    const QStringList pending_removals = pending_var.toStringList();
    SMOKE_CHECK("M2", pending_removals.size() == 2, "confirmation must list the 2 snapshots to remove");
    static const QRegularExpression removal_entry(QStringLiteral("^[0-9a-f]{8} \\(\\d{1,4}[./-]\\d{1,2}[./-]\\d{2,4} \\d{2}:\\d{2}\\)$"));
    for (const QString& entry : pending_removals) {
        SMOKE_CHECK("M2", removal_entry.match(entry).hasMatch(),
            QStringLiteral("unexpected entry in the confirmation list: '%1'").arg(entry));
    }
    trigger(confirm_act);
    SMOKE_CHECK("M2", wait_until([ret_page, confirm_dlg] {
        return !ret_page->property("dirty").toBool() && is_closed(confirm_dlg);
    }, 15000), "confirmRetentionRemoveDialog did not finish saving and close");
    SMOKE_CHECK_CLOSED("M2", confirm_dlg, "confirmRetentionRemoveDialog still open after confirming save");
    SMOKE_CHECK("M2", !ret_page->property("dirty").toBool(), "retention rules still dirty after confirming save");

    // AC-M2-06-5 (0-snapshot removal clause): saving policy that removes 0 snapshots saves immediately without confirmation dialog.
    ret_page->setProperty("keepLastNum", 5);
    QMetaObject::invokeMethod(ret_page, "onFieldEdited");
    SMOKE_CHECK("M2", wait_until([&] { return ret_page->property("dirty").toBool(); }, 1000),
        "BackupRetentionPage did not become dirty after setting keepLastNum=5");
    trigger(save_act);
    wait_until([&] { return !ret_page->property("saveBusy").toBool() && !ret_page->property("dirty").toBool(); }, 6000);
    SMOKE_CHECK_CLOSED("M2", confirm_dlg, "confirmRetentionRemoveDialog must NOT open when 0 snapshots would be removed");
    SMOKE_CHECK("M2", !ret_page->property("dirty").toBool(), "keep_last=5 did not save immediately");
}

} // namespace

// m2-dry-run-preview
void scene_dry_run_preview(const M2Scene& s) {
    QQuickWindow* window = s.window;
    const QString bid = backup_id_at(window, 0);
    SMOKE_CHECK("M2", !bid.isEmpty(), "no backup found");
    QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, bid));
    QMetaObject::invokeMethod(window, "openBackupDryRunPreviewPage", Q_ARG(QVariant, bid), Q_ARG(QVariant, QString()));
    wait_until([&] { return child_item(window, "backupPreviewPage") != nullptr; }, 2000);

    QQuickItem* preview_page = child_item(window, "backupPreviewPage");
    SMOKE_CHECK("M2", preview_page, "BackupPreviewPage did not open");
    wait_until([&] { return preview_page->property("dryRunState").toString() != QLatin1String("running"); }, 12000);
    SMOKE_CHECK("M2", preview_page->property("dryRunState").toString() == QLatin1String("done"),
        "dry-run preview did not complete with state=done");
    QQuickItem* files_view = child_item(window, "dryRunFilesListView");
    QObject* cmd_act = child_object(window, "showDryRunCommandAction");
    SMOKE_CHECK5("M2", files_view, files_view->isVisible(), files_view->property("count").toInt() >= 1, cmd_act, cmd_act->property("visible").toBool(),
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
    SMOKE_CHECK2("M2", total_size, total_size->property("text").toString() == expected_size,
        "dry-run total size is not formatted by formatBytes");
    SMOKE_CHECK2("M2", total_files, total_files->property("text").toString() == expected_files,
        "dry-run total files is not formatted by formatCount");
    SMOKE_CHECK2("M2", changes, changes->property("text").toString() == expected_changes,
        "dry-run change counts are not formatted by formatCount");
    SMOKE_CHECK2("M2", files_heading, files_heading->property("text").toString() == expected_heading,
        "dry-run files heading count is not formatted by formatCount");
    preview_page->setProperty("dryRunResult", real_result);
    QCoreApplication::processEvents();
    smoke_finish("M2", s.warnings.get(), window, s.out_path);
}

// m2-retention-editor-preview-confirm
void scene_retention_editor_preview_confirm(const M2Scene& s) {
    const QString bid = backup_id_at(s.window, 0);
    SMOKE_CHECK("M2", !bid.isEmpty(), "no backup found");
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
    SMOKE_CHECK("M2", !bid.isEmpty(), "no backup found");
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
        SMOKE_CHECK("M2", tab_until_object(window, obj, 30), QStringLiteral("Tab did not reach %1").arg(obj));
    }
    QQuickItem* excl_area = tab_to(window, "excludesTextArea", 30);
    const QString before_txt = excl_area ? excl_area->property("text").toString() : QString();
    press_tab(window);
    SMOKE_CHECK3("M2", excl_area, window->activeFocusItem() != excl_area, excl_area->property("text").toString() == before_txt,
        "Tab trapped or inserted character inside excludesTextArea");
    SMOKE_CHECK("M2", press_until(window, Qt::Key_Escape, [&] { return !child_item(window, "backupExcludesEditPage"); }, 1000),
        "Escape did not close backupExcludesEditPage");

    QMetaObject::invokeMethod(window, "openBackupRetentionPage", Q_ARG(QVariant, bid));
    wait_until([&] { return child_item(window, "backupRetentionPage") != nullptr; }, 2000);
    const QStringList ret_objs = {
        QStringLiteral("retentionPresetCombo"), QStringLiteral("keepLastCheck"),
        QStringLiteral("keepDailyCheck"), QStringLiteral("keepDailySpin"),
        QStringLiteral("keepDailyUnlimitedCheck"), QStringLiteral("withinAllCheck"),
        QStringLiteral("withinDailyCheck"),
    };
    for (const QString& obj : ret_objs) {
        SMOKE_CHECK("M2", tab_until_object(window, obj, 50), QStringLiteral("Retention Tab did not reach %1").arg(obj));
    }
    QQuickItem* wd_cb = window->activeFocusItem();
    SMOKE_CHECK("M2", wd_cb, "active focus missing on withinDailyCheck");
    const bool wd0 = wd_cb->property("checked").toBool();
    send_key(window, Qt::Key_Return);
    SMOKE_CHECK("M2", wait_until([&] { return wd_cb->property("checked").toBool() != wd0; }, 1000),
        "Return did not toggle withinDailyCheck");
    SMOKE_CHECK2("M2", tab_to(window, "withinDailySpin", 10), tab_to(window, "withinDailyUnitCombo", 10),
        "Tab did not reach withinDailySpin / withinDailyUnitCombo after enabling withinDailyCheck");
    QObject* unsaved_ret = child_object(window, "unsavedRetentionDialog");
    press_until(window, Qt::Key_Escape, [&] { return is_open(unsaved_ret); }, 1000);
    SMOKE_CHECK_OPENED("M2", unsaved_ret, "Escape on dirty BackupRetentionPage did not open unsavedRetentionDialog");
    smoke_finish("M2", s.warnings.get(), window, s.out_path);
}

// m2-exit3-unreadable-and-add-exclude
void scene_exit3_unreadable_and_add_exclude(const M2Scene& s) {
    QQuickWindow* window = s.window;
    QAbstractItemModel* rm = model_named(window, "runsModel");
    SMOKE_CHECK2("M2", rm, rm->rowCount() >= 1, "no run found in runsModel");
    const QString rid = rm->data(rm->index(0, 0), 0).toString();
    QMetaObject::invokeMethod(window, "switchTab", Q_ARG(QVariant, 3));
    QMetaObject::invokeMethod(window, "openRunDetailById", Q_ARG(QVariant, rid));
    wait_until([&] {
        QQuickItem* shown = find_visual_item(window, QStringLiteral("runDetailErrorMessage"));
        return shown && shown->isVisible();
    }, 10000);

    QQuickItem* cause = find_visual_item(window, QStringLiteral("runDetailErrorMessage"));
    SMOKE_CHECK_VISIBLE("M2", cause, "cause of the run missing on the Exit 3 RunDetailPage");
    SMOKE_CHECK("M2", cause->property("type").toInt() == 2, "cause of a run with a warning must be shown as a warning");
    const QString cause_text = cause->property("text").toString();
    const bool de_run = s.lang == QLatin1String("de");
    SMOKE_CHECK("M2", cause_text.contains(de_run ? QStringLiteral("nicht lesen durfte") : QStringLiteral("could not read")),
        "cause of the run must say which files Kestic could not read");
    SMOKE_CHECK("M2", !cause_text.contains(de_run ? QStringLiteral("unvollständig") : QStringLiteral("incomplete")),
        "cause of the run must not say the snapshot is incomplete");

    QQuickItem* add_btn = find_visual_item(window, QStringLiteral("addUnreadableExcludeButton"));
    SMOKE_CHECK_VISIBLE("M2", add_btn, "addUnreadableExcludeButton missing or not visible on Exit 3 RunDetailPage");
    SMOKE_CHECK("M2", click_ui_item(window, add_btn, "Add to Exclude Rules"), "failed to click addUnreadableExcludeButton");
    QObject* dlg = child_object(window, "addExcludePromptDialog");
    wait_until([&] { return dlg && dlg->property("visible").toBool(); }, 10000);
    QObject* confirm_act = child_object(window, "confirmAddExcludeAction");
    SMOKE_CHECK3("M2", dlg, dlg->property("visible").toBool(), confirm_act, "addExcludePromptDialog did not open");
    SMOKE_CHECK("M2", save_screenshot(window, s.out_path), "could not save the screenshot");
    trigger(confirm_act);
    wait_until([&] { return is_closed(dlg); }, 10000);
    SMOKE_CHECK_CLOSED("M2", dlg, "addExcludePromptDialog did not close after confirmAddExcludeAction");

    QQuickItem* list = find_visual_item(window, QStringLiteral("unreadableFilesList"));
    SMOKE_CHECK_VISIBLE("M2", list, "unreadableFilesList missing");
    SMOKE_CHECK("M2", list->property("activeFocusOnTab").toBool(), "the list of unreadable files is a Tab stop");
    SMOKE_CHECK("M2", add_btn->property("focusPolicy").toInt() == Qt::NoFocus,
        "the button of a row is no Tab stop of its own");
    window->requestActivate();
    QCoreApplication::processEvents();
    list->forceActiveFocus(Qt::TabFocusReason);
    wait_until([&] { return list->property("currentIndex").toInt() == 0; }, 1000);
    QQuickItem* row = list->property("currentItem").value<QQuickItem*>();
    SMOKE_CHECK2("M2", row, row && row->property("focusPolicy").toInt() == Qt::ClickFocus,
        "a row of the list takes the focus by click only");
    send_key(window, Qt::Key_Return);
    SMOKE_CHECK("M2", wait_until([&] { return dlg->property("visible").toBool(); }, 10000),
        "Enter on an unreadable file asks to add it to the exclude rules");
    QMetaObject::invokeMethod(dlg, "reject");
    SMOKE_CHECK("M2", wait_until([&] { return is_closed(dlg); }, 600),
        "addExcludePromptDialog did not close after reject");
    SMOKE_CHECK_CLOSED("M2", dlg, "addExcludePromptDialog still open after reject");
    smoke_finish("M2", s.warnings.get());
}

bool check_full_config_rich_excludes(const M2Scene& s, const QString& nested_bid,
    QQuickItem* excl_row, const QString& orig_excludes_json, const QString& orig_excl_val,
    const QString& expected_expert_hdr, const QString& expected_excl_file_line) {
    QObject* backend = s.backend;
    const bool de_run = s.lang == QLatin1String("de");
    auto fetch_revision = [&]() {
        QString rev;
        const bool ok = QMetaObject::invokeMethod(backend, "backupRevision", Qt::DirectConnection,
            Q_RETURN_ARG(QString, rev), Q_ARG(QString, nested_bid));
        return ok ? rev : QString();
    };
    auto fail_if = [&](bool cond, int line, const QString& msg) {
        if (!cond) {
            smoke_fail_at("M2", __FILE__, line, msg);
            return true;
        }
        return false;
    };
    const QString rev_before = fetch_revision();
    if (fail_if(!rev_before.isEmpty(), __LINE__, QStringLiteral("AC-M2-11-1 failed to fetch backup revision"))) {
        return false;
    }
    const QString rich_excludes_json = QStringLiteral(
        R"({"folders":["/tmp/excluded-cache"],"lines":["*.tmp"],"exclude_caches":true,"exclude_trash":true,"one_file_system":true,"exclude_larger_than":"2G","ignore_case":true,"exclude_if_present":[".nobackup"]})");
    backend->setProperty("last_action_error", QString());
    int update_req = 0;
    if (fail_if(QMetaObject::invokeMethod(backend, "updateBackupExcludes", Qt::DirectConnection,
            Q_RETURN_ARG(int, update_req),
            Q_ARG(QString, nested_bid), Q_ARG(QString, rich_excludes_json), Q_ARG(QString, rev_before)),
            __LINE__, QStringLiteral("AC-M2-11-1 invokeMethod updateBackupExcludes failed"))
        || fail_if(update_req > 0, __LINE__, QStringLiteral("AC-M2-11-1 updateBackupExcludes returned invalid request id"))) {
        return false;
    }
    if (fail_if(wait_until([&] {
            const QString err = backend->property("last_action_error").toString();
            const QString rev_now = fetch_revision();
            return !err.isEmpty() || (rev_now != rev_before
                && excl_row->property("rowValue").toString().contains(QStringLiteral("/tmp/excluded-cache")));
        }, 10000), __LINE__, QStringLiteral("AC-M2-11-1 timed out waiting for rich excludes update"))
        || fail_if(backend->property("last_action_error").toString().isEmpty(), __LINE__,
            QStringLiteral("AC-M2-11-1 updateBackupExcludes failed: '%1'")
                .arg(backend->property("last_action_error").toString()))) {
        return false;
    }
    const QString rev_after_rich = fetch_revision();
    const QString rich_excl_val = excl_row->property("rowValue").toString();
    const std::pair<QString, QString> expected_lines[] = {
        { de_run ? QStringLiteral("Ordner: /tmp/excluded-cache") : QStringLiteral("Folders: /tmp/excluded-cache"),
            QStringLiteral("folder rule") },
        { de_run ? QStringLiteral("Cache-Ordner ausschließen (CACHEDIR.TAG)")
                 : QStringLiteral("Exclude cache folders (CACHEDIR.TAG)"),
            QStringLiteral("exclude_caches") },
        { de_run ? QStringLiteral("Papierkorb-Ordner ausschließen")
                 : QStringLiteral("Exclude trash folders"),
            QStringLiteral("exclude_trash") },
        { de_run ? QStringLiteral("Nur dieses Dateisystem") : QStringLiteral("Only this file system"),
            QStringLiteral("one_file_system") },
        { de_run ? QStringLiteral("Dateien größer als 2G") : QStringLiteral("Files larger than 2G"),
            QStringLiteral("exclude_larger_than") },
        { de_run ? QStringLiteral("Groß-/Kleinschreibung ignorieren (--iexclude)")
                 : QStringLiteral("Case-insensitive (--iexclude)"),
            QStringLiteral("ignore_case") },
        { de_run ? QStringLiteral("Markierungsdateien: .nobackup")
                 : QStringLiteral("Marker files: .nobackup"),
            QStringLiteral("exclude_if_present") },
        { expected_expert_hdr, QStringLiteral("expert rules alongside options") },
        { expected_excl_file_line, QStringLiteral("exclude file path alongside options") },
    };
    for (const auto& [needle, what] : expected_lines) {
        if (fail_if(rich_excl_val.contains(needle), __LINE__,
                QStringLiteral("AC-M2-11-1 missing %1 in '%2'").arg(what, rich_excl_val))) {
            return false;
        }
    }

    // Restore original excludes so the screenshot and subsequent fixture runs see the seeded backup.
    backend->setProperty("last_action_error", QString());
    int restore_req = 0;
    if (fail_if(QMetaObject::invokeMethod(backend, "updateBackupExcludes", Qt::DirectConnection,
            Q_RETURN_ARG(int, restore_req),
            Q_ARG(QString, nested_bid), Q_ARG(QString, orig_excludes_json), Q_ARG(QString, rev_after_rich)),
            __LINE__, QStringLiteral("AC-M2-11-1 invokeMethod restore updateBackupExcludes failed"))
        || fail_if(restore_req > 0, __LINE__, QStringLiteral("AC-M2-11-1 restore updateBackupExcludes returned invalid request id"))
        || fail_if(wait_until([&] {
            const QString err = backend->property("last_action_error").toString();
            const QString rev_now = fetch_revision();
            return !err.isEmpty() || (rev_now != rev_after_rich
                && excl_row->property("rowValue").toString() == orig_excl_val);
        }, 10000), __LINE__, QStringLiteral("AC-M2-11-1 timed out restoring original excludes"))
        || fail_if(backend->property("last_action_error").toString().isEmpty(), __LINE__,
            QStringLiteral("AC-M2-11-1 restoring excludes failed: '%1'")
                .arg(backend->property("last_action_error").toString()))
        || fail_if(excl_row->property("rowValue").toString() == orig_excl_val, __LINE__,
            QStringLiteral("AC-M2-11-1 excludes row did not return to original value after restore"))) {
        return false;
    }
    return true;
}

bool check_full_config_page(const M2Scene& s, const QString& nested_bid) {
    QQuickWindow* window = s.window;
    // AC-M2-11-1 & AC-M2-11-2: BackupFullConfigPage shows all summary rows (source & kind,
    // destination & KWallet/Secret Service notice, exclude rules/options/file path, retention,
    // schedule, conditions) and no plaintext secrets.
    QMetaObject::invokeMethod(window, "openBackupFullConfigPage", Q_ARG(QVariant, nested_bid));
    auto fail_if = [&](bool cond, int line, const QString& msg) {
        if (!cond) {
            smoke_fail_at("M2", __FILE__, line, msg);
            return true;
        }
        return false;
    };
    if (fail_if(wait_until([&] { return child_item(window, "backupFullConfigPage") != nullptr; }, 2000),
            __LINE__, QStringLiteral("BackupFullConfigPage did not open"))) {
        return false;
    }
    QQuickItem* full_page = child_item(window, "backupFullConfigPage");
    QQuickItem* src_row = child_item(window, "fullConfigSourceRow");
    QQuickItem* dest_row = child_item(window, "fullConfigDestinationRow");
    QQuickItem* excl_row = child_item(window, "fullConfigExcludesRow");
    QQuickItem* ret_row = child_item(window, "fullConfigRetentionRow");
    QQuickItem* sched_row = child_item(window, "fullConfigScheduleRow");
    QQuickItem* cond_row = child_item(window, "fullConfigConditionsRow");
    if (fail_if(full_page && src_row && dest_row && excl_row && ret_row && sched_row && cond_row,
            __LINE__, QStringLiteral("BackupFullConfigPage summary rows missing"))) {
        return false;
    }

    const bool de_run = s.lang == QLatin1String("de");
    QAbstractItemModel* backups_model = model_named(window, "backupsModel");
    const int nested_row = model_row(window, "backupsModel", "backupId", nested_bid);
    if (fail_if(backups_model != nullptr && nested_row >= 0, __LINE__,
            QStringLiteral("nested backup row missing in backupsModel"))) {
        return false;
    }
    const QString expected_src_path = role_value(backups_model, nested_row, "sourcePath").toString();
    const QString orig_excludes_json = role_value(backups_model, nested_row, "excludesJson").toString();
    const QString expected_excl_file = role_value(backups_model, nested_row, "excludeFilePath").toString();
    if (fail_if(expected_src_path.endsWith(QStringLiteral("/src-home/Bilder"))
            && expected_excl_file.endsWith(QStringLiteral("/excludes/%1.txt").arg(nested_bid)), __LINE__,
            QStringLiteral("nested backup fixture paths unexpected"))) {
        return false;
    }

    const QString src_val = src_row->property("rowValue").toString();
    const QString dest_val = dest_row->property("rowValue").toString();
    const QString orig_excl_val = excl_row->property("rowValue").toString();
    const QString ret_val = ret_row->property("rowValue").toString();
    const QString sched_val = sched_row->property("rowValue").toString();
    const QString cond_val = cond_row->property("rowValue").toString();
    const QString expected_src = expected_src_path
        + (de_run ? QStringLiteral(" (Ordner)") : QStringLiteral(" (Folder)"));
    const QString expected_ret = de_run
        ? QStringLiteral("Standard – reicht etwa 1 Jahr zurück (7 tägliche, 4 wöchentliche, 12 monatliche)")
        : QStringLiteral("Standard – reaches back about 1 year (7 daily, 4 weekly, 12 monthly)");
    const QString expected_sched = de_run ? QStringLiteral("Nur manuell") : QStringLiteral("Manual only");
    const QString expected_cond = de_run ? QStringLiteral("Nur am Netzstrom") : QStringLiteral("AC power only");
    const QString expected_expert_hdr = de_run
        ? QStringLiteral("Expertenregeln:\n*.tmp")
        : QStringLiteral("Expert rules:\n*.tmp");
    const QString expected_excl_file_line = (de_run ? QStringLiteral("Ausschlussdatei: ") : QStringLiteral("Exclude file: "))
        + expected_excl_file;

    if (fail_if(src_val == expected_src, __LINE__,
            QStringLiteral("AC-M2-11-1 source row mismatch: got '%1', expected '%2'").arg(src_val, expected_src))
        || fail_if(dest_val.contains(QStringLiteral("NAS Backup")), __LINE__,
            QStringLiteral("AC-M2-11-1 destination row missing destination name: '%1'").arg(dest_val))
        || fail_if(dest_val.contains(QStringLiteral("KWallet")), __LINE__,
            QStringLiteral("Full Config page missing KWallet hint"))
        || fail_if(dest_val.contains(QStringLiteral("Secret Service")), __LINE__,
            QStringLiteral("Full Config page missing Secret Service hint"))
        || fail_if(ret_val == expected_ret, __LINE__,
            QStringLiteral("AC-M2-11-1 retention row mismatch: got '%1', expected '%2'").arg(ret_val, expected_ret))
        || fail_if(sched_val == expected_sched, __LINE__,
            QStringLiteral("AC-M2-11-1 schedule row mismatch: got '%1', expected '%2'").arg(sched_val, expected_sched))
        || fail_if(cond_val == expected_cond, __LINE__,
            QStringLiteral("AC-M2-11-1 conditions row mismatch: got '%1', expected '%2'").arg(cond_val, expected_cond))
        || fail_if(orig_excl_val.contains(expected_expert_hdr), __LINE__,
            QStringLiteral("AC-M2-11-1 excludes row missing expert rules: '%1'").arg(orig_excl_val))
        || fail_if(orig_excl_val.contains(expected_excl_file_line), __LINE__,
            QStringLiteral("AC-M2-11-1 excludes row missing exclude file path: '%1'").arg(orig_excl_val))) {
        return false;
    }

    if (!check_full_config_rich_excludes(s, nested_bid, excl_row, orig_excludes_json,
            orig_excl_val, expected_expert_hdr, expected_excl_file_line)) {
        return false;
    }

    const QString repo_password = qEnvironmentVariable("KESTIC_SMOKE_REPO_PASSWORD");
    if (fail_if(!repo_password.isEmpty(), __LINE__, QStringLiteral("KESTIC_SMOKE_REPO_PASSWORD not set"))) {
        return false;
    }
    QList<QQuickItem*> full_items;
    collect_visual_descendants(full_page, full_items);
    for (QQuickItem* it : std::as_const(full_items)) {
        if (fail_if(!it->property("text").toString().contains(repo_password), __LINE__,
                QStringLiteral("plaintext password leaked on BackupFullConfigPage"))) {
            return false;
        }
    }
    return true;
}

// m2-drive-unmounted-nested-and-full-config
void scene_drive_unmounted_nested_and_full_config(const M2Scene& s) {
    QQuickWindow* window = s.window;
    QObject* backend = s.backend;
    const QString drive_bid = backup_id_at(window, 0);
    const QString nested_bid = backup_id_at(window, 1);
    SMOKE_CHECK2("M2", !drive_bid.isEmpty(), !nested_bid.isEmpty(), "expected at least 2 backups for drive + nested smoke");

    SMOKE_CHECK("M2", finish_incubation(window),
        "asynchronous QML creation did not finish before the drive backup replaces the overview");
    QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, drive_bid));
    wait_until([&] { return action_button(window, QStringLiteral("detailBackupNowAction")) != nullptr; }, 2000);
    QObject* detail_act = child_object(window, "detailBackupNowAction");
    QQuickItem* detail_btn = action_button(window, QStringLiteral("detailBackupNowAction"));
    QQuickItem* reason_lbl = child_item(window, "backupDetailUnavailableReason");
    SMOKE_CHECK3("M2", detail_act, detail_btn, reason_lbl, "BackupDetailPage controls missing for drive backup");
    SMOKE_CHECK3("M2", !detail_act->property("enabled").toBool(), !detail_btn->isEnabled(), reason_lbl->isVisible(),
        "Back Up Now must be disabled and unavailable reason visible for unmounted drive");
    const QString reason_txt = reason_lbl->property("text").toString();
    const QString expected_reason = (s.lang == QLatin1String("de"))
        ? QStringLiteral("Laufwerk nicht eingehängt")
        : QStringLiteral("drive not mounted");
    SMOKE_CHECK("M2", reason_txt.contains(expected_reason), QStringLiteral("unexpected unmounted drive reason '%1'").arg(reason_txt));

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
        SMOKE_CHECK2("M2", request > 0, !removed, "removing an unknown backup must fail");
        SMOKE_CHECK("M2", not_found_text == expected_not_found, QStringLiteral("unexpected NotFound error text '%1'").arg(not_found_text));
    }

    SMOKE_CHECK("M2", finish_incubation(window),
        "asynchronous QML creation did not finish before the nested backup replaces the drive backup");
    QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, nested_bid));
    wait_until([&] {
        QQuickItem* shown = find_visual_item(window, QStringLiteral("nestedSourceWarningBanner"));
        return shown && shown->isVisible();
    }, 2000);
    QQuickItem* nested_banner = find_visual_item(window, QStringLiteral("nestedSourceWarningBanner"));
    SMOKE_CHECK_VISIBLE("M2", nested_banner, "nestedSourceWarningBanner not visible on BackupDetailPage");
    SMOKE_CHECK("M2", finish_incubation(window),
        "asynchronous QML creation did not finish before BackupSourceEditPage opens");
    QMetaObject::invokeMethod(window, "openBackupSourcePage", Q_ARG(QVariant, nested_bid));
    wait_until([&] {
        QQuickItem* shown = find_visual_item(window, QStringLiteral("sourceNestedWarningBanner"));
        return shown && shown->isVisible();
    }, 10000);
    QQuickItem* src_nested_banner = find_visual_item(window, QStringLiteral("sourceNestedWarningBanner"));
    SMOKE_CHECK_VISIBLE("M2", src_nested_banner, "sourceNestedWarningBanner not visible on BackupSourceEditPage");

    SMOKE_CHECK("M2", finish_incubation(window),
        "asynchronous QML creation did not finish before BackupSourceEditPage closes");
    SMOKE_CHECK("M2", press_until(window, Qt::Key_Escape, [&] { return !child_item(window, "backupSourceEditPage"); }, 1000),
        "Escape did not close backupSourceEditPage");
    SMOKE_CHECK("M2", finish_incubation(window),
        "asynchronous QML creation did not finish before BackupFullConfigPage opens");
    if (!check_full_config_page(s, nested_bid)) {
        return;
    }
    SMOKE_CHECK("M2", finish_incubation(window),
        "asynchronous QML creation did not finish before the screenshot and the end of the run");
    smoke_finish("M2", s.warnings.get(), window, s.out_path);
}

namespace {

bool has_cancel_focus(QQuickWindow* window) {
    QQuickItem* focused = window->activeFocusItem();
    if (!focused) return false;
    const QString text = focused->property("text").toString();
    return text == QLatin1String("Cancel") || text == QLatin1String("Abbrechen");
}

QString current_retention_json(QQuickWindow* window, const QString& bid) {
    QVariant data_now;
    QMetaObject::invokeMethod(window, "findBackupData", Q_RETURN_ARG(QVariant, data_now), Q_ARG(QVariant, bid));
    return data_now.toMap().value(QStringLiteral("retentionJson")).toString();
}

void check_preview_failed_dialog_layout(
    const M2Scene& s,
    QObject* failed_dlg,
    QQuickItem* failed_text
) {
    QQuickWindow* window = s.window;
    // AC-M19-873-5: one single error message without buttons or nested banners; all 4 buttons at
    // the bottom (Help on the left / top row in two-row mode, Cancel rightmost) and none cut off.
    QQuickItem* dlg_content = failed_dlg->property("contentItem").value<QQuickItem*>();
    QQuickItem* dlg_footer = failed_dlg->property("footer").value<QQuickItem*>();
    SMOKE_CHECK2("M19", dlg_content != nullptr, dlg_footer != nullptr, "dialog contentItem or footer missing");
    QList<QQuickItem*> content_children;
    collect_visual_descendants(dlg_content, content_children);
    int content_buttons = 0;
    int content_inline_msgs = 0;
    int content_text_items = 0;
    QQuickItem* single_text_item = nullptr;
    const QString dlg_title = failed_dlg->property("title").toString();
    QStringList text_item_descs;
    for (QQuickItem* it : std::as_const(content_children)) {
        if (it->inherits("QQuickAbstractButton")) {
            ++content_buttons;
        }
        const QString cls = QString::fromLatin1(it->metaObject()->className());
        if (cls.contains(QStringLiteral("InlineMessage")) || cls.contains(QStringLiteral("LiteralMessage"))) {
            ++content_inline_msgs;
        }
        if (it->isVisible() && (it->inherits("QQuickText") || it->inherits("QQuickTextEdit"))
            && !it->property("text").toString().trimmed().isEmpty()) {
            if (cls.startsWith(QStringLiteral("Heading")) && it->property("text").toString() == dlg_title) {
                continue;
            }
            ++content_text_items;
            single_text_item = it;
            text_item_descs.append(QStringLiteral("%1(%2)").arg(cls, it->objectName()));
        }
    }
    bool text_is_failed_label = false;
    for (QQuickItem* cur = single_text_item; cur != nullptr; cur = cur->parentItem()) {
        if (cur == failed_text) {
            text_is_failed_label = true;
            break;
        }
    }
    SMOKE_CHECK4("M19", content_buttons == 0, content_inline_msgs == 0, content_text_items == 1,
        text_is_failed_label,
        QStringLiteral("AC-M19-873-5: dialog content must contain exactly 1 visible text item (retentionPreviewFailedText), 0 buttons, and 0 InlineMessage/LiteralMessage (got %1: %2)")
            .arg(content_text_items)
            .arg(text_item_descs.join(QStringLiteral(", "))));

    auto footer_btn = [&](const char* action_name) -> QQuickItem* {
        QObject* act = child_object(window, action_name);
        if (!act) return nullptr;
        QVariant btn_var;
        QMetaObject::invokeMethod(dlg_footer, "buttonFor", Q_RETURN_ARG(QVariant, btn_var),
            Q_ARG(QVariant, QVariant::fromValue(act)));
        return btn_var.value<QQuickItem*>();
    };
    QQuickItem* help_btn = footer_btn("retentionPreviewFailedHelpAction");
    QQuickItem* retry_btn = footer_btn("retentionPreviewFailedRetryAction");
    QQuickItem* save_anyway_btn = footer_btn("retentionPreviewFailedSaveAnywayAction");
    QQuickItem* cancel_btn = footer_btn("retentionPreviewFailedCancelAction");
    SMOKE_CHECK4("M19", help_btn, retry_btn, save_anyway_btn, cancel_btn,
        "AC-M19-873-5: all 4 footer buttons (Help, Try Again, Save Anyway, Cancel) must exist");
    const qreal content_bottom = dlg_content->mapToScene(QPointF(0, dlg_content->height())).y();
    for (QQuickItem* btn : { help_btn, retry_btn, save_anyway_btn, cancel_btn }) {
        const qreal btn_top = btn->mapToScene(QPointF(0, 0)).y();
        const qreal btn_bottom = btn->mapToScene(QPointF(0, btn->height())).y();
        SMOKE_CHECK3("M19", btn->isVisible(), btn->width() + 0.5 >= btn->implicitWidth(),
            btn->mapToScene(QPointF(btn->width(), 0)).x() <= window->width() + 0.5,
            "AC-M19-873-5: footer button must be visible and not cut off horizontally");
        SMOKE_CHECK2("M19", btn_top >= content_bottom - 0.5, btn_bottom <= window->height() + 0.5,
            "AC-M19-873-5: footer button must sit below contentItem and inside window height");
    }
    const qreal hx = help_btn->mapToScene(QPointF(0, 0)).x();
    const qreal hy = help_btn->mapToScene(QPointF(0, 0)).y();
    const qreal sx = save_anyway_btn->mapToScene(QPointF(0, 0)).x();
    const qreal sy = save_anyway_btn->mapToScene(QPointF(0, 0)).y();
    const qreal rx = retry_btn->mapToScene(QPointF(0, 0)).x();
    const qreal ry = retry_btn->mapToScene(QPointF(0, 0)).y();
    const qreal cx = cancel_btn->mapToScene(QPointF(0, 0)).x();
    const qreal cy = cancel_btn->mapToScene(QPointF(0, 0)).y();
    if (window->width() >= 600) {
        SMOKE_CHECK3("M19", hx < sx && hx < rx, cx > sx, cx > rx,
            "AC-M19-873-5 (a): Help must be on the left and Cancel rightmost at default width");
    } else {
        SMOKE_CHECK4("M19", hy < sy && hy < ry && hy < cy, cx > sx, cx > rx, hx < cx,
            "AC-M19-873-5 (b): Help must be on top-left and Cancel rightmost in two-row minimum width");
    }

    LayoutInvariantOptions layout_opts;
    layout_opts.screen_name = QStringLiteral("retention-preview-failed");
    layout_opts.layout_mode = window->width() < 600 ? QStringLiteral("narrow") : QStringLiteral("wide");
    layout_opts.lang = s.lang;
    SMOKE_CHECK("M19", assert_window_layout_invariants(window, layout_opts, 87301) == 0,
        "retentionPreviewFailedDialog layout invariants failed");
}

void check_preview_failed_actions(
    const M2Scene& s,
    QQuickItem* ret_page,
    QObject* failed_dlg,
    QQuickItem* failed_text,
    const QString& bid,
    const QString& repo_dir,
    const QString& moved_dir,
    const QString& initial_json
) {
    QQuickWindow* window = s.window;
    QObject* unsaved_dlg = child_object(window, "unsavedRetentionDialog");
    QObject* save_act = child_object(window, "saveRetentionAction");
    trigger(save_act);
    SMOKE_CHECK2("M19", ret_page->property("saveBusy").toBool(), is_closed(unsaved_dlg),
        "saveRetentionAction must enter saveBusy with unsavedRetentionDialog closed");
    send_key(window, Qt::Key_Escape);
    QCoreApplication::processEvents();
    SMOKE_CHECK2("M19", is_closed(unsaved_dlg), child_item(window, "backupRetentionPage") != nullptr,
        "AC-M19-873-3: Escape during in-flight preview must not open unsavedRetentionDialog or pop page");
    SMOKE_CHECK("M19", wait_until([&] { return is_open(failed_dlg); }, 15000),
        "retentionPreviewFailedDialog did not reopen");

    QObject* help_act = child_object(window, "retentionPreviewFailedHelpAction");
    QObject* handbook_dlg = lookup<QObject>(window, "handbookUrlDialog");
    SMOKE_CHECK2("M19", help_act != nullptr, handbook_dlg != nullptr, "Help action or handbookUrlDialog missing");
    QGuiApplication::clipboard()->clear();
    trigger(help_act);
    SMOKE_CHECK("M19", wait_until([&] {
        return QGuiApplication::clipboard()->text().contains(QStringLiteral("troubleshooting/#destination_unreachable"));
    }, 2000), "Help button did not resolve and copy troubleshooting help URL while modal dialog is open");
    SMOKE_CHECK3("M19", current_retention_json(window, bid) == initial_json,
        is_open(failed_dlg), is_closed(handbook_dlg),
        "Help button must not save rules or stack handbookUrlDialog over retentionPreviewFailedDialog");

    SMOKE_CHECK("M19", QDir().rename(moved_dir, repo_dir), "could not restore repo_dir for Try Again");
    QObject* retry_act = child_object(window, "retentionPreviewFailedRetryAction");
    SMOKE_CHECK("M19", retry_act != nullptr, "retentionPreviewFailedRetryAction missing");
    trigger(retry_act);
    QObject* confirm_dlg = child_object(window, "confirmRetentionRemoveDialog");
    SMOKE_CHECK("M19", wait_until([&] { return is_open(confirm_dlg); }, 15000),
        "Try Again did not run preview and open confirmRetentionRemoveDialog");
    SMOKE_CHECK("M19", press_until(window, Qt::Key_Escape, [&] { return is_closed(confirm_dlg); }, 1000),
        "Escape did not close confirmRetentionRemoveDialog");

    // AC-M19-873-2 (c): Save Anyway saves exactly once even on rapid double-trigger.
    SMOKE_CHECK("M19", QDir().rename(repo_dir, moved_dir), "could not move repo_dir for Save Anyway");
    trigger(save_act);
    SMOKE_CHECK("M19", wait_until([&] { return is_open(failed_dlg); }, 15000),
        "retentionPreviewFailedDialog did not open before Save Anyway");
    QObject* save_anyway = child_object(window, "retentionPreviewFailedSaveAnywayAction");
    SMOKE_CHECK("M19", save_anyway != nullptr, "retentionPreviewFailedSaveAnywayAction missing");
    const int done_sig = s.backend->metaObject()->indexOfSignal("daemonCallDone(int,bool,QString)");
    SMOKE_CHECK("M19", done_sig >= 0, "daemonCallDone signal missing");
    QSignalSpy save_calls(s.backend, s.backend->metaObject()->method(done_sig));
    SMOKE_CHECK("M19", save_calls.isValid(), "QSignalSpy on daemonCallDone must be valid");
    trigger(save_anyway);
    trigger(save_anyway);
    SMOKE_CHECK("M19", wait_until([&] {
        return is_closed(failed_dlg) && !ret_page->property("saving").toBool() && !ret_page->property("dirty").toBool();
    }, 15000), "AC-M19-873-2 (c): Save Anyway did not save rules and close dialog");
    SMOKE_CHECK2("M19", save_calls.count() == 1, !ret_page->property("changedElsewhere").toBool(),
        QStringLiteral("AC-M19-873-2 (c): Save Anyway must complete exactly 1 save call (got %1)")
            .arg(save_calls.count()));
    const QString saved_json = current_retention_json(window, bid);

    // AC-M19-873-1 (a): preview cannot start (stopped daemon) with non-empty pendingSaveRetentionJson.
    int bad_req = -1;
    QMetaObject::invokeMethod(s.backend, "startRetentionPreview", Q_RETURN_ARG(int, bad_req),
        Q_ARG(QString, bid), Q_ARG(QString, QStringLiteral("{bad")));
    SMOKE_CHECK("M19", bad_req == 0, "invalid retention JSON must return request 0");
    ret_page->setProperty("keepLastOn", true);
    ret_page->setProperty("keepLastNum", 2);
    ret_page->setProperty("keepLastAll", false);
    QMetaObject::invokeMethod(ret_page, "onFieldEdited");
    SMOKE_CHECK("M19", wait_until([&] { return ret_page->property("dirty").toBool(); }, 2000),
        "BackupRetentionPage did not become dirty for start-failure test");
    QMetaObject::invokeMethod(s.backend, "confirmQuit");
    SMOKE_CHECK("M19", wait_until([&] { return !s.backend->property("daemon_usable").toBool(); }, 10000),
        "daemon did not stop after confirmQuit");
    QMetaObject::invokeMethod(ret_page, "triggerSave", Q_ARG(QVariant, false), Q_ARG(QVariant, QVariant()));
    SMOKE_CHECK("M19", wait_until([&] { return is_open(failed_dlg); }, 10000),
        "AC-M19-873-1 (a): dialog did not open when preview could not start");
    const QString start_reason = ret_page->property("previewFailedReason").toString();
    SMOKE_CHECK3("M19", !start_reason.trimmed().isEmpty(),
        failed_text->property("text").toString().contains(start_reason),
        start_reason == s.backend->property("retention_preview_error").toString(),
        "AC-M19-873-1 (a): dialog must name the start failure reason");
    SMOKE_CHECK2("M19", current_retention_json(window, bid) == saved_json, ret_page->property("dirty").toBool(),
        "AC-M19-873-1 (a): rules must not be saved when preview cannot start");
    SMOKE_CHECK("M19", press_until(window, Qt::Key_Escape, [&] { return is_closed(failed_dlg); }, 1000),
        "Escape did not close retentionPreviewFailedDialog after start failure");
}

} // namespace

// m19-873-retention-preview-failed (AC-M19-873-1, AC-M19-873-2, AC-M19-873-3, AC-M19-873-5)
void scene_m19_873_retention_preview_failed(const M2Scene& s) {
    QQuickWindow* window = s.window;
    const QString bid = backup_id_at(window, 0);
    const QString repo_dir = qEnvironmentVariable("KESTIC_SMOKE_REPO_DIR");
    const QString moved_dir = repo_dir + QStringLiteral(".moved");
    SMOKE_CHECK2("M19", !bid.isEmpty(), !repo_dir.isEmpty(), "backup or KESTIC_SMOKE_REPO_DIR missing");

    QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, bid));
    QMetaObject::invokeMethod(window, "openBackupRetentionPage", Q_ARG(QVariant, bid));
    wait_until([&] { return child_item(window, "backupRetentionPage") != nullptr; }, 2000);
    QQuickItem* ret_page = child_item(window, "backupRetentionPage");
    SMOKE_CHECK("M19", ret_page != nullptr, "backupRetentionPage did not open");
    const QString initial_json = current_retention_json(window, bid);

    ret_page->setProperty("keepLastOn", true);
    ret_page->setProperty("keepLastNum", 1);
    ret_page->setProperty("keepLastAll", false);
    QMetaObject::invokeMethod(ret_page, "onFieldEdited");
    SMOKE_CHECK("M19", wait_until([&] { return ret_page->property("dirty").toBool(); }, 2000),
        "BackupRetentionPage did not become dirty");

    QObject* failed_dlg = child_object(window, "retentionPreviewFailedDialog");
    QQuickItem* failed_text = child_item(window, "retentionPreviewFailedText");
    SMOKE_CHECK2("M19", failed_dlg != nullptr, failed_text != nullptr, "retentionPreviewFailedDialog missing");

    // Cancelled preview saves nothing and does not open retentionPreviewFailedDialog.
    ret_page->setProperty("pendingPopAfterSave", true);
    const QVariantMap cancelled_dto{ { QStringLiteral("state"), QStringLiteral("cancelled") } };
    QMetaObject::invokeMethod(ret_page, "savePreviewAnswered", Q_ARG(QVariant, cancelled_dto));
    QCoreApplication::processEvents();
    SMOKE_CHECK_CLOSED("M19", failed_dlg, "cancelled preview must not open retentionPreviewFailedDialog");
    SMOKE_CHECK2("M19", current_retention_json(window, bid) == initial_json,
        !ret_page->property("pendingPopAfterSave").toBool(),
        "cancelled preview must save nothing and clear pendingPopAfterSave");

    // AC-M19-873-1 (b), AC-M19-873-2 (a)/(b), AC-M19-873-3: from "Save changes?" while leaving,
    // preview fails (moved repo) -> dialog opens, Cancel has focus, Space/Cancel keeps page open.
    SMOKE_CHECK("M19", QDir().rename(repo_dir, moved_dir), "could not move repo_dir to induce preview failure");
    QObject* unsaved_dlg = child_object(window, "unsavedRetentionDialog");
    QObject* unsaved_save = child_object(window, "unsavedSaveAction");
    SMOKE_CHECK2("M19", unsaved_dlg != nullptr, unsaved_save != nullptr, "unsavedRetentionDialog controls missing");
    press_until(window, Qt::Key_Escape, [&] { return is_open(unsaved_dlg); }, 1000);
    SMOKE_CHECK_OPENED("M19", unsaved_dlg, "Escape on dirty BackupRetentionPage did not open unsavedRetentionDialog");
    trigger(unsaved_save);

    SMOKE_CHECK("M19", wait_until([&] { return is_open(failed_dlg); }, 15000),
        "AC-M19-873-1 (b): retentionPreviewFailedDialog did not open on failed preview");
    const QString failed_reason = ret_page->property("previewFailedReason").toString();
    SMOKE_CHECK3("M19", !failed_reason.trimmed().isEmpty(),
        failed_text->property("text").toString().contains(failed_reason),
        failed_reason == s.backend->property("retention_preview_error").toString(),
        "AC-M19-873-1 (b): dialog text must include non-empty retention_preview_error reason");
    SMOKE_CHECK("M19", wait_until([&] { return has_cancel_focus(window); }, 1000),
        QStringLiteral("AC-M19-873-2 (a): Cancel button did not receive initial focus (got %1)")
            .arg(describe_focus_item(window->activeFocusItem())));
    SMOKE_CHECK("M19", current_retention_json(window, bid) == initial_json,
        "AC-M19-873-1 (b): rules must not be saved when preview fails");

    check_preview_failed_dialog_layout(s, failed_dlg, failed_text);
    if (!s.out_path.isEmpty()) {
        SMOKE_CHECK("M19", save_screenshot(window, s.out_path), "could not save preview-failed screenshot");
    }

    // Activate focused Cancel via Space -> closes dialog, keeps page open with unsaved values,
    // and restores focus to BackupRetentionPage.
    send_key(window, Qt::Key_Space);
    SMOKE_CHECK("M19", wait_until([&] { return is_closed(failed_dlg); }, 2000),
        "AC-M19-873-2 (b): Space on focused Cancel did not close dialog");
    SMOKE_CHECK3("M19", child_item(window, "backupRetentionPage") != nullptr,
        ret_page->property("dirty").toBool(), ret_page->property("keepLastNum").toInt() == 1,
        "AC-M19-873-3: cancelling must keep BackupRetentionPage open with its unsaved values");
    SMOKE_CHECK("M19", current_retention_json(window, bid) == initial_json,
        "AC-M19-873-2 (b): cancelling must keep old rules");
    QQuickItem* after_cancel_focus = window->activeFocusItem();
    bool focus_on_ret_page = false;
    for (QQuickItem* cur = after_cancel_focus; cur != nullptr; cur = cur->parentItem()) {
        if (cur == ret_page) {
            focus_on_ret_page = true;
            break;
        }
    }
    SMOKE_CHECK("M19", focus_on_ret_page,
        QStringLiteral("cancelling must restore focus to BackupRetentionPage (got %1)")
            .arg(describe_focus_item(after_cancel_focus)));

    check_preview_failed_actions(s, ret_page, failed_dlg, failed_text, bid, repo_dir, moved_dir, initial_json);
    QDir().rename(moved_dir, repo_dir);
    smoke_finish("M19", s.warnings.get(), window, QString());
}

// m19-873-snapshot-knowledge (AC-M19-873-4)
void scene_m19_873_snapshot_knowledge(const M2Scene& s) {
    QQuickWindow* window = s.window;
    const QString b_known_empty = backup_id_at(window, 0);
    const QString b_unknown = backup_id_at(window, 1);
    const QString repo_dir = qEnvironmentVariable("KESTIC_SMOKE_REPO_DIR");
    const QString moved_dir = repo_dir + QStringLiteral(".moved");
    SMOKE_CHECK3("M19", !b_known_empty.isEmpty(), !b_unknown.isEmpty(), !repo_dir.isEmpty(),
        "two backups or KESTIC_SMOKE_REPO_DIR missing");

    // (a) Open BackupDetailPage for b_known_empty while repo is reachable so Kestic learns it has 0 snapshots.
    QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, b_known_empty));
    QQuickItem* detail_page = child_item(window, "backupDetailPage");
    SMOKE_CHECK("M19", detail_page != nullptr, "backupDetailPage did not open");
    SMOKE_CHECK("M19", wait_until([&] { return detail_page->property("snapshotPreviewLoaded").toBool(); }, 15000),
        "snapshot preview did not load for b_known_empty");

    // Move repo away so retention previews fail for both backups.
    SMOKE_CHECK("M19", QDir().rename(repo_dir, moved_dir), "could not move repo_dir");

    QMetaObject::invokeMethod(window, "openBackupRetentionPage", Q_ARG(QVariant, b_known_empty));
    wait_until([&] { return child_item(window, "backupRetentionPage") != nullptr; }, 2000);
    QQuickItem* ret_a = child_item(window, "backupRetentionPage");
    ret_a->setProperty("keepLastOn", true);
    ret_a->setProperty("keepLastNum", 3);
    ret_a->setProperty("keepLastAll", false);
    QMetaObject::invokeMethod(ret_a, "onFieldEdited");
    SMOKE_CHECK("M19", wait_until([&] { return ret_a->property("dirty").toBool(); }, 2000), "ret_a not dirty");
    trigger(child_object(window, "saveRetentionAction"));
    QObject* failed_a = child_object(window, "retentionPreviewFailedDialog");
    SMOKE_CHECK("M19", wait_until([&] { return !ret_a->property("saveBusy").toBool() && !ret_a->property("dirty").toBool(); }, 15000),
        "AC-M19-873-4 (a): backup known to have 0 snapshots did not save on failed preview");
    SMOKE_CHECK_CLOSED("M19", failed_a, "AC-M19-873-4 (a): dialog must NOT open when backup is known to have 0 snapshots");

    // (b) Open BackupRetentionPage directly for b_unknown (never run, never listed) -> dialog appears.
    QMetaObject::invokeMethod(window, "openBackupRetentionPage", Q_ARG(QVariant, b_unknown));
    wait_until([&] {
        QQuickItem* p = child_item(window, "backupRetentionPage");
        return p && p->property("backupId").toString() == b_unknown;
    }, 2000);
    QQuickItem* ret_b = child_item(window, "backupRetentionPage");
    ret_b->setProperty("keepLastOn", true);
    ret_b->setProperty("keepLastNum", 3);
    ret_b->setProperty("keepLastAll", false);
    QMetaObject::invokeMethod(ret_b, "onFieldEdited");
    SMOKE_CHECK("M19", wait_until([&] { return ret_b->property("dirty").toBool(); }, 2000), "ret_b not dirty");
    trigger(child_object(window, "saveRetentionAction"));
    QObject* failed_b = child_object(window, "retentionPreviewFailedDialog");
    SMOKE_CHECK("M19", wait_until([&] { return is_open(failed_b); }, 15000),
        "AC-M19-873-4 (b): dialog must open when Kestic does not know if backup has snapshots");
    SMOKE_CHECK("M19", ret_b->property("dirty").toBool(), "AC-M19-873-4 (b): unknown backup must not save without confirmation");
    QDir().rename(moved_dir, repo_dir);
    smoke_finish("M19", s.warnings.get(), window, s.out_path);
}

} // namespace kestic::smoke
