// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_layout_invariants.h"
#include "src/smoke/smoke_m6.h"

#include <QAccessible>

namespace kestic::smoke {

namespace {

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

void open_excludes_page_from_overview(QQuickWindow* window, const QString& bid) {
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
}

void excludes_check_simple_and_dirty_escape(const M2Scene& s, QQuickItem* excl_row) {
    QQuickWindow* window = s.window;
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
        QStringLiteral("opening BackupExcludesEditPage must focus addExcludeFolderButton, focus is on %1")
            .arg(describe_focus_item(window->activeFocusItem())));
    SMOKE_CHECK2("M2", 203, !expert_sec->isVisible(), readonly_info->isVisible(),
        "Simple Mode must hide excludeExpertSection and show expertRulesReadonlyInfo");
    SMOKE_CHECK("M2", 204, readonly_info->property("text").toString().contains(QStringLiteral("3")),
        "expertRulesReadonlyInfo must report 3 hidden expert rules");

    // AC-M2-02-7: dirty Escape opens unsavedExcludesDialog; clean Escape closes immediately and restores focus.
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
        QStringLiteral("closing BackupExcludesEditPage with Escape did not restore focus to editExcludesRow, focus is on %1")
            .arg(describe_focus_item(window->activeFocusItem())));
}

void excludes_check_reopen_picker_and_shift_left(QQuickWindow* window, QQuickItem* excl_row, const QString& bid) {
    press_until(window, Qt::Key_Return, [&] { return child_item(window, "backupExcludesEditPage") != nullptr; }, 1000);
    QQuickItem* excl_page = child_item(window, "backupExcludesEditPage");
    QQuickItem* add_btn = child_item(window, "addExcludeFolderButton");
    wait_until([&] { return add_btn && window->activeFocusItem() == add_btn; }, 1000);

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
    QMetaObject::invokeMethod(excl_page, "addExcludeFolders", Q_ARG(QVariant, multi_folders));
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
        wait_until([&] { return !pages_moving(window) && lv1_page && !lv1_page->isEnabled(); }, 2000);
        SMOKE_CHECK5("M2", 12041, lv1_page, !lv1_page->isEnabled(), lv2_page, lv2_page->isEnabled(), lv3_page,
            "wide mode at depth 3 must disable off-screen Lv1 and show Lv2 + Lv3 at 50% width each");
        SMOKE_CHECK3("M2", 12042, lv3_page->isEnabled(), lv2_page->width() >= (window->width() / 2.0 - 10.0), lv3_page->width() >= (window->width() / 2.0 - 10.0),
            "wide mode at depth 3 must disable off-screen Lv1 and show Lv2 + Lv3 at 50% width each");
    }
    QMetaObject::invokeMethod(window, "openBackupSourcePage", Q_ARG(QVariant, bid));
    wait_until([&] { return child_item(window, "backupSourceEditPage") != nullptr; }, 2000);
    SMOKE_CHECK2("M2", 12043, !child_item(window, "backupExcludesEditPage"), child_item(window, "backupSourceEditPage"),
        "opening BackupSourceEditPage from Lv2 did not replace BackupExcludesEditPage at depth 3");
    press_until(window, Qt::Key_Escape, [&] { return !child_item(window, "backupSourceEditPage"); }, 1000);
    wait_until([&] { return window->activeFocusItem() == excl_row; }, 1000);
    SMOKE_CHECK2("M2", 12044, !child_item(window, "backupSourceEditPage"), window->activeFocusItem() == excl_row,
        "Escape after Lv3 replacement did not close subpage or restore focus to editExcludesRow");
}

void excludes_simple_and_dirty(const M2Scene& s, const QString& bid) {
    open_excludes_page_from_overview(s.window, bid);
    if (g_smoke_failed) return;
    QQuickItem* excl_row = child_item(s.window, "editExcludesRow");
    excludes_check_simple_and_dirty_escape(s, excl_row);
    if (g_smoke_failed) return;
    excludes_check_reopen_picker_and_shift_left(s.window, excl_row, bid);
}

