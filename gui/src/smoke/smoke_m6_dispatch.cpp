// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6/M7 GUI smoke dispatcher: routes `m6-*` and `m7-s385-*` scenarios to their area files.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_layout_invariants.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"

namespace kestic::smoke {

void run_m6_smoke_scenario(
    QQuickWindow* window,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& scen,
    const QString& out_path,
    const QString& lang,
    qint64 since_load_ms
) {
    if (run_m6_async_scene(window, backend, warnings, scen, out_path, lang, since_load_ms)) {
        return;
    }
    using Fn = void (*)(QQuickWindow*, QObject*, const std::shared_ptr<QStringList>&, const QString&, const QString&, qint64);
    static const NamedScenario<Fn> kM6Scenarios[] = {
        { "m6-slow-stale", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_slow_stale_scene(w, b, warn, out);
        } },
        { "m6-slow-queries", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_slow_queries_scene(w, b, warn, out);
        } },
        { "m6-rest-login", [](QQuickWindow* w, QObject*, const auto& warn, const QString& out, const QString& l, qint64) {
            run_rest_login_scene(w, warn, out, l);
        } },
        { "m6-sftp-parent", [](QQuickWindow* w, QObject*, const auto& warn, const QString& out, const QString& l, qint64) {
            run_sftp_parent_scene(w, warn, out, l);
        } },
        { "m6-host-key-replace", [](QQuickWindow* w, QObject*, const auto& warn, const QString& out, const QString& l, qint64) {
            run_host_key_replace_scene(w, warn, out, l);
        } },
        { "m6-keys-close", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_close_keys_scene(w, b, warn, out);
        } },
        { "m6-close-hint", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_close_hint_scene(w, b, warn, out);
        } },
        { "m6-qt-animation-race", [](QQuickWindow* w, QObject*, const auto& warn, const QString& out, const QString&, qint64) {
            run_qt_animation_race_scene(w, warn, out);
        } },
        { "m6-notify-details", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_notify_details_scene(w, b, warn, out);
        } },
        { "m6-49-show-command", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m6_49_show_command_scene(w, b, warn, out, l);
        } },
        { "m7-s385-delete-snapshots", [](QQuickWindow* w, QObject*, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m7_s385_delete_snapshots_scene(w, warn, out, l);
        } },
        { "m8-s577-hide-actions", [](QQuickWindow* w, QObject*, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m8_s577_hide_actions_scene(w, warn, out, l);
        } },
        { "m8-s574-snapshots-preview", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m8_s574_snapshots_preview_scene(w, b, warn, out, l);
        } },
        { "m9-s708-usb-plugin", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m9_s708_usb_plugin_scene(w, b, warn, out, l);
        } },
        { "m7-700-history-maintenance", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m7_700_history_maintenance_scene(w, b, warn, out, l);
        } },
        { "m7-700-active-log-autofollow", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m7_700_active_log_autofollow_scene(w, b, warn, out, l);
        } },
        { "m7-701-stale-state", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m7_701_stale_state_scene(w, b, warn, out, l);
        } },
        { "m7-701-offline-drive", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m7_701_offline_drive_scene(w, b, warn, out, l);
        } },
        { "m7-701-tray-toggle", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m7_701_tray_toggle_scene(w, b, warn, out, l);
        } },
        { "m7-701-issue-732", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m7_701_issue_732_scene(w, b, warn, out, l);
        } },
        { "m8-s552-mount", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m8_s552_mount_scene(w, b, warn, out, l);
        } },
        { "m8-s547-cleanup", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m8_s547_cleanup_scene(w, b, warn, out, l);
        } },
        { "m9-478-kit-test", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m9_478_kit_test_scene(w, b, warn, out, l);
        } },
        { "m9-478-kit-reminder", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m9_478_kit_reminder_scene(w, b, warn, out, l);
        } },
        { "m7-s573-unify-snapshots", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m7_s573_unify_snapshots_scene(w, b, warn, out, l);
        } },
        { "m7-s579-restore-placeholder", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m7_s579_restore_placeholder_scene(w, b, warn, out, l);
        } },
        { "m7-s579-check-overview", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m7_s579_check_overview_scene(w, b, warn, out, l);
        } },
        { "m7-s579-select-one", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m7_s579_select_one_scene(w, b, warn, out, l);
        } },
        { "m8-s556-view-last-run", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m8_s556_view_last_run_scene(w, b, warn, out, l);
        } },
        { "m15-747-run-maintenance", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m15_747_run_maintenance_scene(w, b, warn, out, l);
        } },
        { "m15-787-tooltip", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m15_787_tooltip_scene(w, b, warn, out, l);
        } },
        { "m19-844-update-password", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m19_844_update_password_scene(w, b, warn, out, l);
        } },
        { "m8-s555-unreachable-refresh", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m8_s555_unreachable_refresh_scene(w, b, warn, out, l);
        } },
        { "m8-s661-cross-tab-transition", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m8_s661_cross_tab_transition_scene(w, b, warn, out, l);
        } },
        { "m6-log-json-dark", [](QQuickWindow* w, QObject*, const auto& warn, const QString& out, const QString& l, qint64) {
            run_m6_log_json_dark_scene(w, warn, out, l);
        } },
    };
    using PrefixFn = void (*)(QQuickWindow*, const QString&, const std::shared_ptr<QStringList>&, const QString&, const QString&);
    static const NamedScenario<PrefixFn> kM6Prefixes[] = {
        { "m6-form-", [](QQuickWindow* w, const QString& s, const auto& warn, const QString& out, const QString& l) {
            run_form_scene(w, s, warn, out, l);
        } },
        { "m6-retention-", [](QQuickWindow* w, const QString& s, const auto& warn, const QString& out, const QString& l) {
            run_layout_scene(w, s, warn, out, l);
        } },
        { "m6-edit-pages-", [](QQuickWindow* w, const QString& s, const auto& warn, const QString& out, const QString& l) {
            run_layout_scene(w, s, warn, out, l);
        } },
        { "m6-window-", [](QQuickWindow* w, const QString& s, const auto& warn, const QString& out, const QString& l) {
            run_layout_scene(w, s, warn, out, l);
        } },
        { "m6-timeline-", [](QQuickWindow* w, const QString& s, const auto& warn, const QString& out, const QString& l) {
            run_timeline_scene(w, s, warn, out, l);
        } },
        { "m6-s64-", [](QQuickWindow* w, const QString& s, const auto& warn, const QString& out, const QString& l) {
            run_timeline_scene(w, s, warn, out, l);
        } },
        { "m6-settings-", [](QQuickWindow* w, const QString& s, const auto& warn, const QString& out, const QString& l) {
            run_settings_scene(w, s, warn, out, l);
        } },
        { "m6-forms-", [](QQuickWindow* w, const QString& s, const auto& warn, const QString& out, const QString& l) {
            run_forms_scene(w, s, warn, out, l);
        } },
        { "m6-kit-", [](QQuickWindow* w, const QString& s, const auto& warn, const QString& out, const QString& l) {
            run_kit_scene(w, s, warn, out, l);
        } },
        { "m6-connect-", [](QQuickWindow* w, const QString& s, const auto& warn, const QString& out, const QString& l) {
            run_connect_scene(w, s, warn, out, l);
        } },
        { "m6-log-", [](QQuickWindow* w, const QString& s, const auto& warn, const QString& out, const QString& l) {
            run_log_scene(w, s, warn, out, l);
        } },
    };
    if (auto* fn = find_scenario(kM6Scenarios, scen)) {
        fn(window, backend, warnings, out_path, lang, since_load_ms);
    } else if (scen.startsWith(QLatin1String("m6-keys-"))) {
        run_keys_scene(window, backend, scen, warnings, out_path, lang);
    } else if (scen.startsWith(QLatin1String("m6-header-")) || scen.startsWith(QLatin1String("m6-overview-"))) {
        run_header_scene(window, backend, scen, warnings, out_path, lang);
    } else if (scen.startsWith(QLatin1String("m6-a11y-"))) {
        run_a11y_scene(window, backend, scen, warnings, out_path, lang);
    } else if (scen.startsWith(QLatin1String("m8-729-"))) {
        run_layout_sweep_scene(window, backend, scen, warnings, out_path, lang);
    } else if (scen.startsWith(QLatin1String("m6-s09-"))) {
        run_m6_s09_scene(window, backend, scen, warnings, out_path, lang);
    } else if (auto* fn = find_scenario_by_prefix(kM6Prefixes, scen)) {
        fn(window, scen, warnings, out_path, lang);
    } else {
        smoke_fail("M6", QStringLiteral("unknown scenario %1").arg(scen));
    }
}

} // namespace kestic::smoke
