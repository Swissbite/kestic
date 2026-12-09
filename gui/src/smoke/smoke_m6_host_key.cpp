// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S62 smoke scene: an SFTP server whose host key in Kestic's known_hosts changed. The result
// of the connection test stays an error and offers «Confirm Key Again…»; its dialog shows the
// stored and the new fingerprint, starts on «Cancel», and accepting the new key lets the test
// pass (Rust test in `daemon/tests/m6_s62_gui_smoke.rs`).

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include <QClipboard>
#include <QFont>
#include <QFontInfo>
#include <QGuiApplication>
#include <QQuickItem>
#include <utility>

namespace kestic::smoke {

int open_sftp_form_and_test(QQuickWindow* w, const SftpFormCodes& fc) {
    const QString port = qEnvironmentVariable("KESTIC_SMOKE_SFTP_PORT");
    const QString user = qEnvironmentVariable("KESTIC_SMOKE_SFTP_USER");
    const QString path = qEnvironmentVariable("KESTIC_SMOKE_SFTP_PATH");
    CHECK(fc.env, !port.isEmpty() && !user.isEmpty() && !path.isEmpty(), "KESTIC_SMOKE_SFTP_* not set");
    QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QStringLiteral("init")));
    QQuickItem* card = nullptr;
    CHECK(fc.card, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (card = lookup(w, "wizDestTypeCard_sftp")) != nullptr;
    }, 3000), "SFTP card missing");
    show_on_page(w, "addDestinationWizard", card);
    CHECK(fc.click_card, click_ui_item(w, card, "SFTP card"), "click on the SFTP card failed");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(fc.next, wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» not enabled");
    CHECK(fc.click_next, click_ui_item(w, next, "Next"), "click on «Next» failed");
    CHECK(fc.form, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "wizDestHostField") == 1;
    }, 2000), "SFTP form did not open");
    lookup(w, "wizDestNameField")->setProperty("text", QStringLiteral("NAS"));
    lookup(w, "wizDestHostField")->setProperty("text", QStringLiteral("127.0.0.1"));
    lookup(w, "wizDestPortField")->setProperty("text", port);
    lookup(w, "wizDestSftpPathField")->setProperty("text", path);
    lookup(w, "wizDestSftpUserField")->setProperty("text", user);
    QQuickItem* test = lookup(w, "wizDestTestButton");
    CHECK(fc.test, wait_until([&] { return test && test->isEnabled(); }, 2000), "«Test Connection» not enabled");
    show_on_page(w, "addDestinationWizard", test);
    CHECK(fc.click_test, click_ui_item(w, test, "Test Connection"), "click on «Test Connection» failed");
    return 0;
}

