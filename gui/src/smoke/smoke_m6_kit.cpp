// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S02b smoke scenes: the recovery kit as the last step of «Add Destination», the «Security»
// row of a destination and its recovery kit page, the result when the kit cannot be activated,
// the summary of a connected repository, and the overview and restore area of an instance
// without backups whose destination holds backups of another computer. The scenes of renewing a kit are in smoke_m6_kit_renew.cpp.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m4_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"
#include <QCoreApplication>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QMetaProperty>
#include <QPointer>
#include <QQuickItem>
#include <QRegularExpression>
#include <QUrl>
#include <utility>

namespace kestic::smoke {

void wait_message_shown(QQuickWindow* w, QQuickItem* item) {
    wait_until([&] {
        return item->opacity() >= 1.0 && item->height() > 0.0 && item->height() >= item->implicitHeight();
    }, 2000);
    wait_settled(w, item);
}

namespace {

using a11y::call;
using a11y::settle;

// Opens «Add Destination» in `mode` with the folder destination `name` in `folder`, its
// connection test passed, at the step after the details.
QObject* open_kit_wizard(QQuickWindow* w, const char* mode, const QString& name, const QString& folder) {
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
    draft->setProperty("name", name);
    draft->setProperty("location", folder);
    draft->setProperty("connectionVerified", true);
    settle(w);
    return wizard;
}

bool wizard_closed(QQuickWindow* w) {
    QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
    return !w->property("inWizardLayer").toBool() && lookup(w, "addDestinationWizard") == nullptr;
}

// The passphrase in the kit `text` (the value of its passphrase line), empty when there is none.
QString passphrase_in(const QString& text) {
    static const QRegularExpression line(QStringLiteral("^(?:Recovery passphrase|Recovery-Passphrase): (\\S+)$"),
        QRegularExpression::MultilineOption);
    return line.match(text).captured(1);
}

// The objects below `w` (object and item tree) with a property whose value contains `secret`,
// as «objectName.property».
QStringList holders_of(QQuickWindow* w, const QString& secret) {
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

// Opens the detail page of `dest_id` and waits until its «Security» row stops saying «Kit
// missing» when `with_kit`, or says it otherwise.
int open_detail_with_kit_row(QQuickWindow* w, const QString& lang, const QString& dest_id, bool with_kit, int code,
    int row_code) {
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    CHECK(code, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && lookup(w, "destinationDetailPage") != nullptr;
    }, 5000), "no destination detail");
    const QString missing = m3::loc(lang, "Kit missing", "Kit fehlt");
    QQuickItem* row = nullptr;
    CHECK(row_code, wait_until([&] {
        row = lookup(w, "recoveryKitRow");
        return row && (row->property("labelText").toString() == missing) != with_kit;
    }, 30000), qPrintable(QStringLiteral("the «Security» row: %1").arg(row ? row->property("labelText").toString() : QString())));
    show_on_page(w, "destinationDetailPage", row);
    return 0;
}

// The kit step of a new repository: «Save Destination» waits for the confirmation, Enter does not
// go past it, going back takes the confirmation away and keeps the passphrase, and the saved
// file holds the text of the sheet.
int kit_step_checks(QQuickWindow* w, QObject* wizard, const QString& name,
    const QString& out_path, QString& kit_text) {
    QObject* next = lookup<QObject>(w, "wizDestNextButton");
    QQuickItem* stored = nullptr;
    CHECK(16004, wait_until([&] { return (stored = lookup(w, "wizDestStoredCheck")) != nullptr && stored->isVisible(); }, 3000),
        "the kit step is not shown");
    QObject* sheet = lookup<QObject>(w, "wizDestKitSheet");
    kit_text = sheet ? sheet->property("kitText").toString() : QString();
    const QString passphrase = passphrase_in(kit_text);
    CHECK(16005, passphrase.size() >= 22, qPrintable(QStringLiteral("no passphrase in the kit: %1").arg(kit_text)));
    CHECK(16006, !next->property("enabled").toBool(), "«Save Destination» enabled before the confirmation");
    // Enter activates the focused control: on the confirmation it ticks it, and the step stays.
    // The step gives the focus to its first control; once it has, the focus stays put.
    QQuickItem* save_file = lookup(w, "wizDestSaveFileButton");
    CHECK(16035, wait_until([&] { return w->activeFocusItem() == save_file; }, 3000),
        "the kit step does not focus its first control");
    stored->forceActiveFocus(Qt::TabFocusReason);
    CHECK(16034, w->activeFocusItem() == stored, "the confirmation does not take the focus");
    send_key(w, Qt::Key_Return);
    CHECK(16024, wait_until([&] { return stored->property("checked").toBool(); }, 2000), "Enter does not tick the confirmation");
    settle(w);
    CHECK2(16007, wizard_closed(w) == false, wizard->property("step").toInt() == 4, "Enter left the kit step");
    CHECK(16008, m3::row_by_name(model_named(w, "destinationsModel"), name) < 0, "Enter saved the destination");
    CHECK(16010, next->property("enabled").toBool(), "«Save Destination» stays disabled after the confirmation");
    wizard->setProperty("step", 3);
    settle(w);
    wizard->setProperty("step", 4);
    settle(w);
    CHECK(16011, !stored->property("checked").toBool(), "the confirmation stays after going back");
    CHECK(16012, !next->property("enabled").toBool(), "«Save Destination» enabled after going back");
    CHECK_EQ(16013, sheet->property("kitText").toString(), kit_text, "the kit after going back");

    const QString file = qEnvironmentVariable("KESTIC_SMOKE_KIT_FILE");
    // A file saved before the name changed holds another kit: its message goes with it.
    QMetaObject::invokeMethod(sheet, "saveTo", Q_ARG(QVariant, QUrl::fromLocalFile(file + QStringLiteral(".old")).toString()));
    settle(w);
    CHECK(16072, m3::count_visible(w, "wizDestSaveMessage") == 1, "no message after the first save");
    QObject* draft = wizard->property("draft").value<QObject*>();
    wizard->setProperty("step", 3);
    draft->setProperty("name", name + QStringLiteral(" 2"));
    wizard->setProperty("step", 4);
    settle(w);
    CHECK(16073, sheet->property("kitText").toString() != kit_text, "another name makes another kit");
    CHECK(16074, m3::count_visible(w, "wizDestSaveMessage") == 0, "the message of the earlier kit stays");
    wizard->setProperty("step", 3);
    draft->setProperty("name", name);
    wizard->setProperty("step", 4);
    settle(w);
    QMetaObject::invokeMethod(sheet, "saveTo", Q_ARG(QVariant, QUrl::fromLocalFile(file).toString()));
    settle(w);
    CHECK_EQ(16014, sheet->property("saveError").toString(), QString(), "saving the kit");
    QFile saved(file);
    CHECK(16015, saved.open(QIODevice::ReadOnly), "the kit file is missing");
    CHECK_EQ(16016, QString::fromUtf8(saved.readAll()), kit_text, "the kit file holds the text of the sheet");
    CHECK(16017, m3::count_visible(w, "wizDestSaveMessage") == 1, "no message after saving");
    wait_message_shown(w, lookup(w, "wizDestSaveMessage"));
    show_on_page(w, "addDestinationWizard", stored);
    CHECK(16018, click_ui_item(w, stored, "stored check"), "the confirmation does not take a click");
    CHECK(16009, next->property("enabled").toBool(), "«Save Destination» stays disabled after the click on the confirmation");
    QQuickItem* busy_row = lookup(w, "wizDestSubmittingRow");
    QQuickItem* busy_ind = lookup(w, "wizDestSubmittingIndicator");
    CHECK(16120, busy_row && !busy_row->isVisible() && busy_ind && !busy_ind->property("running").toBool(),
        "AddDestinationWizard kit step: busy indicator hidden and stopped when idle");
    return shot(w, other_shot(out_path, "m6-kit-", "m6-kit-wizard-"), 16019);
}

// AC-M6-02-8 (a) to (c) after «Add Destination» with the kit step.
int kit_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString name = qEnvironmentVariable("KESTIC_SMOKE_DEST_NAME");
    CHECK(16000, !name.isEmpty() && !qEnvironmentVariable("KESTIC_SMOKE_KIT_FILE").isEmpty(), "KESTIC_SMOKE_* not set");
    QObject* wizard = open_kit_wizard(w, "init", name, qEnvironmentVariable("KESTIC_SMOKE_FOLDER"));
    CHECK(16001, wizard != nullptr, "«Add Destination» did not open at its details");
    QObject* draft = wizard->property("draft").value<QObject*>();
    wizard->setProperty("step", 3);
    const QString password = qEnvironmentVariable("KESTIC_SMOKE_NEW_PASSWORD");
    draft->setProperty("repoPassword", password);
    draft->setProperty("repoPasswordConfirm", password);
    settle(w);
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(16002, next && next->property("enabled").toBool(), "«Next» disabled at the password");
    CHECK(16003, click_ui_item(w, next, "Next"), "«Next» does not take a click");
    QString kit_text;
    CHECK_RC(kit_step_checks(w, wizard, name, out_path, kit_text));
    const QString passphrase = passphrase_in(kit_text);

    QQuickItem* busy_row = lookup(w, "wizDestSubmittingRow");
    QQuickItem* busy_ind = lookup(w, "wizDestSubmittingIndicator");
    QQuickItem* busy_lbl = lookup(w, "wizDestSubmittingLabel");
    QQuickItem* show_cmd = lookup(w, "wizDestShowCommandButton");
    QQuickItem* sheet_item = lookup(w, "wizDestKitSheet");
    CHECK(16020, click_ui_item(w, next, "Save Destination"), "«Save Destination» does not take a click");
    // Issue #464: real Save Destination click shows busy indicator, locks wizard, blocks Escape.
    CHECK(16121, wait_until([&] {
        return busy_row && busy_row->isVisible() && busy_ind && busy_ind->isVisible()
            && busy_ind->property("running").toBool() && !next->isEnabled()
            && sheet_item && !sheet_item->isEnabled() && show_cmd && !show_cmd->isEnabled()
            && wizard->property("locked").toBool() && m3::count_visible(w, "wizardCancelButton") == 0;
    }, 5000), "AddDestinationWizard kit step: busy indicator visible and controls disabled while submitting");
    const QString busy_text = m3::loc(lang,
        "Creating destination and activating recovery kit\u2026",
        "Ziel wird angelegt und Wiederherstellungs-Kit wird aktiviert\u2026");
    CHECK_EQ(16122, busy_lbl ? busy_lbl->property("text").toString() : QString(), busy_text,
        "AddDestinationWizard kit step: submitting label text");
    CHECK_EQ(16123, m3::accessible_name(busy_ind), busy_text,
        "AddDestinationWizard kit step: BusyIndicator Accessible.name");
    send_key(w, Qt::Key_Escape);
    QCoreApplication::processEvents();
    CHECK(16125, !wizard_closed(w), "AddDestinationWizard kit step: Escape blocked while submitting");
    auto* wiz_flick = wizard->property("flickable").value<QQuickItem*>();
    CHECK(16132, wiz_flick && wait_until([&] {
        const qreal top = busy_row->mapToItem(wiz_flick, QPointF(0, 0)).y();
        const qreal bottom = busy_row->mapToItem(wiz_flick, QPointF(0, busy_row->height())).y();
        return busy_row->height() > 0.0 && top >= -1.0 && bottom <= wiz_flick->height() + 1.0;
    }, 3000), "AddDestinationWizard kit step: busy indicator auto-scrolled into visible viewport");
    settle(w);
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-", "m6-kit-wizard-submitting-"), 16124));
    CHECK(16021, wait_until([&] { return wizard_closed(w); }, 90000), "«Add Destination» did not close after saving");
    const QString dest_id = a11y::destination_id(w, name);
    CHECK(16022, !dest_id.isEmpty(), "the destination is not listed");
    CHECK_RC(open_detail_with_kit_row(w, lang, dest_id, true, 16023, 16036));
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-", "m6-kit-detail-"), 16025));

