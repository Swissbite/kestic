// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"
#include "src/smoke/smoke_m3_util.h"
#include <QClipboard>
#include <QElapsedTimer>
#include <QGuiApplication>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QLocale>
#include <QQmlContext>
#include <QQmlExpression>
#include <QRegularExpression>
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
            SMOKE_CHECK("M6", 12262, shown == expected, "locked blocking banner text");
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
            QMetaObject::invokeMethod(backend, "loadBackupSnapshots", Q_ARG(QString, bid));
            if (took.elapsed() >= 100) {
                poll->stop();
                smoke_fail("M6", 76, QStringLiteral("(a) loadBackupSnapshots kept the main thread for %1 ms").arg(took.elapsed()));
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
                && !backend->property("snapshots_loading").toBool()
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
            QMetaObject::invokeMethod(backend, "loadBackupSnapshots", Q_ARG(QString, backup_a));
            break;
        case 3:
            QMetaObject::invokeMethod(backend, "loadBackupSnapshots", Q_ARG(QString, backup_b));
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
            const QString shown_list = backend->property("snapshots_backup_id").toString();
            SMOKE_CHECK2("M6", 12191, shown_list == backup_b, !backend->property("snapshots_loading").toBool(),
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

namespace {

// The text of the saved window geometry (empty without a file).
QString window_file_text() {
    QFile file(qEnvironmentVariable("XDG_STATE_HOME") + QStringLiteral("/kestic/window.toml"));
    return file.open(QIODevice::ReadOnly) ? QString::fromUtf8(file.readAll()) : QString();
}

} // namespace

// AC-M6-28-4 in three starts (`KESTIC_SMOKE_WINDOW_STEP`): `first` starts (d) at the default size
// without a file, then (a) keeps the size and position it is given in the state folder; `second`
// starts (b) at that size and (c) position (the offscreen platform places windows); `unusable`
// starts (d) at the default size with the file the test wrote.
int window_size_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    const QString step = qEnvironmentVariable("KESTIC_SMOKE_WINDOW_STEP");
    if (step == QLatin1String("first")) {
        CHECK(2880, window_file_text().isEmpty(), "a window file exists before the first start");
        CHECK(2881, w->width() == 1180 && w->height() == 740,
              qPrintable(QStringLiteral("(d) without a file the window is %1 × %2").arg(w->width()).arg(w->height())));
        w->setGeometry(40, 30, 1000, 800);
        CHECK(2882, wait_until([&] {
            const QString text = window_file_text();
            return text.contains(QLatin1String("width = 1000")) && text.contains(QLatin1String("height = 800"))
                && text.contains(QLatin1String("x = 40")) && text.contains(QLatin1String("y = 30"));
        }, 3000), qPrintable(QStringLiteral("(a) the state folder does not keep the size: '%1'").arg(window_file_text())));
    } else if (step == QLatin1String("second")) {
        CHECK(2883, w->width() == 1000 && w->height() == 800,
              qPrintable(QStringLiteral("(b) the window starts at %1 × %2, not 1000 × 800").arg(w->width()).arg(w->height())));
        CHECK(2884, w->x() == 40 && w->y() == 30,
              qPrintable(QStringLiteral("(c) the window starts at %1, %2, not 40, 30").arg(w->x()).arg(w->y())));
        // A maximized window keeps the size it had before.
        w->showMaximized();
        CHECK(2890, wait_until([&] { return w->visibility() == QWindow::Maximized && w->width() != 1000; }, 2000),
              "the window did not maximize");
        QMetaObject::invokeMethod(w, "saveWindowGeometry");
        CHECK(2889, window_file_text().contains(QLatin1String("width = 1000")),
              qPrintable(QStringLiteral("(a) a maximized window replaced the kept size: '%1'").arg(window_file_text())));
        w->showNormal();
    } else if (step == QLatin1String("unusable")) {
        CHECK(2885, !window_file_text().isEmpty(), "the test wrote no window file");
        CHECK(2886, w->width() == 1180 && w->height() == 740,
              qPrintable(QStringLiteral("(d) with an unusable file the window is %1 × %2").arg(w->width()).arg(w->height())));
    } else {
        CHECK(2887, false, "KESTIC_SMOKE_WINDOW_STEP not set");
    }
    return shot(w, out_path, 2888);
}

namespace {

// The settings window, opened from the main window like the menu does, with its page laid out.
QQuickWindow* open_settings(QQuickWindow* w) {
    QMetaObject::invokeMethod(w, "openSettingsWindow");
    auto* sw = w->findChild<QQuickWindow*>(QStringLiteral("settingsWindow"));
    if (!sw || !wait_until([&] { return sw->isVisible(); }, 3000)) {
        return nullptr;
    }
    finish_incubation(sw);
    wait_until([&] {
        QQuickItem* button = lookup(sw, "autostartSettingsButton");
        return button && button->height() > 0.0;
    }, 2000);
    return sw;
}

// What the fake `kcmshell6` or `systemsettings` wrote, one line per start (empty without a file).
QString launch_log() {
    QFile file(qEnvironmentVariable("KESTIC_SMOKE_LAUNCH_LOG"));
    return file.open(QIODevice::ReadOnly) ? QString::fromUtf8(file.readAll()) : QString();
}

// The top of `item` in the scene of the settings window.
double top_of(QQuickItem* item) {
    return item->mapToScene(QPointF(0, 0)).y();
}

// AC-M6-27-1 with the fake program `KESTIC_SMOKE_EXPECT_PROGRAM` on the `PATH`: the buttons
// (a) «Autostart in System Settings…» in «Background Service» and (b) «Notifications in System
// Settings…» below the notification switches are enabled, have an accessible name and start
// that program with `kcm_autostart` and `kcm_notifications`.
int settings_links_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString program = qEnvironmentVariable("KESTIC_SMOKE_EXPECT_PROGRAM");
    CHECK2(12700, !program.isEmpty(), !qEnvironmentVariable("KESTIC_SMOKE_LAUNCH_LOG").isEmpty(), "KESTIC_SMOKE_* not set");
    QQuickWindow* sw = open_settings(w);
    CHECK(12701, sw != nullptr, "the settings window did not open");
    QQuickItem* autostart = lookup(sw, "autostartSettingsButton");
    QQuickItem* notifications = lookup(sw, "notificationSettingsButton");
    QQuickItem* status = lookup(sw, "backgroundServiceStatusLabel");
    QQuickItem* last_switch = lookup(sw, "notifMaintenanceSwitch");
    QQuickItem* restic_source = lookup(sw, "resticSourceLabel");
    CHECK2(12702, autostart != nullptr, notifications != nullptr, "a System Settings button is missing");
    CHECK3(12703, status != nullptr, last_switch != nullptr, restic_source != nullptr, "a neighbour of the buttons is missing");

    CHECK2(12704, autostart->isVisible(), autostart->isEnabled(), "(a) «Autostart in System Settings…» hidden or disabled");
    CHECK_EQ(12705, autostart->property("text").toString(),
             m3::loc(lang, "Autostart in System Settings…", "Autostart in den Systemeinstellungen…"), "(a) button text");
    CHECK_EQ(12706, m3::accessible_name(autostart),
             m3::loc(lang, "Autostart in System Settings", "Autostart in den Systemeinstellungen"), "(a) accessible name");
    CHECK2(12707, top_of(autostart) > top_of(status), top_of(autostart) < top_of(restic_source),
           "(a) the button is not in «Background Service»");

    CHECK2(12708, notifications->isVisible(), notifications->isEnabled(), "(b) «Notifications in System Settings…» hidden or disabled");
    CHECK_EQ(12709, notifications->property("text").toString(),
             m3::loc(lang, "Notifications in System Settings…", "Systemeinstellungen für Benachrichtigungen…"), "(b) button text");
    CHECK_EQ(12710, m3::accessible_name(notifications),
             m3::loc(lang, "Notifications in System Settings", "Systemeinstellungen für Benachrichtigungen"), "(b) accessible name");
    CHECK2(12711, top_of(notifications) > top_of(last_switch), top_of(notifications) < top_of(status),
           "(b) the button is not below the notification switches");

    CHECK2(12712, m3::count_visible(sw, "autostartSettingsHint") == 0, m3::count_visible(sw, "notificationSettingsHint") == 0,
           "a hint for opening System Settings by hand is shown although a program is there");

    show_on_page(sw, "settingsPage", notifications);
    CHECK_RC(shot(sw, out_path, 12713));

    CHECK(12714, launch_log().isEmpty(), "a program started before the first click");
    CHECK(12715, click_ui_item(sw, autostart, "Autostart in System Settings"), "click on (a) failed");
    const QString first = program + QStringLiteral(" kcm_autostart\n");
    CHECK(12716, wait_until([&] { return launch_log() == first; }, 5000),
          qPrintable(QStringLiteral("(a) started '%1', not '%2'").arg(launch_log(), first)));
    CHECK(12717, click_ui_item(sw, notifications, "Notifications in System Settings"), "click on (b) failed");
    const QString both = first + program + QStringLiteral(" kcm_notifications\n");
    CHECK(12718, wait_until([&] { return launch_log() == both; }, 5000),
          qPrintable(QStringLiteral("(b) started '%1', not '%2'").arg(launch_log(), both)));
    if (qEnvironmentVariableIsEmpty("KESTIC_SMOKE_THEN_REMOVE")) {
        return 0;
    }
    // AC-M6-27-2 (a), (b) for a program removed while the window is open: the next click finds
    // nothing to start, so the buttons turn off and the hints show.
    CHECK(12719, QFile::remove(qEnvironmentVariable("PATH") + QLatin1Char('/') + program), "removing the fake program failed");
    CHECK(12720, click_ui_item(sw, autostart, "Autostart in System Settings"), "click on (a) after the removal failed");
    CHECK2(12721, wait_until([&] { return !autostart->isEnabled() && !notifications->isEnabled(); }, 2000),
           m3::count_visible(sw, "autostartSettingsHint") == 1, "(a), (b) the buttons stay on after the program was removed");
    CHECK(12722, launch_log() == both, "a program started after the removal");
    return 0;
}

// AC-M6-27-2 with neither `kcmshell6` nor `systemsettings` on the `PATH`: (a) both buttons are
// disabled, and (b) a hint under each tells how to open the module in System Settings by hand.
int settings_links_missing_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    QQuickWindow* sw = open_settings(w);
    CHECK(12730, sw != nullptr, "the settings window did not open");
    QQuickItem* autostart = lookup(sw, "autostartSettingsButton");
    QQuickItem* notifications = lookup(sw, "notificationSettingsButton");
    CHECK2(12731, autostart != nullptr, notifications != nullptr, "a System Settings button is missing");
    CHECK2(12732, autostart->isVisible(), !autostart->isEnabled(), "(a) «Autostart in System Settings…» is not shown disabled");
    CHECK2(12733, notifications->isVisible(), !notifications->isEnabled(), "(a) «Notifications in System Settings…» is not shown disabled");

    QQuickItem* autostart_hint = lookup(sw, "autostartSettingsHint");
    QQuickItem* notifications_hint = lookup(sw, "notificationSettingsHint");
    CHECK2(12734, autostart_hint != nullptr, autostart_hint->isVisible(), "(b) no hint under the autostart button");
    CHECK2(12735, notifications_hint != nullptr, notifications_hint->isVisible(), "(b) no hint under the notifications button");
    CHECK_EQ(12736, autostart_hint->property("text").toString(),
             m3::loc(lang, "Kestic cannot open System Settings on this computer. Open System Settings yourself and search for ‘Autostart’.",
                 "Kestic kann die Systemeinstellungen auf diesem Computer nicht öffnen. Öffnen Sie die Systemeinstellungen selbst und suchen Sie nach «Autostart»."),
             "(b) autostart hint");
    CHECK_EQ(12737, notifications_hint->property("text").toString(),
             m3::loc(lang, "Kestic cannot open System Settings on this computer. Open System Settings yourself and search for ‘Notifications’.",
                 "Kestic kann die Systemeinstellungen auf diesem Computer nicht öffnen. Öffnen Sie die Systemeinstellungen selbst und suchen Sie nach «Benachrichtigungen»."),
             "(b) notifications hint");
    CHECK2(12738, top_of(autostart_hint) > top_of(autostart), top_of(notifications_hint) > top_of(notifications),
           "(b) a hint is not under its button");

    show_on_page(sw, "settingsPage", notifications);
    return shot(sw, out_path, 12739);
}

