// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_layout_invariants.h"

#include <QAccessible>
#include <QJSValue>
#include <QRegularExpression>

namespace kestic::smoke {

namespace {

// What the scripted M2 scenarios below work on.
struct Scene {
    QQuickWindow* window;
    QObject* backend;
    std::shared_ptr<QStringList> warnings;
    QString out_path;
    QString lang;
};

// m2-excludes-simple-expert-lint
void scene_excludes_simple_expert_lint(const Scene& s) {
    QQuickWindow* window = s.window;
    QObject* backend = s.backend;
    const auto& warnings = s.warnings;
    const QString& out_path = s.out_path;
    // AC-M6-36-5 (c): QTest input, before anything opens: the click helper hovers first, makes
    // two separate clicks, reaches an item centred on (0,0) and fails on a covered item.
    const QString input_check = input_self_check(window);
    SMOKE_CHECK("M2", 290, input_check.isEmpty(), "click helper: " + input_check);
    // A click waits until its target has settled and no modal popup covers it any more.
    const QString moving_check = moving_target_self_check(window);
    SMOKE_CHECK("M2", 292, moving_check.isEmpty(), "click helper: " + moving_check);
    const QString modal_check = modal_popup_self_check(window);
    SMOKE_CHECK("M2", 293, modal_check.isEmpty(), "click helper: " + modal_check);
    const QString closing_check = closing_popup_self_check(window);
    SMOKE_CHECK("M2", 294, closing_check.isEmpty(), "click helper: " + closing_check);
    const QString label_check = label_target_self_check(window);
    SMOKE_CHECK("M2", 295, label_check.isEmpty(), "click helper: " + label_check);
    const QString bid = backup_id_at(window, 0);
    SMOKE_CHECK("M2", 201, !bid.isEmpty(), "no backup found in backupsModel");
    QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, bid));
    wait_until([&] { return child_item(window, "editExcludesRow") != nullptr; }, 2000);
    // The keys go to the detail once it stands still: Kirigami enables the pages in view as
    // they slide.
    wait_until([&] { return !pages_moving(window); }, 2000);
    QQuickItem* excl_row = child_item(window, "editExcludesRow");
    SMOKE_CHECK("M2", 12031, excl_row, "editExcludesRow missing on BackupDetailPage");
    QMetaObject::invokeMethod(window, "focusItemInPageStack", Q_ARG(QVariant, QVariant::fromValue<QObject*>(excl_row)));
    wait_until([&] { return window->activeFocusItem() == excl_row; }, 500);
    press_until(window, Qt::Key_Return, [&] { return child_item(window, "backupExcludesEditPage") != nullptr; }, 1000);

    QQuickItem* excl_page = child_item(window, "backupExcludesEditPage");
    QQuickItem* expert_sec = child_item(window, "excludeExpertSection");
    QQuickItem* readonly_info = child_item(window, "expertRulesReadonlyInfo");
    QQuickItem* add_btn = child_item(window, "addExcludeFolderButton");
    QQuickItem* cache_cb = child_item(window, "excludeCachesCheckbox");
    QQuickItem* future_hint = child_item(window, "excludesFutureOnlyHint");
    SMOKE_CHECK("M2", 202, excl_page, "backupExcludesEditPage missing");
    SMOKE_CHECK("M2", 12032, expert_sec, "excludeExpertSection missing");
    SMOKE_CHECK("M2", 12033, readonly_info, "expertRulesReadonlyInfo missing");
    SMOKE_CHECK("M2", 12034, add_btn, "addExcludeFolderButton missing");
    SMOKE_CHECK("M2", 12035, cache_cb, "excludeCachesCheckbox missing");
    // In the narrow window Kirigami enables the new page only as it slides into view; the focus
    // follows within a few frames.
    wait_until([&] { return window->activeFocusItem() == add_btn; }, 1000);
    QQuickItem* excl_col = future_hint ? future_hint->parentItem() : nullptr;
    SMOKE_CHECK("M2", 45601,
        future_hint && excl_col && future_hint->isVisible()
            && future_hint->width() > 0 && future_hint->height() > 0
            && !future_hint->property("truncated").toBool()
            && future_hint->width() <= excl_col->width() + 0.5,
        QStringLiteral("excludesFutureOnlyHint check failed: vis=%1 w=%2 h=%3 trunc=%4 colW=%5")
            .arg(future_hint ? future_hint->isVisible() : false)
            .arg(future_hint ? future_hint->width() : -1)
            .arg(future_hint ? future_hint->height() : -1)
            .arg(future_hint ? future_hint->property("truncated").toBool() : false)
            .arg(excl_col ? excl_col->width() : -1));
    const QString expected_future = s.lang == QLatin1String("de")
        ? QStringLiteral("zukünftige Backups")
        : QStringLiteral("future backups only");
    const QString expected_snapshots = s.lang == QLatin1String("de")
        ? QStringLiteral("Bestehende Snapshots")
        : QStringLiteral("Existing snapshots");
    const QString expected_unchanged = s.lang == QLatin1String("de")
        ? QStringLiteral("ändern sich nicht")
        : QStringLiteral("do not change");
    const QString future_text = future_hint->property("text").toString();
    SMOKE_CHECK3("M2", 45602,
        future_text.contains(expected_future),
        future_text.contains(expected_snapshots),
        future_text.contains(expected_unchanged),
        "excludesFutureOnlyHint must explain future backups only and that existing snapshots do not change");
    SMOKE_CHECK("M2", 12036, window->activeFocusItem() == add_btn,
        QStringLiteral("opening BackupExcludesEditPage must focus addExcludeFolderButton, focus is on %1") .arg(describe_focus_item(window->activeFocusItem())));
    SMOKE_CHECK2("M2", 203, !expert_sec->isVisible(), readonly_info->isVisible(),
        "Simple Mode must hide excludeExpertSection and show expertRulesReadonlyInfo");
    SMOKE_CHECK("M2", 204, readonly_info->property("text").toString().contains(QStringLiteral("3")),
        "expertRulesReadonlyInfo must report 3 hidden expert rules");

    // AC-M2-02-7: dirty Escape opens unsavedExcludesDialog; clean Escape closes immediately and restores focus to editExcludesRow.
    cache_cb->forceActiveFocus(Qt::TabFocusReason);
    QCoreApplication::processEvents();
    send_key(window, Qt::Key_Return);
    wait_until([&] { return excl_page->property("dirty").toBool(); }, 1000);
    SMOKE_CHECK2("M2", 205, excl_page->property("dirty").toBool(), window->activeFocusItem() == cache_cb,
        "toggling excludeCachesCheckbox did not mark dirty or lost focus");
    QObject* unsaved_dlg = child_object(window, "unsavedExcludesDialog");
    press_until(window, Qt::Key_Escape, [&] { return is_open(unsaved_dlg); }, 1000);
    SMOKE_CHECK_OPENED("M2", 206, unsaved_dlg, "Escape on dirty excludes page did not open unsavedExcludesDialog");
    send_key(window, Qt::Key_Escape);
    wait_until([&] { return is_closed(unsaved_dlg); }, 600);
    cache_cb->forceActiveFocus(Qt::TabFocusReason);
    QCoreApplication::processEvents();
    send_key(window, Qt::Key_Return);
    wait_until([&] { return !excl_page->property("dirty").toBool(); }, 1000);
    SMOKE_CHECK2("M2", 207, !excl_page->property("dirty").toBool(), window->activeFocusItem() == cache_cb,
        "toggling back did not restore clean state or lost focus");
    press_until(window, Qt::Key_Escape, [&] { return !child_item(window, "backupExcludesEditPage"); }, 1000);
    SMOKE_CHECK("M2", 208, !child_item(window, "backupExcludesEditPage"),
        "clean Escape did not close BackupExcludesEditPage");
    wait_until([&] { return window->activeFocusItem() == excl_row; }, 1000);
    SMOKE_CHECK("M2", 12037, window->activeFocusItem() == excl_row,
        QStringLiteral("closing BackupExcludesEditPage with Escape did not restore focus to editExcludesRow, focus is on %1") .arg(describe_focus_item(window->activeFocusItem())));

    // Second cycle: pressing Return on editExcludesRow and Escape again must behave identically (no alternating columnView scroll/stack leak).
    press_until(window, Qt::Key_Return, [&] { return child_item(window, "backupExcludesEditPage") != nullptr; }, 1000);
    excl_page = child_item(window, "backupExcludesEditPage");
    add_btn = child_item(window, "addExcludeFolderButton");
    wait_until([&] { return add_btn && window->activeFocusItem() == add_btn; }, 1000);

