// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S40a smoke scenes: the forms of the edit pages share one column for their labels and fields,
// and messages stand above the form in its full width. M6-S47 and M6-S50 scenes: the options of the
// excludes, and the snapshots a run, the list and the browse page name. M6-S38 scene: the warning
// below a refused password.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m4_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"
#include <QAbstractItemModel>
#include <QClipboard>
#include <QCoreApplication>
#include <QGuiApplication>
#include <QRegularExpression>
#include <QPointF>
#include <QStringList>
#include <QList>
#include <QJSValue>
#include <QMetaObject>
#include <QQmlContext>
#include <QQmlEngine>
#include <QQmlExpression>
#include <QQuickItem>
#include <QRectF>
#include <QSignalSpy>
#include <qtestmouse.h>
#include <algorithm>
#include <cmath>
#include <utility>

namespace kestic::smoke {

namespace {

using a11y::call;
using a11y::settle;

bool is_form(const QQuickItem* item) {
    return QLatin1String(item->metaObject()->className()).contains(QLatin1String("FormLayout"));
}

bool is_message(const QQuickItem* item) {
    for (const QMetaObject* meta = item->metaObject(); meta != nullptr; meta = meta->superClass()) {
        if (QLatin1String(meta->className()).contains(QLatin1String("InlineMessage"))) {
            return true;
        }
    }
    return false;
}

bool is_field(const QQuickItem* item) {
    return item->inherits("QQuickTextField") || item->inherits("QQuickComboBox") || item->inherits("QQuickSpinBox")
        || item->inherits("QQuickCheckBox") || item->inherits("QQuickSwitch") || item->inherits("QQuickRadioButton");
}

QQuickItem* form_above(QQuickItem* item) {
    for (QQuickItem* p = item->parentItem(); p != nullptr; p = p->parentItem()) {
        if (is_form(p)) {
            return p;
        }
    }
    return nullptr;
}

// The attached `Kirigami.FormData` of `item`, or nullptr.
QObject* form_data_of(const QQuickItem* item) {
    for (QObject* child : item->children()) {
        if (QLatin1String(child->metaObject()->className()).contains(QLatin1String("FormLayoutAttached"))) {
            return child;
        }
    }
    return nullptr;
}

double left_of(const QQuickItem* item) {
    return item->mapToScene(QPointF(0, 0)).x();
}

// What the forms of `page` look like: the messages above and as wide as the first form (b),
// every field of a form inside a `FormLayout` (a), and the fields of all forms at one left edge (a, c).
// A message counts whether it is shown or not: where it sits does not depend on its state.
// `message_count` receives how many messages the page holds. Returns what is wrong, or an empty
// string. A page without a field needs no form unless `require_form`.
QString form_problems(QQuickItem* page, int& message_count, bool require_form = true) {
    QList<QQuickItem*> items;
    collect_visual_descendants(page, items);
    QList<QQuickItem*> forms;
    QList<QQuickItem*> messages;
    QList<QQuickItem*> fields;
    QList<QQuickItem*> hidden_messages;
    QList<QQuickItem*> sections;
    QList<QQuickItem*> helps;
    for (QQuickItem* it : std::as_const(items)) {
        if (is_message(it)) {
            ++message_count;
            (it->isVisible() && it->width() > 0.0 ? messages : hidden_messages) << it;
            continue;
        }
        if (!it->isVisible() || it->width() <= 0.0) {
            continue;
        }
        if (is_form(it)) {
            forms << it;
        } else if (is_field(it)) {
            fields << it;
        }
        if (QObject* data = form_data_of(it)) {
            if (data->property("isSection").toBool()) {
                sections << it;
            } else if (data->property("label").toString().isEmpty()) {
                helps << it;
            }
        }
    }
    if (forms.isEmpty()) {
        return fields.isEmpty() && !require_form ? QString() : QStringLiteral("no form");
    }
    QStringList problems;
    for (QQuickItem* section : std::as_const(sections)) {
        if (form_above(section) == nullptr) {
            problems << QStringLiteral("(a) the section title «%1» is outside a form").arg(section->objectName());
        }
    }
    for (QQuickItem* field : std::as_const(fields)) {
        if (form_above(field) == nullptr) {
            problems << QStringLiteral("(a) the field «%1» is outside a form").arg(field->objectName());
        }
    }
    for (QQuickItem* message : std::as_const(hidden_messages)) {
        if (form_above(message) != nullptr) {
            problems << QStringLiteral("(b) the message «%1» is inside a form").arg(message->objectName());
        }
    }
    const double first_top = forms.first()->mapToScene(QPointF(0, 0)).y();
    for (QQuickItem* message : std::as_const(messages)) {
        if (form_above(message) != nullptr) {
            problems << QStringLiteral("(b) the message «%1» is inside a form").arg(message->objectName());
        } else if (message->mapToScene(QPointF(0, message->height())).y() > first_top + 0.5) {
            problems << QStringLiteral("(b) the message «%1» is not above the form").arg(message->objectName());
        } else if (message->width() < forms.first()->width() - 1.0) {
            problems << QStringLiteral("(b) the message «%1» is narrower than the form").arg(message->objectName());
        }
    }
    double edge = -1.0;
    for (QQuickItem* field : std::as_const(fields)) {
        QQuickItem* form = form_above(field);
        if (form == nullptr) {
            continue;
        }
        // The item of the form that holds the field: its left edge is the column.
        QQuickItem* top = field;
        while (top->parentItem() != nullptr && form_above(top->parentItem()) == form) {
            top = top->parentItem();
        }
        if (edge < 0.0) {
            edge = left_of(top);
        } else if (qAbs(left_of(top) - edge) > 1.0) {
            problems << QStringLiteral("(a) the field «%1» starts at %2, not at %3").arg(field->objectName()).arg(left_of(top)).arg(edge);
        }
    }
    for (QQuickItem* help : std::as_const(helps)) {
        if (form_above(help) == nullptr) {
            problems << QStringLiteral("(a) the help text «%1» is outside a form").arg(help->objectName());
        } else if (edge >= 0.0 && qAbs(left_of(help) - edge) > 1.0) {
            problems << QStringLiteral("(a) the help text «%1» starts at %2, not at %3").arg(help->objectName()).arg(left_of(help)).arg(edge);
        }
    }
    return problems.join(QStringLiteral("; "));
}

// The forms of `page` that show their labels above the fields although the window is wide.
QString narrow_forms(QQuickItem* page) {
    QList<QQuickItem*> items;
    collect_visual_descendants(page, items);
    QStringList narrow;
    for (QQuickItem* it : std::as_const(items)) {
        if (is_form(it) && it->isVisible() && it->width() > 0.0 && !it->property("wideMode").toBool()) {
            narrow << QStringLiteral("«%1» is %2 px wide").arg(it->objectName()).arg(it->width());
        }
    }
    return narrow.join(QStringLiteral(", "));
}

// What is wrong with the forms of `page`; an empty string when nothing is.
QString page_problems(QQuickWindow* w, QQuickItem* page, const char* page_name, int& messages) {
    if (page == nullptr) {
        return QStringLiteral("%1 did not open").arg(QLatin1String(page_name));
    }
    (void)w->grabWindow();
    const QString problems = form_problems(page, messages);
    finish_incubation(w);
    return problems.isEmpty() ? QString() : QStringLiteral("%1: %2").arg(QLatin1String(page_name), problems);
}

QString opened_form_problems(QQuickWindow* w, const char* row, const char* page_name, int& messages) {
    return page_problems(w, open_backup_editor(w, row, page_name), page_name, messages);
}

// A page that is opened by a function of the window instead of a row.
QString function_page_problems(QQuickWindow* w, const char* function, const QString& id, const char* page_name, int& messages) {
    finish_incubation(w);
    QMetaObject::invokeMethod(w, function, Q_ARG(QVariant, id));
    QQuickItem* page = nullptr;
    wait_until([&] {
        finish_incubation(w);
        page = lookup(w, page_name);
        return page != nullptr && page->isVisible() && !pages_moving(w);
    }, 5000);
    return page_problems(w, page, page_name, messages);
}

// The form of the step `step` of the assistant `wizard` (set through `property`), or what is wrong.
QString step_problems(QQuickWindow* w, const char* wizard, const char* property, int step, int& messages) {
    QQuickItem* page = lookup(w, wizard);
    if (page == nullptr) {
        return QStringLiteral("%1 did not open").arg(QLatin1String(wizard));
    }
    page->setProperty(property, step);
    settle(w);
    const QString problems = form_problems(page, messages, false);
    return problems.isEmpty() ? QString() : QStringLiteral("%1 step %2: %3").arg(QLatin1String(wizard)).arg(step + 1).arg(problems);
}

// The steps of both assistants: the three of «New Backup» and the three of «Add Destination».
QString wizard_problems(QQuickWindow* w, int& messages) {
    QStringList problems;
    QMetaObject::invokeMethod(w, "openNewBackupWizard", Q_ARG(QVariant, false));
    settle(w);
    for (int step = 0; step < 3; ++step) {
        problems << step_problems(w, "newBackupWizard", "stepIndex", step, messages);
    }
    QMetaObject::invokeMethod(w, "closeWizardLayer");
    settle(w);
    QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QVariant()));
    settle(w);
    for (int step = 1; step <= 3; ++step) {
        problems << step_problems(w, "addDestinationWizard", "step", step, messages);
    }
    QMetaObject::invokeMethod(w, "closeWizardLayer");
    settle(w);
    problems.removeAll(QString());
    return problems.join(QStringLiteral("; "));
}

// The form of «Configure Kestic».
QString settings_problems(QQuickWindow* w, int& messages) {
    QMetaObject::invokeMethod(w, "openSettingsWindow");
    auto* sw = w->findChild<QQuickWindow*>(QStringLiteral("settingsWindow"));
    if (sw == nullptr || !wait_until([&] { return sw->isVisible(); }, 3000)) {
        return QStringLiteral("the settings window did not open");
    }
    finish_incubation(sw);
    settle(sw);
    const QString problems = form_problems(sw->contentItem(), messages);
    return problems.isEmpty() ? QString() : QStringLiteral("settings: %1").arg(problems);
}

