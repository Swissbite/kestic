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

namespace kestic::smoke {

namespace {

using a11y::call;
using a11y::settle;

int open_dest_detail_for_844(QQuickWindow* w, const QString& dest_id) {
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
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
    CHECK_RC(shot(w, other_shot(out_path, "-m19-844-", "-security-")));

    // Update Saved Password… stays enabled on readOnly and passwordViaEnv destinations.
    if (!ro_id.isEmpty()) {
        CHECK_RC(open_dest_detail_for_844(w, ro_id));
        QQuickItem* ro_update = lookup(w, "updateSavedPasswordRow");
        CHECK(ro_update && ro_update->isEnabled(), "(a) readOnly must keep Update Saved Password… enabled");
    }
    if (!env_id.isEmpty()) {
        CHECK_RC(open_dest_detail_for_844(w, env_id));
        QQuickItem* env_update = lookup(w, "updateSavedPasswordRow");
        CHECK(env_update && env_update->isEnabled(), "(a) passwordViaEnv must keep Update Saved Password… enabled");
    }
    return 0;
}

int check_ac3_and_ac4_dialogs(
    QQuickWindow* w,
    const QString& lang,
    const QString& mode,
    const QString& main_id,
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
    QMetaObject::invokeMethod(upd, "reject");
    CHECK(wait_until([&] { return !is_open(upd); }, 2000), "UpdatePasswordDialog did not close");

    // AC-M19-844-4: rejected destination claims mismatch.
    call(w, "openUpdatePasswordDialog", { rej_id, QStringLiteral("Rejected-Dest") });
    CHECK(wait_until([&] { return is_open(upd); }, 2000), "UpdatePasswordDialog did not reopen for rejected");
    settle(w);
    const QString rej_text = expl->property("text").toString();
    CHECK(rej_text.contains(m3::loc(lang, "does not match", "stimmt nicht")),
        "AC-M19-844-4: rejected destination must say saved password does not match");
    QMetaObject::invokeMethod(upd, "reject");
    CHECK(wait_until([&] { return !is_open(upd); }, 2000), "UpdatePasswordDialog did not close on reject");

    // AC-M19-844-3: ChangeRepoPasswordDialog offers Update Saved Password… from the start (a)
    // and in the error banner when StoredPasswordWrong occurs (b).
    call(w, "openChangeRepoPasswordDialog", { rej_id, QStringLiteral("Rejected-Dest"), false });
    QObject* chg = lookup<QObject>(w, "changeRepoPasswordDialog");
    CHECK(chg && wait_until([&] { return is_open(chg); }, 2000), "ChangeRepoPasswordDialog did not open");
    settle(w);

    QQuickItem* hint = lookup(w, "changeRepoPasswordUpdateSavedHint");
    QQuickItem* hint_btn = lookup(w, "changeRepoPasswordUpdateSavedButton");
    CHECK(hint && hint->isVisible() && hint_btn && hint_btn->isVisible() && hint_btn->isEnabled(),
        "AC-M19-844-3 (a): Update Saved Password… must be offered from the start");

    const QString valid_pw = qEnvironmentVariable("KESTIC_SMOKE_NEW_PW");
    QQuickItem* pw1 = lookup(w, "changeRepoPasswordField");
    QQuickItem* pw2 = lookup(w, "changeRepoPasswordConfirmField");
    CHECK(pw1 && pw2, "ChangeRepoPasswordDialog password fields missing");
    pw1->setProperty("text", valid_pw);
    pw2->setProperty("text", valid_pw);
    QMetaObject::invokeMethod(chg, "submit");

    QQuickItem* err_banner = lookup(w, "changeRepoPasswordError");
    QObject* err_act = nullptr;
    CHECK(wait_until([&] {
        return !chg->property("busy").toBool()
            && err_banner && err_banner->isVisible()
            && (err_act = lookup<QObject>(w, "changeRepoPasswordErrorUpdateSavedAction")) != nullptr
            && err_act->property("enabled").toBool();
    }, 15000), "AC-M19-844-3 (b): StoredPasswordWrong must offer Update Saved Password… in error");

    LayoutInvariantOptions chg_opts;
    chg_opts.screen_name = QStringLiteral("ChangeRepoPasswordDialog-StoredWrong");
    chg_opts.layout_mode = mode;
    chg_opts.lang = lang;
    CHECK_RC(assert_window_layout_invariants(w, chg_opts, 28442));
    CHECK_RC(shot(w, other_shot(out_path, "-m19-844-", "-change-pw-error-")));

    // Clicking the error action closes ChangeRepoPasswordDialog, clears fields, and opens UpdatePasswordDialog.
    QMetaObject::invokeMethod(err_act, "trigger");
    CHECK(wait_until([&] { return !is_open(chg) && is_open(upd); }, 3000),
        "AC-M19-844-3 (b): triggering Update Saved Password… must switch dialogs");
    CHECK(pw1->property("text").toString().isEmpty() && pw2->property("text").toString().isEmpty(),
        "AC-M19-844-3: ChangeRepoPasswordDialog password fields must be cleared");
    QMetaObject::invokeMethod(upd, "reject");
    CHECK(wait_until([&] { return !is_open(upd); }, 2000), "UpdatePasswordDialog close");
    return 0;
}

int check_ac5_edit_connection(
    QQuickWindow* w,
    QObject* backend,
    const QString& lang,
    const QString& mode,
    const QString& main_id,
    const QString& out_path
) {
    backend->setProperty("expert_mode", true);
    QMetaObject::invokeMethod(w, "openDestinationEditPage", Q_ARG(QVariant, main_id));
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

    CHECK(click_ui_item(w, upd_btn, "destEditUpdatePasswordButton"), "click Update Saved Password…");
    QObject* upd = lookup<QObject>(w, "updatePasswordDialog");
    CHECK(upd && wait_until([&] { return is_open(upd); }, 2000), "UpdatePasswordDialog did not open from Edit");
    QMetaObject::invokeMethod(upd, "reject");
    CHECK(wait_until([&] { return !is_open(upd); }, 2000), "UpdatePasswordDialog did not close");
    CHECK_EQ(name_field->property("text").toString(), unsaved_name,
        "AC-M19-844-5 (b): unsaved name must survive UpdatePasswordDialog");
    CHECK(edit_page->property("dirty").toBool(), "AC-M19-844-5 (b): dirty must remain true");

    // (c) Switching to init keeps the field; switching back to connect clears repoPassword.
    QQuickItem* mode_combo = lookup(w, "destEditSetupModeCombo");
    QObject* draft = edit_page->property("draft").value<QObject*>();
    CHECK(mode_combo && draft, "SetupModeCombo or draft missing");
    mode_combo->setProperty("currentIndex", 1);
    QMetaObject::invokeMethod(mode_combo, "activated", Q_ARG(int, 1));
    QQuickItem* pw_field = nullptr;
    CHECK(wait_until([&] {
        return (pw_field = lookup(w, "destEditRepoPasswordField")) != nullptr
            && pw_field->isVisible()
            && !upd_btn->isVisible();
    }, 2000), "AC-M19-844-5 (c): init mode must show destEditRepoPasswordField and hide button");
    pw_field->setProperty("text", QStringLiteral("TempInitPassword1!"));
    CHECK(!draft->property("repoPassword").toString().isEmpty(), "repoPassword set in init mode");

    mode_combo->setProperty("currentIndex", 0);
    QMetaObject::invokeMethod(mode_combo, "activated", Q_ARG(int, 0));
    CHECK(wait_until([&] {
        return !pw_field->isVisible()
            && upd_btn->isVisible()
            && draft->property("repoPassword").toString().isEmpty();
    }, 2000), "switching init -> connect must clear repoPassword and hide field");

    LayoutInvariantOptions edit_opts;
    edit_opts.screen_name = QStringLiteral("DestinationEditPage-Connect");
    edit_opts.layout_mode = mode;
    edit_opts.lang = lang;
    CHECK_RC(assert_window_layout_invariants(w, edit_opts, 28443));
    return shot(w, other_shot(out_path, "-m19-844-", "-edit-connect-"));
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

    CHECK(!main_id.isEmpty() && !rej_id.isEmpty(), "KESTIC_SMOKE_DEST_ID / REJ_DEST_ID missing");
    CHECK(wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000), "models did not load");

    CHECK_RC(check_ac1_security_and_menu(w, lang, mode, main_id, ro_id, env_id, out_path));
    CHECK_RC(check_ac3_and_ac4_dialogs(w, lang, mode, main_id, rej_id, out_path));
    CHECK_RC(check_ac5_edit_connection(w, backend, lang, mode, main_id, out_path));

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
    (void)run_all_checks(w, backend, warnings, out_path, lang);
}

} // namespace kestic::smoke