// The visible item below `root` with the text `text` whose middle is nearest to scene row `y`,
// or nullptr.
QQuickItem* visible_text_item_near(QQuickItem* root, const QString& text, double y) {
    QList<QQuickItem*> items;
    collect_visual_descendants(root, items);
    QQuickItem* best = nullptr;
    for (QQuickItem* it : std::as_const(items)) {
        if (!it->isVisible() || it->property("text").toString() != text) {
            continue;
        }
        if (best == nullptr || qAbs(top_of(it) + it->height() / 2 - y) < qAbs(top_of(best) + best->height() / 2 - y)) {
            best = it;
        }
    }
    return best;
}

// AC-M6-40-12: in «Configure Kestic», the section for notifications shows (a) the switches
// «Errors», «Warnings», «Overdue backups» and «Failed maintenance» under one label «Notify on:»
// and (b) in the default window size a form of two columns: the label left, the switches in one
// column right of it.
int settings_notifications_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    QQuickWindow* sw = open_settings(w);
    CHECK(12740, sw != nullptr, "the settings window did not open");
    const char* names[] = { "notifErrorSwitch", "notifWarningSwitch", "notifOverdueSwitch", "notifMaintenanceSwitch" };
    const QStringList texts = lang == QLatin1String("de")
        ? QStringList { "Fehlern", "Warnungen", "Überfälligen Backups", "Fehlgeschlagener Wartung" }
        : QStringList { "Errors", "Warnings", "Overdue backups", "Failed maintenance" };
    QList<QQuickItem*> switches;
    for (const char* name : names) {
        QQuickItem* sw_item = lookup(sw, name);
        CHECK(12741, sw_item != nullptr, name);
        switches << sw_item;
    }
    show_on_page(sw, "settingsPage", switches.last());
    CHECK(12752, wait_settled(sw, switches[0]).isEmpty(), "(a) the first switch does not settle");
    QStringList shown;
    for (QQuickItem* sw_item : std::as_const(switches)) {
        shown << sw_item->property("text").toString();
    }
    CHECK_EQ(12743, shown.join(QLatin1Char('|')), texts.join(QLatin1Char('|')), "(a) the texts of the switches");
    // The form decides between one and two columns in a rendered frame.
    const QString label_text = m3::loc(lang, "Notify on:", "Benachrichtigen bei:");
    QQuickItem* label = nullptr;
    (void)sw->grabWindow();
    wait_until([&] {
        const double y = top_of(switches[0]) + switches[0]->height() / 2;
        label = visible_text_item_near(sw->contentItem(), label_text, y);
        return label != nullptr && qAbs(top_of(label) + label->height() / 2 - y) < switches[0]->height() / 2;
    }, 2000);
    CHECK(12742, label != nullptr, "(a) no label «Notify on:»");
    CHECK(12755, wait_settled(sw, label).isEmpty(), "(a) the label does not settle");
    const double label_middle = top_of(label) + label->height() / 2;
    CHECK2(12747, label_middle > top_of(switches[0]), label_middle < top_of(switches[0]) + switches[0]->height(),
           "(a) the label is not beside the first switch");
    const double left = switches[0]->mapToScene(QPointF(0, 0)).x();
    for (QQuickItem* item : std::as_const(switches)) {
        CHECK(12748, qAbs(item->mapToScene(QPointF(0, 0)).x() - left) < 1.0, "(b) the switches do not share a column");
    }
    const double label_right = label->mapToScene(QPointF(label->width(), 0)).x();
    CHECK(12749, label_right <= left, "(b) the label is not left of the switches");
    for (int i = 1; i < switches.size(); ++i) {
        CHECK(12750, top_of(switches[i]) > top_of(switches[i - 1]), "(b) the switches are not in rows below each other");
    }
    return shot(sw, out_path, 12751);
}