// AC-M6-40-9: (a) ShowCommandDialog is 36..44 grid units wide in the wide window, (b) line
// breaks occur only between arguments, never inside an argument, and (c) BackupExcludesEditPage
// shows line numbers in expert mode.
int ac_m6_40_9_checks(QQuickWindow* w, const QString& backup) {
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, backup));
    CHECK(14612, wait_until([&] {
        finish_incubation(w);
        QQuickItem* detail = lookup(w, "backupDetailPage");
        return detail != nullptr && detail->isVisible() && !pages_moving(w);
    }, 5000), "backupDetailPage did not open for AC-M6-40-9");
    QObject* show_cmd = lookup<QObject>(w, "backupDetailShowCommandAction");
    CHECK(14613, show_cmd != nullptr && show_cmd->property("enabled").toBool(),
        "backupDetailShowCommandAction missing or disabled");
    trigger(show_cmd);
    QObject* cmd_dlg = lookup<QObject>(w, "showCommandDialog");
    CHECK(14614, cmd_dlg != nullptr && wait_until([&] { return is_open(cmd_dlg); }, 3000),
        "showCommandDialog did not open");
    const qreal grid_unit = QQmlExpression(qmlContext(w), w, QStringLiteral("Kirigami.Units.gridUnit")).evaluate().toReal();
    CHECK(14615, grid_unit > 0.0, "Kirigami.Units.gridUnit is not positive");
    const qreal width_gu = cmd_dlg->property("width").toReal() / grid_unit;
    CHECK(14616, width_gu >= 36.0 && width_gu <= 44.0,
        qPrintable(QStringLiteral("AC-M6-40-9 (a): ShowCommandDialog width is %1 grid units, expected 36..44").arg(width_gu)));
    QQuickItem* cmd_area = lookup(w, "showCommandTextArea");
    CHECK(14617, cmd_area != nullptr && cmd_area->isVisible(), "showCommandTextArea missing");
    const QString cmd_text = cmd_area->property("text").toString();
    CHECK(14618, !cmd_text.isEmpty(), "showCommandTextArea is empty");
    for (int i = 1; i < cmd_text.size(); ++i) {
        if (cmd_text.at(i - 1).isSpace() || cmd_text.at(i).isSpace()) {
            continue;
        }
        QRectF prev_rect;
        QRectF curr_rect;
        const bool ok_prev = QMetaObject::invokeMethod(cmd_area, "positionToRectangle", Qt::DirectConnection,
            Q_RETURN_ARG(QRectF, prev_rect), Q_ARG(int, i - 1));
        const bool ok_curr = QMetaObject::invokeMethod(cmd_area, "positionToRectangle", Qt::DirectConnection,
            Q_RETURN_ARG(QRectF, curr_rect), Q_ARG(int, i));
        if (!ok_prev || !ok_curr || std::abs(curr_rect.y() - prev_rect.y()) >= 1.0) {
            CHECK(14619, false,
                qPrintable(QStringLiteral("AC-M6-40-9 (b): line break inside argument at index %1 in: %2").arg(i).arg(cmd_text)));
        }
    }
    QMetaObject::invokeMethod(cmd_dlg, "close");
    CHECK(14620, wait_until([&] { return is_closed(cmd_dlg); }, 2000), "showCommandDialog did not close");

    QQuickItem* excl_page = open_backup_editor(w, "editExcludesRow", "backupExcludesEditPage");
    CHECK(14621, excl_page != nullptr, "backupExcludesEditPage did not open for AC-M6-40-9");
    QObject* backend = child_object(w, "appBackend");
    CHECK(14622, backend != nullptr, "appBackend missing");
    const bool prev_expert = backend->property("expert_mode").toBool();
    if (!prev_expert) {
        QMetaObject::invokeMethod(backend, "updateExpertMode", Q_ARG(bool, true));
        CHECK(14623, wait_until([&] { return backend->property("expert_mode").toBool(); }, 15000),
            "expert mode did not switch on");
    }
    QQuickItem* expert_sec = lookup(w, "excludeExpertSection");
    QQuickItem* excl_area = lookup(w, "excludesTextArea");
    CHECK2(14624, expert_sec != nullptr && expert_sec->isVisible(), excl_area != nullptr && excl_area->isVisible(),
        "excludeExpertSection or excludesTextArea not visible");
    excl_area->setProperty("text", QStringLiteral("*.tmp\ndir\n!dir/inner"));
    CHECK(14625, wait_until([&] { return excl_area->property("lineCount").toInt() >= 3; }, 2000),
        "excludesTextArea did not lay out 3 lines");
    settle(w);
    const double area_left = left_of(excl_area);
    QStringList seen_numbers;
    QList<QQuickItem*> expert_items;
    collect_visual_descendants(expert_sec, expert_items);
    for (QQuickItem* it : std::as_const(expert_items)) {
        if (!it->isVisible() || it->width() <= 0.0 || it->height() <= 0.0 || !it->inherits("QQuickText")) {
            continue;
        }
        bool inside_area = false;
        for (QQuickItem* p = it; p != nullptr && p != expert_sec; p = p->parentItem()) {
            if (p == excl_area) {
                inside_area = true;
                break;
            }
        }
        if (inside_area || left_of(it) >= area_left) {
            continue;
        }
        const QStringList lines = it->property("text").toString().split(QLatin1Char('\n'), Qt::SkipEmptyParts);
        for (const QString& ln : lines) {
            seen_numbers << ln.trimmed();
        }
    }
    for (const QLatin1String expected : { QLatin1String("1"), QLatin1String("2"), QLatin1String("3") }) {
        CHECK(14626, seen_numbers.contains(expected),
            qPrintable(QStringLiteral("AC-M6-40-9 (c): line number %1 missing beside excludesTextArea (saw: %2)")
                .arg(expected, seen_numbers.join(QLatin1Char(',')))));
    }
    if (!prev_expert) {
        QMetaObject::invokeMethod(backend, "updateExpertMode", Q_ARG(bool, false));
        wait_until([&] { return !backend->property("expert_mode").toBool(); }, 15000);
    }
    return 0;
}

// AC-M6-40-1 (a) to (c) on the pages that are forms: the edit pages of a backup (source,
// schedule, conditions), the full configuration and the destination, whose two blocks share one
// column for the labels.
int edit_pages_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 5000);
    const QString backup = backup_id_at(w, 0);
    qputenv("KESTIC_SMOKE_BACKUP_ID", backup.toUtf8());
    int messages = 0;
    const QString source = opened_form_problems(w, "editSourceRow", "backupSourceEditPage", messages);
    CHECK(14601, source.isEmpty(), qPrintable(source));
    const QString schedule = opened_form_problems(w, "editScheduleRow", "backupScheduleEditPage", messages);
    CHECK(14602, schedule.isEmpty(), qPrintable(schedule));
    const QString conditions = opened_form_problems(w, "editConditionsRow", "backupConditionsEditPage", messages);
    CHECK(14603, conditions.isEmpty(), qPrintable(conditions));
    const QString config = function_page_problems(w, "openBackupFullConfigPage", backup, "backupFullConfigPage", messages);
    CHECK(14605, config.isEmpty(), qPrintable(config));
    const QString destination
        = function_page_problems(w, "openDestinationDetailById", destination_id_at(w, 0), "destinationDetailPage", messages);
    CHECK(14606, destination.isEmpty(), qPrintable(destination));
    // (a) At the wide size both forms of the destination keep their labels left of the values.
    const QString narrow = narrow_forms(lookup(w, "destinationDetailPage"));
    CHECK(14611, w->width() >= 900, "the window is not at the wide size");
    CHECK(14610, narrow.isEmpty(), qPrintable(QStringLiteral("narrow forms: %1").arg(narrow)));
    const QString wizards = wizard_problems(w, messages);
    CHECK(14608, wizards.isEmpty(), qPrintable(wizards));
    const QString settings = settings_problems(w, messages);
    CHECK(14609, settings.isEmpty(), qPrintable(settings));
    CHECK(14607, messages > 0, "(b) no page holds a message, so its place was not checked");
    CHECK_RC(shot(w, out_path, 14604));
    if (auto* sw = w->findChild<QQuickWindow*>(QStringLiteral("settingsWindow"))) {
        sw->close();
    }
    return ac_m6_40_9_checks(w, backup);
}


bool text_has(const QQuickItem* item, const QString& en, const QString& de, const QString& lang) {
    return item != nullptr && item->property("text").toString().contains(lang == QLatin1String("de") ? de : en);
}

