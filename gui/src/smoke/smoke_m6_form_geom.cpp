// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S18, M6-S19, M6-S30 and M6-S31 smoke scenes: destination form validation, form geometry,
// host-key fingerprint keyboard flow, and folder dialog starting directories.

#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include <QClipboard>
#include <QGuiApplication>
#include <QJSValue>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QPointer>
#include <QQmlComponent>
#include <QQmlContext>
#include <QQmlEngine>
#include <QQmlExpression>
#include <QUrl>
#include <cmath>

namespace kestic::smoke {

namespace {

// Shared validation check for destination forms (`wizDest` wizard step 2 or `destEdit` edit page):
// on the edit page, first sets `connectionVerified = true` and asserts editing to an allowed value
// resets both `connectionVerified` and `connectionAccepted` to `false`, then checks `detailsValid`,
// `Test Connection`, and re-verifies before checking `Save`; then enters the rejected value (after
// ensuring `connectionVerified` is `true` on the edit page), asserts editing resets verification
// again, checks the error message, `detailsValid == false`, `Test Connection` disabled, and
// `locked` disabled (on the edit page, also while `connectionAccepted == true`).
int check_rejected_destination_field(QQuickWindow* w, const char* page, QObject* locked,
    const char* field_name, const char* error_name, const char* test_name,
    const QString& allowed_value, const QString& rejected_value, const QString& message) {
    QQuickItem* page_item = lookup(w, page);
    QObject* draft = page_item ? page_item->property("draft").value<QObject*>() : nullptr;
    QQuickItem* field = lookup(w, field_name);
    QQuickItem* test = lookup(w, test_name);
    CHECK2(page_item != nullptr, draft != nullptr, "page or destDraft missing");
    CHECK2(field != nullptr, test != nullptr, "destination field or «Test Connection» missing");
    CHECK(locked != nullptr, "«Next» or «Save» action missing");

    const bool is_edit_page = QLatin1String(page) == QLatin1String("destinationEditPage");
    if (is_edit_page) {
        CHECK(field->property("text").toString() != allowed_value,
            "allowed_value must differ from current edit-page field value");
        draft->setProperty("connectionVerified", true);
        CHECK(draft->property("connectionVerified").toBool(),
            "could not set connectionVerified true before allowed edit");
    }
    field->setProperty("text", allowed_value);
    if (is_edit_page) {
        CHECK(wait_until([&] { return !draft->property("connectionVerified").toBool(); }, 2000),
            "editing destination field to allowed value did not reset connectionVerified");
        CHECK(!draft->property("connectionAccepted").toBool(),
            "editing destination field to allowed value did not reset connectionAccepted");
    }
    CHECK(wait_until([&] { return draft->property("detailsValid").toBool(); }, 2000),
        "destDraft.detailsValid is false for allowed value");
    CHECK(wait_until([&] { return test->isEnabled(); }, 2000),
        "«Test Connection» not enabled for allowed value");
    CHECK(m3::count_visible(w, error_name) == 0, "validation error shown for allowed value");
    if (is_edit_page) {
        CHECK(page_item->property("dirty").toBool(), "edit page must be dirty for allowed value");
        CHECK(page_item->property("needsVerification").toBool(),
            "edit page must require verification for distinct allowed value");
        CHECK(draft->property("testNote").toString().isEmpty(),
            "destDraft.testNote must be empty before verifying allowed value");
        CHECK(!locked->property("enabled").toBool(),
            "«Save» must stay disabled until allowed edit is verified");
        draft->setProperty("connectionVerified", true);
        CHECK(wait_until([&] { return draft->property("connectionAccepted").toBool(); }, 2000),
            "destDraft.connectionAccepted did not become true for allowed value");
    }
    CHECK(wait_until([&] { return locked->property("enabled").toBool(); }, 2000),
        "«Next» or «Save» not enabled for allowed value before entering rejected value");

    if (is_edit_page) {
        CHECK(draft->property("connectionVerified").toBool(),
            "connectionVerified must be true immediately before rejected edit");
    }
    field->setProperty("text", rejected_value);
    if (is_edit_page) {
        CHECK(wait_until([&] { return !draft->property("connectionVerified").toBool(); }, 2000),
            "editing destination field to rejected value did not reset connectionVerified");
        CHECK(!draft->property("connectionAccepted").toBool(),
            "editing destination field to rejected value did not reset connectionAccepted");
    }
    QQuickItem* error = lookup(w, error_name);
    CHECK(wait_until([&] { return error && error->isVisible(); }, 2000),
        "(a) no validation message below the field");
    CHECK_EQ(error->property("text").toString(), message, "(a) validation message text");
    CHECK(!draft->property("detailsValid").toBool(),
        "(b) destDraft.detailsValid must be false for rejected value");
    CHECK(!test->isEnabled(), "(b) «Test Connection» enabled for rejected value");
    CHECK(!locked->property("enabled").toBool(), "(b) «Next» or «Save» enabled for rejected value");
    if (is_edit_page) {
        draft->setProperty("connectionVerified", true);
        CHECK(wait_until([&] { return draft->property("connectionAccepted").toBool(); }, 2000),
            "(b) could not set connectionAccepted while checking detailsValid gate on Save");
        CHECK(!locked->property("enabled").toBool(),
            "(b) «Save» enabled for rejected value even when connectionAccepted is true");
        draft->setProperty("connectionVerified", false);
    }
    show_on_page(w, page, error);
    return 0;
}

// AC-M6-18-2 in the form `prefix` (`wizDest` or `destEdit`).
int check_rest_login_form(QQuickWindow* w, const char* prefix, const char* page, QObject* locked,
    const QString& plain_url, const QString& login_url, const QString& message) {
    const QByteArray field_name = QByteArray(prefix) + "LocationField";
    const QByteArray error_name = QByteArray(prefix) + "LocationError";
    const QByteArray test_name = QByteArray(prefix) + "TestButton";
    QString allowed_url = plain_url;
    if (QLatin1String(page) == QLatin1String("destinationEditPage")) {
        QQuickItem* page_item = lookup(w, page);
        QObject* draft = page_item ? page_item->property("draft").value<QObject*>() : nullptr;
        CHECK(draft != nullptr, "destDraft missing on edit page");
        if (allowed_url == draft->property("location").toString()) {
            allowed_url = QStringLiteral("http://127.0.0.1:10/");
        }
    }
    return check_rejected_destination_field(w, page, locked,
        field_name.constData(), error_name.constData(), test_name.constData(),
        allowed_url, login_url, message);
}

int rest_login_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString login_url = qEnvironmentVariable("KESTIC_SMOKE_REST_LOGIN_URL");
    const QString plain_url = qEnvironmentVariable("KESTIC_SMOKE_REST_URL");
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    CHECK(!login_url.isEmpty() && !plain_url.isEmpty() && !dest_id.isEmpty(), "KESTIC_SMOKE_* not set");
    const QString message = m3::loc(lang,
        "The address must not contain a user name or password. Enter them in the ‘Username’ and ‘Server password’ fields.",
        "Benutzername und Passwort gehören nicht in die Adresse, sondern in die Felder „Benutzername“ und „Server-Passwort“.");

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
    CHECK_RC(check_rest_login_form(w, "wizDest", "addDestinationWizard", next, plain_url, login_url, message));
    CHECK_RC(shot(w, out_path));
    QMetaObject::invokeMethod(w, "closeWizardLayer");
    wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 2000);