    QQuickItem* row = lookup(w, "recoveryKitRow");
    CHECK(16026, click_ui_item(w, row, "recovery kit row"), "the «Security» row does not take a click");
    QQuickItem* status = nullptr;
    CHECK(16027, wait_until([&] {
        finish_incubation(w);
        status = lookup(w, "kitStatusLabel");
        return !pages_moving(w) && status && status->isVisible();
    }, 5000), "the recovery kit page shows no status");
    const QString status_text = status->property("text").toString();
    const QRegularExpression shape(m3::loc(lang, "^Kit present · created on \\S*\\d\\S* · Key ID [0-9a-f]{8}…$",
        "^Kit vorhanden · erzeugt am \\S*\\d\\S* · Key-ID [0-9a-f]{8}…$"));
    CHECK(16028, shape.match(status_text).hasMatch(), qPrintable(QStringLiteral("(a) key ID and creation day: %1").arg(status_text)));
    QFile status_file(qEnvironmentVariable("KESTIC_SMOKE_STATUS_FILE"));
    CHECK(16029, status_file.open(QIODevice::WriteOnly) && status_file.write(status_text.toUtf8()) > 0, "the status line is not written");
    status_file.close();
    const QStringList holders = holders_of(w, passphrase);
    CHECK(16030, holders.isEmpty(), qPrintable(QStringLiteral("(b) the passphrase is still held by %1").arg(holders.join(QStringLiteral(", ")))));
    QQuickItem* renew = lookup(w, "kitRenewButton");
    CHECK2(16031, renew != nullptr, renew->isVisible(), "(c) no «Renew Kit…»");
    CHECK_EQ(16032, renew->property("text").toString(), m3::loc(lang, "Renew Kit…", "Kit erneuern…"), "(c) the renew button");
    CHECK(16107, renew->isEnabled(), "«Renew Kit…» is disabled without a key due for removal");
    CHECK(16108, m3::count_visible(w, "kitRenewHint") == 1, "«Renew Kit…» does not say what it does");
    return shot(w, out_path, 16033);
}

// The kit is not activated: the wizard shows the destination saved without a kit and is left
// only by «Close»; the kit page of another destination keeps it without a kit.
int kit_failure_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString name = qEnvironmentVariable("KESTIC_SMOKE_DEST_NAME");
    const QString other_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    CHECK(16040, !name.isEmpty() && !other_id.isEmpty(), "KESTIC_SMOKE_* not set");
    QObject* wizard = open_kit_wizard(w, "connect", name, qEnvironmentVariable("KESTIC_SMOKE_FOLDER"));
    CHECK(16041, wizard != nullptr, "«Add Destination» did not open to connect");
    wizard->property("draft").value<QObject*>()->setProperty("repoPassword", qEnvironmentVariable("KESTIC_SMOKE_REPO_PASSWORD"));
    wizard->setProperty("step", 3);
    settle(w);
    QQuickItem* stored = lookup(w, "wizDestStoredCheck");
    CHECK(16042, stored && click_ui_item(w, stored, "stored check"), "the kit step of a connected repository");
    CHECK(16043, click_ui_item(w, lookup(w, "wizDestNextButton"), "Save Destination"), "«Save Destination» does not take a click");
    QQuickItem* outcome = nullptr;
    CHECK(16044, wait_until([&] { return (outcome = lookup(w, "wizDestKitOutcome")) && outcome->isVisible(); }, 90000),
        "no result after a failed activation");
    CHECK_EQ(16045, wizard->property("kitOutcome").toString(), QStringLiteral("not_active"), "the outcome");
    CHECK(16046, outcome->property("text").toString().startsWith(m3::loc(lang,
        "The destination is saved, but the recovery kit is not active",
        "Das Ziel ist gespeichert, aber das Wiederherstellungs-Kit ist nicht aktiv")), "the message names the missing kit");
    CHECK(16109, m3::count_visible(w, "wizDestKitOutcomeDetail") == 0,
        "a general reason repeats the message of the failed kit");
    CHECK(16047, m3::count_visible(w, "wizDestKitText") == 0, "the kit is still shown");
    CHECK(16048, m3::count_visible(w, "wizardCancelButton") == 0, "«Cancel» is offered after saving");
    CHECK(16523, wait_until([&] { return m3::count_visible(w, "wizDestSummaryRepository") == 1; }, 90000),
        "AC-M6-05-7 the connected repository shows no summary below the outcome of the kit");
    send_key(w, Qt::Key_Escape);
    settle(w);
    CHECK(16049, !wizard_closed(w), "Escape closed the result");
    wait_message_shown(w, outcome);
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-failure-", "m6-kit-failure-wizard-"), 16050));
    CHECK(16051, click_ui_item(w, lookup(w, "wizDestCloseButton"), "Close"), "«Close» does not take a click");
    CHECK(16052, wait_until([&] { return wizard_closed(w); }, 3000), "«Close» did not close the wizard");
    const QString dest_id = a11y::destination_id(w, name);
    CHECK(16053, !dest_id.isEmpty(), "the destination is not saved");
    CHECK_RC(open_detail_with_kit_row(w, lang, dest_id, false, 16054, 16055));

    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, other_id));
    settle(w);
    QQuickItem* row = nullptr;
    CHECK(16056, wait_until([&] { return (row = lookup(w, "recoveryKitRow")) && row->isVisible(); }, 5000)
        && click_ui_item(w, row, "recovery kit row"), "the «Security» row of the other destination");
    QObject* create = nullptr;
    CHECK(16057, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (create = lookup<QObject>(w, "kitCreateAction")) && m3::count_visible(w, "kitMissingPlaceholder") == 1;
    }, 5000), "no «Create Kit…» on the kit page");
    trigger(create);
    settle(w);
    CHECK(16058, click_ui_item(w, lookup(w, "kitNextButton"), "Next"), "the explanation has no «Next»");
    // A kit saved and then cancelled is not the kit of the next attempt.
    QObject* page_sheet = lookup<QObject>(w, "kitPageKitSheet");
    QMetaObject::invokeMethod(page_sheet, "saveTo",
        Q_ARG(QVariant, QUrl::fromLocalFile(qEnvironmentVariable("KESTIC_SMOKE_KIT_FILE")).toString()));
    settle(w);
    CHECK(16075, m3::count_visible(w, "kitPageSaveMessage") == 1, "no message after saving on the kit page");
    CHECK(16076, click_ui_item(w, lookup(w, "kitCancelButton"), "Cancel"), "«Cancel» does not take a click");
    settle(w);
    trigger(create);
    settle(w);
    CHECK(16077, click_ui_item(w, lookup(w, "kitNextButton"), "Next"), "the explanation has no «Next» the second time");
    settle(w);
    CHECK(16078, m3::count_visible(w, "kitPageSaveMessage") == 0, "the message of the cancelled kit stays");
    CHECK(16065, wait_until([&] {
        QQuickItem* check = lookup(w, "kitPageStoredCheck");
        return check && check->hasActiveFocus();
    }, 5000), "the kit page does not move the focus to the confirmation");
    QQuickItem* activate = lookup(w, "kitActivateButton");
    CHECK(16059, activate && !activate->property("enabled").toBool(), "«Activate Kit» enabled before the confirmation");
    CHECK(16060, click_ui_item(w, lookup(w, "kitPageStoredCheck"), "stored check"), "the confirmation of the kit page");

    // Issue #464: real Activate Kit click shows busy indicator, disables actions, blocks Escape & tab switch.
    QObject* kit_page = lookup<QObject>(w, "recoveryKitPage");
    QQuickItem* act_row = lookup(w, "kitActivatingRow");
    QQuickItem* act_ind = lookup(w, "kitActivatingIndicator");
    QQuickItem* act_lbl = lookup(w, "kitActivatingLabel");
    QQuickItem* act_sheet = lookup(w, "kitPageKitSheet");
    QQuickItem* act_cancel = lookup(w, "kitCancelButton");
    QObject* show_cmd_act = lookup<QObject>(w, "recoveryKitShowCommandAction");
    CHECK(16126, kit_page && act_row && !act_row->isVisible() && act_ind && !act_ind->property("running").toBool()
        && show_cmd_act && show_cmd_act->property("enabled").toBool(),
        "RecoveryKitPage sheet: busy indicator hidden and Show Command enabled when idle");
    CHECK(16061, click_ui_item(w, activate, "Activate Kit"), "«Activate Kit» does not take a click");
    CHECK(16127, wait_until([&] {
        return act_row->isVisible() && act_ind->isVisible() && act_ind->property("running").toBool()
            && !activate->isEnabled() && act_sheet && !act_sheet->isEnabled()
            && act_cancel && !act_cancel->isVisible() && !show_cmd_act->property("enabled").toBool();
    }, 5000), "RecoveryKitPage sheet: busy indicator visible and controls disabled while activating");
    const QString act_text = m3::loc(lang,
        "Activating recovery kit\u2026", "Wiederherstellungs-Kit wird aktiviert\u2026");
    CHECK_EQ(16128, act_lbl ? act_lbl->property("text").toString() : QString(), act_text,
        "RecoveryKitPage sheet: activating label text");
    CHECK_EQ(16129, m3::accessible_name(act_ind), act_text,
        "RecoveryKitPage sheet: BusyIndicator Accessible.name");
    auto* kit_flick = kit_page->property("flickable").value<QQuickItem*>();
    CHECK(16133, kit_flick && wait_until([&] {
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
        CHECK(16134, click_ui_item(w, maint_row, "Edit maintenance schedule"), "click sibling row while locked");
    }
    QCoreApplication::processEvents();
    CHECK(16131, lookup<QObject>(w, "recoveryKitPage") == kit_page && w->property("activeTab").toInt() == 2
        && kit_page->property("stage").toString() == QLatin1String("sheet"),
        "RecoveryKitPage sheet: Escape, breadcrumb, pop, Alt+1, programmatic, and sibling nav blocked while activating");
    settle(w);
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-failure-", "m6-kit-page-activating-"), 16130));
    QQuickItem* result = nullptr;
    CHECK(16062, wait_until([&] { return (result = lookup(w, "kitResultMessage")) && result->isVisible(); }, 90000),
        "no result on the kit page");
    CHECK_EQ(16063, result->property("text").toString(),
        m3::loc(lang, "The kit is not active and does not open the backups. Create a new kit.",
            "Das Kit ist nicht aktiv und öffnet die Backups nicht. Erzeugen Sie ein neues Kit."),
        "the result of the kit page");
    wait_message_shown(w, result);
    return shot(w, out_path, 16064);
}

// «Set up first backup» without a destination: the kit stage follows the password, «Next» waits
// for the confirmation, and saving activates the kit and closes the wizard.
int onboarding_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString name = qEnvironmentVariable("KESTIC_SMOKE_DEST_NAME");
    const QString file = qEnvironmentVariable("KESTIC_SMOKE_KIT_FILE");
    const QString source = qEnvironmentVariable("KESTIC_SMOKE_SOURCE");
    CHECK(16080, !name.isEmpty() && !file.isEmpty() && !source.isEmpty(), "KESTIC_SMOKE_* not set");
    call(w, "openNewBackupWizard", { true });
    QObject* wizard = nullptr;
    CHECK(16081, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (wizard = lookup<QObject>(w, "newBackupWizard")) != nullptr;
    }, 5000), "«Set up first backup» did not open");
    CHECK(16082, wizard->property("integratedDestFlow").toBool(), "no destination step without destinations");
    wizard->setProperty("sourcePath", source);
    wizard->setProperty("stepIndex", 1);
    QQuickItem* card = nullptr;
    CHECK(16083, wait_until([&] {
        finish_incubation(w);
        return (card = lookup(w, "wizBackupDestTypeCard_folder")) && card->isVisible();
    }, 3000) && click_ui_item(w, card, "folder card"), "the folder card");
    QObject* draft = wizard->property("draft").value<QObject*>();
    wizard->setProperty("stepIndex", 2);
    draft->setProperty("name", name);
    draft->setProperty("location", qEnvironmentVariable("KESTIC_SMOKE_FOLDER"));
    draft->setProperty("connectionVerified", true);
    wizard->setProperty("stepIndex", 3);
    const QString password = qEnvironmentVariable("KESTIC_SMOKE_NEW_PASSWORD");
    draft->setProperty("repoPassword", password);
    draft->setProperty("repoPasswordConfirm", password);
    settle(w);
    QQuickItem* next = lookup(w, "wizBackupNextButton");
    QQuickItem* stored = nullptr;
    CHECK(16085, wait_until([&] { return (stored = lookup(w, "wizBackupDestStoredCheck")) && stored->isVisible(); }, 3000),
        "the kit sheet is visible in step 4");
    CHECK_EQ(16086, wizard->property("currentStage").toString(), QStringLiteral("dest_security"), "step 4 combines password and kit");
    QObject* sheet = lookup<QObject>(w, "wizBackupDestKitSheet");
    const QString kit_text = sheet->property("kitText").toString();
    CHECK(16087, passphrase_in(kit_text).size() >= 22, qPrintable(QStringLiteral("no passphrase in the kit: %1").arg(kit_text)));
    CHECK(16088, !next->property("enabled").toBool(), "«Next» enabled before the confirmation");
    // A kit file saved before the source changes may lie in the new source: back at the kit, a
    // new kit has to be saved and confirmed.
    const QString moved = file + QStringLiteral(".moved");
    QMetaObject::invokeMethod(sheet, "saveTo", Q_ARG(QVariant, QUrl::fromLocalFile(moved).toString()));
    settle(w);
    CHECK_EQ(16112, sheet->property("saveError").toString(), QString(), "saving the kit before the source changes");
    wizard->setProperty("stepIndex", 0);
    wizard->setProperty("sourcePath", QFileInfo(moved).absolutePath());
    wizard->setProperty("stepIndex", 3);
    settle(w);
    const QString renewed = passphrase_in(sheet->property("kitText").toString());
    CHECK(16113, renewed.size() >= 22 && renewed != passphrase_in(kit_text),
        "the kit keeps the passphrase of a file that may lie in the new source");
    CHECK(16114, !sheet->property("saved").toBool() && !next->property("enabled").toBool(),
        "the kit counts as saved and confirmed after the source changed");
    wizard->setProperty("stepIndex", 0);
    wizard->setProperty("sourcePath", source);
    wizard->setProperty("stepIndex", 3);
    settle(w);
    // The backup is not saved yet, but its chosen source is already off limits for the kit file.
    const QString in_source = QDir(source).filePath(QStringLiteral("kit.txt"));
    QMetaObject::invokeMethod(sheet, "saveTo", Q_ARG(QVariant, QUrl::fromLocalFile(in_source).toString()));
    settle(w);
    CHECK_EQ(16110, sheet->property("saveError").toString(),
        m3::loc(lang, "The kit cannot be saved in a folder that is backed up. Choose a separate, safe medium.",
            "Das Kit kann nicht in einem gesicherten Ordner gespeichert werden. Wählen Sie ein getrenntes, sicheres Medium."),
        "the kit file in the chosen source");
    CHECK(16111, !QFileInfo::exists(in_source), "a kit file was written in the chosen source");
    QMetaObject::invokeMethod(sheet, "saveTo", Q_ARG(QVariant, QUrl::fromLocalFile(file).toString()));
    settle(w);
    CHECK_EQ(16089, sheet->property("saveError").toString(), QString(), "saving the kit");
    show_on_page(w, "newBackupWizard", stored);
    CHECK(16090, click_ui_item(w, stored, "stored check"), "the confirmation does not take a click");
    CHECK(16091, next->property("enabled").toBool(), "«Next» stays disabled after the confirmation");
    wait_message_shown(w, lookup(w, "wizBackupDestSaveMessage"));
    CHECK_RC(shot(w, other_shot(out_path, "m6-kit-onboarding-", "m6-kit-onboarding-kit-"), 16092));
    CHECK(16093, click_ui_item(w, next, "Next"), "«Next» at the kit");
    QQuickItem* save = nullptr;
    CHECK(16094, wait_until([&] { return (save = lookup(w, "wizBackupSaveLaterButton")) && save->isVisible(); }, 3000),
        "no summary after the kit");
    CHECK(16095, click_ui_item(w, save, "Save, Back Up Later"), "«Save, Back Up Later» does not take a click");
    CHECK(16096, wait_until([&] {
        QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
        return !w->property("inWizardLayer").toBool() && lookup(w, "newBackupWizard") == nullptr;
    }, 90000), "the wizard did not close after saving");
    const QString dest_id = a11y::destination_id(w, name);
    CHECK(16097, !dest_id.isEmpty(), "the destination is not listed");
    CHECK_RC(open_detail_with_kit_row(w, lang, dest_id, true, 16068, 16069));
    return shot(w, out_path, 16098);
}