// Opens the run detail page of `run_id` on tab `tab` and waits until its detail arrived.
QQuickItem* open_run_detail(QQuickWindow* w, const QString& run_id, int tab) {
    QMetaObject::invokeMethod(w, "openRunDetailById", Q_ARG(QVariant, run_id));
    QObject* backend = child_object(w, "appBackend");
    const bool loaded = wait_until([&] {
        finish_incubation(w);
        return backend && lookup(w, "runDetailPage") != nullptr && lookup(w, "runDetailTabBar") != nullptr
            && backend->property("selected_run_id").toString() == run_id
            && !backend->property("selected_run_title").toString().isEmpty();
    }, 10000);
    if (!loaded) {
        return nullptr;
    }
    lookup<QObject>(w, "runDetailTabBar")->setProperty("currentIndex", tab);
    finish_incubation(w);
    return lookup(w, "runDetailPage");
}

// Scrolls the run detail page to its top, where it starts.
void flick_to_top(QQuickWindow* w) {
    QObject* page = lookup<QObject>(w, "runDetailPage");
    if (auto* flick = page ? qvariant_cast<QQuickItem*>(page->property("flickable")) : nullptr) {
        flick->setProperty("contentY", 0.0);
    }
    QCoreApplication::processEvents();
}

// The delegate of row `row` of the log list, scrolled into view.
QQuickItem* log_row(QQuickItem* list, int row) {
    QMetaObject::invokeMethod(list, "positionViewAtIndex", Q_ARG(int, row), Q_ARG(int, 0));
    QCoreApplication::processEvents();
    auto* content = qvariant_cast<QQuickItem*>(list->property("contentItem"));
    const QList<QQuickItem*> items = content ? content->childItems() : QList<QQuickItem*>();
    for (QQuickItem* item : items) {
        if (item->property("index").isValid() && item->property("index").toInt() == row
            && item->property("lineText").isValid()) {
            return item;
        }
    }
    return nullptr;
}