    QMetaObject::invokeMethod(w, "openDestinationEditPage", Q_ARG(QVariant, dest_id));
    CHECK(wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "destEditLocationField") == 1;
    }, 3000), "edit page did not open");
    QObject* save = lookup<QObject>(w, "saveDestinationAction");
    CHECK_RC(check_rest_login_form(w, "destEdit", "destinationEditPage", save, plain_url, login_url, message));
    return shot(w, other_shot(out_path, "-wizard-", "-edit-"));
}

// AC-M6-19-2 in the SFTP form `prefix` (`wizDest` or `destEdit`).
int check_sftp_parent_form(QQuickWindow* w, const char* prefix, const char* page, QObject* locked,
    const QString& dotted_path, const QString& parent_path, const QString& message) {
    const QByteArray field_name = QByteArray(prefix) + "SftpPathField";
    const QByteArray error_name = QByteArray(prefix) + "SftpPathError";
    const QByteArray test_name = QByteArray(prefix) + "TestButton";
    return check_rejected_destination_field(w, page, locked,
        field_name.constData(), error_name.constData(), test_name.constData(),
        dotted_path, parent_path, message);
}

int sftp_parent_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    CHECK(!dest_id.isEmpty(), "KESTIC_SMOKE_DEST_ID not set");
    const QString dotted_path = QStringLiteral("/srv/a..b/repo");
    const QString parent_path = QStringLiteral("/srv/x/../repo");
    const QString message = m3::loc(lang,
        "The path must not contain ‘..’ as a folder name. Enter the path to the repository without it.",
        "Der Pfad darf „..“ nicht als Ordnernamen enthalten. Den Pfad zum Repository ohne „..“ angeben.");

    QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QStringLiteral("init")));
    QQuickItem* card = nullptr;
    CHECK(wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (card = lookup(w, "wizDestTypeCard_sftp")) != nullptr;
    }, 3000), "SFTP card missing");
    show_on_page(w, "addDestinationWizard", card);
    CHECK(click_ui_item(w, card, "SFTP card"), "click on the SFTP card failed");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» not enabled after choosing SFTP");
    CHECK(click_ui_item(w, next, "Next"), "click on «Next» failed");
    CHECK(wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "wizDestSftpPathField") == 1;
    }, 2000), "SFTP form did not open");
    lookup(w, "wizDestNameField")->setProperty("text", QStringLiteral("Server"));
    lookup(w, "wizDestHostField")->setProperty("text", QStringLiteral("backup.invalid"));
    lookup(w, "wizDestSftpUserField")->setProperty("text", QStringLiteral("anna"));
    CHECK_RC(check_sftp_parent_form(w, "wizDest", "addDestinationWizard", next, dotted_path, parent_path, message));
    QQuickItem* wiz_err = lookup(w, "wizDestSftpPathError");
    wait_until([&] { return wiz_err && wiz_err->property("opacity").toDouble() >= 0.99; }, 2000);
    show_on_page(w, "addDestinationWizard", wiz_err);
    CHECK_RC(shot(w, out_path));
    QMetaObject::invokeMethod(w, "closeWizardLayer");
    wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 2000);

    QMetaObject::invokeMethod(w, "openDestinationEditPage", Q_ARG(QVariant, dest_id));
    CHECK(wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "destEditSftpPathField") == 1;
    }, 3000), "edit page did not open");
    QObject* save = lookup<QObject>(w, "saveDestinationAction");
    CHECK_RC(check_sftp_parent_form(w, "destEdit", "destinationEditPage", save, dotted_path, parent_path, message));
    QQuickItem* edit_err = lookup(w, "destEditSftpPathError");
    wait_until([&] { return edit_err && edit_err->property("opacity").toDouble() >= 0.99; }, 2000);
    show_on_page(w, "destinationEditPage", edit_err);
    return shot(w, other_shot(out_path, "-wizard-", "-edit-"));
}

