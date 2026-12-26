// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Helpers of the M6 smoke scenes that measure whether the window waits for the daemon.

#pragma once

#include "src/smoke/smoke_common.h"
#include <QElapsedTimer>
#include <QFile>
#include <QQuickWindow>
#include <QTimer>
#include <chrono>
#include <ctime>
#include <functional>
#include <memory>

namespace kestic::smoke {

inline qint64 thread_cpu_ms() {
    struct timespec ts {};
    clock_gettime(CLOCK_THREAD_CPUTIME_ID, &ts);
    return static_cast<qint64>(ts.tv_sec) * 1000 + ts.tv_nsec / 1000000;
}

// Largest non-CPU pause of the main thread (ms) between ticks of a 20 ms timer, until `stop`
// is set. Subtracting the thread's own CPU time keeps QML layout/rendering work from looking like
// a blocking wait on the daemon, while any synchronous D-Bus/sleep wait still counts in full.
inline std::shared_ptr<qint64> watch_main_thread_gaps(QQuickWindow* window, const std::shared_ptr<bool>& stop) {
    auto largest = std::make_shared<qint64>(0);
    auto since_tick = std::make_shared<QElapsedTimer>();
    since_tick->start();
    auto last_cpu = std::make_shared<qint64>(thread_cpu_ms());
    auto* ticker = new QTimer(window);
    QObject::connect(ticker, &QTimer::timeout, window, [=]() {
        const qint64 gap = since_tick->restart();
        const qint64 now_cpu = thread_cpu_ms();
        const qint64 cpu_delta = now_cpu - *last_cpu;
        *last_cpu = now_cpu;
        const qint64 wait_gap = std::max<qint64>(0, gap - cpu_delta);
        *largest = std::max(*largest, wait_gap);
        if (*stop) {
            ticker->stop();
        }
    });
    ticker->setTimerType(Qt::PreciseTimer);
    ticker->start(std::chrono::milliseconds(20));
    return largest;
}

// Polls `done` every 50 ms for at most `limit_ms`; then `finish` runs, or the scene fails at
// `(file, line)` with `what`.
inline void wait_then_at(QQuickWindow* window, int limit_ms, const char* file, int line, const QString& what,
    const std::function<bool()>& done, const std::function<void()>& finish) {
    auto waited = std::make_shared<QElapsedTimer>();
    waited->start();
    auto* poll = new QTimer(window);
    QObject::connect(poll, &QTimer::timeout, window, [=]() {
        if (done()) {
            poll->stop();
            finish();
        } else if (waited->elapsed() > limit_ms) {
            poll->stop();
            smoke_fail_at("M6", file, line, what);
        }
    });
    poll->start(std::chrono::milliseconds(50));
}

#define wait_then(window, limit_ms, ...) \
    ::kestic::smoke::wait_then_at((window), (limit_ms), __FILE__, __LINE__, __VA_ARGS__)

// Calls `method` on the backend and fails the scene unless it returns a request id (> 0) within
// 100 ms (AC-M6-33-1 (a)).
inline bool requests_at_once_at(const char* file, int line, const char* method, const std::function<int()>& call) {
    QElapsedTimer took;
    took.start();
    const int request = call();
    const qint64 ms = took.elapsed();
    if (request <= 0) {
        smoke_fail_at("M6", file, line, QStringLiteral("%1 returned no request").arg(QLatin1String(method)));
        return false;
    }
    if (ms >= 100) {
        smoke_fail_at("M6", file, line, QStringLiteral("(a) %1 kept the main thread for %2 ms").arg(QLatin1String(method)).arg(ms));
        return false;
    }
    return true;
}

#define requests_at_once(method, ...) \
    ::kestic::smoke::requests_at_once_at(__FILE__, __LINE__, (method), __VA_ARGS__)

// Waits until the connection test of the form `prefix` (its «Testing the connection…» line) has
// answered, at most `limit_ms`.
inline bool wait_for_connection_test(QQuickWindow* window, const QString& prefix, int limit_ms = 30000) {
    const QByteArray name = (prefix + QStringLiteral("TestingMessage")).toUtf8();
    return wait_until([&] {
        QQuickItem* testing = child_item(window, name.constData());
        return !testing || !testing->isVisible();
    }, limit_ms);
}

// Creates the QML object `source` in the context of the main window.
QObject* create_in_window(QQuickWindow* window, const char* source);

// AC-M6-33-1, -3, -4, -5 and M6-S11 async daemon smoke scenes (in smoke_m6_async.cpp);
// returns true if `scen` was handled.
bool run_m6_async_scene(
    QQuickWindow* window,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& scen,
    const QString& out_path,
    const QString& lang,
    qint64 since_load_ms
);

// AC-M6-33-1 with every daemon reply late: the previews, exclude helpers, source checks,
// connection test, restic source and snapshot queries.
void run_slow_queries_scene(QQuickWindow* window, QObject* backend,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path);

// AC-M6-33-1 with every daemon reply late: answers that arrive after the window moved on.
void run_slow_stale_scene(QQuickWindow* window, QObject* backend,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path);

// AC-M6-18-2: a login in the address of the REST form, in «Add Destination» and on the edit page.
void run_rest_login_scene(QQuickWindow* window, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang);

// AC-M6-19-2: a `..` folder in the path of the SFTP form, in «Add Destination» and on the edit
// page.
void run_sftp_parent_scene(QQuickWindow* window, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang);

// AC-M6-30-1, -2, -5, -6: the scenes `m6-form-edges`, `m6-form-result`, `m6-form-variables`
// and `m6-form-host-key` of the destination forms; AC-M6-31-1, -2: the scenes
// `m6-form-folder-drive` and `m6-form-folder-current` of the folder dialogs.
void run_form_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang);

