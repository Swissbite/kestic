// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S03 smoke scenes: renewing the recovery kit on its page. «Renew Kit…» asks first, «Cancel»
// and Escape leave everything as it was, and a renewal whose old key stays shows that and offers
// to invalidate the old kit.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_layout_invariants.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m4_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"
#include <QCoreApplication>
#include <QFile>
#include <QMetaObject>
#include <QQuickItem>
#include <QRegularExpression>

namespace kestic::smoke {

namespace {

using a11y::settle;

QString stage_of(QQuickWindow* w) {
    QObject* page = lookup<QObject>(w, "recoveryKitPage");
    return page ? page->property("stage").toString() : QString();
}

// Opens the recovery kit page of `dest_id` from the «Security» row of its detail page and waits
// until it shows the status of the kit.
struct PageCodes {
    int row;
    int click;
    int status;
};

int open_kit_page(QQuickWindow* w, const QString& dest_id, PageCodes codes) {
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    QQuickItem* row = nullptr;
    CHECK(codes.row, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (row = lookup(w, "recoveryKitRow")) && row->isVisible();
    }, 5000), "no «Security» row");
    show_on_page(w, "destinationDetailPage", row);
    CHECK(codes.click, click_ui_item(w, row, "recovery kit row"), "the «Security» row does not take a click");
    CHECK(codes.status, wait_until([&] {
        finish_incubation(w);
        QQuickItem* status = lookup(w, "kitStatusLabel");
        return !pages_moving(w) && status && status->isVisible();
    }, 5000), "the recovery kit page shows no status");
    return 0;
}

struct AskCodes {
    int click;
    int open;
};

// Clicks «Renew Kit…» and waits for its question.
int open_renew_dialog(QQuickWindow* w, QObject*& dialog, AskCodes codes) {
    QQuickItem* renew = lookup(w, "kitRenewButton");
    show_on_page(w, "recoveryKitPage", renew);
    CHECK(codes.click, click_ui_item(w, renew, "Renew Kit"), "«Renew Kit…» does not take a click");
    dialog = lookup<QObject>(w, "kitRenewDialog");
    CHECK(codes.open, dialog && wait_until([&] { return is_open(dialog); }, 3000), "«Renew Kit…» does not ask first");
    settle(w);
    return 0;
}

struct SheetCodes {
    int confirm;
    int explain;
    int next;
    int sheet;
};

// Confirms the open question `dialog` and goes on to the new kit.
int confirm_to_sheet(QQuickWindow* w, QObject* dialog, SheetCodes codes) {
    CHECK(codes.confirm, click_ui_item(w, dialog_button(dialog, "Renew Kit|Kit erneuern"), "Renew Kit"),
        "the question has no «Renew Kit»");
    CHECK(codes.explain, wait_until([&] { return is_closed(dialog) && stage_of(w) == QStringLiteral("explain"); }, 3000),
        "confirming does not start the renewal");
    CHECK(codes.next, click_ui_item(w, action_button(w, QStringLiteral("kitNextAction")), "Next"), "the explanation has no «Next»");
    CHECK(codes.sheet, wait_until([&] { return stage_of(w) == QStringLiteral("sheet"); }, 3000), "the new kit is not shown");
    return 0;
}

} // namespace

int kit_renew_cancel_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    CHECK(16200, !dest_id.isEmpty(), "KESTIC_SMOKE_DEST_ID not set");
    CHECK_RC(open_kit_page(w, dest_id, {16201, 16202, 16203}));
    QQuickItem* renew = lookup(w, "kitRenewButton");
    CHECK(16204, renew && renew->isEnabled(), "«Renew Kit…» is disabled");
    CHECK_EQ(16205, lookup(w, "kitRenewHint")->property("text").toString(),
        m3::loc(lang, "Creates a new kit; the previous one becomes invalid afterwards.",
            "Erzeugt ein neues Kit; das bisherige wird danach ungültig."),
        "the hint next to «Renew Kit…»");

    QObject* dialog = nullptr;
    CHECK_RC(open_renew_dialog(w, dialog, {16206, 16207}));
    CHECK_EQ(16208, dialog->property("subtitle").toString(),
        m3::loc(lang, "The previous recovery kit becomes invalid.", "Das bisherige Wiederherstellungs-Kit wird ungültig."),
        "(a) the question names the consequence");
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-renew-cancel-", "m6-kit-renew-dialog-"), 16209));
    CHECK(16210, click_ui_item(w, dialog_button(dialog, "Cancel|Abbrechen"), "Cancel"), "the question has no «Cancel»");
    CHECK(16211, wait_until([&] { return is_closed(dialog); }, 3000), "(b) «Cancel» leaves the question open");
    CHECK_EQ(16212, stage_of(w), QStringLiteral("status"), "(b) «Cancel» starts a renewal");

    CHECK_RC(open_renew_dialog(w, dialog, {16213, 16214}));
    send_key(w, Qt::Key_Escape);
    CHECK(16215, wait_until([&] { return is_closed(dialog); }, 3000), "(b) Escape leaves the question open");
    CHECK_EQ(16216, stage_of(w), QStringLiteral("status"), "(b) Escape starts a renewal");

    // AC-M6-03-4: the new kit carries the warning that goes with it into its file.
    CHECK_RC(open_renew_dialog(w, dialog, {16217, 16218}));
    CHECK_RC(confirm_to_sheet(w, dialog, {16219, 16220, 16221, 16222}));
    QObject* sheet = lookup<QObject>(w, "kitPageKitSheet");
    const QString warning = m3::loc(lang,
        "Anyone can read the password in this kit. Print it, or keep it on a separate, safe medium, not in a backed-up folder.",
        "Enthält das Passwort im Klartext – ausdrucken oder auf einem getrennten, sicheren Medium aufbewahren, nicht im gesicherten Ordner.");
    CHECK(16223, sheet && sheet->property("kitText").toString().contains(warning),
        qPrintable(QStringLiteral("(a) the kit has no warning: %1").arg(sheet ? sheet->property("kitText").toString() : QString())));
    CHECK(16224, lookup(w, "kitPageKitText")->property("text").toString().contains(warning), "(a) the warning is not shown");
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-renew-cancel-", "m6-kit-renew-sheet-"), 16225));
    CHECK(16226, click_ui_item(w, action_button(w, QStringLiteral("kitCancelAction")), "Cancel"), "the new kit has no «Cancel»");
    CHECK(16227, wait_until([&] { return stage_of(w) == QStringLiteral("status"); }, 3000), "«Cancel» does not go back");
    return shot(w, out_path, 16228);
}