    // Issue #549: activating addExcludeFolderButton via keyboard opens excludeFolderPickerDialog
    // and restores focus to addExcludeFolderButton on close; addExcludeFolders adds multiple
    // folders with deduplication.
    QObject* picker_dlg = child_object(window, "excludeFolderPickerDialog");
    SMOKE_CHECK("M2", 54901, picker_dlg != nullptr, "excludeFolderPickerDialog missing");
    send_key(window, Qt::Key_Space);
    wait_until([&] { return picker_dlg->property("opened").toBool(); }, 2000);
    SMOKE_CHECK("M2", 54902, picker_dlg->property("opened").toBool(),
        "activating addExcludeFolderButton must open excludeFolderPickerDialog");
    wait_until([&] { return !picker_dlg->property("loading").toBool(); }, 2000);
    QMetaObject::invokeMethod(picker_dlg, "close");
    SMOKE_CHECK("M2", 54903, wait_until([&] { return !picker_dlg->property("opened").toBool(); }, 2000),
        "closing excludeFolderPickerDialog must close it");
    wait_until([&] { return window->activeFocusItem() == add_btn; }, 1000);
    SMOKE_CHECK("M2", 54904, window->activeFocusItem() == add_btn,
        "closing excludeFolderPickerDialog must restore focus to addExcludeFolderButton");
    const QStringList folders_before = excl_page->property("folders").toStringList();
    const QStringList multi_folders{QStringLiteral("/tmp/multi-a"), QStringLiteral("/tmp/multi-b"), QStringLiteral("/tmp/multi-a")};
    QMetaObject::invokeMethod(excl_page, "addExcludeFolders",
        Q_ARG(QVariant, multi_folders));
    wait_until([&] { return excl_page->property("folders").toStringList().size() == folders_before.size() + 2; }, 1000);
    const QStringList folders_after = excl_page->property("folders").toStringList();
    SMOKE_CHECK("M2", 54905,
        folders_after.size() == folders_before.size() + 2
            && folders_after.contains(QStringLiteral("/tmp/multi-a"))
            && folders_after.contains(QStringLiteral("/tmp/multi-b")),
        "addExcludeFolders must add multiple folders with deduplication");
    QMetaObject::invokeMethod(excl_page, "removeExcludeFolder", Q_ARG(QVariant, folders_after.size() - 1));
    QMetaObject::invokeMethod(excl_page, "removeExcludeFolder", Q_ARG(QVariant, folders_after.size() - 2));
    wait_until([&] { return !excl_page->property("dirty").toBool(); }, 1000);
    SMOKE_CHECK2("M2", 12038, add_btn, window->activeFocusItem() == add_btn,
        "second Return on editExcludesRow did not focus addExcludeFolderButton");
    // Verify 2-column Shift-Left invariant (in wide mode: Lv1 disabled off-screen, Lv2 + Lv3 visible at ~50% width each) and accessible breadcrumb bar.
    for (const char* name : {"breadcrumbToolBar", "breadcrumbBackButton", "breadcrumbButton_0", "breadcrumbButton_1"}) {
        QQuickItem* crumb = find_visual_item(window, QString::fromLatin1(name));
        SMOKE_CHECK_VISIBLE("M2", 12039, crumb, QStringLiteral("%1 missing or not visible").arg(QString::fromLatin1(name)));
    }
    for (const char* name : {"breadcrumbButton_0", "breadcrumbButton_1"}) {
        SMOKE_CHECK("M2", 12040, !find_visual_item(window, QString::fromLatin1(name))->property("text").toString().isEmpty(),
            QStringLiteral("%1 has no text").arg(QString::fromLatin1(name)));
    }
    if (!window->property("narrowMode").toBool()) {
        QQuickItem* lv1_page = child_item(window, "backupsListPage");
        QQuickItem* lv2_page = child_item(window, "backupDetailPage");
        QQuickItem* lv3_page = child_item(window, "backupExcludesEditPage");
        // The focus lands before the row has slid to Lv2 + Lv3; ColumnView keeps Lv1 enabled
        // until it has left the view, so the layout is checked once the row stands still.
        wait_until([&] { return !pages_moving(window) && lv1_page && !lv1_page->isEnabled(); }, 2000);
        SMOKE_CHECK5("M2", 12041, lv1_page, !lv1_page->isEnabled(), lv2_page, lv2_page->isEnabled(), lv3_page,
            "wide mode at depth 3 must disable off-screen Lv1 and show Lv2 + Lv3 at 50% width each");
        SMOKE_CHECK3("M2", 12042, lv3_page->isEnabled(), lv2_page->width() >= (window->width() / 2.0 - 10.0), lv3_page->width() >= (window->width() / 2.0 - 10.0),
            "wide mode at depth 3 must disable off-screen Lv1 and show Lv2 + Lv3 at 50% width each");
    }
    // Opening another Lv3 page (Source) while Excludes is open must REPLACE Lv3 at depth 3, never stack to depth 4.
    QMetaObject::invokeMethod(window, "openBackupSourcePage", Q_ARG(QVariant, bid));
    wait_until([&] { return child_item(window, "backupSourceEditPage") != nullptr; }, 2000);
    SMOKE_CHECK2("M2", 12043, !child_item(window, "backupExcludesEditPage"), child_item(window, "backupSourceEditPage"),
        "opening BackupSourceEditPage from Lv2 did not replace BackupExcludesEditPage at depth 3");
    press_until(window, Qt::Key_Escape, [&] { return !child_item(window, "backupSourceEditPage"); }, 1000);
    wait_until([&] { return window->activeFocusItem() == excl_row; }, 1000);
    SMOKE_CHECK2("M2", 12044, !child_item(window, "backupSourceEditPage"), window->activeFocusItem() == excl_row,
        "Escape after Lv3 replacement did not close subpage or restore focus to editExcludesRow");

    // Reopen and enable Expert Mode via the inline notice dialog (AC-M2-02-2 / AC-M2-02-3).
    QMetaObject::invokeMethod(window, "openBackupExcludesPage", Q_ARG(QVariant, bid));
    wait_until([&] { return child_item(window, "backupExcludesEditPage") != nullptr; }, 2000);
    excl_page = child_item(window, "backupExcludesEditPage");
    expert_sec = child_item(window, "excludeExpertSection");
    QObject* enable_act = child_object(window, "enableExpertModeAction");
    SMOKE_CHECK3("M2", 209, excl_page, expert_sec, enable_act, "failed to reopen BackupExcludesEditPage");
    trigger(enable_act);
    QObject* exp_dlg = child_object(window, "enableExpertModeDialog");
    wait_until([&] { return is_open(exp_dlg); }, 1000);
    QObject* confirm_exp = child_object(window, "confirmEnableExpertModeAction");
    SMOKE_CHECK3("M2", 210, exp_dlg, exp_dlg->property("visible").toBool(), confirm_exp, "enableExpertModeDialog did not open");
    // AC-M6-45-5 (a): the question names the definition of expert mode.
    SMOKE_CHECK("M2", 296, exp_dlg->property("subtitle").toString().contains(
        s.lang == QLatin1String("de")
            ? QStringLiteral("restic-Syntax, restic-Begriffe, IDs und Tags, Expertenoptionen")
            : QStringLiteral("restic syntax, restic terms, IDs and tags, expert options")),
        "enableExpertModeDialog does not name the definition of expert mode");
    trigger(confirm_exp);
    // Expert mode is on once the daemon has answered.
    wait_until([backend, expert_sec] { return backend->property("expert_mode").toBool() && expert_sec->isVisible(); }, 15000);
    SMOKE_CHECK2("M2", 211, backend->property("expert_mode").toBool(), expert_sec->isVisible(),
        "confirming Enable Expert Mode did not unlock excludeExpertSection");

    // AC-M2-03-1: Lint warning on `dir` + `!dir/inner` and quick-fix to `dir/*`.
    QQuickItem* excl_area = child_item(window, "excludesTextArea");
    SMOKE_CHECK("M2", 212, excl_area, "excludesTextArea missing");
    // AC-M6-36-5 (d): any text arrives unchanged through QTest: an umlaut, an emoji outside the
    // basic plane, a tab.
    SMOKE_CHECK("M2", 291,
        enter_text_field(window, excl_area, QStringLiteral("\u00fc \U0001F600\tx"), "excludes text"),
        "text with umlaut, emoji and tab not entered unchanged");
    excl_area->setProperty("text", QStringLiteral("*.tmp\ndir\n!dir/inner"));
    // The warnings arrive from the daemon.
    wait_until([&] {
        QQuickItem* shown = find_visual_item(window, QStringLiteral("excludeLintWarningMessage"));
        return shown && shown->isVisible();
    }, 10000);
    QQuickItem* lint_msg = find_visual_item(window, QStringLiteral("excludeLintWarningMessage"));
    QObject* apply_fix = child_object(window, "applyLintSuggestionAction");
    SMOKE_CHECK3("M2", 213, lint_msg, lint_msg->isVisible(), apply_fix,
        "lint warning message or quick-fix action not shown for dir + !dir/inner");
    SMOKE_CHECK("M2", 214, lint_msg->property("text").toString().contains(QStringLiteral("dir/*")),
        "lint warning text missing suggested fix dir/*");
    trigger(apply_fix);
    wait_until([&] { return excl_area->property("text").toString().contains(QStringLiteral("dir/*")); }, 2000);
    SMOKE_CHECK("M2", 215, excl_area->property("text").toString().contains(QStringLiteral("dir/*")),
        "applying quick-fix did not rewrite dir to dir/*");
    SMOKE_CHECK("M2", 216, wait_until([&] { return !lint_msg->isVisible(); }, 10000),
        "lint warning remained visible after applying quick-fix");

    // AC-M8-709-1 & AC-M8-709-3: Lint warning on missing '$' env prefix (`HOME/.cache`) and quick-fix.
    const bool is_de = s.lang == QLatin1String("de");
    const QString env_phrase = is_de ? QStringLiteral("das \u201e$\u201c fehlt") : QStringLiteral("missing a \u2018$\u2019 prefix");
    const QString env_btn = is_de ? QStringLiteral("\u201e$HOME/.cache\u201c verwenden") : QStringLiteral("Use \u2018$HOME/.cache\u2019");
    excl_area->setProperty("text", QStringLiteral("HOME/.cache"));
    wait_until([&] {
        QQuickItem* shown = find_visual_item(window, QStringLiteral("excludeLintWarningMessage"));
        return shown && shown->isVisible()
            && shown->property("text").toString().contains(env_phrase);
    }, 10000);
    SMOKE_CHECK("M2", 7090, lint_msg->isVisible()
        && lint_msg->property("text").toString().contains(env_phrase)
        && apply_fix->property("text").toString() == env_btn,
        "missing '$' env prefix warning or action text mismatch for HOME/.cache");
    trigger(apply_fix);
    wait_until([&] { return excl_area->property("text").toString() == QStringLiteral("$HOME/.cache"); }, 2000);
    SMOKE_CHECK("M2", 7091, excl_area->property("text").toString() == QStringLiteral("$HOME/.cache"),
        "applying quick-fix did not rewrite HOME/.cache to $HOME/.cache");
    SMOKE_CHECK("M2", 7092, wait_until([&] { return !lint_msg->isVisible(); }, 10000),
        "missing '$' warning remained visible after applying quick-fix");

    // AC-M8-709-2 & AC-M8-709-3: Lint warning on duplicate rule (`*.tmp\n*.tmp`) and quick-fix removal.
    const QString dup_phrase = is_de ? QStringLiteral("ist \u00fcberfl\u00fcssig") : QStringLiteral("is redundant");
    const QString dup_expected_btn = is_de ? QStringLiteral("Zeile entfernen") : QStringLiteral("Remove line");
    excl_area->setProperty("text", QStringLiteral("*.tmp\n*.tmp"));
    wait_until([&] {
        QQuickItem* shown = find_visual_item(window, QStringLiteral("excludeLintWarningMessage"));
        return shown && shown->isVisible()
            && shown->property("text").toString().contains(dup_phrase);
    }, 10000);
    SMOKE_CHECK("M2", 7093, lint_msg->isVisible()
        && lint_msg->property("text").toString().contains(dup_phrase)
        && apply_fix->property("text").toString() == dup_expected_btn,
        "duplicate rule warning or action text mismatch for *.tmp\\n*.tmp");
    trigger(apply_fix);
    wait_until([&] { return excl_area->property("text").toString() == QStringLiteral("*.tmp"); }, 2000);
    SMOKE_CHECK("M2", 7094, excl_area->property("text").toString() == QStringLiteral("*.tmp"),
        "applying quick-fix did not remove duplicate *.tmp line");
    SMOKE_CHECK("M2", 7095, wait_until([&] { return !lint_msg->isVisible(); }, 10000),
        "duplicate rule warning remained visible after applying quick-fix");

    // Restore the expected expert rules for the remaining save/draft assertions in this scene.
    excl_area->setProperty("text", QStringLiteral("*.tmp\ndir/*\n!dir/inner"));
    wait_until([&] { return !lint_msg->isVisible(); }, 10000);

    // Test Path evaluator
    QQuickItem* test_field = child_item(window, "testExcludePathField");
    QQuickItem* test_btn = child_item(window, "testExcludePathButton");
    SMOKE_CHECK2("M2", 217, test_field, test_btn, "testExcludePath controls missing");
    test_field->setProperty("text", QStringLiteral("dir/inner/file.txt"));
    QCoreApplication::processEvents();
    test_btn->forceActiveFocus(Qt::TabFocusReason);
    QCoreApplication::processEvents();
    send_key(window, Qt::Key_Return);
    // The result arrives from the daemon.
    wait_until([&] {
        QQuickItem* shown = child_item(window, "testPathResultBanner");
        return shown && shown->isVisible();
    }, 10000);
    QQuickItem* test_banner = child_item(window, "testPathResultBanner");
    SMOKE_CHECK_VISIBLE("M2", 219, test_banner, "testPathResultBanner not visible after Test Path");