namespace {

using m3::loc;

// AC-M6-62-5: the result line, the dialog and accepting the new key.
int host_key_replace_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString old_print = qEnvironmentVariable("KESTIC_SMOKE_SFTP_OLD_FINGERPRINT");
    const QString new_print = qEnvironmentVariable("KESTIC_SMOKE_SFTP_FINGERPRINT");
    CHECK(17620, !old_print.isEmpty() && !new_print.isEmpty(), "KESTIC_SMOKE_SFTP_*FINGERPRINT not set");
    CHECK_RC(open_sftp_form_and_test(w, { 17621, 17622, 17623, 17624, 17625, 17626, 17627, 17628 }));
    QQuickItem* banner = lookup(w, "wizDestFeedbackBanner");
    QObject* again = lookup<QObject>(w, "wizDestConfirmHostKeyAgainAction");
    QObject* trust = lookup<QObject>(w, "wizDestShowHostKeyAction");
    CHECK2(17630, banner != nullptr, again != nullptr, "result line or «Confirm Key Again…» missing");
    CHECK(17631, wait_until([&] { return again->property("visible").toBool(); }, 15000),
          "(a) the result of the test does not offer «Confirm Key Again…»");
    CHECK_EQ(17632, again->property("text").toString(),
             loc(lang, "Confirm Key Again…", "Schlüssel neu bestätigen…"), "(a) action text");
    // Kirigami.MessageType.Error is 3.
    CHECK(17633, banner->property("type").toInt() == 3, "(a) the changed key stays an error");
    CHECK(17634, trust != nullptr && !trust->property("visible").toBool(), "(a) «Trust Server…» is offered for a changed key");
    QObject* trust_dialog = lookup<QObject>(w, "wizDestHostKeyDialog");
    CHECK(17635, trust_dialog != nullptr && !is_open(trust_dialog), "(a) «Trust This Server?» opened for a changed key");
    show_on_page(w, "addDestinationWizard", banner);
    // The message fades its content in after the message itself: wait until the button of the
    // action is drawn at full opacity, counting every item above it.
    QList<QQuickItem*> banner_items;
    for (QList<QQuickItem*> todo = banner->childItems(); !todo.isEmpty();) {
        QQuickItem* item = todo.takeFirst();
        banner_items << item;
        todo << item->childItems();
    }
    QQuickItem* again_button = nullptr;
    for (QQuickItem* item : std::as_const(banner_items)) {
        if (item->isVisible() && item->inherits("QQuickAbstractButton")
            && item->property("text").toString().remove(QLatin1Char('&')) == again->property("text").toString()) {
            again_button = item;
        }
    }
    CHECK(17664, again_button != nullptr, "(a) no button shows «Confirm Key Again…»");
    const auto drawn_opacity = [](const QQuickItem* item) {
        qreal opacity = 1.0;
        for (; item; item = item->parentItem()) {
            opacity *= item->opacity();
        }
        return opacity;
    };
    CHECK(17665, wait_until([&] { return drawn_opacity(again_button) >= 0.99; }, 3000),
          "(a) the result line does not fade in completely");
    CHECK(17666, again->property("enabled").toBool(), "(a) «Confirm Key Again…» is disabled");
    CHECK(17667, again_button->isEnabled(), "(a) the button of «Confirm Key Again…» is disabled");
    CHECK_RC(shot(w, other_shot(out_path, "m6-host-key-replace", "m6-host-key-changed"), 17636));

    QObject* dialog = lookup<QObject>(w, "wizDestHostKeyReplaceDialog");
    CHECK(17637, dialog != nullptr, "wizDestHostKeyReplaceDialog missing");
    CHECK(17658, !is_open(dialog), "(a) «Accept the Server’s New Key?» opened by itself");
    QMetaObject::invokeMethod(again, "trigger");
    CHECK(17638, wait_until([&] { return is_open(dialog); }, 2000), "(b) «Confirm Key Again…» does not open the dialog");
    wait_until([&] { return dialog->property("opacity").toDouble() >= 0.99; }, 1000);
    CHECK_EQ(17639, dialog->property("title").toString(),
             loc(lang, "Accept the Server’s New Key?", "Den neuen Schlüssel des Servers übernehmen?"), "(b) dialog title");
    QObject* old_area = lookup<QObject>(w, "wizDestHostKeyReplaceOldFingerprint");
    QObject* new_area = lookup<QObject>(w, "wizDestHostKeyReplaceNewFingerprint");
    CHECK2(17640, old_area != nullptr, new_area != nullptr, "(b) fingerprint missing");
    CHECK_EQ(17641, old_area->property("text").toString(), old_print, "(b) stored fingerprint");
    CHECK_EQ(17642, new_area->property("text").toString(), new_print, "(b) new fingerprint");
    CHECK(17643, m3::accessible_name(old_area).contains(old_print), "(b) the stored fingerprint is not in its accessible name");
    CHECK(17644, m3::accessible_name(new_area).contains(new_print), "(b) the new fingerprint is not in its accessible name");
    QObject* warning = lookup<QObject>(w, "wizDestHostKeyReplaceWarning");
    CHECK(17645, warning != nullptr && warning->property("visible").toBool(), "(b) the warning is missing");
    CHECK_EQ(17646, warning->property("text").toString(),
             loc(lang, "Only confirm if you know why the key changed. Otherwise ask the operator of the server.",
                 "Bestätigen Sie nur, wenn Sie wissen, warum sich der Schlüssel geändert hat. Sonst fragen Sie den Betreiber des Servers."),
             "(b) warning text");
    QQuickItem* focus = nullptr;
    CHECK(17647, wait_until([&] {
        focus = w->activeFocusItem();
        return focus && focus->property("text").toString() == loc(lang, "Cancel", "Abbrechen");
    }, 2000), qPrintable(QStringLiteral("(c) «Cancel» does not take the focus: ") + describe_focus_item(w->activeFocusItem())));
    CHECK_RC(shot(w, out_path, 17648));

