// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S40a, M6-S46, M6-S47 and M6-S50 smoke scenes: edit-page form layout validation,
// exclude/preview/repo-in-source checks, snapshot/run-detail headers, and `run_forms_scene`
// dispatch across the `m6-forms-*` area files.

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
    const QString raw_cmd = cmd_dlg->property("cmdText").toString();
    const QString cmd_text = cmd_area->property("text").toString();
    CHECK(14618, !raw_cmd.isEmpty() && !cmd_text.isEmpty(), "showCommandTextArea is empty");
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
    // Issue #548 (#548-1 (a)-(d)): wrapped continuation lines end with ` \`, final lines of each
    // command do not, POSIX `\<newline>` unfolding reconstructs `dialog.cmdText` verbatim,
    // wrapped multi-token lines stay inside the viewport, and Copy copies unwrapped `cmdText`.
    const QStringList raw_lines = raw_cmd.split(QLatin1Char('\n'));
    const QStringList wrapped_lines = cmd_text.split(QLatin1Char('\n'));
    CHECK(14627, raw_lines.size() >= 2 && wrapped_lines.size() > raw_lines.size(),
        qPrintable(QStringLiteral("#548-1: expected multi-command wrapping (raw=%1, wrapped=%2)")
            .arg(raw_lines.size()).arg(wrapped_lines.size())));
    CHECK(14628, !wrapped_lines.last().endsWith(QLatin1Char('\\')),
        qPrintable(QStringLiteral("#548-1 (b): final line must not end with backslash: %1").arg(wrapped_lines.last())));
    QStringList reconstructed;
    QString cur_cmd;
    int continuation_lines = 0;
    QQuickItem* cmd_scroll = cmd_dlg->findChild<QQuickItem*>(QStringLiteral("showCommandScrollView"));
    const qreal avail_w = cmd_scroll ? cmd_scroll->property("availableWidth").toReal() : 0.0;
    CHECK(14629, avail_w > 0.0, "#548-1: showCommandScrollView availableWidth not positive");
    int line_start = 0;
    for (int li = 0; li < wrapped_lines.size(); ++li) {
        const QString& line = wrapped_lines.at(li);
        const bool is_cont = line.endsWith(QStringLiteral(" \\"));
        if (is_cont) {
            CHECK(14630, li + 1 < wrapped_lines.size(),
                "#548-1 (b): continuation backslash on final line");
            ++continuation_lines;
            cur_cmd += line.left(line.size() - 1);
        } else {
            CHECK(14631, !line.endsWith(QLatin1Char('\\')),
                qPrintable(QStringLiteral("#548-1 (b): unexpected trailing backslash on line: %1").arg(line)));
            cur_cmd += line;
            reconstructed << cur_cmd;
            cur_cmd.clear();
        }
        // Any multi-token line (a space before any trailing ` \`) must fit inside `availableWidth`.
        const QString body = is_cont ? line.left(line.size() - 2) : line;
        if (!line.isEmpty() && body.contains(QLatin1Char(' '))) {
            QRectF end_rect;
            const bool ok_end = QMetaObject::invokeMethod(cmd_area, "positionToRectangle", Qt::DirectConnection,
                Q_RETURN_ARG(QRectF, end_rect), Q_ARG(int, line_start + line.size()));
            CHECK(14632, ok_end && end_rect.right() <= avail_w + 1.0,
                qPrintable(QStringLiteral("#548-1 (a): wrapped line overflows viewport (%1 > %2): %3")
                    .arg(end_rect.right()).arg(avail_w).arg(line)));
        }
        line_start += line.size() + 1;
    }
    CHECK(14633, continuation_lines > 0, "#548-1 (a): no continuation lines ended with ` \\`");
    CHECK(14634, reconstructed == raw_lines,
        qPrintable(QStringLiteral("#548-1 (b)/(d): POSIX unfolding mismatch.\nExpected:\n%1\nActual:\n%2")
            .arg(raw_lines.join(QLatin1Char('\n')), reconstructed.join(QLatin1Char('\n')))));
    QObject* copy_act = cmd_dlg->findChild<QObject*>(QStringLiteral("showCommandCopyAction"));
    CHECK(14635, copy_act != nullptr, "#548-1 (d): showCommandCopyAction missing");
    QGuiApplication::clipboard()->clear();
    trigger(copy_act);
    CHECK(14636, wait_until([&] { return QGuiApplication::clipboard()->text() == raw_cmd; }, 2000),
        qPrintable(QStringLiteral("#548-1 (d): Copy button did not copy unwrapped cmdText (got: %1)")
            .arg(QGuiApplication::clipboard()->text())));
    QGuiApplication::clipboard()->clear();
    QMetaObject::invokeMethod(cmd_area, "selectAll");
    QMetaObject::invokeMethod(cmd_area, "copy");
    CHECK(14637, wait_until([&] { return QGuiApplication::clipboard()->text() == cmd_text; }, 2000),
        "#548-1 (d): selecting and copying showCommandTextArea did not copy wrapped text");
    QMetaObject::invokeMethod(cmd_dlg, "close");
    CHECK(14620, wait_until([&] { return is_closed(cmd_dlg); }, 2000), "showCommandDialog did not close");

    // Issue #548 / AC-M6-40-9 (a): an SFTP command with an overlong unbroken `sftp.args` token,
    // an ANSI-C `$'...'` path with escaped quote and space, and a `#` comment with an apostrophe
    // must keep the dialog within 36..44 grid units and wrap only between shell arguments.
    const QString sftp_comment = QStringLiteral("# Don't run blindly");
    const QString sftp_args_token = QStringLiteral(
        "\"\\\"sftp.args=-o 'UserKnownHostsFile=\\\"\\\"/home/alice bob/.local/share/kestic/known_hosts\\\"\\\" "
        "\\\"\\\"/home/alice bob/.ssh/known_hosts\\\"\\\"' -o StrictHostKeyChecking=yes -o UpdateHostKeys=no "
        "-o BatchMode=yes -o ConnectTimeout=10\\\"\"");
    const QString sftp_cmd = QStringLiteral(
        "RESTIC_PASSWORD_COMMAND='kestic secret get 12345678' /usr/bin/restic "
        "-r sftp://alice@nas.example.test:22//srv/backup -o ")
        + sftp_args_token
        + QStringLiteral(" --json backup $'/tmp/a\\' b\\nc\\rd'");
    const QString sftp_payload = sftp_comment + QLatin1Char('\n') + sftp_cmd;
    QMetaObject::invokeMethod(w, "openShowCommandDialog",
        Q_ARG(QVariant, sftp_payload), Q_ARG(QVariant, QStringLiteral("SFTP")));
    CHECK(14638, wait_until([&] { return is_open(cmd_dlg); }, 3000),
        "#548-1: showCommandDialog did not open for SFTP payload");
    settle(w);
    const qreal sftp_width_gu = cmd_dlg->property("width").toReal() / grid_unit;
    CHECK(14639, sftp_width_gu >= 36.0 && sftp_width_gu <= 44.0,
        qPrintable(QStringLiteral("AC-M6-40-9 (a): SFTP ShowCommandDialog width is %1 gu, expected 36..44").arg(sftp_width_gu)));
    const QString sftp_wrapped = cmd_area->property("text").toString();
    const QStringList sftp_lines = sftp_wrapped.split(QLatin1Char('\n'));
    CHECK(14640, sftp_lines.size() >= 3 && sftp_lines.first() == sftp_comment,
        qPrintable(QStringLiteral("#548-1 (b): comment line was altered or swallowed command: %1").arg(sftp_wrapped)));
    CHECK(14641, !sftp_lines.last().endsWith(QLatin1Char('\\')) && sftp_wrapped.contains(QStringLiteral(" \\\n")),
        qPrintable(QStringLiteral("#548-1 (a)/(b): SFTP command did not wrap with continuation backslashes: %1").arg(sftp_wrapped)));
    CHECK(14642, sftp_wrapped.contains(QStringLiteral("$'/tmp/a\\' b\\nc\\rd'")),
        qPrintable(QStringLiteral("#548-1: ANSI-C quoted token was split or corrupted: %1").arg(sftp_wrapped)));
    CHECK(14645, sftp_wrapped.contains(sftp_args_token),
        qPrintable(QStringLiteral("AC-M6-40-9 (b): sftp.args token was broken across lines:\n%1").arg(sftp_wrapped)));
    QString sftp_unfolded = sftp_wrapped;
    sftp_unfolded.replace(QStringLiteral("\\\n"), QString());
    CHECK(14643, sftp_unfolded == sftp_payload,
        qPrintable(QStringLiteral("#548-1 (d): SFTP POSIX unfolding mismatch:\n%1").arg(sftp_unfolded)));
    QMetaObject::invokeMethod(cmd_dlg, "close");
    CHECK(14644, wait_until([&] { return is_closed(cmd_dlg); }, 2000),
        "#548-1: SFTP showCommandDialog did not close");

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

