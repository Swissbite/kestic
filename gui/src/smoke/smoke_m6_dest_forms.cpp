// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S38, M6-S51, M6-S60 and #366 destination form smoke scenes: shell environment copy,
// destination repository info, password rule warnings, and REST HTTP hint.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"
#include <QClipboard>
#include <QCoreApplication>
#include <QGuiApplication>
#include <QPointF>
#include <QQmlContext>
#include <QQmlExpression>
#include <QQuickItem>
#include <QStringList>

namespace kestic::smoke {

namespace {

using a11y::call;
using a11y::settle;

// AC-M6-60-2 (a), (d): «Copy Shell Environment» in the menu of a destination puts on the
// clipboard a translated comment line for a new terminal session, one `unset` line (also for a
// local destination, which clears the variables of other kinds), then one `export` line per
// variable: the repository first, then the password command.
int shell_environment_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000);
    const QString did = destination_id_at(w, 0);
    CHECK(!did.isEmpty(), "needs one destination");
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, did));
    CHECK(wait_until([&] { return lookup(w, "destinationDetailPage") != nullptr; }, 5000), "no destination detail");
    settle(w);
    QObject* action = nullptr;
    CHECK(wait_until([&] {
        finish_incubation(w);
        return (action = lookup<QObject>(w, "destCopyShellEnvironmentAction")) != nullptr;
    }, 2000), "the menu has no «Copy Shell Environment»");
    CHECK(action->property("enabled").toBool(), "«Copy Shell Environment» is disabled");
    const QString label = lang == QLatin1String("de") ? QStringLiteral("Shell-Umgebung kopieren")
                                                      : QStringLiteral("Copy Shell Environment");
    CHECK_EQ(action->property("text").toString(), label, "the entry has a wrong text");
    QGuiApplication::clipboard()->clear();
    QMetaObject::invokeMethod(action, "trigger");
    QString copied;
    CHECK(wait_until([&] {
        copied = QGuiApplication::clipboard()->text();
        return !copied.isEmpty();
    }, 2000), "nothing on the clipboard");
    const QStringList lines = copied.split(QLatin1Char('\n'), Qt::SkipEmptyParts);
    CHECK(lines.size() >= 4, qPrintable(QStringLiteral("(a) too few lines: %1").arg(copied)));
    const QString note = lang == QLatin1String("de")
                             ? QStringLiteral("# In eine eigene, neue Terminal-Sitzung einfügen.")
                             : QStringLiteral("# Paste into a new terminal session of its own.");
    CHECK_EQ(lines.at(0), note, "(d) the comment line for a new terminal session first");
    CHECK(lines.at(1).startsWith(QStringLiteral("unset -v RESTIC_PASSWORD ")),
          qPrintable(QStringLiteral("(a) the unset line second: %1").arg(copied)));
    CHECK(lines.at(2).startsWith(QStringLiteral("export RESTIC_REPOSITORY=")),
          qPrintable(QStringLiteral("(a) the repository after the unset line: %1").arg(copied)));
    CHECK_EQ(lines.at(3), QStringLiteral("export RESTIC_PASSWORD_COMMAND='kestic secret get %1'").arg(did),
             "(a) the password command");
    const QStringList exports = lines.mid(2);
    for (const QString& line : exports) {
        CHECK(line.startsWith(QStringLiteral("export ")),
              qPrintable(QStringLiteral("(a) not an export line: %1").arg(line)));
    }
    return shot(w, out_path);
}

// AC-M6-51-1 (a), (b): the detail page of a destination names the repository ID, and the format
// version only when the test passes one (a reachable destination).
int destination_repository_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000);
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, destination_id_at(w, 0)));
    CHECK(wait_until([&] { return lookup(w, "destinationDetailPage") != nullptr; }, 5000), "no destination detail");
    settle(w);
    QQuickItem* line = lookup(w, "destRepositoryLabel");
    CHECK(line != nullptr && line->isVisible(), "(a) no repository line");
    const QString text = line->property("text").toString();
    const QString id = qEnvironmentVariable("KESTIC_SMOKE_REPOSITORY_ID");
    CHECK(id.size() == 64 && text.contains(id), qPrintable(QStringLiteral("(a) the repository ID: %1").arg(text)));
    CHECK(text.startsWith(QStringLiteral("Repository ")), qPrintable(QStringLiteral("(a) the line starts with «Repository»: %1").arg(text)));
    const QString version = qEnvironmentVariable("KESTIC_SMOKE_REPOSITORY_VERSION");
    const QString marker = lang == QLatin1String("de") ? QStringLiteral("Format-Version") : QStringLiteral("Format version");
    if (version.isEmpty()) {
        CHECK(!text.contains(marker), qPrintable(QStringLiteral("(b) a version while unreachable: %1").arg(text)));
    } else {
        CHECK(text.endsWith(QStringLiteral("%1 %2").arg(marker, version)),
              qPrintable(QStringLiteral("(b) the format version: %1").arg(text)));
    }
    return shot(w, out_path);
}