// Failure codes of `open_sftp_form_and_test`, in the order of its steps.
struct SftpFormCodes {
    int env;
    int card;
    int click_card;
    int next;
    int click_next;
    int form;
    int test;
    int click_test;
};

// Opens «Add Destination», fills the SFTP form from `KESTIC_SMOKE_SFTP_PORT`, `_USER` and `_PATH`
// with the host 127.0.0.1 and clicks «Test Connection» (in smoke_m6_host_key.cpp).
int open_sftp_form_and_test(QQuickWindow* w, const SftpFormCodes& fc);

// AC-M6-62-5: the scene `m6-host-key-replace` of a changed SFTP host key (in
// smoke_m6_host_key.cpp).
void run_host_key_replace_scene(QQuickWindow* window, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang);

// Scrolls the page `page_name` so that `item` is in view.
void show_on_page(QQuickWindow* w, const char* page_name, QQuickItem* item);

// The other screenshot of a scene: `out_path` with `from` replaced by `to`.
QString other_shot(const QString& out_path, const char* from, const char* to);

// Opens the editor behind the row `row_name` of the detail page of the backup
// `KESTIC_SMOKE_BACKUP_ID`, like a user would, and waits until `page_name` stands still.
QQuickItem* open_backup_editor(QQuickWindow* w, const char* row_name, const char* page_name);

// AC-M6-29-1, -3 to -5: the scenes `m6-timeline-example` and `m6-timeline-preview` of the
// retention timeline (in smoke_m6_retention.cpp).
void run_timeline_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang);

// AC-M6-28-1 to -5: the scenes `m6-retention-table`, `m6-retention-narrow`,
// `m6-retention-between`, `m6-retention-tab`, `m6-edit-pages-height` and `m6-window-size` of
// the edit pages and the window size (in smoke_m6_layout.cpp).
void run_layout_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang);

// The scene `m6-qt-animation-race` (in smoke_m6_states.cpp): Qt prints the line of its
// animation clock race, which the smoke harness ignores.
void run_qt_animation_race_scene(QQuickWindow* window, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path);