double scene_left(QQuickItem* item) {
    return item->mapToScene(QPointF(0, 0)).x();
}

double scene_top(QQuickItem* item) {
    return item->mapToScene(QPointF(0, 0)).y();
}

// The text item below `root` that shows `text`.
QQuickItem* text_showing(QQuickItem* root, const QString& text) {
    QList<QQuickItem*> items;
    collect_visual_descendants(root, items);
    for (QQuickItem* it : std::as_const(items)) {
        if (it->inherits("QQuickText") && it->isVisible() && it->property("text").toString() == text) {
            return it;
        }
    }
    return nullptr;
}

// The edit page of the destination `KESTIC_SMOKE_DEST_ID` after a connection test that leads to
// the other repository at `KESTIC_SMOKE_OTHER_PATH`: its result and «Add as New Destination…»
// are shown.
int open_edit_page_with_result(QQuickWindow* w, QQuickItem** test, QQuickItem** banner, QQuickItem** add_new) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString other_path = qEnvironmentVariable("KESTIC_SMOKE_OTHER_PATH");
    CHECK(!dest_id.isEmpty() && !other_path.isEmpty(), "KESTIC_SMOKE_* not set");
    QMetaObject::invokeMethod(w, "openDestinationEditPage", Q_ARG(QVariant, dest_id));
    CHECK(wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "destEditLocationField") == 1;
    }, 3000), "edit page did not open");
    lookup(w, "destEditLocationField")->setProperty("text", other_path);
    *test = lookup(w, "destEditTestButton");
    CHECK(wait_until([&] { return *test && (*test)->isEnabled(); }, 2000), "«Test Connection» not enabled");
    show_on_page(w, "destinationEditPage", *test);
    CHECK(click_ui_item(w, *test, "Test Connection"), "click on «Test Connection» failed");
    *banner = lookup(w, "destEditFeedbackBanner");
    CHECK(wait_until([&] { return *banner && (*banner)->isVisible() && !(*banner)->property("plainText").toString().isEmpty(); }, 15000),
          "no result after the connection test");
    *add_new = lookup(w, "destEditAddAsNewButton");
    CHECK(wait_until([&] {
        return *add_new && (*add_new)->isVisible() && (*add_new)->height() > 0.0
            && (*banner)->property("opacity").toDouble() >= 0.99;
    }, 3000), "«Add as New Destination…» missing");
    return 0;
}