struct RuleCodes {
    int c_shown;
    int c_text;
    int c_locked;
    int c_hidden;
    int c_open;
};

// AC-M6-38-2 in one password field `field_name`: each of `refused` shows `message` in
// `error_name` (a) and keeps `locked` (Next or Save) disabled (b); `accepted` hides the warning
// and, when `unlocks`, enables `locked` again. Typing in the password of an existing repository
// asks for a new connection test; `verify_draft` stands for a passed one after each entry.
int check_password_rule(QQuickWindow* w, const char* field_name, const char* error_name, QObject* locked,
    const char* confirm_name, const QString& message, bool unlocks, [[maybe_unused]] const RuleCodes& rc, QObject* verify_draft = nullptr) {
    QQuickItem* field = lookup(w, field_name);
    QQuickItem* confirm = confirm_name ? lookup(w, confirm_name) : nullptr;
    CHECK2(field != nullptr, locked != nullptr, qPrintable(QStringLiteral("%1 or its button missing").arg(QLatin1String(field_name))));
    const auto enter = [&](const QString& text) {
        field->setProperty("text", text);
        if (confirm) {
            confirm->setProperty("text", text);
        }
        if (verify_draft) {
            verify_draft->setProperty("connectionVerified", true);
        }
        settle(w);
    };
    const QStringList refused = { QStringLiteral(" secret"), QStringLiteral("secret "), QStringLiteral("se\tcret"),
        QStringLiteral("secret\n") };
    for (qsizetype i = 0; i < refused.size(); ++i) {
        enter(refused.at(i));
        QQuickItem* error = lookup(w, error_name);
        CHECK(wait_until([&] { return error && error->isVisible(); }, 2000),
            qPrintable(QStringLiteral("(a) no warning below %1 for case %2").arg(QLatin1String(field_name)).arg(i)));
        CHECK_EQ(error->property("text").toString(), message, "(a) the text of the warning");
        CHECK(!locked->property("enabled").toBool(), qPrintable(QStringLiteral("(b) «Next» or «Save» enabled beside %1").arg(QLatin1String(field_name))));
    }
    enter(QStringLiteral("se cret ü 🔑"));
    CHECK(m3::count_visible(w, error_name) == 0, qPrintable(QStringLiteral("a warning below %1 for an accepted password").arg(QLatin1String(field_name))));
    if (unlocks) {
        CHECK(wait_until([&] { return locked->property("enabled").toBool(); }, 2000),
            qPrintable(QStringLiteral("«Next» stays disabled beside %1 for an accepted password").arg(QLatin1String(field_name))));
    }
    enter(QStringLiteral(" secret"));
    return 0;
}

int check_password_relaxed(QQuickWindow* w, const char* field_name, const char* error_name, QObject* unlocked,
    [[maybe_unused]] const RuleCodes& rc, QObject* verify_draft = nullptr) {
    QQuickItem* field = lookup(w, field_name);
    CHECK2(field != nullptr, unlocked != nullptr, qPrintable(QStringLiteral("%1 or its button missing").arg(QLatin1String(field_name))));
    const QStringList accepted = { QStringLiteral(" secret"), QStringLiteral("secret "), QStringLiteral("se\tcret"),
        QStringLiteral("secret\n"), QStringLiteral("se cret ü 🔑") };
    for (qsizetype i = 0; i < accepted.size(); ++i) {
        field->setProperty("text", accepted.at(i));
        if (verify_draft) {
            verify_draft->setProperty("connectionVerified", true);
        }
        settle(w);
        if (error_name) {
            CHECK(m3::count_visible(w, error_name) == 0,
                qPrintable(QStringLiteral("unexpected warning below %1 for existing-repo password case %2").arg(QLatin1String(field_name)).arg(i)));
        }
        CHECK(wait_until([&] { return unlocked->property("enabled").toBool(); }, 2000),
            qPrintable(QStringLiteral("«Next»/«Save» stays disabled beside %1 for existing-repo password case %2").arg(QLatin1String(field_name)).arg(i)));
    }
    return 0;
}

