// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S12, M6-S27 and M6-S40a offscreen smoke scenes: Settings links, notification switches,
// and the run-detail log view and clean-up result table.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include <QClipboard>
#include <QFile>
#include <QGuiApplication>
#include <QLocale>
#include <QRegularExpression>

namespace kestic::smoke {

namespace {

// The settings window, opened from the main window like the menu does, with its page laid out.
QQuickWindow* open_settings(QQuickWindow* w) {
    QMetaObject::invokeMethod(w, "openSettingsWindow");
    auto* sw = w->findChild<QQuickWindow*>(QStringLiteral("settingsWindow"));
    if (!sw || !wait_until([&] { return sw->isVisible(); }, 3000)) {
        return nullptr;
    }
    finish_incubation(sw);
    wait_until([&] {
        QQuickItem* button = lookup(sw, "autostartSettingsButton");
        return button && button->height() > 0.0;
    }, 2000);
    return sw;
}

// What the fake `kcmshell6` or `systemsettings` wrote, one line per start (empty without a file).
QString launch_log() {
    QFile file(qEnvironmentVariable("KESTIC_SMOKE_LAUNCH_LOG"));
    return file.open(QIODevice::ReadOnly) ? QString::fromUtf8(file.readAll()) : QString();
}

// The top of `item` in the scene of the settings window.
double top_of(QQuickItem* item) {
    return item->mapToScene(QPointF(0, 0)).y();
}

// AC-M6-27-1 with the fake program `KESTIC_SMOKE_EXPECT_PROGRAM` on the `PATH`: the buttons
// (a) «Autostart in System Settings…» in «Background Service» and (b) «Notifications in System
// Settings…» below the notification switches are enabled, have an accessible name and start
// that program with `kcm_autostart` and `kcm_notifications`.
int settings_links_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString program = qEnvironmentVariable("KESTIC_SMOKE_EXPECT_PROGRAM");
    CHECK2(12700, !program.isEmpty(), !qEnvironmentVariable("KESTIC_SMOKE_LAUNCH_LOG").isEmpty(), "KESTIC_SMOKE_* not set");
    QQuickWindow* sw = open_settings(w);
    CHECK(12701, sw != nullptr, "the settings window did not open");
    QQuickItem* autostart = lookup(sw, "autostartSettingsButton");
    QQuickItem* notifications = lookup(sw, "notificationSettingsButton");
    QQuickItem* status = lookup(sw, "backgroundServiceStatusLabel");
    QQuickItem* last_switch = lookup(sw, "notifMaintenanceSwitch");
    QQuickItem* restic_source = lookup(sw, "resticSourceLabel");
    CHECK2(12702, autostart != nullptr, notifications != nullptr, "a System Settings button is missing");
    CHECK3(12703, status != nullptr, last_switch != nullptr, restic_source != nullptr, "a neighbour of the buttons is missing");

    CHECK2(12704, autostart->isVisible(), autostart->isEnabled(), "(a) «Autostart in System Settings…» hidden or disabled");
    CHECK_EQ(12705, autostart->property("text").toString(),
             m3::loc(lang, "Autostart in System Settings…", "Autostart in den Systemeinstellungen…"), "(a) button text");
    CHECK_EQ(12706, m3::accessible_name(autostart),
             m3::loc(lang, "Autostart in System Settings", "Autostart in den Systemeinstellungen"), "(a) accessible name");
    CHECK2(12707, top_of(autostart) > top_of(status), top_of(autostart) < top_of(restic_source),
           "(a) the button is not in «Background Service»");

    CHECK2(12708, notifications->isVisible(), notifications->isEnabled(), "(b) «Notifications in System Settings…» hidden or disabled");
    CHECK_EQ(12709, notifications->property("text").toString(),
             m3::loc(lang, "Notifications in System Settings…", "Systemeinstellungen für Benachrichtigungen…"), "(b) button text");
    CHECK_EQ(12710, m3::accessible_name(notifications),
             m3::loc(lang, "Notifications in System Settings", "Systemeinstellungen für Benachrichtigungen"), "(b) accessible name");
    CHECK2(12711, top_of(notifications) > top_of(last_switch), top_of(notifications) < top_of(status),
           "(b) the button is not below the notification switches");

