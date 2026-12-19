// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S33 and M6-S11 offscreen smoke scenes: async daemon start, slow replies, non-blocking
// edits/saves/starts, secret store unlock, and D-Bus state change propagation.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include <QElapsedTimer>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QQmlContext>
#include <QQmlExpression>
#include <QTimer>
#include <chrono>
#include <functional>

namespace kestic::smoke {

using namespace std::chrono_literals;

namespace {

// AC-M6-33-3: the daemon takes 6 s to start; the window is up long before and says so.
void run_daemon_starting_scene(
    QQuickWindow* window,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang,
    qint64 since_load_ms
) {
    SMOKE_CHECK("M6", 1, since_load_ms < 3000,
        QStringLiteral("(a) the window answered %1 ms after loading: the main thread waited for the daemon").arg(since_load_ms));
    const QString kind = backend->property("blocking_kind").toString();
    SMOKE_CHECK("M6", 12164, kind == QLatin1String("daemon_starting"),
        QStringLiteral("(b) expected blocking_kind 'daemon_starting', got '%1'").arg(kind));
    const QString expected = lang == QLatin1String("de")
        ? QStringLiteral("Hintergrunddienst startet…")
        : QStringLiteral("Starting the background service…");
    const QString shown = backend->property("blocking_message").toString();
    SMOKE_CHECK("M6", 3, shown == expected,
        QStringLiteral("(b) expected '%1', got '%2'").arg(expected, shown));
    QQuickItem* banner = child_item(window, "blockingStatusBanner");
    SMOKE_CHECK_VISIBLE("M6", 12165, banner, "(b) the banner shows that the service starts");
    auto* banner_content = banner ? banner->property("contentItem").value<QQuickItem*>() : nullptr;
    SMOKE_CHECK("M6", 12270, wait_until([&] {
        return banner->opacity() >= 1.0 && banner_content != nullptr && banner_content->opacity() >= 1.0;
    }, 2000), "(b) the starting banner did not finish fading in");
    QQuickItem* welcome = child_item(window, "welcomeView");
    SMOKE_CHECK2("M6", 12166, welcome, !welcome->property("visible").toBool(),
        "no welcome view before the daemon said whether a configuration exists");
    QQuickItem* placeholder = child_item(window, "stateLoadingPlaceholder");
    SMOKE_CHECK_VISIBLE("M6", 9, placeholder, "(b) the overview shows the loading state while the service starts");
    SMOKE_CHECK("M6", 6, save_screenshot(window, out_path), "screenshot of the starting state");

    auto stop = std::make_shared<bool>(false);
    auto largest_gap = watch_main_thread_gaps(window, stop);
    auto waited = std::make_shared<QElapsedTimer>();
    waited->start();
    auto* poll = new QTimer(window);
    QObject::connect(poll, &QTimer::timeout, window, [=]() {
        if (backend->property("daemon_reachable").toBool()) {
            poll->stop();
            *stop = true;
            SMOKE_CHECK("M6", 7, *largest_gap < 1000,
                QStringLiteral("(a) the main thread paused %1 ms while the daemon started").arg(*largest_gap));
            smoke_finish("M6", warnings.get(), nullptr, out_path);
        } else if (waited->elapsed() > 30000) {
            poll->stop();
            smoke_fail("M6", 8, QStringLiteral("the daemon the GUI started never became reachable"));
        } else if (backend->property("blocking_kind").toString() != QLatin1String("daemon_starting")) {
            poll->stop();
            smoke_fail("M6", 12167, QStringLiteral("(b) after %1 ms the window no longer says that the service starts: '%2'")
                .arg(waited->elapsed()).arg(backend->property("blocking_message").toString()));
        }
    });
    poll->start(100ms);
}

// AC-M6-33-5: building the shown command of a backup does not run `restic version` (held by
// the test for 8 s) in the main thread.
void run_transparent_command_scene(
    QQuickWindow* window,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path
) {
    const QString bid = backup_id_at(window, 0);
    SMOKE_CHECK("M6", 12168, !bid.isEmpty(), "precondition: one backup");
    QString command;
    QElapsedTimer took;
    took.start();
    QMetaObject::invokeMethod(backend, "getBackupTransparentCommand",
        Q_RETURN_ARG(QString, command), Q_ARG(QString, bid));
    const qint64 ms = took.elapsed();
    SMOKE_CHECK("M6", 12169, ms < 500,
        QStringLiteral("(a) getBackupTransparentCommand took %1 ms in the main thread").arg(ms));
    SMOKE_CHECK("M6", 12170, command.contains(QStringLiteral("restic-wrapper.sh")),
        QStringLiteral("the command names the configured restic: %1").arg(command));
    SMOKE_CHECK("M6", 12900, command.contains(QStringLiteral(" forget ")),
        QStringLiteral("(b) the backup's commands include the retention forget: %1").arg(command));
    SMOKE_CHECK("M6", 12901, command.contains(QStringLiteral("RESTIC_PASSWORD_COMMAND='kestic secret get ")),
        QStringLiteral("(c) the password comes from the helper, not from the text: %1").arg(command));
    const auto text_of = [&](const QString& kind, const QString& backup, const QString& dest) {
        QString text;
        QMetaObject::invokeMethod(backend, "getCommandText", Q_RETURN_ARG(QString, text),
            Q_ARG(QString, kind), Q_ARG(QString, backup), Q_ARG(QString, dest));
        return text;
    };
    const QString plan = text_of(QStringLiteral("forget_plan"), bid, QString());
    SMOKE_CHECK("M6", 12902, plan.contains(QStringLiteral("--dry-run")),
        QStringLiteral("(d) the retention preview shows the forget plan: %1").arg(plan));
    const QString dest_id = destination_id_at(window, 0);
    const QString check = text_of(QStringLiteral("cat_config"), QString(), dest_id);
    SMOKE_CHECK("M6", 12903, check.contains(QStringLiteral(" cat --no-lock config")),
        QStringLiteral("(e) the destination shows its check: %1").arg(check));
    SMOKE_CHECK("M6", 12904, text_of(QStringLiteral("nonsense"), bid, QString()).isEmpty(),
        "(f) an unknown kind shows nothing");
    smoke_finish("M6", warnings.get(), window, out_path);
}

// Calls `method` on the backend and fails the scene unless it returns within 100 ms (AC-M6-33-1 (a)).
bool returns_at_once(int code, const char* method, const std::function<bool()>& call) {
    QElapsedTimer took;
    took.start();
    const bool invoked = call();
    const qint64 ms = took.elapsed();
    if (!invoked) {
        smoke_fail("M6", code, QStringLiteral("could not call %1").arg(QLatin1String(method)));
        return false;
    }
    if (ms >= 100) {
        smoke_fail("M6", code, QStringLiteral("(a) %1 kept the main thread for %2 ms").arg(QLatin1String(method)).arg(ms));
        return false;
    }
    return true;
}

// AC-M6-33-1: every daemon reply comes 5 s late. The window is up at once and shows that it
// loads; the actions return at once and their results arrive later; the main thread never
// pauses longer than 100 ms meanwhile, and the window switches tabs while calls are pending.
void run_slow_daemon_scene(
    QQuickWindow* window,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    qint64 since_load_ms
) {
    SMOKE_CHECK("M6", 12171, since_load_ms < 3000,
        QStringLiteral("(a) the window answered %1 ms after loading: the main thread waited for the daemon").arg(since_load_ms));
    SMOKE_CHECK("M6", 12172, !backend->property("daemon_reachable").toBool(),
        "precondition: the first state is still on its way");
    const QString kind = backend->property("blocking_kind").toString();
    SMOKE_CHECK("M6", 12173, kind.isEmpty(),
        QStringLiteral("(b) while the first state loads, no blocking state is shown: '%1'").arg(kind));
    QQuickItem* loading = child_item(window, "stateLoadingPlaceholder");
    SMOKE_CHECK_VISIBLE("M6", 43, loading, "(b) the overview shows that it loads");
    QString loading_shot = out_path;
    loading_shot.replace(QStringLiteral("m6-slow-daemon"), QStringLiteral("m6-slow-daemon-loading"));
    SMOKE_CHECK("M6", 12174, save_screenshot(window, loading_shot), "screenshot of the loading state");
    // (b) no tab claims that nothing is configured while the state loads.
    const auto check_tab_switch = [&](int tab) {
        QElapsedTimer wall;
        wall.start();
        const qint64 cpu_before = thread_cpu_ms();
        QMetaObject::invokeMethod(window, "switchTab", Q_ARG(QVariant, tab));
        QCoreApplication::processEvents();
        const qint64 wait_gap = std::max<qint64>(0, wall.elapsed() - (thread_cpu_ms() - cpu_before));
        SMOKE_CHECK("M6", 160812, wait_gap <= 100,
            QStringLiteral("(a) switching to tab %1 blocked the main thread for %2 ms while the daemon was slow")
                .arg(tab).arg(wait_gap));
    };
    const std::vector<std::pair<int, const char*>> empty_texts = {
        {1, "backupsEmptyPlaceholder"}, {2, "destinationsEmptyPlaceholder"}, {3, "historyEmptyPlaceholder"}};
    for (const auto& [tab, name] : empty_texts) {
        check_tab_switch(tab);
        QQuickItem* empty = child_item(window, name);
        SMOKE_CHECK2("M6", 12175, empty, !empty->property("visible").toBool(),
            QStringLiteral("(b) %1 is shown while the state loads").arg(QLatin1String(name)));
    }
    check_tab_switch(0);

    auto stop = std::make_shared<bool>(false);
    auto largest_gap = watch_main_thread_gaps(window, stop);
    auto waited = std::make_shared<QElapsedTimer>();
    waited->start();
    auto stage = std::make_shared<int>(0);
    auto expert_before = std::make_shared<bool>(false);
    auto bid = std::make_shared<QString>();
    auto* poll = new QTimer(window);
    QObject::connect(poll, &QTimer::timeout, window, [=]() {
        if (waited->elapsed() > 90000) {
            poll->stop();
            smoke_fail("M6", 44, QStringLiteral("timed out in stage %1").arg(*stage));
            return;
        }
        if (*stage == 0) {
            if (!backend->property("daemon_reachable").toBool()) {
                return;
            }
            *expert_before = backend->property("expert_mode").toBool();
            *bid = backup_id_at(window, 0);
            if (bid->isEmpty()) {
                poll->stop();
                smoke_fail("M6", 12254, QStringLiteral("precondition: one backup"));
                return;
            }
        }
        // One step per tick, so each pause of the main thread belongs to one action.
        if (*stage < 6) {
            const int step = (*stage)++;
            bool ok = true;
            switch (step) {
            case 0:
                ok = returns_at_once(45, "windowActive", [&]() {
                    return QMetaObject::invokeMethod(backend, "windowActive",
                        Q_ARG(bool, true), Q_ARG(QString, QStringLiteral("overview")));
                });
                break;
            case 1:
                ok = returns_at_once(46, "checkAvailability", [&]() {
                    return QMetaObject::invokeMethod(backend, "checkAvailability", Q_ARG(bool, false));
                });
                break;
            case 2:
                ok = returns_at_once(47, "pauseGlobal", [&]() {
                    return QMetaObject::invokeMethod(backend, "pauseGlobal", Q_ARG(QString, QStringLiteral("1h")));
                });
                break;
            case 3:
                ok = returns_at_once(48, "updateExpertMode", [&]() {
                    return QMetaObject::invokeMethod(backend, "updateExpertMode", Q_ARG(bool, !*expert_before));
                });
                break;
            case 4:
                ok = returns_at_once(49, "startBackup", [&]() {
                    return QMetaObject::invokeMethod(backend, "startBackup", Q_ARG(QString, *bid));
                });
                break;
            default: {
                QElapsedTimer switching;
                switching.start();
                QMetaObject::invokeMethod(window, "switchTab", Q_ARG(QVariant, 2));
                const qint64 switch_ms = switching.elapsed();
                if (switch_ms >= 1000) {
                    poll->stop();
                    smoke_fail("M6", 12176, QStringLiteral("(a) switching tabs took %1 ms: it waited for the daemon").arg(switch_ms));
                    return;
                }
                const int tab = window->property("activeTab").toInt();
                if (tab != 2) {
                    poll->stop();
                    smoke_fail("M6", 12177, QStringLiteral("(b) the window did not switch tabs while calls were pending: %1").arg(tab));
                }
                return;
            }
            }
            if (!ok) {
                poll->stop();
            }
            return;
        }
        if (backend->property("global_paused").toBool()
                && backend->property("expert_mode").toBool() != *expert_before) {
            poll->stop();
            *stop = true;
            SMOKE_CHECK("M6", 12178, *largest_gap <= 100,
                QStringLiteral("(a) the main thread paused %1 ms while the daemon was slow").arg(*largest_gap));
            smoke_finish("M6", warnings.get(), window, out_path);
        }
    });
    poll->start(50ms);
}

// AC-M6-33-1: the quit dialog opens before the first state arrived (tray «Quit» without a
// window); the state that arrives later names the running backup.
void run_quit_running_scene(QQuickWindow* window, QObject* backend,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path) {
    wait_then(window, 30000, 12179, QStringLiteral("the quit dialog never named the running backup"),
        [=]() {
            return backend->property("quit_has_running_run").toBool()
                && backend->property("quit_running_backup_name").toString() == QLatin1String("Documents");
        },
        [=]() { smoke_finish("M6", warnings.get(), window, out_path); });
}

// AC-M6-11-3 (a)-(c): locked password store blocks a manual backup start with the canonical
// text, offers «Unlock…», and once unlocked runs the blocked backup without restarting Kestic.
void run_secret_store_unlock_scene(QQuickWindow* window, QObject* backend,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path) {
    const QString bid = qEnvironmentVariable("KESTIC_TEST_BACKUP_ID");
    SMOKE_CHECK("M6", 12260, !bid.isEmpty(), "precondition: backup id");
    wait_then(window, 30000, 12261, QStringLiteral("locked banner never arrived"),
        [=]() {
            return backend->property("daemon_reachable").toBool()
                && backend->property("blocking_kind").toString() == QStringLiteral("secret_store_locked");
        },
        [=]() {
            const QString expected = QStringLiteral(
                "The password store (KWallet) is locked. Kestic cannot access the destinations.");
            const QString shown = backend->property("blocking_message").toString();
            SMOKE_CHECK("M6", 12262,
                shown.startsWith(expected) && shown.contains(QLatin1String("As of:")),
                "locked blocking banner text with stale marker");
            QQuickItem* banner = child_item(window, "blockingStatusBanner");
            SMOKE_CHECK("M6", 12263, banner != nullptr && banner->isVisible(),
                "blockingStatusBanner must be visible");
            QMetaObject::invokeMethod(backend, "startBackup", Q_ARG(QString, bid));
            wait_then(window, 15000, 12264, QStringLiteral("blocked start message never arrived"),
                [=]() { return !backend->property("manual_run_blocked_message").toString().isEmpty(); },
                [=]() {
                    const QString refused = backend->property("manual_run_blocked_message").toString();
                    if (!refused.contains(expected)) {
                        smoke_fail("M6", 12265,
                            QStringLiteral("refused start reads '%1'").arg(refused));
                        return;
                    }
                    QObject* unlockAction = QQmlExpression(qmlContext(banner), banner,
                        QStringLiteral("actions[1]")).evaluate().value<QObject*>();
                    if (!unlockAction) {
                        smoke_fail("M6", 12267, QStringLiteral("unlockSecretStoreAction missing"));
                        return;
                    }
                    if (!unlockAction->property("visible").toBool()) {
                        smoke_fail("M6", 12268, QStringLiteral("unlockSecretStoreAction must be visible"));
                        return;
                    }
                    const QString actionText = unlockAction->property("text").toString();
                    if (actionText != QStringLiteral("Unlock…")) {
                        smoke_fail("M6", 12269,
                            QStringLiteral("unlockSecretStoreAction label is '%1'").arg(actionText));
                        return;
                    }
                    if (!QMetaObject::invokeMethod(unlockAction, "trigger")) {
                        QMetaObject::invokeMethod(unlockAction, "triggered");
                    }
                    wait_then(window, 15000, 12266,
                        QStringLiteral("blocked backup did not resume after unlock"),
                        [=]() {
                            return backend->property("blocking_kind").toString().isEmpty()
                                && backend->property("manual_run_blocked_message").toString().isEmpty();
                        },
                        [=]() { smoke_finish("M6", warnings.get(), window, out_path); });
                });
        });
}

// AC-M6-33-1: the password prompt of the daemon (UnlockSecretStore, held back 30 s) does not hold
// back the user's other actions: pausing and switching expert mode.
void run_prompt_alone_scene(QQuickWindow* window, QObject* backend,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path) {
    wait_then(window, 30000, 12180, QStringLiteral("the state never arrived"),
        [=]() { return backend->property("daemon_reachable").toBool(); },
        [=]() {
            const bool expert = backend->property("expert_mode").toBool();
            QMetaObject::invokeMethod(backend, "unlockSecretStore");
            QMetaObject::invokeMethod(backend, "pauseGlobal", Q_ARG(QString, QStringLiteral("1h")));
            QMetaObject::invokeMethod(backend, "updateExpertMode", Q_ARG(bool, !expert));
            wait_then(window, 5000, 12181, QStringLiteral("pausing or expert mode waited for the password prompt"),
                [=]() {
                    return backend->property("global_paused").toBool()
                        && backend->property("expert_mode").toBool() != expert;
                },
                [=]() { smoke_finish("M6", warnings.get(), window, out_path); });
        });
}

// AC-M6-33-1: the window closes while calls are still on their way: an earlier WindowActive (the
// test holds it back 30 s) and a resume queued behind a pause (held back 1 s). The daemon still
// learns that the window closed, and the queued resume is still sent (the test watches for both).
void run_close_window_scene(QQuickWindow* window, QObject* backend,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path) {
    wait_then(window, 30000, 12182, QStringLiteral("the state never arrived"),
        [=]() { return backend->property("daemon_reachable").toBool(); },
        [=]() {
            if (!warnings->isEmpty() || !save_screenshot(window, out_path)) {
                smoke_finish("M6", warnings.get(), window, out_path);
                return;
            }
            QMetaObject::invokeMethod(backend, "windowActive", Q_ARG(bool, true),
                Q_ARG(QString, QStringLiteral("overview")));
            // quiet window: let WindowActive(true) reach the bus before closing increments WINDOW_GENERATION
            wait_ms(200);
            QMetaObject::invokeMethod(backend, "pauseGlobal", Q_ARG(QString, QStringLiteral("1h")));
            QMetaObject::invokeMethod(backend, "resumeGlobal");
            window->close();
        });
}

// AC-M6-33-1: every reply comes 5 s late. The edits and lists whose result the window waits for
// return a request at once, the main thread never pauses longer than 100 ms, and the results
// arrive: the new name, the new setting, the run's detail and the snapshot list.
void run_slow_edits_scene(QQuickWindow* window, QObject* backend,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path) {
    auto stop = std::make_shared<bool>(false);
    auto largest_gap = watch_main_thread_gaps(window, stop);
    auto step = std::make_shared<int>(-1);
    auto waited = std::make_shared<QElapsedTimer>();
    waited->start();
    auto* poll = new QTimer(window);
    QObject::connect(poll, &QTimer::timeout, window, [=]() {
        if (waited->elapsed() > 90000) {
            poll->stop();
            smoke_fail("M6", 12183, QStringLiteral("timed out at step %1").arg(*step));
            return;
        }
        if (*step < 0) {
            if (backend->property("daemon_reachable").toBool() && !run_id_at(window, 0).isEmpty()) {
                *step = 0;
            }
            return;
        }
        const QString bid = backup_id_at(window, 0);
        const QString rid = run_id_at(window, 0);
        // One call per tick, so each pause of the main thread belongs to one call.
        bool ok = true;
        switch ((*step)++) {
        case 0:
            ok = requests_at_once(12255, "renameBackup", [&]() {
                int request = 0;
                QMetaObject::invokeMethod(backend, "renameBackup", Q_RETURN_ARG(int, request),
                    Q_ARG(QString, bid), Q_ARG(QString, QStringLiteral("Renamed Documents")));
                return request;
            });
            break;
        case 1:
            ok = requests_at_once(72, "updateSettings", [&]() {
                int request = 0;
                QMetaObject::invokeMethod(backend, "updateSettings", Q_RETURN_ARG(int, request),
                    Q_ARG(int, 5), Q_ARG(int, 7), Q_ARG(bool, true), Q_ARG(bool, true), Q_ARG(bool, true),
                    Q_ARG(bool, true));
                return request;
            });
            break;
        case 2:
            ok = requests_at_once(73, "loadRunDetail", [&]() {
                int request = 0;
                QMetaObject::invokeMethod(backend, "loadRunDetail", Q_RETURN_ARG(int, request), Q_ARG(QString, rid));
                return request;
            });
            break;
        case 3:
            ok = requests_at_once(74, "destinationTypeCardsJson", [&]() {
                int request = 0;
                QMetaObject::invokeMethod(backend, "destinationTypeCardsJson", Q_RETURN_ARG(int, request));
                return request;
            });
            break;
        case 4:
            ok = requests_at_once(75, "listKnownNetworksJson", [&]() {
                int request = 0;
                QMetaObject::invokeMethod(backend, "listKnownNetworksJson", Q_RETURN_ARG(int, request));
                return request;
            });
            break;
        case 5: {
            QElapsedTimer took;
            took.start();
            QMetaObject::invokeMethod(backend, "loadRestoreSnapshots", Q_ARG(QString, bid));
            if (took.elapsed() >= 100) {
                poll->stop();
                smoke_fail("M6", 76, QStringLiteral("(a) loadRestoreSnapshots kept the main thread for %1 ms").arg(took.elapsed()));
            }
            break;
        }
        case 6:
            QMetaObject::invokeMethod(window, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QStringLiteral("init")));
            break;
        case 7: {
            // The destination types are still on their way: the step says so instead of showing nothing.
            QQuickItem* loading = child_item(window, "wizDestCardsLoading");
            QQuickItem* ready = child_item(window, "wizDestReadySection");
            SMOKE_CHECK3("M6", 78, loading, loading->isVisible(), ready && !ready->isVisible(),
                "(b) the destination types show no loading state while they are on their way");
            break;
        }
        case 8: {
            QQuickItem* ready = child_item(window, "wizDestReadySection");
            if (!ready || !ready->isVisible()) {
                --*step;
                return;
            }
            QQuickItem* loading = child_item(window, "wizDestCardsLoading");
            SMOKE_CHECK2("M6", 12184, loading, !loading->isVisible(), "(b) the loading state stays after the destination types arrived");
            QObject* wizard = child_object(window, "addDestinationWizard");
            SMOKE_CHECK("M6", 12185, wizard, "addDestinationWizard missing");
            auto* draft = wizard->property("draft").value<QObject*>();
            SMOKE_CHECK("M6", 12186, draft, "the wizard's draft missing");
            draft->setProperty("typeCard", QStringLiteral("drive"));
            wizard->setProperty("step", 2);
            break;
        }
        case 9: {
            // The drives are still on their way: no claim that none is plugged in.
            QQuickItem* loading = child_item(window, "wizDestDrivesLoading");
            QQuickItem* none = child_item(window, "wizDestNoDriveMessage");
            SMOKE_CHECK3("M6", 79, loading, loading->isVisible(), none && !none->isVisible(),
                "(b) the drive list shows no loading state or claims that no drive is plugged in");
            break;
        }
        default: {
            QQuickItem* drives_loading = child_item(window, "wizDestDrivesLoading");
            const bool arrived = role_value(model_named(window, "backupsModel"), 0, "name").toString() == QLatin1String("Renamed Documents")
                && backend->property("default_overdue_threshold").toInt() == 5
                && !backend->property("selected_run_title").toString().isEmpty()
                && !backend->property("restore_snapshots_loading").toBool()
                && drives_loading && !drives_loading->isVisible();
            if (!arrived) {
                return;
            }
            poll->stop();
            *stop = true;
            SMOKE_CHECK("M6", 77, *largest_gap <= 100,
                QStringLiteral("(a) the main thread paused %1 ms while the daemon was slow").arg(*largest_gap));
            // The drive message fades in; the screenshot shows it once it is there.
            wait_then(window, 2000, 12187, QStringLiteral("wizDestNoDriveMessage did not fade in"), [window]() {
                QQuickItem* msg = child_item(window, "wizDestNoDriveMessage");
                return msg && msg->isVisible() && msg->opacity() >= 0.99;
            }, [=]() { smoke_finish("M6", warnings.get(), window, out_path); });
            return;
        }
        }
        if (!ok) {
            poll->stop();
        }
    });
    poll->start(50ms);
}

// The row of `id` in the model `model_name` (role `id_role`), or -1.
int row_of(QQuickWindow* window, const char* model_name, const char* id_role, const QString& id) {
    QAbstractItemModel* model = model_named(window, model_name);
    for (int row = 0; model && row < model->rowCount(); ++row) {
        if (role_value(model, row, id_role).toString() == id) return row;
    }
    return -1;
}

// AC-M6-33-1: replies that arrive late or out of order do not show stale data or undo the user's
// edits. The test holds back the detail of run A, the snapshot list of backup A and renaming.
// The window asks for run A then B, backup A's list then B's, renames A and saves A's exclude
// rules right after; once every reply is in, it shows run B, backup B's list and A's new name.
void run_slow_order_scene(QQuickWindow* window, QObject* backend,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path) {
    const QString backup_a = qEnvironmentVariable("KESTIC_TEST_BACKUP_A");
    const QString backup_b = qEnvironmentVariable("KESTIC_TEST_BACKUP_B");
    const QString run_a = qEnvironmentVariable("KESTIC_TEST_RUN_A");
    const QString run_b = qEnvironmentVariable("KESTIC_TEST_RUN_B");
    SMOKE_CHECK("M6", 12188, !backup_a.isEmpty() && !backup_b.isEmpty() && !run_a.isEmpty() && !run_b.isEmpty(),
        "precondition: backup and run ids");
    auto step = std::make_shared<int>(-1);
    auto settled = std::make_shared<QElapsedTimer>();
    auto waited = std::make_shared<QElapsedTimer>();
    waited->start();
    auto* poll = new QTimer(window);
    QObject::connect(poll, &QTimer::timeout, window, [=]() {
        if (waited->elapsed() > 60000) {
            poll->stop();
            smoke_fail("M6", 12189, QStringLiteral("timed out at step %1").arg(*step));
            return;
        }
        if (*step < 0) {
            if (backend->property("daemon_reachable").toBool()
                    && row_of(window, "backupsModel", "backupId", backup_a) >= 0) {
                *step = 0;
            }
            return;
        }
        switch (*step) {
        case 0:
            QMetaObject::invokeMethod(backend, "loadRunDetail", Q_ARG(QString, run_a));
            break;
        case 1:
            QMetaObject::invokeMethod(backend, "loadRunDetail", Q_ARG(QString, run_b));
            break;
        case 2:
            QMetaObject::invokeMethod(backend, "loadRestoreSnapshots", Q_ARG(QString, backup_a));
            break;
        case 3:
            QMetaObject::invokeMethod(backend, "loadRestoreSnapshots", Q_ARG(QString, backup_b));
            break;
        case 4:
            QMetaObject::invokeMethod(backend, "renameBackup", Q_ARG(QString, backup_a), Q_ARG(QString, QStringLiteral("Renamed A")));
            break;
        case 5: {
            const int row = row_of(window, "backupsModel", "backupId", backup_a);
            const QString excludes = role_value(model_named(window, "backupsModel"), row, "excludesJson").toString();
            QString revision;
            QMetaObject::invokeMethod(backend, "backupRevision", Q_RETURN_ARG(QString, revision), Q_ARG(QString, backup_a));
            QMetaObject::invokeMethod(backend, "updateBackupExcludes", Q_ARG(QString, backup_a), Q_ARG(QString, excludes),
                Q_ARG(QString, revision));
            settled->start();
            break;
        }
        default: {
            // Every held-back reply (at most 4 s) and the edits after it are in by now.
            if (settled->elapsed() < 9000) return;
            poll->stop();
            const QString shown_run = backend->property("selected_run_id").toString();
            SMOKE_CHECK("M6", 12190, shown_run == run_b,
                QStringLiteral("(b) the detail of run %1 shows instead of run B").arg(shown_run));
            const QString shown_list = backend->property("restore_snapshots_backup_id").toString();
            SMOKE_CHECK2("M6", 12191, shown_list == backup_b, !backend->property("restore_snapshots_loading").toBool(),
                QStringLiteral("(b) the snapshot list of %1 shows instead of backup B").arg(shown_list));
            const int row = row_of(window, "backupsModel", "backupId", backup_a);
            const QString name = role_value(model_named(window, "backupsModel"), row, "name").toString();
            SMOKE_CHECK("M6", 12192, name == QLatin1String("Renamed A"),
                QStringLiteral("(b) saving the exclude rules undid the rename: '%1'").arg(name));
            smoke_finish("M6", warnings.get(), window, out_path);
            return;
        }
        }
        ++*step;
    });
    poll->start(50ms);
}

// Second half of the slow-save scene: the exclude rules of the first backup, saved twice.
void run_double_save(QQuickWindow* window, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path) {
    QMetaObject::invokeMethod(window, "openBackupExcludesPage", Q_ARG(QVariant, backup_id_at(window, 0)));
    wait_then(window, 5000, 12193, QStringLiteral("the exclude rules page did not open"),
        [=]() { return child_item(window, "backupExcludesEditPage") != nullptr; },
        [=]() {
            QQuickItem* page = child_item(window, "backupExcludesEditPage");
            QObject* save = child_object(window, "saveExcludesAction");
            const bool caches = page->property("excludeCaches").toBool();
            page->setProperty("excludeCaches", !caches);
            QMetaObject::invokeMethod(page, "saveForGuard", Q_ARG(QVariant, QVariant()));
            SMOKE_CHECK3("M6", 12256, page->property("saving").toBool(), save, !save->property("enabled").toBool(),
                "(b) «Save» stays on while the exclude rules are saved");
            QMetaObject::invokeMethod(page, "saveForGuard", Q_ARG(QVariant, QVariant()));
            wait_then(window, 20000, 12194, QStringLiteral("the save never answered"),
                [=]() { return !page->property("saving").toBool(); },
                [=]() {
                    page->setProperty("excludeCaches", caches);
                    auto settled = std::make_shared<QElapsedTimer>();
                    settled->start();
                    // A second save, had it been sent, answers about 7 s after the first: it
                    // reads the state (2 s late), saves (3 s late) and reads the state again.
                    wait_then(window, 20000, 12195, QStringLiteral("timed out"),
                        [=]() { return settled->elapsed() > 12000; },
                        [=]() {
                            SMOKE_CHECK2("M6", 12196, page->property("dirty").toBool(),
                                page->property("excludeCaches").toBool() == caches,
                                "(b) a second save discarded the change made after the first one answered");
                            smoke_finish("M6", warnings.get(), window, out_path);
                        });
                });
        });
}

// AC-M6-33-1: saving waits for the daemon's answer. The test holds back the state (2 s) and
// saving a backup (3 s). (a) A backup added as soon as its new destination is saved, as the
// wizard does it, sees that destination (the test checks its run conditions). (b) While the
// exclude rules are saved, «Save» is off and a second save starts nothing, so a change made after
// the answer stays.
void run_slow_save_scene(QQuickWindow* window, QObject* backend,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path) {
    const QString repo = qEnvironmentVariable("KESTIC_TEST_REPO");
    const QString source = qEnvironmentVariable("KESTIC_TEST_SOURCE");
    SMOKE_CHECK("M6", 12197, !repo.isEmpty() && !source.isEmpty(), "precondition: repository and source paths");
    wait_then(window, 30000, 12198, QStringLiteral("the state never arrived"),
        [=]() { return backend->property("daemon_reachable").toBool() && !backup_id_at(window, 0).isEmpty(); },
        [=]() {
            QJsonObject fields{{"kind", "local"}, {"name", "Added Vault"}, {"location", repo}, {"username", ""},
                {"endpoint", ""}, {"bucket", ""}, {"path", ""}, {"region", ""}, {"host", ""}, {"port", 22},
                {"env", QJsonArray()}};
            const QString args = QString::fromUtf8(QJsonDocument(QJsonArray{
                QString::fromUtf8(QJsonDocument(fields).toJson(QJsonDocument::Compact)), source})
                .toJson(QJsonDocument::Compact));
            // The wizard's order: the backup is added in the answer of adding its destination.
            QQmlExpression chain(qmlContext(window), window, QStringLiteral(
                "(function(a) {"
                "  afterDaemonCall(appBackend.addDestination(a[0], 'init', 'added-password', '{}'), function(ok, id) {"
                "    if (ok) afterDaemonCall(appBackend.addBackup('Added', a[1], id, ''), function() {});"
                "  });"
                "})(%1)").arg(args));
            chain.evaluate();
            SMOKE_CHECK("M6", 12257, !chain.hasError(), chain.error().toString());
            wait_then(window, 30000, 12199, QStringLiteral("the added backup never arrived"),
                [=]() {
                    return row_of(window, "backupsModel", "name", QStringLiteral("Added")) >= 0
                        || !backend->property("last_action_error").toString().isEmpty();
                },
                [=]() {
                    SMOKE_CHECK("M6", 12200, row_of(window, "backupsModel", "name", QStringLiteral("Added")) >= 0,
                        QStringLiteral("adding failed: %1").arg(backend->property("last_action_error").toString()));
                    run_double_save(window, warnings, out_path);
                });
        });
}

// AC-M6-33-1: «Back Up Now» and «Back Up All Now» answered late (the test holds StartBackup and
// StartAllBackups back 30 s) do not hold back pausing that backup or all backups.
void run_slow_start_scene(QQuickWindow* window, QObject* backend,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path) {
    wait_then(window, 30000, 12201, QStringLiteral("the state never arrived"),
        [=]() { return backend->property("daemon_reachable").toBool(); },
        [=]() {
            const QString bid = backup_id_at(window, 0);
            QMetaObject::invokeMethod(backend, "startBackup", Q_ARG(QString, bid));
            QMetaObject::invokeMethod(backend, "startAllBackups");
            QMetaObject::invokeMethod(backend, "pauseBackup", Q_ARG(QString, bid), Q_ARG(QString, QStringLiteral("1h")));
            QMetaObject::invokeMethod(backend, "pauseGlobal", Q_ARG(QString, QStringLiteral("1h")));
            wait_then(window, 5000, 12258, QStringLiteral("pausing waited for the slow starts"),
                [=]() {
                    return backend->property("global_paused").toBool()
                        && role_value(model_named(window, "backupsModel"), 0, "isPaused").toBool();
                },
                [=]() { smoke_finish("M6", warnings.get(), window, out_path); });
        });
}

// AC-M6-33-1: «Back Up Now» before the first state arrived, for a backup whose source is gone:
// the refusal names the backup and the reason the daemon gave.
void run_refused_start_scene(QQuickWindow* window, QObject* backend,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path) {
    const QString bid = qEnvironmentVariable("KESTIC_TEST_BACKUP_ID");
    SMOKE_CHECK("M6", 12202, !bid.isEmpty(), "precondition: backup id");
    QMetaObject::invokeMethod(backend, "startBackup", Q_ARG(QString, bid));
    wait_then(window, 30000, 12203, QStringLiteral("the refusal never arrived"),
        [=]() { return !backend->property("manual_run_blocked_message").toString().isEmpty(); },
        [=]() {
            const QString shown = backend->property("manual_run_blocked_message").toString();
            if (shown != QStringLiteral("Cannot back up ‘Documents’: source is unavailable.")) {
                smoke_fail("M6", 12204, QStringLiteral("the refusal reads '%1'").arg(shown));
                return;
            }
            smoke_finish("M6", warnings.get(), window, out_path);
        });
}

// AC-M6-33-4 (a): the test changes the daemon state; the window shows it within 1 s, with no
// timer of its own. The scene writes `<marker>.ready` when it is up; the test writes
// `<marker>.go` and then changes expert mode over D-Bus.
void run_state_change_scene(
    QQuickWindow* window,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path
) {
    const QString marker = qEnvironmentVariable("KESTIC_TEST_STATE_CHANGE_MARKER");
    SMOKE_CHECK("M6", 12205, !marker.isEmpty(), "precondition: marker path");
    const bool before = backend->property("expert_mode").toBool();
    QFile ready(marker + QStringLiteral(".ready"));
    SMOKE_CHECK("M6", 12206, ready.open(QIODevice::WriteOnly), "write the ready marker");
    ready.close();
    auto since_go = std::make_shared<QElapsedTimer>();
    auto waited = std::make_shared<QElapsedTimer>();
    waited->start();
    auto* poll = new QTimer(window);
    QObject::connect(poll, &QTimer::timeout, window, [=]() {
        if (!since_go->isValid()) {
            if (QFile::exists(marker + QStringLiteral(".go"))) {
                since_go->start();
            } else if (waited->elapsed() > 60000) {
                poll->stop();
                smoke_fail("M6", 12207, QStringLiteral("the test never changed the daemon state"));
            }
            return;
        }
        if (backend->property("expert_mode").toBool() != before) {
            poll->stop();
            const qint64 ms = since_go->elapsed();
            SMOKE_CHECK("M6", 12208, ms <= 1000,
                QStringLiteral("(a) the window showed the change after %1 ms").arg(ms));
            smoke_finish("M6", warnings.get(), window, out_path);
        } else if (since_go->elapsed() > 10000) {
            poll->stop();
            smoke_fail("M6", 12209, QStringLiteral("(a) the change never reached the window"));
        }
    });
    poll->start(20ms);
}

} // namespace