// The reason the overview names beside a disabled «Create Kit…», from KESTIC_SMOKE_KIT_BLOCK.
QString kit_block_reason(const QString& lang, const QString& block) {
    if (block == QLatin1String("unreachable")) {
        return m3::loc(lang, "First make the destination reachable", "Zuerst Ziel erreichbar machen");
    }
    if (block == QLatin1String("password_rejected")) {
        return m3::loc(lang, "First update the stored password", "Zuerst gespeichertes Passwort aktualisieren");
    }
    return QString();
}

QString escaped_markup(QString text) {
    return text.replace(QLatin1Char('&'), QLatin1String("&amp;"))
        .replace(QLatin1Char('<'), QLatin1String("&lt;"))
        .replace(QLatin1Char('>'), QLatin1String("&gt;"));
}

// Where the GUI keeps «Later» of the kit hint.
QString kit_hint_snooze_file() {
    return qEnvironmentVariable("XDG_STATE_HOME") + QStringLiteral("/kestic/kit-hint-later.json");
}

// «Later» or × (by `button`) hides the warning.
int kit_hint_put_off_checks(QQuickWindow* w, QQuickItem* button, const QString& out_path) {
    CHECK(16310, button != nullptr && click_ui_item(w, button, "put off"), "«Later» or × does not take a click");
    CHECK(16311, wait_until([&] {
        finish_incubation(w);
        QQuickItem* left = lookup(w, "kitHint");
        return !left || !left->isVisible();
    }, 3000), "«Later» or × leaves the hint shown");
    CHECK(16323, wait_until([] { return QFileInfo::exists(kit_hint_snooze_file()); }, 3000),
        "«Later» or × is not kept in the state directory");
    return shot(w, out_path, 16312);
}

// A refresh with the same destinations keeps the warning; one with other destinations rebuilds
// the warnings without putting any off. Returns the warning shown afterwards.
int kit_hint_refresh_checks(QQuickWindow* w, QQuickItem** hint) {
    auto* overview = lookup<QObject>(w, "overviewPage");
    CHECK(16317, overview != nullptr, "no overview page");
    const QPointer<QQuickItem> shown(*hint);
    for (int i = 0; i < 3; ++i) {
        QMetaObject::invokeMethod(overview, "refreshMissingKits");
    }
    finish_incubation(w);
    QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
    CHECK(16318, shown && shown->isVisible(), "a refresh with the same destinations rebuilds the hint");

    QVariantList changed = overview->property("missingKits").toList();
    changed.append(QVariantMap{
        { QStringLiteral("id"), QStringLiteral("00000000-0000-4000-8000-000000000000") },
        { QStringLiteral("name"), QStringLiteral("Other") },
        { QStringLiteral("reason"), QString() },
    });
    overview->setProperty("missingKits", changed);
    finish_incubation(w);
    QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
    CHECK(16319, !shown, "a changed list of destinations keeps the old hint");
    overview->setProperty("missingKitsJson", QString());
    QMetaObject::invokeMethod(overview, "refreshMissingKits");
    finish_incubation(w);
    QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
    CHECK(16320, !QFileInfo::exists(kit_hint_snooze_file()), "rebuilding the hints put one off");
    CHECK(16321, wait_until([&] {
        finish_incubation(w);
        return (*hint = lookup(w, "kitHint")) && (*hint)->isVisible();
    }, 3000), "the hint is gone after the rebuild");
    wait_message_shown(w, *hint);
    return 0;
}