    CHECK2(12712, m3::count_visible(sw, "autostartSettingsHint") == 0, m3::count_visible(sw, "notificationSettingsHint") == 0,
           "a hint for opening System Settings by hand is shown although a program is there");

    show_on_page(sw, "settingsPage", notifications);
    CHECK_RC(shot(sw, out_path, 12713));

    CHECK(12714, launch_log().isEmpty(), "a program started before the first click");
    CHECK(12715, click_ui_item(sw, autostart, "Autostart in System Settings"), "click on (a) failed");
    const QString first = program + QStringLiteral(" kcm_autostart\n");
    CHECK(12716, wait_until([&] { return launch_log() == first; }, 5000),
          qPrintable(QStringLiteral("(a) started '%1', not '%2'").arg(launch_log(), first)));
    CHECK(12717, click_ui_item(sw, notifications, "Notifications in System Settings"), "click on (b) failed");
    const QString both = first + program + QStringLiteral(" kcm_notifications\n");
    CHECK(12718, wait_until([&] { return launch_log() == both; }, 5000),
          qPrintable(QStringLiteral("(b) started '%1', not '%2'").arg(launch_log(), both)));
    if (qEnvironmentVariableIsEmpty("KESTIC_SMOKE_THEN_REMOVE")) {
        return 0;
    }
    // AC-M6-27-2 (a), (b) for a program removed while the window is open: the next click finds
    // nothing to start, so the buttons turn off and the hints show.
    CHECK(12719, QFile::remove(qEnvironmentVariable("PATH") + QLatin1Char('/') + program), "removing the fake program failed");
    CHECK(12720, click_ui_item(sw, autostart, "Autostart in System Settings"), "click on (a) after the removal failed");
    CHECK2(12721, wait_until([&] { return !autostart->isEnabled() && !notifications->isEnabled(); }, 2000),
           m3::count_visible(sw, "autostartSettingsHint") == 1, "(a), (b) the buttons stay on after the program was removed");
    CHECK(12722, launch_log() == both, "a program started after the removal");
    return 0;
}

// AC-M6-27-2 with neither `kcmshell6` nor `systemsettings` on the `PATH`: (a) both buttons are
// disabled, and (b) a hint under each tells how to open the module in System Settings by hand.
int settings_links_missing_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    QQuickWindow* sw = open_settings(w);
    CHECK(12730, sw != nullptr, "the settings window did not open");
    QQuickItem* autostart = lookup(sw, "autostartSettingsButton");
    QQuickItem* notifications = lookup(sw, "notificationSettingsButton");
    CHECK2(12731, autostart != nullptr, notifications != nullptr, "a System Settings button is missing");
    CHECK2(12732, autostart->isVisible(), !autostart->isEnabled(), "(a) «Autostart in System Settings…» is not shown disabled");
    CHECK2(12733, notifications->isVisible(), !notifications->isEnabled(), "(a) «Notifications in System Settings…» is not shown disabled");

    QQuickItem* autostart_hint = lookup(sw, "autostartSettingsHint");
    QQuickItem* notifications_hint = lookup(sw, "notificationSettingsHint");
    CHECK2(12734, autostart_hint != nullptr, autostart_hint->isVisible(), "(b) no hint under the autostart button");
    CHECK2(12735, notifications_hint != nullptr, notifications_hint->isVisible(), "(b) no hint under the notifications button");
    CHECK_EQ(12736, autostart_hint->property("text").toString(),
             m3::loc(lang, "Kestic cannot open System Settings on this computer. Open System Settings yourself and search for ‘Autostart’.",
                 "Kestic kann die Systemeinstellungen auf diesem Computer nicht öffnen. Öffnen Sie die Systemeinstellungen selbst und suchen Sie nach „Autostart“."),
             "(b) autostart hint");
    CHECK_EQ(12737, notifications_hint->property("text").toString(),
             m3::loc(lang, "Kestic cannot open System Settings on this computer. Open System Settings yourself and search for ‘Notifications’.",
                 "Kestic kann die Systemeinstellungen auf diesem Computer nicht öffnen. Öffnen Sie die Systemeinstellungen selbst und suchen Sie nach „Benachrichtigungen“."),
             "(b) notifications hint");
    CHECK2(12738, top_of(autostart_hint) > top_of(autostart), top_of(notifications_hint) > top_of(notifications),
           "(b) a hint is not under its button");