// AC-M6-47-1 (a), AC-M6-47-3 (a): the page of the excludes names «Only this file system» with
// its help line, and a path test lists the options it does not look at.
int one_file_system_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 5000);
    const QString backup = backup_id_at(w, 0);
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, backup));
    QMetaObject::invokeMethod(w, "openBackupExcludesPage", Q_ARG(QVariant, backup));
    wait_until([&] { return child_item(w, "oneFileSystemCheckbox") != nullptr; }, 5000);
    QQuickItem* page = child_item(w, "backupExcludesEditPage");
    QQuickItem* box = child_item(w, "oneFileSystemCheckbox");
    QQuickItem* help = child_item(w, "oneFileSystemHelp");
    CHECK(14701, box != nullptr && box->isVisible(), "(a) the checkbox is not shown");
    CHECK(14702, text_has(box, "Only this file system", "Nur dieses Dateisystem", lang), "(a) the checkbox has a wrong label");
    CHECK(14703, help != nullptr && help->isVisible(), "(a) the help line is not shown");
    CHECK(14704, text_has(help, "Other drives and mounts", "Andere Laufwerke und Einh", lang), "(a) the help line has a wrong text");
    CHECK(14705, !box->property("checked").toBool(), "(a) the checkbox starts checked");
    CHECK(14706, click_ui_item(w, box, "oneFileSystemCheckbox"), "click on " "oneFileSystemCheckbox" " failed");
    CHECK(14707, page->property("oneFileSystem").toBool() && box->property("checked").toBool(), "(a) the click did not check the box");
    // The path test names the options it does not look at.
    CHECK(14708, click_ui_item(w, child_item(w, "excludeCachesCheckbox"), "excludeCachesCheckbox"), "click on excludeCachesCheckbox failed");
    child_item(w, "testExcludePathField")->setProperty("text", QStringLiteral("some/file.txt"));
    QQuickItem* test_btn = child_item(w, "testExcludePathButton");
    CHECK(14716, test_btn != nullptr, "testExcludePathButton missing");
    show_on_page(w, "backupExcludesEditPage", test_btn);
    wait_settled(w, test_btn);
    CHECK(14709, click_ui_item(w, test_btn, "testExcludePathButton"), "click on " "testExcludePathButton" " failed");
    wait_until([&] { return child_item(w, "testPathResultBanner") != nullptr && child_item(w, "testPathResultBanner")->isVisible(); }, 10000);
    QQuickItem* banner = child_item(w, "testPathResultBanner");
    CHECK(14710, banner != nullptr && banner->isVisible(), "(a) the path test shows no result");
    CHECK(14711, text_has(banner, "Not checked by this test: cache folders (CACHEDIR.TAG), other file systems.",
                      "Dieser Test pr\u00fcft nicht: Cache-Ordner (CACHEDIR.TAG), andere Dateisysteme.", lang),
        qPrintable(QStringLiteral("the result does not name the cache folders: %1").arg(banner ? banner->property("text").toString() : QString())));
    // The notice is the last line of the page; scroll so that the screenshot shows it.
    QQuickItem* flick = banner;
    while (flick != nullptr && !flick->inherits("QQuickFlickable")) {
        flick = flick->parentItem();
    }
    CHECK(14713, flick != nullptr, "the excludes page has no flickable around the result");
    auto* content = qvariant_cast<QQuickItem*>(flick->property("contentItem"));
    const auto banner_in_view = [&] {
        return banner->mapToScene(QPointF(0, banner->height())).y() <= flick->mapToScene(QPointF(0, flick->height())).y() + 0.5;
    };
    wait_until([&] {
        const double top = banner->mapToItem(content, QPointF(0, 0)).y();
        const double max_y = std::max(0.0, flick->property("contentHeight").toDouble() - flick->height());
        flick->setProperty("contentY", std::clamp(top - 20.0, 0.0, max_y));
        QCoreApplication::processEvents();
        return banner_in_view();
    }, 2000);
    // The message fades in; the screenshot waits until it is opaque.
    auto* banner_content = banner->property("contentItem").value<QQuickItem*>();
    CHECK(14715, wait_until([&] {
        return banner->property("opacity").toReal() >= 1.0 && banner->height() >= 40.0
            && banner_content != nullptr && banner_content->opacity() >= 1.0;
    }, 3000), "(a) the result of the path test did not finish showing");
    CHECK(14714, banner_in_view(), "(a) the notice of the path test is not wholly in view");
    return shot(w, out_path, 14712);
}

// AC-M6-47-2 (a): the preview lists the mount points below the source and whether each is backed up.
int preview_mounts_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 5000);
    const QString backup = backup_id_at(w, 0);
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, backup));
    QMetaObject::invokeMethod(w, "openBackupDryRunPreviewPage", Q_ARG(QVariant, backup), Q_ARG(QVariant, QString()));
    wait_until([&] { return child_item(w, "backupPreviewPage") != nullptr; }, 5000);
    QQuickItem* page = child_item(w, "backupPreviewPage");
    CHECK(14721, page != nullptr, "the preview did not open");
    wait_until([&] { return page->property("dryRunState").toString() == QLatin1String("done"); }, 15000);
    QVariantMap result = page->property("dryRunResult").value<QJSValue>().toVariant().toMap();
    // The mounts lie below the backup's source; the daemon fills the answer from the option.
    const QString source = qEnvironmentVariable("KESTIC_SMOKE_SOURCE");
    CHECK(14728, !source.isEmpty(), "the smoke source path is missing");
    const auto inject = [&](bool backed_up) {
        QVariantList mounts;
        mounts << QVariantMap { { "mount_point", source + QStringLiteral("/usb") }, { "will_be_backed_up", backed_up } }
               << QVariantMap { { "mount_point", source + QStringLiteral("/nas") }, { "will_be_backed_up", backed_up } };
        result.insert(QStringLiteral("mounts"), mounts);
        page->setProperty("dryRunResult", result);
        wait_until([&] { return child_item(w, "dryRunMountsHeading") != nullptr && child_item(w, "dryRunMountsHeading")->isVisible(); }, 3000);
    };
    const auto state_texts = [&](int& rows) {
        QList<QQuickItem*> items;
        collect_visual_descendants(page, items);
        rows = 0;
        QStringList texts;
        for (const QQuickItem* item : std::as_const(items)) {
            if (item->objectName() == QLatin1String("dryRunMountRow")) {
                ++rows;
            } else if (item->objectName() == QLatin1String("dryRunMountState")) {
                texts << item->property("text").toString();
            }
        }
        return texts;
    };
    const bool de = lang == QLatin1String("de");
    const QString backed_up_text = de ? QStringLiteral("Wird gesichert") : QStringLiteral("Will be backed up");
    const QString skipped_text = de ? QStringLiteral("Wird nicht gesichert (nur dieses Dateisystem)") : QStringLiteral("Not backed up (only this file system)");
    int rows = 0;
    inject(true);
    QQuickItem* heading = child_item(w, "dryRunMountsHeading");
    CHECK(14722, heading != nullptr && heading->isVisible(), "(a) the mount heading is not shown");
    CHECK(14723, text_has(heading, "Mount Points Below the Source", "Einh\u00e4ngepunkte unterhalb der Quelle", lang), "(a) the heading has a wrong text");
    QStringList texts = state_texts(rows);
    CHECK(14724, rows == 2, "(a) the preview does not show one row per mount point");
    CHECK(14726, texts.contains(backed_up_text), "(b) the included mount is not named as backed up");
    inject(false);
    texts = state_texts(rows);
    CHECK(14725, texts.contains(skipped_text), "(b) the excluded mount is not named as not backed up");
    CHECK(14729, !texts.contains(backed_up_text), "(b) the excluded mount is still named as backed up");
    return shot(w, out_path, 14727);
}


// AC-M6-50-1 (a) to (c): the run detail of a backup run with retention names the created snapshot,
// the removed one and the start time of every command.
int run_detail_snapshots_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString run_id = qEnvironmentVariable("KESTIC_SMOKE_RUN_ID");
    const QString created = qEnvironmentVariable("KESTIC_SMOKE_SNAPSHOT_ID").left(8);
    const QString removed = qEnvironmentVariable("KESTIC_SMOKE_REMOVED_ID").left(8);
    CHECK(14740, !run_id.isEmpty() && created.size() == 8 && removed.size() == 8, "the smoke environment is incomplete");
    QMetaObject::invokeMethod(w, "openRunDetailById", Q_ARG(QVariant, run_id));
    QObject* backend = child_object(w, "appBackend");
    CHECK(14741, wait_until([&] {
        finish_incubation(w);
        return backend != nullptr && lookup(w, "runDetailPage") != nullptr
            && backend->property("selected_run_id").toString() == run_id
            && !backend->property("selected_run_result_summary").toString().isEmpty();
    }, 10000), "the run detail did not load");
    QObject* result = lookup<QObject>(w, "runResultSummaryLabel");
    CHECK(14742, result != nullptr, "runResultSummaryLabel missing");
    const QStringList lines = result->property("text").toString().split(QLatin1Char('\n'));
    const bool de = lang == QLatin1String("de");
    CHECK_EQ(14743, lines.value(1), (de ? QStringLiteral("Snapshot erstellt: ") : QStringLiteral("Snapshot created: ")) + created,
             "(a) the created snapshot");
    CHECK_EQ(14744, lines.value(2),
             (de ? QStringLiteral("1 Snapshot entfernt: ") : QStringLiteral("1 snapshot removed: ")) + removed,
             "(b) the removed snapshot");
    lookup<QObject>(w, "runDetailTabBar")->setProperty("currentIndex", 2);
    finish_incubation(w);
    CHECK(14745, wait_until([&] { return objects_named(w, "runCommandMeta").size() >= 3; }, 5000),
          "the commands tab lists fewer than three commands");
    static const QRegularExpression started(QStringLiteral("^\\d{1,4}[./-]\\d{1,2}[./-]\\d{2,4} \\d{2}:\\d{2} · "));
    const auto metas = objects_named(w, "runCommandMeta");
    for (QObject* meta : metas) {
        const QString text = meta->property("text").toString();
        CHECK(14746, started.match(text).hasMatch(), qPrintable(QStringLiteral("(c) no start time: %1").arg(text)));
    }
    lookup<QObject>(w, "runDetailTabBar")->setProperty("currentIndex", 0);
    finish_incubation(w);
    return shot(w, out_path, 14747);
}

// Opens the snapshot list of the first backup in the wide layout and waits for its rows.
QAbstractItemModel* open_snapshot_list(QQuickWindow* w) {
    a11y::switch_tab(w, 4);
    QAbstractItemModel* snaps = model_named(w, "restoreSnapshotsModel");
    if (snaps == nullptr || !wait_until([&] { return snaps->rowCount() > 0; }, 30000)) {
        return nullptr;
    }
    settle(w);
    return snaps;
}