// AC-M6-10-1, -3: the overview warns about the destination KESTIC_SMOKE_KIT_NAME without a kit,
// with its name as typed. `m6-kit-hint`: «Create Kit…» is enabled and opens the kit page of
// KESTIC_SMOKE_DEST_ID, and rebuilding the warnings starts no «Later»; `m6-kit-hint-later` and
// `m6-kit-hint-close`: «Later» or × hides the warning; `m6-kit-hint-blocked`: «Create Kit…» is
// disabled and the reason from KESTIC_SMOKE_KIT_BLOCK is shown.
int kit_hint_checks(QQuickWindow* w, const QString& lang, const QString& out_path, const QString& scene) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString name = qEnvironmentVariable("KESTIC_SMOKE_KIT_NAME");
    const QString reason = kit_block_reason(lang, qEnvironmentVariable("KESTIC_SMOKE_KIT_BLOCK"));
    const bool blocked = scene == QLatin1String("m6-kit-hint-blocked");
    CHECK(16300, !dest_id.isEmpty() && !name.isEmpty() && (!blocked || !reason.isEmpty()), "KESTIC_SMOKE_* not set");
    QQuickItem* hint = nullptr;
    CHECK(16301, wait_until([&] {
        finish_incubation(w);
        return (hint = lookup(w, "kitHint")) && hint->isVisible();
    }, 10000), "(a) the overview shows no hint for the missing kit");
    wait_message_shown(w, hint);
    const QString text = hint->property("text").toString();
    const QString message = escaped_markup(m3::loc(lang, "For the destination ‘%1’ there is no recovery kit.",
                                               "Für das Ziel «%1» gibt es kein Wiederherstellungs-Kit.")
                                               .arg(name))
        + QStringLiteral("<br>")
        + m3::loc(lang, "Without the kit, the data cannot be read if the password is lost.",
            "Ohne Kit sind die Daten bei Verlust des Passworts nicht mehr lesbar.");
    CHECK(16302, text.contains(message), qPrintable(QStringLiteral("(a) the hint text: %1").arg(text)));
    QQuickItem* create = visible_button(hint, "Create Kit…|Kit erzeugen…");
    CHECK(16303, create != nullptr, "(a) the hint has no «Create Kit…»");
    QQuickItem* later = visible_button(hint, "Later|Später");
    CHECK(16304, later != nullptr, "the hint has no «Later»");
    if (blocked) {
        CHECK(16305, !create->isEnabled(), "(a) «Create Kit…» is enabled while blocked");
        CHECK(16306, text.contains(reason), qPrintable(QStringLiteral("(b) no reason «%1» in: %2").arg(reason, text)));
        return shot(w, out_path, 16307);
    }
    CHECK(16308, create->isEnabled(), "(a) «Create Kit…» is disabled");
    CHECK(16309, !text.contains(QLatin1String("Zuerst")) && !text.contains(QLatin1String("First ")),
        "a reason is shown although the kit can be created");
    if (scene == QLatin1String("m6-kit-hint-later")) {
        return kit_hint_put_off_checks(w, later, out_path);
    }
    if (scene == QLatin1String("m6-kit-hint-close")) {
        return kit_hint_put_off_checks(w, visible_button(hint, "Close|Schließen"), out_path);
    }
    CHECK_RC(kit_hint_refresh_checks(w, &hint));
    create = visible_button(hint, "Create Kit…|Kit erzeugen…");
    CHECK(16322, create != nullptr && create->isEnabled(), "«Create Kit…» is missing after the rebuild");
    CHECK_RC(shot(w, out_path, 16313));
    CHECK(16314, click_ui_item(w, create, "Create Kit"), "«Create Kit…» does not take a click");
    CHECK(16315, wait_until([&] {
        finish_incubation(w);
        auto* page = lookup<QObject>(w, "recoveryKitPage");
        QQuickItem* missing = lookup(w, "kitMissingPlaceholder");
        return !pages_moving(w) && page && page->property("destinationId").toString() == dest_id && missing
            && missing->isVisible();
    }, 5000), "«Create Kit…» does not open the kit page of the destination");
    return shot(w, other_shot(out_path, "m6-kit-hint-", "m6-kit-hint-page-"), 16316);
}

// AC-M6-05-7: connecting a repository with Kestic backups of another computer and a snapshot
// without a Kestic tag ends with the step «Summary»: (a) the repository ID, the number of
// snapshots, the backups per computer and the snapshots without a tag, (b) the sentence that
// Kestic never removes them, and (c) «Manual only» maintenance. «Close» leaves the wizard.
int connect_summary_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString name = qEnvironmentVariable("KESTIC_SMOKE_DEST_NAME");
    const QString repo_id = qEnvironmentVariable("KESTIC_SMOKE_SUMMARY_REPO");
    const QString host = qEnvironmentVariable("KESTIC_SMOKE_SUMMARY_HOST");
    CHECK(16500, !name.isEmpty() && !repo_id.isEmpty() && !host.isEmpty(), "KESTIC_SMOKE_* not set");
    QObject* wizard = open_kit_wizard(w, "connect", name, qEnvironmentVariable("KESTIC_SMOKE_FOLDER"));
    CHECK(16501, wizard != nullptr, "«Add Destination» did not open to connect");
    wizard->property("draft").value<QObject*>()->setProperty("repoPassword", qEnvironmentVariable("KESTIC_SMOKE_REPO_PASSWORD"));
    wizard->setProperty("step", 3);
    settle(w);
    QQuickItem* stored = lookup(w, "wizDestStoredCheck");
    CHECK(16502, stored && click_ui_item(w, stored, "stored check"), "the kit step of a connected repository");
    CHECK(16503, click_ui_item(w, lookup(w, "wizDestNextButton"), "Save Destination"), "«Save Destination» does not take a click");
    QQuickItem* repository = nullptr;
    CHECK(16504, wait_until([&] {
        return (repository = lookup(w, "wizDestSummaryRepository")) && repository->isVisible();
    }, 90000), qPrintable(QStringLiteral("no summary after saving: outcome «%1»").arg(wizard->property("kitOutcome").toString())));
    CHECK(16505, wizard->property("step").toInt() == 4, "the summary is not the fourth step");
    const auto text_of = [&](const char* object) {
        QQuickItem* item = lookup(w, object);
        return item && item->isVisible() ? item->property("text").toString() : QString();
    };
    CHECK_EQ(16506, text_of("wizDestSummaryRepository"),
        m3::loc(lang, "Repository ID: %1", "Repository-ID: %1").arg(repo_id), "(a) the repository ID");
    CHECK_EQ(16507, text_of("wizDestSummarySnapshots"), m3::loc(lang, "4 snapshots", "4 Snapshots"), "(a) the snapshots");
    CHECK_EQ(16508, text_of("wizDestSummaryHost_0"),
        m3::loc(lang, "‘%1’: 2 Kestic backups", "«%1»: 2 Kestic-Backups").arg(host), "(a) the backups of the other computer");
    CHECK(16509, lookup(w, "wizDestSummaryHost_1") == nullptr, "a computer without Kestic backups is listed");
    CHECK_EQ(16510, text_of("wizDestSummaryUntagged"),
        m3::loc(lang, "1 snapshot without a Kestic tag", "1 Snapshot ohne Kestic-Tag"), "(a) the snapshots without a tag");
    CHECK_EQ(16511, text_of("wizDestSummaryNeverRemoves"),
        m3::loc(lang, "Kestic never removes snapshots without its own tag.", "Kestic entfernt nie Snapshots ohne eigenen Tag."),
        "(b) the sentence");
    CHECK_EQ(16512, text_of("wizDestSummaryMaintenance"),
        m3::loc(lang, "Maintenance: Manual only", "Wartung: Nur manuell"), "(c) the maintenance");
    // A host name is shown as written, never as markup.
    CHECK(16513, lookup(w, "wizDestSummaryHost_0")->property("textFormat").toInt() == int(Qt::PlainText),
        "the host line is not plain text");
    CHECK(16558, text_of("wizDestSummaryHost_0").contains(QStringLiteral("<b>alt</b>")),
        "the host line does not show the host name with its markup as literal text");
    CHECK(16514, m3::count_visible(w, "wizDestNextButton") == 0 && m3::count_visible(w, "wizardCancelButton") == 0,
        "«Save Destination» or «Cancel» is offered after saving");
    CHECK(16515, m3::count_visible(w, "wizDestSummaryError") == 0, "the summary shows an error");
    show_on_page(w, "addDestinationWizard", lookup(w, "wizDestSummaryMaintenance"));
    CHECK_RC(shot(w, out_path, 16516));
    CHECK(16517, click_ui_item(w, lookup(w, "wizDestCloseButton"), "Close"), "«Close» does not take a click");
    CHECK(16518, wait_until([&] { return wizard_closed(w); }, 3000), "«Close» did not close the wizard");
    return 0;
}

// Waits until the overview has asked the destinations for backups of other computers.
bool found_answered(QQuickWindow* w) {
    return wait_until([&] {
        QQuickItem* page = lookup(w, "overviewPage");
        return page && !page->property("foundLoading").toBool() && page->property("foundAsked").toBool()
            && m3::count_visible(w, "stateLoadingPlaceholder") == 0;
    }, 30000);
}

// AC-M6-05-8, negative case: a destination without backups of other computers leaves the
// overview of an instance without backups at the welcome view.
int found_none_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    CHECK(16530, found_answered(w), "the overview did not ask the destinations");
    CHECK(16531, m3::count_visible(w, "foundBackupsView") == 0, "found backups are shown without any");
    CHECK(16532, m3::count_visible(w, "welcomeView") == 1, "no welcome view without found backups");
    CHECK_RC(shot(w, out_path, 16533));
    return 0;
}

// AC-M6-05-9 (c): the restore area lists the backups of computer «alt» on top, the one with a
// description by name, the other with the text for an unreadable one; a row opens only the
// snapshots of its backup.
int found_restore_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString dest = qEnvironmentVariable("KESTIC_SMOKE_FOUND_DEST");
    const QString named = qEnvironmentVariable("KESTIC_SMOKE_FOUND_NAMED");
    const QString unnamed = qEnvironmentVariable("KESTIC_SMOKE_FOUND_UNNAMED");
    QObject* backend = child_object(w, "appBackend");
    CHECK(16545, wait_until([&] {
        return w->property("activeTab").toInt() == 4 && !backend->property("restore_overview_loading").toBool()
            && m4::model_rows(w, "restoreGroupsModel") == 3;
    }, 30000), qPrintable(QStringLiteral("the restore area does not list 3 groups: %1")
                              .arg(m4::model_rows(w, "restoreGroupsModel"))));
    QAbstractItemModel* groups = model_named(w, "restoreGroupsModel");
    const auto row_of_code = [&](const QString& code) {
        for (int r = 0; r < groups->rowCount(); ++r) {
            if (role_value(groups, r, "group").toString() == code) {
                return r;
            }
        }
        return -1;
    };
    const int named_row = row_of_code(QStringLiteral("described:%1:%2").arg(dest, named));
    const int unnamed_row = row_of_code(QStringLiteral("described:%1:%2").arg(dest, unnamed));
    CHECK(16546, named_row >= 0 && named_row < 2, "(c) the backup with a description is not on top");
    CHECK(16547, unnamed_row >= 0 && unnamed_row < 2, "(c) the backup without a description is not on top");
    CHECK_EQ(16548, role_value(groups, 2, "group").toString(), QStringLiteral("unassigned"),
        "the unassigned snapshots follow the backups");
    CHECK_EQ(16549, role_value(groups, named_row, "name").toString(), QStringLiteral("Dokumente"), "(c) the name");
    CHECK_EQ(16550, role_value(groups, unnamed_row, "name").toString(),
        m3::loc(lang, "Backup without a readable description", "Backup ohne lesbare Beschreibung"),
        "(c) the backup without a readable description");
    CHECK_EQ(16551, role_value(groups, named_row, "subtitle").toString(),
        m3::loc(lang, "2 snapshots from computer ‘alt’", "2 Snapshots von Rechner «alt»"), "(c) count and computer");
    CHECK_EQ(16552, role_value(groups, named_row, "explanation").toString(),
        m3::loc(lang, "Backup not configured here", "Backup hier nicht angelegt"), "(b) the explanation");
    // The click on «Restore Files» leaves the pointer over a row; only the selection may show.
    send_mouse(w, QPointF(1, 1), Qt::NoButton, QEvent::MouseMove, 20);
    const auto rows_with = [&](const char* property) {
        int n = 0;
        const auto rows = m3::objects_named(w, "restoreGroupListItem");
        for (QObject* row : rows) {
            auto* item = qobject_cast<QQuickItem*>(row);
            if (item && item->isVisible() && item->property(property).toBool()) {
                ++n;
            }
        }
        return n;
    };
    CHECK(16556, wait_until([&] { return rows_with("hovered") == 0; }, 5000), "a group row still shows hover");
    CHECK(16557, rows_with("highlighted") <= 1, "more than one group row looks selected");
    CHECK_RC(shot(w, out_path, 16553));
    QMetaObject::invokeMethod(w, "openRestoreGroup",
        Q_ARG(QVariant, QStringLiteral("described:%1:%2").arg(dest, named)), Q_ARG(QVariant, QStringLiteral("Dokumente")));
    CHECK(16554, m4::wait_for_group(w, backend, QStringLiteral("Dokumente"), 2),
        "(c) the row does not open the two snapshots of its backup");
    return 0;
}