    show_on_page(sw, "settingsPage", notifications);
    return shot(sw, out_path, 12739);
}

// The visible item below `root` with the text `text` whose middle is nearest to scene row `y`,
// or nullptr.
QQuickItem* visible_text_item_near(QQuickItem* root, const QString& text, double y) {
    QList<QQuickItem*> items;
    collect_visual_descendants(root, items);
    QQuickItem* best = nullptr;
    for (QQuickItem* it : std::as_const(items)) {
        if (!it->isVisible() || it->property("text").toString() != text) {
            continue;
        }
        if (best == nullptr || qAbs(top_of(it) + it->height() / 2 - y) < qAbs(top_of(best) + best->height() / 2 - y)) {
            best = it;
        }
    }
    return best;
}

// AC-M6-40-12: in «Configure Kestic», the section for notifications shows (a) the switches
// «Errors», «Warnings», «Overdue backups» and «Failed maintenance» under one label «Notify on:»
// and (b) in the default window size a form of two columns: the label left, the switches in one
// column right of it.
int settings_notifications_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    QQuickWindow* sw = open_settings(w);
    CHECK(12740, sw != nullptr, "the settings window did not open");
    const char* names[] = { "notifErrorSwitch", "notifWarningSwitch", "notifOverdueSwitch", "notifMaintenanceSwitch" };
    const QStringList texts = lang == QLatin1String("de")
        ? QStringList { "Fehlern", "Warnungen", "Überfälligen Backups", "Fehlgeschlagener Wartung" }
        : QStringList { "Errors", "Warnings", "Overdue backups", "Failed maintenance" };
    QList<QQuickItem*> switches;
    for (const char* name : names) {
        QQuickItem* sw_item = lookup(sw, name);
        CHECK(12741, sw_item != nullptr, name);
        switches << sw_item;
    }
    show_on_page(sw, "settingsPage", switches.last());
    CHECK(12752, wait_settled(sw, switches[0]).isEmpty(), "(a) the first switch does not settle");
    QStringList shown;
    for (QQuickItem* sw_item : std::as_const(switches)) {
        shown << sw_item->property("text").toString();
    }
    CHECK_EQ(12743, shown.join(QLatin1Char('|')), texts.join(QLatin1Char('|')), "(a) the texts of the switches");
    // The form decides between one and two columns in a rendered frame.
    const QString label_text = m3::loc(lang, "Notify on:", "Benachrichtigen bei:");
    QQuickItem* label = nullptr;
    (void)sw->grabWindow();
    wait_until([&] {
        const double y = top_of(switches[0]) + switches[0]->height() / 2;
        label = visible_text_item_near(sw->contentItem(), label_text, y);
        return label != nullptr && qAbs(top_of(label) + label->height() / 2 - y) < switches[0]->height() / 2;
    }, 2000);
    CHECK(12742, label != nullptr, "(a) no label «Notify on:»");
    CHECK(12755, wait_settled(sw, label).isEmpty(), "(a) the label does not settle");
    const double label_middle = top_of(label) + label->height() / 2;
    CHECK2(12747, label_middle > top_of(switches[0]), label_middle < top_of(switches[0]) + switches[0]->height(),
           "(a) the label is not beside the first switch");
    const double left = switches[0]->mapToScene(QPointF(0, 0)).x();
    for (QQuickItem* item : std::as_const(switches)) {
        CHECK(12748, qAbs(item->mapToScene(QPointF(0, 0)).x() - left) < 1.0, "(b) the switches do not share a column");
    }
    const double label_right = label->mapToScene(QPointF(label->width(), 0)).x();
    CHECK(12749, label_right <= left, "(b) the label is not left of the switches");
    for (int i = 1; i < switches.size(); ++i) {
        CHECK(12750, top_of(switches[i]) > top_of(switches[i - 1]), "(b) the switches are not in rows below each other");
    }
    return shot(sw, out_path, 12751);
}