// AC-M6-50-2 (a), (b): the page to browse a snapshot opens with the header of the snapshot: date, size, duration
// and host, and in expert mode its ID and tags.
int browse_header_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    Q_UNUSED(lang)
    QAbstractItemModel* snaps = open_snapshot_list(w);
    CHECK(14750, snaps != nullptr, "the snapshots were not listed");
    const QString snapshot = role_value(snaps, 0, "snapshotId").toString();
    QMetaObject::invokeMethod(w, "openSnapshotBrowser", Q_ARG(QVariant, role_value(snaps, 0, "destinationId")),
        Q_ARG(QVariant, snapshot));
    CHECK(14751, wait_until([&] { return lookup(w, "restoreBrowsePage") != nullptr; }, 5000), "the snapshot did not open");
    settle(w);
    QQuickItem* header = lookup(w, "browseSnapshotHeader");
    CHECK(14752, header != nullptr && header->isVisible(), "(a) no header");
    const QString expected = role_value(snaps, 0, "dateTime").toString() + QStringLiteral(" · ")
        + role_value(snaps, 0, "headerSummary").toString();
    CHECK_EQ(14753, header->property("text").toString(), expected, "(a) date, size, duration and host");
    static const QRegularExpression with_duration(QStringLiteral(" · \\d+( min \\d+)? (s|min) · "));
    CHECK(14758, with_duration.match(header->property("text").toString()).hasMatch(),
          qPrintable(QStringLiteral("(b) no duration between size and host: %1").arg(header->property("text").toString())));
    QQuickItem* expert = lookup(w, "browseSnapshotExpertHeader");
    if (qEnvironmentVariableIsSet("KESTIC_SMOKE_EXPERT_OFF")) {
        CHECK(14759, expert == nullptr || !expert->isVisible(), "(a) ID and tags show without expert mode");
        CHECK(14770, !header->property("text").toString().contains(snapshot), "(a) the header names the full ID");
        return shot(w, out_path, 14771);
    }
    CHECK(14754, expert != nullptr && expert->isVisible(), "(a) expert mode shows no ID and tags");
    const QString expert_text = expert->property("text").toString();
    CHECK(14755, expert_text.contains(snapshot), qPrintable(QStringLiteral("(a) the full ID: %1").arg(expert_text)));
    CHECK(14756, expert_text.contains(role_value(snaps, 0, "tags").toString()) && expert_text.contains(QStringLiteral("kestic:")),
          qPrintable(QStringLiteral("(a) the tags: %1").arg(expert_text)));
    return shot(w, out_path, 14757);
}

// AC-M6-50-3 (a): «Copy Snapshot ID» in the menu of a snapshot puts its full ID on the clipboard.
int copy_snapshot_id_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    QAbstractItemModel* snaps = open_snapshot_list(w);
    CHECK(14760, snaps != nullptr, "the snapshots were not listed");
    QQuickItem* row = tab_to(w, "restoreSnapshotListItem", 60);
    CHECK(14761, row != nullptr, "Tab does not reach the snapshot list");
    QObject* menu = lookup<QObject>(w, "snapshotContextMenu");
    CHECK(14762, menu != nullptr, "snapshotContextMenu missing");
    send_key(w, Qt::Key_Menu);
    CHECK(14763, wait_until([&] { return is_open(menu); }, 2000), "the Menu key does not open the menu");
    QQuickItem* item = lookup(w, "copySnapshotIdMenuItem");
    CHECK(14764, item != nullptr && item->isVisible(), "the menu has no «Copy Snapshot ID»");
    CHECK(14765, text_has(item, "Copy Snapshot ID", "Snapshot-ID kopieren", lang), "the entry has a wrong text");
    if (shot(w, out_path, 14766) != 0) {
        return 1;
    }
    const QString expected = menu->property("snapshotId").toString();
    CHECK(14767, expected.size() == 64, "the menu does not know the full ID");
    QGuiApplication::clipboard()->clear();
    CHECK(14768, click_ui_item(w, item, "Copy Snapshot ID"), "click on «Copy Snapshot ID» failed");
    CHECK(14769, wait_until([&] { return QGuiApplication::clipboard()->text() == expected; }, 2000),
          qPrintable(QStringLiteral("(a) the clipboard holds «%1», not the full ID").arg(QGuiApplication::clipboard()->text())));
    return 0;
}

// AC-M6-60-2 (a), (d): «Copy Shell Environment» in the menu of a destination puts on the
// clipboard a translated comment line for a new terminal session, one `unset` line (also for a
// local destination, which clears the variables of other kinds), then one `export` line per
// variable: the repository first, then the password command.
int shell_environment_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000);
    const QString did = destination_id_at(w, 0);
    CHECK(60600, !did.isEmpty(), "needs one destination");
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, did));
    CHECK(60601, wait_until([&] { return lookup(w, "destinationDetailPage") != nullptr; }, 5000), "no destination detail");
    settle(w);
    QObject* action = nullptr;
    CHECK(60602, wait_until([&] {
        finish_incubation(w);
        return (action = lookup<QObject>(w, "destCopyShellEnvironmentAction")) != nullptr;
    }, 2000), "the menu has no «Copy Shell Environment»");
    CHECK(60603, action->property("enabled").toBool(), "«Copy Shell Environment» is disabled");
    const QString label = lang == QLatin1String("de") ? QStringLiteral("Shell-Umgebung kopieren")
                                                      : QStringLiteral("Copy Shell Environment");
    CHECK_EQ(60604, action->property("text").toString(), label, "the entry has a wrong text");
    QGuiApplication::clipboard()->clear();
    QMetaObject::invokeMethod(action, "trigger");
    QString copied;
    CHECK(60605, wait_until([&] {
        copied = QGuiApplication::clipboard()->text();
        return !copied.isEmpty();
    }, 2000), "nothing on the clipboard");
    const QStringList lines = copied.split(QLatin1Char('\n'), Qt::SkipEmptyParts);
    CHECK(60610, lines.size() >= 4, qPrintable(QStringLiteral("(a) too few lines: %1").arg(copied)));
    const QString note = lang == QLatin1String("de")
                             ? QStringLiteral("# In eine eigene, neue Terminal-Sitzung einfügen.")
                             : QStringLiteral("# Paste into a new terminal session of its own.");
    CHECK_EQ(60611, lines.at(0), note, "(d) the comment line for a new terminal session first");
    CHECK(60612, lines.at(1).startsWith(QStringLiteral("unset -v RESTIC_PASSWORD ")),
          qPrintable(QStringLiteral("(a) the unset line second: %1").arg(copied)));
    CHECK(60606, lines.at(2).startsWith(QStringLiteral("export RESTIC_REPOSITORY=")),
          qPrintable(QStringLiteral("(a) the repository after the unset line: %1").arg(copied)));
    CHECK_EQ(60607, lines.at(3), QStringLiteral("export RESTIC_PASSWORD_COMMAND='kestic secret get %1'").arg(did),
             "(a) the password command");
    const QStringList exports = lines.mid(2);
    for (const QString& line : exports) {
        CHECK(60608, line.startsWith(QStringLiteral("export ")),
              qPrintable(QStringLiteral("(a) not an export line: %1").arg(line)));
    }
    return shot(w, out_path, 60609);
}

// AC-M6-51-1 (a), (b): the detail page of a destination names the repository ID, and the format
// version only when the test passes one (a reachable destination).
int destination_repository_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000);
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, destination_id_at(w, 0)));
    CHECK(14780, wait_until([&] { return lookup(w, "destinationDetailPage") != nullptr; }, 5000), "no destination detail");
    settle(w);
    QQuickItem* line = lookup(w, "destRepositoryLabel");
    CHECK(14781, line != nullptr && line->isVisible(), "(a) no repository line");
    const QString text = line->property("text").toString();
    const QString id = qEnvironmentVariable("KESTIC_SMOKE_REPOSITORY_ID");
    CHECK(14782, id.size() == 64 && text.contains(id), qPrintable(QStringLiteral("(a) the repository ID: %1").arg(text)));
    CHECK(14783, text.startsWith(QStringLiteral("Repository ")), qPrintable(QStringLiteral("(a) the line starts with «Repository»: %1").arg(text)));
    const QString version = qEnvironmentVariable("KESTIC_SMOKE_REPOSITORY_VERSION");
    const QString marker = lang == QLatin1String("de") ? QStringLiteral("Format-Version") : QStringLiteral("Format version");
    if (version.isEmpty()) {
        CHECK(14784, !text.contains(marker), qPrintable(QStringLiteral("(b) a version while unreachable: %1").arg(text)));
    } else {
        CHECK(14785, text.endsWith(QStringLiteral("%1 %2").arg(marker, version)),
              qPrintable(QStringLiteral("(b) the format version: %1").arg(text)));
    }
    return shot(w, out_path, 14786);
}


