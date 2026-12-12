// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// Shared helpers and sub-file lookup declarations for M5 GUI smoke scenarios.

#include "src/smoke/smoke_m3_util.h"
#include <QCoreApplication>
#include <QPointF>

namespace kestic::smoke {

namespace m5 {

inline double scene_y(QQuickItem* item) {
    return item->mapToScene(QPointF(0, 0)).y();
}

// Sets the text of the field `name`; returns false when it is missing.
inline bool set_text(QQuickWindow* w, const char* name, const QString& text) {
    QQuickItem* field = lookup(w, name);
    if (!field) {
        return false;
    }
    field->setProperty("text", text);
    QCoreApplication::processEvents();
    return true;
}

} // namespace m5

m3::ScenarioFn find_m5_destinations_scenario(const QString& scen);
m3::ScenarioFn find_m5_restic_install_scenario(const QString& scen);

} // namespace kestic::smoke