// Opens the run detail page of `run_id` on tab `tab` and waits until its detail arrived.
QQuickItem* open_run_detail(QQuickWindow* w, const QString& run_id, int tab) {
    QMetaObject::invokeMethod(w, "openRunDetailById", Q_ARG(QVariant, run_id));
    QObject* backend = child_object(w, "appBackend");
    const bool loaded = wait_until([&] {
        finish_incubation(w);
        QQuickItem* page = lookup(w, "runDetailPage");
        return backend && page != nullptr && lookup(w, "runDetailTabBar") != nullptr
            && !page->property("detailLoading").toBool()
            && backend->property("selected_run_id").toString() == run_id
            && !backend->property("selected_run_title").toString().isEmpty();
    }, 10000);
    if (!loaded) {
        return nullptr;
    }
    lookup<QObject>(w, "runDetailTabBar")->setProperty("currentIndex", tab);
    finish_incubation(w);
    return lookup(w, "runDetailPage");
}

// Scrolls the run detail page to its top, where it starts.
void flick_to_top(QQuickWindow* w) {
    QObject* page = lookup<QObject>(w, "runDetailPage");
    if (auto* flick = page ? qvariant_cast<QQuickItem*>(page->property("flickable")) : nullptr) {
        flick->setProperty("contentY", 0.0);
    }
    QCoreApplication::processEvents();
}

// The delegate of row `row` of the log list, scrolled into view.
QQuickItem* log_row(QQuickItem* list, int row) {
    QMetaObject::invokeMethod(list, "positionViewAtIndex", Q_ARG(int, row), Q_ARG(int, 0));
    QCoreApplication::processEvents();
    auto* content = qvariant_cast<QQuickItem*>(list->property("contentItem"));
    const QList<QQuickItem*> items = content ? content->childItems() : QList<QQuickItem*>();
    for (QQuickItem* item : items) {
        if (item->property("index").isValid() && item->property("index").toInt() == row
            && item->property("lineText").isValid()) {
            return item;
        }
    }
    return nullptr;
}

QString child_text(QQuickItem* row, const char* name) {
    QObject* label = row ? child_object(row, name) : nullptr;
    return label ? label->property("text").toString() : QStringLiteral("<missing %1>").arg(QLatin1String(name));
}

// Whether `time` is a local time `HH:MM:SS` with `second` seconds: the seeded log has the
// time Kestic read each line, one second after the line before.
bool read_at(const QString& time, int second) {
    static const QRegularExpression shape(QStringLiteral("^\\d\\d:\\d\\d:(\\d\\d)$"));
    const QRegularExpressionMatch match = shape.match(time);
    return match.hasMatch() && match.captured(1).toInt() == second;
}