    // Save valid changes first
    QObject* save_act = child_object(window, "saveExcludesAction");
    SMOKE_CHECK_ENABLED("M2", 220, save_act, "saveExcludesAction should be enabled");
    trigger(save_act);
    // The save is done once the daemon has answered.
    wait_until([excl_page] { return !excl_page->property("dirty").toBool(); }, 15000);
    SMOKE_CHECK("M2", 221, !excl_page->property("dirty").toBool(), "BackupExcludesEditPage still dirty after valid save");

    // AC-M2-02-6: Invalid D-Bus save preserves draft and shows error banner.
    excl_area->setProperty("text", QStringLiteral("*.tmp\ndraft-preserved\ndir/*\n!dir/inner"));
    QCoreApplication::processEvents();
    // Invalid input is refused before it reaches the daemon: no request (0) and the error at once.
    int invalid_request = -1;
    QMetaObject::invokeMethod(
        backend,
        "updateBackupExcludes",
        Qt::DirectConnection,
        Q_RETURN_ARG(int, invalid_request),
        Q_ARG(QString, bid),
        Q_ARG(QString, QStringLiteral("{invalid-json")),
        Q_ARG(QString, QString())
    );
    SMOKE_CHECK2("M2", 222, invalid_request == 0, !backend->property("last_action_error").toString().isEmpty(),
        "invalid updateBackupExcludes should fail with last_action_error");
    excl_page->setProperty("saveErrorText", backend->property("last_action_error"));
    wait_until([&] {
        QQuickItem* b = child_item(window, "excludeSaveErrorBanner");
        return b && b->isVisible();
    }, 1000);
    QQuickItem* err_banner = child_item(window, "excludeSaveErrorBanner");
    SMOKE_CHECK3("M2", 223, err_banner, err_banner->isVisible(), excl_area->property("text").toString().contains(QStringLiteral("draft-preserved")),
        "error banner missing or draft lost after validation error");
    excl_page->setProperty("saveErrorText", QString());
    wait_until([&] {
        QQuickItem* b = child_item(window, "excludeSaveErrorBanner");
        return !b || !b->isVisible();
    }, 1000);

    smoke_finish("M2", warnings.get(), window, out_path);
}

// m2-dry-run-preview
void scene_dry_run_preview(const Scene& s) {
    QQuickWindow* window = s.window;
    const auto& warnings = s.warnings;
    const QString& out_path = s.out_path;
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
    // The total size and file counts go through the shared locale-aware formatting.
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
    smoke_finish("M2", warnings.get(), window, out_path);
}

// m2-retention-editor-preview-confirm
void scene_retention_editor_preview_confirm(const Scene& s) {
    QQuickWindow* window = s.window;
    const auto& warnings = s.warnings;
    const QString& out_path = s.out_path;
    const QString bid = backup_id_at(window, 0);
    SMOKE_CHECK("M2", 240, !bid.isEmpty(), "no backup found");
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

    // Set keep_last = 1 (from standard policy across 3 snapshots -> removes 2).
    ret_page->setProperty("keepLastOn", true);
    ret_page->setProperty("keepLastNum", 1);
    ret_page->setProperty("keepLastAll", false);
    // keep_daily = 1 keeps the same (newest) snapshot a second time, for a second reason.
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
    // AC-M2-06-2: (a) the summary counts kept and removed snapshots, (b) a kept snapshot names
    // its reason in the GUI language, (c) each snapshot shows its local date and time.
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
    // The title of the current page stays inside the window: it elides where the bar is too narrow.
    QQuickItem* current_crumb = find_visual_item(window, QStringLiteral("breadcrumbCurrentLabel"));
    SMOKE_CHECK_VISIBLE("M2", 257, current_crumb, "current breadcrumb missing");
    const qreal crumb_right = current_crumb->mapToScene(QPointF(current_crumb->width(), 0)).x();
    SMOKE_CHECK("M2", 12048, crumb_right <= window->width() + 0.5,
        QStringLiteral("current breadcrumb ends at %1, outside the window").arg(crumb_right));
    // It elides only where the bar is too narrow: in the wide layout it shows in full.
    SMOKE_CHECK("M2", 12049, current_crumb->property("truncated").toBool() == (window->width() < 600),
        QStringLiteral("current breadcrumb '%1' elided %2 in a window %3 px wide")
            .arg(current_crumb->property("text").toString())
            .arg(current_crumb->property("truncated").toBool())
            .arg(window->width()));
    SMOKE_CHECK("M2", 12050, save_screenshot(window, out_path), "could not save the screenshot");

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
    QString command_shot = out_path;
    command_shot.replace(QStringLiteral(".png"), QStringLiteral("-command.png"));
    SMOKE_CHECK("M2", 12909, save_screenshot(window, command_shot), "could not save the command dialog screenshot");
    if (cmd_dialog) {
        QMetaObject::invokeMethod(cmd_dialog, "close");
    }

    // Go back to BackupRetentionPage and save -> must show confirmation dialog (AC-M2-06-3).
    press_until(window, Qt::Key_Escape, [&] { return !child_item(window, "backupPreviewPage"); }, 1000);
    QObject* save_act = child_object(window, "saveRetentionAction");
    SMOKE_CHECK("M2", 248, save_act, "saveRetentionAction missing");
    trigger(save_act);
    QObject* confirm_dlg = child_object(window, "confirmRetentionRemoveDialog");
    wait_until([&] { return confirm_dlg && confirm_dlg->property("visible").toBool(); }, 6000);
    QObject* confirm_act = child_object(window, "confirmRetentionSaveAction");
    SMOKE_CHECK4("M2", 249, confirm_dlg, confirm_dlg->property("visible").toBool(), confirm_act, ret_page->property("pendingRemoveCount").toInt() == 2,
        "confirmRetentionRemoveDialog did not open with pendingRemoveCount=2");
    // AC-M2-06-3: the dialog lists each snapshot to remove with its local date and time.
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
    // The save is done once the daemon has answered and the confirmation dialog has closed.
    wait_until([ret_page, confirm_dlg] {
        return !ret_page->property("dirty").toBool() && is_closed(confirm_dlg);
    }, 15000);
    SMOKE_CHECK("M2", 250, !ret_page->property("dirty").toBool(), "retention rules still dirty after confirming save");

    // AC-M2-06-5: Saving policy that removes 0 snapshots saves immediately without confirmation dialog.
    ret_page->setProperty("keepLastNum", 5);
    QMetaObject::invokeMethod(ret_page, "onFieldEdited");
    wait_until([&] { return ret_page->property("dirty").toBool(); }, 1000);
    trigger(save_act);
    wait_until([&] { return !ret_page->property("saveBusy").toBool() && !ret_page->property("dirty").toBool(); }, 6000);
    SMOKE_CHECK_CLOSED("M2", 251, confirm_dlg, "confirmRetentionRemoveDialog must NOT open when 0 snapshots would be removed");
    SMOKE_CHECK("M2", 252, !ret_page->property("dirty").toBool(), "keep_last=5 did not save immediately");

    smoke_finish("M2", warnings.get());
}

// m2-keyboard-nav
void scene_keyboard_nav(const Scene& s) {
    QQuickWindow* window = s.window;
    const auto& warnings = s.warnings;
    const QString& out_path = s.out_path;
    const QString bid = backup_id_at(window, 0);
    SMOKE_CHECK("M2", 260, !bid.isEmpty(), "no backup found");
    QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, bid));
    QMetaObject::invokeMethod(window, "openBackupExcludesPage", Q_ARG(QVariant, bid));
    wait_until([&] { return child_item(window, "backupExcludesEditPage") != nullptr; }, 2000);

    const QStringList excl_objs = {
        QStringLiteral("addExcludeFolderButton"),
        QStringLiteral("excludeCachesCheckbox"),
        QStringLiteral("excludeTrashCheckbox"),
        QStringLiteral("excludeLargerThanCheckbox"),
        QStringLiteral("excludesTextArea"),
        QStringLiteral("ignoreCaseCheckbox"),
        QStringLiteral("excludeIfPresentField"),
        QStringLiteral("testExcludePathField"),
        QStringLiteral("testExcludePathButton"),
    };
    for (const QString& obj : excl_objs) {
        SMOKE_CHECK("M2", 261, tab_until_object(window, obj, 30), QStringLiteral("Tab did not reach %1").arg(obj));
    }
    // Tab from excludesTextArea must escape without inserting '\t'
    QQuickItem* excl_area = tab_to(window, "excludesTextArea", 30);
    const QString before_txt = excl_area ? excl_area->property("text").toString() : QString();
    press_tab(window);
    SMOKE_CHECK3("M2", 262, excl_area, window->activeFocusItem() != excl_area, excl_area->property("text").toString() == before_txt,
        "Tab trapped or inserted character inside excludesTextArea");
    // Leave excludes page clean and open Retention page
    press_until(window, Qt::Key_Escape, [&] { return !child_item(window, "backupExcludesEditPage"); }, 1000);

    QMetaObject::invokeMethod(window, "openBackupRetentionPage", Q_ARG(QVariant, bid));
    wait_until([&] { return child_item(window, "backupRetentionPage") != nullptr; }, 2000);
    const QStringList ret_objs = {
        QStringLiteral("retentionPresetCombo"),
        QStringLiteral("keepLastCheck"),
        QStringLiteral("keepDailyCheck"),
        QStringLiteral("keepDailySpin"),
        QStringLiteral("keepDailyUnlimitedCheck"),
        QStringLiteral("withinAllCheck"),
        QStringLiteral("withinDailyCheck"),
    };
    // A full round of the page: the table, the timeline (chart and «Show as List…») and the
    // actions.
    for (const QString& obj : ret_objs) {
        SMOKE_CHECK("M2", 263, tab_until_object(window, obj, 50), QStringLiteral("Retention Tab did not reach %1").arg(obj));
    }
    // Toggle withinDailyCheck on with Return so withinDailySpin + withinDailyUnitCombo become keyboard focusable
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
    smoke_finish("M2", warnings.get(), window, out_path);
}