int kit_renew_kept_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString fail_remove = qEnvironmentVariable("KESTIC_SMOKE_FAIL_REMOVE");
    CHECK(16230, !dest_id.isEmpty() && QFile::exists(fail_remove), "KESTIC_SMOKE_* not set");
    CHECK_RC(open_kit_page(w, dest_id, {16231, 16232, 16233}));
    QObject* dialog = nullptr;
    CHECK_RC(open_renew_dialog(w, dialog, {16234, 16235}));
    CHECK_RC(confirm_to_sheet(w, dialog, {16236, 16237, 16238, 16239}));
    QQuickItem* stored = lookup(w, "kitPageStoredCheck");
    show_on_page(w, "recoveryKitPage", stored);
    CHECK(16240, click_ui_item(w, stored, "stored check"), "the confirmation does not take a click");
    // Real Activate Kit click shows busy indicator, disables controls, blocks navigation.
    QObject* kit_page = lookup<QObject>(w, "recoveryKitPage");
    QQuickItem* act_row = lookup(w, "kitActivatingRow");
    QQuickItem* act_ind = lookup(w, "kitActivatingIndicator");
    QQuickItem* act_lbl = lookup(w, "kitActivatingLabel");
    QQuickItem* act_sheet = lookup(w, "kitPageKitSheet");
    QQuickItem* act_btn = action_button(w, QStringLiteral("kitActivateAction"));
    QObject* act_cancel = lookup<QObject>(w, "kitCancelAction");
    QObject* show_cmd_act = lookup<QObject>(w, "recoveryKitShowCommandAction");
    CHECK(16270, kit_page && act_row && !act_row->isVisible() && act_ind && !act_ind->property("running").toBool()
        && show_cmd_act && show_cmd_act->property("enabled").toBool(),
        "RecoveryKitPage renew sheet: busy indicator hidden and Show Command enabled when idle");
    HoldGate hold_act(qEnvironmentVariable("KESTIC_SMOKE_HOLD_FILE"));
    CHECK(16241, click_ui_item(w, act_btn, "Activate Kit"), "«Activate Kit» does not take a click");
    CHECK(16271, wait_until([&] {
        return act_row->isVisible() && act_ind->isVisible() && act_ind->property("running").toBool()
            && act_btn && !act_btn->isEnabled() && act_sheet && !act_sheet->isEnabled()
            && act_cancel && !act_cancel->property("visible").toBool() && !show_cmd_act->property("enabled").toBool();
    }, 5000), "RecoveryKitPage renew sheet: busy indicator visible and controls disabled while submitting");
    const QString renew_act_text = m3::loc(lang,
        "Activating new recovery kit\u2026", "Neues Wiederherstellungs-Kit wird aktiviert\u2026");
    CHECK_EQ(16272, act_lbl ? act_lbl->property("text").toString() : QString(), renew_act_text,
        "RecoveryKitPage renew sheet: activating label text");
    CHECK_EQ(16273, m3::accessible_name(act_ind), renew_act_text,
        "RecoveryKitPage renew sheet: BusyIndicator Accessible.name");
    auto* kit_flick = kit_page->property("flickable").value<QQuickItem*>();
    CHECK(16283, kit_flick && wait_until([&] {
        const qreal top = act_row->mapToItem(kit_flick, QPointF(0, 0)).y();
        const qreal bottom = act_row->mapToItem(kit_flick, QPointF(0, act_row->height())).y();
        return act_row->height() > 0.0 && top >= -1.0 && bottom <= kit_flick->height() + 1.0;
    }, 3000), "RecoveryKitPage renew sheet: busy indicator auto-scrolled into visible viewport");
    send_key(w, Qt::Key_Escape);
    send_key(w, Qt::Key_1, Qt::AltModifier);
    QMetaObject::invokeMethod(w, "navigateToBreadcrumbIndex", Q_ARG(QVariant, 1));
    QMetaObject::invokeMethod(w, "popSubPage");
    QMetaObject::invokeMethod(w, "openRunDetailById", Q_ARG(QVariant, QStringLiteral("0")));
    if (QQuickItem* maint_row = lookup(w, "editMaintenanceRow");
        maint_row && maint_row->isVisible() && maint_row->isEnabled()) {
        CHECK(16284, click_ui_item(w, maint_row, "Edit maintenance schedule"), "click sibling row while locked");
    }
    QCoreApplication::processEvents();
    CHECK(16275, lookup<QObject>(w, "recoveryKitPage") == kit_page && w->property("activeTab").toInt() == 2
        && kit_page->property("stage").toString() == QLatin1String("sheet"),
        "RecoveryKitPage renew sheet: Escape, breadcrumb, pop, Alt+1, programmatic, and sibling nav blocked while activating");
    settle(w);
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-renew-kept-", "m6-kit-renew-activating-"), 16274));
    hold_act.release();
    QQuickItem* result = nullptr;
    CHECK(16242, wait_until([&] { return (result = lookup(w, "kitResultMessage")) && result->isVisible(); }, 90000),
        "no result of the renewal");
    CHECK_EQ(16243, result->property("plainText").toString(),
        m3::loc(lang,
            "The new kit is active. The previous kit could not be invalidated yet and still opens the backups. After “Close”, invalidate it with “Invalidate Earlier Kit Now…”.",
            "Das neue Kit ist aktiv. Das bisherige Kit ließ sich noch nicht ungültig machen und öffnet die Backups weiterhin. Machen Sie es nach „Schließen“ mit „Früheres Kit jetzt ungültig machen…“ ungültig."),
        "the result when the old key stays");
    wait_message_shown(w, result);
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-renew-kept-", "m6-kit-renew-kept-result-"), 16244));

    CHECK(16245, click_ui_item(w, action_button(w, QStringLiteral("kitDoneAction")), "Close"), "the result has no «Close»");
    QQuickItem* pending = nullptr;
    CHECK(16246, wait_until([&] { return (pending = lookup(w, "kitPendingMessage")) && pending->isVisible(); }, 5000),
        "the page does not say that the old kit still opens the backups");
    CHECK(16247, !lookup(w, "kitRenewButton")->isEnabled(), "«Renew Kit…» is enabled while the old kit is due");
    CHECK_EQ(16248, lookup(w, "kitRenewHint")->property("text").toString(),
        m3::loc(lang, "First invalidate the earlier kit.", "Zuerst das frühere Kit ungültig machen."), "the reason «Renew Kit…» is disabled");
    QQuickItem* remove = nullptr;
    CHECK(16249, wait_until([&] {
        remove = action_button(w, QStringLiteral("kitRemoveKeyAction"));
        return remove && w->activeFocusItem() == remove;
    }, 3000), "the focus is not on «Invalidate Earlier Kit Now…»");
    wait_message_shown(w, pending);
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-renew-kept-", "m6-kit-renew-pending-"), 16250));

    // The removal still fails: the page says why and keeps offering it.
    CHECK(16252, click_ui_item(w, remove, "Invalidate Earlier Kit Now"), "«Invalidate Earlier Kit Now…» does not take a click");
    QObject* question = lookup<QObject>(w, "kitRemoveKeyDialog");
    CHECK(16253, question && wait_until([&] { return is_open(question); }, 3000), "invalidating does not ask first");
    const QString short_id = lookup<QObject>(w, "recoveryKitPage")->property("kitStatus").toMap()
        .value(QStringLiteral("pending_short_key_id")).toString();
    static const QRegularExpression short_id_shape(QStringLiteral("^[0-9a-f]{8}…$"));
    CHECK(16259, short_id_shape.match(short_id).hasMatch(),
        qPrintable(QStringLiteral("the key due for removal has no short ID: %1").arg(short_id)));
    CHECK_EQ(16260, pending->property("plainText").toString(),
        m3::loc(lang, "An earlier kit with Key ID %1 still opens the backups of this destination. The current kit stays valid.",
            "Ein früheres Kit mit Key-ID %1 öffnet die Backups dieses Ziels noch. Das aktuelle Kit bleibt gültig.").arg(short_id),
        "the notice names the earlier kit");
    CHECK_EQ(16254, question->property("subtitle").toString(),
        m3::loc(lang, "The kit with Key ID %1 will no longer open the backups of this destination. The current kit stays valid.",
            "Das Kit mit Key-ID %1 öffnet die Backups dieses Ziels danach nicht mehr. Das aktuelle Kit bleibt gültig.").arg(short_id),
        "the question names the kit and the consequence");
    settle(w);

    // Issue #464: real Invalidate Earlier Kit click shows busy indicator, disables buttons, blocks Escape.
    QQuickItem* rem_row = lookup(w, "kitRemovingKeyRow");
    QQuickItem* rem_ind = lookup(w, "kitRemovingKeyIndicator");
    QQuickItem* rem_lbl = lookup(w, "kitRemovingKeyLabel");
    QQuickItem* rem_confirm = dialog_button(question, "Invalidate Earlier Kit|Früheres Kit ungültig machen");
    QQuickItem* rem_cancel = dialog_button(question, "Cancel|Abbrechen");
    CHECK(16276, rem_row && !rem_row->isVisible() && rem_ind && !rem_ind->property("running").toBool(),
        "kitRemoveKeyDialog: busy indicator hidden and stopped when idle");
    CHECK(16277, rem_confirm && rem_confirm->isEnabled() && rem_cancel && rem_cancel->isEnabled(),
        "kitRemoveKeyDialog: footer buttons enabled when idle");
    HoldGate hold_rem(qEnvironmentVariable("KESTIC_SMOKE_HOLD_FILE"));
    CHECK(16261, click_ui_item(w, rem_confirm, "Invalidate Earlier Kit"),
        "the question has no «Invalidate Earlier Kit»");
    CHECK(16278, wait_until([&] {
        return rem_row->isVisible() && rem_ind->isVisible() && rem_ind->property("running").toBool()
            && !rem_confirm->isEnabled() && !rem_cancel->isEnabled()
            && !show_cmd_act->property("enabled").toBool()
            && question->property("closePolicy").toInt() == 0;
    }, 5000), "kitRemoveKeyDialog: busy indicator visible, closePolicy NoAutoClose, buttons disabled while removing");
    const QString rem_text = m3::loc(lang,
        "Invalidating earlier kit\u2026", "Früheres Kit wird ungültig gemacht\u2026");
    CHECK_EQ(16279, rem_lbl ? rem_lbl->property("text").toString() : QString(), rem_text,
        "kitRemoveKeyDialog: removing label text");
    CHECK_EQ(16280, m3::accessible_name(rem_ind), rem_text,
        "kitRemoveKeyDialog: BusyIndicator Accessible.name");
    send_key(w, Qt::Key_Escape);
    QCoreApplication::processEvents();
    CHECK(16282, is_open(question), "kitRemoveKeyDialog: Escape blocked while removing");
    settle(w);
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-renew-kept-", "m6-kit-renew-removing-"), 16281));
    hold_rem.release();
    QQuickItem* error = nullptr;
    CHECK(16262, wait_until([&] { return is_closed(question) && (error = lookup(w, "kitRemoveErrorMessage")) && error->isVisible(); }, 60000),
        "a failed removal says nothing");
    CHECK(16263, !error->property("plainText").toString().isEmpty(), "the message of the failed removal is empty");
    remove = action_button(w, QStringLiteral("kitRemoveKeyAction"));
    CHECK(16264, pending->isVisible() && remove, "the earlier kit is no longer offered after a failed removal");
    wait_message_shown(w, error);
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-renew-kept-", "m6-kit-renew-remove-failed-"), 16265));

    // The cause is gone: the old key can be removed now.
    CHECK(16251, QFile::remove(fail_remove), "the injected failure stays");
    show_on_page(w, "recoveryKitPage", remove);
    CHECK(16266, click_ui_item(w, remove, "Invalidate Earlier Kit Now"), "«Invalidate Earlier Kit Now…» does not take a click again");
    CHECK(16267, wait_until([&] { return is_open(question); }, 3000), "invalidating does not ask again");
    settle(w);
    CHECK(16255, click_ui_item(w, dialog_button(question, "Invalidate Earlier Kit|Früheres Kit ungültig machen"), "Invalidate Earlier Kit"),
        "the question has no «Invalidate Earlier Kit»");
    CHECK(16256, wait_until([&] { return is_closed(question) && m3::count_visible(w, "kitPendingMessage") == 0; }, 60000),
        "the old kit is still due after invalidating it");
    CHECK(16257, lookup(w, "kitRenewButton")->isEnabled(), "«Renew Kit…» stays disabled after the old kit is gone");
    CHECK(16268, m3::count_visible(w, "kitRemoveErrorMessage") == 0, "the message of the failed removal stays");
    return shot(w, out_path, 16258);
}