// AC-M6-05-8 (a), (b): the overview of an instance without backups whose destination «NAS»
// holds backups of another computer shows «Backups found on ‘NAS’» instead of the welcome view;
// «Restore Files» opens the restore area and «Take Backups Over…» the page of that destination.
int found_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString dest = qEnvironmentVariable("KESTIC_SMOKE_FOUND_DEST");
    CHECK(16534, !dest.isEmpty(), "KESTIC_SMOKE_FOUND_DEST not set");
    CHECK(16535, found_answered(w), "the overview did not ask the destinations");
    CHECK(16536, m3::count_visible(w, "foundBackupsView") == 1, "(a) no found backups");
    CHECK_EQ(16537, lookup(w, "foundBackupsHeading")->property("text").toString(),
        m3::loc(lang, "Backups found on ‘NAS’", "Backups auf «NAS» gefunden"), "(a) the heading");
    CHECK(16538, m3::count_visible(w, "welcomeView") == 0, "(b) the welcome view is shown");
    QQuickItem* restore = lookup(w, "foundRestoreButton");
    QQuickItem* adopt = lookup(w, "foundAdoptButton");
    CHECK_EQ(16539, restore->property("text").toString(),
        m3::loc(lang, "Restore Files", "Dateien wiederherstellen"), "(a) [Restore Files]");
    CHECK_EQ(16540, adopt->property("text").toString(),
        m3::loc(lang, "Take Backups Over…", "Backups übernehmen…"), "(a) [Take Backups Over…]");
    CHECK_RC(shot(w, out_path, 16541));
    CHECK(16542, click_ui_item(w, restore, "Restore Files"), "«Restore Files» does not take a click");
    QString restore_shot = out_path;
    restore_shot.replace(QLatin1String("m6-kit-found-backups"), QLatin1String("m6-kit-found-restore"));
    CHECK_RC(found_restore_checks(w, lang, restore_shot));
    QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, 0));
    CHECK(16543, wait_until([&] { return m3::count_visible(w, "foundAdoptButton") == 1; }, 5000),
        "the overview does not come back with its found backups");
    CHECK(16544, click_ui_item(w, lookup(w, "foundAdoptButton"), "Take Backups Over"), "«Take Backups Over…» does not take a click");
    CHECK(16555, wait_until([&] {
        QQuickItem* page = lookup(w, "adoptBackupsPage");
        return page && page->property("destinationId").toString() == dest;
    }, 5000), "«Take Backups Over…» does not open the page of «NAS»");
    return 0;
}

int s01_onboarding_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString name = qEnvironmentVariable("KESTIC_SMOKE_DEST_NAME");
    const QString folder = qEnvironmentVariable("KESTIC_SMOKE_FOLDER");
    const QString password = qEnvironmentVariable("KESTIC_SMOKE_NEW_PASSWORD");
    CHECK(17000, !name.isEmpty() && !folder.isEmpty() && !password.isEmpty(), "KESTIC_SMOKE_* not set");

    QQuickItem* setup_btn = nullptr;
    CHECK(17001, wait_until([&] {
        finish_incubation(w);
        return (setup_btn = lookup(w, "setupFirstBackupButton")) && setup_btn->isVisible();
    }, 5000), "welcome setupFirstBackupButton not visible");
    CHECK(17002, click_ui_item(w, setup_btn, "Set Up First Backup"), "click setupFirstBackupButton");

    QObject* wizard = nullptr;
    CHECK(17003, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (wizard = lookup<QObject>(w, "newBackupWizard")) != nullptr;
    }, 5000), "newBackupWizard did not open");
    CHECK(17004, wizard->property("integratedDestFlow").toBool(), "must use integrated destination flow");
    CHECK(17005, wizard->property("totalSteps").toInt() == 5, "AC-M6-01-1: exactly 5 steps");
    CHECK_EQ(17006, wizard->property("sourcePath").toString(), QDir::homePath(), "AC-M6-01-2(a): default source is $HOME");
    settle(w);
    CHECK(17007, save_screenshot(w, m4::screenshot_variant(out_path, "-step1")), "step 1 screenshot");

    const bool is_wide = w->width() >= 700;
    QQuickItem* next = lookup(w, "wizBackupNextButton");
    CHECK(17008, next && click_ui_item(w, next, "Step 1 Next"), "advance to step 2");
    QQuickItem* drive_card = nullptr;
    QQuickItem* folder_card = nullptr;
    QQuickItem* sftp_card = nullptr;
    QQuickItem* rest_card = nullptr;
    QQuickItem* cloud_card = nullptr;
    QQuickItem* rclone_card = nullptr;
    QQuickItem* needs_section = nullptr;
    CHECK(17009, wait_until([&] {
        finish_incubation(w);
        drive_card = lookup(w, "wizBackupDestTypeCard_drive");
        folder_card = lookup(w, "wizBackupDestTypeCard_folder");
        sftp_card = lookup(w, "wizBackupDestTypeCard_sftp");
        rest_card = lookup(w, "wizBackupDestTypeCard_rest");
        cloud_card = lookup(w, "wizBackupDestTypeCard_cloud");
        rclone_card = lookup(w, "wizBackupDestTypeCard_rclone");
        needs_section = lookup(w, "wizBackupDestNeedsInstallationSection");
        return drive_card && folder_card && sftp_card && rest_card && cloud_card
            && rclone_card && rclone_card->isVisible() && needs_section && needs_section->isVisible();
    }, 5000), "step 2 target type cards visible");
    settle(w);
    const qreal needs_y = needs_section->mapToScene(QPointF(0, 0)).y();
    CHECK(17010,
        drive_card->mapToScene(QPointF(0, 0)).y() < needs_y
            && folder_card->mapToScene(QPointF(0, 0)).y() < needs_y
            && sftp_card->mapToScene(QPointF(0, 0)).y() < needs_y
            && rest_card->mapToScene(QPointF(0, 0)).y() < needs_y
            && cloud_card->mapToScene(QPointF(0, 0)).y() < needs_y
            && rclone_card->mapToScene(QPointF(0, 0)).y() > needs_y,
        "AC-M6-01-3(a): all ready cards appear before Needs Installation and rclone");
    m4::scroll_into_view(rclone_card);
    settle(w);
    CHECK(17011, click_ui_item(w, rclone_card, "rclone card"), "select rclone card");
    QQuickItem* pkg_label = nullptr;
    CHECK(17012, wait_until([&] {
        finish_incubation(w);
        pkg_label = lookup(w, "wizBackupDestInstallPackageLabel");
        return pkg_label && pkg_label->isVisible()
            && pkg_label->property("text").toString().contains(QLatin1String("rclone"));
    }, 3000), "AC-M6-01-3(b): rclone shows package name rclone");
    m4::scroll_into_view(folder_card);
    settle(w);
    CHECK(17013, save_screenshot(w, m4::screenshot_variant(out_path, "-step2")), "step 2 screenshot");
    CHECK(17014, click_ui_item(w, folder_card, "folder card"), "select folder card");
    CHECK(17015, click_ui_item(w, next, "Step 2 Next"), "advance to step 3");

    CHECK(17016, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("dest_details");
    }, 3000), "step 3 dest_details");
    QQuickItem* name_field = lookup(w, "wizBackupDestNameField");
    QQuickItem* loc_field = lookup(w, "wizBackupDestLocationField");
    QQuickItem* test_btn = lookup(w, "wizBackupDestTestButton");
    CHECK(17017, name_field && loc_field && test_btn, "step 3 fields present");
    CHECK(17018, enter_text_field(w, name_field, name, "Dest Name"), "enter Dest Name");
    CHECK(17019, enter_text_field(w, loc_field, folder, "Dest Location"), "enter Dest Location");
    CHECK(17020, click_ui_item(w, test_btn, "Test Connection"), "run connection test");
    QObject* draft = wizard->property("draft").value<QObject*>();
    CHECK(17021, wait_until([&] { return draft && draft->property("connectionAccepted").toBool(); }, 10000), "connection test enables Next");
    settle(w);
    CHECK(17022, save_screenshot(w, m4::screenshot_variant(out_path, "-step3")), "step 3 screenshot");
    CHECK(17023, click_ui_item(w, next, "Step 3 Next"), "advance to step 4");

    CHECK(17024, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("dest_security");
    }, 3000), "step 4 dest_security");
    QQuickItem* pw_field = lookup(w, "wizBackupDestPasswordField");
    QQuickItem* pw_confirm = lookup(w, "wizBackupDestPasswordConfirmField");
    QQuickItem* stored = lookup(w, "wizBackupDestStoredCheck");
    CHECK(17025, pw_field && pw_confirm && stored, "step 4 password and kit fields visible");
    CHECK(17026, enter_text_field(w, pw_field, password, "Backup Password"), "enter Backup Password");
    CHECK(17027, enter_text_field(w, pw_confirm, password, "Repeat Password"), "enter Repeat Password");
    settle(w);
    CHECK(17028, !next->isEnabled(), "AC-M6-01-6(a): Next disabled before kit confirmation");
    m4::scroll_into_view(stored);
    settle(w);
    CHECK(17029, click_ui_item(w, stored, "Stored Check"), "confirm kit stored");
    CHECK(17030, wait_until([&] { return next->isEnabled(); }, 3000), "Next enabled after kit confirmation");
    settle(w);
    CHECK(17031, save_screenshot(w, m4::screenshot_variant(out_path, "-step4")), "step 4 screenshot");
    CHECK(17032, !QFile::exists(folder + QStringLiteral("/config")), "AC-M6-01-8(a): no repo created at step 4");
    CHECK(17033, click_ui_item(w, next, "Step 4 Next"), "advance to step 5");

    CHECK(17034, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("summary");
    }, 3000), "step 5 summary");
    QQuickItem* start_now = lookup(w, "wizBackupStartNowButton");
    QQuickItem* save_later = lookup(w, "wizBackupSaveLaterButton");
    QQuickItem* estimate = lookup(w, "wizBackupEstimateLabel");
    CHECK(17035, start_now && start_now->isVisible() && start_now->isEnabled(), "AC-M6-01-1: Back Up Now ready");
    CHECK(17036, save_later && save_later->isVisible() && save_later->isEnabled(), "AC-M6-01-9: Save Later ready");
    CHECK(17037, wait_until([&] {
        return wizard->property("draftDryRunState").toString() == QLatin1String("done")
            && estimate && estimate->isVisible()
            && !estimate->property("text").toString().isEmpty();
    }, 15000), "AC-M6-01-5: dry-run size estimate displayed");
    settle(w);
    if (is_wide) {
        QQuickItem* cancel_btn = lookup(w, "wizardCancelButton");
        CHECK(17038, cancel_btn && qAbs(save_later->mapToScene(QPointF(0, 0)).y() - cancel_btn->mapToScene(QPointF(0, 0)).y()) < 2.0,
            "wide layout keeps footer buttons on one row");
    }
    CHECK(17039, save_screenshot(w, m4::screenshot_variant(out_path, "-step5")), "step 5 screenshot");
    CHECK(17040, click_ui_item(w, save_later, "Save, Back Up Later"), "click Save, Back Up Later");
    CHECK(17041, wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 30000), "wizard closes after save");
    settle(w);
    CHECK(17042, save_screenshot(w, out_path), "overview screenshot");
    Q_UNUSED(lang);
    return 0;
}