// AC-M6-05-3, AC-M6-05-4, AC-M6-05-10 on «Take Backups Over» of the first destination: the
// backup `KESTIC_SMOKE_ADOPT_RECENT` (3 days old, from computer «alt») names host and time and
// warns; `KESTIC_SMOKE_ADOPT_OLD` (8 days old) does not. «Take Over Selected» asks with the number
// of snapshots of both (`KESTIC_SMOKE_ADOPT_SNAPSHOTS`); Escape and Cancel close it and take
// nothing over (the Rust test checks the daemon state afterwards). A backup of this computer
// (`KESTIC_SMOKE_ADOPT_OWN`, 3 days old) does not warn; one whose description cannot be read
// (`KESTIC_SMOKE_ADOPT_UNREADABLE`) cannot be ticked; the orphaned backup has its line.
int adopt_page_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const bool de = lang == QLatin1String("de");
    const QString recent = qEnvironmentVariable("KESTIC_SMOKE_ADOPT_RECENT");
    const QString old = qEnvironmentVariable("KESTIC_SMOKE_ADOPT_OLD");
    const int snapshots = qEnvironmentVariableIntValue("KESTIC_SMOKE_ADOPT_SNAPSHOTS");
    const QString own = qEnvironmentVariable("KESTIC_SMOKE_ADOPT_OWN");
    const QString unreadable = qEnvironmentVariable("KESTIC_SMOKE_ADOPT_UNREADABLE");
    wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000);
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, destination_id_at(w, 0)));
    CHECK(16400, wait_until([&] { return lookup(w, "destinationDetailPage") != nullptr; }, 5000), "no destination detail");
    settle(w);
    QQuickItem* adopt_row = lookup(w, "adoptBackupsRow");
    m4::scroll_into_view(adopt_row);
    settle(w);
    CHECK(16401, click_ui_item(w, adopt_row, "Take backups over"), "the row «Take backups over» takes no click");
    CHECK(16402, wait_until([&] { return lookup(w, "adoptBackupsPage") != nullptr; }, 5000), "no page «Take Backups Over»");
    const QByteArray recent_latest = QStringLiteral("adoptLatest_%1").arg(recent).toUtf8();
    const QByteArray old_latest = QStringLiteral("adoptLatest_%1").arg(old).toUtf8();
    CHECK(16403, wait_until([&] { return lookup(w, recent_latest.constData()) && lookup(w, old_latest.constData()); }, 20000),
        "the two backups of computer «alt» are not listed");
    settle(w);

    const QString recent_text = lookup(w, recent_latest.constData())->property("text").toString();
    const QString recent_expected = de ? QStringLiteral("Letzter Snapshot vor 3 Tagen von Rechner «alt»")
                                       : QStringLiteral("Last snapshot 3 days ago from computer ‘alt’");
    CHECK_EQ(16404, recent_text, recent_expected, "AC-M6-05-3 (a) host and time of the young backup");
    QQuickItem* recent_warning = lookup(w, QStringLiteral("adoptWarning_%1").arg(recent).toUtf8().constData());
    CHECK(16405, recent_warning && recent_warning->isVisible(), "AC-M6-05-3 (b) no warning on the young backup");
    const QString warning_phrase = de ? QStringLiteral("Übernehmen heisst: Der andere Rechner soll dieses Backup nicht mehr ausführen")
                                      : QStringLiteral("Taking it over means: the other computer should no longer run this backup");
    CHECK(16406, recent_warning->property("text").toString().contains(warning_phrase),
        qPrintable(QStringLiteral("AC-M6-05-3 (b) the warning: %1").arg(recent_warning->property("text").toString())));

    const QString old_text = lookup(w, old_latest.constData())->property("text").toString();
    const QString old_expected = de ? QStringLiteral("Letzter Snapshot vor 8 Tagen von Rechner «alt»")
                                    : QStringLiteral("Last snapshot 8 days ago from computer ‘alt’");
    CHECK_EQ(16407, old_text, old_expected, "AC-M6-05-4 the old backup names its time");
    QQuickItem* old_warning = lookup(w, QStringLiteral("adoptWarning_%1").arg(old).toUtf8().constData());
    CHECK(16408, old_warning && !old_warning->isVisible(), "AC-M6-05-4 a warning on the 8 days old backup");

    QQuickItem* own_latest = lookup(w, QStringLiteral("adoptLatest_%1").arg(own).toUtf8().constData());
    QQuickItem* own_warning = lookup(w, QStringLiteral("adoptWarning_%1").arg(own).toUtf8().constData());
    CHECK2(16420, own_latest && own_latest->property("text").toString().contains(de ? QStringLiteral("vor 3 Tagen") : QStringLiteral("3 days ago")),
        own_warning && !own_warning->isVisible(), "AC-M6-05-4 a 3 days old backup of this computer warns");
    QQuickItem* unreadable_check = lookup(w, QStringLiteral("adoptCheck_%1").arg(unreadable).toUtf8().constData());
    CHECK(16421, unreadable_check && !unreadable_check->property("enabled").toBool(),
        "AC-M6-05-10 (a) a backup whose description cannot be read can be ticked");
    QQuickItem* unreadable_line = lookup(w, QStringLiteral("adoptUnreadable_%1").arg(unreadable).toUtf8().constData());
    CHECK_EQ(16423, unreadable_line ? unreadable_line->property("text").toString() : QString(),
        de ? QStringLiteral("Die Beschreibung lässt sich nicht lesen.") : QStringLiteral("The description cannot be read."),
        "the unreadable backup shows the raw reason instead of one translated sentence");
    QQuickItem* orphaned = lookup(w, "adoptOrphanedLine");
    CHECK(16422, orphaned && orphaned->isVisible() && orphaned->property("text").toString().startsWith(de ? QStringLiteral("Verwaist: 1 Backup") : QStringLiteral("Orphaned: 1 backup")),
        "no line for the orphaned backup");

    QObject* action = lookup<QObject>(w, "adoptSelectedAction");
    CHECK(16409, action && !action->property("enabled").toBool(), "«Take Over Selected» enabled with nothing selected");
    for (const QString& id : { recent, old }) {
        QQuickItem* check = lookup(w, QStringLiteral("adoptCheck_%1").arg(id).toUtf8().constData());
        m4::scroll_into_view(check);
        settle(w);
        CHECK(16410, click_ui_item(w, check, "backup checkbox"), "a backup checkbox takes no click");
    }
    CHECK(16411, wait_until([&] { return action->property("enabled").toBool(); }, 2000), "«Take Over Selected» stays disabled");
    m4::scroll_into_view(lookup(w, recent_latest.constData()));
    settle(w);
    CHECK_RC(shot(w, out_path, 16412));

    QObject* dialog = lookup<QObject>(w, "confirmAdoptDialog");
    trigger(action);
    CHECK(16413, wait_until([&] { return is_open(dialog); }, 2000), "AC-M6-05-10 no confirmation");
    settle(w);
    const QString count_text = de ? QStringLiteral("%1 Snapshots erhalten neue IDs.").arg(snapshots)
                                  : QStringLiteral("%1 snapshots get new IDs.").arg(snapshots);
    CHECK_EQ(16414, dialog->property("subtitle").toString(), count_text, "AC-M6-05-10 (a) the number of snapshots");
    CHECK_RC(shot(w, QString(out_path).replace(QStringLiteral(".png"), QStringLiteral("-confirm.png")), 16415));

    send_key(w, Qt::Key_Escape);
    CHECK(16416, wait_until([&] { return is_closed(dialog); }, 2000), "AC-M6-05-10 (b) Escape leaves the confirmation open");
    trigger(action);
    CHECK(16417, wait_until([&] { return is_open(dialog); }, 2000), "the confirmation does not open again");
    QMetaObject::invokeMethod(dialog, "reject");
    CHECK(16418, wait_until([&] { return is_closed(dialog); }, 2000), "AC-M6-05-10 (b) Cancel leaves the confirmation open");
    settle(w);
    QQuickItem* waiting_ind = lookup(w, "adoptWaitingIndicator");
    CHECK(16419, lookup(w, "adoptBackupsPage") && m3::count_visible(w, "adoptWaitingMessage") == 0
        && waiting_ind && !waiting_ind->isVisible() && !waiting_ind->property("running").toBool(),
        "AC-M6-05-10 (b) the page waits for a run after Cancel");
    return 0;
}