// Closes «Add Destination» and waits until it is gone, so that the next one is a new wizard.
int close_wizard(QQuickWindow* w, [[maybe_unused]] int code) {
    QMetaObject::invokeMethod(w, "closeWizardLayer");
    CHECK(wait_until([&] {
        QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
        return !w->property("inWizardLayer").toBool() && lookup(w, "addDestinationWizard") == nullptr;
    }, 3000), "«Add Destination» did not close");
    return 0;
}

// Opens «Add Destination» in `mode` with a folder destination at its details.
QObject* open_folder_wizard(QQuickWindow* w, const char* mode) {
    call(w, "openAddDestinationWizard", { QVariant(), QString::fromLatin1(mode) });
    QQuickItem* card = nullptr;
    if (!wait_until([&] {
            finish_incubation(w);
            return !pages_moving(w) && (card = lookup(w, "wizDestTypeCard_folder")) != nullptr;
        }, 3000)
        || !click_ui_item(w, card, "folder card")) {
        return nullptr;
    }
    QObject* wizard = lookup<QObject>(w, "addDestinationWizard");
    QObject* draft = wizard ? wizard->property("draft").value<QObject*>() : nullptr;
    if (!draft) {
        return nullptr;
    }
    wizard->setProperty("step", 2);
    draft->setProperty("name", QStringLiteral("Disk"));
    draft->setProperty("location", qEnvironmentVariable("KESTIC_SMOKE_FOLDER"));
    settle(w);
    return wizard;
}

// AC-M6-38-2 in «New Backup» before the first destination: the password of an existing
// repository at the destination's details, then the password of a new repository.
int new_backup_rule_checks(QQuickWindow* w, const QString& message, const QString& out_path) {
    QQmlExpression push(qmlContext(w), w,
        QStringLiteral("wizardPageStack.push(newBackupWizardComponent.createObject(wizardPageStack, "
                       "{ integratedDestFlow: true }))"));
    push.evaluate();
    QObject* wizard = nullptr;
    CHECK(wait_until([&] {
        finish_incubation(w);
        wizard = lookup<QObject>(w, "newBackupWizard");
        return !pages_moving(w) && wizard != nullptr;
    }, 5000), "«New Backup» did not open");
    QObject* draft = wizard->property("draft").value<QObject*>();
    CHECK(draft != nullptr, "«New Backup» has no draft");
    wizard->setProperty("stepIndex", 1);
    QQuickItem* card = nullptr;
    CHECK(wait_until([&] {
        finish_incubation(w);
        card = lookup(w, "wizBackupDestTypeCard_folder");
        return card != nullptr && card->isVisible();
    }, 3000) && click_ui_item(w, card, "folder card"), "the folder card of «New Backup» is not chosen");
    draft->setProperty("name", QStringLiteral("Disk"));
    draft->setProperty("location", qEnvironmentVariable("KESTIC_SMOKE_FOLDER"));
    draft->setProperty("setupMode", QStringLiteral("connect"));
    wizard->setProperty("stepIndex", 2);
    CHECK(wait_until([&] { return m3::count_visible(w, "wizBackupDestRepoPasswordField") == 1; }, 3000),
        "the password of the existing repository is not shown in «New Backup»");
    QObject* next = lookup<QObject>(w, "wizBackupNextButton");
    CHECK_RC(check_password_relaxed(w, "wizBackupDestRepoPasswordField", "wizBackupDestRepoPasswordRuleError", next,
        { 14894, 14895, 14896, 14897, 14898 }, draft));
    CHECK_RC(shot(w, other_shot(out_path, "-wizard-", "-backup-")));

    lookup(w, "wizBackupDestRepoPasswordField")->setProperty("text", QString());
    draft->setProperty("setupMode", QStringLiteral("init"));
    draft->setProperty("connectionVerified", true);
    wizard->setProperty("stepIndex", 3);
    CHECK(wait_until([&] { return m3::count_visible(w, "wizBackupDestPasswordConfirmField") == 1; }, 3000),
        "the password step of «New Backup» is not shown");
    lookup<QObject>(w, "wizBackupDestKitSheet")->setProperty("stored", true);
    CHECK_RC(check_password_rule(w, "wizBackupDestPasswordField", "wizBackupDestPasswordRuleError", next,
        "wizBackupDestPasswordConfirmField", message, true, { 14846, 14847, 14848, 14849, 14844 }));
    QMetaObject::invokeMethod(w, "closeWizardLayer");
    CHECK(wait_until([&] {
        QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
        return !w->property("inWizardLayer").toBool() && lookup(w, "newBackupWizard") == nullptr;
    }, 3000), "«New Backup» did not close");
    return 0;
}

