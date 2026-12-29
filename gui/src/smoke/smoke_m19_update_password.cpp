// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M19-#844 (`AC-M19-844-1`, `AC-M19-844-3`, `AC-M19-844-4`, `AC-M19-844-5`):
// GUI smoke checks for moving «Update Saved Password…» into Security, removing it from `⋮`,
// offering it inside ChangeRepoPasswordDialog, contextual UpdatePasswordDialog text, and
// Edit Connection connect vs init password behavior.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_layout_invariants.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m4_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"
#include <QQuickItem>
#include <QSignalSpy>

namespace kestic::smoke {

namespace {

using a11y::call;
using a11y::settle;

int open_dest_detail_for_844(QQuickWindow* w, const QString& dest_id) {
    CHECK(QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id)),
        "invoke openDestinationDetailById");
    QQuickItem* row = nullptr;
    CHECK(wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w)
            && (row = lookup(w, "updateSavedPasswordRow"))
            && row->isVisible();
    }, 5000), "updateSavedPasswordRow not visible on DestinationDetailPage");
    settle(w);
    return 0;
}

int check_ac1_security_and_menu(
    QQuickWindow* w,
    const QString& lang,
    const QString& mode,
    const QString& main_id,
    const QString& ro_id,
    const QString& env_id,
    const QString& rej_id,
    const QString& out_path
) {
    CHECK_RC(open_dest_detail_for_844(w, main_id));
    QQuickItem* update_row = lookup(w, "updateSavedPasswordRow");
    QQuickItem* update_sub = lookup(w, "updateSavedPasswordSubtitle");
    QQuickItem* change_row = lookup(w, "changeRepoPasswordRow");
    QQuickItem* change_sub = lookup(w, "changeRepoPasswordSubtitle");
    CHECK(update_row && update_sub && change_row && change_sub, "Security rows missing");
    CHECK(update_row->isEnabled() && change_row->isEnabled(), "Security rows must be enabled");

    const qreal update_y = update_row->mapToGlobal(QPointF(0.0, 0.0)).y();
    const qreal change_y = change_row->mapToGlobal(QPointF(0.0, 0.0)).y();
    CHECK(update_y < change_y, "(a) Update Saved Password… must be above Change Repository Password…");

    CHECK_EQ(update_sub->property("text").toString(),
        m3::loc(lang,
            "The password was changed on another computer.",
            "Das Passwort wurde auf einem anderen Computer geändert."),
        "(a) Update Saved Password subtitle");
    CHECK_EQ(change_sub->property("text").toString(),
        m3::loc(lang,
            "Set a new password. Other computers will need it too.",
            "Ein neues Passwort festlegen. Andere Computer brauchen es dann auch."),
        "(a) Change Repository Password subtitle");

    CHECK(lookup<QObject>(w, "destUpdatePasswordAction") == nullptr,
        "(b) ⋮ menu must no longer contain destUpdatePasswordAction");

    LayoutInvariantOptions opts;
    opts.screen_name = QStringLiteral("DestinationDetailPage-Security");
    opts.layout_mode = mode;
    opts.lang = lang;
    CHECK_RC(assert_window_layout_invariants(w, opts, 28441));
    CHECK_RC(shot(w, other_shot(out_path, "m19-844-", "m19-844-security-")));

    // Update Saved Password… stays enabled on readOnly and passwordViaEnv destinations,
    // while Change Repository Password… is disabled on both.
    CHECK_RC(open_dest_detail_for_844(w, ro_id));
    QQuickItem* ro_update = lookup(w, "updateSavedPasswordRow");
    QQuickItem* ro_change = lookup(w, "changeRepoPasswordRow");
    CHECK(ro_update && ro_update->isEnabled(), "(a) readOnly must keep Update Saved Password… enabled");
    CHECK(ro_change && !ro_change->isEnabled(), "(a) readOnly must disable Change Repository Password…");

    CHECK_RC(open_dest_detail_for_844(w, env_id));
    QQuickItem* env_update = lookup(w, "updateSavedPasswordRow");
    QQuickItem* env_change = lookup(w, "changeRepoPasswordRow");
    CHECK(env_update && env_update->isEnabled(), "(a) passwordViaEnv must keep Update Saved Password… enabled");
    CHECK(env_change && !env_change->isEnabled(), "(a) passwordViaEnv must disable Change Repository Password…");

    // Password-rejected banner action remains present on rejected destinations.
    CHECK_RC(open_dest_detail_for_844(w, rej_id));
    QObject* rej_banner_act = lookup<QObject>(w, "destPasswordRejectedUpdateAction");
    CHECK(rej_banner_act && rej_banner_act->property("enabled").toBool(),
        "DestinationDetailPage password-rejected banner must keep Update Saved Password… action");
    return 0;
}