int check_wizard_kit_submitting(QQuickWindow* w, QObject* wizard, QQuickItem* next,
    const QString& lang, const QString& out_path) {
    QQuickItem* busy_row = lookup(w, "wizDestSubmittingRow");
    QQuickItem* busy_ind = lookup(w, "wizDestSubmittingIndicator");
    QQuickItem* busy_lbl = lookup(w, "wizDestSubmittingLabel");
    QQuickItem* show_cmd = lookup(w, "wizDestShowCommandButton");
    QQuickItem* sheet_item = lookup(w, "wizDestKitSheet");
    HoldGate hold(qEnvironmentVariable("KESTIC_SMOKE_HOLD_FILE"));
    CHECK(16020, click_ui_item(w, next, "Save Destination"), "«Save Destination» does not take a click");
    // Issue #464: real Save Destination click shows busy indicator, locks wizard, blocks Escape.
    CHECK(16141, wait_until([&] {
        return busy_row && busy_row->isVisible() && busy_ind && busy_ind->isVisible()
            && busy_ind->property("running").toBool() && !next->isEnabled()
            && sheet_item && !sheet_item->isEnabled() && show_cmd && !show_cmd->isEnabled()
            && wizard->property("locked").toBool() && m3::count_visible(w, "wizardCancelButton") == 0;
    }, 5000), "AddDestinationWizard kit step: busy indicator visible and controls disabled while submitting");
    const QString busy_text = m3::loc(lang,
        "Creating destination and activating recovery kit\u2026",
        "Ziel wird angelegt und Wiederherstellungs-Kit wird aktiviert\u2026");
    CHECK_EQ(16142, busy_lbl ? busy_lbl->property("text").toString() : QString(), busy_text,
        "AddDestinationWizard kit step: submitting label text");
    CHECK_EQ(16143, m3::accessible_name(busy_ind), busy_text,
        "AddDestinationWizard kit step: BusyIndicator Accessible.name");
    send_key(w, Qt::Key_Escape);
    QCoreApplication::processEvents();
    QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
    CHECK(16145, w->property("inWizardLayer").toBool() && lookup(w, "addDestinationWizard") != nullptr,
        "AddDestinationWizard kit step: Escape blocked while submitting");
    auto* wiz_flick = wizard->property("flickable").value<QQuickItem*>();
    CHECK(16152, wiz_flick && wait_until([&] {
        const qreal top = busy_row->mapToItem(wiz_flick, QPointF(0, 0)).y();
        const qreal bottom = busy_row->mapToItem(wiz_flick, QPointF(0, busy_row->height())).y();
        return busy_row->height() > 0.0 && top >= -1.0 && bottom <= wiz_flick->height() + 1.0;
    }, 3000), "AddDestinationWizard kit step: busy indicator auto-scrolled into visible viewport");
    settle(w);
    const int rc = shot(w, other_shot(out_path, "m6-kit-", "m6-kit-wizard-submitting-"), 16144);
    hold.release();
    return rc;
}