// AC-M6-47c-3 (a): the preview with a mount under an excluded folder shows «Not backed up (excluded)».
int preview_excluded_mount_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 5000);
    const QString backup = backup_id_at(w, 0);
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, backup));
    QMetaObject::invokeMethod(w, "openBackupDryRunPreviewPage", Q_ARG(QVariant, backup), Q_ARG(QVariant, QString()));
    wait_until([&] { return child_item(w, "backupPreviewPage") != nullptr; }, 5000);
    QQuickItem* page = child_item(w, "backupPreviewPage");
    CHECK(24730, page != nullptr, "the preview did not open");
    wait_until([&] { return page->property("dryRunState").toString() == QLatin1String("done"); }, 15000);
    wait_until([&] { return child_item(w, "dryRunMountsHeading") != nullptr && child_item(w, "dryRunMountsHeading")->isVisible(); }, 3000);

    QList<QQuickItem*> items;
    collect_visual_descendants(page, items);
    int rows = 0;
    QStringList texts;
    for (const QQuickItem* item : std::as_const(items)) {
        if (item->objectName() == QLatin1String("dryRunMountRow")) {
            ++rows;
        } else if (item->objectName() == QLatin1String("dryRunMountPath")) {
            CHECK(24735, item->property("textFormat").toInt() == Qt::PlainText, "mount path label must use Text.PlainText");
        } else if (item->objectName() == QLatin1String("dryRunMountState")) {
            texts << item->property("text").toString();
        }
    }

    const bool de = lang == QLatin1String("de");
    const QString excluded_text = de ? QStringLiteral("Wird nicht gesichert (ausgeschlossen)")
                                     : QStringLiteral("Not backed up (excluded)");
    const QString backed_up_text = de ? QStringLiteral("Wird gesichert")
                                      : QStringLiteral("Will be backed up");
    CHECK(24731, rows == 2, "the preview does not show one row per mount point");
    CHECK(24732, texts.contains(excluded_text), "(a) the excluded mount does not say excluded");
    CHECK(24733, texts.contains(backed_up_text), "the included empty mount is not named as backed up");
    return shot(w, out_path, 24734);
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