// M6-S49b: the scene `m6-49-show-command` (in smoke_m6_states.cpp).
void run_m6_49_show_command_scene(QQuickWindow* window, QObject* backend,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path, const QString& lang);

// AC-M6-26-1: the scene `m6-keys-close` (in smoke_m6_keys.cpp).
void run_close_keys_scene(QQuickWindow* window, QObject* backend, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path);

// AC-M6-25-1: the scene `m6-close-hint` (in smoke_m6_keys.cpp).
void run_close_hint_scene(QQuickWindow* window, QObject* backend, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path);

// AC-M6-26-2 to -7: the scenes `m6-keys-nav`, `m6-keys-back`, `m6-keys-rename-detail`,
// `m6-keys-rename-row`, `m6-keys-find` and `m6-keys-menus` of the keys and menus of the main
// window (in smoke_m6_keys.cpp).
void run_notify_details_scene(QQuickWindow* window, QObject* backend, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path);

void run_keys_scene(QQuickWindow* window, QObject* backend, const QString& scene,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path, const QString& lang);

// AC-M6-39-1 to -4: the scenes `m6-header-wide`, `m6-header-empty`, `m6-header-narrow`,
// `m6-header-backup-now` and `m6-header-browse` of the page actions; AC-M6-43-1 to -5: the scenes
// `m6-overview-last-safe`, `m6-overview-manual-hint`, `m6-overview-reasons` and
// `m6-overview-start-all` of the Overview; AC-M6-42-1: `m6-overview-snapshot-missing` (in
// smoke_m6_header.cpp).
void run_header_scene(QQuickWindow* window, QObject* backend, const QString& scene,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path, const QString& lang);

// AC-M6-27-1, -2 and AC-M6-40-12: Settings links and notification switches (in
// smoke_m6_logs_notify.cpp).
void run_settings_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang);

// AC-M6-12-1 to -6: run-detail log view and clean-up result table (in smoke_m6_logs_notify.cpp).
void run_log_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang);

// AC-M7-510-1, -2: log JSON and dark error contrast (in smoke_m6_states.cpp).
void run_m6_log_json_dark_scene(QQuickWindow* window, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang);

// What is wrong with the forms and messages below `root` (AC-M6-40-1 (a) to (c)); empty when
// nothing is. `message_count` receives how many messages `root` holds.
QString form_problems_in(QQuickItem* root, int& message_count);

// AC-M6-40-2 to -4, -10: the scenes `m6-forms-rows`, `m6-forms-headings`, `m6-forms-messages` and
// `m6-forms-findings` (in smoke_m6_present.cpp); -1 for another scene.
int present_scene_checks(QQuickWindow* w, const QString& scene, const QString& lang, const QString& out_path);

// AC-M6-40-5, -6 (b), (c): the scenes `m6-forms-empty-start`, `m6-forms-empty-snapshots`,
// `m6-forms-empty-filter` and `m6-forms-emblem-margins` (in smoke_m6_states.cpp); -1 for another
// scene.
int states_scene_checks(QQuickWindow* w, const QString& scene, const QString& lang, const QString& out_path);

// AC-M6-05-3, -4, -10 and adopt busy-indicator scenes (in smoke_m6_adopt.cpp); -1 for another scene.
int adopt_scene_checks(QQuickWindow* w, const QString& scene, const QString& lang, const QString& out_path);

// AC-M6-38-2, AC-M6-51-1, AC-M6-60-2 and #366 destination form scenes (in smoke_m6_dest_forms.cpp);
// -1 for another scene.
int dest_forms_scene_checks(QQuickWindow* w, const QString& scene, const QString& lang, const QString& out_path);

// AC-M6-40-1, M6-S46, M6-S47, M6-S50 and `m6-forms-*` dispatch (in smoke_m6_backup_forms.cpp).
void run_forms_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang);

// Waits until the message `item` has finished appearing (Kirigami fades it in) and stands still.
void wait_message_shown(QQuickWindow* w, QQuickItem* item);

