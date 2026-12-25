// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_common.h"

#include <QAccessible>

namespace kestic::smoke {

namespace {

struct PickerCtx {
    QQuickWindow* window;
    QQuickItem* excl_page;
    QQuickItem* add_btn;
    QQuickWindow* picker_win;
    QObject* picker_dlg;
    QQuickItem* folder_list;
    QStringList initial_folders;
    QString expected_parent;
    QString lang;
    QString out_path;
};

void picker_open_and_check_parent_excluded(PickerCtx& p) {
    QQuickWindow* window = p.window;
    const QString bid = backup_id_at(window, 0);
    SMOKE_CHECK("M2", 54920, !bid.isEmpty(), "no backup found in backupsModel");
    QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, bid));
    wait_until([&] { return child_item(window, "editExcludesRow") != nullptr; }, 2000);
    wait_until([&] { return !pages_moving(window); }, 2000);
    QQuickItem* excl_row = child_item(window, "editExcludesRow");
    QMetaObject::invokeMethod(window, "focusItemInPageStack", Q_ARG(QVariant, QVariant::fromValue<QObject*>(excl_row)));
    wait_until([&] { return window->activeFocusItem() == excl_row; }, 500);
    press_until(window, Qt::Key_Return, [&] { return child_item(window, "backupExcludesEditPage") != nullptr; }, 1000);

    p.excl_page = child_item(window, "backupExcludesEditPage");
    p.add_btn = child_item(window, "addExcludeFolderButton");
    p.picker_win = qobject_cast<QQuickWindow*>(child_object(window, "excludeFolderPickerDialog"));
    p.picker_dlg = p.picker_win;
    SMOKE_CHECK("M2", 54921, p.excl_page && p.add_btn && p.picker_win,
        "BackupExcludesEditPage controls missing for exclude picker check");
    wait_until([&] { return window->activeFocusItem() == p.add_btn; }, 1000);

    wait_until([&] { return p.excl_page->property("folders").toStringList().size() == 1; }, 2000);
    p.initial_folders = p.excl_page->property("folders").toStringList();
    send_key(window, Qt::Key_Space);
    wait_until([&] { return p.picker_win->isVisible() && !p.picker_dlg->property("loading").toBool(); }, 3000);
    SMOKE_CHECK("M2", 54922, p.picker_win->isVisible(), "excludeFolderPickerDialog did not open");
    p.picker_win->requestActivate();
    wait_until([&] { return p.picker_win->isActive(); }, 1000);

    p.folder_list = child_item(p.picker_win, "excludePickerFolderList");
    SMOKE_CHECK("M2", 54923, p.folder_list && p.folder_list->property("count").toInt() == 4,
        "AC-M8-549-1(b): 1-level listing must show 4 non-hidden dirs (alpha, already_excluded, beta, locked) and skip files/symlinks");
    wait_until([&] { return lookup<QQuickItem>(p.picker_win, "excludePickerCheck_1") != nullptr; }, 1000);
    QQuickItem* already_chk = lookup<QQuickItem>(p.picker_win, "excludePickerCheck_1");
    QQuickItem* already_status = lookup<QQuickItem>(p.picker_win, "excludePickerStatus_1");
    const QString expected_already = p.lang == QLatin1String("de")
        ? QStringLiteral("Bereits ausgeschlossen")
        : QStringLiteral("Already excluded");
    SMOKE_CHECK("M2", 54924,
        already_chk && !already_chk->property("enabled").toBool()
            && already_status && already_status->property("text").toString() == expected_already,
        "AC-M8-549-3(a): already-excluded folder checkbox must be disabled with hint text");