bool run_m6_async_scene(
    QQuickWindow* window,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& scen,
    const QString& out_path,
    const QString& lang,
    qint64 since_load_ms
) {
    using Fn = void (*)(QQuickWindow*, QObject*, const std::shared_ptr<QStringList>&, const QString&, const QString&, qint64);
    static const NamedScenario<Fn> kAsyncScenarios[] = {
        { "m6-daemon-starting", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& l, qint64 ms) {
            run_daemon_starting_scene(w, b, warn, out, l, ms);
        } },
        { "m6-transparent-command", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_transparent_command_scene(w, b, warn, out);
        } },
        { "m6-state-change", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_state_change_scene(w, b, warn, out);
        } },
        { "m6-slow-daemon", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64 ms) {
            run_slow_daemon_scene(w, b, warn, out, ms);
        } },
        { "m6-quit-running", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_quit_running_scene(w, b, warn, out);
        } },
        { "m6-prompt-alone", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_prompt_alone_scene(w, b, warn, out);
        } },
        { "m6-secret-store-unlock", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_secret_store_unlock_scene(w, b, warn, out);
        } },
        { "m6-close-window", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_close_window_scene(w, b, warn, out);
        } },
        { "m6-slow-order", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_slow_order_scene(w, b, warn, out);
        } },
        { "m6-slow-save", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_slow_save_scene(w, b, warn, out);
        } },
        { "m6-slow-edits", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_slow_edits_scene(w, b, warn, out);
        } },
        { "m6-slow-start", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_slow_start_scene(w, b, warn, out);
        } },
        { "m6-refused-start", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_refused_start_scene(w, b, warn, out);
        } },
    };
    if (auto* fn = find_scenario(kAsyncScenarios, scen)) {
        fn(window, backend, warnings, out_path, lang, since_load_ms);
        return true;
    }
    return false;
}

} // namespace kestic::smoke