QString child_text(QQuickItem* row, const char* name) {
    QObject* label = row ? child_object(row, name) : nullptr;
    return label ? label->property("text").toString() : QStringLiteral("<missing %1>").arg(QLatin1String(name));
}

// Whether `time` is a local time `HH:MM:SS` with `second` seconds: the seeded log has the
// time Kestic read each line, one second after the line before.
bool read_at(const QString& time, int second) {
    static const QRegularExpression shape(QStringLiteral("^\\d\\d:\\d\\d:(\\d\\d)$"));
    const QRegularExpressionMatch match = shape.match(time);
    return match.hasMatch() && match.captured(1).toInt() == second;
}

int log_texts(QAbstractItemModel* logs, const QString& lang) {
    const int rows = logs->rowCount();
    CHECK(12801, rows == 39, qPrintable(QStringLiteral("39 rows expected, got %1").arg(rows)));
    for (int r = 0; r < rows; ++r) {
        const QString text = role_value(logs, r, "lineText").toString();
        CHECK(12802, !text.contains(QLatin1String("message_type")) && !text.startsWith(QLatin1Char('{'))
                  && !text.startsWith(QLatin1Char('[')),
              qPrintable(QStringLiteral("(1a) row %1 shows JSON: %2").arg(r).arg(text)));
    }
    CHECK_EQ(12803, role_value(logs, 0, "lineText").toString(),
             m3::loc(lang, "New: /home/anna/docs/file-01.txt", "Neu: /home/anna/docs/file-01.txt"), "(1a) file row");
    CHECK_STARTS(12804, role_value(logs, 35, "lineText").toString(),
                 m3::loc(lang, "Backup finished: 30 new, 0 changed, 0 unchanged files", "Backup beendet: 30 neue, 0 geänderte, 0 unveränderte Dateien"),
                 "(1a) summary row");
    CHECK_EQ(12805, role_value(logs, 36, "lineText").toString(),
             m3::loc(lang, "Retention plan: keep 2, remove 1 snapshot", "Aufbewahrungsplan: 2 behalten, 1 Snapshot entfernen"),
             "(1a) retention row");
    CHECK_EQ(12806, role_value(logs, 33, "lineText").toString(),
             m3::loc(lang, "restic message brand_new: count: 3", "restic-Meldung brand_new: count: 3"), "(1b) unknown type");
    CHECK_EQ(12807, role_value(logs, 34, "lineText").toString(), QStringLiteral("Fatal: login failed for ***REDACTED***"),
             "(1c) redacted secret");
    int scanning = 0;
    int backing_up = 0;
    for (int r = 0; r < rows; ++r) {
        const QString text = role_value(logs, r, "lineText").toString();
        scanning += text.startsWith(m3::loc(lang, "Looking for files:", "Dateien werden gesucht:")) ? 1 : 0;
        backing_up += text.startsWith(m3::loc(lang, "Backing up:", "Sichern:")) ? 1 : 0;
    }
    CHECK2(12808, scanning == 1, backing_up == 1,
           qPrintable(QStringLiteral("(5b) %1 scanning and %2 backing-up rows, one each expected").arg(scanning).arg(backing_up)));
    const QString progress_time = role_value(logs, 32, "timeText").toString();
    CHECK(12809, read_at(progress_time, 34),
          qPrintable(QStringLiteral("(5a) time of the last progress line: %1, not HH:MM:34").arg(progress_time)));
    return 0;
}