// Issue #662: At narrow width (432 px / min window width, DE & EN), command cards and their Copy
// button in RunDetailPage -> Commands tab fit inside the viewport with zero horizontal clipping.
int run_detail_commands_narrow_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    CHECK(16620, w->property("narrowMode").toBool(), "the window is not in narrow mode");
    const int narrow_w = qMax(432, w->minimumWidth());
    w->resize(narrow_w, 600);
    CHECK(16621, wait_until([&] {
        finish_incubation(w);
        return w->width() == narrow_w && w->height() == 600 && w->property("narrowMode").toBool();
    }, 3000), qPrintable(QStringLiteral("window did not resize to %1x600 narrow dimensions").arg(narrow_w)));

    const QString run_id = qEnvironmentVariable("KESTIC_SMOKE_RUN_ID");
    CHECK(16622, !run_id.isEmpty(), "KESTIC_SMOKE_RUN_ID missing");
    QMetaObject::invokeMethod(w, "openRunDetailById", Q_ARG(QVariant, run_id));
    QObject* backend = child_object(w, "appBackend");
    CHECK(16623, wait_until([&] {
        finish_incubation(w);
        return backend != nullptr && lookup(w, "runDetailPage") != nullptr
            && backend->property("selected_run_id").toString() == run_id
            && !backend->property("selected_run_result_summary").toString().isEmpty();
    }, 10000), "the run detail did not load");

    lookup<QObject>(w, "runDetailTabBar")->setProperty("currentIndex", 2);
    finish_incubation(w);
    CHECK(16624, wait_until([&] {
        QQuickItem* p = lookup(w, "runDetailPage");
        return p && std::abs(p->mapToScene(QPointF(0, 0)).x()) < 0.5
            && objects_named(w, "runCommandMeta").size() >= 3;
    }, 5000), "the commands tab did not settle with at least three commands");
    w->grabWindow();
    finish_incubation(w);

    QQuickItem* page = lookup(w, "runDetailPage");
    QQuickItem* flick = page ? qvariant_cast<QQuickItem*>(page->property("flickable")) : nullptr;
    QQuickItem* stack = lookup(w, "runDetailStack");
    CHECK3(16625, page != nullptr, flick != nullptr, stack != nullptr, "runDetailPage, flickable or stack missing");

    const auto fits_horizontally = [&](QQuickItem* item, QQuickItem* card, const char* label, int idx) -> bool {
        if (!item || !item->isVisible() || item->width() <= 0.0) {
            return false;
        }
        const QPointF in_flick = item->mapToItem(flick, QPointF(0, 0));
        const QPointF in_scene = item->mapToScene(QPointF(0, 0));
        bool ok = in_flick.x() >= -0.5
            && in_flick.x() + item->width() <= flick->width() + 0.5
            && in_scene.x() >= -0.5
            && in_scene.x() + item->width() <= w->width() + 0.5;
        if (card && item != card) {
            const QPointF in_card = item->mapToItem(card, QPointF(0, 0));
            ok = ok && in_card.x() >= -0.5 && in_card.x() + item->width() <= card->width() + 0.5;
        }
        if (!ok) {
            qWarning().noquote() << QStringLiteral("Issue #662 overflow on %1[%2]: x_flick=%3 w=%4 flick_w=%5 x_scene=%6 win_w=%7")
                .arg(QLatin1String(label)).arg(idx).arg(in_flick.x()).arg(item->width())
                .arg(flick->width()).arg(in_scene.x()).arg(w->width());
        }
        return ok;
    };

    const auto check_all_cards = [&](int expected_min, const char* prefix) {
        const auto cards = objects_named(w, "runCommandCard");
        const auto areas = objects_named(w, "runCommandTextArea");
        const auto metas = objects_named(w, "runCommandMeta");
        const auto copy_btns = objects_named(w, "runCommandCopyButton");
        CHECK(16626, cards.size() >= expected_min
                  && cards.size() == areas.size()
                  && cards.size() == metas.size()
                  && cards.size() == copy_btns.size(),
              "command card element count mismatch");
        for (int i = 0; i < cards.size(); ++i) {
            auto* card = qobject_cast<QQuickItem*>(cards.at(i));
            auto* area = qobject_cast<QQuickItem*>(areas.at(i));
            auto* meta = qobject_cast<QQuickItem*>(metas.at(i));
            auto* copy_btn = qobject_cast<QQuickItem*>(copy_btns.at(i));
            CHECK(16627, card && card->width() <= stack->width() + 0.5,
                  qPrintable(QStringLiteral("%1 card[%2] exceeds runDetailStack width").arg(QLatin1String(prefix)).arg(i)));
            CHECK(16628, fits_horizontally(card, card, "card", i), "command card clips horizontally in narrow mode");
            CHECK(16629, fits_horizontally(area, card, "runCommandTextArea", i), "command text area clips horizontally in narrow mode");
            CHECK(16630, area && area->property("contentWidth").toReal()
                      <= area->width() - area->property("leftPadding").toReal() - area->property("rightPadding").toReal() + 0.5,
                  "command text area content overflows horizontally");
            CHECK(16631, fits_horizontally(meta, card, "runCommandMeta", i), "command meta label clips horizontally in narrow mode");
            CHECK(16632, meta && meta->property("paintedWidth").toDouble() <= meta->width() + 0.5,
                  "command meta label paintedWidth overflows horizontally");
            CHECK(16633, fits_horizontally(copy_btn, card, "copyButton", i), "Copy button clips horizontally in narrow mode");
            CHECK(16634, copy_btn && copy_btn->width() >= copy_btn->implicitWidth() - 0.5,
                  "Copy button is shrunk below its implicitWidth");
        }
        return 0;
    };

    CHECK_RC(check_all_cards(3, "real"));

    // Also verify longer / unbroken metadata and unbroken command tokens with a vertical scrollbar
    // visible wrap cleanly inside the card without clipping.
    const QString meta_long = lang == QLatin1String("de")
        ? QStringLiteral("18.12.26 13:00 · Beendet mit Code 0 · 12 min 34 s · Snapshot erstellt")
        : QStringLiteral("12/18/26 13:00 · Exit code 0 · 12 min 34 s · Snapshot created");
    const QString unbroken_meta = QString(80, QLatin1Char('W'));
    const QString long_json = QStringLiteral(
        "[{\"command\":\"RESTIC_PASSWORD_COMMAND='kestic secret get 12345678' restic --exclude=/home/user/"
        "unbroken_directory_name_0123456789_abcdefghijklmnopqrstuvwxyz_0123456789 backup /home/user/Documents\","
        "\"meta\":\"%1\"},"
        "{\"command\":\"restic forget --keep-last 1 --prune\",\"meta\":\"%2\"},"
        "{\"command\":\"restic check --no-lock\",\"meta\":\"%1\"},"
        "{\"command\":\"restic snapshots --json\",\"meta\":\"%1\"}]")
        .arg(meta_long, unbroken_meta);
    backend->setProperty("selected_run_commands_json", long_json);
    finish_incubation(w);
    CHECK(16635, wait_until([&] { return objects_named(w, "runCommandCard").size() == 4; }, 3000),
          "synthetic command cards did not render");
    w->grabWindow();
    finish_incubation(w);
    CHECK(16636, flick->property("contentHeight").toDouble() > flick->height() + 0.5,
          "expected vertical scrollbar when 4 command cards are shown");
    CHECK_RC(check_all_cards(4, "synthetic"));
    return shot(w, out_path, 16637);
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

