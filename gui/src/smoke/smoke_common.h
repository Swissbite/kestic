// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

#include <QAbstractItemModel>
#include <QCoreApplication>
#include <QDate>
#include <QEvent>
#include <QKeyEvent>
#include <QList>
#include <QLocale>
#include <QMetaObject>
#include <QObject>
#include <QPointer>
#include <QQmlApplicationEngine>
#include <QQmlError>
#include <QQuickItem>
#include <QQuickWindow>
#include <QString>
#include <QStringList>
#include <QTimer>
#include <QVariant>
#include <QWindow>
#include <cstddef>
#include <cstdio>
#include <functional>
#include <memory>
#include <vector>

namespace kestic::smoke {

void collect_visual_descendants(QQuickItem* root, QList<QQuickItem*>& out);

QQuickItem* find_visual_item(QQuickWindow* window, const QString& object_name);

// The shown button that Kirigami made for the page action named `action_name` (in the header
// of the page's column or, narrow, in the footer below the page), or nullptr.
QQuickItem* action_button(QQuickWindow* window, const QString& action_name);

void collect_all_qobjects(QObject* root, QList<QObject*>& out);

bool verify_tab_bar_labels(
    QQuickItem* nav_bar,
    int expected_tabs,
    const QStringList& required_labels
);

bool save_screenshot(QQuickWindow* window, const QString& out_path);

QQuickItem* find_visible_item_by_text(
    QQuickItem* root,
    const QStringList& candidate_texts,
    bool button_only = true
);

bool has_visible_text(QQuickItem* root, const QString& needle);

// How long a click waits for its target to become clickable and keep its place.
constexpr int kClickReadyMs = 5000;

// How long the self-checks wait on a target that stays covered.
constexpr int kSelfCheckWaitMs = 150;

// Waits until `item` kept its scene place over the last frames (each frame applies pending
// layout first). Returns how it still moves after `timeout_ms`, or an empty string.
QString wait_settled(QQuickWindow* window, QQuickItem* item, int timeout_ms = kClickReadyMs);

// Waits until a press at the middle of `item` reaches it: the item is visible, enabled, inside
// the window, not clipped, not covered by another item or a modal popup, and kept its scene
// place over the last frames (as `wait_settled`). Returns why it is not
// clickable after `timeout_ms`, naming what covers it, or an empty string.
QString wait_click_ready(QQuickWindow* window, QQuickItem* item, int timeout_ms = kClickReadyMs);

// Clicks the middle of `item` once it is clickable (see `wait_click_ready`): hover, press,
// release. Returns why the press did not reach the item, or an empty string. Prints nothing.
QString click_failure(QQuickWindow* window, QQuickItem* item, int timeout_ms = kClickReadyMs);

// Checks the click helper on a throwaway overlay: a target centred on (0,0) gets the hover and
// two separate clicks, and a click on a covered target fails naming the cover. Returns what
// failed, or an empty string.
QString input_self_check(QQuickWindow* window);

// Checks that a click on a target that is still sliding lands once, where it stopped.
QString moving_target_self_check(QQuickWindow* window);

// Checks that a click on a target outside an open modal popup fails naming the popup.
QString modal_popup_self_check(QQuickWindow* window);

// Checks that a click on a target outside a modal popup that is closing waits until it is gone
// and then lands once, also when a label lies over the target.
QString closing_popup_self_check(QQuickWindow* window);

// Checks that a click on a label lying over a mouse area beside it lands on that mouse area.
QString label_target_self_check(QQuickWindow* window);

bool click_ui_item(QQuickWindow* window, QQuickItem* item, const char* label);

bool enter_text_field(
    QQuickWindow* window,
    QQuickItem* field,
    const QString& text,
    const char* label
);

QString describe_focus_item(QQuickItem* it);

void wait_ms(int ms);

// The model called `name` below `window` (nullptr when there is none).
inline QAbstractItemModel* model_named(QQuickWindow* window, const char* name) {
    return qobject_cast<QAbstractItemModel*>(window->findChild<QObject*>(QString::fromLatin1(name)));
}

// The value of the role called `role` in `row` of `model` (invalid when the role is unknown).
inline QVariant role_value(QAbstractItemModel* model, int row, const char* role) {
    const auto names = model->roleNames();
    for (auto it = names.constBegin(); it != names.constEnd(); ++it) {
        if (it.value() == role) {
            return model->data(model->index(row, 0), it.key());
        }
    }
    return QVariant();
}

// The id in `row` of the model called `model` (empty when the model or the row is missing).
inline QString id_at(QQuickWindow* window, const char* model, const char* id_role, int row) {
    QAbstractItemModel* m = model_named(window, model);
    return (m && row < m->rowCount()) ? role_value(m, row, id_role).toString() : QString();
}

inline QString backup_id_at(QQuickWindow* window, int row) {
    return id_at(window, "backupsModel", "backupId", row);
}

inline QString destination_id_at(QQuickWindow* window, int row) {
    return id_at(window, "destinationsModel", "destinationId", row);
}

inline QString run_id_at(QQuickWindow* window, int row) {
    return id_at(window, "runsModel", "runId", row);
}

// Polls `pred` every 40 ms until it holds or `timeout_ms` has passed; returns its last value.
bool wait_until(const std::function<bool()>& pred, int timeout_ms);

// True while any Kirigami ColumnView in `window` is still animating a page transition.
bool pages_moving(QQuickWindow* window);

// A Popup/Dialog that finished opening (`opened`); false for a null popup.
inline bool is_open(QObject* popup) {
    return popup && popup->property("opened").toBool();
}

// A Popup/Dialog that is gone: not `visible` any more (`opened` implies `visible`, so no popup
// is still on its way out); false for a null popup.
inline bool is_closed(QObject* popup) {
    return popup && !popup->property("visible").toBool();
}

// A local date and time the way the GUI lists it: the short date of the locale and `hhmm`.
inline QString locale_date_time(int year, int month, int day, const QString& hhmm) {
    return QLocale().toString(QDate(year, month, day), QLocale::ShortFormat) + QLatin1Char(' ') + hhmm;
}

// Finishes pending asynchronous QML creations (e.g. ListView cache delegates). Nothing drives
// them between events in an offscreen run. Returns whether none is left.
bool finish_incubation(QQmlEngine* engine);

// Same for the engine that created `window`.
bool finish_incubation(QQuickWindow* window);

// Finishes pending asynchronous QML creations once the event loop has quit, before the engine
// is destroyed. Otherwise a smoke run that exits mid-incubation makes ~QQmlEngine warn on stderr.
void finish_incubation_on_quit(QQmlApplicationEngine& engine);

void send_key(
    QWindow* window,
    int key,
    Qt::KeyboardModifiers mods = Qt::NoModifier,
    const QString& text = QString()
);

QQuickItem* tab_until_object(QQuickWindow* window, const QString& obj_name, int max_steps);

QQuickItem* tab_until_text(QQuickWindow* window, const QString& text_needle, int max_steps);

// Sends one mouse event of `type` (press, release, else a move) at `scene` (window coordinates)
// through QTest, `delta_ms` after the previous one; `button` is the button that changes.
void send_mouse(QWindow* window, QPointF scene, Qt::MouseButton button, QEvent::Type type, int delta_ms);

// Ends the smoke run with a failure: prints `<tag> smoke failed (<code>): <msg>` and quits the event
// loop with `code`.
void smoke_fail(const char* tag, int code, const QString& msg);

// Ends the smoke run successfully. Prints and fails with exit code 3 when `warnings` (optional)
// holds QML warnings, then saves the screenshot of `shot` to `out_path` (optional, exit code 10 on
// failure) and quits with 0.
void smoke_finish(
    const char* tag,
    const QStringList* warnings,
    QQuickWindow* shot = nullptr,
    const QString& out_path = QString()
);

// The child item / object called `name` below `root` (nullptr when there is none).
inline QQuickItem* child_item(QObject* root, const char* name) {
    return root->findChild<QQuickItem*>(QString::fromLatin1(name));
}

inline QObject* child_object(QObject* root, const char* name) {
    return root->findChild<QObject*>(QString::fromLatin1(name));
}

// The visible button below `root` whose text contains one of `texts` ("A|B": UTF-8 alternatives,
// e.g. English and German).
inline QQuickItem* visible_button(QQuickItem* root, const char* texts) {
    return find_visible_item_by_text(root, QString::fromUtf8(texts).split(QLatin1Char('|')));
}

// True once the only backup in `backupsModel` is no longer running and `runsModel` holds a run;
// `*has_error` then tells whether that backup ended with an error.
bool backup_run_finished(QQuickWindow* window, bool* has_error);

// Polls every 200 ms (up to 15 s) until `backup_run_finished`, then calls `on_finished`. Fails the
// smoke with `error_code` when the run ended with an error and with `timeout_code` on timeout.
void poll_backup_run(
    QQuickWindow* window,
    const char* tag,
    int error_code,
    int timeout_code,
    const std::function<void()>& on_finished
);

// One step of a timed smoke scenario: `run` fires `delay_ms` after the previous step.
struct SmokeStep {
    int delay_ms;
    std::function<void()> run;
};

// Runs `steps` in order on `context`'s event loop (a step with delay 0 runs immediately) and
// stops at the first failed step.
void run_steps(QObject* context, std::vector<SmokeStep> steps);

inline QQuickItem* tab_to(QQuickWindow* window, const char* object_name, int max_steps) {
    return tab_until_object(window, QString::fromLatin1(object_name), max_steps);
}

inline QQuickItem* tab_to_text(QQuickWindow* window, const char* text, int max_steps) {
    return tab_until_text(window, QString::fromUtf8(text), max_steps);
}

// Presses Tab the way a user does (`\t` is the text a text area would insert).
inline void press_tab(QWindow* window) {
    send_key(window, Qt::Key_Tab, Qt::NoModifier, QStringLiteral("\t"));
}

// Presses `key`, then waits up to `timeout_ms` until `pred` holds; returns its last value.
inline bool press_until(QWindow* window, int key, const std::function<bool()>& pred, int timeout_ms) {
    send_key(window, key);
    return wait_until(pred, timeout_ms);
}

inline bool tab_to(QWindow* window, const std::function<bool()>& pred, int max_tabs = 16) {
    for (int i = 0; i < max_tabs; ++i) {
        if (pred()) return true;
        press_tab(window);
        if (wait_until(pred, 120)) return true;
    }
    return pred();
}

// Presses Shift+Tab up to `max_tabs` times until `pred` holds; returns its final value.
inline bool backtab_to(QWindow* window, const std::function<bool()>& pred, int max_tabs = 16) {
    for (int i = 0; i < max_tabs; ++i) {
        if (pred()) return true;
        send_key(window, Qt::Key_Backtab, Qt::ShiftModifier);
        if (wait_until(pred, 120)) return true;
    }
    return pred();
}

// Every object called `name` below `window`: the QObject tree plus the visual item tree
// (Repeater delegates and menus are only reachable through one of them).
QList<QObject*> objects_named(QQuickWindow* window, const char* name);

// The first object called `name` below `window` that is a `T` (an item by default; `QObject`
// for any object), from both trees of `objects_named`; nullptr when there is none.
template <typename T = QQuickItem>
T* lookup(QQuickWindow* window, const char* name) {
    const QList<QObject*> objects = objects_named(window, name);
    for (QObject* o : objects) {
        if (auto* t = qobject_cast<T*>(o)) {
            return t;
        }
    }
    return nullptr;
}

// Saves the screenshot of `window` to `path`: 0, or `code` after saying why it failed.
inline int shot(QQuickWindow* window, const QString& path, int code) {
    if (save_screenshot(window, path)) {
        return 0;
    }
    std::fprintf(stderr, "screenshot failed (%d): %s\n", code, qPrintable(path));
    return code;
}

inline void trigger(QObject* action) {
    QMetaObject::invokeMethod(action, "trigger");
}

// Reports a failed check and leaves the calling `void` smoke step.
#define SMOKE_FAIL(tag, code, msg)                                                     \
    do {                                                                               \
        ::kestic::smoke::smoke_fail((tag), (code), QString(msg));                      \
        return;                                                                        \
    } while (0)

// Reports a failed check unless `cond` holds (the message names the failed condition) and leaves
// the calling `void` smoke step.
#define SMOKE_CHECK(tag, code, cond, msg)                                                \
    do {                                                                                 \
        if (!(cond)) {                                                                   \
            SMOKE_FAIL((tag), (code), QString(msg) + QString::fromUtf8(" [" #cond "]")); \
        }                                                                                \
    } while (0)

// N independent checks that share one message; each condition is checked (and named) on its own.
#define SMOKE_CHECK2(tag, code, c1, c2, msg) \
    SMOKE_CHECK(tag, code, c1, msg);         \
    SMOKE_CHECK(tag, code, c2, msg)
#define SMOKE_CHECK3(tag, code, c1, c2, c3, msg) \
    SMOKE_CHECK2(tag, code, c1, c2, msg);        \
    SMOKE_CHECK(tag, code, c3, msg)
#define SMOKE_CHECK4(tag, code, c1, c2, c3, c4, msg) \
    SMOKE_CHECK3(tag, code, c1, c2, c3, msg);        \
    SMOKE_CHECK(tag, code, c4, msg)
#define SMOKE_CHECK5(tag, code, c1, c2, c3, c4, c5, msg) \
    SMOKE_CHECK4(tag, code, c1, c2, c3, c4, msg);        \
    SMOKE_CHECK(tag, code, c5, msg)

// `ptr` exists, then its `visible` / `enabled` property is true (or false for DISABLED): two
// separate checks with one message.
#define SMOKE_CHECK_VISIBLE(tag, code, ptr, msg) SMOKE_CHECK2(tag, code, ptr, (ptr)->property("visible").toBool(), msg)
#define SMOKE_CHECK_ENABLED(tag, code, ptr, msg) SMOKE_CHECK2(tag, code, ptr, (ptr)->property("enabled").toBool(), msg)
#define SMOKE_CHECK_DISABLED(tag, code, ptr, msg) SMOKE_CHECK2(tag, code, ptr, !(ptr)->property("enabled").toBool(), msg)

// `dlg` exists and finished opening / exists and is gone (`is_closed`).
#define SMOKE_CHECK_OPENED(tag, code, dlg, msg) SMOKE_CHECK2(tag, code, dlg, wait_until([&] { return is_open(dlg); }, 1000), msg)
#define SMOKE_CHECK_CLOSED(tag, code, dlg, msg) SMOKE_CHECK(tag, code, is_closed(dlg), msg)

// Clicks `item` (`label` names it in diagnostics) or fails the smoke step.
#define SMOKE_CLICK(tag, code, window, item, label) \
    SMOKE_CHECK(tag, code, click_ui_item((window), (item), label), QStringLiteral("click on '" label "' failed"))

// Types `text` into `field` or fails the smoke step.
#define SMOKE_ENTER_TEXT(tag, code, window, field, text, label) \
    SMOKE_CHECK(tag, code, enter_text_field((window), (field), (text), label), QStringLiteral("entering text into '" label "' failed"))

// Checks of a scenario that returns an int: 0 on success, `code` (unique across all smoke
// sources) on the first failed check. Each prints `<file> check failed (<code>): ...` first.
#define CHECK(code, cond, msg)                                                         \
    do {                                                                               \
        if (!(cond)) {                                                                 \
            std::fprintf(stderr, "%s check failed (%d): %s [%s]\n", __FILE__, (code), (msg), #cond); \
            return (code);                                                             \
        }                                                                              \
    } while (0)

// N independent checks that share one message; each condition is checked (and named) on its own.
#define CHECK2(code, c1, c2, msg) \
    do {                          \
        CHECK(code, c1, msg);     \
        CHECK(code, c2, msg);     \
    } while (0)
#define CHECK3(code, c1, c2, c3, msg) \
    do {                              \
        CHECK2(code, c1, c2, msg);    \
        CHECK(code, c3, msg);         \
    } while (0)
#define CHECK4(code, c1, c2, c3, c4, msg) \
    do {                                  \
        CHECK3(code, c1, c2, c3, msg);    \
        CHECK(code, c4, msg);             \
    } while (0)

// Returns the failure code of a sub-check (a function or lambda that returns 0 or a code).
#define CHECK_RC(expr)                \
    do {                              \
        if (const int rc_ = (expr)) { \
            return rc_;               \
        }                             \
    } while (0)

// `actual` equals / starts with `expected` (both QString-convertible); prints both on failure.
#define CHECK_EQ(code, actual, expected, what)                                         \
    do {                                                                               \
        const QString a_ = (actual);                                                   \
        const QString e_ = (expected);                                                 \
        if (a_ != e_) {                                                                \
            std::fprintf(stderr, "%s check failed (%d): %s: expected '%s' got '%s'\n", \
                __FILE__, (code), (what), qPrintable(e_), qPrintable(a_));             \
            return (code);                                                             \
        }                                                                              \
    } while (0)

#define CHECK_STARTS(code, actual, prefix, what)                                       \
    do {                                                                               \
        const QString a_ = (actual);                                                   \
        const QString e_ = (prefix);                                                   \
        if (!a_.startsWith(e_)) {                                                      \
            std::fprintf(stderr, "%s check failed (%d): %s: expected prefix '%s' got '%s'\n", \
                __FILE__, (code), (what), qPrintable(e_), qPrintable(a_));             \
            return (code);                                                             \
        }                                                                              \
    } while (0)

// One entry of a scenario table: the scenario name the test passes and the function that runs it.
template <typename Fn>
struct NamedScenario {
    const char* name;
    Fn run;
};

// The function of the scenario called `scen` in `table` (nullptr when the table has none).
template <typename Fn, std::size_t N>
Fn find_scenario(const NamedScenario<Fn> (&table)[N], const QString& scen) {
    for (const auto& entry : table) {
        if (scen == QLatin1String(entry.name)) {
            return entry.run;
        }
    }
    return nullptr;
}

// The function of the first table entry whose name is a prefix of `scen` (nullptr when none).
template <typename Fn, std::size_t N>
Fn find_scenario_by_prefix(const NamedScenario<Fn> (&table)[N], const QString& scen) {
    for (const auto& entry : table) {
        if (scen.startsWith(QLatin1String(entry.name))) {
            return entry.run;
        }
    }
    return nullptr;
}

// Ends a scenario that returned `rc`: exit `rc` when it failed, 3 when QML warned, else 0.
// `rc` -1 means no table knew `scen` (exit code `unknown_code`).
void exit_scenario(const char* tag, const QString& scen, int rc, int unknown_code, const QStringList& warnings);

// Scene-coordinate geometry of `item`.
inline QRectF scene_rect(const QQuickItem* item) {
    return item->mapRectToScene(QRectF(0.0, 0.0, item->width(), item->height()));
}

inline double scene_x(const QQuickItem* item) {
    return item->mapToScene(QPointF(0.0, 0.0)).x();
}

inline double scene_y(const QQuickItem* item) {
    return item->mapToScene(QPointF(0.0, 0.0)).y();
}

// The page stack of `w` and its pages.
inline QObject* page_stack(QQuickWindow* w) {
    return w->property("pageStack").value<QObject*>();
}

inline int stack_depth(QQuickWindow* w) {
    QObject* stack = page_stack(w);
    return stack ? stack->property("depth").toInt() : -1;
}

QQuickItem* page_at(QQuickWindow* w, int index);

inline QQuickItem* top_page(QQuickWindow* w) {
    return page_at(w, stack_depth(w) - 1);
}

// Waits until the pages stand still and every page asked for exists.
void settle_pages(QQuickWindow* w);

// Shows tab `tab` of `w` and waits until the transition settles.
void switch_tab(QQuickWindow* w, int tab);

// The visible item called `name` below `w` (nullptr when there is none or it is hidden).
QQuickItem* visible_item(QQuickWindow* w, const char* name);

// The visible button in `dialog`'s footer matching `texts` ("A|B" alternatives), or nullptr.
inline QQuickItem* dialog_button(QObject* dialog, const char* texts) {
    auto* footer = dialog->property("footer").value<QQuickItem*>();
    return footer ? visible_button(footer, texts) : nullptr;
}

// All visible top-level QQuickWindows of the application.
QList<QQuickWindow*> visible_windows();

// Whether `item` is `ancestor` or lies below it in the visual item tree.
inline bool lies_in(const QQuickItem* item, const QQuickItem* ancestor) {
    for (const QQuickItem* it = item; it; it = it->parentItem()) {
        if (it == ancestor) {
            return true;
        }
    }
    return false;
}

// Whether `w`'s active focus item is `item` or lies inside it.
inline bool holds_focus(QQuickWindow* w, const QQuickItem* item) {
    return w && lies_in(w->activeFocusItem(), item);
}

inline QString focus_name(QQuickWindow* w) {
    return describe_focus_item(w->activeFocusItem());
}

// The index of the row of `list` that holds the keyboard focus; -1 when the focus is elsewhere.
int focused_row_of(QQuickWindow* w, QQuickItem* list);

// The row of `id` (role `id_role`) in the model `model_name`, or -1.
int model_row(QQuickWindow* w, const char* model_name, const char* id_role, const QString& id);

// `expr` evaluated in the QML context of `obj`, with `obj` as its scope.
QVariant eval_qml(QObject* obj, const QString& expr);

// `Kirigami.Units.largeSpacing` in `w`'s QML context.
qreal large_spacing(QQuickWindow* w);

// Opens the settings window from `w`, waits until it is visible and incubated (and, if
// `wait_item` is set, until that item has non-zero height).
QQuickWindow* open_settings(QQuickWindow* w, const char* wait_item = nullptr);

// Whether the add-destination wizard is closed and deleted.
bool wizard_closed(QQuickWindow* w);

// The objects below `w` (object and item tree) with a QString property containing `secret`,
// as «objectName.property».
QStringList secret_holders(QQuickWindow* w, const QString& secret);

void run_m2_smoke_scenario(
    QQmlApplicationEngine& engine,
    QQuickWindow* window,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& scen,
    const QString& out_path,
    const QString& lang
);

void run_m8_s551_smoke_scenario(
    QQuickWindow* window,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang
);

void run_m5_smoke_scenario(
    QQmlApplicationEngine& engine,
    QQuickWindow* window,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& scen,
    const QString& out_path,
    const QString& lang
);

void run_m3_smoke_scenario(
    QQmlApplicationEngine& engine,
    QQuickWindow* window,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& scen,
    const QString& out_path,
    const QString& lang
);

void run_m4_smoke_scenario(
    QQmlApplicationEngine& engine,
    QQuickWindow* window,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& scen,
    const QString& out_path,
    const QString& lang
);

} // namespace kestic::smoke