// Issue #479: while AdoptBackupsPage waits on an adoption run, `adoptWaitingMessage` shows a
// running `BusyIndicator` (`smallMedium`, `Accessible.name` = status text) alongside the status
// label, disables selection controls, keeps Tab/Escape clean, and disappears once adoption ends.
int adopt_waiting_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString first_id = qEnvironmentVariable("KESTIC_SMOKE_ADOPT_FIRST");
    const QString old_id = qEnvironmentVariable("KESTIC_SMOKE_ADOPT_OLD");
    const QString recent_id = qEnvironmentVariable("KESTIC_SMOKE_ADOPT_RECENT");
    const QString hold_file = qEnvironmentVariable("KESTIC_SMOKE_HOLD_FILE");
    CHECK(16430, !dest_id.isEmpty() && !first_id.isEmpty() && !old_id.isEmpty()
        && !recent_id.isEmpty() && !hold_file.isEmpty(),
        "adopt-waiting env vars missing");
    QAbstractItemModel* backups_model = model_named(w, "backupsModel");
    CHECK(16431, backups_model != nullptr && wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000),
        "models did not load");
    const int initial_backups = backups_model->rowCount();

    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    CHECK(16432, wait_until([&] { return lookup(w, "destinationDetailPage") != nullptr; }, 5000),
        "no destination detail");
    settle(w);
    QQuickItem* adopt_row = lookup(w, "adoptBackupsRow");
    m4::scroll_into_view(adopt_row);
    settle(w);
    CHECK(16433, click_ui_item(w, adopt_row, "Take backups over"), "Take backups over row takes no click");
    QQuickItem* adopt_page = nullptr;
    CHECK(16434, wait_until([&] { return (adopt_page = lookup(w, "adoptBackupsPage")) != nullptr; }, 5000),
        "no AdoptBackupsPage");
    const QByteArray old_check_name = QStringLiteral("adoptCheck_%1").arg(old_id).toUtf8();
    const QByteArray recent_check_name = QStringLiteral("adoptCheck_%1").arg(recent_id).toUtf8();
    const QByteArray old_row_name = QStringLiteral("adoptRow_%1").arg(old_id).toUtf8();
    const QByteArray recent_row_name = QStringLiteral("adoptRow_%1").arg(recent_id).toUtf8();
    CHECK(16435, wait_until([&] {
        return lookup(w, old_row_name.constData()) && lookup(w, recent_row_name.constData());
    }, 20000), "adoptable backups did not load");
    settle(w);

    QQuickItem* waiting_row = lookup(w, "adoptWaitingMessage");
    QQuickItem* waiting_ind = lookup(w, "adoptWaitingIndicator");
    QQuickItem* waiting_lbl = lookup(w, "adoptWaitingLabel");
    QQuickItem* adopt_list = lookup(w, "adoptBackupsList");
    CHECK(16436, waiting_row && !waiting_row->isVisible()
        && waiting_ind && !waiting_ind->isVisible() && !waiting_ind->property("running").toBool()
        && adopt_list && adopt_list->isEnabled(),
        "AdoptBackupsPage: waiting indicator hidden/stopped and list enabled when idle");

    // Scroll down to the bottom row and click the row itself so `old_row` holds focus, then
    // trigger the action without moving focus (matching Alt+T mnemonic activation) so
    // `DialogFocus::leave` is tested against scrolling `adoptWaitingMessage` back out of view.
    QQuickItem* old_row = lookup(w, old_row_name.constData());
    m4::scroll_into_view(old_row);
    settle(w);
    auto* flick = adopt_page->property("flickable").value<QQuickItem*>();
    CHECK(16437, flick && flick->property("contentY").toReal() > 0.0
        && click_ui_item(w, old_row, "bottom backup row"),
        "list did not scroll to bottom row or bottom row takes no click");
    QObject* action = lookup<QObject>(w, "adoptSelectedAction");
    CHECK(16438, action && wait_until([&] { return action->property("enabled").toBool(); }, 2000),
        "Take Over Selected stays disabled");
    trigger(action);
    QObject* dialog = lookup<QObject>(w, "confirmAdoptDialog");
    CHECK(16440, dialog && wait_until([&] { return is_open(dialog); }, 2000), "confirmation dialog did not open");
    settle(w);

    HoldGate hold(hold_file);
    QQuickItem* confirm_btn = action_button(w, QStringLiteral("confirmAdoptAction"));
    CHECK(16441, confirm_btn && click_ui_item(w, confirm_btn, "Take Over"), "Take Over button takes no click");
    CHECK(16442, wait_until([&] {
        QQuickItem* oc = lookup(w, old_check_name.constData());
        QQuickItem* rc = lookup(w, recent_check_name.constData());
        return is_closed(dialog) && waiting_row->isVisible() && waiting_ind->isVisible()
            && waiting_ind->property("running").toBool()
            && waiting_ind->width() > 0.0 && waiting_ind->height() > 0.0
            && !action->property("enabled").toBool() && !adopt_list->isEnabled()
            && oc && !oc->isEnabled() && rc && !rc->isEnabled()
            && m3::count_visible(w, "adoptEmptyMessage") == 0;
    }, 5000), "AdoptBackupsPage: busy indicator visible/running/sized and list disabled while waiting");

    const QString expected_text = m3::loc(lang,
        "Taking backups over\u2026", "Backups werden \u00fcbernommen\u2026");
    CHECK_EQ(16443, waiting_lbl ? waiting_lbl->property("text").toString() : QString(), expected_text,
        "AdoptBackupsPage: waiting label text");
    CHECK_EQ(16444, m3::accessible_name(waiting_ind), expected_text,
        "AdoptBackupsPage: BusyIndicator Accessible.name");
    CHECK_EQ(16445, m3::accessible_name(waiting_lbl), expected_text,
        "AdoptBackupsPage: waiting label Accessible.name");

    settle(w);
    CHECK(16446, wait_until([&] {
        const qreal top = waiting_row->mapToItem(flick, QPointF(0, 0)).y();
        const qreal bottom = waiting_row->mapToItem(flick, QPointF(0, waiting_row->height())).y();
        return waiting_row->height() > 0.0 && top >= -1.0 && bottom <= flick->height() + 1.0;
    }, 3000), "AdoptBackupsPage: busy indicator stays in viewport after DialogFocus::leave");

    CHECK_RC(shot(w, out_path, 16448));

    // Clicking a visible row or Tabbing around the page while waiting must never focus `adoptBackupsList`.
    const QByteArray first_row_name = QStringLiteral("adoptRow_%1").arg(first_id).toUtf8();
    QQuickItem* first_row = lookup(w, first_row_name.constData());
    CHECK(16458, first_row && first_row->isVisible(), "first backup row visible below waiting indicator");
    const QPointF first_center = first_row->mapToScene(QPointF(first_row->width() / 2.0, first_row->height() / 2.0));
    QTest::mouseClick(w, Qt::LeftButton, Qt::NoModifier, first_center.toPoint());
    QCoreApplication::processEvents();
    CHECK(16459, !adopt_list->hasActiveFocus()
        && !first_row->hasActiveFocus() && !first_row->property("highlighted").toBool(),
        "AdoptBackupsPage: clicking a row while waiting must not focus or highlight it");
    for (int step = 0; step < 8; ++step) {
        send_key(w, Qt::Key_Tab);
        QCoreApplication::processEvents();
        CHECK(16447, lookup(w, "adoptBackupsPage") == adopt_page && waiting_ind->property("running").toBool()
            && !adopt_list->hasActiveFocus()
            && w->activeFocusItem() != nullptr && w->activeFocusItem()->isEnabled(),
            "AdoptBackupsPage: Tab navigation skips disabled list and stays clean while waiting");
    }

    hold.release();
    CHECK(16449, wait_until([&] {
        QQuickItem* rc = lookup(w, recent_check_name.constData());
        return !waiting_row->isVisible() && !waiting_ind->isVisible()
            && !waiting_ind->property("running").toBool()
            && adopt_list->isEnabled()
            && lookup(w, old_row_name.constData()) == nullptr && rc && rc->isEnabled();
    }, 60000), "AdoptBackupsPage: busy indicator disappears and list reloads once adoption completes");

    // Second adoption: verify Escape leaves AdoptBackupsPage cleanly while waiting and the run
    // still completes in the daemon without warnings.
    QQuickItem* recent_check = lookup(w, recent_check_name.constData());
    m4::scroll_into_view(recent_check);
    settle(w);
    CHECK(16450, click_ui_item(w, recent_check, "recent backup checkbox"), "recent backup checkbox takes no click");
    CHECK(16451, wait_until([&] { return action->property("enabled").toBool(); }, 2000),
        "Take Over Selected stays disabled for second backup");
    CHECK(16452, click_ui_item(w, action_button(w, QStringLiteral("adoptSelectedAction")), "Take Over Selected"),
        "Take Over Selected button takes no click for second backup");
    CHECK(16453, wait_until([&] { return is_open(dialog); }, 2000), "second confirmation did not open");
    settle(w);

    HoldGate hold_esc(hold_file);
    confirm_btn = action_button(w, QStringLiteral("confirmAdoptAction"));
    CHECK(16454, confirm_btn && click_ui_item(w, confirm_btn, "Take Over"), "second Take Over takes no click");
    CHECK(16455, wait_until([&] {
        return is_closed(dialog) && waiting_row->isVisible() && waiting_ind->isVisible()
            && waiting_ind->property("running").toBool();
    }, 5000), "AdoptBackupsPage: busy indicator visible before Escape");

    send_key(w, Qt::Key_Escape);
    CHECK(16456, wait_until([&] {
        return lookup(w, "adoptBackupsPage") == nullptr && lookup(w, "destinationDetailPage") != nullptr;
    }, 3000), "AdoptBackupsPage: Escape closes page cleanly while waiting");
    hold_esc.release();
    CHECK(16457, wait_until([&] { return backups_model->rowCount() >= initial_backups + 2; }, 60000),
        "AdoptBackupsPage: adoption run finishes after closing the page via Escape");
    return 0;
}

// Verifies on an empty destination that (a) a `ListAdoptableBackups` reply arriving while
// `page.waiting` is true is ignored (`loading` stays true, `adoptEmptyMessage` and
// `adoptLoadingIndicator` stay hidden), (b) when `AdoptBackups` fails, the busy indicator hides
// and `adoptRunErrorMessage` appears, and (c) when `page.waiting` turns true on an already-empty
// loaded page, `adoptEmptyMessage` hides alongside `adoptWaitingMessage`.
int adopt_empty_waiting_checks(QQuickWindow* w, const QString& /*lang*/, const QString& out_path) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString hold_file = qEnvironmentVariable("KESTIC_SMOKE_HOLD_FILE");
    const QString list_hold_file = qEnvironmentVariable("KESTIC_SMOKE_LIST_HOLD_FILE");
    CHECK(16460, !dest_id.isEmpty() && !hold_file.isEmpty() && !list_hold_file.isEmpty(),
        "adopt-empty-waiting env vars missing");
    CHECK(16461, wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000), "models did not load");

    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    CHECK(16462, wait_until([&] { return lookup(w, "destinationDetailPage") != nullptr; }, 5000),
        "no destination detail");
    settle(w);
    QQuickItem* adopt_row = lookup(w, "adoptBackupsRow");
    m4::scroll_into_view(adopt_row);
    settle(w);

    HoldGate hold_list(list_hold_file);
    CHECK(16463, click_ui_item(w, adopt_row, "Take backups over"), "Take backups over row takes no click");
    QQuickItem* adopt_page = nullptr;
    CHECK(16464, wait_until([&] { return (adopt_page = lookup(w, "adoptBackupsPage")) != nullptr; }, 5000),
        "no AdoptBackupsPage");
    QQuickItem* waiting_row = lookup(w, "adoptWaitingMessage");
    QQuickItem* waiting_ind = lookup(w, "adoptWaitingIndicator");
    QQuickItem* loading_ind = lookup(w, "adoptLoadingIndicator");
    auto* backend = adopt_page->property("appBackend").value<QObject*>();
    CHECK(16465, waiting_row && waiting_ind && loading_ind && backend
        && wait_until([&] {
            return adopt_page->property("loading").toBool()
                && adopt_page->property("listRequest").toInt() > 0 && loading_ind->isVisible();
        }, 3000),
        "AdoptBackupsPage: loading indicator visible while initial ListAdoptableBackups is held");
    const int list_req = adopt_page->property("listRequest").toInt();
    const QMetaObject* backend_meta = backend->metaObject();
    QSignalSpy answers(backend, backend_meta->method(backend_meta->indexOfSignal("daemonCallDone(int,bool,QString)")));

    // Enter waiting before the held ListAdoptableBackups resolves.
    HoldGate hold_adopt(hold_file);
    QMetaObject::invokeMethod(adopt_page, "takeOver");
    CHECK(16466, wait_until([&] {
        return waiting_row->isVisible() && waiting_ind->isVisible()
            && waiting_ind->property("running").toBool() && !loading_ind->isVisible();
    }, 5000), "AdoptBackupsPage: waiting indicator replaces centered loading indicator");

    hold_list.release();
    CHECK(16467, wait_until([&] {
        for (const QList<QVariant>& answer : answers) {
            if (answer.at(0).toInt() == list_req) {
                return true;
            }
        }
        return false;
    }, 10000), "held ListAdoptableBackups answer did not arrive");
    settle(w);
    CHECK(16468, adopt_page->property("loading").toBool() && m3::count_visible(w, "adoptEmptyMessage") == 0
        && waiting_row->isVisible() && !loading_ind->isVisible(),
        "AdoptBackupsPage: stale ListAdoptableBackups reply ignored while waiting");

    // Releasing AdoptBackups fails (empty confirmIds): waiting clears and run error is shown.
    hold_adopt.release();
    CHECK(16469, wait_until([&] {
        return !waiting_row->isVisible() && !waiting_ind->isVisible()
            && !waiting_ind->property("running").toBool()
            && m3::count_visible(w, "adoptRunErrorMessage") == 1
            && !adopt_page->property("loading").toBool()
            && m3::count_visible(w, "adoptEmptyMessage") == 1;
    }, 10000), "AdoptBackupsPage: failed AdoptBackups clears busy indicator, shows error and reloads empty state");

    // Entering waiting from an already-empty loaded page must hide adoptEmptyMessage.
    HoldGate hold_adopt2(hold_file);
    QMetaObject::invokeMethod(adopt_page, "takeOver");
    CHECK(16470, wait_until([&] {
        return waiting_row->isVisible() && waiting_ind->isVisible()
            && waiting_ind->property("running").toBool()
            && m3::count_visible(w, "adoptEmptyMessage") == 0;
    }, 5000), "AdoptBackupsPage: adoptEmptyMessage hidden while waiting on empty page");

    hold_adopt2.release();
    CHECK(16471, wait_until([&] {
        return !waiting_row->isVisible() && !waiting_ind->isVisible()
            && !waiting_ind->property("running").toBool()
            && m3::count_visible(w, "adoptEmptyMessage") == 1;
    }, 10000), "AdoptBackupsPage: adoptEmptyMessage returns after waiting ends");
    return shot(w, out_path, 16472);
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
    const char* confirm_name, const QString& message, bool unlocks, const RuleCodes& rc, QObject* verify_draft = nullptr) {
    QQuickItem* field = lookup(w, field_name);
    QQuickItem* confirm = confirm_name ? lookup(w, confirm_name) : nullptr;
    CHECK2(rc.c_shown, field != nullptr, locked != nullptr, qPrintable(QStringLiteral("%1 or its button missing").arg(QLatin1String(field_name))));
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
        CHECK(rc.c_shown, wait_until([&] { return error && error->isVisible(); }, 2000),
            qPrintable(QStringLiteral("(a) no warning below %1 for case %2").arg(QLatin1String(field_name)).arg(i)));
        CHECK_EQ(rc.c_text, error->property("text").toString(), message, "(a) the text of the warning");
        CHECK(rc.c_locked, !locked->property("enabled").toBool(), qPrintable(QStringLiteral("(b) «Next» or «Save» enabled beside %1").arg(QLatin1String(field_name))));
    }
    enter(QStringLiteral("se cret ü 🔑"));
    CHECK(rc.c_hidden, m3::count_visible(w, error_name) == 0, qPrintable(QStringLiteral("a warning below %1 for an accepted password").arg(QLatin1String(field_name))));
    if (unlocks) {
        CHECK(rc.c_open, wait_until([&] { return locked->property("enabled").toBool(); }, 2000),
            qPrintable(QStringLiteral("«Next» stays disabled beside %1 for an accepted password").arg(QLatin1String(field_name))));
    }
    enter(QStringLiteral(" secret"));
    return 0;
}

