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

} // namespace

void run_m8_s551_smoke_scenario(
    QQuickWindow* window,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang
) {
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

    settle_for_layout(window);
    LayoutInvariantOptions page_opts;
    page_opts.screen_name = QStringLiteral("backup-excludes-missing-notices");
    page_opts.layout_mode = window->width() < 600 ? QStringLiteral("narrow") : QStringLiteral("wide");
    page_opts.lang = lang;
    SMOKE_CHECK("M2", 55119,
        assert_page_layout_invariants(window, excl_page, active_page_viewport(excl_page), page_opts, 55120) == 0,
        "AC-M8-551-3(d): layout invariants failed on backupExcludesEditPage with missing notices");

    // Issue #781: in Expert Mode, missingExpertRulesNotice exposes a direct action button that
    // opens cleanupMissingExcludesDialog, passes layout invariants in wide/narrow EN/DE, returns
    // focus to the banner button on Esc, and moves focus to excludesTextArea when the missing
    // expert line is removed (even when a missing excluded folder still remains).
    QObject* backend = excl_page->property("appBackend").value<QObject*>();
    SMOKE_CHECK("M2", 55122, backend != nullptr, "AC-M8-551-3 / #781: appBackend missing on excl_page");
    backend->setProperty("expert_mode", true);
    QQuickItem* text_area = child_item(window, "excludesTextArea");
    QQuickItem* expert_notice = child_item(window, "missingExpertRulesNotice");
    QObject* expert_cleanup_act = child_object(window, "cleanupMissingExpertRulesAction");
    wait_until([&] {
        return text_area && text_area->isVisible()
            && expert_notice && expert_notice->isVisible()
            && expert_cleanup_act && expert_cleanup_act->property("visible").toBool();
    }, 3000);
    SMOKE_CHECK3("M2", 55129,
        text_area && text_area->isVisible(),
        expert_notice && expert_notice->isVisible(),
        expert_cleanup_act && expert_cleanup_act->property("visible").toBool(),
        "Issue #781: missingExpertRulesNotice and cleanupMissingExpertRulesAction must be visible in Expert Mode");

    const QString expected_cleanup_label = lang == QLatin1String("de")
        ? QStringLiteral("Nicht mehr vorhandene bereinigen…")
        : QStringLiteral("Clean Up Missing Folders…");
    SMOKE_CHECK("M2", 55130,
        expert_cleanup_act->property("text").toString() == expected_cleanup_label,
        QStringLiteral("Issue #781: unexpected banner action label: %1")
            .arg(expert_cleanup_act->property("text").toString()));

    show_on_page(window, "backupExcludesEditPage", expert_notice);
    settle_for_layout(window);

    QQuickItem* banner_btn = nullptr;
    bool found_btn = false;
    wait_until([&] {
        finish_incubation(window);
        window->grabWindow();
        QVariant banner_btn_var;
        found_btn = QMetaObject::invokeMethod(
            window, "findActionButton",
            Q_RETURN_ARG(QVariant, banner_btn_var),
            Q_ARG(QVariant, QVariant::fromValue<QObject*>(expert_notice)),
            Q_ARG(QVariant, QVariant::fromValue<QObject*>(expert_cleanup_act)));
        banner_btn = qvariant_cast<QQuickItem*>(banner_btn_var);
        return found_btn && banner_btn && banner_btn->isVisible();
    }, 3000);
    SMOKE_CHECK2("M2", 55131, found_btn, banner_btn && banner_btn->isVisible(),
        "Issue #781: visual action button inside missingExpertRulesNotice must exist and be visible");

    settle_for_layout(window);
    LayoutInvariantOptions expert_opts;
    expert_opts.screen_name = QStringLiteral("backup-excludes-expert-missing-banner");
    expert_opts.layout_mode = window->width() < 600 ? QStringLiteral("narrow") : QStringLiteral("wide");
    expert_opts.lang = lang;
    QQuickItem* excl_viewport = active_page_viewport(excl_page);
    QQuickItem* excl_content = excl_viewport
        ? qvariant_cast<QQuickItem*>(excl_viewport->property("contentItem"))
        : nullptr;
    SMOKE_CHECK("M2", 55132,
        excl_content != nullptr
            && assert_page_layout_invariants(window, excl_content, excl_viewport, expert_opts, 55133) == 0,
        "Issue #781: layout invariants failed on backupExcludesEditPage with missingExpertRulesNotice action");

    if (!out_path.isEmpty()) {
        const QString banner_shot = other_shot(out_path, "m2-exclude-cleanup", "m2-exclude-cleanup-banner");
        SMOKE_CHECK("M2", 55134, save_screenshot(window, banner_shot),
            "Issue #781: failed to save missingExpertRulesNotice banner screenshot");
    }

    QObject* dlg = child_object(window, "cleanupMissingExcludesDialog");
    SMOKE_CLICK("M2", 55135, window, banner_btn, "open cleanupMissingExcludesDialog from expert banner");
    SMOKE_CHECK_OPENED("M2", 55136, dlg, "Issue #781: banner action did not open cleanupMissingExcludesDialog");
    wait_until([&] { return is_open(dlg) && !dlg->property("loading").toBool(); }, 3000);
    SMOKE_CHECK2("M2", 55137,
        dlg->property("missingItems").toList().size() == 2,
        dlg->property("selectedCount").toInt() == 2,
        "Issue #781: dialog opened from banner action must list both missing items selected");

    send_key(window, Qt::Key_Escape);
    wait_until([&] { return is_closed(dlg); }, 1500);
    wait_until([&] { return window->activeFocusItem() == banner_btn; }, 1000);
    SMOKE_CHECK("M2", 55138, window->activeFocusItem() == banner_btn,
        QStringLiteral("Issue #781: Esc from banner-opened dialog must return focus to banner button (focus=%1)")
            .arg(describe_focus_item(window->activeFocusItem())));

    // Reopen from banner button via Space, deselect the missing folder (index 0) so only the
    // missing expert line is removed -> banner hides while top cleanup button stays visible,
    // and focus falls back cleanly to excludesTextArea even across the async scan.
    send_key(window, Qt::Key_Space);
    wait_until([&] { return is_open(dlg) && !dlg->property("loading").toBool(); }, 3000);
    settle_for_layout(window);
    QQuickItem* banner_missing_list = child_item(window, "cleanupMissingList");
    tab_to(window, [&] {
        QQuickItem* fi = window->activeFocusItem();
        return fi == banner_missing_list || (banner_missing_list && banner_missing_list->isAncestorOf(fi));
    });
    send_key(window, Qt::Key_Space);
    wait_until([&] { return dlg->property("selectedCount").toInt() == 1; }, 1000);
    const int scan_before = excl_page->property("missingScanCount").toInt();
    QObject* banner_confirm_act = child_object(window, "cleanupMissingConfirmAction");
    QMetaObject::invokeMethod(banner_confirm_act, "trigger");
    wait_until([&] {
        return is_closed(dlg)
            && excl_page->property("missingScanCount").toInt() > scan_before
            && !expert_notice->isVisible()
            && window->activeFocusItem() == text_area;
    }, 3000);
    SMOKE_CHECK3("M2", 55139,
        !expert_notice->isVisible(),
        cleanup_btn && cleanup_btn->isVisible(),
        window->activeFocusItem() == text_area,
        QStringLiteral("Issue #781: removing expert line must hide expert banner, keep top cleanup button, and focus excludesTextArea (focus=%1)")
            .arg(describe_focus_item(window->activeFocusItem())));

    // Reset draft and test the top cleanupMissingExcludesButton flow in Simple Mode.
    const int scan_before_reload = excl_page->property("missingScanCount").toInt();
    QMetaObject::invokeMethod(excl_page, "reloadFromDaemon");
    wait_until([&] {
        return !excl_page->property("dirty").toBool()
            && excl_page->property("missingScanCount").toInt() > scan_before_reload
            && cleanup_btn->isVisible()
            && expert_notice->isVisible();
    }, 3000);
    backend->setProperty("expert_mode", false);
    show_on_page(window, "backupExcludesEditPage", cleanup_btn);
    settle_for_layout(window);

    // Open dialog, verify items, layout invariants, and Esc focus return.
    SMOKE_CLICK("M2", 55105, window, cleanup_btn, "open cleanupMissingExcludesDialog");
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
    opts.lang = lang;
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
            lang == QLatin1String("de") ? QStringLiteral("Eintrag entfernen") : QStringLiteral("Remove 1 Entry"));
    });
    send_key(window, Qt::Key_Return);
    wait_until([&] { return is_closed(dlg); }, 1500);

    wait_until([&] { return excl_page->property("dirty").toBool(); }, 1000);
    const QStringList new_folders = excl_page->property("folders").toStringList();
    const QString new_lines = excl_page->property("excludesText").toString();
    SMOKE_CHECK3("M2", 55115,
        new_folders.size() == 2,
        !new_lines.contains(QLatin1String("missing_expert"))
            && new_lines.contains(QLatin1String("*.tmp"))
            && new_lines.contains(QLatin1String("node_modules")),
        excl_page->property("dirty").toBool(),
        "AC-M8-551-3(b): confirming must remove only selected missing expert line and keep deselected folder");
    wait_until([&] { return window->activeFocusItem() == cleanup_btn; }, 1000);
    SMOKE_CHECK("M2", 55116, window->activeFocusItem() == cleanup_btn,
        "AC-M8-551-3(d): confirming partial cleanup must return focus to cleanupMissingExcludesButton");

    // Reopen and remove the last remaining missing item (all checked) -> button hides, focus moves to addExcludeFolderButton.
    QQuickItem* add_btn = child_item(window, "addExcludeFolderButton");
    send_key(window, Qt::Key_Space);
    wait_until([&] { return is_open(dlg) && !dlg->property("loading").toBool(); }, 3000);
    QMetaObject::invokeMethod(confirm_act, "trigger");
    wait_until([&] { return is_closed(dlg); }, 1500);
    wait_until([&] { return !cleanup_btn->isVisible() && window->activeFocusItem() == add_btn; }, 2000);
    SMOKE_CHECK2("M2", 55118,
        !cleanup_btn->isVisible(),
        add_btn && window->activeFocusItem() == add_btn,
        QStringLiteral("AC-M8-551-3(d): removing all missing items must hide button and focus addExcludeFolderButton (focus=%1)")
            .arg(describe_focus_item(window->activeFocusItem())));

    // Issue #772 (1.6): After cleanup updates excludesTextArea via setExcludesText(), a lint
    // quick-fix and reloadFromDaemon() must both update excludesTextArea.text, clear the warning
    // banner, and never resurrect pre-fix or discarded text on subsequent typing.
    backend->setProperty("expert_mode", true);
    wait_until([&] { return text_area && text_area->isVisible(); }, 1500);
    SMOKE_CHECK("M2", 55123, text_area && text_area->isVisible(),
        "Issue #772-1.6: excludesTextArea must be visible in Expert Mode");
    text_area->forceActiveFocus(Qt::TabFocusReason);
    text_area->setProperty("text", QStringLiteral("HOME/cache\n*.tmp"));
    QQuickItem* lint_msg = child_item(window, "excludeLintWarningMessage");
    QObject* lint_fix_act = child_object(window, "applyLintSuggestionAction");
    wait_until([&] {
        return lint_msg && lint_msg->isVisible()
            && lint_fix_act && lint_fix_act->property("visible").toBool();
    }, 3000);
    SMOKE_CHECK2("M2", 55124,
        lint_msg && lint_msg->isVisible(),
        lint_fix_act && lint_fix_act->property("visible").toBool(),
        "Issue #772-1.6: lint warning banner and quick-fix action must appear for HOME/cache");
    QMetaObject::invokeMethod(lint_fix_act, "trigger");
    wait_until([&] {
        return text_area->property("text").toString().contains(QLatin1String("$HOME/cache"))
            && !lint_msg->isVisible();
    }, 3000);
    SMOKE_CHECK3("M2", 55125,
        text_area->property("text").toString() == QLatin1String("$HOME/cache\n*.tmp"),
        excl_page->property("excludesText").toString() == QLatin1String("$HOME/cache\n*.tmp"),
        !lint_msg->isVisible(),
        QStringLiteral("Issue #772-1.6: quick-fix must sync excludesTextArea.text and clear warning (area=%1, prop=%2)")
            .arg(text_area->property("text").toString(), excl_page->property("excludesText").toString()));

    text_area->forceActiveFocus(Qt::TabFocusReason);
    send_key(window, Qt::Key_NumberSign);
    wait_until([&] {
        return excl_page->property("excludesText").toString().contains(QLatin1Char('#'));
    }, 1000);
    SMOKE_CHECK("M2", 55126,
        excl_page->property("excludesText").toString().contains(QLatin1String("$HOME/cache")),
        "Issue #772-1.6: typing after quick-fix must not resurrect pre-fix HOME/cache");

    // Reloading from daemon (loadFromExcludesJson) must also update excludesTextArea.text.
    QMetaObject::invokeMethod(excl_page, "reloadFromDaemon");
    wait_until([&] { return !excl_page->property("dirty").toBool(); }, 1500);
    SMOKE_CHECK2("M2", 55127,
        text_area->property("text").toString() == excl_page->property("excludesText").toString(),
        !text_area->property("text").toString().contains(QLatin1String("$HOME/cache")),
        QStringLiteral("Issue #772-1.6: reloadFromDaemon must sync excludesTextArea.text (area=%1, prop=%2)")
            .arg(text_area->property("text").toString(), excl_page->property("excludesText").toString()));
    text_area->forceActiveFocus(Qt::TabFocusReason);
    send_key(window, Qt::Key_NumberSign);
    wait_until([&] {
        return excl_page->property("excludesText").toString().contains(QLatin1Char('#'));
    }, 1000);
    SMOKE_CHECK("M2", 55128,
        !excl_page->property("excludesText").toString().contains(QLatin1String("$HOME/cache")),
        "Issue #772-1.6: typing after reloadFromDaemon must not resurrect discarded draft");

    // Backup 1: unmounted/missing source folder -> no missing notices and cleanup controls hidden
    // (including missingExpertRulesNotice while Expert Mode stays active).
    // Reset draft on Backup 0 so navigation switches cleanly to Backup 1.
    QMetaObject::invokeMethod(excl_page, "reloadFromDaemon");
    wait_until([&] { return !excl_page->property("dirty").toBool(); }, 1000);
    open_excludes_for(bid1);
    wait_until([&] {
        QQuickItem* p = child_item(window, "backupExcludesEditPage");
        return p && p->property("backupId").toString() == bid1
            && p->property("missingScanCount").toInt() > 0;
    }, 3000);
    QQuickItem* unmounted_page = child_item(window, "backupExcludesEditPage");
    SMOKE_CHECK("M2", 55121,
        unmounted_page && unmounted_page->property("missingScanCount").toInt() > 0,
        "AC-M8-551-3(c): unmounted Backup 1 async scan must complete before asserting hidden controls");
    QQuickItem* unmounted_cleanup_btn = child_item(window, "cleanupMissingExcludesButton");
    QQuickItem* unmounted_notice0 = find_visual_child(window->contentItem(), QStringLiteral("missingExcludeFolderNotice_0"));
    QQuickItem* unmounted_expert_notice = child_item(window, "missingExpertRulesNotice");
    QObject* unmounted_expert_act = child_object(window, "cleanupMissingExpertRulesAction");
    settle_for_layout(window);
    SMOKE_CHECK2("M2", 55117,
        unmounted_cleanup_btn == nullptr || !unmounted_cleanup_btn->isVisible(),
        unmounted_notice0 == nullptr || !unmounted_notice0->isVisible(),
        "AC-M8-551-3(c): unmounted source must hide missing notices and cleanup button");
    SMOKE_CHECK2("M2", 55140,
        unmounted_expert_notice == nullptr || !unmounted_expert_notice->isVisible(),
        unmounted_expert_act == nullptr || !unmounted_expert_act->property("visible").toBool(),
        "AC-M8-551-3(c) / #781: unmounted source in Expert Mode must hide missingExpertRulesNotice and its action");

    smoke_finish("M2", warnings.get(), window, QString());
}

} // namespace kestic::smoke