// m2-exit3-unreadable-and-add-exclude
void scene_exit3_unreadable_and_add_exclude(const Scene& s) {
    QQuickWindow* window = s.window;
    const auto& warnings = s.warnings;
    const QString& out_path = s.out_path;
    QAbstractItemModel* rm = model_named(window, "runsModel");
    SMOKE_CHECK2("M2", 270, rm, rm->rowCount() >= 1, "no run found in runsModel");
    const QString rid = rm->data(rm->index(0, 0), 0).toString();
    QMetaObject::invokeMethod(window, "switchTab", Q_ARG(QVariant, 3));
    QMetaObject::invokeMethod(window, "openRunDetailById", Q_ARG(QVariant, rid));
    // The run's detail arrives from the daemon after the page opened.
    wait_until([&] {
        QQuickItem* shown = find_visual_item(window, QStringLiteral("runDetailErrorMessage"));
        return shown && shown->isVisible();
    }, 10000);

    // A run that ended with a warning (exit 3) shows its cause as a warning, not as an error
    // (Kirigami.MessageType.Warning is 2).
    QQuickItem* cause = find_visual_item(window, QStringLiteral("runDetailErrorMessage"));
    SMOKE_CHECK_VISIBLE("M2", 275, cause, "cause of the run missing on the Exit 3 RunDetailPage");
    SMOKE_CHECK("M2", 12052, cause->property("type").toInt() == 2, "cause of a run with a warning must be shown as a warning");
    // AC-M6-45-1: the cause says what the snapshot lacks, never «Snapshot incomplete».
    const QString cause_text = cause->property("text").toString();
    const bool de_run = s.lang == QLatin1String("de");
    SMOKE_CHECK("M2", 13091, cause_text.contains(de_run ? QStringLiteral("nicht lesen durfte") : QStringLiteral("could not read")), "cause of the run must say which files Kestic could not read");
    SMOKE_CHECK("M2", 13092, !cause_text.contains(de_run ? QStringLiteral("unvollständig") : QStringLiteral("incomplete")), "cause of the run must not say the snapshot is incomplete");

    QQuickItem* add_btn = find_visual_item(window, QStringLiteral("addUnreadableExcludeButton"));
    SMOKE_CHECK_VISIBLE("M2", 271, add_btn, "addUnreadableExcludeButton missing or not visible on Exit 3 RunDetailPage");
    SMOKE_CHECK("M2", 272, click_ui_item(window, add_btn, "Add to Exclude Rules"), "failed to click addUnreadableExcludeButton");
    QObject* dlg = child_object(window, "addExcludePromptDialog");
    // The dialog opens once the daemon has said how the rule reads.
    wait_until([&] { return dlg && dlg->property("visible").toBool(); }, 10000);
    QObject* confirm_act = child_object(window, "confirmAddExcludeAction");
    SMOKE_CHECK3("M2", 273, dlg, dlg->property("visible").toBool(), confirm_act, "addExcludePromptDialog did not open");
    SMOKE_CHECK("M2", 12053, save_screenshot(window, out_path), "could not save the screenshot");
    trigger(confirm_act);
    // The dialog closes once the daemon has saved the rule.
    wait_until([&] { return is_closed(dlg); }, 10000);
    SMOKE_CHECK_CLOSED("M2", 274, dlg, "addExcludePromptDialog did not close after confirmAddExcludeAction");

    // AC-M4-01-7 (d): the unreadable files are one list and one Tab stop; neither a row nor its
    // button is a Tab stop, and Enter on a row asks to add its file like the button.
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
    smoke_finish("M2", warnings.get());
}

// m2-drive-unmounted-nested-and-full-config
void scene_drive_unmounted_nested_and_full_config(const Scene& s) {
    QQuickWindow* window = s.window;
    QObject* backend = s.backend;
    const auto& warnings = s.warnings;
    const QString& out_path = s.out_path;
    const QString& lang = s.lang;
    const QString drive_bid = backup_id_at(window, 0);
    const QString nested_bid = backup_id_at(window, 1);
    SMOKE_CHECK2("M2", 280, !drive_bid.isEmpty(), !nested_bid.isEmpty(), "expected at least 2 backups for drive + nested smoke");

    // A page that goes away while QML still builds part of it asynchronously leaves that
    // creation unfinished, and the engine warns about it when it is destroyed. So every step
    // below that opens, replaces or closes a page first finishes those creations.

    // AC-M2-09-1: Unmounted drive backup disables Back Up Now & displays reason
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
    const QString expected_reason = (lang == QLatin1String("de"))
        ? QStringLiteral("Laufwerk nicht eingehängt")
        : QStringLiteral("drive not mounted");
    SMOKE_CHECK("M2", 283, reason_txt.contains(expected_reason), QStringLiteral("unexpected unmounted drive reason '%1'").arg(reason_txt));

    // D-Bus errors are shown by their error name in the GUI language, whatever language the
    // daemon runs in: removing an unknown backup fails with `NotFound`.
    {
        backend->setProperty("last_action_error", QString());
        int request = 0;
        QMetaObject::invokeMethod(
            backend,
            "removeBackup",
            Qt::DirectConnection,
            Q_RETURN_ARG(int, request),
            Q_ARG(QString, QStringLiteral("aaaaaaaa"))
        );
        // The refusal arrives once the daemon has answered.
        wait_until([backend] { return !backend->property("last_action_error").toString().isEmpty(); }, 15000);
        const bool removed = backend->property("last_action_error").toString().isEmpty();
        const QString not_found_text = backend->property("last_action_error").toString();
        const QString expected_not_found = (lang == QLatin1String("de"))
            ? QStringLiteral("Der Eintrag existiert nicht mehr.")
            : QStringLiteral("The item no longer exists.");
        SMOKE_CHECK2("M2", 289, request > 0, !removed, "removing an unknown backup must fail");
        SMOKE_CHECK("M2", 12054, not_found_text == expected_not_found, QStringLiteral("unexpected NotFound error text '%1'").arg(not_found_text));
    }

    // AC-M2-10-1: Nested source warning visible on BackupDetailPage and BackupSourceEditPage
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
    // The nested-source check arrives from the daemon.
    wait_until([&] {
        QQuickItem* shown = find_visual_item(window, QStringLiteral("sourceNestedWarningBanner"));
        return shown && shown->isVisible();
    }, 10000);
    QQuickItem* src_nested_banner = find_visual_item(window, QStringLiteral("sourceNestedWarningBanner"));
    SMOKE_CHECK_VISIBLE("M2", 285, src_nested_banner, "sourceNestedWarningBanner not visible on BackupSourceEditPage");

    // AC-M2-11-1 & AC-M2-11-2: Full Configuration page shows all details and NO plaintext secrets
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
    // Verify no plaintext password appears in any visible child label on Full Config page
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
    smoke_finish("M2", warnings.get(), window, out_path);
}