// Combined M6-S50 flow (AC-M6-50-1, -2, -3) in one Qt launch with expert mode enabled.
int s50_snapshots_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    CHECK_RC(run_detail_snapshots_checks(w, lang, QString()));
    CHECK_RC(copy_snapshot_id_checks(w, lang, QString()));
    return browse_header_checks(w, lang, out_path);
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
            == (lang == QLatin1String("de") ? QStringLiteral("Ausschließen") : QStringLiteral("Exclude")),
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

// AC-M6-47b-3 (a)(b): the wizard summary names mounts below the source as not backed up when
// present in mountinfo, and shows no such line when there are none.
int wizard_mounts_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString source = qEnvironmentVariable("KESTIC_SMOKE_SOURCE");
    CHECK(24740, !source.isEmpty(), "KESTIC_SMOKE_SOURCE is missing");
    const QString expect_mount = qEnvironmentVariable("KESTIC_SMOKE_EXPECT_MOUNT");
    QMetaObject::invokeMethod(w, "openNewBackupWizard", Q_ARG(QVariant, false));
    QQuickItem* wiz = nullptr;
    CHECK(24741, wait_until([&] {
        return !pages_moving(w) && (wiz = child_item(w, "newBackupWizard")) != nullptr;
    }, 5000), "newBackupWizard did not open");
    wiz->setProperty("sourcePath", source);
    QMetaObject::invokeMethod(wiz, "refreshSourceMetadata");
    CHECK(24742, click_ui_item(w, child_item(w, "wizBackupNextButton"), "wizBackupNextButton"), "step 1 next failed");
    CHECK(24743, wait_until([&] { return wiz->property("currentStage").toString() == QLatin1String("choose_dest"); }, 5000), "did not reach choose_dest");
    CHECK(24744, click_ui_item(w, child_item(w, "wizBackupNextButton"), "wizBackupNextButton"), "step 2 next failed");
    CHECK(24745, wait_until([&] { return wiz->property("currentStage").toString() == QLatin1String("summary"); }, 5000), "did not reach summary");
    CHECK(24746, wait_until([&] { return wiz->property("draftDryRunState").toString() == QLatin1String("done"); }, 15000), "draft dry run did not finish");

    QQuickItem* ofs_check = child_item(w, "wizOneFileSystemCheck");
    CHECK(24747, ofs_check != nullptr && ofs_check->isVisible(), "wizOneFileSystemCheck not visible");
    CHECK(24748, ofs_check->property("checked").toBool(), "wizOneFileSystemCheck must start checked");

    QQuickItem* mounts_label = child_item(w, "wizSummaryMountsLabel");
    if (!expect_mount.isEmpty()) {
        CHECK(24749, mounts_label != nullptr && mounts_label->isVisible(), "(a) wizSummaryMountsLabel not visible");
        const QString text = mounts_label->property("text").toString();
        CHECK(24750, text_has(mounts_label, "Not backed up:", "Nicht gesichert:", lang),
            qPrintable(QStringLiteral("(a) wrong label text: %1").arg(text)));
        CHECK(24751, text.contains(expect_mount),
            qPrintable(QStringLiteral("(a) mount missing in text: %1").arg(text)));
        if (w->width() >= 900) {
            const QString narrow = narrow_forms(wiz);
            CHECK(24759, narrow.isEmpty(),
                qPrintable(QStringLiteral("(a) wide summary FormLayout collapsed: %1").arg(narrow)));
        }
        const int rc = shot(w, out_path, 24752);
        if (rc != 0) return rc;
        // Unchecking «Only this file system» clears the excluded mounts line.
        show_on_page(w, "newBackupWizard", ofs_check);
        wait_settled(w, ofs_check);
        CHECK(24753, click_ui_item(w, ofs_check, "wizOneFileSystemCheck"), "uncheck wizOneFileSystemCheck failed");
        CHECK(24754, !ofs_check->property("checked").toBool(), "wizOneFileSystemCheck must uncheck");
        CHECK(24755, wait_until([&] { return wiz->property("draftDryRunState").toString() == QLatin1String("done"); }, 15000), "second draft dry run did not finish");
        CHECK(24756, !mounts_label->isVisible(), "wizSummaryMountsLabel must hide when one_file_system is off");
        // Re-check with an invalid exclude pattern so dry-run errors: mounts must still show via MountsBelowSource.
        QQuickItem* excludes_area = child_item(w, "wizBackupExcludesArea");
        if (excludes_area != nullptr) {
            excludes_area->setProperty("text", QStringLiteral("["));
        }
        CHECK(24780, click_ui_item(w, ofs_check, "wizOneFileSystemCheck"), "re-check wizOneFileSystemCheck failed");
        CHECK(24781, wait_until([&] { return wiz->property("draftDryRunState").toString() == QLatin1String("error"); }, 15000), "invalid pattern dry run must error");
        CHECK(24782, mounts_label->isVisible() && mounts_label->property("text").toString().contains(expect_mount),
            "(a) wizSummaryMountsLabel must still show mount when dry-run errors");
        return 0;
    } else {
        CHECK(24757, mounts_label == nullptr || !mounts_label->isVisible(), "(b) wizSummaryMountsLabel must be hidden when no mounts exist");
        return shot(w, out_path, 24758);
    }
}