int log_filter(QQuickWindow* w, QAbstractItemModel* logs) {
    QObject* combo = lookup<QObject>(w, "runLogFilterCombo");
    QObject* search = lookup<QObject>(w, "runLogSearchField");
    CHECK2(12810, combo != nullptr, search != nullptr, "filter or search field missing");
    // The detail pane of every smoke layout is too narrow for the search field next to the
    // filter and the buttons: it gets a row of its own, as wide as the toolbar.
    auto* search_item = qobject_cast<QQuickItem*>(search);
    auto* combo_item = qobject_cast<QQuickItem*>(combo);
    CHECK2(12845, search_item != nullptr, combo_item != nullptr, "search field or filter is no item");
    CHECK(12846, search_item->isVisible() && search_item->width() >= 200.0,
          qPrintable(QStringLiteral("(2a) the search field is %1 px wide, too narrow to use").arg(search_item->width())));
    CHECK(12847, search_item->y() + search_item->height() <= combo_item->y(),
          "(2a) the search field shares its row with the filter and the buttons");
    auto choose = [&](int index) {
        combo->setProperty("currentIndex", index);
        QMetaObject::invokeMethod(combo, "activated", Q_ARG(int, index));
        finish_incubation(w);
    };
    choose(2);
    CHECK(12811, logs->rowCount() == 2, qPrintable(QStringLiteral("(2a) «Errors» shows %1 rows, not 2").arg(logs->rowCount())));
    choose(1);
    CHECK(12812, logs->rowCount() == 4, qPrintable(QStringLiteral("(2a) «Warnings» shows %1 rows, not 4").arg(logs->rowCount())));
    search->setProperty("text", QStringLiteral("permission"));
    finish_incubation(w);
    CHECK(12813, logs->rowCount() == 1, qPrintable(QStringLiteral("(2a) search in «Warnings» shows %1 rows, not 1").arg(logs->rowCount())));
    choose(0);
    for (const char* raw_word : { "message_type", "files_new", "archival" }) {
        search->setProperty("text", QString::fromLatin1(raw_word));
        finish_incubation(w);
        CHECK(12814, logs->rowCount() == 0,
              qPrintable(QStringLiteral("(2b) «%1» of the raw JSON finds %2 rows").arg(QLatin1String(raw_word)).arg(logs->rowCount())));
    }
    search->setProperty("text", QString());
    finish_incubation(w);
    CHECK(12815, logs->rowCount() == 39, "the cleared filter shows all rows again");
    return 0;
}

int log_copy(QQuickWindow* w, const QString& lang) {
    QQuickItem* copy = find_visible_item_by_text(w->contentItem(), { m3::loc(lang, "Copy Log", "Protokoll kopieren") });
    QQuickItem* open = find_visible_item_by_text(w->contentItem(), { m3::loc(lang, "Open Log File", "Protokolldatei öffnen") });
    CHECK2(12816, copy != nullptr, open != nullptr, "«Copy Log» or «Open Log File» missing");
    CHECK(12817, open->isEnabled(), "(3b) «Open Log File» is disabled");
    QObject* backend = child_object(w, "appBackend");
    QFile raw_log(backend ? backend->property("selected_run_log_path").toString() : QString());
    CHECK(12842, raw_log.open(QIODevice::ReadOnly), "(3b) the log file of «Open Log File» cannot be read");
    const QString raw_text = QString::fromUtf8(raw_log.readAll());
    CHECK(12843, raw_text.contains(QLatin1String("\"message_type\":\"error\"")),
          "(3b) the log file does not hold restic's raw JSON lines");
    QGuiApplication::clipboard()->clear();
    CHECK(12818, click_ui_item(w, copy, "Copy Log"), "click on «Copy Log» failed");
    QString copied;
    wait_until([&] {
        copied = QGuiApplication::clipboard()->text();
        return !copied.isEmpty();
    }, 2000);
    const QStringList lines = copied.split(QLatin1Char('\n'));
    CHECK(12819, lines.size() == 39, qPrintable(QStringLiteral("(3a) %1 copied lines, not 39").arg(lines.size())));
    CHECK(12820, !copied.contains(QLatin1String("message_type")) && !copied.contains(QLatin1Char('{')), "(3a) JSON copied");
    const QString error_line = lines.value(31);
    const QString error_suffix = m3::loc(lang, "  Error  open /home/anna/docs/locked.txt: permission denied",
                                         "  Fehler  open /home/anna/docs/locked.txt: permission denied");
    CHECK(12821, error_line.endsWith(error_suffix), qPrintable(QStringLiteral("(3a) copied error line: %1").arg(error_line)));
    CHECK(12844, read_at(error_line.chopped(error_suffix.size()), 33),
          qPrintable(QStringLiteral("(3a) time of the copied error line: %1").arg(error_line)));
    CHECK(12822, copied.contains(QLatin1String("***REDACTED***")), "(3a) the redaction is copied");
    return 0;
}