    tab_to(p.picker_win, [&] {
        return p.picker_win->activeFocusItem()
            && p.picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    SMOKE_CHECK("M2", 54933,
        p.picker_win->activeFocusItem() && p.picker_win->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0"),
        "AC-M8-549-4: Tab must reach excludePickerFolderList first row");
    send_key(p.picker_win, Qt::Key_Down);
    wait_until([&] { return p.folder_list->property("currentIndex").toInt() == 1; }, 1000);
    send_key(p.picker_win, Qt::Key_Return);
    wait_until([&] {
        return !p.picker_dlg->property("loading").toBool()
            && p.picker_dlg->property("currentDir").toString().endsWith(QLatin1String("/already_excluded"));
    }, 2000);
    wait_until([&] { return lookup<QQuickItem>(p.picker_win, "excludePickerCheck_0") != nullptr; }, 1000);
    QQuickItem* parent_chk = lookup<QQuickItem>(p.picker_win, "excludePickerCheck_0");
    QQuickItem* parent_status = lookup<QQuickItem>(p.picker_win, "excludePickerStatus_0");
    p.expected_parent = p.lang == QLatin1String("de")
        ? QStringLiteral("\u00dcbergeordneter Ordner ausgeschlossen")
        : QStringLiteral("Parent excluded");
    SMOKE_CHECK("M2", 54934,
        parent_chk && !parent_chk->property("enabled").toBool()
            && parent_status && parent_status->property("text").toString() == p.expected_parent,
        "AC-M8-549-3(a): parent-excluded child checkbox must be disabled with hint text");
    send_key(p.picker_win, Qt::Key_Up, Qt::AltModifier);
    wait_until([&] {
        return !p.picker_dlg->property("loading").toBool()
            && p.picker_dlg->property("currentDir").toString() == p.picker_dlg->property("rootDir").toString();
    }, 2000);
}

void picker_check_locked_hidden_and_breadcrumbs(PickerCtx& p) {
    QQuickWindow* pw = p.picker_win;
    tab_to(pw, [&] {
        return pw->activeFocusItem() && pw->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    for (int i = 0; i < 3; ++i) {
        send_key(pw, Qt::Key_Down);
    }
    wait_until([&] { return p.folder_list->property("currentIndex").toInt() == 3; }, 1000);
    SMOKE_CHECK("M2", 54935, lookup<QQuickItem>(pw, "excludePickerRow_3") != nullptr, "locked row missing");
    send_key(pw, Qt::Key_Return);
    wait_until([&] {
        QQuickItem* banner = lookup<QQuickItem>(pw, "excludePickerErrorBanner");
        return !p.picker_dlg->property("loading").toBool() && banner && banner->isVisible();
    }, 2000);
    QQuickItem* err_banner = lookup<QQuickItem>(pw, "excludePickerErrorBanner");
    SMOKE_CHECK("M2", 54936, err_banner && err_banner->isVisible() && !err_banner->property("plainText").toString().isEmpty(),
        "AC-M8-549-1(c): unreadable directory must show excludePickerErrorBanner");
    send_key(pw, Qt::Key_Up, Qt::AltModifier);
    wait_until([&] {
        return !p.picker_dlg->property("loading").toBool()
            && p.picker_dlg->property("currentDir").toString() == p.picker_dlg->property("rootDir").toString();
    }, 2000);

    QQuickItem* show_hidden_chk = lookup<QQuickItem>(pw, "excludePickerShowHiddenCheck");
    SMOKE_CHECK("M2", 54944, show_hidden_chk != nullptr, "excludePickerShowHiddenCheck missing");
    SMOKE_CLICK("M2", 54970, pw, show_hidden_chk, "click Show hidden folders");
    wait_until([&] { return p.folder_list->property("count").toInt() == 5; }, 1000);
    SMOKE_CHECK("M2", 54925, p.folder_list->property("count").toInt() == 5 && show_hidden_chk->property("checked").toBool(),
        "AC-M8-549-4: clicking Show hidden folders must show .hidden_dir");
    send_key(pw, Qt::Key_H, Qt::ControlModifier);
    wait_until([&] { return p.folder_list->property("count").toInt() == 4; }, 1000);
    SMOKE_CHECK("M2", 54945,
        p.folder_list->property("count").toInt() == 4 && !show_hidden_chk->property("checked").toBool(),
        "AC-M8-549-4: Ctrl+H after mouse toggle must uncheck excludePickerShowHiddenCheck");

    tab_to(pw, [&] {
        return pw->activeFocusItem() && pw->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    SMOKE_CHECK("M2", 54926, lookup<QQuickItem>(pw, "excludePickerRow_0") != nullptr, "alpha row missing");
    send_key(pw, Qt::Key_Return);
    wait_until([&] {
        return !p.picker_dlg->property("loading").toBool()
            && p.picker_dlg->property("currentDir").toString().endsWith(QLatin1String("/alpha"));
    }, 2000);
    tab_to(pw, [&] {
        return pw->activeFocusItem() && pw->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    SMOKE_CHECK("M2", 54937, lookup<QQuickItem>(pw, "excludePickerRow_0") != nullptr, "R&D row missing");
    send_key(pw, Qt::Key_Return);
    wait_until([&] {
        return !p.picker_dlg->property("loading").toBool()
            && p.picker_dlg->property("currentDir").toString().endsWith(QLatin1String("/R&D <b>x</b>"));
    }, 2000);
    QQuickItem* rnd_crumb = lookup<QQuickItem>(pw, "excludePickerCrumb_2");
    SMOKE_CHECK("M2", 54938, rnd_crumb != nullptr, "R&D breadcrumb missing");
    tab_to(pw, [&] {
        return pw->activeFocusItem() && pw->activeFocusItem()->objectName() == QLatin1String("excludePickerCrumb_0");
    });
    send_key(pw, Qt::Key_Space);
    const bool crumb_ok = wait_until([&] {
        return !p.picker_dlg->property("loading").toBool()
            && p.picker_dlg->property("currentDir").toString() == p.picker_dlg->property("rootDir").toString();
    }, 2000);
    SMOKE_CHECK("M2", 54942,
        crumb_ok && pw->activeFocusItem() && pw->activeFocusItem()->isEnabled()
            && pw->activeFocusItem()->objectName() == QLatin1String("excludePickerFilterField"),
        "AC-M8-549-4: activating breadcrumb must move focus to excludePickerFilterField");
}

void picker_check_selection_and_pruning(PickerCtx& p) {
    QQuickWindow* pw = p.picker_win;
    tab_to(pw, [&] {
        return pw->activeFocusItem() && pw->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    send_key(pw, Qt::Key_Return);
    wait_until([&] {
        return !p.picker_dlg->property("loading").toBool()
            && p.picker_dlg->property("currentDir").toString().endsWith(QLatin1String("/alpha"));
    }, 2000);
    tab_to(pw, [&] {
        return pw->activeFocusItem() && pw->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    send_key(pw, Qt::Key_Down);
    wait_until([&] { return p.folder_list->property("currentIndex").toInt() == 1; }, 1000);
    SMOKE_CHECK("M2", 54927, lookup<QQuickItem>(pw, "excludePickerRow_1") != nullptr, "sub_a row missing");
    send_key(pw, Qt::Key_Space);
    wait_until([&] { return p.picker_dlg->property("selectedCount").toInt() == 1; }, 1000);
    SMOKE_CHECK("M2", 54939,
        p.picker_dlg->property("selectedCount").toInt() == 1
            && p.picker_dlg->property("currentDir").toString().endsWith(QLatin1String("/alpha")),
        "AC-M8-549-4: Space on focused folder row must toggle selection without navigating");

    QQuickItem* sub_a_chk = lookup<QQuickItem>(pw, "excludePickerCheck_1");
    SMOKE_CHECK("M2", 54946, sub_a_chk != nullptr, "sub_a checkbox missing");
    SMOKE_CLICK("M2", 54947, pw, sub_a_chk, "click sub_a checkbox");
    const bool unchecked_ok = wait_until([&] {
        return p.picker_dlg->property("selectedCount").toInt() == 0 && !sub_a_chk->property("checked").toBool();
    }, 1000);
    SMOKE_CHECK("M2", 54948, unchecked_ok,
        "AC-M8-549-4: clicking checked sub_a checkbox must uncheck and decrement selectedCount");
    SMOKE_CLICK("M2", 54949, pw, sub_a_chk, "re-click sub_a checkbox");
    const bool rechecked_ok = wait_until([&] {
        return p.picker_dlg->property("selectedCount").toInt() == 1 && sub_a_chk->property("checked").toBool();
    }, 1000);
    SMOKE_CHECK("M2", 54950, rechecked_ok,
        "AC-M8-549-4: re-clicking sub_a checkbox must re-check and increment selectedCount");
    tab_to(pw, [&] {
        return pw->activeFocusItem() && pw->activeFocusItem()->objectName() == QLatin1String("excludePickerClearButton");
    });
    send_key(pw, Qt::Key_Space);
    const bool cleared_ok = wait_until([&] { return p.picker_dlg->property("selectedCount").toInt() == 0; }, 1000);
    QQuickItem* sub_a_chk_after = lookup<QQuickItem>(pw, "excludePickerCheck_1");
    SMOKE_CHECK("M2", 54943,
        cleared_ok && sub_a_chk_after && !sub_a_chk_after->property("checked").toBool()
            && pw->activeFocusItem() && pw->activeFocusItem()->isEnabled()
            && pw->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_1"),
        "AC-M8-549-4: Clear Selection after mouse check must uncheck box and keep focus on enabled row");

    tab_to(pw, [&] {
        return pw->activeFocusItem() && pw->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_1");
    });
    send_key(pw, Qt::Key_Space);
    wait_until([&] { return p.picker_dlg->property("selectedCount").toInt() == 1; }, 1000);

    send_key(pw, Qt::Key_Up, Qt::AltModifier);
    wait_until([&] {
        return !p.picker_dlg->property("loading").toBool()
            && p.picker_dlg->property("currentDir").toString() == p.picker_dlg->property("rootDir").toString();
    }, 2000);
    wait_until([&] { return lookup<QQuickItem>(pw, "excludePickerCheck_0") != nullptr; }, 1000);
    QQuickItem* alpha_partial_chk = lookup<QQuickItem>(pw, "excludePickerCheck_0");
    SMOKE_CHECK("M2", 61001,
        alpha_partial_chk && alpha_partial_chk->property("checkState").toInt() == Qt::PartiallyChecked,
        "Issue #610(2a): parent alpha with pending child sub_a must show Qt::PartiallyChecked");
    tab_to(pw, [&] {
        return pw->activeFocusItem() && pw->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    send_key(pw, Qt::Key_Space);
    const bool pruned_ok = wait_until([&] {
        return p.picker_dlg->property("selectedCount").toInt() == 1
            && p.picker_dlg->property("selectedList").toStringList().size() == 1
            && p.picker_dlg->property("selectedList").toStringList().constFirst().endsWith(QLatin1String("/alpha"))
            && alpha_partial_chk->property("checkState").toInt() == Qt::Checked;
    }, 1000);
    SMOKE_CHECK("M2", 54973, pruned_ok,
        "AC-M8-549-3(b): selecting parent alpha must prune already-pending child sub_a");

    send_key(pw, Qt::Key_Return);
    wait_until([&] {
        return !p.picker_dlg->property("loading").toBool()
            && p.picker_dlg->property("currentDir").toString().endsWith(QLatin1String("/alpha"));
    }, 2000);
    wait_until([&] { return lookup<QQuickItem>(pw, "excludePickerCheck_1") != nullptr; }, 1000);
    QQuickItem* pending_parent_chk = lookup<QQuickItem>(pw, "excludePickerCheck_1");
    QQuickItem* pending_parent_status = lookup<QQuickItem>(pw, "excludePickerStatus_1");
    SMOKE_CHECK("M2", 54974,
        pending_parent_chk && !pending_parent_chk->property("enabled").toBool()
            && pending_parent_status && pending_parent_status->property("text").toString() == p.expected_parent,
        "AC-M8-549-3(a): child of pending parent selection must be disabled with Parent excluded hint");

    tab_to(pw, [&] {
        return pw->activeFocusItem() && pw->activeFocusItem()->objectName() == QLatin1String("excludePickerClearButton");
    });
    send_key(pw, Qt::Key_Return);
    const bool reenabled_ok = wait_until([&] {
        QQuickItem* chk = lookup<QQuickItem>(pw, "excludePickerCheck_1");
        return !p.picker_dlg->property("loading").toBool()
            && p.picker_dlg->property("selectedCount").toInt() == 0
            && chk && chk->property("enabled").toBool();
    }, 2000);
    SMOKE_CHECK("M2", 54976, reenabled_ok,
        "AC-M8-549-3: Clear Selection while viewing pending parent folder must re-enable children");
}

void picker_check_cross_folder_resize_and_confirm(PickerCtx& p) {
    QQuickWindow* pw = p.picker_win;
    tab_to(pw, [&] {
        return pw->activeFocusItem() && pw->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    send_key(pw, Qt::Key_Down);
    wait_until([&] { return p.folder_list->property("currentIndex").toInt() == 1; }, 1000);
    send_key(pw, Qt::Key_Space);
    wait_until([&] { return p.picker_dlg->property("selectedCount").toInt() == 1; }, 1000);

    send_key(pw, Qt::Key_Up, Qt::AltModifier);
    wait_until([&] {
        return !p.picker_dlg->property("loading").toBool()
            && p.picker_dlg->property("currentDir").toString() == p.picker_dlg->property("rootDir").toString();
    }, 2000);
    send_key(pw, Qt::Key_Backspace);
    QCoreApplication::processEvents();
    SMOKE_CHECK("M2", 54928,
        p.picker_dlg->property("currentDir").toString() == p.picker_dlg->property("rootDir").toString(),
        "AC-M8-549-1(a): Backspace at scoped sourcePath root must stay at root");

    tab_to(pw, [&] {
        return pw->activeFocusItem() && pw->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    send_key(pw, Qt::Key_Down);
    send_key(pw, Qt::Key_Down);
    wait_until([&] { return p.folder_list->property("currentIndex").toInt() == 2; }, 1000);
    SMOKE_CHECK("M2", 54929, lookup<QQuickItem>(pw, "excludePickerRow_2") != nullptr, "beta row missing");
    send_key(pw, Qt::Key_Return);
    wait_until([&] {
        return !p.picker_dlg->property("loading").toBool()
            && p.picker_dlg->property("currentDir").toString().endsWith(QLatin1String("/beta"));
    }, 2000);
    tab_to(pw, [&] {
        return pw->activeFocusItem() && pw->activeFocusItem()->objectName() == QLatin1String("excludePickerRow_0");
    });
    SMOKE_CHECK("M2", 54930, lookup<QQuickItem>(pw, "excludePickerRow_0") != nullptr, "sub_b row missing");
    send_key(pw, Qt::Key_Space);
    wait_until([&] { return p.picker_dlg->property("selectedCount").toInt() == 2; }, 1000);

    if (!p.out_path.isEmpty()) {
        QCoreApplication::processEvents();
        SMOKE_CHECK("M2", 54971, save_screenshot(pw, p.out_path), "save exclude picker screenshot");
    }

    const qreal initial_list_w = p.folder_list->width();
    const qreal initial_list_h = p.folder_list->height();
    pw->resize(pw->width() + 300, pw->height() + 250);
    const bool resized_ok = wait_until([&] {
        return p.folder_list->width() >= initial_list_w + 250.0
            && p.folder_list->height() >= initial_list_h + 200.0;
    }, 2000);
    SMOKE_CHECK("M2", 54972, resized_ok,
        "AC-M8-549-4: folder list must grow proportionally when ExcludeFolderPickerDialog is resized");
    if (!p.out_path.isEmpty()) {
        QString resized_path = p.out_path;
        resized_path.replace(QLatin1String(".png"), QLatin1String("-resized.png"));
        QCoreApplication::processEvents();
        SMOKE_CHECK("M2", 54975, save_screenshot(pw, resized_path), "save resized exclude picker screenshot");
    }

    QQuickItem* confirm_btn = child_item(pw, "excludePickerConfirmAction");
    SMOKE_CHECK("M2", 54931, confirm_btn && confirm_btn->isEnabled(),
        "excludePickerConfirmAction must be enabled with 2 selected folders");
    tab_to(pw, [&] { return pw->activeFocusItem() == confirm_btn; });
    send_key(pw, Qt::Key_Return);
    wait_until([&] { return !pw->isVisible(); }, 2000);
    wait_until([&] { return p.excl_page->property("folders").toStringList().size() == p.initial_folders.size() + 2; }, 2000);
    const QStringList after_select = p.excl_page->property("folders").toStringList();
    SMOKE_CHECK("M2", 54932,
        after_select.size() == p.initial_folders.size() + 2,
        "AC-M8-549-4(b): confirming ExcludeFolderPickerDialog must add both cross-folder selections");
    wait_until([&] { return p.window->activeFocusItem() == p.add_btn; }, 1000);
    SMOKE_CHECK("M2", 54940, p.window->activeFocusItem() == p.add_btn,
        "AC-M8-549-4(c): confirming ExcludeFolderPickerDialog must restore focus to addExcludeFolderButton");
}

void picker_check_reopen_partial_prune_and_esc(PickerCtx& p) {
    QQuickWindow* window = p.window;
    QQuickWindow* pw = p.picker_win;
    QQuickItem* confirm_btn = child_item(pw, "excludePickerConfirmAction");

    send_key(window, Qt::Key_Space);
    wait_until([&] { return pw->isVisible() && !p.picker_dlg->property("loading").toBool(); }, 2000);
    pw->requestActivate();
    wait_until([&] { return pw->isActive(); }, 1000);
    wait_until([&] { return lookup<QQuickItem>(pw, "excludePickerCheck_0") != nullptr; }, 1000);
    QQuickItem* saved_alpha_row = lookup<QQuickItem>(pw, "excludePickerRow_0");
    QQuickItem* saved_alpha_chk = lookup<QQuickItem>(pw, "excludePickerCheck_0");
    QQuickItem* saved_beta_chk = lookup<QQuickItem>(pw, "excludePickerCheck_2");
    const QString expected_partial = p.lang == QLatin1String("de")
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
    SMOKE_CLICK("M2", 61006, pw, saved_alpha_chk, "click partially-checked alpha checkbox");
    wait_until([&] { return p.picker_dlg->property("selectedCount").toInt() == 1; }, 1000);
    SMOKE_CHECK("M2", 61003,
        saved_alpha_chk->property("checkState").toInt() == Qt::Checked,
        "Issue #610(2b): clicking partially-checked alpha must transition it to Qt::Checked");
    tab_to(pw, [&] { return pw->activeFocusItem() == confirm_btn; });
    send_key(pw, Qt::Key_Return);
    wait_until([&] { return !pw->isVisible(); }, 2000);
    wait_until([&] {
        const QStringList folders = p.excl_page->property("folders").toStringList();
        const bool has_alpha = std::any_of(folders.cbegin(), folders.cend(), [](const QString& f) {
            return f.endsWith(QLatin1String("/alpha"));
        });
        const bool has_sub_a = std::any_of(folders.cbegin(), folders.cend(), [](const QString& f) {
            return f.endsWith(QLatin1String("/alpha/sub_a"));
        });
        return has_alpha && !has_sub_a;
    }, 2000);
    const QStringList after_parent_prune = p.excl_page->property("folders").toStringList();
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

    wait_until([&] { return window->activeFocusItem() == p.add_btn; }, 1000);
    send_key(window, Qt::Key_Space);
    wait_until([&] { return pw->isVisible() && !p.picker_dlg->property("loading").toBool(); }, 2000);
    pw->requestActivate();
    wait_until([&] { return pw->isActive(); }, 1000);
    send_key(pw, Qt::Key_Escape);
    wait_until([&] { return !pw->isVisible(); }, 2000);
    wait_until([&] { return window->activeFocusItem() == p.add_btn; }, 1000);
    SMOKE_CHECK("M2", 54941, window->activeFocusItem() == p.add_btn,
        "AC-M8-549-4(c): Esc on ExcludeFolderPickerDialog must restore focus to addExcludeFolderButton");
}

} // namespace

void scene_exclude_picker(const M2Scene& s) {
    PickerCtx p {s.window, nullptr, nullptr, nullptr, nullptr, nullptr, {}, {}, s.lang, s.out_path};
    picker_open_and_check_parent_excluded(p);
    if (g_smoke_failed) return;
    picker_check_locked_hidden_and_breadcrumbs(p);
    if (g_smoke_failed) return;
    picker_check_selection_and_pruning(p);
    if (g_smoke_failed) return;
    picker_check_cross_folder_resize_and_confirm(p);
    if (g_smoke_failed) return;
    picker_check_reopen_partial_prune_and_esc(p);
    if (g_smoke_failed) return;
    smoke_finish("M2", s.warnings.get(), s.window, QString());
}

} // namespace kestic::smoke