// AC-M6-47b-1: «Neues Backup» saves `one_file_system = true` (and handles CRLF exclude lines).
int wizard_new_backup_save_checks(QQuickWindow* w, const QString& /*lang*/, const QString& out_path) {
    const QString source = qEnvironmentVariable("KESTIC_SMOKE_SOURCE");
    CHECK(24760, !source.isEmpty(), "KESTIC_SMOKE_SOURCE is missing");
    QMetaObject::invokeMethod(w, "openNewBackupWizard", Q_ARG(QVariant, false));
    QQuickItem* wiz = nullptr;
    CHECK(24761, wait_until([&] {
        return !pages_moving(w) && (wiz = child_item(w, "newBackupWizard")) != nullptr;
    }, 5000), "newBackupWizard did not open");
    wiz->setProperty("sourcePath", source);
    wiz->setProperty("backupName", QStringLiteral("WizardOFS"));
    QMetaObject::invokeMethod(wiz, "refreshSourceMetadata");
    CHECK(24762, click_ui_item(w, child_item(w, "wizBackupNextButton"), "wizBackupNextButton"), "step 1 next failed");
    CHECK(24763, wait_until([&] { return wiz->property("currentStage").toString() == QLatin1String("choose_dest"); }, 5000), "did not reach choose_dest");
    CHECK(24764, click_ui_item(w, child_item(w, "wizBackupNextButton"), "wizBackupNextButton"), "step 2 next failed");
    CHECK(24765, wait_until([&] { return wiz->property("currentStage").toString() == QLatin1String("summary"); }, 5000), "did not reach summary");
    QQuickItem* ofs_check = child_item(w, "wizOneFileSystemCheck");
    CHECK(24766, ofs_check != nullptr && ofs_check->property("checked").toBool(), "wizOneFileSystemCheck must start checked");
    QQuickItem* excludes_area = child_item(w, "wizBackupExcludesArea");
    CHECK(24778, excludes_area != nullptr, "wizBackupExcludesArea not found");
    excludes_area->setProperty("text", QStringLiteral("*.tmp\r\n.cache"));
    QQuickItem* save_btn = child_item(w, "wizBackupSaveLaterButton");
    CHECK(24767, save_btn != nullptr && save_btn->isEnabled(), "wizBackupSaveLaterButton not enabled");
    CHECK(24768, click_ui_item(w, save_btn, "wizBackupSaveLaterButton"), "click wizBackupSaveLaterButton failed");
    CHECK(24769, wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 10000), "wizard did not close after save");
    return shot(w, out_path, 24770);
}