void excludes_enable_expert_mode(const M2Scene& s, const QString& bid) {
    QQuickWindow* window = s.window;
    QObject* backend = s.backend;
    QMetaObject::invokeMethod(window, "openBackupExcludesPage", Q_ARG(QVariant, bid));
    wait_until([&] { return child_item(window, "backupExcludesEditPage") != nullptr; }, 2000);
    QQuickItem* excl_page = child_item(window, "backupExcludesEditPage");
    QQuickItem* expert_sec = child_item(window, "excludeExpertSection");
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
    QQuickItem* confirm_exp_btn = action_button(window, QStringLiteral("confirmEnableExpertModeAction"));
    SMOKE_CHECK("M2", 28433, confirm_exp_btn != nullptr, "confirmEnableExpertModeAction button missing");
    SMOKE_CLICK("M2", 28434, window, confirm_exp_btn, "confirmEnableExpertModeAction");
    wait_until([backend, expert_sec, exp_dlg] {
        return backend->property("expert_mode").toBool()
            && expert_sec->isVisible()
            && is_closed(exp_dlg);
    }, 15000);
    SMOKE_CHECK3("M2", 211, backend->property("expert_mode").toBool(), expert_sec->isVisible(), is_closed(exp_dlg),
        QStringLiteral("confirming Enable Expert Mode did not unlock excludeExpertSection or close dialog (vis=%1 opened=%2 op=%3)")
            .arg(exp_dlg->property("visible").toBool())
            .arg(exp_dlg->property("opened").toBool())
            .arg(exp_dlg->property("opacity").toDouble()));
}

void excludes_check_lint_and_fixes(const M2Scene& s) {
    QQuickWindow* window = s.window;
    QQuickItem* excl_area = child_item(window, "excludesTextArea");
    SMOKE_CHECK("M2", 212, excl_area, "excludesTextArea missing");
    // AC-M6-36-5 (d): any text arrives unchanged through QTest: an umlaut, an emoji outside the
    // basic plane, a tab.
    SMOKE_CHECK("M2", 291,
        enter_text_field(window, excl_area, QStringLiteral("\u00fc \U0001F600\tx"), "excludes text"),
        "text with umlaut, emoji and tab not entered unchanged");
    excl_area->setProperty("text", QStringLiteral("*.tmp\ndir\n!dir/inner"));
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

    // Issue #784 (1c, 2a, 2b): active blocking line quick-fix, Trash/folder no-fix, and live lint refresh.
    const int issue_784_rc = verify_exclude_lint_refresh_and_fixes(window, s.lang);
    SMOKE_CHECK("M2", 28400, issue_784_rc == 0,
        QStringLiteral("Issue #784 exclude lint refresh/fix checks failed (%1)").arg(issue_784_rc));

    // Restore the expected expert rules for the remaining save/draft assertions in this scene.
    excl_area->setProperty("text", QStringLiteral("*.tmp\ndir/*\n!dir/inner"));
    wait_until([&] { return !lint_msg->isVisible(); }, 10000);
}