int s01_cancel_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    Q_UNUSED(lang);
    const QString name = qEnvironmentVariable("KESTIC_SMOKE_DEST_NAME");
    const QString folder = qEnvironmentVariable("KESTIC_SMOKE_FOLDER");
    const QString password = qEnvironmentVariable("KESTIC_SMOKE_NEW_PASSWORD");
    CHECK(17043, !name.isEmpty() && !folder.isEmpty() && !password.isEmpty(), "KESTIC_SMOKE_* not set");

    QQuickItem* setup_btn = nullptr;
    CHECK(17044, wait_until([&] {
        finish_incubation(w);
        return (setup_btn = lookup(w, "setupFirstBackupButton")) && setup_btn->isVisible();
    }, 5000), "welcome setupFirstBackupButton not visible");
    CHECK(17045, click_ui_item(w, setup_btn, "Set Up First Backup"), "click setupFirstBackupButton");

    QObject* wizard = nullptr;
    CHECK(17046, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (wizard = lookup<QObject>(w, "newBackupWizard")) != nullptr;
    }, 5000), "newBackupWizard did not open");
    QQuickItem* next = lookup(w, "wizBackupNextButton");
    CHECK(17047, next && click_ui_item(w, next, "Step 1 Next"), "advance to step 2");
    QQuickItem* folder_card = nullptr;
    CHECK(17048, wait_until([&] {
        finish_incubation(w);
        return (folder_card = lookup(w, "wizBackupDestTypeCard_folder")) && folder_card->isVisible();
    }, 5000), "folder card visible");
    m4::scroll_into_view(folder_card);
    settle(w);
    CHECK(17049, click_ui_item(w, folder_card, "folder card"), "select folder card");
    CHECK(17050, click_ui_item(w, next, "Step 2 Next"), "advance to step 3");

    CHECK(17051, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("dest_details");
    }, 3000), "step 3 dest_details");
    QQuickItem* name_field = lookup(w, "wizBackupDestNameField");
    QQuickItem* loc_field = lookup(w, "wizBackupDestLocationField");
    QQuickItem* test_btn = lookup(w, "wizBackupDestTestButton");
    CHECK(17052, enter_text_field(w, name_field, name, "Dest Name"), "enter Dest Name");
    CHECK(17053, enter_text_field(w, loc_field, folder, "Dest Location"), "enter Dest Location");
    CHECK(17054, click_ui_item(w, test_btn, "Test Connection"), "run connection test");
    QObject* draft = wizard->property("draft").value<QObject*>();
    CHECK(17055, wait_until([&] { return draft && draft->property("connectionAccepted").toBool(); }, 10000), "connection test enables Next");
    CHECK(17056, click_ui_item(w, next, "Step 3 Next"), "advance to step 4");

    CHECK(17057, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("dest_security");
    }, 3000), "step 4 dest_security");
    QQuickItem* pw_field = lookup(w, "wizBackupDestPasswordField");
    QQuickItem* pw_confirm = lookup(w, "wizBackupDestPasswordConfirmField");
    QQuickItem* stored = lookup(w, "wizBackupDestStoredCheck");
    CHECK(17058, enter_text_field(w, pw_field, password, "Backup Password"), "enter Backup Password");
    CHECK(17059, enter_text_field(w, pw_confirm, password, "Repeat Password"), "enter Repeat Password");
    m4::scroll_into_view(stored);
    settle(w);
    CHECK(17060, click_ui_item(w, stored, "Stored Check"), "confirm kit stored");

    QQuickItem* cancel_btn = lookup(w, "wizardCancelButton");
    CHECK(17061, cancel_btn && click_ui_item(w, cancel_btn, "Cancel"), "click Cancel at step 4");
    QObject* dlg = nullptr;
    CHECK(17062, wait_until([&] {
        finish_incubation(w);
        dlg = lookup<QObject>(w, "discardBackupDialog");
        return dlg && dlg->property("opened").toBool();
    }, 3000), "discard dialog visible");
    CHECK(17063, QMetaObject::invokeMethod(dlg, "discarded"), "invoke discarded");
    CHECK(17064, wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 5000), "wizard closed after discard");
    settle(w);
    CHECK(17065, save_screenshot(w, out_path), "cancel overview screenshot");
    return 0;
}

int s01_restic_outdated_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString folder = qEnvironmentVariable("KESTIC_SMOKE_FOLDER");
    const bool restic_missing = qEnvironmentVariable("KESTIC_SMOKE_RESTIC_MISSING") == QLatin1String("1");
    const bool test_download = qEnvironmentVariable("KESTIC_SMOKE_RESTIC_DOWNLOAD") == QLatin1String("1");
    CHECK(17100, !folder.isEmpty(), "KESTIC_SMOKE_FOLDER not set");

    QQuickItem* welcome_banner = nullptr;
    QQuickItem* connect_btn = nullptr;
    QQuickItem* connect_reason = nullptr;
    QQuickItem* setup_btn = nullptr;
    CHECK(17101, wait_until([&] {
        finish_incubation(w);
        welcome_banner = lookup(w, "welcomeResticInfoBanner");
        connect_btn = lookup(w, "connectExistingButton");
        connect_reason = lookup(w, "connectExistingDisabledReason");
        setup_btn = lookup(w, "setupFirstBackupButton");
        return welcome_banner && welcome_banner->isVisible() && connect_btn && setup_btn && setup_btn->isVisible();
    }, 5000), "AC-M6-01-15(a): welcomeResticInfoBanner visible");
    CHECK(17102,
        welcome_banner->property("text").toString().contains(
            m3::loc(lang, "Kestic needs the helper program restic in version 0.18 or newer.",
                "Kestic braucht das Hilfsprogramm restic in Version 0.18 oder neuer.")),
        "AC-M6-01-15(a): welcome banner text");
    QQuickItem* red_banner = lookup(w, "blockingStatusBanner");
    CHECK(17103, !red_banner || !red_banner->isVisible(), "AC-M6-01-15(b): no red error bar on Welcome");
    CHECK(17104, !connect_btn->isEnabled(), "AC-M6-01-15(c): Connect Existing Backup disabled");
    CHECK(17105, connect_reason && connect_reason->isVisible()
        && connect_reason->property("text").toString().contains(
            m3::loc(lang, "0.18", "0.18")),
        "AC-M6-01-15(c): disabled reason visible");
    settle(w);
    CHECK(17106, save_screenshot(w, m4::screenshot_variant(out_path, "-welcome")), "welcome outdated restic screenshot");

    CHECK(17107, click_ui_item(w, setup_btn, "Set Up First Backup"), "open onboarding wizard");
    QObject* wizard = nullptr;
    CHECK(17108, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (wizard = lookup<QObject>(w, "newBackupWizard")) != nullptr;
    }, 5000), "newBackupWizard opened");
    QQuickItem* next = lookup(w, "wizBackupNextButton");
    CHECK(17109, next && next->isEnabled(), "AC-M6-01-11(a): step 1 source Next enabled");
    CHECK(17110, click_ui_item(w, next, "Step 1 Next"), "advance to step 2");

    QQuickItem* wiz_banner = nullptr;
    QQuickItem* folder_card = nullptr;
    CHECK(17111, wait_until([&] {
        finish_incubation(w);
        wiz_banner = lookup(w, "wizResticBanner");
        folder_card = lookup(w, "wizBackupDestTypeCard_folder");
        return wiz_banner && wiz_banner->isVisible() && folder_card && folder_card->isVisible();
    }, 5000), "AC-M6-01-10: wizResticBanner visible on dest_type");
    const QString banner_txt = wiz_banner->property("text").toString();
    if (restic_missing) {
        CHECK(171120, banner_txt.contains(m3::loc(lang, "restic not found", "restic nicht gefunden")),
            "AC-M6-01-10(a): missing restic text");
    } else {
        CHECK(17112, banner_txt.contains(m3::loc(lang, "restic 0.16.4 found, at least 0.18.0 required",
                "restic 0.16.4 gefunden, mindestens 0.18.0 nötig")),
            "AC-M6-01-10(a): found and required version text");
    }
    CHECK(17113, banner_txt.contains(m3::loc(lang, "older versions do not report errors",
            "Ältere Versionen melden Fehler")),
        "AC-M6-01-10(b): 1-sentence explanation");
    QObject* dl_action = lookup<QObject>(w, "wizDownloadResticAction");
    CHECK(17114, dl_action && dl_action->property("enabled").toBool(), "AC-M6-01-10(c): Download restic action offered");
    settle(w);
    CHECK(17115, save_screenshot(w, m4::screenshot_variant(out_path, "-step2")), "step 2 restic banner screenshot");

    m4::scroll_into_view(folder_card);
    settle(w);
    CHECK(17116, click_ui_item(w, folder_card, "folder card"), "select folder card");
    CHECK(17117, click_ui_item(w, next, "Step 2 Next"), "advance to step 3");

    CHECK(17118, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("dest_details");
    }, 3000), "step 3 dest_details");
    QQuickItem* loc_field = lookup(w, "wizBackupDestLocationField");
    QQuickItem* test_btn = lookup(w, "wizBackupDestTestButton");
    QQuickItem* test_reason = lookup(w, "wizBackupDestTestDisabledReason");
    QQuickItem* name_field_wait = lookup(w, "wizBackupDestNameField");
    wait_until([&] { return name_field_wait && name_field_wait->hasActiveFocus(); }, 1000);
    m4::scroll_into_view(loc_field);
    settle(w);
    CHECK(17119, enter_text_field(w, loc_field, folder, "Dest Location"), "AC-M6-01-11(a): fill Dest Location");
    CHECK(17120, test_btn && !test_btn->isEnabled(), "AC-M6-01-11(b): Test Connection disabled");
    CHECK(17121, test_reason && test_reason->isVisible(), "AC-M6-01-11(b): disabled reason visible");
    CHECK(17122, !next->isEnabled(), "AC-M6-01-11(b): Next disabled without restic");

    if (test_download) {
        QObject* backend = lookup<QObject>(w, "appBackend");
        QObject* dl_action_step3 = lookup<QObject>(w, "wizDownloadResticAction");
        CHECK(17123, dl_action_step3 && QMetaObject::invokeMethod(dl_action_step3, "trigger"),
            "AC-M6-01-11(c): trigger in-place restic install via banner action");
        CHECK(17124, wait_until([&] {
            return backend && backend->property("restic_valid").toBool()
                && wizard->property("currentStage").toString() == QLatin1String("dest_details");
        }, 30000), "AC-M6-01-11(c): restic becomes valid at same step without restart");
        CHECK(17125, wait_until([&] {
            return test_btn->isEnabled() && next->isEnabled();
        }, 3000), "AC-M6-01-11(c): Test and Next enabled after download");
    }
    settle(w);
    CHECK(17126, save_screenshot(w, out_path), "restic outdated step 3 screenshot");
    return 0;
}