int log_rows_shown(QQuickWindow* w, QQuickItem* list, const QString& lang) {
    struct Expect { int row; int second; const char* icon; const char* en; const char* de; };
    for (const Expect& e : { Expect { 31, 33, "dialog-error-symbolic", "Error", "Fehler" }, Expect { 37, 39, "dialog-warning-symbolic", "Warning", "Warnung" } }) {
        QQuickItem* row = log_row(list, e.row);
        CHECK(12823, row != nullptr, qPrintable(QStringLiteral("row %1 not shown").arg(e.row)));
        const QString word = m3::loc(lang, e.en, e.de);
        CHECK_EQ(12824, child_text(row, "runLogSeverityLabel"), word, "(5c) severity word");
        QObject* icon = child_object(row, "runLogSeverityIcon");
        CHECK2(12825, icon != nullptr, icon && icon->property("visible").toBool(), "(5c) severity icon missing");
        CHECK_EQ(12826, icon->property("source").toString(), QString::fromLatin1(e.icon), "(5c) severity icon");
        const QString time = child_text(row, "runLogTimeLabel");
        CHECK(12827, read_at(time, e.second), qPrintable(QStringLiteral("(5a) time column of row %1: %2").arg(e.row).arg(time)));
        CHECK_STARTS(12828, m3::accessible_name(row), word + QStringLiteral(": "), "(6a) accessible name");
    }
    QQuickItem* info = log_row(list, 32);
    CHECK(12829, info != nullptr, "progress row not shown");
    const QString info_time = child_text(info, "runLogTimeLabel");
    CHECK(12830, read_at(info_time, 34), qPrintable(QStringLiteral("(5a) time column: %1").arg(info_time)));
    CHECK_EQ(12831, child_text(info, "runLogSeverityLabel"), QStringLiteral("Info"), "(5a) severity column");
    QObject* info_icon = child_object(info, "runLogSeverityIcon");
    CHECK(12832, info_icon && info_icon->property("source").toString().isEmpty(), "an information row shows a severity icon");
    QQuickItem* severity = qobject_cast<QQuickItem*>(child_object(info, "runLogSeverityLabel"));
    QQuickItem* warning = log_row(list, 37);
    QQuickItem* warning_word = warning ? qobject_cast<QQuickItem*>(child_object(warning, "runLogSeverityLabel")) : nullptr;
    CHECK2(12840, severity != nullptr, warning_word != nullptr, "severity labels missing");
    CHECK(12841, !warning_word->property("truncated").toBool() && warning_word->width() >= warning_word->implicitWidth(),
          "(5c) the severity word is cut off");

    // (5d): at the end the last row lies whole inside the list, and the list inside the page.
    flick_to_top(w);
    QMetaObject::invokeMethod(list, "positionViewAtEnd");
    QCoreApplication::processEvents();
    QQuickItem* last = log_row(list, 38);
    CHECK(12833, last != nullptr, "last row not shown");
    QMetaObject::invokeMethod(list, "positionViewAtEnd");
    QCoreApplication::processEvents();
    const double list_top = list->mapToScene(QPointF(0, 0)).y();
    const double list_bottom = list->mapToScene(QPointF(0, list->height())).y();
    const double row_top = last->mapToScene(QPointF(0, 0)).y();
    const double row_bottom = last->mapToScene(QPointF(0, last->height())).y();
    CHECK(12834, row_top >= list_top - 0.5 && row_bottom <= list_bottom + 0.5,
          qPrintable(QStringLiteral("(5d) last row %1–%2 outside the list %3–%4").arg(row_top).arg(row_bottom).arg(list_top).arg(list_bottom)));
    auto* flick = qvariant_cast<QQuickItem*>(lookup<QObject>(w, "runDetailPage")->property("flickable"));
    CHECK(12839, flick != nullptr, "page flickable missing");
    const double page_bottom = flick->mapToScene(QPointF(0, flick->height())).y();
    CHECK(12835, list_bottom <= page_bottom + 0.5,
          qPrintable(QStringLiteral("(5d) the list ends at %1 below the page (%2)").arg(list_bottom).arg(page_bottom)));
    return 0;
}

