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

int open_dest_detail(QQuickWindow* w, const QString& dest_id) {
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    QQuickItem* row = nullptr;
    CHECK(wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w)
            && (row = lookup(w, "changeRepoPasswordRow"))
            && row->isVisible();
    }, 5000), "no «Change Repository Password…» row on DestinationDetailPage");
    settle(w);
    return 0;
}

int check_disabled_states(
    QQuickWindow* w,
    const QString& lang,
    const QString& ro_id,
    const QString& env_id,
    const QString& rej_id
) {
    if (!ro_id.isEmpty()) {
        CHECK_RC(open_dest_detail(w, ro_id));
        QQuickItem* row = lookup(w, "changeRepoPasswordRow");
        QQuickItem* reason = lookup(w, "changeRepoPasswordReasonLabel");
        CHECK(row && !row->isEnabled(), "(a) read-only destination must disable row");
        CHECK(reason && reason->isVisible() && !reason->property("text").toString().isEmpty(),
            "(a) read-only destination must show disabled reason");
    }
    if (!env_id.isEmpty()) {
        CHECK_RC(open_dest_detail(w, env_id));
        QQuickItem* row = lookup(w, "changeRepoPasswordRow");
        QQuickItem* reason = lookup(w, "changeRepoPasswordReasonLabel");
        CHECK(row && !row->isEnabled(), "(a) password_via_env must disable row");
        const QString reason_text = reason ? reason->property("text").toString() : QString();
        CHECK(reason && reason->isVisible()
                && (reason_text.contains(QStringLiteral("environment"), Qt::CaseInsensitive)
                    || reason_text.contains(QStringLiteral("Umgebungsvariable"), Qt::CaseInsensitive))
                && reason_text.contains(QStringLiteral("Shell"), Qt::CaseInsensitive),
            qPrintable(QStringLiteral("(a) password_via_env hint missing env/shell: %1").arg(reason_text)));
    }
    if (!rej_id.isEmpty()) {
        CHECK_RC(open_dest_detail(w, rej_id));
        QQuickItem* row = lookup(w, "changeRepoPasswordRow");
        QQuickItem* reason = lookup(w, "changeRepoPasswordReasonLabel");
        CHECK(row && !row->isEnabled(), "(a) passwordRejected must disable row");
        const QString reason_text = reason ? reason->property("text").toString() : QString();
        CHECK(reason && reason->isVisible()
                && reason_text.contains(m3::loc(lang, "Update the saved password", "gespeicherte Passwort aktualisieren")),
            qPrintable(QStringLiteral("(a) passwordRejected reason wrong: %1").arg(reason_text)));
    }
    return 0;
}

int check_unlocking_disables_row(QQuickWindow* w, const QString& gate_dir) {
    if (gate_dir.isEmpty()) return 0;
    QFile arm(gate_dir + QStringLiteral("/arm-unlock"));
    CHECK(arm.open(QIODevice::WriteOnly), "create arm-unlock");
    arm.close();
    QObject* unlock_act = lookup<QObject>(w, "destUnlockAction");
    QQuickItem* detail = lookup(w, "destinationDetailPage");
    QQuickItem* row = lookup(w, "changeRepoPasswordRow");
    QQuickItem* reason = lookup(w, "changeRepoPasswordReasonLabel");
    CHECK(unlock_act && detail && row && reason, "unlocking check controls missing");
    QMetaObject::invokeMethod(unlock_act, "trigger");
    QObject* dlg = lookup<QObject>(w, "releaseLockDialog");
    QObject* confirm_act = lookup<QObject>(w, "confirmReleaseLockAction");
    CHECK(dlg && confirm_act && wait_until([&] { return is_open(dlg); }, 3000),
        "releaseLockDialog did not open");
    QMetaObject::invokeMethod(confirm_act, "trigger");
    CHECK(wait_until([&] {
        return QFile::exists(gate_dir + QStringLiteral("/in-unlock"))
            && detail->property("unlocking").toBool()
            && !row->isEnabled()
            && reason->isVisible()
            && !reason->property("text").toString().isEmpty();
    }, 10000), "(a) unlocking gate (in-unlock) must disable row with visible reason");
    QFile rel(gate_dir + QStringLiteral("/rel-unlock"));
    CHECK(rel.open(QIODevice::WriteOnly), "create rel-unlock");
    rel.close();
    CHECK(wait_until([&] {
        return !detail->property("unlocking").toBool() && row->isEnabled();
    }, 10000), "(a) row must re-enable after unlock finishes");
    QFile::remove(gate_dir + QStringLiteral("/arm-unlock"));
    QFile::remove(gate_dir + QStringLiteral("/in-unlock"));
    QFile::remove(gate_dir + QStringLiteral("/rel-unlock"));
    return 0;
}