void excludes_check_test_path_and_save(const M2Scene& s, const QString& bid) {
    QQuickWindow* window = s.window;
    QObject* backend = s.backend;
    QQuickItem* excl_page = child_item(window, "backupExcludesEditPage");
    QQuickItem* excl_area = child_item(window, "excludesTextArea");
    QQuickItem* test_field = child_item(window, "testExcludePathField");
    QQuickItem* test_btn = child_item(window, "testExcludePathButton");
    SMOKE_CHECK2("M2", 217, test_field, test_btn, "testExcludePath controls missing");

    // Test Path evaluator: included path re-included by !dir/inner
    test_field->setProperty("text", QStringLiteral("dir/inner/file.txt"));
    QCoreApplication::processEvents();
    test_btn->forceActiveFocus(Qt::TabFocusReason);
    QCoreApplication::processEvents();
    send_key(window, Qt::Key_Return);
    const bool is_de = s.lang == QLatin1String("de");
    const QString expected_included = is_de ? QStringLiteral("Wird gesichert.") : QStringLiteral("Will be backed up.");
    wait_until([&] {
        QQuickItem* shown = child_item(window, "testPathResultBanner");
        return shown && shown->isVisible()
            && shown->property("plainText").toString().contains(expected_included);
    }, 10000);
    QQuickItem* test_banner = child_item(window, "testPathResultBanner");
    SMOKE_CHECK_VISIBLE("M2", 219, test_banner, "testPathResultBanner not visible after Test Path");
    SMOKE_CHECK3("M2", 79100,
        excl_page->property("testPathIncluded").toBool(),
        test_banner->property("type").toInt() == 1,
        test_banner->property("plainText").toString().contains(expected_included),
        QStringLiteral("Test Path for dir/inner/file.txt did not report included: inc=%1 type=%2 text='%3'")
            .arg(excl_page->property("testPathIncluded").toBool())
            .arg(test_banner->property("type").toInt())
            .arg(test_banner->property("plainText").toString()));

    // Test Path evaluator: excluded path matching line 2 (dir/*)
    test_field->setProperty("text", QStringLiteral("dir/other.txt"));
    QCoreApplication::processEvents();
    send_key(window, Qt::Key_Return);
    const QString expected_excluded = is_de
        ? QStringLiteral("Ausgeschlossen durch Zeile 2 (dir/*).")
        : QStringLiteral("Excluded by line 2 (dir/*).");
    wait_until([&] {
        return !excl_page->property("testPathIncluded").toBool()
            && test_banner->property("plainText").toString().contains(expected_excluded);
    }, 10000);
    SMOKE_CHECK3("M2", 79101,
        !excl_page->property("testPathIncluded").toBool(),
        test_banner->property("type").toInt() == 0,
        test_banner->property("plainText").toString().contains(expected_excluded),
        QStringLiteral("Test Path for dir/other.txt did not report excluded: inc=%1 type=%2 text='%3'")
            .arg(excl_page->property("testPathIncluded").toBool())
            .arg(test_banner->property("type").toInt())
            .arg(test_banner->property("plainText").toString()));

    // Save valid changes first
    QObject* save_act = child_object(window, "saveExcludesAction");
    SMOKE_CHECK_ENABLED("M2", 220, save_act, "saveExcludesAction should be enabled");
    trigger(save_act);
    wait_until([excl_page] { return !excl_page->property("dirty").toBool(); }, 15000);
    SMOKE_CHECK("M2", 221, !excl_page->property("dirty").toBool(), "BackupExcludesEditPage still dirty after valid save");

    // AC-M2-02-6: Invalid D-Bus save preserves draft and shows error banner.
    excl_area->setProperty("text", QStringLiteral("*.tmp\ndraft-preserved\ndir/*\n!dir/inner"));
    QCoreApplication::processEvents();
    int invalid_request = -1;
    QMetaObject::invokeMethod(
        backend, "updateBackupExcludes", Qt::DirectConnection,
        Q_RETURN_ARG(int, invalid_request),
        Q_ARG(QString, bid), Q_ARG(QString, QStringLiteral("{invalid-json")), Q_ARG(QString, QString()));
    SMOKE_CHECK2("M2", 222, invalid_request == 0, !backend->property("last_action_error").toString().isEmpty(),
        "invalid updateBackupExcludes should fail with last_action_error");
    excl_page->setProperty("saveErrorText", backend->property("last_action_error"));
    wait_until([&] {
        QQuickItem* b = child_item(window, "excludeSaveErrorBanner");
        return b && b->isVisible();
    }, 1000);
    QQuickItem* err_banner = child_item(window, "excludeSaveErrorBanner");
    SMOKE_CHECK3("M2", 223, err_banner, err_banner->isVisible(),
        excl_area->property("text").toString().contains(QStringLiteral("draft-preserved")),
        "error banner missing or draft lost after validation error");
    excl_page->setProperty("saveErrorText", QString());
    wait_until([&] {
        QQuickItem* b = child_item(window, "excludeSaveErrorBanner");
        return !b || !b->isVisible();
    }, 1000);
}

void excludes_expert_and_lints(const M2Scene& s, const QString& bid) {
    excludes_enable_expert_mode(s, bid);
    if (g_smoke_failed) return;
    excludes_check_lint_and_fixes(s);
    if (g_smoke_failed) return;
    excludes_check_test_path_and_save(s, bid);
}

// m2-excludes-simple-expert-lint
void scene_excludes_simple_expert_lint(const M2Scene& s) {
    const QString bid = backup_id_at(s.window, 0);
    SMOKE_CHECK("M2", 201, !bid.isEmpty(), "no backup found in backupsModel");
    excludes_simple_and_dirty(s, bid);
    if (g_smoke_failed) return;
    excludes_expert_and_lints(s, bid);
    if (g_smoke_failed) return;
    smoke_finish("M2", s.warnings.get(), s.window, s.out_path);
}