// AC-M6-12-1 to -3, -5 and -6: the tab «Log» of the seeded backup run.
int log_view_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    QQuickItem* page = open_run_detail(w, qEnvironmentVariable("KESTIC_SMOKE_RUN_ID"), 1);
    CHECK(12800, page != nullptr, "the run detail page did not load");
    QAbstractItemModel* logs = model_named(w, "runLogsModel");
    CHECK(12836, logs != nullptr && wait_until([&] { return logs->rowCount() > 0; }, 5000), "no log rows");
    CHECK_RC(log_texts(logs, lang));
    CHECK_RC(log_filter(w, logs));
    CHECK_RC(log_copy(w, lang));
    QQuickItem* list = lookup(w, "runLogsListView");
    CHECK(12837, list != nullptr, "runLogsListView missing");
    CHECK_RC(log_rows_shown(w, list, lang));
    // The screenshot shows the end of the log: the error, the progress and the summary rows.
    flick_to_top(w);
    QMetaObject::invokeMethod(list, "positionViewAtEnd");
    QCoreApplication::processEvents();
    return shot(w, out_path, 12838);
}

// AC-M6-12-4: the tab «Result» of the maintenance runs with and without `prune --json`.
int clean_up_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    CHECK(12850, open_run_detail(w, qEnvironmentVariable("KESTIC_SMOKE_TEXT_CLEAN_UP_RUN_ID"), 0) != nullptr,
          "the run detail page of the text run did not load");
    QQuickItem* table = lookup(w, "runCleanUpTable");
    CHECK(12851, table != nullptr && !table->isVisible(), "(c) a table without prune --json");
    QObject* result = lookup<QObject>(w, "runResultSummaryLabel");
    CHECK(12852, result != nullptr, "runResultSummaryLabel missing");
    CHECK_EQ(12853, result->property("text").toString().split(QLatin1Char('\n')).value(1),
             m3::loc(lang, "Clean up: 1.0 MB freed", "Aufräumen: 1,0 MB freigegeben"), "(c) the text as before");

    CHECK(12854, open_run_detail(w, qEnvironmentVariable("KESTIC_SMOKE_CLEAN_UP_RUN_ID"), 0) != nullptr,
          "the run detail page of the JSON run did not load");
    table = lookup(w, "runCleanUpTable");
    CHECK(12855, table != nullptr && wait_until([&] { return table->isVisible(); }, 3000), "(a) no clean-up table");
    QStringList cells;
    const auto cell_objects = objects_named(w, "runCleanUpCell");
    for (QObject* cell : cell_objects) {
        cells << cell->property("text").toString();
    }
    const QStringList expected = lang == QLatin1String("de")
        ? QStringList { "Umgepackt", "3", "1,0 MB", "Entfernt", "2", "400 KB", "Gelöscht", "3", "887 B",
                        "Insgesamt freigegeben", "5", "401 KB", "Verbleibend", "5", "601 KB",
                        "Unbenutzt nach dem Aufräumen", "–", "0 B" }
        : QStringList { "Repacked", "3", "1.0 MB", "Removed", "2", "400 KB", "Deleted", "3", "887 B",
                        "Total freed", "5", "401 KB", "Remaining", "5", "601 KB",
                        "Unused after clean up", "–", "0 B" };
    CHECK_EQ(12856, cells.join(QLatin1Char('|')), expected.join(QLatin1Char('|')), "(a) rows and cells");
    CHECK_EQ(12857, child_text(table, "runCleanUpBlobsHeader"), QStringLiteral("Blobs"), "(a) column blobs");
    CHECK_EQ(12858, child_text(table, "runCleanUpSizeHeader"), m3::loc(lang, "Size", "Grösse"), "(a) column size");
    result = lookup<QObject>(w, "runResultSummaryLabel");
    const QStringList lines = result->property("text").toString().split(QLatin1Char('\n'));
    CHECK_EQ(12859, lines.value(0), m3::loc(lang, "Documents: 2 snapshots removed", "Documents: 2 Snapshots entfernt"),
             "(b) removed snapshots");
    CHECK_EQ(12860, lines.value(2), m3::loc(lang, "Verify: no errors found", "Prüfen: keine Fehler gefunden"), "(b) check result");
    return shot(w, out_path, 12861);
}