int check_busy_lock(
    QQuickWindow* w,
    QObject* dialog,
    QQuickItem* pw_field,
    QQuickItem* confirm_field,
    const QString& gate_dir
) {
    if (gate_dir.isEmpty()) return 0;
    CHECK(wait_until([&] {
        return QFile::exists(gate_dir + QStringLiteral("/in-key"))
            && dialog->property("busy").toBool();
    }, 10000), "(c) dialog did not enter busy state while gated");
    settle(w);
    QQuickItem* busy_row = lookup(w, "changeRepoPasswordBusyRow");
    QQuickItem* busy_ind = lookup(w, "changeRepoPasswordBusyIndicator");
    CHECK(!pw_field->isEnabled() && !confirm_field->isEnabled(),
        "(c) password fields must be disabled while busy");
    CHECK(!dialog->property("showCloseButton").toBool(),
        "(c) close button must be hidden while busy");
    CHECK(busy_row && busy_row->isVisible() && busy_ind && !m3::accessible_name(busy_ind).isEmpty(),
        "(c)/(d) busy row visible and BusyIndicator has Accessible.name");

    const int depth_before = a11y::stack_depth(w);
    QQuickItem* page_before = a11y::top_page(w);
    send_key(w, Qt::Key_Escape);
    settle(w);
    CHECK(is_open(dialog) && a11y::stack_depth(w) == depth_before && a11y::top_page(w) == page_before,
        "(c) Escape while busy must keep dialog open and not pop underlying page");
    send_key(w, Qt::Key_Left, Qt::AltModifier);
    settle(w);
    CHECK(is_open(dialog) && a11y::stack_depth(w) == depth_before && a11y::top_page(w) == page_before,
        "(c) Alt+Left while busy must keep dialog open and not pop underlying page");

    QFile rel(gate_dir + QStringLiteral("/rel-key"));
    CHECK(rel.open(QIODevice::WriteOnly), "create rel-key");
    rel.close();
    return 0;
}

} // namespace

