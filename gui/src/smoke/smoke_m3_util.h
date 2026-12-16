// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

#include <QAccessible>

#include "src/smoke/smoke_common.h"

#include <QByteArray>
#include <QDir>
#include <QFile>
#include <QMetaMethod>
#include <QSet>
#include <functional>
#include <memory>

// Shared helpers for the M3 GUI smoke scenarios (`smoke_m3.cpp`, `smoke_m3_editors.cpp`).
// Every scenario returns 0 on success and a unique non-zero code on the first failed
// assertion; one precise condition per assertion (no `||` fallbacks).

namespace kestic::smoke::m3 {

struct Ctx {
    QQuickWindow* window;
    QObject* backend;
    QString out_path;
    QString lang;
};

using ScenarioFn = int (*)(const Ctx&);
using Scenario = ::kestic::smoke::NamedScenario<ScenarioFn>;

/// English or German text depending on the smoke language.
inline QString loc(const QString& lang, const char* en, const char* de) {
    const bool is_de = lang == QLatin1String("de") || lang.startsWith(QLatin1String("de_"));
    return QString::fromUtf8(is_de ? de : en);
}

/// English, standard German, or Swiss/Liechtenstein German text depending on the smoke language.
inline QString loc_variant(const QString& lang, const char* en, const char* de, const char* de_ch) {
    if (lang == QLatin1String("de_CH") || lang == QLatin1String("de_LI")) {
        return QString::fromUtf8(de_ch);
    }
    return loc(lang, en, de);
}

inline int row_by_name(QAbstractItemModel* model, const QString& name) {
    for (int row = 0; row < model->rowCount(); ++row) {
        if (role_value(model, row, "name").toString() == name) {
            return row;
        }
    }
    return -1;
}

/// The accessible name a screen reader gets for `obj` (Qt's accessibility interface, as exported
/// over AT-SPI), falling back to an explicitly attached `Accessible.name`.
inline QString accessible_name(QObject* obj) {
    if (!obj) {
        return QString();
    }
    // Offscreen there is no assistive technology connected: enable Qt's accessibility layer so
    // the interface reports the name AT-SPI would export.
    if (!QAccessible::isActive()) {
        QAccessible::setActive(true);
    }
    if (QAccessibleInterface* iface = QAccessible::queryAccessibleInterface(obj)) {
        const QString name = iface->text(QAccessible::Name);
        if (!name.trimmed().isEmpty()) {
            return name;
        }
    }
    for (QObject* ch : obj->children()) {
        if (ch && QString::fromLatin1(ch->metaObject()->className()).contains(QLatin1String("Accessible"))) {
            const QString candidate = ch->property("name").toString();
            if (!candidate.trimmed().isEmpty()) {
                return candidate;
            }
        }
    }
    return QString();
}

using ::kestic::smoke::objects_named;

inline QObject* object_named(QQuickWindow* window, const char* name) {
    const QList<QObject*> all = objects_named(window, name);
    return all.isEmpty() ? nullptr : all.first();
}

inline QQuickItem* item_named(QQuickWindow* window, const char* name) {
    const QList<QObject*> objects = objects_named(window, name);
    for (QObject* o : objects) {
        if (auto* it = qobject_cast<QQuickItem*>(o)) {
            return it;
        }
    }
    return nullptr;
}

inline int count_visible(QQuickWindow* window, const char* name) {
    int n = 0;
    const QList<QObject*> objects = objects_named(window, name);
    for (QObject* o : objects) {
        auto* it = qobject_cast<QQuickItem*>(o);
        if (it && it->isVisible()) {
            ++n;
        }
    }
    return n;
}

/// Text shown by a (Qt Quick Controls) SpinBox, e.g. «00».
inline QString spin_text(QObject* spin) {
    QObject* content = qvariant_cast<QObject*>(spin->property("contentItem"));
    return content ? content->property("text").toString() : QString();
}

inline int border_width(QObject* rect) {
    QObject* border = qvariant_cast<QObject*>(rect->property("border"));
    return border ? border->property("width").toInt() : -1;
}

inline QString combo_text(QObject* combo, int index) {
    QString text;
    QMetaObject::invokeMethod(
        combo,
        "textAt",
        Qt::DirectConnection,
        Q_RETURN_ARG(QString, text),
        Q_ARG(int, index)
    );
    return text;
}

/// Opens the detail page of backup `bid` and waits until its controls and transition are ready.
[[nodiscard]] inline bool open_backup_detail(QQuickWindow* window, const QString& bid) {
    QMetaObject::invokeMethod(window, "openBackupDetailById", Q_ARG(QVariant, bid));
    return wait_until([&] {
        finish_incubation(window);
        return !pages_moving(window)
            && lookup(window, "backupDetailPage") != nullptr
            && action_button(window, QStringLiteral("detailBackupNowAction")) != nullptr;
    }, 3000);
}

inline QString config_path() {
    return qEnvironmentVariable("XDG_CONFIG_HOME") + QStringLiteral("/kestic/config.toml");
}

inline QByteArray read_config_bytes() {
    QFile f(config_path());
    return f.open(QIODevice::ReadOnly) ? f.readAll() : QByteArray();
}

/// Presses Tab until every object name in `wanted` held keyboard focus (focus item or one
/// of its ancestors). Returns the names that were never focused.
inline QStringList tab_missing(QQuickWindow* window, const QStringList& wanted, int max_steps) {
    QStringList found;
    auto note = [&]() {
        for (QQuickItem* it = window->activeFocusItem(); it; it = it->parentItem()) {
            if (wanted.contains(it->objectName())) {
                if (!found.contains(it->objectName())) {
                    found << it->objectName();
                }
                return;
            }
        }
    };
    note();
    for (int i = 0; i < max_steps && found.size() < wanted.size(); ++i) {
        send_key(window, Qt::Key_Tab, Qt::NoModifier, QStringLiteral("\t"));
        note();
    }
    QStringList missing;
    for (const QString& w : wanted) {
        if (!found.contains(w)) {
            missing << w;
        }
    }
    return missing;
}

/// First control whose accessible name is empty (empty list when all are named).
inline QString first_unnamed(QQuickWindow* window, const QStringList& names) {
    for (const QString& n : names) {
        QQuickItem* it = item_named(window, qPrintable(n));
        if (!it) {
            return n + QStringLiteral(" (missing)");
        }
        if (accessible_name(it).trimmed().isEmpty()) {
            return n;
        }
    }
    return QString();
}

} // namespace kestic::smoke::m3