// AC-M6-38-2 (a), (b): the password fields of «Add Destination» and «New Backup» (a new repository
// and an existing one), of the edit page and of «Update Saved Password…».
int password_rule_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    CHECK(!dest_id.isEmpty() && !qEnvironmentVariable("KESTIC_SMOKE_FOLDER").isEmpty(), "KESTIC_SMOKE_* not set");
    const QString message = m3::loc(lang,
        "The password must not start or end with a space or contain control characters (line break, tab).",
        "Das Passwort darf nicht mit einem Leerzeichen beginnen oder enden und keine Steuerzeichen (Zeilenumbruch, Tabulator) enthalten.");

    QObject* wizard = open_folder_wizard(w, "init");
    CHECK(wizard != nullptr, "«Add Destination» did not open at its details");
    wizard->setProperty("step", 3);
    QObject* next = lookup<QObject>(w, "wizDestNextButton");
    CHECK(wait_until([&] { return m3::count_visible(w, "wizDestPasswordConfirmField") == 1; }, 3000),
        "the password step is not shown");
    CHECK_RC(check_password_rule(w, "wizDestPasswordField", "wizDestPasswordRuleError", next,
        "wizDestPasswordConfirmField", message, true, { 14853, 14854, 14855, 14856, 14857 }));
    show_on_page(w, "addDestinationWizard", lookup(w, "wizDestPasswordRuleError"));
    CHECK_RC(shot(w, out_path));
    CHECK_RC(close_wizard(w, 14859));

    wizard = open_folder_wizard(w, "connect");
    CHECK(wizard != nullptr, "«Add Destination» did not open to connect");
    QObject* draft = wizard->property("draft").value<QObject*>();
    next = lookup<QObject>(w, "wizDestNextButton");
    CHECK(wait_until([&] { return m3::count_visible(w, "wizDestRepoPasswordField") == 1; }, 3000),
        "the password of the existing repository is not shown");
    CHECK_RC(check_password_relaxed(w, "wizDestRepoPasswordField", "wizDestRepoPasswordRuleError", next,
        { 14862, 14863, 14864, 14865, 14866 }, draft));
    CHECK_RC(shot(w, other_shot(out_path, "-wizard-", "-connect-")));
    CHECK_RC(close_wizard(w, 14868));

    CHECK_RC(new_backup_rule_checks(w, message, out_path));

    QMetaObject::invokeMethod(w, "openDestinationEditPage", Q_ARG(QVariant, dest_id));
    CHECK(wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "destEditRepoPasswordField") == 1;
    }, 3000), "the edit page did not open");
    QObject* save = lookup<QObject>(w, "saveDestinationAction");
    QObject* edit_page = lookup<QObject>(w, "destinationEditPage");
    QObject* edit_draft = edit_page ? edit_page->property("draft").value<QObject*>() : nullptr;
    CHECK(edit_draft != nullptr, "the edit page has no draft");
    CHECK_RC(check_password_relaxed(w, "destEditRepoPasswordField", "destEditRepoPasswordRuleError", save,
        { 14871, 14872, 14873, 14874, 14875 }, edit_draft));
    CHECK_RC(shot(w, other_shot(out_path, "-wizard-", "-edit-")));

    call(w, "openUpdatePasswordDialog", { dest_id, QStringLiteral("NAS") });
    QObject* dialog = lookup<QObject>(w, "updatePasswordDialog");
    CHECK(dialog != nullptr && wait_until([&] { return is_open(dialog); }, 2000), "«Update Saved Password» did not open");
    QObject* verify = lookup<QObject>(w, "updatePasswordSaveAction");
    CHECK_RC(check_password_relaxed(w, "updatePasswordField", nullptr, verify,
        { 14881, 14882, 14883, 14884, 14885 }));
    return shot(w, other_shot(out_path, "-wizard-", "-dialog-"));
}


struct RestHttpHintCodes {
    int fields;
    int https_no_hint;
    int http_hint_vis;
    int http_hint_txt;
    int http_no_err;
    int http_test_en;
    int http_below;
    int switch_no_hint;
};