    // Return on the focused «Cancel» closes the dialog and keeps the offer.
    send_key(w, Qt::Key_Return, Qt::NoModifier, QStringLiteral("\r"));
    CHECK(17649, wait_until([&] { return is_closed(dialog); }, 2000), "(c) Return does not close the dialog");
    CHECK(17650, again->property("visible").toBool(), "(c) Return accepted the new key");
    CHECK(17651, banner->property("type").toInt() == 3, "(c) Return accepted the new key: the result changed");

    QMetaObject::invokeMethod(again, "trigger");
    CHECK(17652, wait_until([&] { return is_open(dialog); }, 2000), "the dialog does not open again");
    // (b) both fingerprints are monospace and can be selected and copied.
    auto* old_item = qobject_cast<QQuickItem*>(old_area);
    auto* new_item = qobject_cast<QQuickItem*>(new_area);
    CHECK2(17659, old_item != nullptr, new_item != nullptr, "(b) fingerprint areas are no items");
    CHECK(17660, QFontInfo(old_area->property("font").value<QFont>()).fixedPitch(), "(b) the stored fingerprint is not monospace");
    CHECK(17661, QFontInfo(new_area->property("font").value<QFont>()).fixedPitch(), "(b) the new fingerprint is not monospace");
    old_item->forceActiveFocus();
    send_key(w, Qt::Key_A, Qt::ControlModifier, QStringLiteral("a"));
    send_key(w, Qt::Key_C, Qt::ControlModifier, QStringLiteral("c"));
    CHECK_EQ(17662, QGuiApplication::clipboard()->text(), old_print, "(b) the stored fingerprint cannot be selected and copied");
    new_item->forceActiveFocus();
    send_key(w, Qt::Key_A, Qt::ControlModifier, QStringLiteral("a"));
    send_key(w, Qt::Key_C, Qt::ControlModifier, QStringLiteral("c"));
    CHECK_EQ(17663, QGuiApplication::clipboard()->text(), new_print, "(b) the new fingerprint cannot be selected and copied");
    QObject* accept = lookup<QObject>(w, "wizDestReplaceHostKeyAction");
    CHECK(17653, accept != nullptr, "«Accept New Key» missing");
    CHECK_EQ(17654, accept->property("text").toString(), loc(lang, "Accept New Key", "Neuen Schlüssel übernehmen"), "button text");
    QMetaObject::invokeMethod(accept, "trigger");
    CHECK(17655, wait_until([&] { return banner->property("plainText").toString() == loc(lang, "No backup here yet – Kestic will create a new one.", "Hier liegt noch kein Backup – Kestic legt ein neues an."); }, 15000),
          qPrintable(QStringLiteral("(d) the test does not pass after accepting the new key: ") + banner->property("plainText").toString()));
    CHECK(17656, !again->property("visible").toBool(), "(d) «Confirm Key Again…» stays after the new key was accepted");
    CHECK(17657, wait_until([&] { return is_closed(dialog); }, 2000), "(d) the dialog stays open");
    return 0;
}

} // namespace

void run_host_key_replace_scene(QQuickWindow* window, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    if (const int rc = host_key_replace_checks(window, lang, out_path)) {
        smoke_fail("M6", rc, QStringLiteral("AC-M6-62-5 failed with code %1, see stderr").arg(rc));
        return;
    }
    smoke_finish("M6", warnings.get());
}

} // namespace kestic::smoke
