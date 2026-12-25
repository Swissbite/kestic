// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M5 GUI smoke scenarios for restic installation, version selection, and source switching.

#include "src/smoke/smoke_m5_util.h"

#include <QFile>
#include <qsignalspy.h>

namespace kestic::smoke {

namespace {

using namespace m3;
using kestic::smoke::scene_y;
using m5::set_text;

// The settings window, opened and scrolled to its restic section.
QQuickWindow* open_restic_settings(QQuickWindow* w) {
    QQuickWindow* sw = open_settings(w, "changeResticSourceButton");
    if (!sw) {
        return nullptr;
    }
    wait_until([&] {
        QQuickItem* btn = lookup(sw, "changeResticSourceButton");
        if (!btn || btn->height() <= 0.0) {
            return false;
        }
        QMetaObject::invokeMethod(sw, "showResticSection");
        QCoreApplication::processEvents();
        return btn->mapToScene(QPointF(0, btn->height())).y() <= sw->height() - 16.0;
    }, 2000);
    return sw;
}

QString restic_install_state(const Ctx& c) {
    return c.backend->property("restic_install_state").toString();
}

// Screenshot of the settings window, scrolled to its restic section.
int save_settings_screenshot(QQuickWindow* sw, const QString& out_path, int code) {
    wait_until([&] {
        QMetaObject::invokeMethod(sw, "showResticSection");
        QCoreApplication::processEvents();
        QQuickItem* btn = lookup(sw, "changeResticSourceButton");
        return btn && btn->mapToScene(QPointF(0, btn->height())).y() <= sw->height() - 16.0;
    }, 1000);
    return shot(sw, out_path, code);
}

// AC-M5-06-12 (b): with restic too old and no installation started, (b1) the blocking bar
// offers «Download restic…» and (b2) the settings' restic section offers «Download restic»;
// nothing is installing. Screenshots of the window and of the settings.
int scenario_restic_download_offer(const Ctx& c) {
    QQuickWindow* w = c.window;
    CHECK(5800, wait_until([&] { return c.backend->property("blocking_kind").toString() == QLatin1String("restic_unavailable"); }, 5000),
          "precondition: restic is not usable");
    QObject* action = lookup<QObject>(w, "downloadResticAction");
    CHECK(5801, action != nullptr, "(b1) «Download restic…» missing in the blocking bar");
    CHECK(5802, action->property("visible").toBool(), "(b1) «Download restic…» hidden");
    CHECK(5803, action->property("enabled").toBool(), "(b1) «Download restic…» disabled");
    CHECK_EQ(5804, action->property("text").toString(), loc(c.lang, "Download restic…", "restic herunterladen…"), "(b1) action text");
    CHECK_RC(shot(w, c.out_path, 5805));

    QQuickWindow* sw = open_restic_settings(w);
    CHECK(5806, sw != nullptr, "settings window did not open");
    QQuickItem* download = lookup(sw, "downloadResticButton");
    CHECK(5807, download != nullptr, "(b2) «Download restic» missing");
    CHECK(5808, download->isVisible(), "(b2) «Download restic» hidden");
    CHECK(5809, download->isEnabled(), "(b2) «Download restic» disabled");
    CHECK_EQ(12128, download->property("text").toString(), loc(c.lang, "Download restic", "restic herunterladen"), "(b2) button text");
    QQuickItem* update = lookup(sw, "updateResticButton");
    CHECK(12129, update != nullptr && !update->isVisible(), "«Update Now» shown for a restic Kestic does not manage");
    CHECK_EQ(12130, restic_install_state(c), QString(), "an installation started before the click");
    CHECK(12131, count_visible(sw, "resticInstallPanel") == 0, "installation panel shown before the click");
    // The settings window has one size; only the wide run saves it.
    const QString settings_shot = qEnvironmentVariable("KESTIC_SMOKE_SETTINGS_SHOT");
    if (!settings_shot.isEmpty()) {
        CHECK_RC(save_settings_screenshot(sw, settings_shot, 5814));
    }
    return 0;
}

// AC-M5-06-4, -5, -6 (a), GUI: a click on the button `KESTIC_SMOKE_RESTIC_BUTTON` starts the
// installation, which fails; the section shows `KESTIC_SMOKE_EXPECT_ERROR`, the raw detail as
// plain text under «Details», and offers the button again.
int scenario_restic_install_error(const Ctx& c) {
    const QByteArray button_name = qgetenv("KESTIC_SMOKE_RESTIC_BUTTON");
    const QString expected = qEnvironmentVariable("KESTIC_SMOKE_EXPECT_ERROR");
    CHECK(5820, !button_name.isEmpty() && !expected.isEmpty(), "KESTIC_SMOKE_* not set");
    QQuickWindow* sw = open_restic_settings(c.window);
    CHECK(5821, sw != nullptr, "settings window did not open");
    QQuickItem* button = lookup(sw, button_name.constData());
    CHECK(5822, button != nullptr, "restic button missing");
    CHECK(5823, click_ui_item(sw, button, "restic button"), "click on the restic button failed");
    CHECK(5824, wait_until([&] { return restic_install_state(c) == QLatin1String("error"); }, 60000),
          "the installation did not end with an error");
    QQuickItem* message = lookup(sw, "resticInstallErrorMessage");
    CHECK(5825, message != nullptr && message->isVisible(), "(a) error message hidden");
    CHECK_EQ(5826, message->property("plainText").toString(), expected, "(a) error message");
    QObject* details = lookup<QObject>(sw, "resticInstallDetailsAction");
    CHECK(5827, details != nullptr && details->property("visible").toBool(), "«Details» missing");
    trigger(details);
    QQuickItem* detail = lookup(sw, "resticInstallErrorDetail");
    CHECK(5828, wait_until([&] { return detail && detail->isVisible(); }, 2000), "raw detail hidden after «Details»");
    CHECK(5829, detail->property("textFormat").toInt() == Qt::PlainText, "raw detail not shown as plain text");
    CHECK(5830, !detail->property("text").toString().isEmpty(), "raw detail empty");
    CHECK(5831, wait_until([&] { return button->isVisible() && button->isEnabled(); }, 2000), "the button is not offered again");
    return save_settings_screenshot(sw, c.out_path, 5832);
}

// A stalled download: the section shows the step «Downloading restic…», a progress bar and
// «Cancel»; after «Cancel» the daemon reports the installation cancelled, the progress is gone
// and «Download restic» is offered again.
int scenario_restic_install_cancel(const Ctx& c) {
    QQuickWindow* sw = open_restic_settings(c.window);
    CHECK(5840, sw != nullptr, "settings window did not open");
    QQuickItem* download = lookup(sw, "downloadResticButton");
    CHECK(5841, click_ui_item(sw, download, "Download restic"), "click on «Download restic» failed");
    QQuickItem* phase = lookup(sw, "resticInstallPhaseLabel");
    const QString downloading = loc(c.lang, "Downloading restic…", "restic wird heruntergeladen…");
    CHECK(5842, wait_until([&] { return phase && phase->isVisible() && phase->property("text").toString() == downloading; }, 30000),
          "the step «Downloading restic…» is not shown");
    QQuickItem* bar = lookup(sw, "resticInstallProgressBar");
    CHECK(5843, bar != nullptr && bar->isVisible(), "progress bar hidden");
    auto* bar_track = qvariant_cast<QQuickItem*>(bar->property("background"));
    CHECK(5851, bar_track != nullptr && bar_track->height() > 0 && bar_track->width() > 0, "progress bar drawn without height");
    QQuickItem* cancel = lookup(sw, "cancelResticInstallButton");
    CHECK(5844, cancel != nullptr && cancel->isVisible() && cancel->isEnabled(), "«Cancel» not offered while downloading");
    CHECK(5845, !download->isEnabled(), "«Download restic» enabled while installing");
    CHECK_RC(save_settings_screenshot(sw, c.out_path, 5846));
    CHECK(5847, click_ui_item(sw, cancel, "Cancel"), "click on «Cancel» failed");
    CHECK(5848, wait_until([&] { return restic_install_state(c) == QLatin1String("cancelled"); }, 5000),
          "the daemon did not report the installation cancelled");
    CHECK(5849, count_visible(sw, "resticInstallPanel") == 0, "installation panel still shown after the cancel");
    CHECK(5850, wait_until([&] { return download->isVisible() && download->isEnabled(); }, 2000), "«Download restic» not offered again");
    return 0;
}

// The blocking bar's «Download restic…» opens the settings at «Download restic» without
// starting anything; a click there starts the installation. The settings window is hidden at
// once and the installation still finishes: the blocking bar disappears, and the reopened
// settings show «restic <KESTIC_SMOKE_RELEASE> is installed.».
int scenario_restic_install_result(const Ctx& c) {
    QQuickWindow* w = c.window;
    const QString release = qEnvironmentVariable("KESTIC_SMOKE_RELEASE");
    CHECK(5860, !release.isEmpty(), "KESTIC_SMOKE_RELEASE not set");
    CHECK(5861, wait_until([&] { return c.backend->property("blocking_kind").toString() == QLatin1String("restic_unavailable"); }, 5000),
          "precondition: restic is not usable");
    QObject* action = lookup<QObject>(w, "downloadResticAction");
    CHECK(5862, action != nullptr && action->property("enabled").toBool(), "«Download restic…» not offered");
    trigger(action);
    auto* sw = w->findChild<QQuickWindow*>(QStringLiteral("settingsWindow"));
    CHECK(5863, sw != nullptr && wait_until([&] { return sw->isVisible(); }, 3000), "settings window did not open");
    QQuickItem* download = lookup(sw, "downloadResticButton");
    CHECK(5873, download != nullptr && wait_until([&] { return download->hasActiveFocus(); }, 2000),
          "«Download restic» has no focus");
    CHECK(5876, wait_until([&] { return download->mapToScene(QPointF(0, download->height())).y() <= sw->height(); }, 2000),
          "the settings did not scroll to «Download restic»");
    // quiet window: verify no installation starts automatically before the click
    wait_ms(300);
    CHECK_EQ(5874, restic_install_state(c), QString(), "the installation started before the click in the settings");
    CHECK(5875, click_ui_item(sw, download, "Download restic"), "click on «Download restic» failed");
    CHECK(5864, wait_until([&] { return !restic_install_state(c).isEmpty(); }, 5000), "the installation did not start");
    sw->setVisible(false);
    CHECK(5865, wait_until([&] { return restic_install_state(c) == QLatin1String("done"); }, 60000),
          "the installation did not finish while the settings were closed");
    CHECK(5866, wait_until([&] { return c.backend->property("blocking_kind").toString().isEmpty(); }, 10000),
          "the blocking bar stayed after the installation");
    QQuickWindow* reopened = open_restic_settings(w);
    CHECK(5867, reopened == sw, "settings window did not open again");
    QQuickItem* result = lookup(sw, "resticInstallResultMessage");
    CHECK(5868, result != nullptr && result->isVisible(), "result message hidden");
    CHECK_EQ(5869, result->property("plainText").toString(),
             loc(c.lang, "restic %1 is installed.", "restic %1 ist installiert.").arg(release), "result message");
    CHECK(5870, count_visible(sw, "downloadResticButton") == 0, "«Download restic» still offered");
    CHECK(5871, count_visible(sw, "updateResticButton") == 1, "«Update Now» not offered for the installed restic");
    return save_settings_screenshot(sw, c.out_path, 5872);
}


// The text of the label called `name` in the settings window `sw` ("" when it is hidden).
QString shown_text(QQuickWindow* sw, const char* name) {
    QQuickItem* item = lookup(sw, name);
    return item && item->isVisible() ? item->property("text").toString() : QString();
}

// Whether the inline message called `name` is shown.
bool message_shown(QQuickWindow* sw, const char* name) {
    QQuickItem* item = lookup(sw, name);
    return item && item->isVisible();
}

// AC-M5-07-3: «Automatic», system restic 0.16.4, no app-managed restic: the restic section
// (a) explains why 0.18.0 is needed and names 0.16.4 as too old, and (b) offers «Download
// restic»; nothing is installing.
int scenario_restic_too_old(const Ctx& c) {
    QQuickWindow* sw = open_restic_settings(c.window);
    CHECK(5900, sw != nullptr, "settings window did not open");
    CHECK(5901, wait_until([&] { return !shown_text(sw, "resticVersionLabel").isEmpty(); }, 5000), "no version row");
    // (a)
    CHECK_EQ(5902, shown_text(sw, "resticMinimumLabel"),
             loc(c.lang, "Kestic needs restic 0.18.0 or newer: older versions do not report errors and check results in a form Kestic can read.",
                 "Kestic benötigt restic 0.18.0 oder neuer: Ältere Versionen melden Fehler und Prüfergebnisse nicht in einer Form, die Kestic auswerten kann."),
             "(a) the sentence why 0.18.0 is needed");
    CHECK_EQ(5903, shown_text(sw, "resticVersionLabel"),
             loc(c.lang, "0.16.4 · too old, at least 0.18.0", "0.16.4 · zu alt, mindestens 0.18.0"), "(a) version row");
    CHECK_EQ(5904, shown_text(sw, "resticSourceLabel"), loc(c.lang, "Automatic (System)", "Automatisch (System)"), "source row");
    // (b)
    QQuickItem* download = lookup(sw, "downloadResticButton");
    CHECK(5905, download != nullptr && download->isVisible() && download->isEnabled(), "(b) «Download restic» not offered");
    CHECK_EQ(12132, restic_install_state(c), QString(), "an installation started before the click");
    CHECK(12133, !message_shown(sw, "resticSwitchMessage") && !message_shown(sw, "resticRemoveMessage"),
          "switch or removal offered without an app-managed restic");
    return save_settings_screenshot(sw, c.out_path, 5908);
}

// AC-M5-07-4: system restic 0.18.1 at KESTIC_SMOKE_SYSTEM_RESTIC and app-managed 0.19.1 under
// «Automatic»: (a) both versions in «Available:», (b) source, version and program each in a row
// of their own, (c) «recommended: 0.20.0» behind the version. AC-M5-07-5 (d): no switch hint,
// only the offer to delete. The source dialog has exactly one choice, «Automatic», and a new
// status does not reset a choice made in it.
int scenario_restic_versions(const Ctx& c) {
    const QString system = qEnvironmentVariable("KESTIC_SMOKE_SYSTEM_RESTIC");
    CHECK(12134, !system.isEmpty(), "KESTIC_SMOKE_SYSTEM_RESTIC not set");
    QQuickWindow* sw = open_restic_settings(c.window);
    CHECK(12135, sw != nullptr, "settings window did not open");
    CHECK(12136, wait_until([&] { return !shown_text(sw, "resticAvailableLabel").isEmpty(); }, 5000), "no row «Available:»");
    // (a)
    CHECK_EQ(12137, shown_text(sw, "resticAvailableLabel"),
             loc(c.lang, "System 0.18.1 · Managed by Kestic 0.19.1", "System 0.18.1 · Von Kestic verwaltet 0.19.1"), "(a) both versions");
    // (b) one row each, in this order
    CHECK_EQ(5914, shown_text(sw, "resticSourceLabel"), loc(c.lang, "Automatic (System)", "Automatisch (System)"), "(b) source row");
    CHECK_EQ(5915, shown_text(sw, "resticProgramLabel"), system, "(b) program row");
    QQuickItem* source = lookup(sw, "resticSourceLabel");
    QQuickItem* version = lookup(sw, "resticVersionLabel");
    QQuickItem* program = lookup(sw, "resticProgramLabel");
    QQuickItem* available = lookup(sw, "resticAvailableLabel");
    CHECK(5916, wait_until([&] {
        return scene_y(source) < scene_y(version) && scene_y(version) < scene_y(program)
            && scene_y(program) < scene_y(available);
    }, 2000), "(b) source, version, program and available are not rows of their own");
    CHECK(5917, program->property("textFormat").toInt() == Qt::PlainText, "program path not shown as plain text");
    // (c)
    CHECK_EQ(5918, shown_text(sw, "resticVersionLabel"),
             loc(c.lang, "0.18.1 · recommended: 0.20.0", "0.18.1 · empfohlen: 0.20.0"), "(c) version row");
    CHECK(5919, shown_text(sw, "resticMinimumLabel").isEmpty(), "the sentence why 0.18.0 is needed without a too old version");
    // AC-M5-07-5 (d)
    CHECK(5920, !message_shown(sw, "resticSwitchMessage"), "AC-M5-07-5 (d): switch hint with «Automatic»");
    CHECK(5921, message_shown(sw, "resticRemoveMessage"), "AC-M5-07-5 (d): no offer to delete the app-managed restic");
    CHECK_RC(save_settings_screenshot(sw, c.out_path, 5922));

    QQuickItem* change = lookup(sw, "changeResticSourceButton");
    CHECK(5923, click_ui_item(sw, change, "Change restic Source"), "click on «Change restic Source…» failed");
    QQuickItem* automatic = lookup(sw, "resticSourceAutomaticRadio");
    CHECK(5924, wait_until([&] { return automatic && automatic->isVisible(); }, 3000), "source dialog did not open");
    struct RadioRow { const char* obj; const char* en; const char* de; int c_vis; int c_txt; };
    const RadioRow radios[] = {
        { "resticSourceAutomaticRadio", "Automatic", "Automatisch", 5925, 5926 },
        { "resticSourceSystemRadio", "System", "System", 5934, 5935 },
        { "resticSourceAppManagedRadio", "Managed by Kestic", "Von Kestic verwaltet", 5936, 5937 },
        { "resticSourceCustomRadio", "Custom path", "Eigener Pfad", 5938, 5939 },
    };
    int checked = 0;
    for (const RadioRow& rr : radios) {
        QQuickItem* radio = lookup(sw, rr.obj);
        CHECK(rr.c_vis, radio != nullptr && radio->isVisible(), "a source is missing in the dialog");
        CHECK_EQ(rr.c_txt, radio->property("text").toString(), loc(c.lang, rr.en, rr.de), "source name");
        checked += radio->property("checked").toBool() ? 1 : 0;
    }
    CHECK(5927, checked == 1 && automatic->property("checked").toBool(), "not exactly «Automatic» checked");
    wait_until([&] { return automatic->property("opacity").toDouble() >= 0.99; }, 1000);
    QString dialog_shot = c.out_path;
    dialog_shot.replace(QStringLiteral("restic-versions"), QStringLiteral("restic-source-dialog"));
    CHECK_RC(shot(sw, dialog_shot, 5928));
    QQuickItem* custom = lookup(sw, "resticSourceCustomRadio");
    CHECK(5929, click_ui_item(sw, custom, "Custom path"), "click on «Custom path» failed");
    set_text(sw, "customResticPathField", QStringLiteral("/opt/restic/restic"));
    const QMetaObject* meta = c.backend->metaObject();
    const int avail_sig_idx = meta->indexOfSignal("availabilityChecked()");
    const int models_sig_idx = meta->indexOfSignal("modelsUpdated()");
    CHECK2(79103, avail_sig_idx >= 0, models_sig_idx >= 0,
           "availabilityChecked() or modelsUpdated() signal missing");
    QSignalSpy avail_spy(c.backend, meta->method(avail_sig_idx));
    QSignalSpy models_spy(c.backend, meta->method(models_sig_idx));
    QMetaObject::invokeMethod(c.backend, "checkAvailability", Q_ARG(bool, true));
    CHECK(79104, wait_until([&] { return avail_spy.count() >= 1; }, 10000),
          "checkAvailability(true) did not complete");
    CHECK(79109, models_spy.count() >= 1,
          "checkAvailability(true) emitted availabilityChecked() before modelsUpdated()");
    QCoreApplication::processEvents();
    CHECK(5930, custom->property("checked").toBool() && !automatic->property("checked").toBool(),
          "a new status reset the choice in the source dialog");
    CHECK_EQ(5931, lookup(sw, "customResticPathField")->property("text").toString(), QStringLiteral("/opt/restic/restic"),
             "a new status reset the entered path");
    QMetaObject::invokeMethod(sw, "handleEscape");
    CHECK(5932, wait_until([&] { return !automatic->isVisible(); }, 3000), "source dialog did not close");
    CHECK_EQ(5933, c.backend->property("restic_provider_kind").toString(), QStringLiteral("automatic"),
             "the source changed without «Apply»");
    return 0;
}

// AC-M5-07-5: «Managed by Kestic» and a system restic at KESTIC_SMOKE_SYSTEM_RESTIC that is
// recent enough now: (a) the hint «System restic is now recent enough – switch?»; (b) its action
// «Automatic» switches to the system restic; (c) then deleting the app-managed restic is offered
// and (d) no hint is shown. With KESTIC_SMOKE_EXPECT_REMOVE_FAILURE=1 the deletion fails: the
// reason is shown and the offer stays; otherwise the offer disappears.
int scenario_restic_switch(const Ctx& c) {
    const QString system = qEnvironmentVariable("KESTIC_SMOKE_SYSTEM_RESTIC");
    CHECK(5940, !system.isEmpty(), "KESTIC_SMOKE_SYSTEM_RESTIC not set");
    const bool expect_failure = qEnvironmentVariable("KESTIC_SMOKE_EXPECT_REMOVE_FAILURE") == QLatin1String("1");
    QQuickWindow* sw = open_restic_settings(c.window);
    CHECK(5941, sw != nullptr, "settings window did not open");
    // (a)
    CHECK(5942, wait_until([&] { return message_shown(sw, "resticSwitchMessage"); }, 5000), "(a) no switch hint");
    CHECK_EQ(5943, lookup(sw, "resticSwitchMessage")->property("text").toString(),
             loc(c.lang, "System restic is now recent enough – switch?", "System-restic ist jetzt aktuell genug – umstellen?"), "(a) hint");
    QObject* to_automatic = lookup<QObject>(sw, "switchResticToAutomaticAction");
    CHECK(5944, to_automatic != nullptr && to_automatic->property("enabled").toBool(), "(b) action missing");
    CHECK_EQ(5945, to_automatic->property("text").toString(), loc(c.lang, "Automatic", "Automatisch"), "(b) action text");
    CHECK_EQ(5946, shown_text(sw, "resticSourceLabel"), loc(c.lang, "Managed by Kestic", "Von Kestic verwaltet"), "source row");
    CHECK(5947, !message_shown(sw, "resticRemoveMessage"), "deletion offered while the app-managed restic is in use");
    CHECK_RC(save_settings_screenshot(sw, c.out_path, 5948));
    // (b)
    trigger(to_automatic);
    CHECK(5949, wait_until([&] { return c.backend->property("restic_provider_kind").toString() == QLatin1String("automatic"); }, 5000),
          "(b) the source did not switch to «Automatic»");
    CHECK_EQ(5950, shown_text(sw, "resticProgramLabel"), system, "(b) the system restic is not the one in use");
    CHECK_EQ(5951, shown_text(sw, "resticSourceLabel"), loc(c.lang, "Automatic (System)", "Automatisch (System)"), "(b) source row");
    QQuickItem* change = lookup(sw, "changeResticSourceButton");
    CHECK(5952, change != nullptr && change->hasActiveFocus(), "the focus is not on «Change restic Source…» after the switch");
    // (d), (c)
    CHECK(5953, wait_until([&] { return !message_shown(sw, "resticSwitchMessage"); }, 3000), "(d) hint after the switch");
    CHECK(5954, message_shown(sw, "resticRemoveMessage"), "(c) no offer to delete the app-managed restic");
    CHECK_EQ(5955, lookup(sw, "resticRemoveMessage")->property("text").toString(),
             loc(c.lang, "The restic managed by Kestic is no longer used.", "Das von Kestic verwaltete restic wird nicht mehr verwendet."),
             "(c) offer text");
    QObject* remove = lookup<QObject>(sw, "removeAppManagedResticAction");
    CHECK(5956, remove != nullptr && remove->property("enabled").toBool(), "(c) «Delete» missing");
    CHECK_EQ(5957, remove->property("text").toString(), loc(c.lang, "Delete", "Löschen"), "(c) action text");
    QString offer_shot = c.out_path;
    offer_shot.replace(QStringLiteral("restic-switch"), QStringLiteral("restic-remove-offer"));
    CHECK_RC(save_settings_screenshot(sw, offer_shot, 5958));
    trigger(remove);
    if (expect_failure) {
        CHECK(5959, wait_until([&] { return !shown_text(sw, "resticActionError").isEmpty(); }, 5000),
              "a failed deletion shows no reason");
        CHECK(5960, message_shown(sw, "resticRemoveMessage"), "the offer disappeared after a failed deletion");
        CHECK(5961, !shown_text(sw, "resticAvailableLabel").isEmpty(), "the app-managed restic is no longer listed");
        QString failed_shot = c.out_path;
        failed_shot.replace(QStringLiteral("restic-switch"), QStringLiteral("restic-remove-failed"));
        CHECK_RC(save_settings_screenshot(sw, failed_shot, 5962));
    } else {
        CHECK(5963, wait_until([&] { return !message_shown(sw, "resticRemoveMessage"); }, 5000), "(c) the offer stayed after deleting");
        CHECK(5964, shown_text(sw, "resticAvailableLabel").isEmpty(), "(c) the app-managed restic is still listed");
        CHECK(5965, shown_text(sw, "resticActionError").isEmpty(), "(c) an error after deleting");
    }
    CHECK(5966, change->hasActiveFocus(), "the focus is not on «Change restic Source…» after «Delete»");
    return 0;
}


// «Managed by Kestic» chosen in the source dialog while it is not installed: the dialog says that
// «Apply» downloads it first; «Apply» starts the installation, and once it finished the source
// is «Managed by Kestic».
int scenario_restic_source_download(const Ctx& c) {
    QQuickWindow* sw = open_restic_settings(c.window);
    CHECK(5970, sw != nullptr, "settings window did not open");
    QQuickItem* change = lookup(sw, "changeResticSourceButton");
    CHECK(5971, click_ui_item(sw, change, "Change restic Source"), "click on «Change restic Source…» failed");
    QQuickItem* app_managed = lookup(sw, "resticSourceAppManagedRadio");
    CHECK(5972, wait_until([&] { return app_managed && app_managed->isVisible(); }, 3000), "source dialog did not open");
    CHECK(5973, click_ui_item(sw, app_managed, "Managed by Kestic"), "click on «Managed by Kestic» failed");
    CHECK_EQ(5974, shown_text(sw, "resticSourceAppManagedHint"),
             loc(c.lang, "Not installed yet: Apply downloads and checks the official restic release first.",
                 "Noch nicht installiert: „Übernehmen“ lädt zuerst das offizielle restic-Release herunter und prüft es."),
             "hint for a restic that is not installed");
    wait_until([&] { return lookup(sw, "resticSourceAppManagedHint")->property("opacity").toDouble() >= 0.99; }, 1000);
    CHECK_RC(shot(sw, c.out_path, 5975));
    CHECK_EQ(5976, restic_install_state(c), QString(), "an installation started before «Apply»");
    QObject* apply = lookup<QObject>(sw, "applyResticSourceAction");
    CHECK(5977, apply != nullptr && apply->property("enabled").toBool(), "«Apply» not enabled");
    trigger(apply);
    CHECK(5978, wait_until([&] { return !restic_install_state(c).isEmpty(); }, 5000), "«Apply» did not start the installation");
    CHECK(5979, wait_until([&] { return restic_install_state(c) == QLatin1String("done"); }, 60000),
          "the installation did not finish");
    CHECK(5980, wait_until([&] { return c.backend->property("restic_provider_kind").toString() == QLatin1String("app_managed"); }, 5000),
          "the source did not switch to «Managed by Kestic» after the installation");
    CHECK_EQ(5981, shown_text(sw, "resticSourceLabel"), loc(c.lang, "Managed by Kestic", "Von Kestic verwaltet"), "source row");
    return 0;
}


// #151: starting from «System» with no app-managed restic installed, choosing «Managed by
// Kestic» starts the download and arms the pending switch; choosing «Automatic» while the
// download is still running cancels the pending switch so the source stays «Automatic» after
// the download finishes.
int scenario_restic_source_keep_automatic(const Ctx& c) {
    const QString gate_path = qEnvironmentVariable("KESTIC_SMOKE_RELEASE_GATE");
    const QString system_path = qEnvironmentVariable("KESTIC_SMOKE_SYSTEM_RESTIC");
    CHECK(73700, !gate_path.isEmpty() && !system_path.isEmpty(),
          "KESTIC_SMOKE_RELEASE_GATE or KESTIC_SMOKE_SYSTEM_RESTIC not set");
    QQuickWindow* sw = open_restic_settings(c.window);
    CHECK(73701, sw != nullptr, "settings window did not open");
    CHECK_EQ(73702, c.backend->property("restic_provider_kind").toString(), QStringLiteral("system"),
             "precondition: initial source must be System");
    CHECK(73703, !c.backend->property("restic_app_managed_installed").toBool(),
          "precondition: app-managed restic must not be installed yet");

    QQuickItem* change = lookup(sw, "changeResticSourceButton");
    QObject* source_dlg = lookup<QObject>(sw, "resticSourceDialog");
    QObject* apply = lookup<QObject>(sw, "applyResticSourceAction");
    CHECK3(73704, change != nullptr, source_dlg != nullptr, apply != nullptr,
           "restic source controls missing");

    // 1. Choose «Managed by Kestic» and Apply to start the gated download and arm PendingSwitch.
    CHECK(73705, click_ui_item(sw, change, "Change restic Source"), "click on «Change restic Source…» failed");
    QQuickItem* app_managed = lookup(sw, "resticSourceAppManagedRadio");
    CHECK(73706, wait_until([&] { return app_managed && app_managed->isVisible(); }, 3000),
          "source dialog did not open");
    CHECK(73707, click_ui_item(sw, app_managed, "Managed by Kestic"),
          "click on «Managed by Kestic» failed");
    trigger(apply);
    CHECK(73708, wait_until([&] { return restic_install_state(c) == QLatin1String("running"); }, 10000),
          "«Apply» did not start the installation");
    CHECK(73709, wait_until([&] { return !source_dlg->property("opened").toBool(); }, 5000),
          "source dialog did not close after starting download");

    // 2. While the download is still running, switch to «Automatic» in resticSourceDialog.
    CHECK(73710, click_ui_item(sw, change, "Change restic Source"),
          "second click on «Change restic Source…» failed");
    QQuickItem* automatic = lookup(sw, "resticSourceAutomaticRadio");
    CHECK(73711, wait_until([&] { return automatic && automatic->isVisible(); }, 3000),
          "source dialog did not reopen");
    CHECK(73712, click_ui_item(sw, automatic, "Automatic"), "click on «Automatic» failed");
    CHECK_EQ(73713, restic_install_state(c), QStringLiteral("running"),
             "download must still be running before Apply(automatic)");
    trigger(apply);
    CHECK(73714, wait_until([&] { return !source_dlg->property("opened").toBool(); }, 5000),
          "source dialog did not close after choosing Automatic");
    CHECK(73715, wait_until([&] {
        return c.backend->property("restic_provider_kind").toString() == QLatin1String("automatic");
    }, 5000), "source did not change to Automatic");
    CHECK_EQ(73716, restic_install_state(c), QStringLiteral("running"),
             "download must still be running when Automatic is applied");

    // 3. Release the download gate and wait for completion.
    QFile gate(gate_path);
    CHECK(73717, gate.open(QIODevice::WriteOnly | QIODevice::Truncate), "could not create release gate file");
    gate.write("go");
    gate.close();
    CHECK(73718, wait_until([&] { return restic_install_state(c) == QLatin1String("done"); }, 60000),
          "the installation did not finish after releasing the gate");
    CHECK(73719, wait_until([&] { return c.backend->property("restic_app_managed_installed").toBool(); }, 5000),
          "app-managed restic did not register as installed");

    // 4. Confirm the GUI did not auto-switch to «Managed by Kestic» after the download ended.
    const QMetaObject* meta = c.backend->metaObject();
    const int avail_sig_idx = meta->indexOfSignal("availabilityChecked()");
    const int models_sig_idx = meta->indexOfSignal("modelsUpdated()");
    CHECK2(79105, avail_sig_idx >= 0, models_sig_idx >= 0,
           "availabilityChecked() or modelsUpdated() signal missing");
    QSignalSpy avail_spy(c.backend, meta->method(avail_sig_idx));
    QSignalSpy models_spy(c.backend, meta->method(models_sig_idx));
    QMetaObject::invokeMethod(c.backend, "checkAvailability", Q_ARG(bool, true));
    CHECK(79106, wait_until([&] { return avail_spy.count() >= 1; }, 10000),
          "checkAvailability(true) did not complete after download");
    CHECK(79110, models_spy.count() >= 1,
          "checkAvailability(true) emitted availabilityChecked() before modelsUpdated() after download");
    QCoreApplication::processEvents();
    CHECK_EQ(73720, c.backend->property("restic_provider_kind").toString(), QStringLiteral("automatic"),
             "#151: source must stay Automatic after download completes");
    CHECK_EQ(73721, shown_text(sw, "resticSourceLabel"),
             loc(c.lang, "Automatic (System)", "Automatisch (System)"),
             "#151: source row must stay Automatic (System)");
    CHECK_EQ(73722, shown_text(sw, "resticProgramLabel"), system_path,
             "#151: active program must remain the system restic");
    return save_settings_screenshot(sw, c.out_path, 73723);
}

// A custom path at KESTIC_SMOKE_CUSTOM_PATH that does not exist: the section names the reason in
// the GUI language with the path as plain text, and shows the raw reason under «Details».
int scenario_restic_path_problem(const Ctx& c) {
    const QString path = qEnvironmentVariable("KESTIC_SMOKE_CUSTOM_PATH");
    CHECK(5990, !path.isEmpty(), "KESTIC_SMOKE_CUSTOM_PATH not set");
    QQuickWindow* sw = open_restic_settings(c.window);
    CHECK(5991, sw != nullptr, "settings window did not open");
    QQuickItem* message = lookup(sw, "resticProblemMessage");
    CHECK(5992, wait_until([&] { return message && message->isVisible(); }, 5000), "no reason shown");
    CHECK_EQ(5993, message->property("text").toString(),
             loc(c.lang, "Custom restic path is invalid: %1 does not exist", "Eigener restic-Pfad ist ungültig: %1 existiert nicht").arg(path),
             "translated reason");
    CHECK(5994, message->property("textFormat").toInt() == Qt::PlainText, "reason not shown as plain text");
    CHECK_EQ(5995, shown_text(sw, "resticSourceLabel"), loc(c.lang, "Custom path", "Eigener Pfad"), "source row");
    QQuickItem* details = lookup(sw, "resticProblemDetailsButton");
    CHECK(5996, details != nullptr && details->isVisible(), "«Details» missing");
    CHECK(5997, click_ui_item(sw, details, "Details"), "click on «Details» failed");
    QQuickItem* detail = lookup(sw, "resticProblemDetail");
    CHECK(5998, wait_until([&] { return detail && detail->isVisible(); }, 2000), "raw reason hidden after «Details»");
    CHECK(5999, detail->property("textFormat").toInt() == Qt::PlainText && !detail->property("text").toString().isEmpty(),
          "raw reason empty or not plain text");
    return save_settings_screenshot(sw, c.out_path, 5989);
}


} // namespace

m3::ScenarioFn find_m5_restic_install_scenario(const QString& scen) {
    static const NamedScenario<m3::ScenarioFn> kScenarios[] = {
        { "m5-restic-download-offer", scenario_restic_download_offer },
        { "m5-restic-install-error", scenario_restic_install_error },
        { "m5-restic-install-cancel", scenario_restic_install_cancel },
        { "m5-restic-install-result", scenario_restic_install_result },
        { "m5-restic-too-old", scenario_restic_too_old },
        { "m5-restic-versions", scenario_restic_versions },
        { "m5-restic-switch", scenario_restic_switch },
        { "m5-restic-source-download", scenario_restic_source_download },
        { "m5-restic-source-keep-automatic", scenario_restic_source_keep_automatic },
        { "m5-restic-path-problem", scenario_restic_path_problem },
    };
    return find_scenario(kScenarios, scen);
}

} // namespace kestic::smoke