int check_password_relaxed(QQuickWindow* w, const char* field_name, const char* error_name, QObject* unlocked,
    const RuleCodes& rc, QObject* verify_draft = nullptr) {
    QQuickItem* field = lookup(w, field_name);
    CHECK2(rc.c_shown, field != nullptr, unlocked != nullptr, qPrintable(QStringLiteral("%1 or its button missing").arg(QLatin1String(field_name))));
    const QStringList accepted = { QStringLiteral(" secret"), QStringLiteral("secret "), QStringLiteral("se\tcret"),
        QStringLiteral("secret\n"), QStringLiteral("se cret ü 🔑") };
    for (qsizetype i = 0; i < accepted.size(); ++i) {
        field->setProperty("text", accepted.at(i));
        if (verify_draft) {
            verify_draft->setProperty("connectionVerified", true);
        }
        settle(w);
        if (error_name) {
            CHECK(rc.c_hidden, m3::count_visible(w, error_name) == 0,
                qPrintable(QStringLiteral("unexpected warning below %1 for existing-repo password case %2").arg(QLatin1String(field_name)).arg(i)));
        }
        CHECK(rc.c_open, wait_until([&] { return unlocked->property("enabled").toBool(); }, 2000),
            qPrintable(QStringLiteral("«Next»/«Save» stays disabled beside %1 for existing-repo password case %2").arg(QLatin1String(field_name)).arg(i)));
    }
    return 0;
}

// Closes «Add Destination» and waits until it is gone, so that the next one is a new wizard.
int close_wizard(QQuickWindow* w, int code) {
    QMetaObject::invokeMethod(w, "closeWizardLayer");
    CHECK(code, wait_until([&] {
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
    CHECK(14890, wait_until([&] {
        finish_incubation(w);
        wizard = lookup<QObject>(w, "newBackupWizard");
        return !pages_moving(w) && wizard != nullptr;
    }, 5000), "«New Backup» did not open");
    QObject* draft = wizard->property("draft").value<QObject*>();
    CHECK(14891, draft != nullptr, "«New Backup» has no draft");
    wizard->setProperty("stepIndex", 1);
    QQuickItem* card = nullptr;
    CHECK(14892, wait_until([&] {
        finish_incubation(w);
        card = lookup(w, "wizBackupDestTypeCard_folder");
        return card != nullptr && card->isVisible();
    }, 3000) && click_ui_item(w, card, "folder card"), "the folder card of «New Backup» is not chosen");
    draft->setProperty("name", QStringLiteral("Disk"));
    draft->setProperty("location", qEnvironmentVariable("KESTIC_SMOKE_FOLDER"));
    draft->setProperty("setupMode", QStringLiteral("connect"));
    wizard->setProperty("stepIndex", 2);
    CHECK(14893, wait_until([&] { return m3::count_visible(w, "wizBackupDestRepoPasswordField") == 1; }, 3000),
        "the password of the existing repository is not shown in «New Backup»");
    QObject* next = lookup<QObject>(w, "wizBackupNextButton");
    CHECK_RC(check_password_relaxed(w, "wizBackupDestRepoPasswordField", "wizBackupDestRepoPasswordRuleError", next,
        { 14894, 14895, 14896, 14897, 14898 }, draft));
    CHECK_RC(shot(w, other_shot(out_path, "-wizard-", "-backup-"), 14899));

    lookup(w, "wizBackupDestRepoPasswordField")->setProperty("text", QString());
    draft->setProperty("setupMode", QStringLiteral("init"));
    draft->setProperty("connectionVerified", true);
    wizard->setProperty("stepIndex", 3);
    CHECK(14845, wait_until([&] { return m3::count_visible(w, "wizBackupDestPasswordConfirmField") == 1; }, 3000),
        "the password step of «New Backup» is not shown");
    lookup<QObject>(w, "wizBackupDestKitSheet")->setProperty("stored", true);
    CHECK_RC(check_password_rule(w, "wizBackupDestPasswordField", "wizBackupDestPasswordRuleError", next,
        "wizBackupDestPasswordConfirmField", message, true, { 14846, 14847, 14848, 14849, 14844 }));
    QMetaObject::invokeMethod(w, "closeWizardLayer");
    CHECK(14843, wait_until([&] {
        QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
        return !w->property("inWizardLayer").toBool() && lookup(w, "newBackupWizard") == nullptr;
    }, 3000), "«New Backup» did not close");
    return 0;
}

// AC-M6-38-2 (a), (b): the password fields of «Add Destination» and «New Backup» (a new repository
// and an existing one), of the edit page and of «Update Saved Password…».
int password_rule_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    CHECK(14850, !dest_id.isEmpty() && !qEnvironmentVariable("KESTIC_SMOKE_FOLDER").isEmpty(), "KESTIC_SMOKE_* not set");
    const QString message = m3::loc(lang,
        "The password must not start or end with a space or contain control characters (line break, tab).",
        "Das Passwort darf nicht mit einem Leerzeichen beginnen oder enden und keine Steuerzeichen (Zeilenumbruch, Tabulator) enthalten.");

    QObject* wizard = open_folder_wizard(w, "init");
    CHECK(14851, wizard != nullptr, "«Add Destination» did not open at its details");
    wizard->setProperty("step", 3);
    QObject* next = lookup<QObject>(w, "wizDestNextButton");
    CHECK(14852, wait_until([&] { return m3::count_visible(w, "wizDestPasswordConfirmField") == 1; }, 3000),
        "the password step is not shown");
    CHECK_RC(check_password_rule(w, "wizDestPasswordField", "wizDestPasswordRuleError", next,
        "wizDestPasswordConfirmField", message, true, { 14853, 14854, 14855, 14856, 14857 }));
    show_on_page(w, "addDestinationWizard", lookup(w, "wizDestPasswordRuleError"));
    CHECK_RC(shot(w, out_path, 14858));
    CHECK_RC(close_wizard(w, 14859));

    wizard = open_folder_wizard(w, "connect");
    CHECK(14860, wizard != nullptr, "«Add Destination» did not open to connect");
    QObject* draft = wizard->property("draft").value<QObject*>();
    next = lookup<QObject>(w, "wizDestNextButton");
    CHECK(14861, wait_until([&] { return m3::count_visible(w, "wizDestRepoPasswordField") == 1; }, 3000),
        "the password of the existing repository is not shown");
    CHECK_RC(check_password_relaxed(w, "wizDestRepoPasswordField", "wizDestRepoPasswordRuleError", next,
        { 14862, 14863, 14864, 14865, 14866 }, draft));
    CHECK_RC(shot(w, other_shot(out_path, "-wizard-", "-connect-"), 14867));
    CHECK_RC(close_wizard(w, 14868));

    CHECK_RC(new_backup_rule_checks(w, message, out_path));

    QMetaObject::invokeMethod(w, "openDestinationEditPage", Q_ARG(QVariant, dest_id));
    CHECK(14870, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "destEditRepoPasswordField") == 1;
    }, 3000), "the edit page did not open");
    QObject* save = lookup<QObject>(w, "saveDestinationAction");
    QObject* edit_page = lookup<QObject>(w, "destinationEditPage");
    QObject* edit_draft = edit_page ? edit_page->property("draft").value<QObject*>() : nullptr;
    CHECK(14877, edit_draft != nullptr, "the edit page has no draft");
    CHECK_RC(check_password_relaxed(w, "destEditRepoPasswordField", "destEditRepoPasswordRuleError", save,
        { 14871, 14872, 14873, 14874, 14875 }, edit_draft));
    CHECK_RC(shot(w, other_shot(out_path, "-wizard-", "-edit-"), 14876));

    call(w, "openUpdatePasswordDialog", { dest_id, QStringLiteral("NAS") });
    QObject* dialog = lookup<QObject>(w, "updatePasswordDialog");
    CHECK(14880, dialog != nullptr && wait_until([&] { return is_open(dialog); }, 2000), "«Update Saved Password» did not open");
    QObject* verify = lookup<QObject>(w, "updatePasswordSaveAction");
    CHECK_RC(check_password_relaxed(w, "updatePasswordField", nullptr, verify,
        { 14881, 14882, 14883, 14884, 14885 }));
    return shot(w, other_shot(out_path, "-wizard-", "-dialog-"), 14886);
}