int log_texts(QAbstractItemModel* logs, const QString& lang) {
    const int rows = logs->rowCount();
    CHECK(12801, rows == 39, qPrintable(QStringLiteral("39 rows expected, got %1").arg(rows)));
    for (int r = 0; r < rows; ++r) {
        const QString text = role_value(logs, r, "lineText").toString();
        CHECK(12802, !text.contains(QLatin1String("message_type")) && !text.startsWith(QLatin1Char('{'))
                  && !text.startsWith(QLatin1Char('[')),
              qPrintable(QStringLiteral("(1a) row %1 shows JSON: %2").arg(r).arg(text)));
    }
    CHECK_EQ(12803, role_value(logs, 0, "lineText").toString(),
             m3::loc(lang, "New: /home/anna/docs/file-01.txt", "Neu: /home/anna/docs/file-01.txt"), "(1a) file row");
    CHECK_STARTS(12804, role_value(logs, 35, "lineText").toString(),
                 m3::loc(lang, "Backup finished: 30 new, 0 changed, 0 unchanged files", "Backup beendet: 30 neue, 0 geänderte, 0 unveränderte Dateien"),
                 "(1a) summary row");
    CHECK_EQ(12805, role_value(logs, 36, "lineText").toString(),
             m3::loc(lang, "Retention plan: keep 2, remove 1 snapshot", "Aufbewahrungsplan: 2 behalten, 1 Snapshot entfernen"),
             "(1a) retention row");
    CHECK_EQ(12806, role_value(logs, 33, "lineText").toString(),
             m3::loc(lang, "restic message brand_new: count: 3", "restic-Meldung brand_new: count: 3"), "(1b) unknown type");
    CHECK_EQ(12807, role_value(logs, 34, "lineText").toString(), QStringLiteral("Fatal: login failed for ***REDACTED***"),
             "(1c) redacted secret");
    int scanning = 0;
    int backing_up = 0;
    for (int r = 0; r < rows; ++r) {
        const QString text = role_value(logs, r, "lineText").toString();
        scanning += text.startsWith(m3::loc(lang, "Looking for files:", "Dateien werden gesucht:")) ? 1 : 0;
        backing_up += text.startsWith(m3::loc(lang, "Backing up:", "Sichern:")) ? 1 : 0;
    }
    CHECK2(12808, scanning == 1, backing_up == 1,
           qPrintable(QStringLiteral("(5b) %1 scanning and %2 backing-up rows, one each expected").arg(scanning).arg(backing_up)));
    const QString progress_time = role_value(logs, 32, "timeText").toString();
    CHECK(12809, read_at(progress_time, 34),
          qPrintable(QStringLiteral("(5a) time of the last progress line: %1, not HH:MM:34").arg(progress_time)));
    return 0;
}

int log_filter(QQuickWindow* w, QAbstractItemModel* logs) {
    QObject* combo = lookup<QObject>(w, "runLogFilterCombo");
    QObject* search = lookup<QObject>(w, "runLogSearchField");
    CHECK2(12810, combo != nullptr, search != nullptr, "filter or search field missing");
    // The detail pane of every smoke layout is too narrow for the search field next to the
    // filter and the buttons: it gets a row of its own, as wide as the toolbar.
    auto* search_item = qobject_cast<QQuickItem*>(search);
    auto* combo_item = qobject_cast<QQuickItem*>(combo);
    CHECK2(12845, search_item != nullptr, combo_item != nullptr, "search field or filter is no item");
    CHECK(12846, search_item->isVisible() && search_item->width() >= 200.0,
          qPrintable(QStringLiteral("(2a) the search field is %1 px wide, too narrow to use").arg(search_item->width())));
    CHECK(12847, search_item->y() + search_item->height() <= combo_item->y(),
          "(2a) the search field shares its row with the filter and the buttons");
    auto choose = [&](int index) {
        combo->setProperty("currentIndex", index);
        QMetaObject::invokeMethod(combo, "activated", Q_ARG(int, index));
        finish_incubation(w);
    };
    choose(2);
    CHECK(12811, logs->rowCount() == 2, qPrintable(QStringLiteral("(2a) «Errors» shows %1 rows, not 2").arg(logs->rowCount())));
    choose(1);
    CHECK(12812, logs->rowCount() == 4, qPrintable(QStringLiteral("(2a) «Warnings» shows %1 rows, not 4").arg(logs->rowCount())));
    search->setProperty("text", QStringLiteral("permission"));
    finish_incubation(w);
    CHECK(12813, logs->rowCount() == 1, qPrintable(QStringLiteral("(2a) search in «Warnings» shows %1 rows, not 1").arg(logs->rowCount())));
    choose(0);
    for (const char* raw_word : { "message_type", "files_new", "archival" }) {
        search->setProperty("text", QString::fromLatin1(raw_word));
        finish_incubation(w);
        CHECK(12814, logs->rowCount() == 0,
              qPrintable(QStringLiteral("(2b) «%1» of the raw JSON finds %2 rows").arg(QLatin1String(raw_word)).arg(logs->rowCount())));
    }
    search->setProperty("text", QString());
    finish_incubation(w);
    CHECK(12815, logs->rowCount() == 39, "the cleared filter shows all rows again");
    return 0;
}