// AC-M6-47b-4: switching «Only this file system» off on «Vorlagen» and saving persists `one_file_system = false`.
int vorlagen_save_off_checks(QQuickWindow* w, const QString& /*lang*/, const QString& out_path) {
    wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 5000);
    const QString backup = backup_id_at(w, 0);
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, backup));
    QMetaObject::invokeMethod(w, "openBackupExcludesPage", Q_ARG(QVariant, backup));
    wait_until([&] { return child_item(w, "oneFileSystemCheckbox") != nullptr; }, 5000);
    QQuickItem* box = child_item(w, "oneFileSystemCheckbox");
    CHECK(24771, box != nullptr && box->property("checked").toBool(), "oneFileSystemCheckbox must start checked");
    CHECK(24772, click_ui_item(w, box, "oneFileSystemCheckbox"), "click oneFileSystemCheckbox failed");
    CHECK(24773, !box->property("checked").toBool(), "oneFileSystemCheckbox must uncheck");
    QQuickItem* page = child_item(w, "backupExcludesEditPage");
    CHECK(24774, page != nullptr && page->property("dirty").toBool(), "page must be dirty after toggle");
    CHECK(24775, QMetaObject::invokeMethod(page, "saveForGuard", Q_ARG(QVariant, QVariant())), "saveForGuard failed");
    CHECK(24776, wait_until([&] { return !page->property("dirty").toBool() && !page->property("saving").toBool(); }, 10000), "excludes page did not finish saving");
    return shot(w, out_path, 24777);
}

} // namespace

QString form_problems_in(QQuickItem* root, int& message_count) {
    return form_problems(root, message_count);
}