int repo_in_source_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 5000);
    const QString backup = backup_id_at(w, 0);
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, backup));
    CHECK(14650,
        wait_until([&] {
            QQuickItem* b = child_item(w, "otherRepoWarningBanner");
            return b != nullptr && b->isVisible();
        }, 5000),
        "otherRepoWarningBanner not visible on BackupDetailPage");
    QQuickItem* warn_banner = child_item(w, "otherRepoWarningBanner");
    CHECK(14651, text_has(warn_banner, "OtherLocal", "OtherLocal", lang),
        "otherRepoWarningBanner does not name the other destination");
    QObject* exclude_action = lookup<QObject>(w, "excludeOtherRepoAction");
    CHECK(14652, exclude_action != nullptr, "excludeOtherRepoAction missing");
    CHECK(14653,
        exclude_action->property("text").toString()
            == (lang == QLatin1String("de") ? QStringLiteral("Ausschliessen") : QStringLiteral("Exclude")),
        "excludeOtherRepoAction has wrong label");
    auto* warn_content = warn_banner->property("contentItem").value<QQuickItem*>();
    CHECK(14654, wait_until([&] {
        return warn_banner->property("opacity").toReal() >= 1.0 && warn_banner->height() >= 30.0
            && warn_content != nullptr && warn_content->opacity() >= 1.0;
    }, 3000), "otherRepoWarningBanner did not finish showing");
    CHECK_RC(shot(w, other_shot(out_path, "m6-forms-repo-in-source", "m6-forms-repo-in-source-detail"), 14655));

    // One-click exclude adds the rule and clears the warning.
    QMetaObject::invokeMethod(exclude_action, "trigger");
    CHECK(14656,
        wait_until([&] {
            QQuickItem* b = child_item(w, "otherRepoWarningBanner");
            return b == nullptr || !b->isVisible();
        }, 5000),
        "otherRepoWarningBanner did not clear after one-click exclude");

    // Open excludes editor and verify automatic read-only rule.
    QMetaObject::invokeMethod(w, "openBackupExcludesPage", Q_ARG(QVariant, backup));
    CHECK(14657,
        wait_until([&] {
            QQuickItem* row = child_item(w, "autoExcludeFolderRow");
            return row != nullptr && row->isVisible();
        }, 5000),
        "autoExcludeFolderRow not visible");
    QQuickItem* auto_row = child_item(w, "autoExcludeFolderRow");
    QQuickItem* auto_label = child_item(w, "autoExcludeFolderLabel");
    CHECK(14658, auto_label != nullptr && auto_label->isVisible(), "autoExcludeFolderLabel not visible");
    CHECK(14659,
        text_has(auto_label, "Repository of this destination (automatic)",
            "Repository dieses Ziels (automatisch)", lang),
        "autoExcludeFolderLabel has wrong text");
    CHECK(14660, auto_row->findChild<QQuickItem*>(QStringLiteral("removeExcludeFolderButton")) == nullptr,
        "autoExcludeFolderRow must not have a remove button");
    QQuickItem* excl_page = child_item(w, "backupExcludesEditPage");
    CHECK(14661, excl_page != nullptr, "backupExcludesEditPage not found");
    const QStringList folders = excl_page->property("folders").toStringList();
    const QString auto_folder = excl_page->property("autoExcludeFolder").toString();
    CHECK(14662, !auto_folder.isEmpty() && !folders.contains(auto_folder),
        "autoExcludeFolder must not be in saved user folders");
    return shot(w, out_path, 14663);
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
    const QString& shot_path, int shot_code, const RestHttpHintCodes& c) {
    const QByteArray field_name = QByteArray(prefix) + "LocationField";
    const QByteArray error_name = QByteArray(prefix) + "LocationError";
    const QByteArray hint_name = QByteArray(prefix) + "RestHttpHint";
    const QByteArray test_name = QByteArray(prefix) + "TestButton";
    QQuickItem* field = lookup(w, field_name.constData());
    QQuickItem* test = lookup(w, test_name.constData());
    CHECK2(c.fields, field != nullptr, test != nullptr, "address field or «Test Connection» missing");

    // (b) https:// does not show the hint.
    field->setProperty("text", https_url);
    CHECK(c.https_no_hint, wait_until([&] { return m3::count_visible(w, hint_name.constData()) == 0; }, 2000),
        "(b) https:// must not show the unencrypted connection hint");

    // (a) http:// shows the hint below the address without blocking.
    field->setProperty("text", http_url);
    QQuickItem* hint = lookup(w, hint_name.constData());
    CHECK(c.http_hint_vis, wait_until([&] { return hint && hint->isVisible() && hint->height() > 0.0; }, 2000),
        "(a) http:// did not show the unencrypted connection hint");
    CHECK_EQ(c.http_hint_txt, hint->property("text").toString(), hint_text,
        "(a) wrong text on the unencrypted connection hint");
    CHECK(c.http_no_err, m3::count_visible(w, error_name.constData()) == 0,
        "(a) http:// must not show an address error");
    CHECK(c.http_test_en, test->isEnabled(),
        "(a) http:// hint must not block «Test Connection»");
    CHECK(c.http_below, wait_until([&] {
        const qreal field_bottom = field->mapToGlobal(QPointF(0.0, field->height())).y();
        const qreal hint_top = hint->mapToGlobal(QPointF(0.0, 0.0)).y();
        return hint_top >= field_bottom - 1.0;
    }, 2000), "(a) hint must appear below the address field");
    show_on_page(w, page, hint);
    CHECK_RC(shot(w, shot_path, shot_code));

    // (c) changing the address from http:// to https:// removes the hint.
    field->setProperty("text", https_url);
    CHECK(c.switch_no_hint, wait_until([&] { return m3::count_visible(w, hint_name.constData()) == 0; }, 2000),
        "(c) changing from http:// to https:// did not remove the hint");
    return 0;
}

// Issue #366: in the REST form (add and edit), http:// shows the hint «Unencrypted connection»
// below the address (not blocking), https:// shows nothing, and switching http -> https removes it.
int rest_http_hint_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString http_url = qEnvironmentVariable("KESTIC_SMOKE_HTTP_URL");
    const QString https_url = qEnvironmentVariable("KESTIC_SMOKE_HTTPS_URL");
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    CHECK(14670, !http_url.isEmpty() && !https_url.isEmpty() && !dest_id.isEmpty(), "KESTIC_SMOKE_* not set");
    const QString hint_text = m3::loc(lang, "Unencrypted connection", "Unverschlüsselte Verbindung");

    QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QStringLiteral("init")));
    QQuickItem* card = nullptr;
    CHECK(14671, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (card = lookup(w, "wizDestTypeCard_rest")) != nullptr;
    }, 3000), "REST card missing");
    show_on_page(w, "addDestinationWizard", card);
    CHECK(14672, click_ui_item(w, card, "REST card"), "click on the REST card failed");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(14673, wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» not enabled after choosing REST");
    CHECK(14674, click_ui_item(w, next, "Next"), "click on «Next» failed");
    CHECK(14675, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "wizDestLocationField") == 1;
    }, 2000), "REST form did not open");
    lookup(w, "wizDestNameField")->setProperty("text", QStringLiteral("NAS"));
    CHECK_RC(check_rest_http_hint_form(w, "wizDest", "addDestinationWizard", http_url, https_url, hint_text,
        out_path, 14676, { 14677, 14678, 14679, 14680, 14681, 14682, 14683, 14684 }));
    QMetaObject::invokeMethod(w, "closeWizardLayer");
    wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 2000);

    QMetaObject::invokeMethod(w, "openDestinationEditPage", Q_ARG(QVariant, dest_id));
    CHECK(14685, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "destEditLocationField") == 1;
    }, 3000), "edit page did not open");
    return check_rest_http_hint_form(w, "destEdit", "destinationEditPage", http_url, https_url, hint_text,
        other_shot(out_path, "-wizard-", "-edit-"), 14686,
        { 14687, 14688, 14689, 14690, 14691, 14692, 14693, 14694 });
}

} // namespace

QString form_problems_in(QQuickItem* root, int& message_count) {
    return form_problems(root, message_count);
}

void run_forms_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, const QString&, const QString&)> kScenarios[] = {
        { "m6-forms-edit-pages", edit_pages_checks },
        { "m6-forms-one-file-system", one_file_system_checks },
        { "m6-forms-preview-mounts", preview_mounts_checks },
        { "m6-forms-repo-in-source", repo_in_source_checks },
        { "m6-forms-run-detail-snapshots", run_detail_snapshots_checks },
        { "m6-forms-browse-header", browse_header_checks },
        { "m6-forms-copy-snapshot-id", copy_snapshot_id_checks },
        { "m6-forms-destination-repository", destination_repository_checks },
        { "m6-forms-adopt-page", adopt_page_checks },
        { "m6-forms-adopt-waiting", adopt_waiting_checks },
        { "m6-forms-adopt-empty-waiting", adopt_empty_waiting_checks },
        { "m6-forms-password-rule", password_rule_checks },
        { "m6-forms-shell-environment", shell_environment_checks },
        { "m6-forms-rest-http-hint", rest_http_hint_checks },
    };
    int rc = present_scene_checks(window, scene, lang, out_path);
    if (rc < 0) {
        rc = states_scene_checks(window, scene, lang, out_path);
    }
    if (auto* fn = find_scenario(kScenarios, scene)) {
        rc = fn(window, lang, out_path);
    }
    exit_scenario("M6", scene, rc, 14699, *warnings);
}

} // namespace kestic::smoke