int log_copy(QQuickWindow* w, const QString& lang) {
    QQuickItem* copy = find_visible_item_by_text(w->contentItem(), { m3::loc(lang, "Copy Log", "Protokoll kopieren") });
    QQuickItem* open = find_visible_item_by_text(w->contentItem(), { m3::loc(lang, "Open Log File", "Protokolldatei öffnen") });
    CHECK2(12816, copy != nullptr, open != nullptr, "«Copy Log» or «Open Log File» missing");
    CHECK(12817, open->isEnabled(), "(3b) «Open Log File» is disabled");
    QObject* backend = child_object(w, "appBackend");
    QFile raw_log(backend ? backend->property("selected_run_log_path").toString() : QString());
    CHECK(12842, raw_log.open(QIODevice::ReadOnly), "(3b) the log file of «Open Log File» cannot be read");
    const QString raw_text = QString::fromUtf8(raw_log.readAll());
    CHECK(12843, raw_text.contains(QLatin1String("\"message_type\":\"error\"")),
          "(3b) the log file does not hold restic's raw JSON lines");
    QGuiApplication::clipboard()->clear();
    CHECK(12818, click_ui_item(w, copy, "Copy Log"), "click on «Copy Log» failed");
    QString copied;
    wait_until([&] {
        copied = QGuiApplication::clipboard()->text();
        return !copied.isEmpty();
    }, 2000);
    const QStringList lines = copied.split(QLatin1Char('\n'));
    CHECK(12819, lines.size() == 39, qPrintable(QStringLiteral("(3a) %1 copied lines, not 39").arg(lines.size())));
    CHECK(12820, !copied.contains(QLatin1String("message_type")) && !copied.contains(QLatin1Char('{')), "(3a) JSON copied");
    const QString error_line = lines.value(31);
    const QString error_suffix = m3::loc(lang, "  Error  open /home/anna/docs/locked.txt: permission denied",
                                         "  Fehler  open /home/anna/docs/locked.txt: permission denied");
    CHECK(12821, error_line.endsWith(error_suffix), qPrintable(QStringLiteral("(3a) copied error line: %1").arg(error_line)));
    CHECK(12844, read_at(error_line.chopped(error_suffix.size()), 33),
          qPrintable(QStringLiteral("(3a) time of the copied error line: %1").arg(error_line)));
    CHECK(12822, copied.contains(QLatin1String("***REDACTED***")), "(3a) the redaction is copied");
    return 0;
}