// AC-M6-30-1 (a): the label column of the form starts at the left edge of the message and of
// «Add as New Destination…».
int form_edges_on_page(QQuickWindow* w, QQuickItem* banner, QQuickItem* add_new, const QString& out_path) {
    QQuickItem* page = lookup(w, "destinationEditPage");
    QQuickItem* name = lookup(w, "destEditNameField");
    QQuickItem* name_label = text_showing(page, QStringLiteral("Name:"));
    CHECK2(name != nullptr, name_label != nullptr, "name field or label missing");
    CHECK(std::abs(scene_left(name_label) - scene_left(banner)) <= 2.0,
          qPrintable(QStringLiteral("(a) the label starts at %1, the message at %2").arg(scene_left(name_label)).arg(scene_left(banner))));
    if (scene_top(name) > scene_top(name_label)) {
        CHECK(std::abs(scene_left(name) - scene_left(banner)) <= 2.0,
              qPrintable(QStringLiteral("(a) the field starts at %1, the message at %2").arg(scene_left(name)).arg(scene_left(banner))));
    } else {
        CHECK(scene_left(name) > scene_left(name_label),
              qPrintable(QStringLiteral("(a) the field (%1) is not right of its label (%2)").arg(scene_left(name)).arg(scene_left(name_label))));
    }
    CHECK(std::abs(scene_left(add_new) - scene_left(banner)) <= 2.0, "(a) «Add as New Destination…» starts elsewhere than the message");
    show_on_page(w, "destinationEditPage", banner);
    CHECK_RC(shot(w, out_path));
    // Widening the edit page to 1400 px must not flip the form into 2-column wideMode.
    w->resize(1400, 740);
    wait_until([&] {
        return w->width() == 1400 && std::abs(scene_left(name_label) - scene_left(banner)) <= 2.0;
    }, 1000);
    CHECK(std::abs(scene_left(name_label) - scene_left(banner)) <= 2.0,
          qPrintable(QStringLiteral("(a) at 1400 px the label starts at %1, the message at %2").arg(scene_left(name_label)).arg(scene_left(banner))));
    CHECK(scene_top(name) > scene_top(name_label) && std::abs(scene_left(name) - scene_left(banner)) <= 2.0,
          qPrintable(QStringLiteral("(a) at 1400 px the field moved or indented (%1 vs %2)").arg(scene_left(name)).arg(scene_left(banner))));
    return 0;
}

// AC-M6-30-2 (a): the result of the connection test stands right below «Test Connection».
int form_result_on_page(QQuickWindow* w, QQuickItem* test, QQuickItem* banner, const QString& out_path) {
    const double test_bottom = scene_top(test) + test->height();
    const double gap = scene_top(banner) - test_bottom;
    CHECK(gap >= 0.0, qPrintable(QStringLiteral("(a) the result is above «Test Connection» (gap %1)").arg(gap)));
    CHECK(gap <= 24.0, qPrintable(QStringLiteral("(a) the result is %1 px below «Test Connection»").arg(gap)));
    show_on_page(w, "destinationEditPage", banner);
    return shot(w, out_path);
}

