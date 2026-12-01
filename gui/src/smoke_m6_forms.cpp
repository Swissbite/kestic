// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S40a smoke scenes: the forms of the edit pages share one column for their labels and fields,
// and messages stand above the form in its full width.

#include "src/smoke_common.h"
#include "src/smoke_helper.h"
#include "src/smoke_m6.h"
#include <QStringList>
#include <QList>
#include <QMetaObject>
#include <QQuickItem>

namespace kestic::smoke {

namespace {

bool is_form(const QQuickItem* item) {
    return QLatin1String(item->metaObject()->className()).contains(QLatin1String("FormLayout"));
}

bool is_message(const QQuickItem* item) {
    return QLatin1String(item->metaObject()->className()).contains(QLatin1String("InlineMessage"));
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

double left_of(const QQuickItem* item) {
    return item->mapToScene(QPointF(0, 0)).x();
}

// What the forms of `page` look like: the messages above and as wide as the first form (b),
// every field of a form inside a `FormLayout` (a), and the fields of all forms at one left edge (a, c).
// Returns what is wrong, or an empty string.
QString form_problems(QQuickItem* page) {
    QList<QQuickItem*> items;
    collect_visual_descendants(page, items);
    QList<QQuickItem*> forms;
    QList<QQuickItem*> messages;
    QList<QQuickItem*> fields;
    for (QQuickItem* it : std::as_const(items)) {
        if (!it->isVisible() || it->width() <= 0.0) {
            continue;
        }
        if (is_form(it)) {
            forms << it;
        } else if (is_message(it)) {
            messages << it;
        } else if (is_field(it)) {
            fields << it;
        }
    }
    if (forms.isEmpty()) {
        return QStringLiteral("no form");
    }
    QStringList problems;
    for (QQuickItem* field : std::as_const(fields)) {
        if (form_above(field) == nullptr) {
            problems << QStringLiteral("(a) the field «%1» is outside a form").arg(field->objectName());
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
    return problems.join(QStringLiteral("; "));
}

// Opens the editor behind `row` and returns what is wrong with its forms; an empty string when
// nothing is, "not opened" when the page did not open.
QString opened_form_problems(QQuickWindow* w, const char* row, const char* page_name) {
    QQuickItem* page = open_backup_editor(w, row, page_name);
    if (page == nullptr) {
        return QStringLiteral("%1 did not open").arg(QLatin1String(page_name));
    }
    (void)w->grabWindow();
    const QString problems = form_problems(page);
    finish_incubation(w);
    return problems.isEmpty() ? QString() : QStringLiteral("%1: %2").arg(QLatin1String(page_name), problems);
}

// AC-M6-40-1 (a) to (c) on the edit pages of a backup that are forms: source, schedule and
// conditions.
int edit_pages_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 5000);
    qputenv("KESTIC_SMOKE_BACKUP_ID", backup_id_at(w, 0).toUtf8());
    const QString source = opened_form_problems(w, "editSourceRow", "backupSourceEditPage");
    CHECK(14601, source.isEmpty(), qPrintable(source));
    const QString schedule = opened_form_problems(w, "editScheduleRow", "backupScheduleEditPage");
    CHECK(14602, schedule.isEmpty(), qPrintable(schedule));
    const QString conditions = opened_form_problems(w, "editConditionsRow", "backupConditionsEditPage");
    CHECK(14603, conditions.isEmpty(), qPrintable(conditions));
    return shot(w, out_path, 14604);
}

} // namespace

void run_forms_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, const QString&, const QString&)> kScenarios[] = {
        { "m6-forms-edit-pages", edit_pages_checks },
    };
    int rc = -1;
    if (auto* fn = find_scenario(kScenarios, scene)) {
        rc = fn(window, lang, out_path);
    }
    exit_scenario("M6", scene, rc, 14699, *warnings);
}

} // namespace kestic::smoke