int s01_ux_refinements_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString folder = qEnvironmentVariable("KESTIC_SMOKE_FOLDER");
    const QString password = qEnvironmentVariable("KESTIC_SMOKE_NEW_PASSWORD");
    const bool expect_other_repo = qEnvironmentVariable("KESTIC_SMOKE_OTHER_REPO") == QLatin1String("1");
    const bool expert_mode = qEnvironmentVariable("KESTIC_SMOKE_EXPERT") == QLatin1String("1");
    CHECK(17130, !folder.isEmpty() && !password.isEmpty(), "KESTIC_SMOKE_* not set");

    QQuickItem* setup_btn = nullptr;
    CHECK(17131, wait_until([&] {
        finish_incubation(w);
        return (setup_btn = lookup(w, "setupFirstBackupButton")) && setup_btn->isVisible();
    }, 5000), "welcome setupFirstBackupButton not visible");
    CHECK(17132, click_ui_item(w, setup_btn, "Set Up First Backup"), "click setupFirstBackupButton");

    QObject* wizard = nullptr;
    CHECK(17133, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (wizard = lookup<QObject>(w, "newBackupWizard")) != nullptr;
    }, 5000), "newBackupWizard did not open");
    QQuickItem* step_label = lookup(w, "wizBackupStepLabel");
    CHECK(17134, step_label && step_label->property("text").toString().contains(m3::loc(lang, "Source", "Quelle")),
        "AC-M6-01-12(f): step 1 label names Source");

    if (expect_other_repo) {
        QQuickItem* warn = nullptr;
        CHECK(17135, wait_until([&] {
            finish_incubation(w);
            warn = lookup(w, "wizOtherRepoWarningBanner");
            return warn && warn->isVisible();
        }, 5000), "AC-M6-01-16(b): other repo warning visible");
        QObject* exclude_action = lookup<QObject>(w, "wizExcludeOtherRepoAction");
        CHECK(17136, exclude_action && QMetaObject::invokeMethod(exclude_action, "trigger"),
            "AC-M6-01-16(b): trigger one-click exclude");
        CHECK(17137, wait_until([&] { return !warn->isVisible(); }, 3000),
            "AC-M6-01-16(b): other repo warning dismissed after exclude");
    }

    QQuickItem* next = lookup(w, "wizBackupNextButton");
    CHECK(17138, next && click_ui_item(w, next, "Step 1 Next"), "advance to step 2");
    QQuickItem* folder_card = nullptr;
    CHECK(17139, wait_until([&] {
        finish_incubation(w);
        folder_card = lookup(w, "wizBackupDestTypeCard_folder");
        return folder_card && folder_card->isVisible();
    }, 5000), "folder card visible");
    CHECK(17140, step_label->property("text").toString().contains(m3::loc(lang, "Destination Type", "Ziel-Typ")),
        "AC-M6-01-12(f): step 2 label names Destination Type");
    m4::scroll_into_view(folder_card);
    settle(w);
    CHECK(17141, click_ui_item(w, folder_card, "folder card"), "select folder card");
    CHECK(17142, click_ui_item(w, next, "Step 2 Next"), "advance to step 3");

    CHECK(17143, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("dest_details");
    }, 3000), "step 3 dest_details");
    QQuickItem* mode_combo = lookup(w, "wizBackupDestSetupModeCombo");
    CHECK(17144, mode_combo && (mode_combo->isVisible() == expert_mode),
        "AC-M6-01-12(d): setupModeCombo visibility matches expert_mode");
    QQuickItem* name_field = lookup(w, "wizBackupDestNameField");
    QQuickItem* loc_field = lookup(w, "wizBackupDestLocationField");
    wait_until([&] { return name_field && name_field->hasActiveFocus(); }, 1000);
    m4::scroll_into_view(loc_field);
    settle(w);
    CHECK(17145, enter_text_field(w, loc_field, folder, "Dest Location"), "enter Dest Location");
    const QString expected_prefill = QFileInfo(folder).fileName();
    CHECK_EQ(17146, name_field->property("text").toString(), expected_prefill,
        "AC-M6-01-12(e): Name prefilled from folder basename");
    // AC-M6-01-12(a): Next runs connection test and advances on success without clicking Test Connection first.
    CHECK(17147, next->isEnabled() && click_ui_item(w, next, "Step 3 Next"), "AC-M6-01-12(a): Next runs test");
    CHECK(17148, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("dest_security");
    }, 10000), "AC-M6-01-12(a): Next advanced to step 4 after connection test");
    QObject* backend = lookup<QObject>(w, "appBackend");
    if (!expert_mode) {
        CHECK(17149, backend && backend->property("connection_test_message").toString().contains(
                m3::loc(lang, "No backup here yet – Kestic will create a new one.",
                    "Hier liegt noch kein Backup – Kestic legt ein neues an.")),
            "AC-M6-01-12(c): auto-mode sentence for empty repo");
    }

    QQuickItem* pw_warn = lookup(w, "wizBackupDestPasswordWarningLabel");
    CHECK(17150, pw_warn && pw_warn->isVisible()
        && pw_warn->property("text").toString().contains(
            m3::loc(lang, "Without this password the backups cannot be opened again – not even by Kestic.",
                "Ohne dieses Passwort lassen sich die Backups nicht mehr öffnen – auch nicht von Kestic.")),
        "AC-M6-01-13(c): password warning sentence visible");
    QQuickItem* pw_field = lookup(w, "wizBackupDestPasswordField");
    QQuickItem* pw_confirm = lookup(w, "wizBackupDestPasswordConfirmField");
    QQuickItem* stored = lookup(w, "wizBackupDestStoredCheck");
    wait_until([&] { return pw_field && pw_field->hasActiveFocus(); }, 1000);
    CHECK(17151, enter_text_field(w, pw_field, password, "Backup Password"), "enter Backup Password");
    CHECK(17152, enter_text_field(w, pw_confirm, password, "Repeat Password"), "enter Repeat Password");
    m4::scroll_into_view(stored);
    settle(w);
    CHECK(17153, click_ui_item(w, stored, "Stored Check"), "confirm kit stored");
    CHECK(17154, click_ui_item(w, next, "Step 4 Next"), "advance to step 5");

    CHECK(17155, wait_until([&] {
        finish_incubation(w);
        return wizard->property("currentStage").toString() == QLatin1String("summary");
    }, 3000), "step 5 summary");
    QQuickItem* excl_label = lookup(w, "wizSummaryExcludesLabel");
    CHECK(17156, excl_label && excl_label->isVisible()
        && excl_label->property("text").toString().contains(
            m3::loc(lang, "Downloads · Trash · Cache", "Downloads · Papierkorb · Zwischenspeicher")),
        "AC-M6-01-14(a): summary excludes line");
    QQuickItem* raw_excl = lookup(w, "wizBackupExcludesArea");
    CHECK(17157, raw_excl && (raw_excl->isVisible() == expert_mode),
        "AC-M6-01-14(c): raw excludes text visibility matches expert_mode");

    QQuickItem* change_excl = lookup(w, "wizSummaryExcludesChangeButton");
    CHECK(171581, change_excl != nullptr, "AC-M6-01-14(b): Change button present");
    m4::scroll_into_view(change_excl);
    settle(w);
    CHECK(17158, click_ui_item(w, change_excl, "Change Excludes"), "AC-M6-01-14(b): click Change");
    QObject* excl_dlg = nullptr;
    CHECK(17159, wait_until([&] {
        finish_incubation(w);
        excl_dlg = lookup<QObject>(w, "wizExcludeFoldersDialog");
        return excl_dlg && excl_dlg->property("opened").toBool();
    }, 3000), "AC-M6-01-14(b): folder list dialog opened");
    QObject* list = lookup<QObject>(w, "wizExcludeFoldersList");
    const int count_before = list ? list->property("count").toInt() : 0;
    CHECK(171591, count_before >= 2, "AC-M6-01-14(b): default excluded folders listed");
    list->setProperty("currentIndex", 1);
    QQuickItem* rm_btn = lookup(w, "wizExcludeRemoveSelectedButton");
    CHECK(171592, rm_btn && click_ui_item(w, rm_btn, "Remove excluded folder"), "AC-M6-01-14(b): remove folder");
    CHECK(171593, wait_until([&] { return list->property("count").toInt() == count_before - 1; }, 3000),
        "AC-M6-01-14(b): list updates when folder removed");
    QObject* add_folder_dlg = lookup<QObject>(w, "wizExcludeAddFolderDialog");
    CHECK(171594, add_folder_dlg != nullptr, "AC-M6-01-14(b): wizExcludeAddFolderDialog present");
    QMetaObject::invokeMethod(wizard, "addExcludedFolderUrl",
        Q_ARG(QVariant, QStringLiteral("file:///tmp/extra-dir")));
    CHECK(171595, wait_until([&] { return list->property("count").toInt() == count_before; }, 3000),
        "AC-M6-01-14(b): list updates when local folder added");
    CHECK(171596, excl_label->property("text").toString().contains(QLatin1String("extra-dir")),
        "AC-M6-01-14(b): summary label shows added folder basename");
    QMetaObject::invokeMethod(wizard, "addExcludedFolderUrl",
        Q_ARG(QVariant, QStringLiteral("smb://host/share")));
    CHECK(171597, list->property("count").toInt() == count_before,
        "AC-M6-01-14(b): non-local URL rejected");
    CHECK(17160, QMetaObject::invokeMethod(excl_dlg, "close"), "close folder list dialog");
    CHECK(171600, wait_until([&] { return !excl_dlg->property("visible").toBool(); }, 3000),
        "folder list dialog finishes closing");
    CHECK(171601, !excl_label->property("text").toString().contains(QLatin1String("Downloads")),
        "AC-M6-01-14(b): summary excludes label updated after removal");

    QQuickItem* start_now = lookup(w, "wizBackupStartNowButton");
    QQuickItem* save_later = lookup(w, "wizBackupSaveLaterButton");
    QQuickItem* show_cmd_btn = lookup(w, "wizBackupShowCommandButton");
    QQuickItem* backup_name_field = lookup(w, "wizBackupNameField");
    QQuickItem* excl_change = lookup(w, "wizSummaryExcludesChangeButton");
    QQuickItem* submitting_row = lookup(w, "wizBackupSubmittingRow");
    QQuickItem* submitting_indicator = lookup(w, "wizBackupSubmittingIndicator");
    QQuickItem* submitting_label = lookup(w, "wizBackupSubmittingLabel");
    CHECK(171602, submitting_row && !submitting_row->isVisible(),
        "NewBackupWizard summary: busy row hidden when idle");
    CHECK(171603, submitting_indicator && !submitting_indicator->property("running").toBool(),
        "NewBackupWizard summary: busy indicator not running when idle");
    CHECK(171604, show_cmd_btn && show_cmd_btn->isEnabled(),
        "NewBackupWizard summary: Show Command enabled when idle");

    // Verify busy indicator & disabled footer/inputs while submitting («Save, Back Up Later») and
    // clean hiding on error.
    wizard->setProperty("submittingStartImmediately", false);
    wizard->setProperty("submitting", true);
    m4::scroll_into_view(submitting_row);
    CHECK(171605, wait_until([&] {
        return submitting_row->isVisible()
            && submitting_indicator->isVisible()
            && submitting_indicator->property("running").toBool()
            && !show_cmd_btn->isEnabled()
            && !start_now->isEnabled()
            && save_later && !save_later->isEnabled()
            && backup_name_field && !backup_name_field->isEnabled()
            && excl_change && !excl_change->isEnabled();
    }, 3000), "NewBackupWizard summary: busy indicator visible and controls disabled while submitting");
    const QString save_later_text = m3::loc(lang,
        "Creating destination and saving backup\u2026",
        "Ziel wird angelegt und Backup wird gespeichert\u2026");
    CHECK_EQ(171606, submitting_label ? submitting_label->property("text").toString() : QString(),
        save_later_text, "NewBackupWizard summary: submitting status text for Save, Back Up Later");
    CHECK_EQ(171607, m3::accessible_name(submitting_indicator), save_later_text,
        "NewBackupWizard summary: BusyIndicator Accessible.name matches status text");
    m4::scroll_into_view(submitting_row);
    settle(w);
    CHECK(171608, save_screenshot(w, m4::screenshot_variant(out_path, "-submitting")),
        "submitting busy indicator screenshot");

    // Also verify post-kit-activation status texts («Saving backup…» / «Saving and starting backup…»).
    wizard->setProperty("kitActivationDone", true);
    CHECK_EQ(1716081, submitting_label ? submitting_label->property("text").toString() : QString(),
        m3::loc(lang, "Saving backup\u2026", "Backup wird gespeichert\u2026"),
        "NewBackupWizard summary: post-kit status text for Save, Back Up Later");
    wizard->setProperty("submittingStartImmediately", true);
    CHECK_EQ(1716082, submitting_label ? submitting_label->property("text").toString() : QString(),
        m3::loc(lang, "Saving and starting backup\u2026", "Backup wird gespeichert und gestartet\u2026"),
        "NewBackupWizard summary: post-kit status text for Back Up Now");
    wizard->setProperty("kitActivationDone", false);

    wizard->setProperty("saveErrorText", QStringLiteral("Simulated error"));
    wizard->setProperty("submitting", false);
    CHECK(171609, wait_until([&] {
        return !submitting_row->isVisible()
            && !submitting_indicator->property("running").toBool()
            && show_cmd_btn->isEnabled()
            && backup_name_field->isEnabled()
            && excl_change->isEnabled();
    }, 3000), "NewBackupWizard summary: busy indicator hides and controls re-enable on error");
    wizard->setProperty("saveErrorText", QString());

    CHECK(17161, start_now && start_now->isEnabled() && click_ui_item(w, start_now, "Back Up Now"),
        "AC-M6-01-17: click Back Up Now");
    CHECK(171611, wait_until([&] {
        return submitting_row->isVisible()
            && submitting_indicator->isVisible()
            && submitting_indicator->property("running").toBool()
            && !show_cmd_btn->isEnabled();
    }, 3000), "NewBackupWizard summary: busy indicator visible while Back Up Now submits");
    const QString start_now_text = m3::loc(lang,
        "Creating destination and starting backup\u2026",
        "Ziel wird angelegt und Backup wird gestartet\u2026");
    CHECK_EQ(171612, submitting_label ? submitting_label->property("text").toString() : QString(),
        start_now_text, "NewBackupWizard summary: submitting status text for Back Up Now");
    QQuickItem* closing_screen = nullptr;
    CHECK(17162, wait_until([&] {
        finish_incubation(w);
        closing_screen = lookup(w, "wizClosingRunningScreen");
        return closing_screen && closing_screen->isVisible();
    }, 30000), "AC-M6-01-17(a): closing screen First backup is running visible");
    CHECK(171620, !submitting_row->isVisible() && !submitting_indicator->property("running").toBool(),
        "NewBackupWizard summary: busy indicator hidden after transition to closing screen");
    QQuickItem* closing_heading = lookup(w, "wizClosingRunningHeading");
    CHECK_EQ(171621, closing_heading ? closing_heading->property("text").toString() : QString(),
        m3::loc(lang, "First Backup Is Running", "Erstes Backup läuft"),
        "AC-M6-01-17(a): closing heading text");
    QQuickItem* next_label = lookup(w, "wizClosingNextBackupLabel");
    CHECK(17163, next_label && next_label->isVisible()
        && next_label->property("text").toString().contains(m3::loc(lang, "today 12:00", "heute 12:00")),
        "AC-M6-01-17(a): relative next scheduled run shown");
    settle(w);
    CHECK(17164, save_screenshot(w, m4::screenshot_variant(out_path, "-closing")), "closing screen screenshot");
    QQuickItem* close_btn = lookup(w, "wizBackupCloseButton");
    CHECK(17165, close_btn && click_ui_item(w, close_btn, "Go to Overview"), "AC-M6-01-17(b): click Go to Overview");
    CHECK(17166, wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 5000),
        "AC-M6-01-17(b): wizard closed to overview");
    CHECK(17167, w->property("activeTab").toInt() == 0, "AC-M6-01-17(b): Overview tab active");
    settle(w);
    CHECK(17168, save_screenshot(w, out_path), "ux refinements overview screenshot");
    return 0;
}