// AC-M6-30-5 (a): the header «Name»/«Value» of the variables sits right above the first row.
int form_variables_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QStringLiteral("init")));
    QQuickItem* card = nullptr;
    CHECK(wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (card = lookup(w, "wizDestTypeCard_cloud")) != nullptr;
    }, 3000), "cloud card missing");
    show_on_page(w, "addDestinationWizard", card);
    CHECK(click_ui_item(w, card, "cloud card"), "click on the cloud card failed");
    QQuickItem* b2 = nullptr;
    CHECK(wait_until([&] { return (b2 = lookup(w, "wizDestCloudService_b2")) != nullptr && b2->isVisible(); }, 2000), "B2 choice missing");
    show_on_page(w, "addDestinationWizard", b2);
    CHECK(click_ui_item(w, b2, "Backblaze B2"), "click on «Backblaze B2» failed");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» not enabled");
    CHECK(click_ui_item(w, next, "Next"), "click on «Next» failed");
    CHECK(wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "wizDestUrlField") == 1;
    }, 2000), "generic form did not open");
    QQuickItem* add = nullptr;
    CHECK(wait_until([&] {
        add = lookup(w, "wizDestEnvAdd");
        return add != nullptr && add->isVisible() && add->height() > 0.0;
    }, 2000), "wizDestEnvAdd missing");
    show_on_page(w, "addDestinationWizard", add);
    wait_settled(w, add);
    CHECK(click_ui_item(w, add, "Add Variable"), "click on «Add Variable» failed");
    QQuickItem* value = nullptr;
    CHECK(wait_until([&] {
        value = lookup(w, "wizDestEnvValue_0");
        QQuickItem* r0 = lookup(w, "wizDestEnvRow_0");
        return value && value->isVisible() && r0 && r0->height() > 0.0;
    }, 2000), "variable row missing");
    QQuickItem* row0 = lookup(w, "wizDestEnvRow_0");
    QQuickItem* header = text_showing(lookup(w, "addDestinationWizard"), m3::loc(lang, "Value", "Wert"));
    CHECK(header != nullptr && row0 != nullptr, "header «Value» or row 0 missing");
    QObject* units = create_in_window(w, "import QtQuick\nimport org.kde.kirigami as Kirigami\nQtObject { property int small: Kirigami.Units.smallSpacing }");
    CHECK(units != nullptr, "units unavailable");
    const double small = units->property("small").toInt();
    auto gap_fn = [&]() {
        return scene_top(row0) - (scene_top(header) + header->height());
    };
    CHECK(wait_until([&] { const double g = gap_fn(); return g >= 0.0 && g <= small + 0.5; }, 2000),
          qPrintable(QStringLiteral("(a) the header sits %1 px above the first row (limit %2)").arg(gap_fn()).arg(small)));
    show_on_page(w, "addDestinationWizard", header);
    // In a wide window the wizard keeps its 2-column form layout (label beside field).
    if (w->width() >= 900) {
        QQuickItem* url_field = lookup(w, "wizDestUrlField");
        QQuickItem* url_label = text_showing(lookup(w, "addDestinationWizard"), m3::loc(lang, "Repository URL*:", "Repository-URL*:"));
        CHECK(url_field != nullptr && url_label != nullptr, "URL field or label missing");
        CHECK(scene_top(url_label) + url_label->height() > scene_top(url_field),
              "the wide wizard collapsed into a 1-column form");
    }
    CHECK_RC(shot(w, out_path));
    // When EnvError widens the column layout, the «Value» header must stay aligned over EnvValue_0.
    QQuickItem* env_name0 = lookup(w, "wizDestEnvName_0");
    CHECK(env_name0 != nullptr, "wizDestEnvName_0 missing");
    env_name0->setProperty("text", QStringLiteral("PATH"));
    QQuickItem* env_err = lookup(w, "wizDestEnvError");
    CHECK(wait_until([&] { return env_err && env_err->isVisible(); }, 2000), "wizDestEnvError did not appear");
    CHECK(wait_until([&] { return std::abs(scene_left(header) - scene_left(value)) <= 2.0; }, 2000),
          qPrintable(QStringLiteral("(a) «Value» header (%1) drifted from EnvValue_0 (%2) when EnvError appeared")
              .arg(scene_left(header)).arg(scene_left(value))));
    return 0;
}