// Issue #784 (1c, 2a, 2b): verifies active blocking parent-line quick-fix (`dir\n!dir\ndir\n!dir/inner`),
// live lint refresh on `excludeTrashCheckbox`, `ignoreCaseCheckbox`, `addExcludeFolders`, and
// `removeExcludeFolder`, plus Trash/folder no-quick-fix behaviour and punctuation-safe banner text.
int verify_exclude_lint_refresh_and_fixes(QQuickWindow* w, const QString& lang) {
    QQuickItem* excl_page = child_item(w, "backupExcludesEditPage");
    QQuickItem* excl_area = child_item(w, "excludesTextArea");
    QQuickItem* trash_chk = child_item(w, "excludeTrashCheckbox");
    QQuickItem* icase_chk = child_item(w, "ignoreCaseCheckbox");
    QObject* apply_fix = child_object(w, "applyLintSuggestionAction");
    CHECK(28401, excl_page && excl_area && trash_chk && icase_chk && apply_fix,
        "Issue #784: exclude page controls missing");

    auto lint_msg = [&]() -> QQuickItem* {
        return find_visual_item(w, QStringLiteral("excludeLintWarningMessage"));
    };
    auto scroll_to = [&](QQuickItem* target) {
        auto* flick = qobject_cast<QQuickItem*>(excl_page->property("flickable").value<QObject*>());
        auto* content = flick
            ? qobject_cast<QQuickItem*>(flick->property("contentItem").value<QObject*>())
            : nullptr;
        if (!flick || !content || !target) {
            return;
        }
        wait_until([&] {
            const double top = target->mapToItem(content, QPointF(0, 0)).y();
            const double origin_y = flick->property("originY").toDouble();
            const double content_h = flick->property("contentHeight").toDouble();
            const double top_m = flick->property("topMargin").toDouble();
            const double bot_m = flick->property("bottomMargin").toDouble();
            const double min_y = origin_y - top_m;
            const double max_y = std::max(min_y, origin_y + content_h + bot_m - flick->height());
            const double desired = std::clamp(top - flick->height() * 0.4, min_y, max_y);
            flick->setProperty("contentY", desired);
            QCoreApplication::processEvents();
            const double center_y = target->mapToScene(QPointF(0, target->height() * 0.5)).y();
            return center_y >= 40.0 && center_y <= static_cast<double>(w->height()) - 40.0;
        }, 2000);
        settle(w);
    };

    // (2a) Active blocking parent line quick-fix: line 3 rewritten, line 1 untouched.
    excl_area->setProperty("text", QStringLiteral("dir\n!dir\ndir\n!dir/inner"));
    CHECK(28402, wait_until([&] {
        QQuickItem* m = lint_msg();
        return m && m->isVisible() && apply_fix->property("visible").toBool();
    }, 10000), "Issue #784 (2a): warning or quick-fix action missing for dir/!dir/dir/!dir/inner");
    trigger(apply_fix);
    CHECK(28403, wait_until([&] {
        return excl_area->property("text").toString() == QStringLiteral("dir\n!dir\ndir/*\n!dir/inner");
    }, 5000), "Issue #784 (2a): quick-fix must rewrite line 3 to dir/*, not line 1");
    CHECK(28404, wait_until([&] {
        QQuickItem* m = lint_msg();
        return !m || !m->isVisible();
    }, 10000), "Issue #784 (2a): lint warning must clear after rewriting line 3");

    // (1c, 2b) Trash checkbox toggle refreshes lint; Trash warning has no quick-fix button even
    // when parent_rule appears later in excludesText, and keeps ". " inside filename intact.
    const bool trash_initially_on = trash_chk->property("checked").toBool();
    if (trash_initially_on) {
        scroll_to(trash_chk);
        CHECK(28405, click_ui_item(w, trash_chk, "excludeTrashCheckbox (off)"), "uncheck trash failed");
    }
    excl_area->setProperty(
        "text",
        QStringLiteral("!$HOME/.local/share/Trash/files/Dr. Smith.pdf\n!$HOME/.local/share/Trash\n$HOME/.local/share/Trash"));
    CHECK(28406, wait_until([&] {
        QQuickItem* m = lint_msg();
        return !m || !m->isVisible();
    }, 10000), "Issue #784 (1c): no trash warning while excludeTrash is off");
    scroll_to(trash_chk);
    CHECK(28407, click_ui_item(w, trash_chk, "excludeTrashCheckbox (on)"), "check trash failed");
    CHECK(28408, wait_until([&] {
        QQuickItem* m = lint_msg();
        return m && m->isVisible()
            && m->property("text").toString().contains(QStringLiteral("Dr. Smith.pdf"));
    }, 10000), "Issue #784 (1c/2b): toggling excludeTrash on must show Trash warning with Dr. Smith.pdf intact");
    const QString trash_text = lint_msg()->property("text").toString();
    CHECK(28409, !apply_fix->property("visible").toBool(),
        "Issue #784 (1c): Trash-shadowed negation must hide quick-fix button even when parent appears later");
    CHECK(28410,
        !trash_text.contains(QStringLiteral("\u2018\u2019"))
            && !trash_text.contains(QStringLiteral("\u201e\u201c"))
            && !trash_text.contains(QStringLiteral("\u00ab\u00bb"))
            && !trash_text.contains(lang == QLatin1String("de")
                ? QStringLiteral("Verwenden Sie")
                : QStringLiteral("Use \u2018")),
        "Issue #784 (1c): Trash warning text must not contain empty-quote fix suffix");
    scroll_to(trash_chk);
    CHECK(28411, click_ui_item(w, trash_chk, "excludeTrashCheckbox (off again)"), "uncheck trash again failed");
    CHECK(28412, wait_until([&] {
        QQuickItem* m = lint_msg();
        return !m || !m->isVisible();
    }, 10000), "Issue #784 (2b): toggling excludeTrash off must clear Trash warning");
    if (trash_initially_on) {
        scroll_to(trash_chk);
        CHECK(28413, click_ui_item(w, trash_chk, "excludeTrashCheckbox (restore)"), "restore trash failed");
    }

    // (2b) ignoreCaseCheckbox toggle refreshes lint for case-insensitive negation and duplicates.
    const bool icase_initially_on = icase_chk->property("checked").toBool();
    if (icase_initially_on) {
        scroll_to(icase_chk);
        CHECK(28414, click_ui_item(w, icase_chk, "ignoreCaseCheckbox (off)"), "uncheck ignoreCase failed");
    }
    excl_area->setProperty("text", QStringLiteral("dir\n!DIR/inner"));
    CHECK(28415, wait_until([&] {
        QQuickItem* m = lint_msg();
        return !m || !m->isVisible();
    }, 10000), "Issue #784 (2b): dir/!DIR/inner must not warn when ignoreCase is off");
    scroll_to(icase_chk);
    CHECK(28416, click_ui_item(w, icase_chk, "ignoreCaseCheckbox (on)"), "check ignoreCase failed");
    CHECK(28417, wait_until([&] {
        QQuickItem* m = lint_msg();
        return m && m->isVisible() && m->property("text").toString().contains(QStringLiteral("!DIR/inner"));
    }, 10000), "Issue #784 (2b): toggling ignoreCase on must surface !DIR/inner warning");
    scroll_to(icase_chk);
    CHECK(28418, click_ui_item(w, icase_chk, "ignoreCaseCheckbox (off)"), "uncheck ignoreCase failed");
    CHECK(28419, wait_until([&] {
        QQuickItem* m = lint_msg();
        return !m || !m->isVisible();
    }, 10000), "Issue #784 (2b): toggling ignoreCase off must clear !DIR/inner warning");

    excl_area->setProperty("text", QStringLiteral("*.tmp\n*.TMP"));
    CHECK(28420, wait_until([&] {
        QQuickItem* m = lint_msg();
        return !m || !m->isVisible();
    }, 10000), "Issue #784 (2b): *.tmp/*.TMP must not warn when ignoreCase is off");
    scroll_to(icase_chk);
    CHECK(28421, click_ui_item(w, icase_chk, "ignoreCaseCheckbox (on for dup)"), "check ignoreCase dup failed");
    CHECK(28422, wait_until([&] {
        QQuickItem* m = lint_msg();
        return m && m->isVisible() && m->property("text").toString().contains(QStringLiteral("*.TMP"));
    }, 10000), "Issue #784 (2b): toggling ignoreCase on must surface *.TMP duplicate warning");
    scroll_to(icase_chk);
    CHECK(28423, click_ui_item(w, icase_chk, "ignoreCaseCheckbox (off for dup)"), "uncheck ignoreCase dup failed");
    CHECK(28424, wait_until([&] {
        QQuickItem* m = lint_msg();
        return !m || !m->isVisible();
    }, 10000), "Issue #784 (2b): toggling ignoreCase off must clear *.TMP duplicate warning");
    if (icase_initially_on) {
        scroll_to(icase_chk);
        CHECK(28425, click_ui_item(w, icase_chk, "ignoreCaseCheckbox (restore)"), "restore ignoreCase failed");
    }

    // (2b) addExcludeFolders and removeExcludeFolder refresh lint, and folder-rule blocker hides quick-fix.
    excl_area->setProperty(
        "text",
        QStringLiteral("!/tmp/kestic_lint_folder/keep\n!/tmp/kestic_lint_folder\n/tmp/kestic_lint_folder"));
    CHECK(28426, wait_until([&] {
        QQuickItem* m = lint_msg();
        return !m || !m->isVisible();
    }, 10000), "Issue #784 (2b): no folder-blocker warning before addExcludeFolders");
    const QVariantList add_paths = { QStringLiteral("/tmp/kestic_lint_folder") };
    CHECK(28427,
        QMetaObject::invokeMethod(excl_page, "addExcludeFolders", Q_ARG(QVariant, QVariant(add_paths))),
        "Issue #784 (2b): invokeMethod addExcludeFolders failed");
    CHECK(28428, wait_until([&] {
        QQuickItem* m = lint_msg();
        return m && m->isVisible()
            && m->property("text").toString().contains(QStringLiteral("/tmp/kestic_lint_folder"));
    }, 10000), "Issue #784 (2b): addExcludeFolders must refresh lint and show folder-blocker warning");
    CHECK(28429, !apply_fix->property("visible").toBool(),
        "Issue #784 (1c): folder-rule blocker must hide quick-fix button even when parent appears later");
    const QVariantList folders_after_add = excl_page->property("folders").toList();
    const int added_idx = folders_after_add.indexOf(QStringLiteral("/tmp/kestic_lint_folder"));
    CHECK(28430, added_idx >= 0, "Issue #784 (2b): added folder missing from page.folders");
    CHECK(28431,
        QMetaObject::invokeMethod(excl_page, "removeExcludeFolder", Q_ARG(QVariant, QVariant(added_idx))),
        "Issue #784 (2b): invokeMethod removeExcludeFolder failed");
    CHECK(28432, wait_until([&] {
        QQuickItem* m = lint_msg();
        return !m || !m->isVisible();
    }, 10000), "Issue #784 (2b): removeExcludeFolder must refresh lint and clear folder-blocker warning");

    return 0;
}