int check_ac3_and_ac4_dialogs(
    QQuickWindow* w,
    QObject* backend,
    const QString& lang,
    const QString& mode,
    const QString& main_id,
    const QString& env_id,
    const QString& rej_id,
    const QString& out_path
) {
    // AC-M19-844-4: non-rejected destination explains what the dialog does without claiming mismatch.
    call(w, "openUpdatePasswordDialog", { main_id, QStringLiteral("NAS <Main> & Co") });
    QObject* upd = lookup<QObject>(w, "updatePasswordDialog");
    CHECK(upd && wait_until([&] { return is_open(upd); }, 2000), "UpdatePasswordDialog did not open");
    settle(w);
    QQuickItem* expl = lookup(w, "updatePasswordExplanation");
    CHECK(expl, "updatePasswordExplanation missing");
    const QString normal_text = expl->property("text").toString();
    CHECK(!normal_text.contains(m3::loc(lang, "does not match", "stimmt nicht")),
        "AC-M19-844-4: non-rejected destination must not claim mismatch");
    CHECK(normal_text.contains(QStringLiteral("NAS <Main> & Co")),
        "AC-M19-844-4: V-06 plain text destination name");
    CHECK(QMetaObject::invokeMethod(upd, "reject"), "invoke UpdatePasswordDialog.reject");
    CHECK(wait_until([&] { return !is_open(upd); }, 2000), "UpdatePasswordDialog did not close");

    // handleGlobalEscape() must not close UpdatePasswordDialog while pendingRequest != 0,
    // and must close it once pendingRequest == 0.
    call(w, "openUpdatePasswordDialog", { main_id, QStringLiteral("NAS-Guard") });
    CHECK(wait_until([&] { return is_open(upd); }, 2000), "UpdatePasswordDialog did not open for escape guard");
    settle(w);
    upd->setProperty("pendingRequest", 99999);
    QVariant esc_ret;
    CHECK(QMetaObject::invokeMethod(w, "handleGlobalEscape",
        Q_RETURN_ARG(QVariant, esc_ret), Q_ARG(QVariant, QVariant())),
        "invoke handleGlobalEscape with pendingRequest");
    CHECK(is_open(upd), "AC-M19-844-4: handleGlobalEscape must not close while pendingRequest != 0");
    upd->setProperty("pendingRequest", 0);
    CHECK(QMetaObject::invokeMethod(w, "handleGlobalEscape",
        Q_RETURN_ARG(QVariant, esc_ret), Q_ARG(QVariant, QVariant())),
        "invoke handleGlobalEscape when idle");
    CHECK(wait_until([&] { return !is_open(upd); }, 2000),
        "AC-M19-844-4: handleGlobalEscape must close when pendingRequest == 0");

    // AC-M19-844-4: rejected destination claims mismatch.
    call(w, "openUpdatePasswordDialog", { rej_id, QStringLiteral("Rejected-Dest") });
    CHECK(wait_until([&] { return is_open(upd); }, 2000), "UpdatePasswordDialog did not reopen for rejected");
    settle(w);
    const QString rej_text = expl->property("text").toString();
    CHECK(rej_text.contains(m3::loc(lang, "does not match", "stimmt nicht")),
        "AC-M19-844-4: rejected destination must say saved password does not match");
    CHECK(QMetaObject::invokeMethod(upd, "reject"), "invoke UpdatePasswordDialog.reject");
    CHECK(wait_until([&] { return !is_open(upd); }, 2000), "UpdatePasswordDialog did not close on reject");

    // AC-M19-844-3: Open ChangeRepoPasswordDialog from Security row on main_id, verify localized
    // hint/button labels, verify error action is hidden initially, and switch via
    // changeRepoPasswordUpdateSavedButton — focus must land inside UpdatePasswordDialog and return
    // to changeRepoPasswordRow on close.
    CHECK_RC(open_dest_detail_for_844(w, main_id));
    QQuickItem* change_row = lookup(w, "changeRepoPasswordRow");
    CHECK(change_row, "changeRepoPasswordRow missing");
    change_row->forceActiveFocus(Qt::TabFocusReason);
    CHECK(wait_until([&] { return w->activeFocusItem() == change_row; }, 1000),
        "focus changeRepoPasswordRow before opening dialog");
    send_key(w, Qt::Key_Space, Qt::NoModifier, QStringLiteral(" "));
    QObject* chg = lookup<QObject>(w, "changeRepoPasswordDialog");
    CHECK(chg && wait_until([&] { return is_open(chg); }, 2000), "ChangeRepoPasswordDialog did not open");
    settle(w);

    QQuickItem* hint = lookup(w, "changeRepoPasswordUpdateSavedHint");
    QQuickItem* hint_btn = lookup(w, "changeRepoPasswordUpdateSavedButton");
    CHECK(hint && hint->isVisible() && hint_btn && hint_btn->isVisible() && hint_btn->isEnabled(),
        "AC-M19-844-3 (a): Update Saved Password… must be offered from the start");
    QQuickItem* hint_label = nullptr;
    const QList<QQuickItem*> hint_children = hint->childItems();
    for (QQuickItem* child : hint_children) {
        if (child->inherits("QQuickLabel")) {
            hint_label = child;
            break;
        }
    }
    CHECK(hint_label, "changeRepoPasswordUpdateSavedHint label missing");
    CHECK_EQ(hint_label->property("text").toString(),
        m3::loc(lang,
            "Was the password changed on another computer?",
            "Wurde das Passwort auf einem anderen Computer geändert?"),
        "AC-M19-844-3 (a): hint label text");
    CHECK_EQ(hint_btn->property("text").toString(),
        m3::loc(lang, "Update Saved Password…", "Gespeichertes Passwort aktualisieren…"),
        "AC-M19-844-3 (a): hint button text");

    QObject* err_act_init = lookup<QObject>(w, "changeRepoPasswordErrorUpdateSavedAction");
    CHECK(err_act_init != nullptr, "changeRepoPasswordErrorUpdateSavedAction missing");
    CHECK(!err_act_init->property("visible").toBool() && !err_act_init->property("enabled").toBool(),
        "AC-M19-844-3 (b): error Update Saved Password… action must stay hidden/disabled on idle dialog");

    CHECK(click_ui_item(w, hint_btn, "changeRepoPasswordUpdateSavedButton"),
        "click changeRepoPasswordUpdateSavedButton");
    CHECK(wait_until([&] { return !is_open(chg) && is_open(upd); }, 3000),
        "AC-M19-844-3 (a): hint button must switch to UpdatePasswordDialog");
    QQuickItem* upd_field = lookup(w, "updatePasswordField");
    CHECK(upd_field && wait_until([&] {
        QQuickItem* f = w->activeFocusItem();
        return f && (f == upd_field || upd_field->isAncestorOf(f));
    }, 2000), "AC-M19-844-3 / NFR-09: focus must land inside UpdatePasswordDialog after switch");

    // Nested ShowCommandDialog opened from inside UpdatePasswordDialog must return focus to its
    // in-dialog opener on close rather than leaving focus outside or clobbering the outer opener.
    QQuickItem* show_cmd_btn = dialog_button(upd, "Show Command|Befehl anzeigen");
    CHECK(show_cmd_btn != nullptr, "UpdatePasswordDialog Show Command button missing");
    show_cmd_btn->forceActiveFocus(Qt::TabFocusReason);
    CHECK(wait_until([&] { return w->activeFocusItem() == show_cmd_btn; }, 1000),
        "focus Show Command button inside UpdatePasswordDialog");
    send_key(w, Qt::Key_Space, Qt::NoModifier, QStringLiteral(" "));
    QObject* show_cmd = lookup<QObject>(w, "showCommandDialog");
    CHECK(show_cmd && wait_until([&] { return is_open(show_cmd); }, 2000),
        "nested ShowCommandDialog did not open from UpdatePasswordDialog");
    send_key(w, Qt::Key_Escape, Qt::NoModifier);
    CHECK(wait_until([&] { return !is_open(show_cmd) && is_open(upd); }, 2000),
        "Escape on nested ShowCommandDialog must keep UpdatePasswordDialog open");
    CHECK(wait_until([&] { return w->activeFocusItem() == show_cmd_btn; }, 2000),
        "NFR-09: closing nested ShowCommandDialog must restore focus to its in-dialog opener");

    CHECK(QMetaObject::invokeMethod(upd, "reject"), "invoke UpdatePasswordDialog.reject");
    CHECK(wait_until([&] { return !is_open(upd); }, 2000), "UpdatePasswordDialog did not close");
    CHECK(wait_until([&] {
        QQuickItem* f = w->activeFocusItem();
        return f && (f == change_row || change_row->isAncestorOf(f));
    }, 2000), "AC-M19-844-3 / NFR-09: focus must return to changeRepoPasswordRow on close");

    // AC-M19-844-3 (b): A non-StoredPasswordWrong failure (passwordViaEnv) must keep
    // changeRepoPasswordErrorUpdateSavedAction hidden and disabled.
    const QString valid_pw = qEnvironmentVariable("KESTIC_SMOKE_NEW_PW");
    CHECK(!valid_pw.isEmpty(), "KESTIC_SMOKE_NEW_PW missing");
    QQuickItem* pw1 = lookup(w, "changeRepoPasswordField");
    QQuickItem* pw2 = lookup(w, "changeRepoPasswordConfirmField");
    QQuickItem* err_banner = lookup(w, "changeRepoPasswordError");
    CHECK(pw1 && pw2 && err_banner, "ChangeRepoPasswordDialog fields or error banner missing");

    call(w, "openChangeRepoPasswordDialog", { env_id, QStringLiteral("Legacy-Env"), false });
    CHECK(wait_until([&] { return is_open(chg); }, 2000), "ChangeRepoPasswordDialog did not open for env_id");
    settle(w);
    pw1->setProperty("text", valid_pw);
    pw2->setProperty("text", valid_pw);
    CHECK(QMetaObject::invokeMethod(chg, "submit"), "invoke ChangeRepoPasswordDialog.submit on env_id");
    CHECK(wait_until([&] {
        return !chg->property("busy").toBool() && err_banner->isVisible();
    }, 10000), "AC-M19-844-3 (b): env_id must show non-StoredPasswordWrong error");
    CHECK(!err_act_init->property("visible").toBool() && !err_act_init->property("enabled").toBool(),
        "AC-M19-844-3 (b): non-StoredPasswordWrong failure must keep Update Saved Password… action hidden/disabled");
    CHECK(QMetaObject::invokeMethod(chg, "reject"), "invoke ChangeRepoPasswordDialog.reject after env_id");
    CHECK(wait_until([&] { return !is_open(chg); }, 2000), "ChangeRepoPasswordDialog did not close after env_id");

    // AC-M19-844-3 (b): ChangeRepoPasswordDialog offers Update Saved Password… in the error banner
    // when StoredPasswordWrong occurs.
    call(w, "openChangeRepoPasswordDialog", { rej_id, QStringLiteral("Rejected-Dest"), false });
    CHECK(chg && wait_until([&] { return is_open(chg); }, 2000), "ChangeRepoPasswordDialog did not open for rej_id");
    settle(w);

    pw1->setProperty("text", valid_pw);
    pw2->setProperty("text", valid_pw);
    CHECK(QMetaObject::invokeMethod(chg, "submit"), "invoke ChangeRepoPasswordDialog.submit on rej_id");

    QObject* err_act = nullptr;
    CHECK(wait_until([&] {
        return !chg->property("busy").toBool()
            && err_banner->isVisible()
            && (err_act = lookup<QObject>(w, "changeRepoPasswordErrorUpdateSavedAction")) != nullptr
            && err_act->property("enabled").toBool();
    }, 15000), "AC-M19-844-3 (b): StoredPasswordWrong must offer Update Saved Password… in error");

    LayoutInvariantOptions chg_opts;
    chg_opts.screen_name = QStringLiteral("ChangeRepoPasswordDialog-StoredWrong");
    chg_opts.layout_mode = mode;
    chg_opts.lang = lang;
    CHECK_RC(assert_window_layout_invariants(w, chg_opts, 28442));
    CHECK_RC(shot(w, other_shot(out_path, "m19-844-", "m19-844-change-pw-error-")));

    // Clicking the error action closes ChangeRepoPasswordDialog, clears fields, and opens
    // UpdatePasswordDialog with the mismatch explanation.
    CHECK(QMetaObject::invokeMethod(err_act, "trigger"), "trigger changeRepoPasswordErrorUpdateSavedAction");
    CHECK(wait_until([&] { return !is_open(chg) && is_open(upd); }, 3000),
        "AC-M19-844-3 (b): triggering Update Saved Password… must switch dialogs");
    CHECK(pw1->property("text").toString().isEmpty() && pw2->property("text").toString().isEmpty(),
        "AC-M19-844-3: ChangeRepoPasswordDialog password fields must be cleared");
    CHECK(expl->property("text").toString().contains(m3::loc(lang, "does not match", "stimmt nicht")),
        "AC-M19-844-3: error switch must show mismatch explanation");
    CHECK(QMetaObject::invokeMethod(upd, "reject"), "invoke UpdatePasswordDialog.reject after error switch");
    CHECK(wait_until([&] { return !is_open(upd); }, 2000), "UpdatePasswordDialog close after error switch");

    // When the daemon clears passwordRejected on rej_id (saving the real password), reopening
    // UpdatePasswordDialog for the same rej_id must clear the mismatch explanation.
    const QString rej_valid_pw = qEnvironmentVariable("KESTIC_SMOKE_REJ_VALID_PW");
    if (lang == QLatin1String("de")) {
        CHECK(!rej_valid_pw.isEmpty(), "KESTIC_SMOKE_REJ_VALID_PW missing in de run");
    }
    if (!rej_valid_pw.isEmpty()) {
        const QMetaObject* backend_meta = backend->metaObject();
        const int models_sig_idx = backend_meta->indexOfSignal("modelsUpdated()");
        CHECK(models_sig_idx >= 0, "modelsUpdated() signal missing");
        QSignalSpy models_spy(backend, backend_meta->method(models_sig_idx));
        CHECK(models_spy.isValid(), "QSignalSpy on modelsUpdated() must be valid");

        call(w, "openUpdatePasswordDialog", { rej_id, QStringLiteral("Rejected-Dest") });
        CHECK(wait_until([&] { return is_open(upd); }, 2000),
            "UpdatePasswordDialog did not reopen to save valid password for rej_id");
        settle(w);
        upd_field->setProperty("text", rej_valid_pw);
        QObject* save_act = lookup<QObject>(w, "updatePasswordSaveAction");
        CHECK(save_act && save_act->property("enabled").toBool(), "updatePasswordSaveAction must be enabled");
        CHECK(QMetaObject::invokeMethod(save_act, "trigger"), "trigger updatePasswordSaveAction");
        CHECK(wait_until([&] { return !is_open(upd) && models_spy.count() >= 1; }, 15000),
            "AC-M19-844-4: saving valid password on rej_id must close dialog and emit modelsUpdated");

        // Run RejDocs so the daemon clears passwordRejected on rej_id after a successful backup.
        const QString rej_backup_id = backup_id_at(w, 0);
        CHECK(!rej_backup_id.isEmpty(), "RejDocs backup_id_at(0) missing");
        CHECK(QMetaObject::invokeMethod(backend, "startBackup", Q_ARG(QString, rej_backup_id)),
            "invoke startBackup for RejDocs");
        CHECK(wait_until([&] {
            QVariant dest_var;
            if (!QMetaObject::invokeMethod(w, "findDestinationData",
                    Q_RETURN_ARG(QVariant, dest_var), Q_ARG(QVariant, rej_id))) {
                return false;
            }
            const QVariantMap dest_map = dest_var.toMap();
            return !dest_map.isEmpty() && !dest_map.value(QStringLiteral("passwordRejected")).toBool();
        }, 20000), "AC-M19-844-4: successful backup on rej_id must clear passwordRejected in daemon model");

        call(w, "openUpdatePasswordDialog", { rej_id, QStringLiteral("Rejected-Dest") });
        CHECK(wait_until([&] { return is_open(upd); }, 2000),
            "UpdatePasswordDialog did not reopen for rej_id after passwordRejected cleared");
        settle(w);
        CHECK(!expl->property("text").toString().contains(m3::loc(lang, "does not match", "stimmt nicht")),
            "AC-M19-844-4: reopening rej_id after passwordRejected cleared must show non-mismatch text");
        CHECK(QMetaObject::invokeMethod(upd, "reject"), "invoke UpdatePasswordDialog.reject after rej_id clear");
        CHECK(wait_until([&] { return !is_open(upd); }, 2000), "UpdatePasswordDialog close after rej_id clear");
    }

    // Reopening UpdatePasswordDialog for the same destination after mismatch state changes
    // (true -> false) must refresh and show the non-mismatch explanation.
    call(w, "openUpdatePasswordDialogForMismatch", { main_id, QStringLiteral("NAS-Main") });
    CHECK(wait_until([&] { return is_open(upd); }, 2000),
        "UpdatePasswordDialog did not open with mismatch hint");
    settle(w);
    CHECK(expl->property("text").toString().contains(m3::loc(lang, "does not match", "stimmt nicht")),
        "AC-M19-844-4: mismatch hint must show mismatch text");
    CHECK(QMetaObject::invokeMethod(upd, "reject"), "invoke UpdatePasswordDialog.reject after mismatch hint");
    CHECK(wait_until([&] { return !is_open(upd); }, 2000), "UpdatePasswordDialog close after mismatch hint");

    call(w, "openUpdatePasswordDialog", { main_id, QStringLiteral("NAS-Main") });
    CHECK(wait_until([&] { return is_open(upd); }, 2000),
        "UpdatePasswordDialog did not reopen for same main_id");
    settle(w);
    CHECK(!expl->property("text").toString().contains(m3::loc(lang, "does not match", "stimmt nicht")),
        "AC-M19-844-4: reopening same dest after mismatch cleared must show non-mismatch text");
    CHECK(QMetaObject::invokeMethod(upd, "reject"), "invoke UpdatePasswordDialog.reject");
    CHECK(wait_until([&] { return !is_open(upd); }, 2000), "UpdatePasswordDialog close");
    return 0;
}