// AC-M6-30-6: the fingerprint of an unknown SSH server by keyboard.
int form_host_key_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString fingerprint = qEnvironmentVariable("KESTIC_SMOKE_SFTP_FINGERPRINT");
    CHECK(!fingerprint.isEmpty(), "KESTIC_SMOKE_SFTP_FINGERPRINT not set");
    CHECK_RC(open_sftp_form_and_test(w));
    QObject* dialog = lookup<QObject>(w, "wizDestHostKeyDialog");
    CHECK(wait_until([&] { return is_open(dialog); }, 15000), "«Trust This Server?» did not open");
    wait_until([&] { return dialog->property("opacity").toDouble() >= 0.99; }, 1000);
    QQuickItem* print = tab_to(w, "wizDestHostKeyFingerprint", 40);
    CHECK(print != nullptr, qPrintable(QStringLiteral("(a) Tab does not reach the fingerprint: ") + describe_focus_item(w->activeFocusItem())));
    send_key(w, Qt::Key_A, Qt::ControlModifier, QStringLiteral("a"));
    CHECK_EQ(print->property("selectedText").toString(), fingerprint, "(b) Ctrl+A does not select the fingerprint");
    send_key(w, Qt::Key_C, Qt::ControlModifier, QStringLiteral("c"));
    CHECK_EQ(QGuiApplication::clipboard()->text(), fingerprint, "(b) Ctrl+C does not copy the fingerprint");
    CHECK(m3::accessible_name(print).contains(fingerprint), "(c) the fingerprint is not in its accessible name");
    CHECK_EQ(print->property("text").toString(), fingerprint, "the fingerprint is shown unchanged");
    // Tab leaves the read-only text area cleanly; Shift+Tab returns to it.
    press_tab(w);
    CHECK(w->activeFocusItem() != print, "Tab stayed trapped inside the fingerprint area");
    send_key(w, Qt::Key_Backtab, Qt::ShiftModifier);
    CHECK(w->activeFocusItem() == print, "Shift+Tab did not return to the fingerprint area");
    (void)lang;
    return shot(w, out_path);
}

// The folder dialog `dialog_name` after a click on «Choose» (`button_name`) on the page
// `page_name`: `*start` gets the folder it opens at; the dialog is closed again. Each click
// creates a dialog of its own, which closing destroys.
int folder_dialog_start_of(QQuickWindow* w, const char* page_name, const char* button_name,
    const char* dialog_name, QUrl* start) {
    QQuickItem* button = lookup(w, button_name);
    CHECK2(button != nullptr, lookup<QObject>(w, dialog_name) == nullptr, "«Choose» missing or a folder dialog left over");
    show_on_page(w, page_name, button);
    // The form may still be laying out for the narrow window.
    CHECK(wait_until([&] {
        const QPointF top_left = button->mapToScene(QPointF(0, 0));
        return button->isVisible() && top_left.x() >= 0.0 && top_left.y() >= 0.0
            && top_left.x() + button->width() <= w->width() && top_left.y() + button->height() <= w->height();
    }, 2000), "«Choose» is not inside the window");
    CHECK(click_ui_item(w, button, "Choose"), "click on «Choose» failed");
    QPointer<QObject> dialog;
    CHECK(wait_until([&] {
        dialog = lookup<QObject>(w, dialog_name);
        return dialog && dialog->property("visible").toBool();
    }, 3000), "the folder dialog did not open");
    *start = dialog->property("currentFolder").toUrl();
    QMetaObject::invokeMethod(dialog, "reject");
    // `destroy()` deletes later; the nested waits of the scene do not deliver that on their own.
    CHECK(wait_until([&] {
        QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
        return dialog.isNull();
    }, 3000), "the folder dialog was not closed and destroyed");
    return 0;
}

// Checks that the folder dialog behind `button_name` opens at the local folder `expected`.
int check_dialog_start(QQuickWindow* w, const char* page_name, const char* button_name,
    const char* dialog_name, const QString& expected, const char* what) {
    QUrl start;
    CHECK_RC(folder_dialog_start_of(w, page_name, button_name, dialog_name, &start));
    CHECK_EQ(start.toString(), QUrl::fromLocalFile(expected).toString(), what);
    return 0;
}