int check_kit_page_activating(QQuickWindow* w, QQuickItem* activate,
    const QString& lang, const QString& out_path) {
    // Issue #464: real Activate Kit click shows busy indicator, disables actions, blocks Escape & tab switch.
    QObject* kit_page = lookup<QObject>(w, "recoveryKitPage");
    QQuickItem* act_row = lookup(w, "kitActivatingRow");
    QQuickItem* act_ind = lookup(w, "kitActivatingIndicator");
    QQuickItem* act_lbl = lookup(w, "kitActivatingLabel");
    QQuickItem* act_sheet = lookup(w, "kitPageKitSheet");
    QObject* act_cancel = lookup<QObject>(w, "kitCancelAction");
    QObject* show_cmd_act = lookup<QObject>(w, "recoveryKitShowCommandAction");
    CHECK(16146, kit_page && act_row && !act_row->isVisible() && act_ind && !act_ind->property("running").toBool()
        && show_cmd_act && show_cmd_act->property("enabled").toBool(),
        "RecoveryKitPage sheet: busy indicator hidden and Show Command enabled when idle");
    HoldGate hold(qEnvironmentVariable("KESTIC_SMOKE_HOLD_FILE"));
    CHECK(16061, click_ui_item(w, activate, "Activate Kit"), "«Activate Kit» does not take a click");
    CHECK(16147, wait_until([&] {
        return act_row->isVisible() && act_ind->isVisible() && act_ind->property("running").toBool()
            && !activate->isEnabled() && act_sheet && !act_sheet->isEnabled()
            && act_cancel && !act_cancel->property("visible").toBool() && !show_cmd_act->property("enabled").toBool();
    }, 5000), "RecoveryKitPage sheet: busy indicator visible and controls disabled while activating");
    const QString act_text = m3::loc(lang,
        "Activating recovery kit\u2026", "Wiederherstellungs-Kit wird aktiviert\u2026");
    CHECK_EQ(16148, act_lbl ? act_lbl->property("text").toString() : QString(), act_text,
        "RecoveryKitPage sheet: activating label text");
    CHECK_EQ(16149, m3::accessible_name(act_ind), act_text,
        "RecoveryKitPage sheet: BusyIndicator Accessible.name");
    auto* kit_flick = kit_page->property("flickable").value<QQuickItem*>();
    CHECK(16153, kit_flick && wait_until([&] {
        const qreal top = act_row->mapToItem(kit_flick, QPointF(0, 0)).y();
        const qreal bottom = act_row->mapToItem(kit_flick, QPointF(0, act_row->height())).y();
        return act_row->height() > 0.0 && top >= -1.0 && bottom <= kit_flick->height() + 1.0;
    }, 3000), "RecoveryKitPage sheet: busy indicator auto-scrolled into visible viewport");
    send_key(w, Qt::Key_Escape);
    send_key(w, Qt::Key_1, Qt::AltModifier);
    QMetaObject::invokeMethod(w, "navigateToBreadcrumbIndex", Q_ARG(QVariant, 1));
    QMetaObject::invokeMethod(w, "popSubPage");
    QMetaObject::invokeMethod(w, "openRunDetailById", Q_ARG(QVariant, QStringLiteral("0")));
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, QStringLiteral("0")));
    if (QQuickItem* maint_row = lookup(w, "editMaintenanceRow");
        maint_row && maint_row->isVisible() && maint_row->isEnabled()) {
        CHECK(16154, click_ui_item(w, maint_row, "Edit maintenance schedule"), "click sibling row while locked");
    }
    QCoreApplication::processEvents();
    CHECK(16151, lookup<QObject>(w, "recoveryKitPage") == kit_page && w->property("activeTab").toInt() == 2
        && kit_page->property("stage").toString() == QLatin1String("sheet"),
        "RecoveryKitPage sheet: Escape, breadcrumb, pop, Alt+1, programmatic, and sibling nav blocked while activating");
    settle(w);
    const int rc = shot(w, other_shot(out_path, "m6-kit-failure-", "m6-kit-page-activating-"), 16150);
    hold.release();
    return rc;
}

