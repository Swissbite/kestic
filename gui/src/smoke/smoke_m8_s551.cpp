// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_layout_invariants.h"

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

    // Backup 1: unmounted/missing source folder -> no missing notices and cleanup button hidden.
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
    settle_for_layout(window);
    SMOKE_CHECK2("M2", 55117,
        unmounted_cleanup_btn == nullptr || !unmounted_cleanup_btn->isVisible(),
        unmounted_notice0 == nullptr || !unmounted_notice0->isVisible(),
        "AC-M8-551-3(c): unmounted source must hide missing notices and cleanup button");

    smoke_finish("M2", warnings.get(), window, QString());
}

} // namespace kestic::smoke