void run_forms_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, const QString&, const QString&)> kScenarios[] = {
        { "m6-forms-edit-pages", edit_pages_checks },
        { "m6-forms-one-file-system", one_file_system_checks },
        { "m6-forms-preview-mounts", preview_mounts_checks },
        { "m6-forms-preview-excluded-mount", preview_excluded_mount_checks },
        { "m6-forms-repo-in-source", repo_in_source_checks },
        { "m6-forms-run-detail-snapshots", run_detail_snapshots_checks },
        { "m6-forms-run-detail-commands-narrow", run_detail_commands_narrow_checks },
        { "m6-forms-browse-header", browse_header_checks },
        { "m6-forms-copy-snapshot-id", copy_snapshot_id_checks },
        { "m6-forms-s50-snapshots", s50_snapshots_checks },
        { "m6-forms-wizard-mounts", wizard_mounts_checks },
        { "m6-forms-wizard-new-backup-save", wizard_new_backup_save_checks },
        { "m6-forms-vorlagen-save-off", vorlagen_save_off_checks },
    };
    int rc = present_scene_checks(window, scene, lang, out_path);
    if (rc < 0) {
        rc = states_scene_checks(window, scene, lang, out_path);
    }
    if (rc < 0) {
        rc = adopt_scene_checks(window, scene, lang, out_path);
    }
    if (rc < 0) {
        rc = dest_forms_scene_checks(window, scene, lang, out_path);
    }
    if (rc < 0) {
        if (auto* fn = find_scenario(kScenarios, scene)) {
            rc = fn(window, lang, out_path);
        }
    }
    exit_scenario("M6", scene, rc, 14699, *warnings);
}

} // namespace kestic::smoke
