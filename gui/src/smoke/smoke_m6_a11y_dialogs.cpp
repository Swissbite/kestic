// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S41 smoke scenes on dialogs and forms: the focus in each dialog and assistant step, Escape
// on every popup, the restore dialog by keyboard and the errors of form fields. Each scene visits
// all of its cases and fails once with the full list of what it found. The Rust tests are in
// `daemon/tests/m6_s41_gui_smoke.rs`.

#include "src/smoke/smoke_m6_a11y.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include <QAbstractItemModel>
#include <QDir>
#include <QPointer>
#include <QQmlProperty>
#include <QVariantList>
#include <qsignalspy.h>
#include <cstdio>
#include <functional>

namespace kestic::smoke {

namespace {

using namespace a11y;
using m3::loc;

// Prints each finding of a scene and fails with `code` when there is one.
int report(int code, const char* what, const QStringList& found) {
    for (const QString& f : found) {
        std::fprintf(stderr, "M6-S41 %s: %s\n", what, qPrintable(f));
    }
    CHECK(code, found.isEmpty(), what);
    return 0;
}

QString describe(QQuickItem* item) {
    if (!item) {
        return QStringLiteral("nothing");
    }
    const QString name = name_of(item);
    return QStringLiteral("%1 \"%2\" (%3)")
        .arg(item->objectName(), name, QString::fromLatin1(item->metaObject()->className()));
}

// The open popup called `name`, once it finished opening (nullptr after 3 s).
QObject* wait_open(QQuickWindow* w, const char* name) {
    QObject* popup = nullptr;
    wait_until([&] {
        finish_incubation(w);
        popup = lookup<QObject>(w, name);
        return is_open(popup);
    }, 3000);
    return is_open(popup) ? popup : nullptr;
}

// Presses Space on `opener` the way a user does after tabbing to it.
void press_on(QQuickWindow* w, QQuickItem* opener) {
    w->requestActivate();
    settle(w);
    wait_until([&] {
        opener->forceActiveFocus(Qt::TabFocusReason);
        return opener->hasActiveFocus();
    }, 2000);
    send_key(w, Qt::Key_Space, Qt::NoModifier, QStringLiteral(" "));
}

// Whether `item` is a control inside `popup` that Tab reaches, or a row of such a list.
bool in_tab_stop(QQuickItem* item, QObject* popup) {
    if (!item || !inside(item, popup)) {
        return false;
    }
    for (QQuickItem* it = item; it && inside(it, popup); it = it->parentItem()) {
        if (it->activeFocusOnTab() || it->inherits("QQuickItemView")) {
            return true;
        }
    }
    return false;
}

// The focus checks of one dialog: what it found under (a), (b) and (c) of AC-M6-41-4.
struct DialogFindings {
    QStringList inside;
    QStringList cancel;
    QStringList back;
};

// One dialog of AC-M6-41-4: the page it opens on, the control that opens it and the dialog.
struct DialogCase {
    QString label;
    std::function<void()> go;
    std::function<QQuickItem*()> opener;
    const char* dialog;
    bool destructive;
    // The action of the menu `opener` opens that opens the dialog (nullptr: `opener` opens it).
    const char* menu_action = nullptr;
    // Undoes what `go` changed once the dialog closed.
    std::function<void()> done = [] {};
};

// The overflow button ⋮ of the actions of the top page.
QQuickItem* overflow_button(QQuickWindow* w) {
    QQuickItem* page = top_page(w);
    if (!page) {
        return nullptr;
    }
    const QRectF column = page->mapRectToScene(QRectF(0.0, 0.0, page->width(), page->height()));
    QList<QQuickItem*> items;
    collect_visual_descendants(w->contentItem(), items);
    for (QQuickItem* it : std::as_const(items)) {
        const QPointF at = it->mapToScene(QPointF(it->width() / 2.0, 0));
        if (it->isVisible() && it->inherits("QQuickAbstractButton") && at.x() > column.left()
            && at.x() < column.right()
            && QQmlProperty::read(it, QStringLiteral("icon.name")).toString() == QLatin1String("overflow-menu-symbolic")) {
            return it;
        }
    }
    return nullptr;
}

// Chooses the item of the open menu of `button` that triggers the action `action` by keyboard.
bool choose_in_menu(QQuickWindow* w, QQuickItem* button, const char* action) {
    QObject* menu = button->property("menu").value<QObject*>();
    if (!menu && button->objectName() == QLatin1String("mainMenuButton")) {
        menu = lookup<QObject>(w, "hamburgerMenu");
    }
    if (!wait_until([&] { return is_open(menu); }, 3000)) {
        return false;
    }
    QQuickItem* popup_item = menu->property("contentItem").value<QQuickItem*>();
    QList<QQuickItem*> items;
    collect_visual_descendants(popup_item, items);
    for (QQuickItem* it : std::as_const(items)) {
        auto* act = it->property("action").value<QObject*>();
        if (act && act->objectName() == QLatin1String(action) && it->isVisible()) {
            it->forceActiveFocus(Qt::TabFocusReason);
            wait_until([&] { return it->hasActiveFocus(); }, 1000);
            send_key(w, Qt::Key_Return);
            return true;
        }
    }
    return false;
}

// Checks the dialog of `c` on the page already shown.
void check_open_dialog(QQuickWindow* w, const QString& lang, const DialogCase& c, DialogFindings& f) {
    QQuickItem* opener = c.opener();
    if (!opener || !opener->isVisible() || !opener->isEnabled()) {
        f.inside << QStringLiteral("%1: no enabled control opens %2").arg(c.label, QString::fromLatin1(c.dialog));
        return;
    }
    press_on(w, opener);
    if (c.menu_action && !choose_in_menu(w, opener, c.menu_action)) {
        f.inside << QStringLiteral("%1: the menu offers no %2").arg(c.label, QString::fromLatin1(c.menu_action));
        return;
    }
    QObject* dlg = wait_open(w, c.dialog);
    if (!dlg) {
        f.inside << QStringLiteral("%1: %2 did not open").arg(c.label, QString::fromLatin1(c.dialog));
        return;
    }
    wait_until([&] { return in_tab_stop(focused(w), dlg); }, 1000);
    QQuickItem* now = focused(w);
    if (!in_tab_stop(now, dlg)) {
        f.inside << QStringLiteral("%1: the focus is on %2").arg(c.label, describe(now));
    }
    if (c.destructive && name_of(now) != loc(lang, "Cancel", "Abbrechen")) {
        f.cancel << QStringLiteral("%1: the focus is on %2").arg(c.label, describe(now));
    }
    if (w->property("narrowMode").toBool() && dlg->property("width").toDouble() > w->width() + 1.0) {
        f.inside << QStringLiteral("%1: narrow dialog width %2 exceeds window width %3")
                        .arg(c.label)
                        .arg(dlg->property("width").toDouble())
                        .arg(w->width());
    }
    if (auto* footer = dlg->property("footer").value<QQuickItem*>()) {
        const qreal footer_left = footer->mapToScene(QPointF(0, 0)).x();
        const qreal footer_right = footer->mapToScene(QPointF(footer->width(), 0)).x();
        const qreal footer_bottom = footer->mapToScene(QPointF(0, footer->height())).y();
        QList<QQuickItem*> footer_items;
        collect_visual_descendants(footer, footer_items);
        for (QQuickItem* it : std::as_const(footer_items)) {
            if (!it->isVisible() || !it->inherits("QQuickAbstractButton")) {
                continue;
            }
            const QPointF btn_pos = it->mapToScene(QPointF(0, 0));
            const qreal btn_left = btn_pos.x();
            const qreal btn_right = btn_left + it->width();
            const qreal btn_bottom = btn_pos.y() + it->height();
            if (btn_left < footer_left - 1.0 || btn_right > footer_right + 1.0 || btn_bottom > footer_bottom + 1.0) {
                f.inside << QStringLiteral("%1: footer button «%2» overflows footer (%3..%4, bottom %5 vs %6..%7, bottom %8)")
                                .arg(c.label, it->property("text").toString())
                                .arg(btn_left).arg(btn_right).arg(btn_bottom)
                                .arg(footer_left).arg(footer_right).arg(footer_bottom);
            }
        }
    }
    send_key(w, Qt::Key_Escape);
    if (!wait_until([&] { return is_closed(dlg); }, 3000)) {
        f.back << QStringLiteral("%1: Escape left %2 open").arg(c.label, QString::fromLatin1(c.dialog));
        QMetaObject::invokeMethod(dlg, "close");
        return;
    }
    if (!wait_until([&] { return inside(focused(w), opener); }, 1000)) {
        f.back << QStringLiteral("%1: the focus went to %2").arg(c.label, describe(focused(w)));
    }
    settle(w);
}

// Opens the dialog of `c` from its page, checks it and undoes what opening it changed.
void check_dialog(QQuickWindow* w, const QString& lang, const DialogCase& c, DialogFindings& f) {
    c.go();
    check_open_dialog(w, lang, c, f);
    c.done();
}

// The step of the assistant `wizard` shows: (a) of AC-M6-41-4 for the focus, (d) for the name of
// its progress.
void check_step(QQuickWindow* w, const QString& lang, const char* wizard, int step, int steps, QStringList& focus,
    QStringList& progress) {
    settle(w);
    QObject* wiz = lookup<QObject>(w, wizard);
    wait_until([&] {
        QQuickItem* now = focused(w);
        return wiz && now && inside(now, wiz) && now->activeFocusOnTab();
    }, 1000);
    const QString where = QStringLiteral("%1 step %2").arg(QString::fromLatin1(wizard)).arg(step);
    QQuickItem* now = focused(w);
    if (!wiz || !now || !inside(now, wiz) || !now->activeFocusOnTab()) {
        focus << QStringLiteral("%1: the focus is on %2").arg(where, describe(now));
    }
    QQuickItem* bar = wiz ? child_item(wiz, "wizardProgressBar") : nullptr;
    const QString expected = loc(lang, "Step %1 of %2", "Schritt %1 von %2")
                                 .arg(step)
                                 .arg(steps);
    if (!bar || (name_of(bar) != expected && !name_of(bar).startsWith(expected + QStringLiteral(" · ")))) {
        progress << QStringLiteral("%1: the progress is named \"%2\", not \"%3\"")
                        .arg(where, bar ? name_of(bar) : QStringLiteral("(none)"), expected);
    }
}

// The backup «Home», the destination «NAS» and the run of «Home».
struct Ids {
    QString home;
    QString nas;
    QString spare;
};

// The dialogs of AC-M6-41-4 with the way to each; `ids` names «Home», «NAS» and «Spare».
QList<DialogCase> dialog_cases(QQuickWindow* w, const Ids& ids) {
    const auto spare_detail = [w, ids] { call(w, "openDestinationDetailById", { ids.spare }); };
    const auto backup_detail = [w, ids] { call(w, "openBackupDetailById", { ids.home }); };
    const auto dest_detail = [w, ids] { call(w, "openDestinationDetailById", { ids.nas }); };
    const auto retention = [w, ids] { call(w, "openBackupRetentionPage", { ids.home }); };
    const auto item = [w](const char* name) { return [w, name] { return lookup(w, name); }; };
    const auto more = [w] { return [w] { return overflow_button(w); }; };
    const auto action = [w](const char* name) { return [w, name] { return action_button(w, QString::fromLatin1(name)); }; };
    // Sets `property` of the top page once it is `page`.
    const auto set_on_page = [w](const char* page, const char* property, const QVariant& value) {
        QQuickItem* top = nullptr;
        wait_until([&] { return (top = top_page(w)) && top->objectName() == QLatin1String(page); }, 3000);
        if (top) {
            top->setProperty(property, value);
        }
        settle(w);
    };
    const auto source_page = [w, ids, set_on_page] {
        call(w, "openBackupSourcePage", { ids.home });
        set_on_page("backupSourceEditPage", "sourcePath", QStringLiteral("/srv/elsewhere"));
    };
    const auto source_back = [w] {
        if (QQuickItem* top = top_page(w)) {
            QMetaObject::invokeMethod(top, "reloadFromDaemon");
        }
        settle(w);
    };
    return {
        { QStringLiteral("rename"), backup_detail, more(), "renameBackupDialog", false, "backupDetailRenameAction" },
        { QStringLiteral("show command"), backup_detail, more(), "showCommandDialog", false,
            "backupDetailShowCommandAction" },
        { QStringLiteral("remove backup"), backup_detail, more(), "removeBackupDialog", true,
            "backupDetailRemoveAction" },
        { QStringLiteral("update password"), dest_detail, more(), "updatePasswordDialog", false,
            "destUpdatePasswordAction" },
        { QStringLiteral("remove destination"), spare_detail, more(), "removeDestinationDialog", true,
            "destRemoveAction" },
        { QStringLiteral("retention examples"), retention, item("countRulesHelpButton"), "retentionExamplesDialog",
            false },
        { QStringLiteral("run command"),
            [w] {
                call(w, "openRunDetailById", { run_id_at(w, 0) });
                wait_until([&] { return lookup(w, "runDetailPage") != nullptr; }, 5000);
                settle(w);
            },
            more(), "showCommandDialog", false, "runDetailShowCommandAction" },
        { QStringLiteral("timeline list"), retention, item("retentionTimelineListButton"),
            "retentionTimelineListDialog", false },
        { QStringLiteral("expert mode"), [w, ids] { call(w, "openBackupExcludesPage", { ids.home }); },
            item("enableExpertModeAction"), "enableExpertModeDialog", false },
        { QStringLiteral("switch destination"),
            [w, ids, set_on_page] {
                call(w, "openBackupReassignPage", { ids.home });
                set_on_page("backupReassignPage", "selectedDestId", ids.spare);
            },
            action("switchDestinationAction"), "confirmReassignDialog", false },
        { QStringLiteral("clean up"),
            [w, ids, set_on_page] {
                call(w, "openDestinationMaintenancePage", { ids.nas });
                set_on_page("destinationMaintenancePage", "pruneKind", QStringLiteral("daily"));
            },
            action("saveMaintenanceAction"), "pruneConfirmDialog", true, nullptr,
            [w] {
                if (QQuickItem* top = top_page(w)) {
                    QMetaObject::invokeMethod(top, "loadFromSaved", Q_ARG(QVariant, top->property("savedMaintenanceJson")));
                }
                settle(w);
            } },
        { QStringLiteral("change source"), source_page, action("saveSourceAction"), "confirmChangeSourceDialog",
            false },
        { QStringLiteral("unsaved source"), [] {}, action("closeSourceAction"), "unsavedSourceDialog", true, nullptr,
            source_back },
        { QStringLiteral("export diagnostics"), [w] { switch_tab(w, 0); }, item("mainMenuButton"),
            "diagnosticExportDialog", false, "exportDiagnosticsAction" },
    };
}

// A shown button of the footer of a dialog: its text, role in the button box, top and left edge.
struct FooterButton {
    QString text;
    int role;
    qreal left;
    qreal top;
    QQuickItem* item;
};

// The shown buttons of the footer of `dialog` that have a role, in reading order (top to
// bottom when wrapped, left to right on a row).
QList<FooterButton> footer_buttons(QObject* dialog) {
    QList<FooterButton> found;
    auto* footer = dialog->property("footer").value<QQuickItem*>();
    QList<QQuickItem*> items;
    if (footer) {
        collect_visual_descendants(footer, items);
    }
    for (QQuickItem* it : std::as_const(items)) {
        if (!it->isVisible() || !it->inherits("QQuickAbstractButton")) {
            continue;
        }
        for (QObject* child : it->children()) {
            if (child->inherits("QQuickDialogButtonBoxAttached")) {
                const QPointF pos = it->mapToScene(QPointF(0, 0));
                found.append({ it->property("text").toString(), child->property("buttonRole").toInt(),
                    pos.x(), pos.y(), it });
            }
        }
    }
    std::sort(found.begin(), found.end(), [](const FooterButton& a, const FooterButton& b) {
        if (std::abs(a.top - b.top) >= 1.0) {
            return a.top < b.top;
        }
        return a.left < b.left;
    });
    return found;
}

// The first shown footer button of `dialog` with `role`, or nullptr.
QQuickItem* footer_button(QObject* dialog, int role) {
    const QList<FooterButton> buttons = footer_buttons(dialog);
    for (const FooterButton& b : buttons) {
        if (b.role == role) {
            return b.item;
        }
    }
    return nullptr;
}

// (a) A click on a confirming button leaves the
// dialog open for its action.
void check_confirm_stays_open(QQuickWindow* w, QObject* shown_command, QStringList& found) {
    constexpr int accept_role = 0;
    QQuickItem* confirm = footer_button(shown_command, accept_role);
    if (confirm == nullptr || !click_ui_item(w, confirm, "confirming button")) {
        found << QStringLiteral("the dialog showing a command has no confirming button to click");
    } else {
        settle(w);
        if (!is_open(shown_command)) {
            found << QStringLiteral("(a) a click on a confirming button closed the dialog");
        }
    }
}

// (b) A click on «Cancel» in the open question `quit` rejects it once.
void check_cancel_rejects_once(QQuickWindow* w, QObject* quit, QStringList& found) {
    constexpr int reject_role = 1;
    const QMetaObject* quit_meta = quit->metaObject();
    QSignalSpy rejections(quit, quit_meta->method(quit_meta->indexOfSignal("rejected()")));
    QQuickItem* cancel = footer_button(quit, reject_role);
    if (cancel == nullptr || !click_ui_item(w, cancel, "cancel button")) {
        found << QStringLiteral("the question before quitting has no «Cancel» to click");
    } else {
        wait_until([&] { return is_closed(quit); }, 3000);
        if (rejections.count() != 1) {
            found << QStringLiteral("(b) «Cancel» rejected the dialog %1 times").arg(rejections.count());
        }
    }
}

// The button box of the footer of `dialog`, or nullptr.
QObject* footer_box(QObject* dialog) {
    auto* footer = dialog->property("footer").value<QQuickItem*>();
    QList<QQuickItem*> items;
    if (footer) {
        collect_visual_descendants(footer, items);
    }
    for (QQuickItem* it : std::as_const(items)) {
        if (it->inherits("QQuickDialogButtonBox")) {
            return it;
        }
    }
    return nullptr;
}

// What AC-M6-40-11 found: (a) a button without a role, (b) the order on a platform that puts
// the confirming button first, (c) the order on one that puts it last.
struct OrderFindings {
    QStringList cancel_default;
    QStringList roles;
    QStringList confirm_first;
    QStringList confirm_last;
};

// AC-M6-40-11 (b): «Cancel» holds the focus of the question `dialog` that just opened.
void check_cancel_focus(QQuickWindow* w, const QString& lang, QObject* dialog, const QString& label, QStringList& found) {
    wait_until([&] { return in_tab_stop(focused(w), dialog); }, 1000);
    if (name_of(focused(w)) != loc(lang, "Cancel", "Abbrechen")) {
        found << QStringLiteral("%1: the focus is on %2").arg(label, describe(focused(w)));
    }
}

// AC-M6-40-11 (b): a click on «Cancel» of the open question `dialog` rejects it once and closes it.
void check_cancel_press(QQuickWindow* w, QObject* dialog, const QString& label, QStringList& found) {
    const QMetaObject* meta = dialog->metaObject();
    QSignalSpy rejected(dialog, meta->method(meta->indexOfSignal("rejected()")));
    QQuickItem* cancel = footer_button(dialog, 1);
    if (!cancel) {
        found << QStringLiteral("%1: no «Cancel» is shown").arg(label);
        return;
    }
    if (!click_ui_item(w, cancel, "cancel button") || !wait_until([&] { return is_closed(dialog); }, 3000)) {
        found << QStringLiteral("%1: a click on «Cancel» left the dialog open").arg(label);
        return;
    }
    if (rejected.count() != 1) {
        found << QStringLiteral("%1: a click on «Cancel» rejected the dialog %2 times").arg(label).arg(rejected.count());
    }
}

// A dialog that opens from the code of a page, not from a control.
struct DirectCase {
    QString label;
    // Brings up the page of the dialog and returns the window it lies in (nullptr: not reachable).
    std::function<QQuickWindow*()> go;
    const char* dialog;
    // The question removes or discards something, so «Cancel» is its default button.
    bool destructive;
    std::function<void()> done = [] {};
};

// The settings window opened like the menu does.
QQuickWindow* settings_window(QQuickWindow* w) {
    QQuickWindow* sw = open_settings(w);
    if (sw) {
        settle(sw);
    }
    return sw;
}

// Opens the dialog of `c`, checks it with `check` and closes it again.
void visit_direct(const DirectCase& c, const std::function<void(QQuickWindow*, QObject*)>& check, QStringList& missing) {
    QQuickWindow* win = c.go();
    QObject* dlg = win ? lookup<QObject>(win, c.dialog) : nullptr;
    if (!dlg) {
        missing << QStringLiteral("%1: %2 is not reachable").arg(c.label, QString::fromLatin1(c.dialog));
        c.done();
        return;
    }
    QMetaObject::invokeMethod(dlg, "open");
    if (wait_open(win, c.dialog)) {
        settle(win);
        check(win, dlg);
        QMetaObject::invokeMethod(dlg, "close");
        wait_until([&] { return is_closed(dlg); }, 3000);
    } else {
        missing << QStringLiteral("%1: %2 did not open").arg(c.label, QString::fromLatin1(c.dialog));
    }
    c.done();
}

// The dialogs that open from the code of a page.
QList<DirectCase> direct_cases(QQuickWindow* w, const Ids& ids) {
    const auto main_window = [w] { return w; };
    const auto close_layer = [w] { call(w, "closeWizardLayer"); };
    return {
        { QStringLiteral("run conditions"), main_window, "conditionOverrideDialog", true },
        { QStringLiteral("unsaved tab"), main_window, "unsavedTabSwitchDialog", true },
        { QStringLiteral("remove retention"),
            [w, ids] {
                call(w, "openBackupRetentionPage", { ids.home });
                return w;
            },
            "confirmRetentionRemoveDialog", true },
        { QStringLiteral("add exclude"),
            [w] {
                call(w, "openRunDetailById", { run_id_at(w, 0) });
                wait_until([&] { return lookup(w, "runDetailPage") != nullptr; }, 5000);
                settle(w);
                return w;
            },
            "addExcludePromptDialog", false },
        { QStringLiteral("discard backup"),
            [w] {
                call(w, "openNewBackupWizard", { false });
                settle(w);
                return w;
            },
            "discardBackupDialog", true, close_layer },
        { QStringLiteral("discard destination"),
            [w] {
                call(w, "openAddDestinationWizard", { QVariant(), QVariant() });
                settle(w);
                return w;
            },
            "discardDestDialog", true, close_layer },
        { QStringLiteral("host key"),
            [w] {
                call(w, "openAddDestinationWizard", { QVariant(), QVariant() });
                settle(w);
                QQuickItem* card = lookup(w, "wizDestTypeCard_folder");
                QQuickItem* next = lookup(w, "wizDestNextButton");
                if (card && click_ui_item(w, card, "folder card") && wait_until([&] { return next && next->isEnabled(); }, 2000)) {
                    next->forceActiveFocus(Qt::TabFocusReason);
                    send_key(w, Qt::Key_Space, Qt::NoModifier, QStringLiteral(" "));
                    wait_until([&] { return m3::count_visible(w, "wizDestLocationField") == 1; }, 3000);
                    settle(w);
                }
                return w;
            },
            "wizDestHostKeyDialog", false, close_layer },
        { QStringLiteral("restic source"), [w] { return settings_window(w); }, "resticSourceDialog", false },
    };
}

// The index of the button that rejects the dialog, or -1.
int reject_index(const QList<FooterButton>& buttons) {
    constexpr int reject_role = 1;
    for (int i = 0; i < buttons.size(); ++i) {
        if (buttons[i].role == reject_role) {
            return i;
        }
    }
    return -1;
}

// Checks the order of the buttons of the open `dialog` under the layout `layout` (a value of
// `DialogButtonBox.buttonLayout`); `confirm_first` says whether the confirming buttons must lie left
// of «Cancel».
void check_order(QQuickWindow* w, QObject* dialog, const QString& label, int layout, bool confirm_first,
    QStringList& found) {
    QObject* box = footer_box(dialog);
    if (!box) {
        found << QStringLiteral("%1: the footer is no button box").arg(label);
        return;
    }
    box->setProperty("buttonLayout", layout);
    settle(w);
    const QList<FooterButton> buttons = footer_buttons(dialog);
    const int cancel = reject_index(buttons);
    if (cancel < 0) {
        found << QStringLiteral("%1: no button rejects").arg(label);
        return;
    }
    for (int i = 0; i < buttons.size(); ++i) {
        // A discarding button keeps its own place (macOS: at the leading edge).
        constexpr int destructive_role = 2;
        if (i != cancel && (confirm_first || buttons[i].role != destructive_role) && (i < cancel) != confirm_first) {
            found << QStringLiteral("%1: «%2» lies %3 of «%4»")
                         .arg(label, buttons[i].text, i < cancel ? QStringLiteral("left") : QStringLiteral("right"),
                             buttons[cancel].text);
        }
    }
}

// AC-M6-40-11 for the open `dialog`.
void check_dialog_order(QQuickWindow* w, QObject* dialog, const QString& label, OrderFindings& f) {
    constexpr int kde_layout = 2;
    constexpr int mac_layout = 1;
    const QList<FooterButton> buttons = footer_buttons(dialog);
    for (const FooterButton& b : buttons) {
        if (b.role < 0) {
            f.roles << QStringLiteral("%1: «%2» has no role").arg(label, b.text);
        }
    }
    if (buttons.size() < 2) {
        return;
    }
    check_order(w, dialog, label, kde_layout, true, f.confirm_first);
    check_order(w, dialog, label, mac_layout, false, f.confirm_last);
    if (QObject* box = footer_box(dialog)) {
        box->setProperty("buttonLayout", kde_layout);
    }
    settle(w);
    auto* footer = dialog->property("footer").value<QQuickItem*>();
    if (footer) {
        const qreal footer_right = footer->mapToScene(QPointF(footer->width(), 0)).x();
        const qreal footer_left = footer->mapToScene(QPointF(0, 0)).x();
        const qreal footer_bottom = footer->mapToScene(QPointF(0, footer->height())).y();
        const QList<FooterButton> current_buttons = footer_buttons(dialog);
        for (const FooterButton& b : current_buttons) {
            const qreal btn_right = b.left + b.item->width();
            const qreal btn_bottom = b.top + b.item->height();
            if (b.left < footer_left - 1.0 || btn_right > footer_right + 1.0 || btn_bottom > footer_bottom + 1.0) {
                f.roles << QStringLiteral("%1: footer button «%2» overflows footer (%3..%4, bottom %5 vs %6..%7, bottom %8)")
                               .arg(label, b.text)
                               .arg(b.left).arg(btn_right).arg(btn_bottom)
                               .arg(footer_left).arg(footer_right).arg(footer_bottom);
            }
        }
    }
    if (w->property("narrowMode").toBool() && dialog->property("width").toDouble() > w->width() + 1.0) {
        f.roles << QStringLiteral("%1: narrow dialog width %2 exceeds window width %3")
                       .arg(label)
                       .arg(dialog->property("width").toDouble())
                       .arg(w->width());
    }
}

// The dialog `name` opened by `c`, checked by `check`, and closed again.
void visit_dialog(QQuickWindow* w, const DialogCase& c, const std::function<void(QObject*)>& check, QStringList& missing) {
    c.go();
    QQuickItem* opener = c.opener();
    if (!opener || !opener->isVisible() || !opener->isEnabled()) {
        missing << QStringLiteral("%1: no enabled control opens %2").arg(c.label, QString::fromLatin1(c.dialog));
        c.done();
        return;
    }
    press_on(w, opener);
    if (c.menu_action && !choose_in_menu(w, opener, c.menu_action)) {
        missing << QStringLiteral("%1: the menu offers no %2").arg(c.label, QString::fromLatin1(c.menu_action));
        c.done();
        return;
    }
    if (QObject* dlg = wait_open(w, c.dialog)) {
        settle(w);
        check(dlg);
        send_key(w, Qt::Key_Escape);
        if (!wait_until([&] { return is_closed(dlg); }, 3000)) {
            QMetaObject::invokeMethod(dlg, "close");
        }
    } else {
        missing << QStringLiteral("%1: %2 did not open").arg(c.label, QString::fromLatin1(c.dialog));
    }
    c.done();
}

// The shown buttons of the footer of the assistant `wizard`, left to right.
QStringList wizard_footer(QObject* wizard) {
    QQuickItem* footer = wizard->property("footer").value<QQuickItem*>();
    QList<QQuickItem*> items;
    if (footer) {
        collect_visual_descendants(footer, items);
    }
    QList<QPair<qreal, QString>> shown;
    for (QQuickItem* it : std::as_const(items)) {
        if (it->isVisible() && it->inherits("QQuickAbstractButton")) {
            shown.append({ it->mapToScene(QPointF(0, 0)).x(), it->property("text").toString() });
        }
    }
    std::sort(shown.begin(), shown.end(), [](const auto& a, const auto& b) { return a.first < b.first; });
    QStringList names;
    for (const auto& s : shown) {
        names << s.second;
    }
    return names;
}

// The footer of the second step of «New Backup»: «Back», the next step and «Cancel» in this order;
// empty when it is.
QStringList new_backup_footer(QQuickWindow* w, const QString& lang) {
    call(w, "openNewBackupWizard", { false });
    settle(w);
    QObject* wiz = lookup<QObject>(w, "newBackupWizard");
    if (!wiz) {
        return { QStringLiteral("newBackupWizard did not open") };
    }
    wiz->setProperty("stepIndex", 1);
    settle(w);
    const QStringList expected { loc(lang, "Back", "Zurück"), loc(lang, "Next", "Weiter"), loc(lang, "Cancel", "Abbrechen") };
    const QStringList shown = wizard_footer(wiz);
    QStringList found;
    if (shown != expected) {
        found << QStringLiteral("newBackupWizard: the footer shows «%1», not «%2»")
                     .arg(shown.join(QStringLiteral("» «")), expected.join(QStringLiteral("» «")));
    }
    call(w, "closeWizardLayer");
    return found;
}

// AC-M6-40-11: (a) every button of a dialog footer has a role, (b) where the platform puts the
// confirming button first it lies left of «Cancel», (c) where it puts it last it lies right of
// «Cancel», (d) in the assistants «Back», the next step and «Cancel» follow at the trailing edge.
int order_scene(QQuickWindow* w, QObject*, const QString& lang, const QString& out_path) {
    const Ids ids { backup_id(w, QStringLiteral("Home")), destination_id(w, QStringLiteral("NAS")),
        destination_id(w, QStringLiteral("Spare")) };
    CHECK2(1600, !ids.home.isEmpty(), !ids.nas.isEmpty() && !ids.spare.isEmpty(), "«Home», «NAS» and «Spare» are listed");
    OrderFindings f;
    QStringList missing;
    QStringList clicks;
    QObject* quit = lookup<QObject>(w, "quitConfirmDialog");
    CHECK(1601, quit != nullptr, "the question before quitting exists");
    const QList<DialogCase> order_cases = dialog_cases(w, ids);
    for (const DialogCase& c : order_cases) {
        visit_dialog(w, c, [&](QObject* dlg) {
            if (c.destructive) {
                check_cancel_focus(w, lang, dlg, c.label, f.cancel_default);
            }
            check_dialog_order(w, dlg, c.label, f);
            if (c.label == QLatin1String("show command")) {
                check_confirm_stays_open(w, dlg, clicks);
            }
            if (c.destructive) {
                check_cancel_press(w, dlg, c.label, f.cancel_default);
            }
        }, missing);
    }
    QMetaObject::invokeMethod(quit, "open");
    wait_until([&] { return is_open(quit); }, 3000);
    check_cancel_focus(w, lang, quit, QStringLiteral("quit"), f.cancel_default);
    CHECK_RC(shot(w, out_path, 1615));
    check_dialog_order(w, quit, QStringLiteral("quit"), f);
    check_cancel_press(w, quit, QStringLiteral("quit"), f.cancel_default);
    QMetaObject::invokeMethod(quit, "open");
    wait_until([&] { return is_open(quit); }, 3000);
    check_cancel_rejects_once(w, quit, clicks);
    QMetaObject::invokeMethod(quit, "close");
    wait_until([&] { return is_closed(quit); }, 3000);

    QStringList wizards;
    call(w, "openAddDestinationWizard", { QVariant(), QVariant() });
    settle(w);
    QObject* wiz = lookup<QObject>(w, "addDestinationWizard");
    QQuickItem* card = lookup(w, "wizDestTypeCard_folder");
    CHECK(1602, wiz && card && click_ui_item(w, card, "folder card"), "the card «Folder» is chosen");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(1603, wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» is enabled");
    next->forceActiveFocus(Qt::TabFocusReason);
    send_key(w, Qt::Key_Space, Qt::NoModifier, QStringLiteral(" "));
    CHECK(1604, wait_until([&] { return m3::count_visible(w, "wizDestLocationField") == 1; }, 3000),
        "step 2 of «Add Destination» opened");
    settle(w);
    const QStringList expected { loc(lang, "Back", "Zurück"), loc(lang, "Next", "Weiter"), loc(lang, "Cancel", "Abbrechen") };
    const QStringList shown = wizard_footer(wiz);
    if (shown != expected) {
        wizards << QStringLiteral("addDestinationWizard: the footer shows «%1», not «%2»")
                       .arg(shown.join(QStringLiteral("» «")), expected.join(QStringLiteral("» «")));
    }
    call(w, "closeWizardLayer");
    wizards << new_backup_footer(w, lang);
    const QList<DirectCase> direct = direct_cases(w, ids);
    for (const DirectCase& c : direct) {
        visit_direct(c, [&](QQuickWindow* win, QObject* dlg) {
            if (c.destructive) {
                check_cancel_focus(win, lang, dlg, c.label, f.cancel_default);
            }
            check_dialog_order(win, dlg, c.label, f);
            if (c.destructive) {
                check_cancel_press(win, dlg, c.label, f.cancel_default);
            }
        }, missing);
    }

    CHECK_RC(report(1610, "AC-M6-40-11 a dialog was not reached", missing));
    CHECK_RC(report(1611, "AC-M6-40-11 (a) a footer button has no role", f.roles));
    CHECK_RC(report(1612, "AC-M6-40-11 (b) the confirming button does not lie left of «Cancel»", f.confirm_first));
    CHECK_RC(report(1613, "AC-M6-40-11 (c) the confirming button does not lie right of «Cancel»", f.confirm_last));
    CHECK_RC(report(1616, "AC-M6-40-11 clicking the footer buttons", clicks));
    CHECK_RC(report(1614, "AC-M6-40-11 (d) the footer of the assistant has another order", wizards));
    CHECK_RC(report(1617, "AC-M6-40-11 (b) «Cancel» is not the default button", f.cancel_default));
    return 0;
}

// AC-M6-41-4 (a) to (c) for each dialog, (a) and (d) for the steps of both assistants.
int dialogs_scene(QQuickWindow* w, QObject*, const QString& lang, const QString& out_path) {
    const Ids ids { backup_id(w, QStringLiteral("Home")), destination_id(w, QStringLiteral("NAS")),
        destination_id(w, QStringLiteral("Spare")) };
    CHECK2(1500, !ids.home.isEmpty(), !ids.nas.isEmpty() && !ids.spare.isEmpty(), "«Home», «NAS» and «Spare» are listed");
    const QList<DialogCase> cases = dialog_cases(w, ids);
    DialogFindings f;
    for (const DialogCase& c : cases) {
        check_dialog(w, lang, c, f);
    }

    // Quitting during a run asks first; nothing on a page opens it, so (c) does not apply.
    QObject* quit = lookup<QObject>(w, "quitConfirmDialog");
    CHECK(1504, quit != nullptr, "the question before quitting exists");
    QMetaObject::invokeMethod(quit, "open");
    wait_until([&] { return is_open(quit) && in_tab_stop(focused(w), quit); }, 3000);
    if (!in_tab_stop(focused(w), quit)) {
        f.inside << QStringLiteral("quit: the focus is on %1").arg(describe(focused(w)));
    } else if (name_of(focused(w)) != loc(lang, "Cancel", "Abbrechen")) {
        f.cancel << QStringLiteral("quit: the focus is on %1").arg(describe(focused(w)));
    }
    QMetaObject::invokeMethod(quit, "close");
    wait_until([&] { return is_closed(quit); }, 3000);

    QStringList progress;
    call(w, "openAddDestinationWizard", { QVariant(), QVariant() });
    check_step(w, lang, "addDestinationWizard", 1, 4, f.inside, progress);
    QQuickItem* card = lookup(w, "wizDestTypeCard_folder");
    CHECK(1501, card && click_ui_item(w, card, "folder card"), "the card «Folder» is chosen");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(1502, wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» is enabled");
    next->forceActiveFocus(Qt::TabFocusReason);
    send_key(w, Qt::Key_Space, Qt::NoModifier, QStringLiteral(" "));
    CHECK(1503, wait_until([&] { return m3::count_visible(w, "wizDestLocationField") == 1; }, 3000),
        "step 2 of «Add Destination» opened");
    check_step(w, lang, "addDestinationWizard", 2, 4, f.inside, progress);
    lookup(w, "wizDestNameField")->setProperty("text", QStringLiteral("Box"));
    QQuickItem* wiz = lookup(w, "addDestinationWizard");
    check_dialog(w, lang,
        { QStringLiteral("discard destination"), [] {},
            [wiz] { return wiz ? visible_button(wiz, "Cancel|Abbrechen") : nullptr; }, "discardDestDialog", true },
        f);
    call(w, "closeWizardLayer");
    call(w, "openNewBackupWizard", { false });
    check_step(w, lang, "newBackupWizard", 1, 3, f.inside, progress);
    CHECK_RC(report(1510, "AC-M6-41-4 (a) no element of the dialog has the focus", f.inside));
    CHECK_RC(report(1511, "AC-M6-41-4 (b) «Cancel» lacks the focus", f.cancel));
    CHECK_RC(report(1512, "AC-M6-41-4 (c) the focus does not return", f.back));
    CHECK_RC(report(1513, "AC-M6-41-4 (d) the progress lacks its name", progress));
    return shot(w, out_path, 1514);
}

// One popup of AC-M6-41-5: how to get to it and open it; `below` is the popup that stays open
// under it (nullptr when it opens over the page).
struct PopupCase {
    QString label;
    std::function<QObject*()> open;
    std::function<QObject*()> below;
};

QObject* open_named(QQuickWindow* w, const char* name) {
    QObject* popup = lookup<QObject>(w, name);
    if (popup) {
        QMetaObject::invokeMethod(popup, "open");
    }
    return wait_open(w, name);
}

// The popup list of the combo box `name`, opened.
QObject* open_combo(QQuickWindow* w, const char* name) {
    QQuickItem* combo = lookup(w, name);
    if (!combo) {
        return nullptr;
    }
    combo->forceActiveFocus(Qt::TabFocusReason);
    QObject* popup = combo->property("popup").value<QObject*>();
    if (popup) {
        QMetaObject::invokeMethod(popup, "open");
        wait_until([&] { return is_open(popup); }, 3000);
    }
    return is_open(popup) ? popup : nullptr;
}

// The restore dialog for the newest snapshot of «Home», with its preview at the original
// location (the choice of how to treat existing files shows only there).
QObject* open_restore_dialog(QQuickWindow* w, const QString& home) {
    call(w, "showRestoreSnapshots", { home, QString(), QStringLiteral("Home") });
    QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
    wait_until([&] { return snaps && snaps->rowCount() > 0; }, 30000);
    QObject* dlg = lookup<QObject>(w, "restoreDialog");
    if (!dlg || !snaps || snaps->rowCount() == 0) {
        return nullptr;
    }
    QMetaObject::invokeMethod(dlg, "openFor", Q_ARG(QVariant, role_value(snaps, 0, "destinationId")),
        Q_ARG(QVariant, role_value(snaps, 0, "snapshotId")), Q_ARG(QVariant, QVariantList()),
        Q_ARG(QVariant, QVariant()));
    return wait_open(w, "restoreDialog");
}

// A popup that closed or was destroyed together with its page.
bool gone_or_closed(const QPointer<QObject>& popup) {
    return popup.isNull() || is_closed(popup);
}

QObject* preview_model(QObject* dialog) {
    return dialog ? dialog->property("model").value<QObject*>() : nullptr;
}

bool preview_done(QObject* dialog) {
    return wait_until([&] {
        QObject* model = preview_model(dialog);
        return model && model->property("state").toString() == QLatin1String("done");
    }, 30000);
}

// AC-M6-41-5 (a) Escape closes only the top popup, (b) for each popup the global handler does not
// name.
int escape_scene(QQuickWindow* w, QObject*, const QString&, const QString& out_path) {
    const Ids ids { backup_id(w, QStringLiteral("Home")), destination_id(w, QStringLiteral("NAS")), QString() };
    CHECK2(1520, !ids.home.isEmpty(), !ids.nas.isEmpty(), "«Home» and «NAS» are listed");
    QObject* restore_dlg = nullptr;
    const QList<PopupCase> cases = {
        { QStringLiteral("overview pause menu"), [w] { switch_tab(w, 0); return open_named(w, "globalPauseMenu"); },
            [] { return nullptr; } },
        { QStringLiteral("overview card menu"), [w] { return open_named(w, "overviewCardMenu"); },
            [] { return nullptr; } },
        { QStringLiteral("backup row menu"), [w] { switch_tab(w, 1); return open_named(w, "backupRowMenu"); },
            [] { return nullptr; } },
        { QStringLiteral("backup pause menu"),
            [w, ids] {
                call(w, "openBackupDetailById", { ids.home });
                return open_named(w, "backupPauseMenu");
            },
            [] { return nullptr; } },
        { QStringLiteral("frequency list"),
            [w, ids] {
                call(w, "openBackupSchedulePage", { ids.home });
                return open_combo(w, "scheduleFrequencyCombo");
            },
            [] { return nullptr; } },
        { QStringLiteral("retention examples"),
            [w, ids] {
                call(w, "openBackupRetentionPage", { ids.home });
                return open_named(w, "retentionExamplesDialog");
            },
            [] { return nullptr; } },
        { QStringLiteral("retention timeline list"), [w] { return open_named(w, "retentionTimelineListDialog"); },
            [] { return nullptr; } },
        { QStringLiteral("snapshot menu"),
            [w, ids] {
                switch_tab(w, 4);
                call(w, "showRestoreSnapshots", { ids.home, QString(), QStringLiteral("Home") });
                QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
                wait_until([&] { return snaps && snaps->rowCount() > 0; }, 30000);
                settle(w);
                return open_named(w, "snapshotContextMenu");
            },
            [] { return nullptr; } },
        { QStringLiteral("selection"),
            [w] {
                QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
                call(w, "openSnapshotBrowser",
                    { role_value(snaps, 0, "destinationId"), role_value(snaps, 0, "snapshotId") });
                wait_until([&] { return lookup(w, "restoreBrowsePage") != nullptr; }, 5000);
                settle(w);
                return open_named(w, "selectionDialog");
            },
            [] { return nullptr; } },
        { QStringLiteral("existing files list over the restore dialog"),
            [w, ids, &restore_dlg] {
                restore_dlg = open_restore_dialog(w, ids.home);
                if (!restore_dlg || !preview_done(restore_dlg)) {
                    return static_cast<QObject*>(nullptr);
                }
                if (QQuickItem* original = lookup(w, "restoreOriginalRadio")) {
                    click_ui_item(w, original, "original location");
                }
                preview_done(restore_dlg);
                wait_until([&] { return m3::count_visible(w, "restoreOverwriteBox") == 1; }, 5000);
                return open_combo(w, "restoreOverwriteBox");
            },
            [&restore_dlg] { return restore_dlg; } },
    };
    QStringList top;
    QStringList each;
    for (const PopupCase& c : cases) {
        const QPointer<QObject> popup = c.open();
        if (!popup) {
            each << QStringLiteral("%1: did not open").arg(c.label);
            continue;
        }
        // The way to a popup can open pages; the page that shows it must stay.
        const int depth = stack_depth(w);
        const QPointer<QQuickItem> page = top_page(w);
        const QPointer<QObject> below = c.below();
        const bool has_below = !below.isNull();
        finish_incubation(w);
        // quiet window: lets the popup finish opening so that Escape reaches it, not its opener.
        wait_ms(100);
        send_key(w, Qt::Key_Escape);
        if (!wait_until([&] { return gone_or_closed(popup); }, 3000)) {
            each << QStringLiteral("%1: Escape left it open").arg(c.label);
            QMetaObject::invokeMethod(popup, "close");
            wait_until([&] { return gone_or_closed(popup); }, 3000);
        }
        settle(w);
        // quiet window: the page or the popup below must not react to the same key.
        wait_ms(200);
        finish_incubation(w);
        if (!page || stack_depth(w) != depth || top_page(w) != page.data()) {
            top << QStringLiteral("%1: the page changed (depth %2, was %3)").arg(c.label).arg(stack_depth(w)).arg(depth);
        }
        if (has_below && !is_open(below)) {
            top << QStringLiteral("%1: the popup below closed too").arg(c.label);
        }
        if (below) {
            send_key(w, Qt::Key_Escape);
            if (!wait_until([&] { return gone_or_closed(below); }, 3000)) {
                each << QStringLiteral("%1: the second Escape left the popup below open").arg(c.label);
            }
        }
    }
    CHECK_RC(report(1521, "AC-M6-41-5 (a) Escape closed more than the top popup", top));
    CHECK_RC(report(1522, "AC-M6-41-5 (b) Escape does not close the popup", each));
    return shot(w, out_path, 1523);
}

// The visible FocusRing on `item`, if it has one.
bool has_focus_ring(QQuickItem* item) {
    if (!item) {
        return false;
    }
    QList<QQuickItem*> all;
    collect_visual_descendants(item, all);
    for (QQuickItem* child : std::as_const(all)) {
        if (QString::fromLatin1(child->metaObject()->className()).startsWith(QLatin1String("FocusRing"))
            && child->isVisible() && child->opacity() > 0.0) {
            return true;
        }
    }
    return false;
}

// The current row of the list `name`, after Down moved the focus there.
QQuickItem* current_row(QQuickWindow* w, const char* name) {
    QQuickItem* list = lookup(w, name);
    if (!list) {
        return nullptr;
    }
    list->forceActiveFocus(Qt::TabFocusReason);
    send_key(w, Qt::Key_Down);
    wait_until([&] { return list->property("currentItem").value<QQuickItem*>() != nullptr; }, 1000);
    return list->property("currentItem").value<QQuickItem*>();
}

int restore_scene_open_and_check_options(
    QQuickWindow* w,
    QStringList& ring,
    QStringList& options,
    QObject*& dlg_out
) {
    QQuickItem* show = lookup(w, "showSelectionButton");
    CHECK(1533, show && show->isVisible() && show->isEnabled(), "«Show Selection» is offered");
    press_on(w, show);
    const QPointer<QObject> selection = wait_open(w, "selectionDialog");
    CHECK(1534, !selection.isNull(), "the list «Selection» opened");
    QQuickItem* sel_row = current_row(w, "selectionListView");
    if (!has_focus_ring(sel_row) || !sel_row->hasActiveFocus()) {
        ring << QStringLiteral("selection: the current row %1 shows no focus ring").arg(describe(sel_row));
    }
    send_key(w, Qt::Key_Escape);
    CHECK(1535, wait_until([&] { return is_closed(selection); }, 3000),
        "the list «Selection» closed and left the snapshot open");
    settle(w);

    QQuickItem* restore = action_button(w, QStringLiteral("restoreSelectionAction"));
    CHECK(1536, restore != nullptr, "«Restore Selection…» is offered");
    press_on(w, restore);
    QObject* dlg = wait_open(w, "restoreDialog");
    CHECK(1537, dlg && preview_done(dlg), "the restore dialog checked the new folder");
    if (w->property("narrowMode").toBool()) {
        CHECK(1558, dlg->property("width").toDouble() <= w->width() + 1.0,
            qPrintable(QStringLiteral("narrow restoreDialog width %1 exceeds window width %2")
                .arg(dlg->property("width").toDouble()).arg(w->width())));
        auto* footer = dlg->property("footer").value<QQuickItem*>();
        CHECK(1568, footer != nullptr, "restoreDialog has a footer");
        const qreal footer_left = footer->mapToScene(QPointF(0, 0)).x();
        const qreal footer_right = footer->mapToScene(QPointF(footer->width(), 0)).x();
        const qreal footer_bottom = footer->mapToScene(QPointF(0, footer->height())).y();
        const QList<FooterButton> r_buttons = footer_buttons(dlg);
        for (const FooterButton& b : r_buttons) {
            const qreal btn_right = b.left + b.item->width();
            const qreal btn_bottom = b.top + b.item->height();
            CHECK(1569, b.left >= footer_left - 1.0 && btn_right <= footer_right + 1.0
                && btn_bottom <= footer_bottom + 1.0,
                qPrintable(QStringLiteral("restoreDialog button «%1» overflows footer").arg(b.text)));
        }
    }
    QObject* model = preview_model(dlg);
    QObject* new_folder = lookup<QObject>(w, "restoreNewFolderRadio");
    const QString target = model->property("target_dir").toString();
    if (!description_of(new_folder).contains(target)) {
        options << QStringLiteral("«New folder» is described \"%1\", without \"%2\"").arg(description_of(new_folder), target);
    }
    QObject* now = lookup<QObject>(w, "restoreNowAction");
    QQuickItem* now_button = action_button(w, QStringLiteral("restoreNowAction"));
    QObject* now_target = now_button ? static_cast<QObject*>(now_button) : now;
    if (description_of(now_target).isEmpty()) {
        options << QStringLiteral("«%1» has no description").arg(name_of(now_target));
    }
    QQuickItem* original = lookup(w, "restoreOriginalRadio");
    CHECK(1538, original && click_ui_item(w, original, "original location"), "«To the original location» chosen");
    CHECK(1539, wait_until([&] { return model->property("target_original").toBool(); }, 3000) && preview_done(dlg),
        "the preview at the original location is done");
    const QString original_dir = model->property("original_dir").toString();
    if (original_dir.isEmpty() || !description_of(original).contains(original_dir)) {
        options << QStringLiteral("«Original location» is described \"%1\", without \"%2\"")
                       .arg(description_of(original), original_dir);
    }
    dlg_out = dlg;
    return 0;
}

// AC-M6-41-7: the restore dialog of two files.
int restore_scene(QQuickWindow* w, QObject*, const QString& lang, const QString& out_path) {
    const QString home = backup_id(w, QStringLiteral("Home"));
    CHECK(1530, !home.isEmpty(), "«Home» is listed");
    switch_tab(w, 4);
    call(w, "showRestoreSnapshots", { home, QString(), QStringLiteral("Home") });
    QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
    CHECK(1531, wait_until([&] { return snaps && snaps->rowCount() > 0; }, 30000), "«Home» has a snapshot");
    call(w, "openSnapshotBrowser", { role_value(snaps, 0, "destinationId"), role_value(snaps, 0, "snapshotId") });
    QObject* browse = lookup<QObject>(w, "snapshotBrowseModel");
    auto* browse_model = qobject_cast<QAbstractItemModel*>(browse);
    CHECK(1532, wait_until([&] { return browse_model && browse_model->rowCount() >= 2; }, 30000),
        "the snapshot shows two entries");
    QMetaObject::invokeMethod(browse, "toggleSelected", Q_ARG(int, 0));
    QMetaObject::invokeMethod(browse, "toggleSelected", Q_ARG(int, 1));
    settle(w);

    QStringList ring;
    QStringList rows;
    QStringList options;
    QObject* dlg = nullptr;
    CHECK_RC(restore_scene_open_and_check_options(w, ring, options, dlg));
    Q_UNUSED(dlg);

    QQuickItem* list_button = lookup(w, "restoreListButton");
    CHECK(1540, list_button && click_ui_item(w, list_button, "list"), "the list of files opens");
    CHECK(1541, wait_until([&] { return m3::count_visible(w, "restorePreviewList") == 1; }, 3000),
        "the preview list is shown");
    finish_incubation(w);
    QQuickItem* row = current_row(w, "restorePreviewList");
    if (!has_focus_ring(row) || !row->hasActiveFocus()) {
        ring << QStringLiteral("preview: the current row %1 shows no focus ring").arg(describe(row));
    }
    const QString path = row ? row->property("path").toString() : QString();
    if (!row || path.isEmpty() || name_of(row) != path) {
        rows << QStringLiteral("the row is named \"%1\", not \"%2\"").arg(name_of(row), path);
    }
    const QString outcome = row ? row->property("outcomeText").toString() : QString();
    const QString size = row ? row->property("sizeText").toString() : QString();
    const QString described = description_of(row);
    if (!row || outcome.isEmpty() || !described.contains(outcome) || !described.contains(size)) {
        rows << QStringLiteral("the row is described \"%1\", not by \"%2\" and \"%3\"").arg(described, outcome, size);
    }
    CHECK_RC(report(1542, "AC-M6-41-7 (a) the current row shows no focus ring", ring));
    CHECK_RC(report(1543, "AC-M6-41-7 (b) the row is not named by path, result and size", rows));
    CHECK_RC(report(1544, "AC-M6-41-7 (c) option or button lacks folder, reason or consequence", options));
    Q_UNUSED(lang);
    return shot(w, out_path, 1545);
}

// The FieldError items below `root` that are shown, each with the field it belongs to:
// `<prefix><Field>Error` belongs to `<prefix><Field>Field`.
QStringList field_errors_described(QQuickWindow* w, const QStringList& errors, const QString& where) {
    QStringList found;
    for (const QString& error_name : errors) {
        QQuickItem* error = lookup(w, qPrintable(error_name));
        if (!error || !error->isVisible()) {
            continue;
        }
        QString field_name = error_name;
        field_name.replace(field_name.size() - 5, 5, QStringLiteral("Field"));
        QObject* field = lookup<QObject>(w, qPrintable(field_name));
        const QString text = error->property("text").toString();
        if (!field || !description_of(field).contains(text)) {
            found << QStringLiteral("%1: %2 is described \"%3\", not \"%4\"")
                         .arg(where, field_name, field ? description_of(field) : QStringLiteral("(missing)"), text);
        }
    }
    return found;
}

// Return in the URL field of the generic form while `error_name` shows: the focus must land on
// `expected`, which also reads the error as its description.
QStringList env_error_focus(QQuickWindow* w, const char* error_name, const char* expected) {
    QStringList found;
    QQuickItem* error = nullptr;
    if (!wait_until([&] { return (error = lookup(w, error_name)) != nullptr && error->isVisible(); }, 2000)) {
        return { QStringLiteral("variables: %1 is not shown").arg(QLatin1String(error_name)) };
    }
    QQuickItem* field = lookup(w, expected);
    const QString text = error->property("text").toString();
    if (!field || !description_of(field).contains(text)) {
        found << QStringLiteral("variables: %1 is described \"%2\", not \"%3\"")
                     .arg(QLatin1String(expected), field ? description_of(field) : QStringLiteral("(missing)"), text);
    }
    lookup(w, "wizDestUrlField")->forceActiveFocus(Qt::TabFocusReason);
    send_key(w, Qt::Key_Return);
    wait_until([&] { return field && focused(w) == field; }, 1000);
    if (!field || focused(w) != field) {
        found << QStringLiteral("variables: Enter moved the focus to %1, not to %2")
                     .arg(describe(focused(w)), QLatin1String(expected));
    }
    return found;
}

// The variables of the generic form: a refused name, then a secret without a value. The
// descriptions go to `described`; what Return does is returned.
QStringList env_errors_focus(QQuickWindow* w, QObject* wizard, QStringList& described) {
    QObject* draft = wizard->property("draft").value<QObject*>();
    if (!draft) {
        return { QStringLiteral("variables: the wizard has no draft") };
    }
    draft->setProperty("kind", QStringLiteral("generic"));
    wizard->setProperty("step", 2);
    if (!wait_until([&] { return m3::count_visible(w, "wizDestUrlField") == 1; }, 3000)) {
        return { QStringLiteral("variables: the generic form is not shown") };
    }
    draft->setProperty("name", QStringLiteral("Box"));
    draft->setProperty("location", QStringLiteral("b2:bucket:path"));
    auto edit = [&](int row, const char* field, const QVariant& value) {
        QMetaObject::invokeMethod(draft, "editEnvVar", Q_ARG(QVariant, row), Q_ARG(QVariant, QString::fromLatin1(field)),
            Q_ARG(QVariant, value));
    };
    QMetaObject::invokeMethod(draft, "addEnvVar");
    QMetaObject::invokeMethod(draft, "addEnvVar");
    edit(0, "name", QStringLiteral("MY_VAR"));
    edit(0, "value", QStringLiteral("x"));
    edit(1, "name", QStringLiteral("PATH"));
    settle(w);
    QStringList first;
    QStringList refused = env_error_focus(w, "wizDestEnvError", "wizDestEnvName_1");
    edit(1, "name", QStringLiteral("MY_KEY"));
    edit(1, "secret", true);
    edit(1, "value", QString());
    settle(w);
    refused << env_error_focus(w, "wizDestEnvSecretsError", "wizDestEnvValue_1");
    for (const QString& line : std::as_const(refused)) {
        (line.contains(QLatin1String(" is described ")) || line.contains(QLatin1String(" is not shown")) ? described : first)
            << line;
    }
    return first;
}

// AC-M6-41-9: the details of «Add Destination», the source and the schedule editor.
int field_errors_scene(QQuickWindow* w, QObject*, const QString&, const QString& out_path) {
    const QString home = backup_id(w, QStringLiteral("Home"));
    CHECK(1550, !home.isEmpty(), "«Home» is listed");
    QStringList described;
    QStringList first;

    call(w, "openAddDestinationWizard", { QVariant(), QVariant() });
    QQuickItem* card = nullptr;
    CHECK(1551, wait_until([&] { return (card = lookup(w, "wizDestTypeCard_folder")) != nullptr; }, 3000),
        "the card «Folder» is shown");
    CHECK(1552, click_ui_item(w, card, "folder card"), "the card «Folder» is chosen");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(1553, wait_until([&] { return next && next->isEnabled(); }, 2000) && click_ui_item(w, next, "Next"),
        "«Next» opens the details");
    CHECK(1554, wait_until([&] { return m3::count_visible(w, "wizDestLocationField") == 1; }, 3000),
        "the details are shown");
    settle(w);
    QQuickItem* name = lookup(w, "wizDestNameField");
    QQuickItem* location = lookup(w, "wizDestLocationField");
    name->setProperty("text", QString());
    location->setProperty("text", QString());
    settle(w);
    described << field_errors_described(w, { QStringLiteral("wizDestNameError"), QStringLiteral("wizDestLocationError") },
        QStringLiteral("details"));
    location->forceActiveFocus(Qt::TabFocusReason);
    send_key(w, Qt::Key_Return);
    wait_until([&] { return focused(w) == name; }, 1000);
    if (focused(w) != name) {
        first << QStringLiteral("details: Enter moved the focus to %1, not to the name").arg(describe(focused(w)));
    }
    if (next->isEnabled() || m3::count_visible(w, "wizDestLocationField") != 1) {
        first << QStringLiteral("details: Enter left the step");
    }
    // The password step of a new repository: two passwords that differ.
    QObject* wizard = lookup<QObject>(w, "addDestinationWizard");
    CHECK(1560, wizard != nullptr, "the wizard is shown");
    wizard->setProperty("step", 3);
    QQuickItem* password = nullptr;
    QQuickItem* confirm = nullptr;
    CHECK(1561, wait_until([&] {
        password = lookup(w, "wizDestPasswordField");
        confirm = lookup(w, "wizDestPasswordConfirmField");
        return password && confirm && confirm->isVisible();
    }, 3000), "the password step is shown");
    password->setProperty("text", QStringLiteral("one"));
    confirm->setProperty("text", QStringLiteral("two"));
    CHECK(1562, wait_until([&] { return m3::count_visible(w, "wizDestPasswordConfirmError") == 1; }, 2000),
        "the passwords differ");
    described << field_errors_described(w, { QStringLiteral("wizDestPasswordConfirmError") }, QStringLiteral("password"));
    password->forceActiveFocus(Qt::TabFocusReason);
    send_key(w, Qt::Key_Return);
    wait_until([&] { return focused(w) == confirm; }, 1000);
    if (focused(w) != confirm) {
        first << QStringLiteral("password: Enter moved the focus to %1, not to the repeated password")
                     .arg(describe(focused(w)));
    }
    first << env_errors_focus(w, wizard, described);
    call(w, "closeWizardLayer");

    call(w, "openBackupSourcePage", { home });
    QQuickItem* source = lookup(w, "sourcePathField");
    CHECK(1555, source != nullptr, "the source editor is shown");
    source->setProperty("text", QString());
    settle(w);
    if (!description_of(source).contains(lookup<QObject>(w, "sourcePathError")
                ? lookup<QObject>(w, "sourcePathError")->property("text").toString()
                : QStringLiteral("(no error label)"))) {
        described << QStringLiteral("source: the path is described \"%1\"").arg(description_of(source));
    }
    // Return in the empty path keeps the focus there and does not save.
    source->forceActiveFocus(Qt::TabFocusReason);
    send_key(w, Qt::Key_Return);
    // quiet window: Return in an empty path must neither save nor open the confirmation.
    wait_ms(200);
    if (focused(w) != source) {
        first << QStringLiteral("source: Enter moved the focus to %1, not to the path").arg(describe(focused(w)));
    }
    if (is_open(lookup<QObject>(w, "confirmChangeSourceDialog"))) {
        first << QStringLiteral("source: Enter asked to save the empty path");
    }

    call(w, "openBackupSchedulePage", { home });
    QQuickItem* page = top_page(w);
    CHECK(1556, page && page->objectName() == QLatin1String("backupScheduleEditPage"), "the schedule editor is shown");
    page->setProperty("scheduleKind", QStringLiteral("specific_weekdays"));
    page->setProperty("selectedWeekdays", QVariantList());
    settle(w);
    const QString weekdays_error = page->property("validationError").toString();
    QObject* monday = lookup<QObject>(w, "weekdayButton_monday");
    if (weekdays_error.isEmpty() || !monday || !description_of(monday).contains(weekdays_error)) {
        described << QStringLiteral("schedule: Monday is described \"%1\", not \"%2\"")
                         .arg(monday ? description_of(monday) : QStringLiteral("(missing)"), weekdays_error);
    }
    page->setProperty("scheduleKind", QStringLiteral("every_n_days"));
    page->setProperty("intervalDays", 0);
    settle(w);
    const QString interval_error = page->property("validationError").toString();
    QObject* interval = lookup<QObject>(w, "scheduleIntervalSpinBox");
    if (interval_error.isEmpty() || !interval || !description_of(interval).contains(interval_error)) {
        described << QStringLiteral("schedule: the interval is described \"%1\", not \"%2\"")
                         .arg(interval ? description_of(interval) : QStringLiteral("(missing)"), interval_error);
    }
    CHECK_RC(report(1557, "AC-M6-41-9 (a) the error is not the description of its field", described));
    CHECK_RC(report(1558, "AC-M6-41-9 (b) Enter does not focus the first invalid field", first));
    return shot(w, out_path, 1559);
}

// The visible label with the text `text` that stands left of `item`, in the row of `item`.
bool label_beside(QQuickWindow* w, QQuickItem* item, const QString& text) {
    QList<QQuickItem*> items;
    collect_visual_descendants(w->contentItem(), items);
    const QPointF at = item->mapToScene(QPointF(0, item->height() / 2));
    for (QQuickItem* it : std::as_const(items)) {
        if (!it->isVisible() || it->property("text").toString() != text) {
            continue;
        }
        const QPointF end = it->mapToScene(QPointF(it->width(), it->height() / 2));
        if (end.x() <= at.x() && qAbs(end.y() - at.y()) < item->height() / 2) {
            return true;
        }
    }
    return false;
}

// AC-M6-40-1 (d): the restore dialog labels the options «Where to:» next to the first option
// and «Existing files:» next to the choice of how to treat them.
int restore_form_scene(QQuickWindow* w, QObject*, const QString& lang, const QString& out_path) {
    const QString home = backup_id(w, QStringLiteral("Home"));
    CHECK(1620, !home.isEmpty(), "«Home» is listed");
    QObject* dlg = open_restore_dialog(w, home);
    CHECK2(1621, dlg != nullptr, preview_done(dlg), "the restore dialog did not open with its preview");
    QQuickItem* original = lookup(w, "restoreOriginalRadio");
    CHECK(1622, original != nullptr && click_ui_item(w, original, "original location"), "the original location cannot be chosen");
    preview_done(dlg);
    CHECK(1623, wait_until([&] { return m3::count_visible(w, "restoreOverwriteBox") == 1; }, 5000), "no choice for existing files");
    (void)w->grabWindow();
    QQuickItem* first = lookup(w, "restoreNewFolderRadio");
    QQuickItem* box = lookup(w, "restoreOverwriteBox");
    CHECK(1624, first != nullptr && box != nullptr, "the options exist");
    CHECK(1625, wait_until([&] { return label_beside(w, first, m3::loc(lang, "Where to:", "Wohin:")); }, 3000),
          "(d) no label «Where to:» next to the first option");
    CHECK(1626, wait_until([&] { return label_beside(w, box, m3::loc(lang, "Existing files:", "Vorhandene Dateien:")); }, 3000),
          "(d) no label «Existing files:» next to the choice");
    int messages = 0;
    const QString problems = form_problems_in(dlg->property("contentItem").value<QQuickItem*>(), messages);
    CHECK(1628, problems.isEmpty(), qPrintable(problems));
    CHECK(1629, messages > 0, "(b) the restore dialog holds no message, so its place was not checked");
    return shot(w, out_path, 1627);
}

} // namespace

int run_a11y_dialog_scene(QQuickWindow* window, QObject* backend, const QString& scene, const QString& out_path,
    const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, QObject*, const QString&, const QString&)> kScenes[] = {
        { "m6-a11y-dialogs", dialogs_scene },
        { "m6-a11y-dialog-order", order_scene },
        { "m6-a11y-escape", escape_scene },
        { "m6-a11y-restore", restore_scene },
        { "m6-a11y-restore-form", restore_form_scene },
        { "m6-a11y-field-errors", field_errors_scene },
    };
    if (auto* fn = find_scenario(kScenes, scene)) {
        return fn(window, backend, lang, out_path);
    }
    return -1;
}

} // namespace kestic::smoke
