// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Helpers of the M6-S41 smoke scenes: what a screen reader gets from the window (names,
// descriptions, roles and states of the accessibility tree) and the way to the pages and
// dialogs the scenes look at. The scenes are in smoke_m6_a11y.cpp and smoke_m6_a11y_dialogs.cpp.

#pragma once

#include "src/smoke/smoke_common.h"
#include <QAccessible>
#include <QQuickWindow>
#include <QString>
#include <QStringList>
#include <memory>

namespace kestic::smoke::a11y {

// The text of kind `kind` a screen reader gets for `obj` (empty without an interface).
QString text_of(QObject* obj, QAccessible::Text kind);

inline QString name_of(QObject* obj) {
    return text_of(obj, QAccessible::Name);
}

inline QString description_of(QObject* obj) {
    return text_of(obj, QAccessible::Description);
}

QAccessible::Role role_of(QObject* obj);

QAccessible::State state_of(QObject* obj);

// One control of the accessibility tree that a user can activate.
struct Control {
    QObject* object;
    QQuickItem* item;
    QAccessible::Role role;
    QString name;
};

// Every enabled control the window shows and a user can activate (buttons, check and radio
// buttons, tabs, menu items, combo boxes, links and list rows), in tree order.
QList<Control> shown_controls(QQuickWindow* window);

// The controls of `window` whose accessible name lacks their visible text, each as
// «"<name>" lacks "<text>"» prefixed with `where`.
QStringList names_without_text(QQuickWindow* window, const QString& where);

// The accessible names shown twice in `window`, each prefixed with `where`.
QStringList names_shown_twice(QQuickWindow* window, const QString& where);

using ::kestic::smoke::page_at;
using ::kestic::smoke::page_stack;
using ::kestic::smoke::stack_depth;
using ::kestic::smoke::switch_tab;
using ::kestic::smoke::top_page;

// Waits until the pages stand still and are laid out.
void settle(QQuickWindow* w);

// Calls the function `fn` of the main window with `args` and waits for the pages.
void call(QQuickWindow* w, const char* fn, const QVariantList& args = {});

// The id of the backup or destination called `name` in its list model (empty when missing).
QString backup_id(QQuickWindow* w, const QString& name);
QString destination_id(QQuickWindow* w, const QString& name);

// The object that has the active focus, or nullptr.
QQuickItem* focused(QQuickWindow* w);

// Whether `item` is `ancestor` or lies below it in the item tree (popups count with their
// popup item).
bool inside(QQuickItem* item, QObject* ancestor);

// The texts announced through `Accessible.announce` since `start_capture` (oldest first).
void start_capture();
QStringList announcements();

struct MvpScreen {
    QString label;
    std::function<bool()> open;
};

// Closes secondary top-level windows (e.g. Settings, About) leaving only `main_w`.
void close_extra_windows(QQuickWindow* main_w);

// Every MVP screen opened against a rig containing backup `home` and destination `nas`.
QList<MvpScreen> all_mvp_screens(QQuickWindow* w, const QString& home, const QString& nas);

} // namespace kestic::smoke::a11y

namespace kestic::smoke {

// AC-M6-41-1 to -3, -6, -8 and -10: the scenes `m6-a11y-pages-suite` (covering names, progress
// bars and unique names), `m6-a11y-rows`, `m6-a11y-detail-focus`, `m6-a11y-choices` and
// `m6-a11y-announce`.
int run_a11y_page_scene(QQuickWindow* window, QObject* backend, const QString& scene, const QString& out_path,
    const QString& lang);

// AC-M6-41-4, -5, -7 and -9: the scenes `m6-a11y-dialogs`, `m6-a11y-escape`,
// `m6-a11y-restore` and `m6-a11y-field-errors`.
int run_a11y_dialog_scene(QQuickWindow* window, QObject* backend, const QString& scene, const QString& out_path,
    const QString& lang);

// Dispatches the `m6-a11y-*` scenes.
void run_a11y_scene(QQuickWindow* window, QObject* backend, const QString& scene,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path, const QString& lang);

// M6-S09: destructive actions, remove-from-Kestic, Tab focus chain, and Accessible.name.
void run_m6_s09_scene(QQuickWindow* window, QObject* backend, const QString& scene,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path, const QString& lang);

} // namespace kestic::smoke