// Issue #388: «Save to Removable Media…» in the onboarding kit step and on RecoveryKitPage lists
// mounted removable drives from UDisks2, writes & verifies the kit file, suggests unmounting, and
// refuses to overwrite an existing file.
int kit_removable_media_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString dest_name = qEnvironmentVariable("KESTIC_SMOKE_DEST_NAME");
    const QString source = qEnvironmentVariable("KESTIC_SMOKE_SOURCE");
    const QString folder = qEnvironmentVariable("KESTIC_SMOKE_FOLDER");
    const QString password = qEnvironmentVariable("KESTIC_SMOKE_NEW_PASSWORD");
    CHECK(16160, !dest_id.isEmpty() && !dest_name.isEmpty() && !source.isEmpty() && !folder.isEmpty()
        && !password.isEmpty(), "KESTIC_SMOKE_* not set for kit_removable_media_checks");

    // 1. «Add Destination» wizard kit step (same `RecoveryKitSheet` as onboarding).
    a11y::call(w, "openAddDestinationWizard", { QVariant(), QStringLiteral("init") });
    QQuickItem* card = nullptr;
    CHECK(16161, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (card = lookup(w, "wizDestTypeCard_folder")) && card->isVisible();
    }, 3000) && click_ui_item(w, card, "folder card"), "the folder card");
    QObject* wizard = lookup<QObject>(w, "addDestinationWizard");
    QObject* draft = wizard ? wizard->property("draft").value<QObject*>() : nullptr;
    CHECK(16162, wizard != nullptr && draft != nullptr, "addDestinationWizard did not open");
    wizard->setProperty("step", 2);
    draft->setProperty("name", dest_name);
    draft->setProperty("location", folder);
    draft->setProperty("setupMode", QStringLiteral("init"));
    wizard->setProperty("step", 3);
    draft->setProperty("repoPassword", password);
    draft->setProperty("repoPasswordConfirm", password);
    settle(w);
    wizard->setProperty("step", 4);
    settle(w);

    QQuickItem* save_media_btn = nullptr;
    CHECK(16163, wait_until([&] {
        return (save_media_btn = lookup(w, "wizDestSaveMediaButton")) && save_media_btn->isVisible();
    }, 3000), "Save to Removable Media button not visible in wizard");
    CHECK(16164, click_ui_item(w, save_media_btn, "Save to Removable Media"), "click Save to Removable Media");

    QObject* dlg = nullptr;
    QQuickItem* row0 = nullptr;
    CHECK(16165, wait_until([&] {
        dlg = lookup<QObject>(w, "wizDestRemovableMediaDialog");
        row0 = lookup(w, "wizDestRemovableMedia_0");
        return dlg && dlg->property("opened").toBool() && row0 && row0->isVisible();
    }, 5000), "removable media dialog did not list drives");
    CHECK(16166, wait_until([&] {
        return m3::count_visible(w, "wizDestRemovableMedia_1") == 1
            && m3::count_visible(w, "wizDestRemovableMedia_2") == 0;
    }, 5000), "only the two removable drives are listed, internal drive excluded");
    settle(w);
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-removable-media-", "m6-kit-media-dialog-"), 16167));

    CHECK(16168, click_ui_item(w, row0, "USB-Kit-1"), "select first removable drive");
    QQuickItem* save_here = action_button(w, QStringLiteral("wizDestRemovableMediaSaveAction"));
    CHECK(16169, save_here && save_here->isEnabled() && click_ui_item(w, save_here, "Save Here"),
        "Save Here action in wizard removable media dialog");
    QQuickItem* save_msg = lookup(w, "wizDestSaveMessage");
    CHECK(16170, wait_until([&] {
        return save_msg && save_msg->isVisible() && save_msg->property("type").toInt() == 1;
    }, 3000), "wizard SaveMessage did not show Positive banner");
    const QString msg_text = save_msg->property("plainText").toString();
    CHECK(16171, msg_text.contains(QStringLiteral("USB-Kit-1"))
        && msg_text.contains(m3::loc(lang, "eject", "sicher aus"), Qt::CaseInsensitive),
        qPrintable(QStringLiteral("unmount suggestion missing: %1").arg(msg_text)));
    wait_message_shown(w, save_msg);
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-removable-media-", "m6-kit-media-wizard-"), 16172));

    // Close wizard without saving destination (confirm discard if prompt appears).
    QQuickItem* cancel_btn = lookup(w, "wizardCancelButton");
    CHECK(16173, cancel_btn && click_ui_item(w, cancel_btn, "Cancel"), "cancel wizard");
    QObject* discard_dlg = nullptr;
    if (wait_until([&] {
            finish_incubation(w);
            discard_dlg = lookup<QObject>(w, "discardDestDialog");
            return discard_dlg && discard_dlg->property("opened").toBool();
        }, 3000)) {
        CHECK(16189, QMetaObject::invokeMethod(discard_dlg, "discarded"), "invoke discarded");
    }
    CHECK(16174, wait_until([&] {
        QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
        return !w->property("inWizardLayer").toBool() && lookup<QObject>(w, "addDestinationWizard") == nullptr;
    }, 5000), "wizard did not close");

    // 2. RecoveryKitPage («Create Kit…» -> sheet stage -> «Save to Removable Media…»).
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    settle(w);
    QQuickItem* kit_row = nullptr;
    CHECK(16175, wait_until([&] { return (kit_row = lookup(w, "recoveryKitRow")) && kit_row->isVisible(); }, 5000),
        "recovery kit row not visible");
    m4::scroll_into_view(kit_row);
    settle(w);
    CHECK(16190, click_ui_item(w, kit_row, "recovery kit row"), "open recovery kit page");
    QObject* create = nullptr;
    CHECK(16176, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (create = lookup<QObject>(w, "kitCreateAction")) != nullptr;
    }, 5000), "kitCreateAction not found");
    trigger(create);
    settle(w);
    CHECK(16177, click_ui_item(w, action_button(w, QStringLiteral("kitNextAction")), "Next"), "kitNextAction");
    settle(w);

    QQuickItem* page_media_btn = lookup(w, "kitPageSaveMediaButton");
    CHECK(16178, page_media_btn && page_media_btn->isVisible(), "kitPageSaveMediaButton visible");
    m4::scroll_into_view(page_media_btn);
    settle(w);
    CHECK(16191, click_ui_item(w, page_media_btn, "Save to Removable Media on kit page"),
        "kitPageSaveMediaButton");
    QQuickItem* page_row1 = nullptr;
    CHECK(16179, wait_until([&] {
        QObject* pdlg = lookup<QObject>(w, "kitPageRemovableMediaDialog");
        page_row1 = lookup(w, "kitPageRemovableMedia_1");
        return pdlg && pdlg->property("opened").toBool() && page_row1 && page_row1->isVisible();
    }, 5000), "kit page removable media dialog");
    CHECK(16180, click_ui_item(w, page_row1, "USB-Kit-2"), "select second removable drive");
    QQuickItem* page_save_here = action_button(w, QStringLiteral("kitPageRemovableMediaSaveAction"));
    CHECK(16181, page_save_here && click_ui_item(w, page_save_here, "Save Here"), "save on kit page");
    QQuickItem* page_msg = lookup(w, "kitPageSaveMessage");
    CHECK(16182, wait_until([&] {
        return page_msg && page_msg->isVisible() && page_msg->property("type").toInt() == 1;
    }, 3000), "kit page SaveMessage Positive");
    show_on_page(w, "recoveryKitPage", page_msg);
    wait_message_shown(w, page_msg);
    CHECK_RC(shot(w, out_path, 16183));

    // Saving again to USB-Kit-2 must refuse overwrite (Error banner, type == 3).
    CHECK(16184, click_ui_item(w, page_media_btn, "Save to Removable Media again"), "reopen media dialog");
    CHECK(16185, wait_until([&] {
        page_row1 = lookup(w, "kitPageRemovableMedia_1");
        return page_row1 && page_row1->isVisible();
    }, 5000), "reopen media dialog rows");
    CHECK(16186, click_ui_item(w, page_row1, "USB-Kit-2"), "select USB-Kit-2 again");
    page_save_here = action_button(w, QStringLiteral("kitPageRemovableMediaSaveAction"));
    CHECK(16187, page_save_here && click_ui_item(w, page_save_here, "Save Here again"), "save again");
    CHECK(16188, wait_until([&] {
        return page_msg && page_msg->isVisible() && page_msg->property("type").toInt() == 3;
    }, 3000), "existing file on removable drive must show Error banner");
    return 0;
}