void exclude_import_open_and_inspect(const M2Scene& s) {
    QQuickWindow* window = s.window;
    QObject* backend = s.backend;
    wait_until([&] { return child_item(window, "overviewPage") != nullptr; }, 3000);
    const QString bid = backup_id_at(window, 0);
    SMOKE_CHECK("M2", 55000, !bid.isEmpty(), "AC-M8-550-3: backup_id_at(0) missing");
    open_excludes_page_from_overview(window, bid);
    if (g_smoke_failed) return;
    SMOKE_CHECK("M2", 55001, child_item(window, "editExcludesRow") != nullptr, "AC-M8-550-3: editExcludesRow missing");

    QQuickItem* excl_page = child_item(window, "backupExcludesEditPage");
    QQuickItem* import_btn = child_item(window, "importExcludeFoldersButton");
    QQuickItem* add_btn = child_item(window, "addExcludeFolderButton");
    SMOKE_CHECK2("M2", 55002, excl_page != nullptr, add_btn != nullptr,
        "AC-M8-550-3: backupExcludesEditPage or addExcludeFolderButton missing");
    SMOKE_CHECK("M2", 55003,
        import_btn && import_btn->isVisible() && !backend->property("expert_mode").toBool(),
        "AC-M8-550-3(a): importExcludeFoldersButton must be visible in simple mode when importable lines exist");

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
            .arg(note0 != nullptr).arg(note0 ? note0->isVisible() : false)
            .arg(note0 ? note0->property("text").toString() : QString())
            .arg(note2 != nullptr).arg(note2 ? note2->isVisible() : false)
            .arg(note2 ? note2->property("text").toString() : QString())
            .arg(kept_scroll && kept_scroll->isVisible()));

    LayoutInvariantOptions opts;
    opts.screen_name = QStringLiteral("import-exclude-folders");
    opts.layout_mode = window->width() < 600 ? QStringLiteral("narrow") : QStringLiteral("wide");
    opts.lang = s.lang;
    SMOKE_CHECK("M2", 55008, assert_window_layout_invariants(window, opts, 55009) == 0,
        "AC-M8-550-3(c): layout invariants failed on importExcludeFoldersDialog");

    if (!s.out_path.isEmpty()) {
        save_screenshot(window, s.out_path);
    }

    send_key(window, Qt::Key_Escape);
    wait_until([&] { return is_closed(dlg); }, 1500);
    wait_until([&] { return window->activeFocusItem() == import_btn; }, 1000);
    SMOKE_CHECK("M2", 55010, window->activeFocusItem() == import_btn,
        "AC-M8-550-3(c): Esc must return focus to importExcludeFoldersButton");
}

void exclude_import_keyboard_confirm(const M2Scene& s) {
    QQuickWindow* window = s.window;
    QQuickItem* excl_page = child_item(window, "backupExcludesEditPage");
    QQuickItem* import_btn = child_item(window, "importExcludeFoldersButton");
    QObject* dlg = child_object(window, "importExcludeFoldersDialog");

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
}

void exclude_import_expert_fallback(const M2Scene& s) {
    QQuickWindow* window = s.window;
    QObject* backend = s.backend;
    QQuickItem* excl_page = child_item(window, "backupExcludesEditPage");
    QQuickItem* import_btn = child_item(window, "importExcludeFoldersButton");
    QQuickItem* add_btn = child_item(window, "addExcludeFolderButton");
    QObject* dlg = child_object(window, "importExcludeFoldersDialog");
    QObject* confirm_act = child_object(window, "importExcludeFoldersConfirmAction");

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
    wait_until([&] { return text_area->property("text").toString() == QLatin1String("*.log"); }, 1000);
    SMOKE_CHECK("M2", 55023,
        text_area->property("text").toString() == QLatin1String("*.log"),
        "AC-M8-550-3(b): importing in Expert Mode must update excludesTextArea.text");
    text_area->forceActiveFocus(Qt::TabFocusReason);
    send_key(window, Qt::Key_Return);
    send_key(window, Qt::Key_NumberSign);
    wait_until([&] { return excl_page->property("excludesText").toString().contains(QLatin1Char('#')); }, 1000);
    SMOKE_CHECK("M2", 55024,
        !excl_page->property("excludesText").toString().contains(QLatin1String("/tmp/expert_added_dir")),
        "AC-M8-550-3(b): typing after import must not resurrect imported paths");
    SMOKE_CHECK("M2", 55025, !import_btn->isVisible(),
        "AC-M8-550-3(a): importExcludeFoldersButton must hide when no importable paths remain");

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
}

// m2-exclude-import (AC-M8-550-3)
void scene_exclude_import(const M2Scene& s) {
    exclude_import_open_and_inspect(s);
    if (g_smoke_failed) return;
    exclude_import_keyboard_confirm(s);
    if (g_smoke_failed) return;
    exclude_import_expert_fallback(s);
    if (g_smoke_failed) return;
    smoke_finish("M2", s.warnings.get(), s.window, QString());
}

// m2-exclude-cleanup (AC-M8-551-3)
void scene_exclude_cleanup(const M2Scene& s) {
    run_m8_s551_smoke_scenario(s.window, s.warnings, s.out_path, s.lang);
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
    static const NamedScenario<void (*)(const M2Scene&)> kScenarios[] = {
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
        fn(M2Scene {window, backend, warnings, out_path, lang});
        return;
    }

    smoke_fail("M2", 299, QStringLiteral("unknown m2 smoke scenario"));
}

} // namespace kestic::smoke