int log_rows_shown(QQuickWindow* w, QQuickItem* list, const QString& lang) {
    struct Expect { int row; int second; const char* icon; const char* en; const char* de; };
    for (const Expect& e : { Expect { 31, 33, "dialog-error-symbolic", "Error", "Fehler" }, Expect { 37, 39, "dialog-warning-symbolic", "Warning", "Warnung" } }) {
        QQuickItem* row = log_row(list, e.row);
        CHECK(12823, row != nullptr, qPrintable(QStringLiteral("row %1 not shown").arg(e.row)));
        const QString word = m3::loc(lang, e.en, e.de);
        CHECK_EQ(12824, child_text(row, "runLogSeverityLabel"), word, "(5c) severity word");
        QObject* icon = child_object(row, "runLogSeverityIcon");
        CHECK2(12825, icon != nullptr, icon && icon->property("visible").toBool(), "(5c) severity icon missing");
        CHECK_EQ(12826, icon->property("source").toString(), QString::fromLatin1(e.icon), "(5c) severity icon");
        const QString time = child_text(row, "runLogTimeLabel");
        CHECK(12827, read_at(time, e.second), qPrintable(QStringLiteral("(5a) time column of row %1: %2").arg(e.row).arg(time)));
        CHECK_STARTS(12828, m3::accessible_name(row), word + QStringLiteral(": "), "(6a) accessible name");
    }
    QQuickItem* info = log_row(list, 32);
    CHECK(12829, info != nullptr, "progress row not shown");
    const QString info_time = child_text(info, "runLogTimeLabel");
    CHECK(12830, read_at(info_time, 34), qPrintable(QStringLiteral("(5a) time column: %1").arg(info_time)));
    CHECK_EQ(12831, child_text(info, "runLogSeverityLabel"), QStringLiteral("Info"), "(5a) severity column");
    QObject* info_icon = child_object(info, "runLogSeverityIcon");
    CHECK(12832, info_icon && info_icon->property("source").toString().isEmpty(), "an information row shows a severity icon");
    QQuickItem* severity = qobject_cast<QQuickItem*>(child_object(info, "runLogSeverityLabel"));
    QQuickItem* warning = log_row(list, 37);
    QQuickItem* warning_word = warning ? qobject_cast<QQuickItem*>(child_object(warning, "runLogSeverityLabel")) : nullptr;
    CHECK2(12840, severity != nullptr, warning_word != nullptr, "severity labels missing");
    CHECK(12841, !warning_word->property("truncated").toBool() && warning_word->width() >= warning_word->implicitWidth(),
          "(5c) the severity word is cut off");

    // (5d): at the end the last row lies whole inside the list, and the list inside the page.
    flick_to_top(w);
    QMetaObject::invokeMethod(list, "positionViewAtEnd");
    QCoreApplication::processEvents();
    QQuickItem* last = log_row(list, 38);
    CHECK(12833, last != nullptr, "last row not shown");
    QMetaObject::invokeMethod(list, "positionViewAtEnd");
    QCoreApplication::processEvents();
    const double list_top = list->mapToScene(QPointF(0, 0)).y();
    const double list_bottom = list->mapToScene(QPointF(0, list->height())).y();
    const double row_top = last->mapToScene(QPointF(0, 0)).y();
    const double row_bottom = last->mapToScene(QPointF(0, last->height())).y();
    CHECK(12834, row_top >= list_top - 0.5 && row_bottom <= list_bottom + 0.5,
          qPrintable(QStringLiteral("(5d) last row %1–%2 outside the list %3–%4").arg(row_top).arg(row_bottom).arg(list_top).arg(list_bottom)));
    auto* flick = qvariant_cast<QQuickItem*>(lookup<QObject>(w, "runDetailPage")->property("flickable"));
    CHECK(12839, flick != nullptr, "page flickable missing");
    const double page_bottom = flick->mapToScene(QPointF(0, flick->height())).y();
    CHECK(12835, list_bottom <= page_bottom + 0.5,
          qPrintable(QStringLiteral("(5d) the list ends at %1 below the page (%2)").arg(list_bottom).arg(page_bottom)));
    return 0;
}

// AC-M6-12-1 to -3, -5 and -6: the tab «Log» of the seeded backup run.
int log_view_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    QQuickItem* page = open_run_detail(w, qEnvironmentVariable("KESTIC_SMOKE_RUN_ID"), 1);
    CHECK(12800, page != nullptr, "the run detail page did not load");
    QAbstractItemModel* logs = model_named(w, "runLogsModel");
    CHECK(12836, logs != nullptr && wait_until([&] { return logs->rowCount() > 0; }, 5000), "no log rows");
    CHECK_RC(log_texts(logs, lang));
    CHECK_RC(log_filter(w, logs));
    CHECK_RC(log_copy(w, lang));
    QQuickItem* list = lookup(w, "runLogsListView");
    CHECK(12837, list != nullptr, "runLogsListView missing");
    CHECK_RC(log_rows_shown(w, list, lang));
    // The screenshot shows the end of the log: the error, the progress and the summary rows.
    flick_to_top(w);
    QMetaObject::invokeMethod(list, "positionViewAtEnd");
    QCoreApplication::processEvents();
    return shot(w, out_path, 12838);
}