void scene_exclude_picker(const Scene& s) {
    QQuickWindow* window = s.window;
    const auto& warnings = s.warnings;
    const QString& out_path = s.out_path;
    const QString bid = backup_id_at(window, 0);
    SMOKE_CHECK("M2", 54920, !bid.isEmpty(), "no backup found in backupsModel");
    QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, bid));
    wait_until([&] { return child_item(window, "editExcludesRow") != nullptr; }, 2000);
    wait_until([&] { return !pages_moving(window); }, 2000);
    QQuickItem* excl_row = child_item(window, "editExcludesRow");
    QMetaObject::invokeMethod(window, "focusItemInPageStack", Q_ARG(QVariant, QVariant::fromValue<QObject*>(excl_row)));
    wait_until([&] { return window->activeFocusItem() == excl_row; }, 500);
    press_until(window, Qt::Key_Return, [&] { return child_item(window, "backupExcludesEditPage") != nullptr; }, 1000);

    QQuickItem* excl_page = child_item(window, "backupExcludesEditPage");
    QQuickItem* add_btn = child_item(window, "addExcludeFolderButton");
    QQuickWindow* picker_win = qobject_cast<QQuickWindow*>(child_object(window, "excludeFolderPickerDialog"));
    QObject* picker_dlg = picker_win;
    SMOKE_CHECK("M2", 54921, excl_page && add_btn && picker_win,
        "BackupExcludesEditPage controls missing for exclude picker check");
    wait_until([&] { return window->activeFocusItem() == add_btn; }, 1000);

    wait_until([&] { return excl_page->property("folders").toStringList().size() == 1; }, 2000);
    const QStringList initial_folders = excl_page->property("folders").toStringList();
    send_key(window, Qt::Key_Space);
    wait_until([&] { return picker_win->isVisible() && !picker_dlg->property("loading").toBool(); }, 3000);
    SMOKE_CHECK("M2", 54922, picker_win->isVisible(),
        "excludeFolderPickerDialog did not open");
    picker_win->requestActivate();
    wait_until([&] { return picker_win->isActive(); }, 1000);

    QQuickItem* folder_list = child_item(picker_win, "excludePickerFolderList");
    SMOKE_CHECK("M2", 54923, folder_list && folder_list->property("count").toInt() == 4,
        "AC-M8-549-1(b): 1-level listing must show 4 non-hidden dirs (alpha, already_excluded, beta, locked) and skip files/symlinks");
    wait_until([&] { return lookup<QQuickItem>(picker_win, "excludePickerCheck_1") != nullptr; }, 1000);
    QQuickItem* already_chk = lookup<QQuickItem>(picker_win, "excludePickerCheck_1");
    QQuickItem* already_status = lookup<QQuickItem>(picker_win, "excludePickerStatus_1");
    const QString expected_already = s.lang == QLatin1String("de")
        ? QStringLiteral("Bereits ausgeschlossen")
        : QStringLiteral("Already excluded");
    SMOKE_CHECK("M2", 54924,
        already_chk && !already_chk->property("enabled").toBool()
            && already_status && already_status->property("text").toString() == expected_already,
        "AC-M8-549-3(a): already-excluded folder checkbox must be disabled with hint text");

    // Keyboard: Tab to folderList, Down to already_excluded (index 1), Return to enter, verify ParentExcluded
    tab_to(picker_win, [&] {
        return picker_win->activeFocusItem()
            && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    SMOKE_CHECK("M2", 54933,
        picker_win->activeFocusItem() && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0"),
        "AC-M8-549-4: Tab must reach excludePickerFolderList first row");
    send_key(picker_win, Qt::Key_Down);
    wait_until([&] { return folder_list->property("currentIndex").toInt() == 1; }, 1000);
    send_key(picker_win, Qt::Key_Return);
    wait_until([&] {
        return !picker_dlg->property("loading").toBool()
            && picker_dlg->property("currentDir").toString().endsWith(QLatin1String("/already_excluded"));
    }, 2000);
    wait_until([&] { return lookup<QQuickItem>(picker_win, "excludePickerCheck_0") != nullptr; }, 1000);
    QQuickItem* parent_chk = lookup<QQuickItem>(picker_win, "excludePickerCheck_0");
    QQuickItem* parent_status = lookup<QQuickItem>(picker_win, "excludePickerStatus_0");
    const QString expected_parent = s.lang == QLatin1String("de")
        ? QStringLiteral("\u00dcbergeordneter Ordner ausgeschlossen")
        : QStringLiteral("Parent excluded");
    SMOKE_CHECK("M2", 54934,
        parent_chk && !parent_chk->property("enabled").toBool()
            && parent_status && parent_status->property("text").toString() == expected_parent,
        "AC-M8-549-3(a): parent-excluded child checkbox must be disabled with hint text");
    send_key(picker_win, Qt::Key_Up, Qt::AltModifier);
    wait_until([&] {
        return !picker_dlg->property("loading").toBool()
            && picker_dlg->property("currentDir").toString() == picker_dlg->property("rootDir").toString();
    }, 2000);

    // Navigate via Down into unreadable locked dir (index 3), verify calm error banner, Alt+Up back up
    tab_to(picker_win, [&] {
        return picker_win->activeFocusItem()
            && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    for (int i = 0; i < 3; ++i) {
        send_key(picker_win, Qt::Key_Down);
    }
    wait_until([&] { return folder_list->property("currentIndex").toInt() == 3; }, 1000);
    SMOKE_CHECK("M2", 54935, lookup<QQuickItem>(picker_win, "excludePickerRow_3") != nullptr, "locked row missing");
    send_key(picker_win, Qt::Key_Return);
    wait_until([&] {
        QQuickItem* banner = lookup<QQuickItem>(picker_win, "excludePickerErrorBanner");
        return !picker_dlg->property("loading").toBool() && banner && banner->isVisible();
    }, 2000);
    QQuickItem* err_banner = lookup<QQuickItem>(picker_win, "excludePickerErrorBanner");
    SMOKE_CHECK("M2", 54936, err_banner && err_banner->isVisible() && !err_banner->property("plainText").toString().isEmpty(),
        "AC-M8-549-1(c): unreadable directory must show excludePickerErrorBanner");
    send_key(picker_win, Qt::Key_Up, Qt::AltModifier);
    wait_until([&] {
        return !picker_dlg->property("loading").toBool()
            && picker_dlg->property("currentDir").toString() == picker_dlg->property("rootDir").toString();
    }, 2000);

    // Toggle hidden folders via mouse click, then Ctrl+H (verifies QML binding stays intact)
    QQuickItem* show_hidden_chk = lookup<QQuickItem>(picker_win, "excludePickerShowHiddenCheck");
    SMOKE_CHECK("M2", 54944, show_hidden_chk != nullptr, "excludePickerShowHiddenCheck missing");
    SMOKE_CLICK("M2", 54970, picker_win, show_hidden_chk, "click Show hidden folders");
    wait_until([&] { return folder_list->property("count").toInt() == 5; }, 1000);
    SMOKE_CHECK("M2", 54925, folder_list->property("count").toInt() == 5 && show_hidden_chk->property("checked").toBool(),
        "AC-M8-549-4: clicking Show hidden folders must show .hidden_dir");
    send_key(picker_win, Qt::Key_H, Qt::ControlModifier);
    wait_until([&] { return folder_list->property("count").toInt() == 4; }, 1000);
    SMOKE_CHECK("M2", 54945,
        folder_list->property("count").toInt() == 4 && !show_hidden_chk->property("checked").toBool(),
        "AC-M8-549-4: Ctrl+H after mouse toggle must uncheck excludePickerShowHiddenCheck");

    // Keyboard: Tab to alpha (index 0), enter, check R&D <b>x</b> breadcrumb, activate crumb_0 via Space
    tab_to(picker_win, [&] {
        return picker_win->activeFocusItem()
            && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    SMOKE_CHECK("M2", 54926, lookup<QQuickItem>(picker_win, "excludePickerRow_0") != nullptr, "alpha row missing");
    send_key(picker_win, Qt::Key_Return);
    wait_until([&] {
        return !picker_dlg->property("loading").toBool()
            && picker_dlg->property("currentDir").toString().endsWith(QLatin1String("/alpha"));
    }, 2000);
    tab_to(picker_win, [&] {
        return picker_win->activeFocusItem()
            && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    SMOKE_CHECK("M2", 54937, lookup<QQuickItem>(picker_win, "excludePickerRow_0") != nullptr, "R&D row missing");
    send_key(picker_win, Qt::Key_Return);
    wait_until([&] {
        return !picker_dlg->property("loading").toBool()
            && picker_dlg->property("currentDir").toString().endsWith(QLatin1String("/R&D <b>x</b>"));
    }, 2000);
    QQuickItem* rnd_crumb = lookup<QQuickItem>(picker_win, "excludePickerCrumb_2");
    SMOKE_CHECK("M2", 54938, rnd_crumb != nullptr, "R&D breadcrumb missing");
    // Activate root breadcrumb via keyboard and verify focus stays inside dialog
    tab_to(picker_win, [&] {
        return picker_win->activeFocusItem()
            && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerCrumb_0");
    });
    send_key(picker_win, Qt::Key_Space);
    const bool crumb_ok = wait_until([&] {
        return !picker_dlg->property("loading").toBool()
            && picker_dlg->property("currentDir").toString() == picker_dlg->property("rootDir").toString();
    }, 2000);
    SMOKE_CHECK("M2", 54942,
        crumb_ok && picker_win->activeFocusItem() && picker_win->activeFocusItem()->isEnabled()
            && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerFilterField"),
        "AC-M8-549-4: activating breadcrumb must move focus to excludePickerFilterField");

    // Re-enter alpha, Space-select sub_a, test Clear Selection via keyboard, then re-select sub_a
    tab_to(picker_win, [&] {
        return picker_win->activeFocusItem()
            && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    send_key(picker_win, Qt::Key_Return);
    wait_until([&] {
        return !picker_dlg->property("loading").toBool()
            && picker_dlg->property("currentDir").toString().endsWith(QLatin1String("/alpha"));
    }, 2000);
    tab_to(picker_win, [&] {
        return picker_win->activeFocusItem()
            && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    send_key(picker_win, Qt::Key_Down);
    wait_until([&] { return folder_list->property("currentIndex").toInt() == 1; }, 1000);
    SMOKE_CHECK("M2", 54927, lookup<QQuickItem>(picker_win, "excludePickerRow_1") != nullptr, "sub_a row missing");
    send_key(picker_win, Qt::Key_Space);
    wait_until([&] { return picker_dlg->property("selectedCount").toInt() == 1; }, 1000);
    SMOKE_CHECK("M2", 54939,
        picker_dlg->property("selectedCount").toInt() == 1
            && picker_dlg->property("currentDir").toString().endsWith(QLatin1String("/alpha")),
        "AC-M8-549-4: Space on focused folder row must toggle selection without navigating");

    // Click checkbox of sub_a, then Tab to Clear Selection, activate with Space, verify check cleared and focus kept
    QQuickItem* sub_a_chk = lookup<QQuickItem>(picker_win, "excludePickerCheck_1");
    SMOKE_CHECK("M2", 54946, sub_a_chk != nullptr, "sub_a checkbox missing");
    SMOKE_CLICK("M2", 54947, picker_win, sub_a_chk, "click sub_a checkbox");
    const bool unchecked_ok = wait_until([&] {
        return picker_dlg->property("selectedCount").toInt() == 0 && !sub_a_chk->property("checked").toBool();
    }, 1000);
    SMOKE_CHECK("M2", 54948, unchecked_ok,
        "AC-M8-549-4: clicking checked sub_a checkbox must uncheck and decrement selectedCount");
    SMOKE_CLICK("M2", 54949, picker_win, sub_a_chk, "re-click sub_a checkbox");
    const bool rechecked_ok = wait_until([&] {
        return picker_dlg->property("selectedCount").toInt() == 1 && sub_a_chk->property("checked").toBool();
    }, 1000);
    SMOKE_CHECK("M2", 54950, rechecked_ok,
        "AC-M8-549-4: re-clicking sub_a checkbox must re-check and increment selectedCount");
    tab_to(picker_win, [&] {
        return picker_win->activeFocusItem()
            && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerClearButton");
    });
    send_key(picker_win, Qt::Key_Space);
    const bool cleared_ok = wait_until([&] { return picker_dlg->property("selectedCount").toInt() == 0; }, 1000);
    QQuickItem* sub_a_chk_after = lookup<QQuickItem>(picker_win, "excludePickerCheck_1");
    SMOKE_CHECK("M2", 54943,
        cleared_ok && sub_a_chk_after && !sub_a_chk_after->property("checked").toBool()
            && picker_win->activeFocusItem() && picker_win->activeFocusItem()->isEnabled()
            && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_1"),
        "AC-M8-549-4: Clear Selection after mouse check must uncheck box and keep focus on enabled row");

    // Re-select sub_a via keyboard, then verify parent/child pruning in both directions
    tab_to(picker_win, [&] {
        return picker_win->activeFocusItem()
            && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_1");
    });
    send_key(picker_win, Qt::Key_Space);
    wait_until([&] { return picker_dlg->property("selectedCount").toInt() == 1; }, 1000);

    // Inner first, then outer: navigate up to root, verify alpha shows PartiallyChecked, then select alpha
    send_key(picker_win, Qt::Key_Up, Qt::AltModifier);
    wait_until([&] {
        return !picker_dlg->property("loading").toBool()
            && picker_dlg->property("currentDir").toString() == picker_dlg->property("rootDir").toString();
    }, 2000);
    wait_until([&] { return lookup<QQuickItem>(picker_win, "excludePickerCheck_0") != nullptr; }, 1000);
    QQuickItem* alpha_partial_chk = lookup<QQuickItem>(picker_win, "excludePickerCheck_0");
    SMOKE_CHECK("M2", 61001,
        alpha_partial_chk && alpha_partial_chk->property("checkState").toInt() == Qt::PartiallyChecked,
        "Issue #610(2a): parent alpha with pending child sub_a must show Qt::PartiallyChecked");
    tab_to(picker_win, [&] {
        return picker_win->activeFocusItem()
            && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    send_key(picker_win, Qt::Key_Space);
    const bool pruned_ok = wait_until([&] {
        return picker_dlg->property("selectedCount").toInt() == 1
            && picker_dlg->property("selectedList").toStringList().size() == 1
            && picker_dlg->property("selectedList").toStringList().constFirst().endsWith(QLatin1String("/alpha"))
            && alpha_partial_chk->property("checkState").toInt() == Qt::Checked;
    }, 1000);
    SMOKE_CHECK("M2", 54973, pruned_ok,
        "AC-M8-549-3(b): selecting parent alpha must prune already-pending child sub_a");

    // Outer first, then inner: enter alpha while alpha is pending, verify sub_a is disabled as ParentExcluded
    send_key(picker_win, Qt::Key_Return);
    wait_until([&] {
        return !picker_dlg->property("loading").toBool()
            && picker_dlg->property("currentDir").toString().endsWith(QLatin1String("/alpha"));
    }, 2000);
    wait_until([&] { return lookup<QQuickItem>(picker_win, "excludePickerCheck_1") != nullptr; }, 1000);
    QQuickItem* pending_parent_chk = lookup<QQuickItem>(picker_win, "excludePickerCheck_1");
    QQuickItem* pending_parent_status = lookup<QQuickItem>(picker_win, "excludePickerStatus_1");
    SMOKE_CHECK("M2", 54974,
        pending_parent_chk && !pending_parent_chk->property("enabled").toBool()
            && pending_parent_status && pending_parent_status->property("text").toString() == expected_parent,
        "AC-M8-549-3(a): child of pending parent selection must be disabled with Parent excluded hint");

    // Clear Selection while inside alpha must re-enable sub_a immediately via cache re-classification
    tab_to(picker_win, [&] {
        return picker_win->activeFocusItem()
            && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerClearButton");
    });
    send_key(picker_win, Qt::Key_Return);
    const bool reenabled_ok = wait_until([&] {
        QQuickItem* chk = lookup<QQuickItem>(picker_win, "excludePickerCheck_1");
        return !picker_dlg->property("loading").toBool()
            && picker_dlg->property("selectedCount").toInt() == 0
            && chk && chk->property("enabled").toBool();
    }, 2000);
    SMOKE_CHECK("M2", 54976, reenabled_ok,
        "AC-M8-549-3: Clear Selection while viewing pending parent folder must re-enable children");

    // Select sub_a for cross-folder confirmation (already inside alpha)
    tab_to(picker_win, [&] {
        return picker_win->activeFocusItem()
            && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    send_key(picker_win, Qt::Key_Down);
    wait_until([&] { return folder_list->property("currentIndex").toInt() == 1; }, 1000);
    send_key(picker_win, Qt::Key_Space);
    wait_until([&] { return picker_dlg->property("selectedCount").toInt() == 1; }, 1000);

    send_key(picker_win, Qt::Key_Up, Qt::AltModifier);
    wait_until([&] {
        return !picker_dlg->property("loading").toBool()
            && picker_dlg->property("currentDir").toString() == picker_dlg->property("rootDir").toString();
    }, 2000);
    send_key(picker_win, Qt::Key_Backspace);
    QCoreApplication::processEvents();
    SMOKE_CHECK("M2", 54928,
        picker_dlg->property("currentDir").toString() == picker_dlg->property("rootDir").toString(),
        "AC-M8-549-1(a): Backspace at scoped sourcePath root must stay at root");

    // Keyboard: Tab to folderList, Down x2 to beta (index 2), Return, Space-select sub_b
    tab_to(picker_win, [&] {
        return picker_win->activeFocusItem()
            && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    send_key(picker_win, Qt::Key_Down);
    send_key(picker_win, Qt::Key_Down);
    wait_until([&] { return folder_list->property("currentIndex").toInt() == 2; }, 1000);
    SMOKE_CHECK("M2", 54929, lookup<QQuickItem>(picker_win, "excludePickerRow_2") != nullptr, "beta row missing");
    send_key(picker_win, Qt::Key_Return);
    wait_until([&] {
        return !picker_dlg->property("loading").toBool()
            && picker_dlg->property("currentDir").toString().endsWith(QLatin1String("/beta"));
    }, 2000);
    tab_to(picker_win, [&] {
        return picker_win->activeFocusItem()
            && picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    SMOKE_CHECK("M2", 54930, lookup<QQuickItem>(picker_win, "excludePickerRow_0") != nullptr, "sub_b row missing");
    send_key(picker_win, Qt::Key_Space);
    wait_until([&] { return picker_dlg->property("selectedCount").toInt() == 2; }, 1000);

    if (!out_path.isEmpty()) {
        QCoreApplication::processEvents();
        SMOKE_CHECK("M2", 54971, save_screenshot(picker_win, out_path), "save exclude picker screenshot");
    }

    // Mandatory resize test: enlarge ExcludeFolderPickerDialog window and verify folderList grows proportionally
    const qreal initial_list_w = folder_list->width();
    const qreal initial_list_h = folder_list->height();
    picker_win->resize(picker_win->width() + 300, picker_win->height() + 250);
    const bool resized_ok = wait_until([&] {
        return folder_list->width() >= initial_list_w + 250.0
            && folder_list->height() >= initial_list_h + 200.0;
    }, 2000);
    SMOKE_CHECK("M2", 54972, resized_ok,
        "AC-M8-549-4: folder list must grow proportionally when ExcludeFolderPickerDialog is resized");
    if (!out_path.isEmpty()) {
        QString resized_path = out_path;
        resized_path.replace(QLatin1String(".png"), QLatin1String("-resized.png"));
        QCoreApplication::processEvents();
        SMOKE_CHECK("M2", 54975, save_screenshot(picker_win, resized_path), "save resized exclude picker screenshot");
    }

    // Tab to footer Exclude button and confirm via keyboard Return
    QQuickItem* confirm_btn = child_item(picker_win, "excludePickerConfirmAction");
    SMOKE_CHECK("M2", 54931, confirm_btn && confirm_btn->isEnabled(),
        "excludePickerConfirmAction must be enabled with 2 selected folders");
    tab_to(picker_win, [&] {
        return picker_win->activeFocusItem() == confirm_btn;
    });
    send_key(picker_win, Qt::Key_Return);
    wait_until([&] { return !picker_win->isVisible(); }, 2000);
    wait_until([&] { return excl_page->property("folders").toStringList().size() == initial_folders.size() + 2; }, 2000);
    const QStringList after_select = excl_page->property("folders").toStringList();
    SMOKE_CHECK("M2", 54932,
        after_select.size() == initial_folders.size() + 2,
        "AC-M8-549-4(b): confirming ExcludeFolderPickerDialog must add both cross-folder selections");
    wait_until([&] { return window->activeFocusItem() == add_btn; }, 1000);
    SMOKE_CHECK("M2", 54940, window->activeFocusItem() == add_btn,
        "AC-M8-549-4(c): confirming ExcludeFolderPickerDialog must restore focus to addExcludeFolderButton");

    // Reopen with Space: verify saved subfolders mark alpha/beta PartiallyChecked, then select & confirm alpha to prune alpha/sub_a
    send_key(window, Qt::Key_Space);
    wait_until([&] { return picker_win->isVisible() && !picker_dlg->property("loading").toBool(); }, 2000);
    picker_win->requestActivate();
    wait_until([&] { return picker_win->isActive(); }, 1000);
    wait_until([&] { return lookup<QQuickItem>(picker_win, "excludePickerCheck_0") != nullptr; }, 1000);
    QQuickItem* saved_alpha_row = lookup<QQuickItem>(picker_win, "excludePickerRow_0");
    QQuickItem* saved_alpha_chk = lookup<QQuickItem>(picker_win, "excludePickerCheck_0");
    QQuickItem* saved_beta_chk = lookup<QQuickItem>(picker_win, "excludePickerCheck_2");
    const QString expected_partial = s.lang == QLatin1String("de")
        ? QStringLiteral("Enthält ausgeschlossene Unterordner")
        : QStringLiteral("Contains excluded subfolders");
    SMOKE_CHECK("M2", 61002,
        saved_alpha_chk && saved_alpha_chk->property("checkState").toInt() == Qt::PartiallyChecked
            && saved_beta_chk && saved_beta_chk->property("checkState").toInt() == Qt::PartiallyChecked,
        "Issue #610(2a): parents with saved excluded subfolders must show Qt::PartiallyChecked");
    if (!QAccessible::isActive()) {
        QAccessible::setActive(true);
    }
    auto* row_iface = saved_alpha_row ? QAccessible::queryAccessibleInterface(saved_alpha_row) : nullptr;
    auto* chk_iface = saved_alpha_chk ? QAccessible::queryAccessibleInterface(saved_alpha_chk) : nullptr;
    const QString row_desc = row_iface ? row_iface->text(QAccessible::Description) : QString();
    const QString chk_desc = chk_iface ? chk_iface->text(QAccessible::Description) : QString();
    SMOKE_CHECK("M2", 61005,
        saved_alpha_row && row_desc == expected_partial && chk_desc == expected_partial,
        "Issue #610(2a): partially-checked row and checkbox must expose accessible hint text");
    SMOKE_CLICK("M2", 61006, picker_win, saved_alpha_chk, "click partially-checked alpha checkbox");
    wait_until([&] { return picker_dlg->property("selectedCount").toInt() == 1; }, 1000);
    SMOKE_CHECK("M2", 61003,
        saved_alpha_chk->property("checkState").toInt() == Qt::Checked,
        "Issue #610(2b): clicking partially-checked alpha must transition it to Qt::Checked");
    tab_to(picker_win, [&] {
        return picker_win->activeFocusItem() == confirm_btn;
    });
    send_key(picker_win, Qt::Key_Return);
    wait_until([&] { return !picker_win->isVisible(); }, 2000);
    wait_until([&] {
        const QStringList folders = excl_page->property("folders").toStringList();
        const bool has_alpha = std::any_of(folders.cbegin(), folders.cend(), [](const QString& f) {
            return f.endsWith(QLatin1String("/alpha"));
        });
        const bool has_sub_a = std::any_of(folders.cbegin(), folders.cend(), [](const QString& f) {
            return f.endsWith(QLatin1String("/alpha/sub_a"));
        });
        return has_alpha && !has_sub_a;
    }, 2000);
    const QStringList after_parent_prune = excl_page->property("folders").toStringList();
    const bool has_alpha_after = std::any_of(after_parent_prune.cbegin(), after_parent_prune.cend(), [](const QString& f) {
        return f.endsWith(QLatin1String("/alpha"));
    });
    const bool has_sub_a_after = std::any_of(after_parent_prune.cbegin(), after_parent_prune.cend(), [](const QString& f) {
        return f.endsWith(QLatin1String("/alpha/sub_a"));
    });
    const bool has_sub_b_after = std::any_of(after_parent_prune.cbegin(), after_parent_prune.cend(), [](const QString& f) {
        return f.endsWith(QLatin1String("/beta/sub_b"));
    });
    SMOKE_CHECK("M2", 61004,
        has_alpha_after && !has_sub_a_after && has_sub_b_after,
        "Issue #610(1): confirming parent alpha across sessions must prune alpha/sub_a and keep beta/sub_b");

    // Reopen with Space and close with Esc to verify Esc closes and restores focus
    wait_until([&] { return window->activeFocusItem() == add_btn; }, 1000);
    send_key(window, Qt::Key_Space);
    wait_until([&] { return picker_win->isVisible() && !picker_dlg->property("loading").toBool(); }, 2000);
    picker_win->requestActivate();
    wait_until([&] { return picker_win->isActive(); }, 1000);
    send_key(picker_win, Qt::Key_Escape);
    wait_until([&] { return !picker_win->isVisible(); }, 2000);
    wait_until([&] { return window->activeFocusItem() == add_btn; }, 1000);
    SMOKE_CHECK("M2", 54941, window->activeFocusItem() == add_btn,
        "AC-M8-549-4(c): Esc on ExcludeFolderPickerDialog must restore focus to addExcludeFolderButton");

    smoke_finish("M2", warnings.get(), window, QString());
}

// Recursively searches the QQuickItem visual tree (including Overlay/ScrollView/Repeater).
QQuickItem* find_visual_child(QQuickItem* root, const QString& object_name) {
    if (!root) {
        return nullptr;
    }
    if (root->objectName() == object_name) {
        return root;
    }
    const QList<QQuickItem*> children = root->childItems();
    for (QQuickItem* child : children) {
        if (QQuickItem* found = find_visual_child(child, object_name)) {
            return found;
        }
    }
    return nullptr;
}

// m2-exclude-import (AC-M8-550-3)
void scene_exclude_import(const Scene& s) {
    QQuickWindow* window = s.window;
    QObject* backend = s.backend;
    const auto& warnings = s.warnings;
    const QString& out_path = s.out_path;

    wait_until([&] { return child_item(window, "overviewPage") != nullptr; }, 3000);
    const QString bid = backup_id_at(window, 0);
    SMOKE_CHECK("M2", 55000, !bid.isEmpty(), "AC-M8-550-3: backup_id_at(0) missing");
    QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, bid));
    wait_until([&] { return child_item(window, "editExcludesRow") != nullptr; }, 2000);
    wait_until([&] { return !pages_moving(window); }, 2000);
    QQuickItem* excl_row = child_item(window, "editExcludesRow");
    SMOKE_CHECK("M2", 55001, excl_row != nullptr, "AC-M8-550-3: editExcludesRow missing");
    QMetaObject::invokeMethod(window, "focusItemInPageStack",
        Q_ARG(QVariant, QVariant::fromValue<QObject*>(excl_row)));
    wait_until([&] { return window->activeFocusItem() == excl_row; }, 500);
    press_until(window, Qt::Key_Return,
        [&] { return child_item(window, "backupExcludesEditPage") != nullptr; }, 1000);

    QQuickItem* excl_page = child_item(window, "backupExcludesEditPage");
    QQuickItem* import_btn = child_item(window, "importExcludeFoldersButton");
    QQuickItem* add_btn = child_item(window, "addExcludeFolderButton");
    SMOKE_CHECK2("M2", 55002, excl_page != nullptr, add_btn != nullptr,
        "AC-M8-550-3: backupExcludesEditPage or addExcludeFolderButton missing");
    SMOKE_CHECK("M2", 55003,
        import_btn && import_btn->isVisible() && !backend->property("expert_mode").toBool(),
        "AC-M8-550-3(a): importExcludeFoldersButton must be visible in simple mode when importable lines exist");

    // First open and close with Esc to verify focus returns to importExcludeFoldersButton.
    SMOKE_CLICK("M2", 55004, window, import_btn, "open importExcludeFoldersDialog");
    QObject* dlg = child_object(window, "importExcludeFoldersDialog");
    SMOKE_CHECK_OPENED("M2", 55005, dlg, "AC-M8-550-3(a): importExcludeFoldersDialog did not open");
    wait_until([&] { return is_open(dlg) && !dlg->property("loading").toBool(); }, 3000);
    SMOKE_CHECK("M2", 55006, !dlg->property("loading").toBool(),
        "AC-M8-550-3(a): importExcludeFoldersDialog did not finish loading");

    const QVariantList importable = dlg->property("importableItems").toList();
    const QVariantList kept = dlg->property("keptItems").toList();
    SMOKE_CHECK2("M2", 55007, importable.size() == 3, kept.size() == 3,
        QStringLiteral("AC-M8-550-3(a): expected 3 importable and 3 kept items, got %1 and %2")
            .arg(importable.size()).arg(kept.size()));

    settle_for_layout(window);
    // Verify rendered notices ("Not found on disk", "Already in Excluded Folders") and kept section.
    QQuickItem* note0 = find_visual_child(window->contentItem(), QStringLiteral("importFolderNote_0"));
    QQuickItem* note2 = find_visual_child(window->contentItem(), QStringLiteral("importFolderNote_2"));
    QQuickItem* kept_scroll = child_item(window, "importExcludeFoldersKeptScrollView");
    const QString expected_already = s.lang == QLatin1String("de")
        ? QStringLiteral("Bereits in")
        : QStringLiteral("Already in Excluded Folders");
    const QString expected_missing = s.lang == QLatin1String("de")
        ? QStringLiteral("Nicht auf dem Datenträger gefunden")
        : QStringLiteral("Not found on disk");
    SMOKE_CHECK3("M2", 55015,
        note0 && note0->isVisible() && note0->property("text").toString().contains(expected_already),
        note2 && note2->isVisible() && note2->property("text").toString().contains(expected_missing),
        kept_scroll && kept_scroll->isVisible(),
        QStringLiteral("AC-M8-550-3(a): note0=%1(vis=%2,txt='%3') note2=%4(vis=%5,txt='%6') kept=%7")
            .arg(note0 != nullptr)
            .arg(note0 ? note0->isVisible() : false)
            .arg(note0 ? note0->property("text").toString() : QString())
            .arg(note2 != nullptr)
            .arg(note2 ? note2->isVisible() : false)
            .arg(note2 ? note2->property("text").toString() : QString())
            .arg(kept_scroll && kept_scroll->isVisible()));

    // Check layout invariants on the open dialog in both wide and narrow, EN and DE.
    LayoutInvariantOptions opts;
    opts.screen_name = QStringLiteral("import-exclude-folders");
    opts.layout_mode = window->width() < 600 ? QStringLiteral("narrow") : QStringLiteral("wide");
    opts.lang = s.lang;
    SMOKE_CHECK("M2", 55008, assert_window_layout_invariants(window, opts, 55009) == 0,
        "AC-M8-550-3(c): layout invariants failed on importExcludeFoldersDialog");

    if (!out_path.isEmpty()) {
        save_screenshot(window, out_path);
    }

    send_key(window, Qt::Key_Escape);
    wait_until([&] { return is_closed(dlg); }, 1500);
    wait_until([&] { return window->activeFocusItem() == import_btn; }, 1000);
    SMOKE_CHECK("M2", 55010, window->activeFocusItem() == import_btn,
        "AC-M8-550-3(c): Esc must return focus to importExcludeFoldersButton");

    // Reopen via Space, test keyboard Tab/Space toggle + Accessible.name, and confirm via Return.
    send_key(window, Qt::Key_Space);
    wait_until([&] { return is_open(dlg) && !dlg->property("loading").toBool(); }, 3000);
    settle_for_layout(window);
    QQuickItem* import_list = child_item(window, "importExcludeFoldersList");
    QQuickItem* chk0 = find_visual_child(window->contentItem(), QStringLiteral("importFolderCheck_0"));
    if (!QAccessible::isActive()) {
        QAccessible::setActive(true);
    }
    auto* chk0_acc = chk0 ? QAccessible::queryAccessibleInterface(chk0) : nullptr;
    SMOKE_CHECK("M2", 55017, chk0 && chk0_acc && !chk0_acc->text(QAccessible::Name).isEmpty(),
        "AC-M8-550-3(c): QAccessible name missing on importFolderCheck_0");
    tab_to(window, [&] {
        QQuickItem* fi = window->activeFocusItem();
        return fi == import_list || (import_list && import_list->isAncestorOf(fi));
    });
    SMOKE_CHECK("M2", 55018,
        import_list && (window->activeFocusItem() == import_list || import_list->isAncestorOf(window->activeFocusItem())),
        "AC-M8-550-3(c): Tab must reach importExcludeFoldersList");
    send_key(window, Qt::Key_Space);
    wait_until([&] { return dlg->property("selectedCount").toInt() == 2; }, 1000);
    SMOKE_CHECK("M2", 55019, dlg->property("selectedCount").toInt() == 2,
        "AC-M8-550-3(c): Space on importExcludeFoldersList must toggle selectedCount to 2");
    send_key(window, Qt::Key_Space);
    wait_until([&] { return dlg->property("selectedCount").toInt() == 3; }, 1000);
    SMOKE_CHECK("M2", 55020, dlg->property("selectedCount").toInt() == 3,
        "AC-M8-550-3(c): Space again must restore selectedCount to 3");

    QObject* confirm_act = child_object(window, "importExcludeFoldersConfirmAction");
    SMOKE_CHECK("M2", 55011, confirm_act && confirm_act->property("enabled").toBool(),
        "AC-M8-550-3(b): importExcludeFoldersConfirmAction must be enabled");
    tab_to(window, [&] {
        QQuickItem* fi = window->activeFocusItem();
        return fi && fi->property("text").toString().contains(
            s.lang == QLatin1String("de") ? QStringLiteral("Ordner übernehmen") : QStringLiteral("Folders"));
    });
    send_key(window, Qt::Key_Return);
    wait_until([&] { return is_closed(dlg); }, 1500);

    wait_until([&] { return excl_page->property("dirty").toBool(); }, 1000);
    const QStringList new_folders = excl_page->property("folders").toStringList();
    const QString new_lines = excl_page->property("excludesText").toString();
    SMOKE_CHECK3("M2", 55013,
        new_folders.size() == 3,
        !new_lines.contains(QLatin1String("MissingFolder")) && new_lines.contains(QLatin1String("*.tmp")),
        excl_page->property("dirty").toBool(),
        "AC-M8-550-3(b): confirming must update folders and lines as dirty draft");
    wait_until([&] { return window->activeFocusItem() == import_btn; }, 1000);
    SMOKE_CHECK("M2", 55014, window->activeFocusItem() == import_btn,
        QStringLiteral("AC-M8-550-3(c): confirming import must restore focus to importExcludeFoldersButton (focus=%1)")
            .arg(describe_focus_item(window->activeFocusItem())));

    // Expert Mode ON: typing into excludesTextArea breaks its declarative binding; importing
    // must update excludesTextArea.text and must not resurrect removed paths on the next keystroke,
    // and when no importable paths remain, focus falls back to addExcludeFolderButton.
    backend->setProperty("expert_mode", true);
    QQuickItem* text_area = child_item(window, "excludesTextArea");
    wait_until([&] { return text_area && text_area->isVisible(); }, 1000);
    SMOKE_CHECK("M2", 55021, text_area && text_area->isVisible(),
        "AC-M8-550-3: excludesTextArea must be visible when Expert Mode is enabled");
    text_area->forceActiveFocus(Qt::TabFocusReason);
    text_area->setProperty("text", QStringLiteral("/tmp/expert_added_dir\n*.log"));
    wait_until([&] { return import_btn->isVisible(); }, 1000);
    import_btn->forceActiveFocus(Qt::TabFocusReason);
    send_key(window, Qt::Key_Space);
    wait_until([&] { return is_open(dlg) && !dlg->property("loading").toBool(); }, 3000);
    QMetaObject::invokeMethod(confirm_act, "trigger");
    wait_until([&] { return is_closed(dlg); }, 1500);
    wait_until([&] {
        return text_area->property("text").toString() == QLatin1String("*.log");
    }, 1000);
    SMOKE_CHECK("M2", 55023,
        text_area->property("text").toString() == QLatin1String("*.log"),
        "AC-M8-550-3(b): importing in Expert Mode must update excludesTextArea.text");
    text_area->forceActiveFocus(Qt::TabFocusReason);
    send_key(window, Qt::Key_Return);
    send_key(window, Qt::Key_NumberSign);
    wait_until([&] {
        return excl_page->property("excludesText").toString().contains(QLatin1Char('#'));
    }, 1000);
    SMOKE_CHECK("M2", 55024,
        !excl_page->property("excludesText").toString().contains(QLatin1String("/tmp/expert_added_dir")),
        "AC-M8-550-3(b): typing after import must not resurrect imported paths");
    SMOKE_CHECK("M2", 55025, !import_btn->isVisible(),
        "AC-M8-550-3(a): importExcludeFoldersButton must hide when no importable paths remain");

    // Re-trigger one more import and verify fallback focus to addExcludeFolderButton when button hides.
    text_area->setProperty("text", QStringLiteral("/tmp/expert_fallback_dir"));
    wait_until([&] { return import_btn->isVisible(); }, 1000);
    import_btn->forceActiveFocus(Qt::TabFocusReason);
    send_key(window, Qt::Key_Space);
    wait_until([&] { return is_open(dlg) && !dlg->property("loading").toBool(); }, 3000);
    QMetaObject::invokeMethod(confirm_act, "trigger");
    wait_until([&] { return is_closed(dlg); }, 1500);
    wait_until([&] { return !import_btn->isVisible() && window->activeFocusItem() == add_btn; }, 1000);
    SMOKE_CHECK("M2", 55027,
        !import_btn->isVisible() && window->activeFocusItem() == add_btn,
        QStringLiteral("AC-M8-550-3(c): when import button hides, focus must fall back to addExcludeFolderButton (focus=%1)")
            .arg(describe_focus_item(window->activeFocusItem())));

    smoke_finish("M2", warnings.get(), window, QString());
}

// m2-exclude-cleanup (AC-M8-551-3)
void scene_exclude_cleanup(const Scene& s) {
    QQuickWindow* window = s.window;
    const auto& warnings = s.warnings;
    const QString& out_path = s.out_path;

    wait_until([&] { return child_item(window, "overviewPage") != nullptr; }, 3000);
    const QString bid0 = backup_id_at(window, 0);
    const QString bid1 = backup_id_at(window, 1);
    SMOKE_CHECK2("M2", 55100, !bid0.isEmpty(), !bid1.isEmpty(),
        "AC-M8-551-3: expected two backups in fixture");

    auto open_excludes_for = [&](const QString& bid) {
        QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, bid));
        wait_until([&] { return child_item(window, "editExcludesRow") != nullptr; }, 2000);
        wait_until([&] { return !pages_moving(window); }, 2000);
        QQuickItem* excl_row = child_item(window, "editExcludesRow");
        SMOKE_CHECK("M2", 55101, excl_row != nullptr, "AC-M8-551-3: editExcludesRow missing");
        QMetaObject::invokeMethod(window, "focusItemInPageStack",
            Q_ARG(QVariant, QVariant::fromValue<QObject*>(excl_row)));
        wait_until([&] { return window->activeFocusItem() == excl_row; }, 500);
        press_until(window, Qt::Key_Return,
            [&] { return child_item(window, "backupExcludesEditPage") != nullptr; }, 1000);
    };

    // Backup 0: reachable source with 1 existing folder, 1 missing folder, and 1 missing expert line.
    open_excludes_for(bid0);
    QQuickItem* excl_page = child_item(window, "backupExcludesEditPage");
    QQuickItem* cleanup_btn = child_item(window, "cleanupMissingExcludesButton");
    SMOKE_CHECK("M2", 55102, excl_page != nullptr, "AC-M8-551-3: backupExcludesEditPage missing");
    wait_until([&] { return cleanup_btn && cleanup_btn->isVisible(); }, 3000);
    SMOKE_CHECK("M2", 55103, cleanup_btn && cleanup_btn->isVisible(),
        "AC-M8-551-3(a): cleanupMissingExcludesButton must be visible when missing entries exist");

    QQuickItem* notice0 = find_visual_child(window->contentItem(), QStringLiteral("missingExcludeFolderNotice_0"));
    QQuickItem* notice1 = find_visual_child(window->contentItem(), QStringLiteral("missingExcludeFolderNotice_1"));
    SMOKE_CHECK2("M2", 55104,
        notice0 == nullptr || !notice0->isVisible(),
        notice1 && notice1->isVisible(),
        "AC-M8-551-3(a): only missing folder row (index 1) must show missing notice");

    // Open dialog, verify items, layout invariants, and Esc focus return.
    SMOKE_CLICK("M2", 55105, window, cleanup_btn, "open cleanupMissingExcludesDialog");
    QObject* dlg = child_object(window, "cleanupMissingExcludesDialog");
    SMOKE_CHECK_OPENED("M2", 55106, dlg, "AC-M8-551-3(b): cleanupMissingExcludesDialog did not open");
    wait_until([&] { return is_open(dlg) && !dlg->property("loading").toBool(); }, 3000);
    const QVariantList items = dlg->property("missingItems").toList();
    SMOKE_CHECK2("M2", 55107,
        items.size() == 2,
        dlg->property("selectedCount").toInt() == 2,
        QStringLiteral("AC-M8-551-3(b): expected 2 missing items checked by default, got %1 (selected=%2)")
            .arg(items.size()).arg(dlg->property("selectedCount").toInt()));

    settle_for_layout(window);
    LayoutInvariantOptions opts;
    opts.screen_name = QStringLiteral("cleanup-missing-excludes");
    opts.layout_mode = window->width() < 600 ? QStringLiteral("narrow") : QStringLiteral("wide");
    opts.lang = s.lang;
    SMOKE_CHECK("M2", 55108, assert_window_layout_invariants(window, opts, 55109) == 0,
        "AC-M8-551-3(d): layout invariants failed on cleanupMissingExcludesDialog");

    if (!out_path.isEmpty()) {
        save_screenshot(window, out_path);
    }

    send_key(window, Qt::Key_Escape);
    wait_until([&] { return is_closed(dlg); }, 1500);
    wait_until([&] { return window->activeFocusItem() == cleanup_btn; }, 1000);
    SMOKE_CHECK("M2", 55110, window->activeFocusItem() == cleanup_btn,
        "AC-M8-551-3(d): Esc must return focus to cleanupMissingExcludesButton");

    // Reopen via Space, deselect first item via Space, confirm via Return, verify draft-only update.
    send_key(window, Qt::Key_Space);
    wait_until([&] { return is_open(dlg) && !dlg->property("loading").toBool(); }, 3000);
    settle_for_layout(window);
    QQuickItem* missing_list = child_item(window, "cleanupMissingList");
    QQuickItem* chk0 = find_visual_child(window->contentItem(), QStringLiteral("cleanupMissingCheck_0"));
    if (!QAccessible::isActive()) {
        QAccessible::setActive(true);
    }
    auto* chk0_acc = chk0 ? QAccessible::queryAccessibleInterface(chk0) : nullptr;
    SMOKE_CHECK("M2", 55111, chk0 && chk0_acc && !chk0_acc->text(QAccessible::Name).isEmpty(),
        "AC-M8-551-3(d): QAccessible name missing on cleanupMissingCheck_0");
    tab_to(window, [&] {
        QQuickItem* fi = window->activeFocusItem();
        return fi == missing_list || (missing_list && missing_list->isAncestorOf(fi));
    });
    SMOKE_CHECK("M2", 55112,
        missing_list && (window->activeFocusItem() == missing_list || missing_list->isAncestorOf(window->activeFocusItem())),
        "AC-M8-551-3(d): Tab must reach cleanupMissingList");
    send_key(window, Qt::Key_Space);
    wait_until([&] { return dlg->property("selectedCount").toInt() == 1; }, 1000);
    SMOKE_CHECK("M2", 55113, dlg->property("selectedCount").toInt() == 1,
        "AC-M8-551-3(b): Space must deselect first item (selectedCount=1)");

    QObject* confirm_act = child_object(window, "cleanupMissingConfirmAction");
    SMOKE_CHECK("M2", 55114, confirm_act && confirm_act->property("enabled").toBool(),
        "AC-M8-551-3(b): cleanupMissingConfirmAction must be enabled");
    tab_to(window, [&] {
        QQuickItem* fi = window->activeFocusItem();
        return fi && fi->property("text").toString().contains(
            s.lang == QLatin1String("de") ? QStringLiteral("Eintrag entfernen") : QStringLiteral("Remove 1 Entry"));
    });
    send_key(window, Qt::Key_Return);
    wait_until([&] { return is_closed(dlg); }, 1500);

    wait_until([&] { return excl_page->property("dirty").toBool(); }, 1000);
    const QStringList new_folders = excl_page->property("folders").toStringList();
    const QString new_lines = excl_page->property("excludesText").toString();
    SMOKE_CHECK3("M2", 55115,
        new_folders.size() == 2,
        !new_lines.contains(QLatin1String("sub/missing_expert"))
            && new_lines.contains(QLatin1String("*.tmp"))
            && new_lines.contains(QLatin1String("node_modules")),
        excl_page->property("dirty").toBool(),
        "AC-M8-551-3(b): confirming must remove only selected missing expert line and keep deselected folder");
    wait_until([&] { return window->activeFocusItem() == cleanup_btn; }, 1000);
    SMOKE_CHECK("M2", 55116, window->activeFocusItem() == cleanup_btn,
        "AC-M8-551-3(d): confirming must return focus to cleanupMissingExcludesButton");

    // Backup 1: unmounted/missing source folder -> no missing notices and cleanup button hidden.
    // Reset draft on Backup 0 so navigation switches cleanly to Backup 1.
    QMetaObject::invokeMethod(excl_page, "reloadFromDaemon");
    wait_until([&] { return !excl_page->property("dirty").toBool(); }, 1000);
    open_excludes_for(bid1);
    wait_until([&] {
        QQuickItem* p = child_item(window, "backupExcludesEditPage");
        return p && p->property("backupId").toString() == bid1;
    }, 2000);
    QQuickItem* unmounted_cleanup_btn = child_item(window, "cleanupMissingExcludesButton");
    QQuickItem* unmounted_notice0 = find_visual_child(window->contentItem(), QStringLiteral("missingExcludeFolderNotice_0"));
    settle_for_layout(window);
    SMOKE_CHECK2("M2", 55117,
        unmounted_cleanup_btn == nullptr || !unmounted_cleanup_btn->isVisible(),
        unmounted_notice0 == nullptr || !unmounted_notice0->isVisible(),
        "AC-M8-551-3(c): unmounted source must hide missing notices and cleanup button");

    smoke_finish("M2", warnings.get(), window, QString());
}

} // namespace

void run_m2_smoke_scenario(
    QQmlApplicationEngine& engine,
    QQuickWindow* window,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& scen,
    const QString& out_path,
    const QString& lang
) {
    (void)engine;
    static const NamedScenario<void (*)(const Scene&)> kScenarios[] = {
        { "m2-excludes-simple-expert-lint", scene_excludes_simple_expert_lint },
        { "m2-dry-run-preview", scene_dry_run_preview },
        { "m2-retention-editor-preview-confirm", scene_retention_editor_preview_confirm },
        { "m2-keyboard-nav", scene_keyboard_nav },
        { "m2-exit3-unreadable-and-add-exclude", scene_exit3_unreadable_and_add_exclude },
        { "m2-drive-unmounted-nested-and-full-config", scene_drive_unmounted_nested_and_full_config },
        { "m2-exclude-picker", scene_exclude_picker },
        { "m2-exclude-import", scene_exclude_import },
        { "m2-exclude-cleanup", scene_exclude_cleanup },
    };
    if (auto* fn = find_scenario(kScenarios, scen)) {
        fn(Scene {window, backend, warnings, out_path, lang});
        return;
    }

    smoke_fail("M2", 299, QStringLiteral("unknown m2 smoke scenario"));
}

} // namespace kestic::smoke