namespace {

int run_m9_478_kit_test_inner(
    QQuickWindow* w,
    QObject* /*backend*/,
    const QString& out_path,
    const QString& lang
) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString kit_pw = qEnvironmentVariable("KESTIC_SMOKE_KIT_PW");
    const QString daily_pw = qEnvironmentVariable("KESTIC_SMOKE_DAILY_PW");
    const QString gate_file = qEnvironmentVariable("KESTIC_SMOKE_GATE_FILE");
    const QString err_file = qEnvironmentVariable("KESTIC_SMOKE_ERR_FILE");
    const QString layout = out_path.contains(QLatin1String("narrow"))
        ? QStringLiteral("narrow")
        : (out_path.contains(QLatin1String("edge")) ? QStringLiteral("edge") : QStringLiteral("wide"));

    CHECK(29478, !dest_id.isEmpty() && !kit_pw.isEmpty(), "smoke env missing");
    CHECK_RC(open_kit_page(w, dest_id, { 29479, 29480, 29481 }));
    settle_for_layout(w);
    QQuickItem* last_tested = lookup(w, "kitLastTestedLabel");
    CHECK(29482, last_tested && last_tested->isVisible(), "kitLastTestedLabel visible");
    static const QRegularExpression kNotTestedRe(QStringLiteral("Not tested yet|Noch nicht geprüft"));
    CHECK(29483, last_tested->property("text").toString().contains(kNotTestedRe),
        "initial label must say Not tested yet");

    // Layout invariant check on RecoveryKitPage status view.
    LayoutInvariantOptions opts;
    opts.screen_name = QStringLiteral("RecoveryKitPage");
    opts.layout_mode = layout;
    opts.lang = lang;
    CHECK_RC(assert_window_layout_invariants(w, opts, 29484));

    QQuickItem* test_btn = lookup(w, "kitTestButton");
    CHECK(29485, test_btn && test_btn->isVisible() && test_btn->isEnabled(), "kitTestButton enabled");
    CHECK(29486, !a11y::name_of(test_btn).isEmpty(), "kitTestButton must expose Accessible.name");
    show_on_page(w, "recoveryKitPage", test_btn);
    CHECK_RC(shot(w, out_path, 29487));

    // Breakpoint-edge layout check (~34.5 gridUnit) during the wide pass.
    if (layout == QLatin1String("wide")) {
        const int orig_w = w->width();
        const int orig_h = w->height();
        w->resize(580, 720);
        settle_for_layout(w);
        LayoutInvariantOptions edge_opts = opts;
        edge_opts.layout_mode = QStringLiteral("edge");
        CHECK_RC(assert_window_layout_invariants(w, edge_opts, 29540));
        w->resize(orig_w, orig_h);
        settle_for_layout(w);
    }

    // Open test dialog and verify security properties.
    CHECK(29488, click_ui_item(w, test_btn, "Test Recovery Kit"), "open test dialog");
    QObject* dlg = lookup<QObject>(w, "testRecoveryKitDialog");
    CHECK(29489, dlg && wait_until([&] { return is_open(dlg); }, 3000), "testRecoveryKitDialog open");
    CHECK(29490, dlg->metaObject()->indexOfProperty("passphrase") < 0,
        "testRecoveryKitDialog must not expose a passphrase QML property");
    QQuickItem* field = lookup(w, "testKitPassphraseField");
    CHECK(29491, field && field->isVisible(), "testKitPassphraseField visible");
    CHECK(29492, field->property("echoMode").toInt() == 2, "echoMode must be TextInput.Password (2)");
    CHECK(29493, field->property("text").toString().isEmpty(), "field starts empty");
    CHECK(29541, !a11y::name_of(field).isEmpty(), "testKitPassphraseField must expose Accessible.name");

    // Layout invariant check on the open dialog.
    LayoutInvariantOptions dlg_opts;
    dlg_opts.screen_name = QStringLiteral("TestRecoveryKitDialog");
    dlg_opts.layout_mode = layout;
    dlg_opts.lang = lang;
    CHECK_RC(assert_window_layout_invariants(w, dlg_opts, 29494));

    // Escape closes dialog and clears entered text.
    field->setProperty("text", QStringLiteral("temp-escape-secret"));
    settle(w);
    send_key(w, Qt::Key_Escape);
    CHECK(29495, wait_until([&] { return !is_open(dlg); }, 3000), "Esc closes idle dialog");
    CHECK(29496, field->property("text").toString().isEmpty(), "field cleared on Esc");