// AC-M6-03-3, -4: «Renew Kit…» asks first, «Cancel» and Escape change nothing, and the new kit
// carries the warning for its file (in smoke_m6_kit_renew.cpp).
int kit_renew_cancel_checks(QQuickWindow* w, const QString& lang, const QString& out_path);

// A renewal whose old key cannot be removed: the result says so, the page offers to invalidate
// the old kit and holds back renewing until it is gone (in smoke_m6_kit_renew.cpp).
int kit_renew_kept_checks(QQuickWindow* w, const QString& lang, const QString& out_path);

// Busy-indicator checks for Save Destination on the kit step and Activate Kit on RecoveryKitPage
// (in smoke_m6_kit_renew.cpp).
int check_wizard_kit_submitting(QQuickWindow* w, QObject* wizard, QQuickItem* next,
    const QString& lang, const QString& out_path);
int check_kit_page_activating(QQuickWindow* w, QQuickItem* activate,
    const QString& lang, const QString& out_path);
int kit_removable_media_checks(QQuickWindow* w, const QString& lang, const QString& out_path);
int change_password_checks(QQuickWindow* w, const QString& lang, const QString& out_path);

// M6-S01 onboarding wizard scenes (in smoke_m6_onboarding.cpp); -1 for another scene.
int onboarding_scene_checks(QQuickWindow* w, const QString& scene, const QString& lang, const QString& out_path);

// AC-M6-02-8 and the kit step of «Add Destination»: the scenes `m6-kit-flow` and `m6-kit-failure`,
// the renewal scenes `m6-kit-renew-cancel` and `m6-kit-renew-kept`, and the overview hint scenes
// `m6-kit-hint`, `m6-kit-hint-later`, `m6-kit-hint-close` and `m6-kit-hint-blocked`, and the summary
// of a connected repository `m6-kit-connect-summary` (in smoke_m6_kit.cpp).
void run_kit_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang);

// M6-S06c connect wizard, tray restore, key removal dialog and read-only destination UI (in smoke_m6_connect.cpp).
void run_connect_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang);

// Creates a hold-gate file read by `DelayedDaemon::start_gated` while a busy-state check runs,
// and removes it on `release()` or scope exit so the in-flight D-Bus call finishes cleanly.
struct HoldGate {
    QString path;
    explicit HoldGate(const QString& p) : path(p) {
        if (!path.isEmpty()) {
            QFile f(path);
            if (f.open(QIODevice::WriteOnly)) {
                f.write("hold");
            }
        }
    }
    void release() {
        if (!path.isEmpty()) {
            QFile::remove(path);
            path.clear();
        }
    }
    ~HoldGate() { release(); }
};

// Dispatches an `m6-*` smoke scenario.
void run_m6_smoke_scenario(
    QQuickWindow* window,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& scen,
    const QString& out_path,
    const QString& lang,
    qint64 since_load_ms
);

void run_m7_s385_delete_snapshots_scene(
    QQuickWindow* w,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m8_s577_hide_actions_scene(
    QQuickWindow* w,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m8_s574_snapshots_preview_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m9_s708_usb_plugin_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m7_700_history_maintenance_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m7_700_active_log_autofollow_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m7_701_stale_state_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m7_701_offline_drive_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m7_701_tray_toggle_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m7_701_issue_732_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m8_s552_mount_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m8_s547_cleanup_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m7_s573_unify_snapshots_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m7_s579_restore_placeholder_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m7_s579_check_overview_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m7_s579_select_one_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m8_s556_view_last_run_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m8_s555_unreachable_refresh_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m8_s661_cross_tab_transition_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m15_747_run_maintenance_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m15_787_tooltip_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m9_478_kit_test_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

void run_m9_478_kit_reminder_scene(
    QQuickWindow* w,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang);

int verify_exclude_lint_refresh_and_fixes(QQuickWindow* w, const QString& lang);

} // namespace kestic::smoke