int check_ac5_edit_connection(
    QQuickWindow* w,
    QObject* backend,
    const QString& lang,
    const QString& mode,
    const QString& main_id
) {
    backend->setProperty("expert_mode", true);
    CHECK(QMetaObject::invokeMethod(w, "openDestinationEditPage", Q_ARG(QVariant, main_id)),
        "invoke openDestinationEditPage");
    QQuickItem* edit_page = nullptr;
    QQuickItem* upd_btn = nullptr;
    CHECK(wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w)
            && (edit_page = lookup(w, "destinationEditPage")) != nullptr
            && (upd_btn = lookup(w, "destEditUpdatePasswordButton")) != nullptr
            && upd_btn->isVisible();
    }, 5000), "AC-M19-844-5 (a): Edit Connection must show Update Saved Password… button in connect mode");
    settle(w);
    CHECK(m3::count_visible(w, "destEditRepoPasswordField") == 0,
        "AC-M19-844-5 (a): connect mode must hide destEditRepoPasswordField");

    // (b) Unsaved changes survive opening and closing UpdatePasswordDialog.
    QQuickItem* name_field = lookup(w, "destEditNameField");
    CHECK(name_field, "destEditNameField missing");
    const QString unsaved_name = QStringLiteral("NAS-Unsaved-Edit");
    name_field->setProperty("text", unsaved_name);
    CHECK(wait_until([&] { return edit_page->property("dirty").toBool(); }, 2000),
        "AC-M19-844-5 (b): editing name must mark page dirty");

    show_on_page(w, "destinationEditPage", upd_btn);
    CHECK(click_ui_item(w, upd_btn, "destEditUpdatePasswordButton"), "click Update Saved Password…");
    QObject* upd = lookup<QObject>(w, "updatePasswordDialog");
    CHECK(upd && wait_until([&] { return is_open(upd); }, 2000), "UpdatePasswordDialog did not open from Edit");
    CHECK(QMetaObject::invokeMethod(upd, "reject"), "invoke UpdatePasswordDialog.reject from Edit");
    CHECK(wait_until([&] { return !is_open(upd); }, 2000), "UpdatePasswordDialog did not close");
    CHECK_EQ(name_field->property("text").toString(), unsaved_name,
        "AC-M19-844-5 (b): unsaved name must survive UpdatePasswordDialog");
    CHECK(edit_page->property("dirty").toBool(), "AC-M19-844-5 (b): dirty must remain true");

    // (c) Switching to init keeps the field; switching back to connect clears repoPassword and repoPasswordConfirm.
    const QString new_pw = qEnvironmentVariable("KESTIC_SMOKE_NEW_PW");
    CHECK(!new_pw.isEmpty(), "KESTIC_SMOKE_NEW_PW missing");
    QQuickItem* mode_combo = lookup(w, "destEditSetupModeCombo");
    QObject* draft = edit_page->property("draft").value<QObject*>();
    CHECK(mode_combo && draft, "SetupModeCombo or draft missing");
    mode_combo->setProperty("currentIndex", 1);
    CHECK(QMetaObject::invokeMethod(mode_combo, "activated", Q_ARG(int, 1)),
        "invoke destEditSetupModeCombo.activated(1)");
    QQuickItem* pw_field = nullptr;
    CHECK(wait_until([&] {
        return (pw_field = lookup(w, "destEditRepoPasswordField")) != nullptr
            && pw_field->isVisible()
            && !upd_btn->isVisible();
    }, 2000), "AC-M19-844-5 (c): init mode must show destEditRepoPasswordField and hide button");
    pw_field->setProperty("text", new_pw);
    draft->setProperty("repoPasswordConfirm", new_pw);
    CHECK(!draft->property("repoPassword").toString().isEmpty(), "repoPassword set in init mode");
    CHECK(!draft->property("repoPasswordConfirm").toString().isEmpty(), "repoPasswordConfirm set in init mode");

    mode_combo->setProperty("currentIndex", 0);
    CHECK(QMetaObject::invokeMethod(mode_combo, "activated", Q_ARG(int, 0)),
        "invoke destEditSetupModeCombo.activated(0)");
    CHECK(wait_until([&] {
        return !pw_field->isVisible()
            && upd_btn->isVisible()
            && draft->property("repoPassword").toString().isEmpty()
            && draft->property("repoPasswordConfirm").toString().isEmpty();
    }, 2000), "switching init -> connect must clear repoPassword and repoPasswordConfirm and hide field");

    LayoutInvariantOptions edit_opts;
    edit_opts.screen_name = QStringLiteral("DestinationEditPage-Connect");
    edit_opts.layout_mode = mode;
    edit_opts.lang = lang;
    return assert_window_layout_invariants(w, edit_opts, 28443);
}