    // Reopen, test wrong password via Return key -> error banner, field cleared.
    CHECK(29497, click_ui_item(w, test_btn, "reopen test dialog"), "reopen dialog");
    CHECK(29498, wait_until([&] { return is_open(dlg); }, 3000), "dialog reopened");
    field->setProperty("text", QStringLiteral("wrong-passphrase-smoke"));
    settle(w);
    field->forceActiveFocus(Qt::TabFocusReason);
    send_key(w, Qt::Key_Return);
    QQuickItem* res_msg = lookup(w, "testKitResultMessage");
    CHECK(29500, wait_until([&] {
        return res_msg && res_msg->isVisible() && res_msg->property("type").toInt() == 3;
    }, 10000), "wrong password shows Error banner");
    CHECK(29501, field->property("text").toString().isEmpty(), "field cleared after wrong submit");

    // Test error outcome with raw HTML detail (<b>&<img src=x>) rendered as PlainText.
    QQuickItem* submit_btn = nullptr;
    if (!err_file.isEmpty()) {
        QFile ef(err_file);
        CHECK(29546, ef.open(QIODevice::WriteOnly), "create err file");
        ef.write("fail");
        ef.close();
        field->setProperty("text", kit_pw);
        settle(w);
        submit_btn = action_button(w, QStringLiteral("testKitSubmitAction"));
        CHECK(29547, submit_btn && click_ui_item(w, submit_btn, "Test Kit error"), "submit error");
        QQuickItem* res_detail = lookup(w, "testKitResultDetail");
        CHECK(29548, wait_until([&] {
            return res_msg && res_msg->isVisible() && res_msg->property("type").toInt() == 3
                && res_detail && res_detail->isVisible();
        }, 10000), "error outcome shows Error banner and detail");
        CHECK(29549, res_detail->property("textFormat").toInt() == Qt::PlainText,
            "testKitResultDetail must use Text.PlainText");
        CHECK(29550, res_detail->property("text").toString().contains(QLatin1String("<b>&<img src=x>")),
            "raw HTML in error detail must render literally");
        QFile::remove(err_file);
    }

    // Test daily password -> other_key warning banner (type == 2).
    if (!daily_pw.isEmpty()) {
        field->setProperty("text", daily_pw);
        settle(w);
        submit_btn = action_button(w, QStringLiteral("testKitSubmitAction"));
        CHECK(29502, submit_btn && click_ui_item(w, submit_btn, "Test Kit daily"), "submit daily");
        CHECK(29503, wait_until([&] {
            return res_msg && res_msg->isVisible() && res_msg->property("type").toInt() == 2;
        }, 10000), "daily password shows Warning (other_key) banner");
    }

    // Test matching kit password (with optional gate to verify locked state while running).
    if (!gate_file.isEmpty()) {
        QFile gf(gate_file);
        CHECK(29504, gf.open(QIODevice::WriteOnly), "create gate");
        gf.write("hold");
        gf.close();
    }
    field->setProperty("text", kit_pw);
    settle(w);
    submit_btn = action_button(w, QStringLiteral("testKitSubmitAction"));
    CHECK(29505, submit_btn && click_ui_item(w, submit_btn, "Test Kit match"), "submit match");
    if (!gate_file.isEmpty()) {
        QQuickItem* busy = lookup(w, "testKitBusyRow");
        CHECK(29506, wait_until([&] { return busy && busy->isVisible(); }, 3000), "busy row visible");
        CHECK(29507, !field->isEnabled(), "field locked while testing");
        CHECK(29508, dlg->property("closePolicy").toInt() == 0, "closePolicy locked while testing");
        send_key(w, Qt::Key_Escape);
        settle(w);
        CHECK(29509, is_open(dlg), "Esc ignored while testing");
        QFile::remove(gate_file);
    }
    CHECK(29510, wait_until([&] {
        return res_msg && res_msg->isVisible() && res_msg->property("type").toInt() == 1;
    }, 15000), "matching kit shows Positive banner");
    CHECK(29511, field->property("text").toString().isEmpty(), "field cleared after match");
    // State refresh completes before daemonCallDone, so kitLastTestedLabel is already updated.
    static const QRegularExpression kLastTestedRe(QStringLiteral("Last tested on|Zuletzt geprüft am"));
    CHECK(29515, last_tested->property("text").toString().contains(kLastTestedRe),
        "last tested label must already be updated when matched completes");
    settle_for_layout(w);
    QString dlg_shot = out_path;
    dlg_shot.replace(QStringLiteral(".png"), QStringLiteral("-dialog.png"));
    CHECK_RC(shot(w, dlg_shot, 29512));

    // Close dialog.
    QQuickItem* close_btn = action_button(w, QStringLiteral("testKitCloseAction"));
    CHECK(29513, close_btn && click_ui_item(w, close_btn, "Close test dialog"), "close dialog");
    CHECK(29514, wait_until([&] { return !is_open(dlg); }, 3000), "dialog closed");
    return 0;
}

