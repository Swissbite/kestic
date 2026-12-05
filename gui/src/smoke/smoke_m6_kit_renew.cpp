// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S03 smoke scenes: renewing the recovery kit on its page. «Renew Kit…» asks first, «Cancel»
// and Escape leave everything as it was, and a renewal whose old key stays shows that and offers
// to invalidate the old kit.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"
#include <QFile>
#include <QQuickItem>

namespace kestic::smoke {

namespace {

using a11y::settle;

QString stage_of(QQuickWindow* w) {
    QObject* page = lookup<QObject>(w, "recoveryKitPage");
    return page ? page->property("stage").toString() : QString();
}

// Opens the recovery kit page of `dest_id` from the «Security» row of its detail page and waits
// until it shows the status of the kit.
int open_kit_page(QQuickWindow* w, const QString& dest_id, int code) {
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    QQuickItem* row = nullptr;
    CHECK(code, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (row = lookup(w, "recoveryKitRow")) && row->isVisible();
    }, 5000), "no «Security» row");
    show_on_page(w, "destinationDetailPage", row);
    CHECK(code + 1, click_ui_item(w, row, "recovery kit row"), "the «Security» row does not take a click");
    CHECK(code + 2, wait_until([&] {
        finish_incubation(w);
        QQuickItem* status = lookup(w, "kitStatusLabel");
        return !pages_moving(w) && status && status->isVisible();
    }, 5000), "the recovery kit page shows no status");
    return 0;
}

// The shown button of the footer of `dialog` whose text contains one of `texts` ("A|B").
QQuickItem* dialog_button(QObject* dialog, const char* texts) {
    auto* footer = dialog->property("footer").value<QQuickItem*>();
    return footer ? visible_button(footer, texts) : nullptr;
}

// Clicks «Renew Kit…» and waits for its question.
int open_renew_dialog(QQuickWindow* w, QObject*& dialog, int code) {
    QQuickItem* renew = lookup(w, "kitRenewButton");
    show_on_page(w, "recoveryKitPage", renew);
    CHECK(code, click_ui_item(w, renew, "Renew Kit"), "«Renew Kit…» does not take a click");
    dialog = lookup<QObject>(w, "kitRenewDialog");
    CHECK(code + 1, dialog && wait_until([&] { return is_open(dialog); }, 3000), "«Renew Kit…» does not ask first");
    settle(w);
    return 0;
}

// Confirms the open question `dialog` and goes on to the new kit.
int confirm_to_sheet(QQuickWindow* w, QObject* dialog, int code) {
    CHECK(code, click_ui_item(w, dialog_button(dialog, "Renew Kit|Kit erneuern"), "Renew Kit"),
        "the question has no «Renew Kit»");
    CHECK(code + 1, wait_until([&] { return is_closed(dialog) && stage_of(w) == QStringLiteral("explain"); }, 3000),
        "confirming does not start the renewal");
    CHECK(code + 2, click_ui_item(w, lookup(w, "kitNextButton"), "Next"), "the explanation has no «Next»");
    CHECK(code + 3, wait_until([&] { return stage_of(w) == QStringLiteral("sheet"); }, 3000), "the new kit is not shown");
    return 0;
}

} // namespace

int kit_renew_cancel_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    CHECK(16200, !dest_id.isEmpty(), "KESTIC_SMOKE_DEST_ID not set");
    CHECK_RC(open_kit_page(w, dest_id, 16201));
    QQuickItem* renew = lookup(w, "kitRenewButton");
    CHECK(16204, renew && renew->isEnabled(), "«Renew Kit…» is disabled");
    CHECK_EQ(16205, lookup(w, "kitRenewHint")->property("text").toString(),
        m3::loc(lang, "Creates a new kit; the previous one becomes invalid afterwards.",
            "Erzeugt ein neues Kit; das bisherige wird danach ungültig."),
        "the hint next to «Renew Kit…»");

    QObject* dialog = nullptr;
    CHECK_RC(open_renew_dialog(w, dialog, 16206));
    CHECK_EQ(16208, dialog->property("subtitle").toString(),
        m3::loc(lang, "The previous recovery kit becomes invalid.", "Das bisherige Wiederherstellungs-Kit wird ungültig."),
        "(a) the question names the consequence");
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-renew-cancel-", "m6-kit-renew-dialog-"), 16209));
    CHECK(16210, click_ui_item(w, dialog_button(dialog, "Cancel|Abbrechen"), "Cancel"), "the question has no «Cancel»");
    CHECK(16211, wait_until([&] { return is_closed(dialog); }, 3000), "(b) «Cancel» leaves the question open");
    CHECK_EQ(16212, stage_of(w), QStringLiteral("status"), "(b) «Cancel» starts a renewal");

    CHECK_RC(open_renew_dialog(w, dialog, 16213));
    send_key(w, Qt::Key_Escape);
    CHECK(16215, wait_until([&] { return is_closed(dialog); }, 3000), "(b) Escape leaves the question open");
    CHECK_EQ(16216, stage_of(w), QStringLiteral("status"), "(b) Escape starts a renewal");

    // AC-M6-03-4: the new kit carries the warning that goes with it into its file.
    CHECK_RC(open_renew_dialog(w, dialog, 16217));
    CHECK_RC(confirm_to_sheet(w, dialog, 16219));
    QObject* sheet = lookup<QObject>(w, "kitPageKitSheet");
    const QString warning = m3::loc(lang,
        "Anyone can read the password in this kit. Print it, or keep it on a separate, safe medium, not in a backed-up folder.",
        "Enthält das Passwort im Klartext – ausdrucken oder auf einem getrennten, sicheren Medium aufbewahren, nicht im gesicherten Ordner.");
    CHECK(16223, sheet && sheet->property("kitText").toString().contains(warning),
        qPrintable(QStringLiteral("(a) the kit has no warning: %1").arg(sheet ? sheet->property("kitText").toString() : QString())));
    CHECK(16224, lookup(w, "kitPageKitText")->property("text").toString().contains(warning), "(a) the warning is not shown");
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-renew-cancel-", "m6-kit-renew-sheet-"), 16225));
    CHECK(16226, click_ui_item(w, lookup(w, "kitCancelButton"), "Cancel"), "the new kit has no «Cancel»");
    CHECK(16227, wait_until([&] { return stage_of(w) == QStringLiteral("status"); }, 3000), "«Cancel» does not go back");
    return shot(w, out_path, 16228);
}