// Moves from the step «destination type» of «Add Destination» with the card `card` to the
// step «destination details».
int open_destination_details(QQuickWindow* w, const char* card_name) {
    QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QStringLiteral("init")));
    QQuickItem* card = nullptr;
    CHECK(wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (card = lookup(w, card_name)) != nullptr;
    }, 3000), "destination type card missing");
    show_on_page(w, "addDestinationWizard", card);
    CHECK(click_ui_item(w, card, card_name), "click on the card failed");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» not enabled after choosing the card");
    CHECK(click_ui_item(w, next, "Next"), "click on «Next» failed");
    CHECK(wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "wizDestNameField") == 1;
    }, 2000), "step «destination details» did not open");
    return 0;
}

void close_wizard(QQuickWindow* w) {
    QMetaObject::invokeMethod(w, "closeWizardLayer");
    wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 2000);
}

// AC-M6-31-1: «External Drive / USB» with the drive at `KESTIC_SMOKE_DRIVE_MOUNT` chosen, the
// folder dialog of the repository path (a) opens at the mount point; (b) on the edit page of the
// destination `KESTIC_SMOKE_DEST_ID` it opens at its path `KESTIC_SMOKE_DEST_PATH`.
int folder_drive_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    const QString mount = qEnvironmentVariable("KESTIC_SMOKE_DRIVE_MOUNT");
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString dest_path = qEnvironmentVariable("KESTIC_SMOKE_DEST_PATH");
    CHECK(!mount.isEmpty() && !dest_id.isEmpty() && !dest_path.isEmpty(), "KESTIC_SMOKE_* not set");
    CHECK_RC(open_destination_details(w, "wizDestTypeCard_drive"));
    QQuickItem* drive = nullptr;
    CHECK(wait_until([&] { return (drive = lookup(w, "wizDestDrive_0")) != nullptr && drive->isVisible(); }, 3000),
          "the drive is not offered");
    show_on_page(w, "addDestinationWizard", drive);
    CHECK(click_ui_item(w, drive, "drive"), "click on the drive failed");
    QQuickItem* location = lookup(w, "wizDestLocationField");
    CHECK(wait_until([&] { return location && location->property("text").toString() == mount; }, 2000),
          "choosing the drive did not set the path");
    CHECK_RC(check_dialog_start(w, "addDestinationWizard", "wizDestChooseFolderButton", "wizDestFolderDialog", mount,
        "(a) the folder dialog does not open at the mount point of the drive"));
    show_on_page(w, "addDestinationWizard", location);
    CHECK_RC(shot(w, out_path));
    close_wizard(w);

    QMetaObject::invokeMethod(w, "openDestinationEditPage", Q_ARG(QVariant, dest_id));
    CHECK(wait_until([&] {
        finish_incubation(w);
        QQuickItem* field = lookup(w, "destEditLocationField");
        return !pages_moving(w) && field && field->isVisible() && field->property("text").toString() == dest_path;
    }, 3000), "edit page did not open with the path of the destination");
    CHECK_RC(check_dialog_start(w, "destinationEditPage", "destEditChooseFolderButton", "destEditFolderDialog", dest_path,
        "(b) the folder dialog does not open at the current path"));
    return 0;
}

// AC-M6-31-2 (a) for the folder dialog behind `button_name` that fills `field_name`: with the
// field empty it opens in the home folder, with `folder` in the field at `folder`.
int check_empty_then_set(QQuickWindow* w, const char* page_name, const char* field_name, const char* button_name,
    const char* dialog_name, const QString& folder) {
    const QString home = qEnvironmentVariable("HOME");
    QQuickItem* field = lookup(w, field_name);
    CHECK(field != nullptr, "the field of the folder is missing");
    field->setProperty("text", QString());
    CHECK_RC(check_dialog_start(w, page_name, button_name, dialog_name, home,
        "(a) without a value the folder dialog does not open in the home folder"));
    field->setProperty("text", folder);
    return check_dialog_start(w, page_name, button_name, dialog_name, folder,
        "(a) the folder dialog does not open at the current value");
}