// AC-M6-12-4: the tab «Result» of the maintenance runs with and without `prune --json`.
int clean_up_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    CHECK(12850, open_run_detail(w, qEnvironmentVariable("KESTIC_SMOKE_TEXT_CLEAN_UP_RUN_ID"), 0) != nullptr,
          "the run detail page of the text run did not load");
    QQuickItem* table = lookup(w, "runCleanUpTable");
    CHECK(12851, table != nullptr && !table->isVisible(), "(c) a table without prune --json");
    QObject* result = lookup<QObject>(w, "runResultSummaryLabel");
    CHECK(12852, result != nullptr, "runResultSummaryLabel missing");
    CHECK_EQ(12853, result->property("text").toString().split(QLatin1Char('\n')).value(1),
             m3::loc(lang, "Clean up: 1.0 MB freed", "Aufräumen: 1,0 MB freigegeben"), "(c) the text as before");

    CHECK(12854, open_run_detail(w, qEnvironmentVariable("KESTIC_SMOKE_CLEAN_UP_RUN_ID"), 0) != nullptr,
          "the run detail page of the JSON run did not load");
    table = lookup(w, "runCleanUpTable");
    CHECK(12855, table != nullptr && wait_until([&] { return table->isVisible(); }, 3000), "(a) no clean-up table");
    QStringList cells;
    const auto cell_objects = objects_named(w, "runCleanUpCell");
    for (QObject* cell : cell_objects) {
        cells << cell->property("text").toString();
    }
    const QStringList expected = lang == QLatin1String("de")
        ? QStringList { "Umgepackt", "3", "1,0 MB", "Entfernt", "2", "400 KB", "Gelöscht", "3", "887 B",
                        "Insgesamt freigegeben", "5", "401 KB", "Verbleibend", "5", "601 KB",
                        "Unbenutzt nach dem Aufräumen", "–", "0 B" }
        : QStringList { "Repacked", "3", "1.0 MB", "Removed", "2", "400 KB", "Deleted", "3", "887 B",
                        "Total freed", "5", "401 KB", "Remaining", "5", "601 KB",
                        "Unused after clean up", "–", "0 B" };
    CHECK_EQ(12856, cells.join(QLatin1Char('|')), expected.join(QLatin1Char('|')), "(a) rows and cells");
    CHECK_EQ(12857, child_text(table, "runCleanUpBlobsHeader"), QStringLiteral("Blobs"), "(a) column blobs");
    CHECK_EQ(12858, child_text(table, "runCleanUpSizeHeader"), m3::loc(lang, "Size", "Größe"), "(a) column size");
    result = lookup<QObject>(w, "runResultSummaryLabel");
    const QStringList lines = result->property("text").toString().split(QLatin1Char('\n'));
    CHECK_EQ(12859, lines.value(0), m3::loc(lang, "Documents: 2 snapshots removed", "Documents: 2 Snapshots entfernt"),
             "(b) removed snapshots");
    CHECK_EQ(12860, lines.value(2), m3::loc(lang, "Verify: no errors found", "Prüfen: keine Fehler gefunden"), "(b) check result");
    return shot(w, out_path, 12861);
}


} // namespace

// AC-M6-12-1 to -6: the scenes `m6-log-view` and `m6-log-clean-up` of the run detail page.
void run_log_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, const QString&, const QString&)> kScenarios[] = {
        { "m6-log-view", log_view_checks },
        { "m6-log-clean-up", clean_up_checks },
    };
    int rc = -1;
    if (auto* fn = find_scenario(kScenarios, scene)) {
        rc = fn(window, lang, out_path);
    }
    exit_scenario("M6", scene, rc, 12899, *warnings);
}

// AC-M6-27-1, -2 and AC-M6-40-12: Settings links and notification switches.
void run_settings_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, const QString&, const QString&)> kScenarios[] = {
        { "m6-settings-links", settings_links_checks },
        { "m6-settings-links-missing", settings_links_missing_checks },
        { "m6-settings-notifications", settings_notifications_checks },
    };
    int rc = -1;
    if (auto* fn = find_scenario(kScenarios, scene)) {
        rc = fn(window, lang, out_path);
    }
    exit_scenario("M6", scene, rc, 12799, *warnings);
}

} // namespace kestic::smoke
