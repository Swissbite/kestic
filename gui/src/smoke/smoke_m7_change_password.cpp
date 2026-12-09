// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M7-#386 (`AC-M7-386-7`): offscreen GUI smoke checks for «Change Repository Password…» under
// Security on DestinationDetailPage, ChangeRepoPasswordDialog validation/keyboard/Esc/secret
// clearing, disabled hints (`read_only`, `password_via_env`), busy lock, partial-success
// (`old_daily_key_kept`) warning + `RemoveKey` cleanup, and wide EN / narrow DE screenshots.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m4_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"
#include <QFile>
#include <QMetaProperty>
#include <QQuickItem>

namespace kestic::smoke {

namespace {

using a11y::settle;

QStringList secret_holders(QQuickWindow* w, const QString& secret) {
    QList<QObject*> objects = w->findChildren<QObject*>();
    QList<QQuickItem*> items = { w->contentItem() };
    while (!items.isEmpty()) {
        QQuickItem* item = items.takeLast();
        objects.append(item);
        const auto children = item->childItems();
        items.append(children);
    }
    QStringList found;
    for (QObject* o : std::as_const(objects)) {
        const QMetaObject* meta = o->metaObject();
        for (int i = 0; i < meta->propertyCount(); ++i) {
            const QMetaProperty prop = meta->property(i);
            const QVariant value = prop.read(o);
            if (value.typeId() == QMetaType::QString && value.toString().contains(secret)) {
                found.append(QStringLiteral("%1.%2").arg(o->objectName(), QLatin1String(prop.name())));
            }
        }
    }
    found.removeDuplicates();
    return found;
}

QQuickItem* dialog_button(QObject* dialog, const char* texts) {
    auto* footer = dialog->property("footer").value<QQuickItem*>();
    return footer ? visible_button(footer, texts) : nullptr;
}

int open_dest_detail(QQuickWindow* w, const QString& dest_id, int code_row) {
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    QQuickItem* row = nullptr;
    CHECK(code_row, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w)
            && (row = lookup(w, "changeRepoPasswordRow"))
            && row->isVisible();
    }, 5000), "no «Change Repository Password…» row on DestinationDetailPage");
    settle(w);
    return 0;
}

} // namespace