int run_m9_478_kit_reminder_inner(
    QQuickWindow* w,
    QObject* backend,
    const QString& out_path,
    const QString& lang
) {
    const QString layout = out_path.contains(QLatin1String("narrow"))
        ? QStringLiteral("narrow")
        : (out_path.contains(QLatin1String("edge")) ? QStringLiteral("edge") : QStringLiteral("wide"));

    QQuickItem* banner = nullptr;
    CHECK(29520, wait_until([&] {
        finish_incubation(w);
        return (banner = lookup(w, "kitTestReminder")) != nullptr && banner->isVisible();
    }, 8000), "kitTestReminder visible on Overview");
    CHECK(29521, banner->property("type").toInt() == 0, "reminder must be MessageType.Information (0)");
    const QString banner_text = banner->property("text").toString();
    CHECK(29522, banner_text.contains(QLatin1String("&lt;b&gt;")) && banner_text.contains(QLatin1String("&lt;img")),
        "destination name HTML must be escaped in LiteralMessage");

    LayoutInvariantOptions ov_opts;
    ov_opts.screen_name = QStringLiteral("OverviewPage");
    ov_opts.layout_mode = layout;
    ov_opts.lang = lang;
    ov_opts.allow_elide_objects << QStringLiteral("overviewBackupCardSubtitle");
    CHECK_RC(assert_window_layout_invariants(w, ov_opts, 29523));
    if (layout == QLatin1String("wide")) {
        const int orig_w = w->width();
        const int orig_h = w->height();
        w->resize(580, 720);
        settle_for_layout(w);
        LayoutInvariantOptions edge_ov = ov_opts;
        edge_ov.layout_mode = QStringLiteral("edge");
        CHECK_RC(assert_window_layout_invariants(w, edge_ov, 29542));
        w->resize(orig_w, orig_h);
        settle_for_layout(w);
    }
    CHECK_RC(shot(w, out_path, 29524));

    // Clicking "Test Recovery Kit…" navigates straight to RecoveryKitPage and opens the dialog.
    QQuickItem* open_btn = action_button(w, QStringLiteral("kitTestReminderOpenAction"));
    CHECK(29525, open_btn && click_ui_item(w, open_btn, "Open kit test from Overview"), "click reminder open");
    QObject* dlg = nullptr;
    CHECK(29526, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (dlg = lookup<QObject>(w, "testRecoveryKitDialog")) != nullptr && is_open(dlg);
    }, 8000), "reminder action opens testRecoveryKitDialog directly");
    send_key(w, Qt::Key_Escape);
    CHECK(29527, wait_until([&] { return !is_open(dlg); }, 3000), "Esc closes dialog");
    QQuickItem* page_banner = lookup(w, "kitTestReminderBanner");
    CHECK(29543, page_banner && page_banner->isVisible() && page_banner->property("type").toInt() == 0,
        "kitTestReminderBanner visible as Information on RecoveryKitPage");

    // Back to Overview and open SettingsDialog to check kitReminderCombo.
    QMetaObject::invokeMethod(w, "openSettingsWindow");
    QQuickWindow* settings = w->findChild<QQuickWindow*>(QStringLiteral("settingsWindow"));
    CHECK(29528, settings && wait_until([&] { return settings->isVisible(); }, 3000), "settingsWindow visible");
    QQuickItem* combo = lookup(settings, "kitReminderCombo");
    CHECK(29529, combo && combo->isVisible(), "kitReminderCombo visible");
    CHECK(29530, combo->property("currentIndex").toInt() == 1, "expected 6 months (index 1)");
    CHECK(29544, !a11y::name_of(combo).isEmpty(), "kitReminderCombo must expose Accessible.name");
    show_on_page(settings, "settingsPage", combo);
    settle_for_layout(settings);
    LayoutInvariantOptions set_opts;
    set_opts.screen_name = QStringLiteral("SettingsDialog");
    set_opts.layout_mode = layout;
    set_opts.lang = lang;
    CHECK_RC(assert_window_layout_invariants(settings, set_opts, 29531));
    QString set_shot = out_path;
    set_shot.replace(QStringLiteral(".png"), QStringLiteral("-settings.png"));
    CHECK_RC(shot(settings, set_shot, 29532));

    // Exercise interval change (1 -> 2) and wait for backend confirmation before chmod 0500.
    combo->setProperty("currentIndex", 2);
    QMetaObject::invokeMethod(combo, "activated", Q_ARG(int, 2));
    CHECK(29551, wait_until([&] {
        return backend->property("recovery_kit_reminder_months").toInt() == 12;
    }, 5000), "kitReminderCombo persists change to 12 months");
    settle(settings);
    const QString cfg_dir = qEnvironmentVariable("KESTIC_SMOKE_CONFIG_DIR");
    if (!cfg_dir.isEmpty()) {
        QFile dir_f(cfg_dir);
        const auto orig_perms = dir_f.permissions();
        CHECK(29552, dir_f.setPermissions(QFileDevice::ReadOwner | QFileDevice::ExeOwner),
            "chmod 0500 config dir");
        combo->setProperty("currentIndex", 0);
        QMetaObject::invokeMethod(combo, "activated", Q_ARG(int, 0));
        QQuickItem* err_msg = lookup(settings, "settingsErrorMessage");
        const bool reverted = wait_until([&] {
            return err_msg && err_msg->isVisible() && combo->property("currentIndex").toInt() == 2;
        }, 5000);
        dir_f.setPermissions(orig_perms);
        CHECK(29553, reverted, "kitReminderCombo reverts and shows error on D-Bus failure");
        combo->setProperty("currentIndex", 1);
        QMetaObject::invokeMethod(combo, "activated", Q_ARG(int, 1));
        CHECK(29554, wait_until([&] {
            return backend->property("recovery_kit_reminder_months").toInt() == 6;
        }, 5000), "kitReminderCombo restores 6 months");
    }

    QMetaObject::invokeMethod(settings, "close");
    CHECK(29533, wait_until([&] { return !settings->isVisible(); }, 3000), "settingsWindow closed");

    // Navigate back to Overview and snooze via × (en) or "Later" (de).
    QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, 0));
    CHECK(29534, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (banner = lookup(w, "kitTestReminder")) != nullptr && banner->isVisible();
    }, 5000), "back on Overview with reminder");
    if (lang == QLatin1String("en")) {
        QQuickItem* x_btn = visible_button(banner, "Close|Schließen");
        CHECK(29535, x_btn && click_ui_item(w, x_btn, "Close reminder"), "click reminder ×");
    } else {
        QQuickItem* later_btn = action_button(w, QStringLiteral("kitTestReminderLaterAction"));
        CHECK(29555, later_btn && click_ui_item(w, later_btn, "Later"), "click reminder Later");
    }
    CHECK(29536, wait_until([&] { return lookup(w, "kitTestReminder") == nullptr; }, 3000),
        "reminder hidden after snooze");
    const QString state_home = qEnvironmentVariable("XDG_STATE_HOME");
    if (!state_home.isEmpty()) {
        const QString snooze_file = state_home + QStringLiteral("/kestic/kit-test-reminder-later.json");
        CHECK(29545, wait_until([&] { return QFile::exists(snooze_file); }, 3000),
            "kit-test-reminder-later.json flushed after Later");
    }
    return 0;
}

} // namespace

void run_m9_478_kit_test_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang
) {
    if (int rc = run_m9_478_kit_test_inner(w, backend, out_path, lang); rc != 0) {
        smoke_fail("M9-478", rc, QStringLiteral("M9-478 kit test check failed"));
        return;
    }
    smoke_finish("M9-478", warnings.get());
}

void run_m9_478_kit_reminder_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang
) {
    if (int rc = run_m9_478_kit_reminder_inner(w, backend, out_path, lang); rc != 0) {
        smoke_fail("M9-478", rc, QStringLiteral("M9-478 kit reminder check failed"));
        return;
    }
    smoke_finish("M9-478", warnings.get());
}

} // namespace kestic::smoke