int run_all_checks(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang
) {
    const QString main_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString ro_id = qEnvironmentVariable("KESTIC_SMOKE_RO_DEST_ID");
    const QString env_id = qEnvironmentVariable("KESTIC_SMOKE_ENV_DEST_ID");
    const QString rej_id = qEnvironmentVariable("KESTIC_SMOKE_REJ_DEST_ID");
    const QString mode = w->property("narrowMode").toBool()
        ? QStringLiteral("narrow")
        : QStringLiteral("wide");

    CHECK(!main_id.isEmpty() && !ro_id.isEmpty() && !env_id.isEmpty() && !rej_id.isEmpty(),
        "KESTIC_SMOKE_*_DEST_ID missing");
    CHECK(wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000), "models did not load");

    CHECK_RC(check_ac1_security_and_menu(w, lang, mode, main_id, ro_id, env_id, rej_id, out_path));
    CHECK_RC(check_ac3_and_ac4_dialogs(w, backend, lang, mode, main_id, env_id, rej_id, out_path));
    CHECK_RC(check_ac5_edit_connection(w, backend, lang, mode, main_id));

    smoke_finish("M19", warnings.get(), w, out_path);
    return 0;
}

} // namespace

void run_m19_844_update_password_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang
) {
    const int rc = run_all_checks(w, backend, warnings, out_path, lang);
    if (rc != 0) {
        smoke_fail("M19", QStringLiteral("Issue #844 smoke failed with code %1, see stderr").arg(rc));
    }
}

} // namespace kestic::smoke