int change_password_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString ro_id = qEnvironmentVariable("KESTIC_SMOKE_RO_DEST_ID");
    const QString env_id = qEnvironmentVariable("KESTIC_SMOKE_ENV_DEST_ID");
    const QString current_pw = qEnvironmentVariable("KESTIC_SMOKE_CURRENT_PW");
    const QString new_pw = qEnvironmentVariable("KESTIC_SMOKE_NEW_PW");
    const QString new_pw2 = qEnvironmentVariable("KESTIC_SMOKE_NEW_PW2");
    const QString fail_remove = qEnvironmentVariable("KESTIC_SMOKE_FAIL_REMOVE");
    CHECK(17300, !dest_id.isEmpty() && !current_pw.isEmpty() && !new_pw.isEmpty(),
        "KESTIC_SMOKE_* variables for #386 not set");

    // 1) Read-only destination disables «Change Repository Password…» with visible reason.
    if (!ro_id.isEmpty()) {
        CHECK_RC(open_dest_detail(w, ro_id, 17301));
        QQuickItem* row = lookup(w, "changeRepoPasswordRow");
        QQuickItem* reason = lookup(w, "changeRepoPasswordReasonLabel");
        CHECK(17302, row && !row->isEnabled(), "(a) read-only destination must disable row");
        CHECK(17303, reason && reason->isVisible() && !reason->property("text").toString().isEmpty(),
            "(a) read-only destination must show disabled reason");
    }

    // 2) `password_via_env` destination disables row with environment-variable / shell hint.
    if (!env_id.isEmpty()) {
        CHECK_RC(open_dest_detail(w, env_id, 17304));
        QQuickItem* row = lookup(w, "changeRepoPasswordRow");
        QQuickItem* reason = lookup(w, "changeRepoPasswordReasonLabel");
        CHECK(17305, row && !row->isEnabled(), "(a) password_via_env must disable row");
        const QString reason_text = reason ? reason->property("text").toString() : QString();
        CHECK(17306, reason && reason->isVisible()
                && (reason_text.contains(QStringLiteral("environment"), Qt::CaseInsensitive)
                    || reason_text.contains(QStringLiteral("Umgebungsvariable"), Qt::CaseInsensitive))
                && reason_text.contains(QStringLiteral("Shell"), Qt::CaseInsensitive),
            qPrintable(QStringLiteral("(a) password_via_env hint missing env/shell: %1").arg(reason_text)));
    }

    // 3) Writable destination: open detail, check row enabled & distinct label, open dialog.
    CHECK_RC(open_dest_detail(w, dest_id, 17307));
    QQuickItem* row = lookup(w, "changeRepoPasswordRow");
    CHECK(17308, row && row->isEnabled(), "(a) writable destination enables row");
    CHECK_EQ(17309, row->property("labelText").toString(),
        m3::loc(lang, "Change Repository Password…", "Repo-Passwort ändern…"),
        "(a) row label");
    show_on_page(w, "destinationDetailPage", row);
    CHECK(17310, click_ui_item(w, row, "Change Repository Password"), "row click failed");

    QObject* dialog = lookup<QObject>(w, "changeRepoPasswordDialog");
    CHECK(17311, dialog && wait_until([&] { return is_open(dialog); }, 3000),
        "(b) dialog did not open");
    settle(w);

    // Check kit-valid info, no stale error, Accessible.name on fields.
    QQuickItem* kit_info = lookup(w, "changeRepoPasswordKitInfo");
    QQuickItem* err_msg = lookup(w, "changeRepoPasswordError");
    QQuickItem* pw_field = lookup(w, "changeRepoPasswordField");
    QQuickItem* confirm_field = lookup(w, "changeRepoPasswordConfirmField");
    CHECK(17312, kit_info && kit_info->isVisible()
            && kit_info->property("plainText").toString().contains(
                m3::loc(lang, "recovery kit stays valid", "Wiederherstellungs-Kit bleibt gültig")),
        "(b) recovery kit info missing");
    CHECK(17313, err_msg && !err_msg->isVisible(), "(c) no stale error on fresh open");
    CHECK(17314, pw_field && confirm_field, "(b) password fields missing");

    // 4) Show Command opens on top and Escape closes ONLY ShowCommandDialog!
    QQuickItem* show_cmd_btn = dialog_button(dialog, "Show Command|Befehl anzeigen");
    CHECK(17315, show_cmd_btn && click_ui_item(w, show_cmd_btn, "Show Command"),
        "(b) Show Command button click failed");
    QObject* cmd_dialog = lookup<QObject>(w, "showCommandDialog");
    CHECK(17316, cmd_dialog && wait_until([&] { return is_open(cmd_dialog); }, 3000),
        "(b) ShowCommandDialog did not open");
    send_key(w, Qt::Key_Escape);
    CHECK(17317, wait_until([&] { return is_closed(cmd_dialog); }, 3000),
        "(d) Escape did not close ShowCommandDialog");
    CHECK(17318, is_open(dialog),
        "(d) Escape on ShowCommandDialog must keep ChangeRepoPasswordDialog open");

    // 5) S38 live validation (leading space, >1024 B) + mismatch + submit button disabled.
    pw_field->setProperty("text", QStringLiteral(" leading"));
    settle(w);
    QQuickItem* rule_err = lookup(w, "changeRepoPasswordRuleError");
    QQuickItem* submit_btn = dialog_button(dialog, "Change Password|Passwort ändern");
    CHECK(17319, rule_err && rule_err->isVisible(), "(b) leading space must show S38 rule error");
    CHECK(17320, submit_btn && !submit_btn->isEnabled(), "(b) submit disabled on rule error");

    pw_field->setProperty("text", QString(1025, QLatin1Char('x')));
    settle(w);
    const QString too_long_text = rule_err ? rule_err->property("text").toString() : QString();
    CHECK(17321, rule_err && rule_err->isVisible() && too_long_text.contains(QStringLiteral("1024")),
        qPrintable(QStringLiteral("(b) >1024 B must show 1024-byte error, got: %1").arg(too_long_text)));

    // Mismatch check + screenshot of dialog in active state!
    pw_field->setProperty("text", new_pw);
    confirm_field->setProperty("text", QStringLiteral("mismatch-pw"));
    settle(w);
    QQuickItem* confirm_err = lookup(w, "changeRepoPasswordConfirmError");
    CHECK(17322, confirm_err && confirm_err->isVisible(), "(b) mismatch error visible");
    CHECK(17323, !submit_btn->isEnabled(), "(b) submit disabled on mismatch");
    CHECK_RC(shot(w, out_path, 17324));

    // 6) Escape closes dialog and clears BOTH password fields (no secret in QML properties!).
    send_key(w, Qt::Key_Escape);
    CHECK(17325, wait_until([&] { return is_closed(dialog); }, 3000),
        "(d) Escape closes idle dialog");
    settle(w);
    CHECK(17326, pw_field->property("text").toString().isEmpty()
            && confirm_field->property("text").toString().isEmpty(),
        "(c) Escape must clear both password fields");
    CHECK(17327, secret_holders(w, new_pw).isEmpty(),
        "(c) new password must not remain in any QML property after Escape");

    // 7) Reopen, try current password -> specific `password_in_use` error inside dialog.
    CHECK(17328, click_ui_item(w, row, "Change Repository Password reopen"), "reopen click failed");
    CHECK(17329, wait_until([&] { return is_open(dialog); }, 3000), "dialog did not reopen");
    pw_field->setProperty("text", current_pw);
    confirm_field->setProperty("text", current_pw);
    settle(w);
    submit_btn = dialog_button(dialog, "Change Password|Passwort ändern");
    CHECK(17330, submit_btn && submit_btn->isEnabled(), "submit enabled for matching valid pw");
    CHECK(17331, click_ui_item(w, submit_btn, "submit password_in_use"), "submit click failed");
    CHECK(17332, wait_until([&] {
        return !dialog->property("busy").toBool() && err_msg->isVisible();
    }, 15000), "(c) password_in_use error did not appear");
    const QString in_use_text = err_msg->property("plainText").toString();
    CHECK(17333, in_use_text.contains(m3::loc(lang, "already used", "bereits von einem Schlüssel")),
        qPrintable(QStringLiteral("(c) expected specific password_in_use message, got: %1").arg(in_use_text)));

    // 8) Happy path: enter new_pw -> succeeds, closes dialog, clears fields!
    pw_field->setProperty("text", new_pw);
    confirm_field->setProperty("text", new_pw);
    settle(w);
    CHECK(17334, click_ui_item(w, submit_btn, "submit happy path"), "happy submit click failed");
    CHECK(17335, wait_until([&] { return is_closed(dialog); }, 25000),
        "(c) dialog did not close after successful password change");
    settle(w);
    CHECK(17336, secret_holders(w, new_pw).isEmpty() && secret_holders(w, current_pw).isEmpty(),
        "(c) no password remains in QML properties after success");

    // 9) Optional partial-success (`fail-remove`) + `pendingOldDailyKeyBanner` + `RemoveKey` cleanup!
    if (!fail_remove.isEmpty() && !new_pw2.isEmpty()) {
        QFile marker(fail_remove);
        CHECK(17337, marker.open(QIODevice::WriteOnly), "create fail-remove marker");
        marker.close();

        CHECK(17338, click_ui_item(w, row, "reopen for partial"), "reopen click failed");
        CHECK(17339, wait_until([&] { return is_open(dialog); }, 3000), "dialog did not reopen");
        pw_field->setProperty("text", new_pw2);
        confirm_field->setProperty("text", new_pw2);
        settle(w);
        submit_btn = dialog_button(dialog, "Change Password|Passwort ändern");
        CHECK(17340, click_ui_item(w, submit_btn, "submit partial"), "partial submit failed");
        QQuickItem* partial = lookup(w, "changeRepoPasswordPartialWarning");
        CHECK(17341, partial && wait_until([&] {
            return !dialog->property("busy").toBool() && partial->isVisible();
        }, 25000), "(c) partial warning did not appear on old_daily_key_kept");
        CHECK(17342, secret_holders(w, new_pw2).isEmpty(),
            "(c) password cleared immediately on partial warning");

        // Close dialog -> verify pendingOldDailyKeyBanner on DestinationDetailPage + screenshot!
        send_key(w, Qt::Key_Escape);
        CHECK(17343, wait_until([&] { return is_closed(dialog); }, 3000), "close after partial");
        QQuickItem* pending_banner = lookup(w, "pendingOldDailyKeyBanner");
        CHECK(17344, pending_banner && wait_until([&] { return pending_banner->isVisible(); }, 10000),
            "(c) pendingOldDailyKeyBanner did not appear on DestinationDetailPage");
        show_on_page(w, "destinationDetailPage", pending_banner);
        wait_message_shown(w, pending_banner);
        CHECK_RC(shot(w, other_shot(out_path, "m7-change-repo-password-", "m7-change-repo-password-pending-"), 17345));

        // Heal fail-remove and click «Remove Old Key» action on banner -> banner disappears!
        QFile::remove(fail_remove);
        QQuickItem* rem_btn = visible_button(pending_banner, "Remove Old Key|Alten Schlüssel entfernen");
        CHECK(17346, rem_btn && click_ui_item(w, rem_btn, "Remove Old Key"),
            "(c) Remove Old Key button on banner failed");
        CHECK(17347, wait_until([&] { return !pending_banner->isVisible(); }, 25000),
            "(c) pendingOldDailyKeyBanner did not clear after RemoveKey");
    }
    return 0;
}

} // namespace kestic::smoke