int s01_source_other_repo_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    Q_UNUSED(lang);
    QQuickItem* setup_btn = nullptr;
    CHECK(17170, wait_until([&] {
        finish_incubation(w);
        return (setup_btn = lookup(w, "setupFirstBackupButton")) && setup_btn->isVisible();
    }, 5000), "welcome setupFirstBackupButton not visible");
    CHECK(17171, click_ui_item(w, setup_btn, "Set Up First Backup"), "open NewBackupWizard");

    QObject* wizard = nullptr;
    CHECK(17172, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (wizard = lookup<QObject>(w, "newBackupWizard")) != nullptr;
    }, 5000), "newBackupWizard opened");
    QQuickItem* warn = nullptr;
    CHECK(17173, wait_until([&] {
        finish_incubation(w);
        warn = lookup(w, "wizOtherRepoWarningBanner");
        return warn && warn->isVisible();
    }, 5000), "AC-M6-01-16(b): other repo warning visible");
    CHECK(17174, warn->property("text").toString().contains(QLatin1String("OtherRepo")),
        "AC-M6-01-16(a,b): warns only for OtherRepo, not OwnRepo");
    settle(w);
    CHECK(17175, save_screenshot(w, out_path), "source other-repo warning screenshot");
    QObject* exclude_action = lookup<QObject>(w, "wizExcludeOtherRepoAction");
    CHECK(17176, exclude_action && QMetaObject::invokeMethod(exclude_action, "trigger"),
        "AC-M6-01-16(b): trigger one-click exclude");
    CHECK(17177, wait_until([&] { return !warn->isVisible(); }, 3000),
        "AC-M6-01-16(b): other repo warning dismissed after exclude");
    return 0;
}

int s01_connect_missing_repo_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString folder = qEnvironmentVariable("KESTIC_SMOKE_FOLDER");
    const QString password = qEnvironmentVariable("KESTIC_SMOKE_NEW_PASSWORD");
    CHECK(17180, !folder.isEmpty() && !password.isEmpty(), "KESTIC_SMOKE_* not set");

    QQuickItem* connect_btn = nullptr;
    CHECK(17181, wait_until([&] {
        finish_incubation(w);
        return (connect_btn = lookup(w, "connectExistingButton")) && connect_btn->isVisible() && connect_btn->isEnabled();
    }, 5000), "connectExistingButton visible");
    CHECK(17182, click_ui_item(w, connect_btn, "Connect Existing Backup"), "open AddDestinationWizard in connect mode");

    QObject* wizard = nullptr;
    CHECK(17183, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (wizard = lookup<QObject>(w, "addDestinationWizard")) != nullptr;
    }, 5000), "addDestinationWizard opened");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    QQuickItem* folder_card = lookup(w, "wizDestTypeCard_folder");
    CHECK(17184, folder_card && next, "step 1 controls present");
    m4::scroll_into_view(folder_card);
    settle(w);
    CHECK(17185, click_ui_item(w, folder_card, "folder card"), "select folder card");
    CHECK(17186, click_ui_item(w, next, "Step 1 Next"), "advance to step 2");

    QQuickItem* name_field = nullptr;
    QQuickItem* loc_field = nullptr;
    QQuickItem* pw_field = nullptr;
    CHECK(17187, wait_until([&] {
        finish_incubation(w);
        name_field = lookup(w, "wizDestNameField");
        loc_field = lookup(w, "wizDestLocationField");
        pw_field = lookup(w, "wizDestRepoPasswordField");
        return wizard->property("step").toInt() == 2 && name_field && loc_field && pw_field && pw_field->isVisible();
    }, 3000), "step 2 details in connect mode");
    wait_until([&] { return name_field->hasActiveFocus(); }, 1000);
    m4::scroll_into_view(loc_field);
    settle(w);
    CHECK(17188, enter_text_field(w, loc_field, folder, "Dest Location"), "enter empty folder");
    m4::scroll_into_view(pw_field);
    settle(w);
    CHECK(17189, enter_text_field(w, pw_field, password, "Backup Password"), "enter password");
    CHECK(17190, next->isEnabled() && click_ui_item(w, next, "Step 2 Next"), "AC-M6-01-12(d): click Next to test");
    QQuickItem* feedback = lookup(w, "wizDestFeedbackBanner");
    CHECK(17191, wait_until([&] {
        return feedback && feedback->isVisible()
            && feedback->property("text").toString().contains(m3::loc(lang, "No backup here.", "Hier liegt kein Backup."));
    }, 10000), "AC-M6-01-12(d): feedback says No backup here.");
    CHECK(17192, wizard->property("step").toInt() == 2 && !next->isEnabled(),
        "AC-M6-01-12(d): Next stays disabled after missing-repo failure");
    settle(w);
    CHECK(17193, save_screenshot(w, out_path), "connect missing repo screenshot");
    return 0;
}

} // namespace

void run_kit_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, const QString&, const QString&)> kScenarios[] = {
        { "m6-kit-flow", kit_checks },
        { "m6-kit-failure", kit_failure_checks },
        { "m6-kit-onboarding", onboarding_checks },
        { "m6-kit-s01-onboarding", s01_onboarding_checks },
        { "m6-kit-s01-cancel", s01_cancel_checks },
        { "m6-kit-s01-restic-outdated", s01_restic_outdated_checks },
        { "m6-kit-s01-ux-refinements", s01_ux_refinements_checks },
        { "m6-kit-s01-source-other-repo", s01_source_other_repo_checks },
        { "m6-kit-s01-connect-missing", s01_connect_missing_repo_checks },
        { "m6-kit-renew-cancel", kit_renew_cancel_checks },
        { "m6-kit-renew-kept", kit_renew_kept_checks },
        { "m6-kit-connect-summary", connect_summary_checks },
        { "m6-kit-found-none", found_none_checks },
        { "m6-kit-found-backups", found_checks },
    };
    int rc = -1;
    if (auto* fn = find_scenario(kScenarios, scene)) {
        rc = fn(window, lang, out_path);
    } else if (scene.startsWith(QLatin1String("m6-kit-hint"))) {
        rc = kit_hint_checks(window, lang, out_path, scene);
    }
    exit_scenario("M6", scene, rc, 16099, *warnings);
}

} // namespace kestic::smoke