// AC-M6-31-2: the folder dialogs of the «Folder» destination, of the source folder in «New
// Backup» and on the source page of the backup `KESTIC_SMOKE_BACKUP_ID` (source
// `KESTIC_SMOKE_SOURCE`) open (a) at the current value, else in the home folder
// (`KESTIC_SMOKE_FOLDER` is another existing folder).
int folder_current_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    const QString folder = qEnvironmentVariable("KESTIC_SMOKE_FOLDER");
    const QString backup_id = qEnvironmentVariable("KESTIC_SMOKE_BACKUP_ID");
    const QString source = qEnvironmentVariable("KESTIC_SMOKE_SOURCE");
    CHECK(!folder.isEmpty() && !backup_id.isEmpty() && !source.isEmpty() && !qEnvironmentVariable("HOME").isEmpty(),
          "KESTIC_SMOKE_* or HOME not set");
    CHECK_RC(open_destination_details(w, "wizDestTypeCard_folder"));
    CHECK_RC(check_empty_then_set(w, "addDestinationWizard", "wizDestLocationField", "wizDestChooseFolderButton",
        "wizDestFolderDialog", folder));
    close_wizard(w);

    QMetaObject::invokeMethod(w, "openNewBackupWizard", Q_ARG(QVariant, false));
    CHECK(wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "wizBackupSourceField") == 1;
    }, 3000), "«New Backup» did not open");
    CHECK_RC(check_empty_then_set(w, "newBackupWizard", "wizBackupSourceField", "wizBackupChooseSourceButton",
        "wizBackupSourceDialog", folder));
    close_wizard(w);

    QMetaObject::invokeMethod(w, "openBackupSourcePage", Q_ARG(QVariant, backup_id));
    CHECK(wait_until([&] {
        finish_incubation(w);
        QQuickItem* field = lookup(w, "sourcePathField");
        return !pages_moving(w) && field && field->isVisible() && field->property("text").toString() == source;
    }, 3000), "the source page did not open with the source of the backup");
    CHECK_RC(check_dialog_start(w, "backupSourceEditPage", "chooseSourceFolderButton", "sourceFolderDialog", source,
        "(a) the folder dialog does not open at the source of the backup"));
    CHECK_RC(shot(w, out_path));
    return check_empty_then_set(w, "backupSourceEditPage", "sourcePathField", "chooseSourceFolderButton",
        "sourceFolderDialog", folder);
}


// Combined M6-S30 destination form layout suite (AC-M6-30-1, -2, -5) in one Qt launch.
int form_layout_suite_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    CHECK_RC(form_variables_checks(w, lang, QString()));
    close_wizard(w);
    QQuickItem *test = nullptr, *banner = nullptr, *add_new = nullptr;
    CHECK_RC(open_edit_page_with_result(w, &test, &banner, &add_new));
    CHECK_RC(form_result_on_page(w, test, banner, out_path));
    if (!w->property("narrowMode").toBool()) {
        CHECK_RC(form_edges_on_page(w, banner, add_new, QString()));
    }
    return 0;
}

} // namespace

void run_rest_login_scene(QQuickWindow* window, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    if (const int rc = rest_login_checks(window, lang, out_path)) {
        smoke_fail("M6", QStringLiteral("AC-M6-18-2 failed with code %1, see stderr").arg(rc));
        return;
    }
    smoke_finish("M6", warnings.get());
}

void run_sftp_parent_scene(QQuickWindow* window, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    if (const int rc = sftp_parent_checks(window, lang, out_path)) {
        smoke_fail("M6", QStringLiteral("AC-M6-19-2 failed with code %1, see stderr").arg(rc));
        return;
    }
    smoke_finish("M6", warnings.get());
}

void run_form_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, const QString&, const QString&)> kScenarios[] = {
        { "m6-form-layout-suite", form_layout_suite_checks },
        { "m6-form-host-key", form_host_key_checks },
        { "m6-form-folder-drive", folder_drive_checks },
        { "m6-form-folder-current", folder_current_checks },
    };
    int rc = -1;
    if (auto* fn = find_scenario(kScenarios, scene)) {
        rc = fn(window, lang, out_path);
    }
    exit_scenario("M6", scene, rc, *warnings);
}

} // namespace kestic::smoke