int check_rest_http_hint_form(QQuickWindow* w, const char* prefix, const char* page,
    const QString& http_url, const QString& https_url, const QString& hint_text,
    const QString& shot_path, [[maybe_unused]] int shot_code, [[maybe_unused]] const RestHttpHintCodes& c) {
    const QByteArray field_name = QByteArray(prefix) + "LocationField";
    const QByteArray error_name = QByteArray(prefix) + "LocationError";
    const QByteArray hint_name = QByteArray(prefix) + "RestHttpHint";
    const QByteArray test_name = QByteArray(prefix) + "TestButton";
    QQuickItem* field = lookup(w, field_name.constData());
    QQuickItem* test = lookup(w, test_name.constData());
    CHECK2(field != nullptr, test != nullptr, "address field or «Test Connection» missing");

    // (b) https:// does not show the hint.
    field->setProperty("text", https_url);
    CHECK(wait_until([&] { return m3::count_visible(w, hint_name.constData()) == 0; }, 2000),
        "(b) https:// must not show the unencrypted connection hint");

    // (a) http:// shows the hint below the address without blocking.
    field->setProperty("text", http_url);
    QQuickItem* hint = lookup(w, hint_name.constData());
    CHECK(wait_until([&] { return hint && hint->isVisible() && hint->height() > 0.0; }, 2000),
        "(a) http:// did not show the unencrypted connection hint");
    CHECK_EQ(hint->property("text").toString(), hint_text,
        "(a) wrong text on the unencrypted connection hint");
    CHECK(m3::count_visible(w, error_name.constData()) == 0,
        "(a) http:// must not show an address error");
    CHECK(test->isEnabled(),
        "(a) http:// hint must not block «Test Connection»");
    CHECK(wait_until([&] {
        const qreal field_bottom = field->mapToGlobal(QPointF(0.0, field->height())).y();
        const qreal hint_top = hint->mapToGlobal(QPointF(0.0, 0.0)).y();
        return hint_top >= field_bottom - 1.0;
    }, 2000), "(a) hint must appear below the address field");
    show_on_page(w, page, hint);
    CHECK_RC(shot(w, shot_path));

    // (c) changing the address from http:// to https:// removes the hint.
    field->setProperty("text", https_url);
    CHECK(wait_until([&] { return m3::count_visible(w, hint_name.constData()) == 0; }, 2000),
        "(c) changing from http:// to https:// did not remove the hint");
    return 0;
}

// Issue #366: in the REST form (add and edit), http:// shows the hint «Unencrypted connection»
// below the address (not blocking), https:// shows nothing, and switching http -> https removes it.
int rest_http_hint_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString http_url = qEnvironmentVariable("KESTIC_SMOKE_HTTP_URL");
    const QString https_url = qEnvironmentVariable("KESTIC_SMOKE_HTTPS_URL");
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    CHECK(!http_url.isEmpty() && !https_url.isEmpty() && !dest_id.isEmpty(), "KESTIC_SMOKE_* not set");
    const QString hint_text = m3::loc(lang, "Unencrypted connection", "Unverschlüsselte Verbindung");

    QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QStringLiteral("init")));
    QQuickItem* card = nullptr;
    CHECK(wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (card = lookup(w, "wizDestTypeCard_rest")) != nullptr;
    }, 3000), "REST card missing");
    show_on_page(w, "addDestinationWizard", card);
    CHECK(click_ui_item(w, card, "REST card"), "click on the REST card failed");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» not enabled after choosing REST");
    CHECK(click_ui_item(w, next, "Next"), "click on «Next» failed");
    CHECK(wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "wizDestLocationField") == 1;
    }, 2000), "REST form did not open");
    lookup(w, "wizDestNameField")->setProperty("text", QStringLiteral("NAS"));
    CHECK_RC(check_rest_http_hint_form(w, "wizDest", "addDestinationWizard", http_url, https_url, hint_text,
        out_path, 14676, { 14677, 14678, 14679, 14680, 14681, 14682, 14683, 14684 }));
    QMetaObject::invokeMethod(w, "closeWizardLayer");
    wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 2000);

    QMetaObject::invokeMethod(w, "openDestinationEditPage", Q_ARG(QVariant, dest_id));
    CHECK(wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "destEditLocationField") == 1;
    }, 3000), "edit page did not open");
    return check_rest_http_hint_form(w, "destEdit", "destinationEditPage", http_url, https_url, hint_text,
        other_shot(out_path, "-wizard-", "-edit-"), 14686,
        { 14687, 14688, 14689, 14690, 14691, 14692, 14693, 14694 });
}

} // namespace

int dest_forms_scene_checks(QQuickWindow* w, const QString& scene, const QString& lang, const QString& out_path) {
    static const NamedScenario<int (*)(QQuickWindow*, const QString&, const QString&)> kScenarios[] = {
        { "m6-forms-destination-repository", destination_repository_checks },
        { "m6-forms-password-rule", password_rule_checks },
        { "m6-forms-shell-environment", shell_environment_checks },
        { "m6-forms-rest-http-hint", rest_http_hint_checks },
    };
    if (auto* fn = find_scenario(kScenarios, scene)) {
        return fn(w, lang, out_path);
    }
    return -1;
}

} // namespace kestic::smoke