// AC-M7-510-1 and AC-M7-510-2: raw JSON arrays summarized in Info rows, error lines use
// Kirigami.Theme.negativeTextColor in both Breeze Light and Breeze Dark.
int log_json_dark_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    QQuickItem* page = open_run_detail(w, qEnvironmentVariable("KESTIC_SMOKE_RUN_ID"), 1);
    CHECK(12870, page != nullptr, "the run detail page did not load");
    QAbstractItemModel* logs = model_named(w, "runLogsModel");
    CHECK(12871, logs != nullptr && wait_until([&] { return logs->rowCount() == 4; }, 5000), "expected 4 log rows");
    for (int r = 0; r < logs->rowCount(); ++r) {
        const QString text = role_value(logs, r, "lineText").toString();
        CHECK(12872, !text.contains(QLatin1Char('{')) && !text.contains(QLatin1Char('['))
                  && !text.contains(QLatin1String("short_id")) && !text.contains(QLatin1String("message_type")),
              qPrintable(QStringLiteral("(510-1a) row %1 shows raw JSON: %2").arg(r).arg(text)));
    }
    CHECK_EQ(12873, role_value(logs, 0, "lineText").toString(),
             m3::loc(lang, "Snapshots listed: 2 snapshots", "Snapshots abgerufen: 2 Snapshots"),
             "(510-1a) snapshots summary");
    CHECK_EQ(12874, role_value(logs, 1, "lineText").toString(),
             m3::loc(lang, "Locks listed: 1 lock", "Sperren abgerufen: 1 Sperre"),
             "(510-1a) locks summary");
    CHECK_EQ(12875, role_value(logs, 2, "lineText").toString(),
             m3::loc(lang, "restic output: empty list", "restic-Ausgabe: leere Liste"),
             "(510-1b) empty list summary");

    QQuickItem* list = lookup(w, "runLogsListView");
    CHECK(12876, list != nullptr, "runLogsListView missing");
    QQuickItem* err_row = nullptr;
    CHECK(12877, wait_until([&] {
        finish_incubation(w);
        err_row = log_row(list, 3);
        return err_row != nullptr;
    }, 5000), "error row missing");
    QObject* err_label = child_object(err_row, "runLogTextLabel");
    QObject* sev_label = child_object(err_row, "runLogSeverityLabel");
    CHECK2(12878, err_label != nullptr, sev_label != nullptr, "error row labels missing");
    QQmlExpression neg_expr(qmlContext(err_row), err_row, QStringLiteral("Kirigami.Theme.negativeTextColor"));
    QQmlExpression bg_expr(qmlContext(err_row), err_row, QStringLiteral("Kirigami.Theme.backgroundColor"));
    const QColor neg = neg_expr.evaluate().value<QColor>();
    const QColor bg = bg_expr.evaluate().value<QColor>();
    const QColor text_color = err_label->property("color").value<QColor>();
    const QColor sev_color = sev_label->property("color").value<QColor>();
    auto rel_lum = [](const QColor& c) {
        auto lin = [](double v) { return v <= 0.03928 ? v / 12.92 : std::pow((v + 0.055) / 1.055, 2.4); };
        return 0.2126 * lin(c.redF()) + 0.7152 * lin(c.greenF()) + 0.0722 * lin(c.blueF());
    };
    const double l1 = std::max(rel_lum(text_color), rel_lum(bg));
    const double l2 = std::min(rel_lum(text_color), rel_lum(bg));
    const double contrast = (l1 + 0.05) / (l2 + 0.05);
    const bool is_dark = rel_lum(bg) < 0.2;
    if (is_dark) {
        CHECK2(12879, neg.isValid() && text_color == sev_color, contrast >= 4.5,
               qPrintable(QStringLiteral("(510-2a/b) dark error contrast %1 < 4.5 (neg=%2 text=%3 sev=%4 bg=%5)")
                          .arg(contrast).arg(neg.name(), text_color.name(), sev_color.name(), bg.name())));
    } else {
        CHECK2(12879, neg.isValid() && text_color == neg, sev_color == neg,
               "(510-2a) error row must use Kirigami.Theme.negativeTextColor");
    }
    CHECK(12880, text_color != bg, "(510-2b) error text color must differ from background");
    return shot(w, out_path, 12881);
}

// AC-M6-12-1 to -6: the scenes `m6-log-view` and `m6-log-clean-up` of the run detail page.
void run_log_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, const QString&, const QString&)> kScenarios[] = {
        { "m6-log-view", log_view_checks },
        { "m6-log-clean-up", clean_up_checks },
        { "m6-log-json-dark", log_json_dark_checks },
    };
    int rc = -1;
    if (auto* fn = find_scenario(kScenarios, scene)) {
        rc = fn(window, lang, out_path);
    }
    exit_scenario("M6", scene, rc, 12899, *warnings);
}

} // namespace

// AC-M6-27-1, -2: the scenes `m6-settings-links` and `m6-settings-links-missing` of the buttons
// that open System Settings.
void run_settings_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, const QString&, const QString&)> kScenarios[] = {
        { "m6-settings-links", settings_links_checks },
        { "m6-settings-links-missing", settings_links_missing_checks },
        { "m6-settings-notifications", settings_notifications_checks },
    };
    int rc = -1;
    if (auto* fn = find_scenario(kScenarios, scene)) {
        rc = fn(window, lang, out_path);
    }
    exit_scenario("M6", scene, rc, 12799, *warnings);
}

void run_m6_smoke_scenario(
    QQuickWindow* window,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& scen,
    const QString& out_path,
    const QString& lang,
    qint64 since_load_ms
) {
    using Fn = void (*)(QQuickWindow*, QObject*, const std::shared_ptr<QStringList>&, const QString&, const QString&, qint64);
    static const NamedScenario<Fn> kM6Scenarios[] = {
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
        { "m6-slow-stale", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_slow_stale_scene(w, b, warn, out);
        } },
        { "m6-slow-queries", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString&, qint64) {
            run_slow_queries_scene(w, b, warn, out);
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
        { "m6-49-show-command", [](QQuickWindow* w, QObject* b, const auto& warn, const QString& out, const QString& lang, qint64) {
            run_m6_49_show_command_scene(w, b, warn, out, lang);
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
    } else if (scen.startsWith(QLatin1String("m6-s09-"))) {
        run_m6_s09_scene(window, backend, scen, warnings, out_path, lang);
    } else if (auto* fn = find_scenario_by_prefix(kM6Prefixes, scen)) {
        fn(window, scen, warnings, out_path, lang);
    } else {
        smoke_fail("M6", 99, QStringLiteral("unknown scenario %1").arg(scen));
    }
}

} // namespace kestic::smoke