int kit_renew_kept_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString fail_remove = qEnvironmentVariable("KESTIC_SMOKE_FAIL_REMOVE");
    CHECK(16230, !dest_id.isEmpty() && QFile::exists(fail_remove), "KESTIC_SMOKE_* not set");
    CHECK_RC(open_kit_page(w, dest_id, 16231));
    QObject* dialog = nullptr;
    CHECK_RC(open_renew_dialog(w, dialog, 16234));
    CHECK_RC(confirm_to_sheet(w, dialog, 16236));
    CHECK(16240, click_ui_item(w, lookup(w, "kitPageStoredCheck"), "stored check"), "the confirmation does not take a click");
    CHECK(16241, click_ui_item(w, lookup(w, "kitActivateButton"), "Activate Kit"), "«Activate Kit» does not take a click");
    QQuickItem* result = nullptr;
    CHECK(16242, wait_until([&] { return (result = lookup(w, "kitResultMessage")) && result->isVisible(); }, 90000),
        "no result of the renewal");
    CHECK_EQ(16243, result->property("text").toString(),
        m3::loc(lang,
            "The new kit is active. The previous kit could not be invalidated and still opens the backups; invalidate it on this page.",
            "Das neue Kit ist aktiv. Das bisherige Kit liess sich nicht ungültig machen und öffnet die Backups weiterhin; machen Sie es auf dieser Seite ungültig."),
        "the result when the old key stays");
    wait_message_shown(w, result);
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-renew-kept-", "m6-kit-renew-kept-result-"), 16244));

    CHECK(16245, click_ui_item(w, lookup(w, "kitDoneButton"), "Close"), "the result has no «Close»");
    QQuickItem* pending = nullptr;
    CHECK(16246, wait_until([&] { return (pending = lookup(w, "kitPendingMessage")) && pending->isVisible(); }, 5000),
        "the page does not say that the old kit still opens the backups");
    CHECK(16247, !lookup(w, "kitRenewButton")->isEnabled(), "«Renew Kit…» is enabled while the old kit is due");
    CHECK_EQ(16248, lookup(w, "kitRenewHint")->property("text").toString(),
        m3::loc(lang, "First invalidate the old kit.", "Zuerst das alte Kit ungültig machen."), "the reason «Renew Kit…» is disabled");
    QQuickItem* remove = lookup(w, "kitRemoveKeyButton");
    CHECK(16249, wait_until([&] { return w->activeFocusItem() == remove; }, 3000), "the focus is not on «Invalidate Old Kit Now…»");
    wait_message_shown(w, pending);
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-renew-kept-", "m6-kit-renew-pending-"), 16250));

    // The cause is gone: the old key can be removed now.
    CHECK(16251, QFile::remove(fail_remove), "the injected failure stays");
    CHECK(16252, click_ui_item(w, remove, "Invalidate Old Kit Now"), "«Invalidate Old Kit Now…» does not take a click");
    QObject* question = lookup<QObject>(w, "kitRemoveKeyDialog");
    CHECK(16253, question && wait_until([&] { return is_open(question); }, 3000), "invalidating does not ask first");
    CHECK_EQ(16254, question->property("subtitle").toString(),
        m3::loc(lang, "The previous recovery kit will no longer open the backups of this destination.",
            "Das bisherige Wiederherstellungs-Kit öffnet die Backups dieses Ziels danach nicht mehr."),
        "the question names the consequence");
    settle(w);
    CHECK(16255, click_ui_item(w, dialog_button(question, "Invalidate Old Kit|Altes Kit ungültig machen"), "Invalidate Old Kit"),
        "the question has no «Invalidate Old Kit»");
    CHECK(16256, wait_until([&] { return is_closed(question) && m3::count_visible(w, "kitPendingMessage") == 0; }, 60000),
        "the old kit is still due after invalidating it");
    CHECK(16257, lookup(w, "kitRenewButton")->isEnabled(), "«Renew Kit…» stays disabled after the old kit is gone");
    return shot(w, out_path, 16258);
}

} // namespace kestic::smoke