int change_password_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    if (!QAccessible::isActive()) {
        QAccessible::setActive(true);
    }
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString ro_id = qEnvironmentVariable("KESTIC_SMOKE_RO_DEST_ID");
    const QString env_id = qEnvironmentVariable("KESTIC_SMOKE_ENV_DEST_ID");
    const QString rej_id = qEnvironmentVariable("KESTIC_SMOKE_REJ_DEST_ID");
    const QString gate_dir = qEnvironmentVariable("KESTIC_SMOKE_GATE_DIR");
    const QString blocked_only = qEnvironmentVariable("KESTIC_SMOKE_BLOCKED_ONLY");
    if (blocked_only == QLatin1String("1")) {
        CHECK(!dest_id.isEmpty(), "KESTIC_SMOKE_DEST_ID missing for blocked check");
        CHECK_RC(open_dest_detail(w, dest_id));
        QQuickItem* row = lookup(w, "changeRepoPasswordRow");
        QQuickItem* reason = lookup(w, "changeRepoPasswordReasonLabel");
        CHECK(row && !row->isEnabled(), "(a) blocking_kind must disable row");
        CHECK(reason && reason->isVisible() && !reason->property("text").toString().isEmpty(),
            "(a) blocking_kind with 0 backups must still show visible reason");
        return shot(w, out_path);
    }

    const QString current_pw = qEnvironmentVariable("KESTIC_SMOKE_CURRENT_PW");
    const QString new_pw = qEnvironmentVariable("KESTIC_SMOKE_NEW_PW");
    const QString new_pw2 = qEnvironmentVariable("KESTIC_SMOKE_NEW_PW2");
    const QString fail_remove = qEnvironmentVariable("KESTIC_SMOKE_FAIL_REMOVE");
    CHECK(!dest_id.isEmpty() && !current_pw.isEmpty() && !new_pw.isEmpty(),
        "KESTIC_SMOKE_* variables for #386 not set");

    // 1) Disabled states with visible reasons: read-only, password_via_env, passwordRejected.
    CHECK_RC(check_disabled_states(w, lang, ro_id, env_id, rej_id));

    // 2) Writable destination: open detail, check unlocking disables row, check row a11y, open dialog.
    CHECK_RC(open_dest_detail(w, dest_id));
    CHECK_RC(check_unlocking_disables_row(w, gate_dir));
    QQuickItem* row = lookup(w, "changeRepoPasswordRow");
    CHECK(row && row->isEnabled(), "(a) writable destination enables row");
    CHECK_EQ(row->property("text").toString(),
        m3::loc(lang, "Change Repository Password…", "Repo-Passwort ändern…"),
        "(a) row label");
    CHECK(!m3::accessible_name(row).isEmpty(), "(d) changeRepoPasswordRow Accessible.name missing");
    show_on_page(w, "destinationDetailPage", row);
    CHECK(click_ui_item(w, row, "Change Repository Password"), "row click failed");

    QObject* dialog = lookup<QObject>(w, "changeRepoPasswordDialog");
    CHECK(dialog && wait_until([&] { return is_open(dialog); }, 3000),
        "(b) dialog did not open");
    settle(w);

    // Check kit-valid info, no stale error, Accessible.name on fields & footer buttons.
    QQuickItem* kit_info = lookup(w, "changeRepoPasswordKitInfo");
    QQuickItem* err_msg = lookup(w, "changeRepoPasswordError");
    QQuickItem* pw_field = lookup(w, "changeRepoPasswordField");
    QQuickItem* confirm_field = lookup(w, "changeRepoPasswordConfirmField");
    CHECK(kit_info && kit_info->isVisible()
            && kit_info->property("plainText").toString().contains(
                m3::loc(lang, "recovery kit stays valid", "Wiederherstellungs-Kit bleibt gültig")),
        "(b) recovery kit info missing");
    CHECK(err_msg && !err_msg->isVisible(), "(c) no stale error on fresh open");
    CHECK(pw_field && confirm_field, "(b) password fields missing");
    // Qt 6 masks `QQuickAccessibleAttached::name()` whenever `state.passwordEdit` is set; screen
    // readers get the field's label from the `Label` (labelledBy) relation set by Kirigami.FormLayout,
    // and our explicit `Accessible.name` is active when `showPassword` is toggled.
    auto check_pw_a11y = [](QQuickItem* field, const QString& expected_name, QString& why) -> bool {
        auto* iface = QAccessible::queryAccessibleInterface(field);
        if (!iface || !iface->state().passwordEdit) {
            why = QStringLiteral("passwordEdit=%1").arg(iface ? iface->state().passwordEdit : -1);
            return false;
        }
        const auto rels = iface->relations(QAccessible::Label | QAccessible::Labelled);
        QString label_name;
        for (const auto& pair : rels) {
            if (pair.first && !pair.first->text(QAccessible::Name).trimmed().isEmpty()) {
                label_name = pair.first->text(QAccessible::Name).trimmed();
                break;
            }
        }
        field->setProperty("showPassword", true);
        QCoreApplication::processEvents();
        const QString revealed_name = m3::accessible_name(field);
        field->setProperty("showPassword", false);
        QCoreApplication::processEvents();
        if (label_name.isEmpty() || revealed_name != expected_name) {
            why = QStringLiteral("label='%1' revealed='%2' expected='%3' rels=%4")
                .arg(label_name, revealed_name, expected_name).arg(rels.size());
            return false;
        }
        return true;
    };
    QString pw_why, cf_why;
    CHECK(check_pw_a11y(pw_field, m3::loc(lang, "New backup password", "Neues Backup-Passwort"), pw_why)
            && check_pw_a11y(confirm_field, m3::loc(lang, "Repeat backup password", "Backup-Passwort wiederholen"), cf_why),
        qPrintable(QStringLiteral("(d) password fields a11y failed: pw=[%1] confirm=[%2]").arg(pw_why, cf_why)));

    // 3) Keyboard navigation: initial focus on newPasswordField, Return advances to confirm,
    //    Shift+Tab / Tab move focus cleanly inside dialog.
    CHECK(wait_until([&] { return a11y::focused(w) == pw_field; }, 2000),
        "(d) newPasswordField should hold initial focus");
    pw_field->setProperty("text", new_pw);
    settle(w);
    send_key(w, Qt::Key_Return);
    CHECK(wait_until([&] { return a11y::focused(w) == confirm_field; }, 2000),
        "(d) Enter on valid new password should move focus to confirm field");
    send_key(w, Qt::Key_Backtab, Qt::ShiftModifier);
    settle(w);
    CHECK(a11y::focused(w) != confirm_field && a11y::inside(a11y::focused(w), dialog),
        "(d) Shift+Tab must move focus backward inside dialog");
    send_key(w, Qt::Key_Tab, Qt::NoModifier, QStringLiteral("\t"));
    settle(w);
    CHECK(a11y::inside(a11y::focused(w), dialog),
        "(d) Tab must keep focus inside dialog");

    // 4) Show Command opens on top and Escape closes ONLY ShowCommandDialog!
    QQuickItem* show_cmd_btn = dialog_button(dialog, "Show Command|Befehl anzeigen");
    QQuickItem* cancel_btn = dialog_button(dialog, "Cancel|Abbrechen");
    QQuickItem* submit_btn = dialog_button(dialog, "Change Password|Passwort ändern");
    CHECK(show_cmd_btn && cancel_btn && submit_btn
            && !m3::accessible_name(show_cmd_btn).isEmpty()
            && !m3::accessible_name(cancel_btn).isEmpty()
            && !m3::accessible_name(submit_btn).isEmpty(),
        qPrintable(QStringLiteral("(d) footer buttons a11y: show=%1(%2) cancel=%3(%4) submit=%5(%6)")
            .arg(show_cmd_btn != nullptr)
            .arg(m3::accessible_name(show_cmd_btn))
            .arg(cancel_btn != nullptr)
            .arg(m3::accessible_name(cancel_btn))
            .arg(submit_btn != nullptr)
            .arg(m3::accessible_name(submit_btn))));
    CHECK(click_ui_item(w, show_cmd_btn, "Show Command"),
        "(b) Show Command button click failed");
    QObject* cmd_dialog = lookup<QObject>(w, "showCommandDialog");
    CHECK(cmd_dialog && wait_until([&] { return is_open(cmd_dialog); }, 3000),
        "(b) ShowCommandDialog did not open");
    send_key(w, Qt::Key_Escape);
    CHECK(wait_until([&] { return is_closed(cmd_dialog); }, 3000),
        "(d) Escape did not close ShowCommandDialog");
    CHECK(is_open(dialog),
        "(d) Escape on ShowCommandDialog must keep ChangeRepoPasswordDialog open");

    // 5) S38 live validation (leading space, >1024 B) + mismatch + submit button disabled.
    pw_field->setProperty("text", QStringLiteral(" leading"));
    settle(w);
    QQuickItem* rule_err = lookup(w, "changeRepoPasswordRuleError");
    submit_btn = dialog_button(dialog, "Change Password|Passwort ändern");
    CHECK(rule_err && rule_err->isVisible(), "(b) leading space must show S38 rule error");
    CHECK(submit_btn && !submit_btn->isEnabled(), "(b) submit disabled on rule error");

    pw_field->setProperty("text", QString(1025, QLatin1Char('x')));
    settle(w);
    const QString too_long_text = rule_err ? rule_err->property("text").toString() : QString();
    CHECK(rule_err && rule_err->isVisible() && too_long_text.contains(QStringLiteral("1024")),
        qPrintable(QStringLiteral("(b) >1024 B must show 1024-byte error, got: %1").arg(too_long_text)));

    // Mismatch check + screenshot of dialog in active state!
    pw_field->setProperty("text", new_pw);
    confirm_field->setProperty("text", QStringLiteral("mismatch-pw"));
    settle(w);
    QQuickItem* confirm_err = lookup(w, "changeRepoPasswordConfirmError");
    CHECK(confirm_err && confirm_err->isVisible(), "(b) mismatch error visible");
    CHECK(!submit_btn->isEnabled(), "(b) submit disabled on mismatch");
    CHECK_RC(shot(w, out_path));

    // 6) Escape closes dialog and clears BOTH password fields (no secret in QML properties!).
    send_key(w, Qt::Key_Escape);
    CHECK(wait_until([&] { return is_closed(dialog); }, 3000),
        "(d) Escape closes idle dialog");
    settle(w);
    CHECK(pw_field->property("text").toString().isEmpty()
            && confirm_field->property("text").toString().isEmpty(),
        "(c) Escape must clear both password fields");
    CHECK(secret_holders(w, new_pw).isEmpty(),
        "(c) new password must not remain in any QML property after Escape");

    // 7) Reopen, try current password -> specific `password_in_use` error inside dialog,
    //    and NO leak into `appBackend.last_action_error`.
    CHECK(click_ui_item(w, row, "Change Repository Password reopen"), "reopen click failed");
    CHECK(wait_until([&] { return is_open(dialog); }, 3000), "dialog did not reopen");
    pw_field->setProperty("text", current_pw);
    confirm_field->setProperty("text", current_pw);
    settle(w);
    submit_btn = dialog_button(dialog, "Change Password|Passwort ändern");
    CHECK(submit_btn && submit_btn->isEnabled(), "submit enabled for matching valid pw");
    CHECK(click_ui_item(w, submit_btn, "submit password_in_use"), "submit click failed");
    CHECK(wait_until([&] {
        return !dialog->property("busy").toBool() && err_msg->isVisible();
    }, 15000), "(c) password_in_use error did not appear");
    const QString in_use_text = err_msg->property("plainText").toString();
    CHECK(in_use_text.contains(m3::loc(lang, "already used", "bereits von einem Schlüssel")),
        qPrintable(QStringLiteral("(c) expected specific password_in_use message, got: %1").arg(in_use_text)));
    QObject* app_backend = dialog->property("appBackend").value<QObject*>();
    CHECK(app_backend && app_backend->property("last_action_error").toString().isEmpty(),
        "(c) ChangeRepositoryPassword error must not leak into appBackend.last_action_error");

    // 8) Happy path via Return key + busy-lock check (if gate_dir set) -> closes & clears fields!
    if (!gate_dir.isEmpty()) {
        QFile arm(gate_dir + QStringLiteral("/arm-key"));
        CHECK(arm.open(QIODevice::WriteOnly), "create arm-key");
        arm.close();
    }
    pw_field->setProperty("text", new_pw);
    confirm_field->setProperty("text", new_pw);
    confirm_field->forceActiveFocus(Qt::TabFocusReason);
    settle(w);
    send_key(w, Qt::Key_Return);
    CHECK_RC(check_busy_lock(w, dialog, pw_field, confirm_field, gate_dir));
    CHECK(wait_until([&] { return is_closed(dialog); }, 25000),
        "(c) dialog did not close after successful password change");
    if (!gate_dir.isEmpty()) {
        QFile::remove(gate_dir + QStringLiteral("/arm-key"));
        QFile::remove(gate_dir + QStringLiteral("/in-key"));
        QFile::remove(gate_dir + QStringLiteral("/rel-key"));
    }
    settle(w);
    CHECK(secret_holders(w, new_pw).isEmpty() && secret_holders(w, current_pw).isEmpty(),
        "(c) no password remains in QML properties after success");

    // 9) Optional partial-success (`fail-remove`) + `pendingOldDailyKeyBanner` + `RemoveKey` cleanup!
    if (!fail_remove.isEmpty() && !new_pw2.isEmpty()) {
        QFile marker(fail_remove);
        CHECK(marker.open(QIODevice::WriteOnly), "create fail-remove marker");
        marker.close();

        CHECK(click_ui_item(w, row, "reopen for partial"), "reopen click failed");
        CHECK(wait_until([&] { return is_open(dialog); }, 3000), "dialog did not reopen");
        pw_field->setProperty("text", new_pw2);
        confirm_field->setProperty("text", new_pw2);
        settle(w);
        submit_btn = dialog_button(dialog, "Change Password|Passwort ändern");
        CHECK(click_ui_item(w, submit_btn, "submit partial"), "partial submit failed");
        QQuickItem* partial = lookup(w, "changeRepoPasswordPartialWarning");
        CHECK(partial && wait_until([&] {
            return !dialog->property("busy").toBool() && partial->isVisible();
        }, 25000), "(c) partial warning did not appear on old_daily_key_kept");
        CHECK(secret_holders(w, new_pw2).isEmpty(),
            "(c) password cleared immediately on partial warning");

        // Close dialog -> verify pendingOldDailyKeyBanner on DestinationDetailPage + screenshot!
        send_key(w, Qt::Key_Escape);
        CHECK(wait_until([&] { return is_closed(dialog); }, 3000), "close after partial");
        QQuickItem* pending_banner = lookup(w, "pendingOldDailyKeyBanner");
        CHECK(pending_banner && wait_until([&] { return pending_banner->isVisible(); }, 10000),
            "(c) pendingOldDailyKeyBanner did not appear on DestinationDetailPage");
        show_on_page(w, "destinationDetailPage", pending_banner);
        wait_message_shown(w, pending_banner);
        CHECK_RC(shot(w, other_shot(out_path, "m7-change-repo-password-", "m7-change-repo-password-pending-")));

        // Trigger «Remove Old Key» while fail-remove is still armed -> error banner appears.
        QQuickItem* rem_btn = visible_button(pending_banner, "Remove Old Key|Alten Schlüssel entfernen");
        QQuickItem* rem_err = lookup(w, "removePendingOldDailyKeyError");
        CHECK(rem_btn && rem_err && click_ui_item(w, rem_btn, "Remove Old Key (fail)"),
            "(c) Remove Old Key button on banner failed");
        CHECK(wait_until([&] { return rem_err->isVisible(); }, 25000),
            "(c) removePendingOldDailyKeyError did not appear on failed RemoveKey");

        // Heal fail-remove and resolve the pending key via appBackend.removeKey directly
        // (simulating unlock retry / external RemoveKey) -> both warning and error banners hide!
        QFile::remove(fail_remove);
        QQuickItem* detail_page = lookup(w, "destinationDetailPage");
        const QString dest_id = detail_page ? detail_page->property("destinationId").toString() : QString();
        const QString pending_id = detail_page
            ? detail_page->property("currentData").toMap().value(QStringLiteral("pendingOldDailyKeyId")).toString()
            : QString();
        CHECK(!dest_id.isEmpty() && !pending_id.isEmpty(),
            "(c) destinationDetailPage missing destinationId or pendingOldDailyKeyId");
        QMetaObject::invokeMethod(
            app_backend,
            "removeKey",
            Q_ARG(QString, dest_id),
            Q_ARG(QString, pending_id)
        );
        CHECK(wait_until([&] {
            return !pending_banner->isVisible() && !rem_err->isVisible();
        }, 25000), "(c) pendingOldDailyKeyBanner and removePendingOldDailyKeyError did not clear after RemoveKey");
    }
    return 0;
}

} // namespace kestic::smoke
