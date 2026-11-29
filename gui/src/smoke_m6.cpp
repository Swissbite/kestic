// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke_m6.h"
#include "src/smoke_helper.h"
#include "src/smoke_m3_util.h"
#include <QAbstractItemModel>
#include <QJSValue>
#include <QJsonArray>
#include <QJsonDocument>
#include <QClipboard>
#include <QFile>
#include <QGuiApplication>
#include <QJsonObject>
#include <QQmlComponent>
#include <QQmlContext>
#include <QQmlEngine>
#include <QQmlExpression>
#include <QPointer>
#include <QUrl>
#include <chrono>
#include <cmath>

namespace kestic::smoke {

using namespace std::chrono_literals;

namespace {

// Counts the answers of the daemon calls the window made (`daemonCallDone`), by request.
const char* const ANSWERS_QML = R"(
import QtQuick
QtObject {
    property var answers: ({})
    property int count: 0
    property Connections watch: Connections {
        target: appBackend
        function onDaemonCallDone(request, ok, result) {
            answers[request] = result;
            count += 1;
        }
    }
}
)";

const char* const BROWSE_QML = R"(
import net.daester.kestic 1.0
SnapshotBrowseModel {}
)";

const char* const DIFF_QML = R"(
import net.daester.kestic 1.0
SnapshotDiffModel {}
)";

const char* const DRAFT_QML = R"(
import net.daester.kestic 1.0
DestinationDraft { appBackend: root.backendRef }
)";

// Creates the QML object `source` in the context of the main window.
QObject* create_in_window(QQuickWindow* window, const char* source) {
    QQmlContext* context = qmlContext(window);
    QQmlComponent component(context->engine());
    component.setData(QByteArray(source), QUrl());
    QObject* object = component.create(context);
    if (object) {
        object->setParent(window);
    }
    return object;
}

// The answer to `request`, empty while none arrived.
QString answer_of(QObject* answers, int request) {
    const QVariantMap map = answers->property("answers").value<QJSValue>().toVariant().toMap();
    return map.value(QString::number(request)).toString();
}

bool answered(QObject* answers, int request) {
    const QVariantMap map = answers->property("answers").value<QJSValue>().toVariant().toMap();
    return map.contains(QString::number(request));
}

// `text` as a JavaScript string literal.
QString js_text(const QString& text) {
    return QString::fromUtf8(QJsonDocument(QJsonArray{text}).toJson(QJsonDocument::Compact)).mid(1).chopped(1);
}

// The row of the search hit at `path` on the search page, -1 while it is not listed.
int search_hit_row(QQuickWindow* window, const QString& path) {
    auto* hits = qobject_cast<QAbstractItemModel*>(child_object(window, "snapshotSearchModel"));
    for (int row = 0; hits && row < hits->rowCount(); ++row) {
        if (hits->data(hits->index(row, 0), 0).toString() == path) return row;
    }
    return -1;
}

bool can_fetch_more(QObject* model) {
    auto* listed = qobject_cast<QAbstractItemModel*>(model);
    return listed && listed->canFetchMore(QModelIndex());
}

int rows_of(QObject* model) {
    auto* listed = qobject_cast<QAbstractItemModel*>(model);
    return listed ? listed->rowCount() : -1;
}

// requests_at_once for `call`, which also records the request it returns under `method`.
bool recorded_request_at_once(QMap<QString, int>& requests, int code, const char* method,
    const std::function<int()>& call) {
    return requests_at_once(code, method, [&]() {
        const int request = call();
        requests.insert(QLatin1String(method), request);
        return request;
    });
}

} // namespace

// AC-M6-33-1: every reply comes 5 s late. Answers that arrive after the window moved on do not
// count: (a) a connection test answered after the form changed leaves the form untested; (b) a
// dry run whose page closed before it started is cancelled (the test watches for the cancel);
// (c) a further page answered after the filter changed does not stop the list from loading more;
// (d) a search hit beyond the first page of its folder becomes the current row once its page
// arrived; (e) a hit the user left for a filter before its page arrived is no longer looked for;
// (f) a hit above the snapshot's top folder is still found after the page checked that folder.
void run_slow_stale_scene(QQuickWindow* window, QObject* backend,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path) {
    const QString bid = qEnvironmentVariable("KESTIC_TEST_BACKUP");
    const QString dest = qEnvironmentVariable("KESTIC_TEST_DEST");
    const QString snapshot = qEnvironmentVariable("KESTIC_TEST_SNAPSHOT");
    const QString source = qEnvironmentVariable("KESTIC_TEST_SOURCE");
    const QString probe = qEnvironmentVariable("KESTIC_TEST_PROBE");
    SMOKE_CHECK("M6", 12138, !bid.isEmpty() && !dest.isEmpty() && !snapshot.isEmpty() && !source.isEmpty() && !probe.isEmpty(),
        "precondition: backup, destination, snapshot and paths");
    QObject* answers = create_in_window(window, ANSWERS_QML);
    QObject* draft = create_in_window(window, DRAFT_QML);
    QObject* browse = create_in_window(window, BROWSE_QML);
    SMOKE_CHECK3("M6", 12139, answers, draft, browse, "precondition: the QML helpers");
    auto step = std::make_shared<int>(-1);
    auto dry_run = std::make_shared<int>(0);
    auto settle = std::make_shared<QElapsedTimer>();
    auto waited = std::make_shared<QElapsedTimer>();
    waited->start();
    auto* poll = new QTimer(window);
    QObject::connect(poll, &QTimer::timeout, window, [=]() {
        if (waited->elapsed() > 240000) {
            poll->stop();
            smoke_fail("M6", 12140, *step == 4 ? QStringLiteral("(c) the list loads no further pages after a further page arrived for an old filter")
                : *step == 6 ? QStringLiteral("(d) a search hit beyond the first page of its folder never became the current row")
                : *step == 11 ? QStringLiteral("(f) a hit above the snapshot's top folder never became the current row")
                : QStringLiteral("timed out at step %1").arg(*step));
            return;
        }
        switch (*step) {
        case -1:
            if (!backend->property("daemon_reachable").toBool() || backup_id_at(window, 0).isEmpty()) return;
            break;
        case 0:
            draft->setProperty("name", QStringLiteral("Probe"));
            draft->setProperty("location", probe + QStringLiteral("/a"));
            draft->setProperty("repoPassword", QStringLiteral("probe-password"));
            QMetaObject::invokeMethod(draft, "runConnectionTest");
            SMOKE_CHECK("M6", 12141, draft->property("testing").toBool(), "precondition: the connection test runs");
            draft->setProperty("location", probe + QStringLiteral("/b"));
            SMOKE_CHECK("M6", 12142, !draft->property("testing").toBool(),
                "(a) after the location changed the form still shows the test of the old location");
            *dry_run = 0;
            QMetaObject::invokeMethod(backend, "startBackupDryRun", Q_RETURN_ARG(int, *dry_run), Q_ARG(QString, bid),
                Q_ARG(QString, QString()));
            QMetaObject::invokeMethod(backend, "forgetDaemonCall", Q_ARG(int, *dry_run));
            QMetaObject::invokeMethod(browse, "open", Q_ARG(QString, dest), Q_ARG(QString, snapshot), Q_ARG(QString, source));
            break;
        case 1:
            if (browse->property("state").toString() == QLatin1String("running")) {
                QMetaObject::invokeMethod(browse, "poll");
                return;
            }
            SMOKE_CHECK2("M6", 12143, rows_of(browse) > 0, can_fetch_more(browse),
                "precondition: the folder list holds more than one page");
            qobject_cast<QAbstractItemModel*>(browse)->fetchMore(QModelIndex());
            QMetaObject::invokeMethod(browse, "setFilter", Q_ARG(QString, QStringLiteral("file-1")));
            break;
        case 2: {
            // Both answers (the further page, then the filtered list) are in.
            const int filtered = rows_of(browse);
            if (filtered <= 0 || can_fetch_more(browse) || filtered >= 200) return;
            QMetaObject::invokeMethod(browse, "setFilter", Q_ARG(QString, QString()));
            break;
        }
        case 3:
            // The old connection test has answered (its request is no longer waited for).
            if (rows_of(browse) < 200 || draft->property("testAnswer").value<QObject*>()->property("waiting").toBool()
                || !answered(answers, *dry_run)) {
                return;
            }
            SMOKE_CHECK("M6", 12144, !draft->property("connectionVerified").toBool(),
                "(a) a connection test answered for the old location marks the changed form as tested");
            SMOKE_CHECK("M6", 12145, answer_of(answers, *dry_run).isEmpty(),
                "(b) the dry run nobody follows was handed to the window");
            qobject_cast<QAbstractItemModel*>(browse)->fetchMore(QModelIndex());
            break;
        case 4:
            // The timeout fails the scene when no further page arrives.
            if (rows_of(browse) <= 200) return;
            // (d) The way a user gets to a hit: the restore area, the backup's snapshots, a
            // search, then [Show] on the hit beyond the first page of its folder.
            QMetaObject::invokeMethod(window, "openRestoreSnapshots", Q_ARG(QVariant, bid));
            QMetaObject::invokeMethod(window, "openSnapshotSearch", Q_ARG(QVariant, bid),
                Q_ARG(QVariant, QStringLiteral("file-9")));
            break;
        case 5: {
            const int hit = search_hit_row(window, source + QStringLiteral("/file-99"));
            if (hit < 0) return;
            QMetaObject::invokeMethod(child_object(window, "restoreSearchPage"), "showHit", Q_ARG(QVariant, hit));
            break;
        }
        case 6: {
            QQuickItem* list = child_item(window, "browseListView");
            if (!list || list->property("currentIndex").toInt() < 200) return;
            auto* rows = qobject_cast<QAbstractItemModel*>(list->property("model").value<QObject*>());
            SMOKE_CHECK2("M6", 12146, rows, rows->data(rows->index(list->property("currentIndex").toInt(), 0), 0).toString()
                    == source + QStringLiteral("/file-99"),
                QStringLiteral("(d) the current row %1 is '%2', not the search hit")
                    .arg(list->property("currentIndex").toInt())
                    .arg(rows ? rows->data(rows->index(list->property("currentIndex").toInt(), 0), 0).toString() : QString()));
            SMOKE_CHECK("M6", 12147, !child_item(window, "restoreBrowsePage")->property("title").toString().isEmpty(),
                "the snapshot browser has no title for its breadcrumb");
            // (e) The next hit, left for a filter before its page arrived.
            QMetaObject::invokeMethod(window, "popSubPage");
            break;
        }
        case 7: {
            if (child_item(window, "restoreBrowsePage")) return;
            const int hit = search_hit_row(window, source + QStringLiteral("/file-98"));
            SMOKE_CHECK("M6", 12148, hit >= 0, "precondition: the hit file-98");
            QMetaObject::invokeMethod(child_object(window, "restoreSearchPage"), "showHit", Q_ARG(QVariant, hit));
            break;
        }
        case 8: {
            QQuickItem* page = child_item(window, "restoreBrowsePage");
            if (!page || page->property("focusPages").toInt() == 0) return;
            QMetaObject::invokeMethod(child_object(window, "browseFilterField"), "filterRequested",
                Q_ARG(QString, QStringLiteral("file-1")));
            settle->start();
            break;
        }
        case 9: {
            QQuickItem* page = child_item(window, "restoreBrowsePage");
            QQuickItem* list = child_item(window, "browseListView");
            // The filtered list and the page the hit asked for are in.
            if (!list || list->property("count").toInt() >= 200 || settle->elapsed() < 12000) return;
            SMOKE_CHECK("M6", 12149, page->property("focusPath").toString().isEmpty(),
                "(e) a hit the user left for a filter is still looked for");
            QMetaObject::invokeMethod(window, "popSubPage");
            break;
        }
        case 10: {
            if (child_item(window, "restoreBrowsePage")) return;
            // (f) A hit that is a folder above the top folder. In the app the top folder is the
            // snapshot's start folder, and the folders above it hold one entry each, so the scene
            // opens the browser as [Show] does but names a deeper top folder (`sub/deeper`): the
            // hit `sub` is then beyond the first page of the start folder.
            auto* hits = qobject_cast<QAbstractItemModel*>(child_object(window, "snapshotSearchModel"));
            const int any = search_hit_row(window, source + QStringLiteral("/file-99"));
            SMOKE_CHECK2("M6", 12150, hits, any >= 0, "precondition: a hit with its snapshot text");
            const QString snapshot_text = hits->data(hits->index(any, 0), 2).toString();
            QQmlExpression open(qmlContext(window), window, QStringLiteral(
                "pushSubPageAtDepth(restoreBrowseComponent.createObject(pageStack, {destinationId: %1, snapshotId: %2,"
                " startDir: %3, topDir: %4, focusPath: %5, focusIsDir: true, snapshotTitle: %6}), 3)")
                .arg(js_text(dest), js_text(snapshot), js_text(source), js_text(source + QStringLiteral("/sub/deeper")),
                    js_text(source + QStringLiteral("/sub")), js_text(snapshot_text)));
            open.evaluate();
            SMOKE_CHECK("M6", 12151, !open.hasError(), open.error().toString());
            break;
        }
        case 11: {
            QQuickItem* list = child_item(window, "browseListView");
            const int row = list ? list->property("currentIndex").toInt() : -1;
            if (row < 200) return;
            poll->stop();
            auto* rows = qobject_cast<QAbstractItemModel*>(list->property("model").value<QObject*>());
            SMOKE_CHECK2("M6", 12152, rows, rows->data(rows->index(row, 0), 0).toString() == source + QStringLiteral("/sub"),
                "(f) the current row is not the hit above the snapshot's top folder");
            SMOKE_CHECK("M6", 12153, !child_item(window, "restoreBrowsePage")->property("title").toString().isEmpty(),
                "the snapshot browser has no title for its breadcrumb");
            smoke_finish("M6", warnings.get(), window, out_path);
            return;
        }
        }
        ++*step;
    });
    poll->start(250ms);
}

// AC-M6-33-1: every reply comes 5 s late. (a) The previews, exclude helpers, source checks,
// connection test, restic source and the snapshot queries of a folder list and a comparison
// return at once and the main thread never pauses longer than 100 ms; (b) their answers arrive,
// the comparison with its kinds of change and without a later reset of its list.
void run_slow_queries_scene(QQuickWindow* window, QObject* backend,
    const std::shared_ptr<QStringList>& warnings, const QString& out_path) {
    const QString bid = qEnvironmentVariable("KESTIC_TEST_BACKUP");
    const QString dest = qEnvironmentVariable("KESTIC_TEST_DEST");
    const QString snapshot = qEnvironmentVariable("KESTIC_TEST_SNAPSHOT");
    const QString later = qEnvironmentVariable("KESTIC_TEST_SNAPSHOT_B");
    const QString source = qEnvironmentVariable("KESTIC_TEST_SOURCE");
    const QString probe = qEnvironmentVariable("KESTIC_TEST_PROBE");
    SMOKE_CHECK("M6", 100, !bid.isEmpty() && !dest.isEmpty() && !snapshot.isEmpty() && !later.isEmpty()
            && !source.isEmpty() && !probe.isEmpty(),
        "precondition: backup, destination, snapshots and paths");
    QObject* answers = create_in_window(window, ANSWERS_QML);
    SMOKE_CHECK("M6", 12154, answers, "precondition: the answer counter");
    auto stop = std::make_shared<bool>(false);
    auto building = std::make_shared<bool>(false);
    auto largest_gap = watch_main_thread_gaps(window, stop, building);
    auto requests = std::make_shared<QMap<QString, int>>();
    auto browse = std::make_shared<QObject*>(nullptr);
    auto diff = std::make_shared<QObject*>(nullptr);
    // Resets of the comparison's list, and their number once it was done.
    auto diff_resets = std::make_shared<int>(0);
    auto resets_when_done = std::make_shared<int>(-1);
    auto since_done = std::make_shared<QElapsedTimer>();
    auto step = std::make_shared<int>(-1);
    auto waited = std::make_shared<QElapsedTimer>();
    waited->start();
    auto* poll = new QTimer(window);
    const QString excludes = QStringLiteral(R"({"folders":["/tmp"],"patterns":"*.tmp\n","exclude_caches":true})");
    const QString retention = QStringLiteral(R"({"keep_last":3})");
    const QString fields = QString::fromUtf8(QJsonDocument(QJsonObject{{"kind", "local"}, {"name", "Probe"},
        {"location", probe}, {"username", ""}, {"endpoint", ""}, {"bucket", ""}, {"path", ""}, {"region", ""},
        {"host", ""}, {"port", 22}, {"env", QJsonArray()}}).toJson(QJsonDocument::Compact));
    QObject::connect(poll, &QTimer::timeout, window, [=]() {
        if (waited->elapsed() > 120000) {
            poll->stop();
            smoke_fail("M6", 12155, QStringLiteral("timed out at step %1").arg(*step));
            return;
        }
        if (*step < 0) {
            if (backend->property("daemon_reachable").toBool() && !backup_id_at(window, 0).isEmpty()) {
                *step = 0;
            }
            return;
        }
        // One call per tick, so each pause of the main thread belongs to one call.
        bool ok = true;
        switch ((*step)++) {
        case 0:
            ok = recorded_request_at_once(*requests, 102, "lintExcludes", [&]() {
                int r = 0;
                QMetaObject::invokeMethod(backend, "lintExcludes", Q_RETURN_ARG(int, r), Q_ARG(QString, excludes));
                return r;
            });
            break;
        case 1:
            ok = recorded_request_at_once(*requests, 103, "testExcludePath", [&]() {
                int r = 0;
                QMetaObject::invokeMethod(backend, "testExcludePath", Q_RETURN_ARG(int, r), Q_ARG(QString, bid),
                    Q_ARG(QString, excludes), Q_ARG(QString, QStringLiteral("/tmp/a.tmp")));
                return r;
            });
            break;
        case 2:
            ok = recorded_request_at_once(*requests, 104, "formatExcludeRuleForItem", [&]() {
                int r = 0;
                QMetaObject::invokeMethod(backend, "formatExcludeRuleForItem", Q_RETURN_ARG(int, r),
                    Q_ARG(QString, source + QStringLiteral("/file.txt")));
                return r;
            });
            break;
        case 3:
            ok = recorded_request_at_once(*requests, 105, "detectSource", [&]() {
                int r = 0;
                QMetaObject::invokeMethod(backend, "detectSource", Q_RETURN_ARG(int, r), Q_ARG(QString, source));
                return r;
            });
            break;
        case 4:
            ok = recorded_request_at_once(*requests, 106, "checkNestedSources", [&]() {
                int r = 0;
                QMetaObject::invokeMethod(backend, "checkNestedSources", Q_RETURN_ARG(int, r), Q_ARG(QString, QString()),
                    Q_ARG(QString, source), Q_ARG(QString, dest));
                return r;
            });
            break;
        case 5:
            ok = recorded_request_at_once(*requests, 107, "startBackupDryRun", [&]() {
                int r = 0;
                QMetaObject::invokeMethod(backend, "startBackupDryRun", Q_RETURN_ARG(int, r), Q_ARG(QString, bid),
                    Q_ARG(QString, QString()));
                return r;
            });
            break;
        case 6:
            ok = recorded_request_at_once(*requests, 108, "startRetentionPreview", [&]() {
                int r = 0;
                QMetaObject::invokeMethod(backend, "startRetentionPreview", Q_RETURN_ARG(int, r), Q_ARG(QString, bid),
                    Q_ARG(QString, retention));
                return r;
            });
            break;
        case 7:
            ok = recorded_request_at_once(*requests, 109, "testDestination", [&]() {
                int r = 0;
                QMetaObject::invokeMethod(backend, "testDestination", Q_RETURN_ARG(int, r), Q_ARG(QString, fields),
                    Q_ARG(QString, QStringLiteral("init")), Q_ARG(QString, QStringLiteral("probe-password")),
                    Q_ARG(QString, QStringLiteral("{}")));
                return r;
            });
            break;
        case 8:
            ok = recorded_request_at_once(*requests, 110, "applyResticSource", [&]() {
                int r = 0;
                QMetaObject::invokeMethod(backend, "applyResticSource", Q_RETURN_ARG(int, r),
                    Q_ARG(QString, QStringLiteral("automatic")), Q_ARG(QString, QString()));
                return r;
            });
            break;
        case 9:
            // Making the model is QML work, not a wait for the daemon.
            *building = true;
            *browse = create_in_window(window, BROWSE_QML);
            *diff = create_in_window(window, DIFF_QML);
            SMOKE_CHECK2("M6", 12156, *browse, *diff, "the list models could not be made");
            QObject::connect(qobject_cast<QAbstractItemModel*>(*diff), &QAbstractItemModel::modelReset, window,
                [diff_resets]() { ++*diff_resets; });
            break;
        case 10: {
            QElapsedTimer took;
            took.start();
            QMetaObject::invokeMethod(*browse, "open", Q_ARG(QString, dest), Q_ARG(QString, snapshot),
                Q_ARG(QString, QStringLiteral("/")));
            SMOKE_CHECK("M6", 12157, took.elapsed() < 100,
                QStringLiteral("(a) opening a folder of a snapshot kept the main thread for %1 ms").arg(took.elapsed()));
            took.restart();
            QMetaObject::invokeMethod(*diff, "compare", Q_ARG(QString, dest), Q_ARG(QString, snapshot), Q_ARG(QString, later));
            SMOKE_CHECK("M6", 12158, took.elapsed() < 100,
                QStringLiteral("(a) starting a comparison kept the main thread for %1 ms").arg(took.elapsed()));
            break;
        }
        default: {
            // The lists poll their queries like their pages do.
            bool running = false;
            for (QObject* model : {*browse, *diff}) {
                if (model->property("state").toString() != QLatin1String("running")) continue;
                running = true;
                QElapsedTimer took;
                took.start();
                QMetaObject::invokeMethod(model, "poll");
                SMOKE_CHECK("M6", 12159, took.elapsed() < 100,
                    QStringLiteral("(a) polling a list kept the main thread for %1 ms").arg(took.elapsed()));
            }
            if (running) return;
            bool all = true;
            for (auto it = requests->cbegin(); it != requests->cend(); ++it) {
                all = all && answered(answers, it.value());
            }
            if (!all) return;
            // The comparison's list, once shown, is not reset again by a late first page (one
            // reply delay later).
            if (*resets_when_done < 0) {
                *resets_when_done = *diff_resets;
                since_done->start();
                return;
            }
            if (since_done->elapsed() < 6000) return;
            poll->stop();
            SMOKE_CHECK("M6", 12160, *diff_resets == *resets_when_done,
                QStringLiteral("(b) the comparison's list was reset %1 more times after it was shown")
                    .arg(*diff_resets - *resets_when_done));
            *stop = true;
            SMOKE_CHECK("M6", 12161, *largest_gap <= 100,
                QStringLiteral("(a) the main thread paused %1 ms while the daemon was slow").arg(*largest_gap));
            SMOKE_CHECK("M6", 12162, !answer_of(answers, requests->value(QStringLiteral("startBackupDryRun"))).isEmpty(),
                "(b) the dry run never answered with its id");
            SMOKE_CHECK("M6", 12163, !answer_of(answers, requests->value(QStringLiteral("detectSource"))).isEmpty(),
                "(b) the source check never answered");
            auto* listed = qobject_cast<QAbstractItemModel*>(*browse);
            SMOKE_CHECK3("M6", 12252, (*browse)->property("state").toString() == QLatin1String("done"), listed,
                listed->rowCount() > 0, QStringLiteral("(b) the folder list of the snapshot never arrived: state '%1', error '%2'")
                    .arg((*browse)->property("state").toString(), (*browse)->property("error_text").toString()));
            // The comparison shows its list and the chips of its kinds of change at once.
            SMOKE_CHECK2("M6", 12253, (*diff)->property("state").toString() == QLatin1String("done"),
                !(*diff)->property("kind_codes").toStringList().isEmpty(),
                QStringLiteral("(b) the comparison is done without its kinds of change (state '%1', kinds '%2')")
                    .arg((*diff)->property("state").toString(), (*diff)->property("kind_codes").toStringList().join(QLatin1Char(','))));
            smoke_finish("M6", warnings.get(), window, out_path);
            return;
        }
        }
        if (!ok) {
            poll->stop();
        }
    });
    poll->start(50ms);
}

namespace {

// Scrolls the page `page_name` so that `item` is in view (the narrow window does not show all of
// it).
void show_on_page(QQuickWindow* w, const char* page_name, QQuickItem* item) {
    QQuickItem* page = lookup(w, page_name);
    auto* flick = page ? qvariant_cast<QQuickItem*>(page->property("flickable")) : nullptr;
    auto* content = flick ? qvariant_cast<QQuickItem*>(flick->property("contentItem")) : nullptr;
    if (!content) {
        return;
    }
    wait_until([&] {
        if (item->height() <= 0.0) {
            return false;
        }
        const double top = item->mapToItem(content, QPointF(0, 0)).y();
        const double max_y = std::max(0.0, flick->property("contentHeight").toDouble() - flick->height());
        flick->setProperty("contentY", std::clamp(top - 20.0, 0.0, max_y));
        QCoreApplication::processEvents();
        const double flick_bottom = flick->mapToScene(QPointF(0, flick->height())).y();
        return item->mapToScene(QPointF(0, item->height())).y() <= flick_bottom - 4.0;
    }, 1000);
}

// The other screenshot of a scene: `out_path` with `from` replaced by `to`.
QString other_shot(const QString& out_path, const char* from, const char* to) {
    QString shot_path = out_path;
    shot_path.replace(QLatin1String(from), QLatin1String(to));
    return shot_path;
}

struct FormCheckCodes {
    int c_fields;
    int c_enabled;
    int c_no_err;
    int c_err_vis;
    int c_err_txt;
    int c_test_dis;
    int c_lock_dis;
};

// AC-M6-18-2 in the form `prefix` (`wizDest` or `destEdit`): the address `login_url` shows
// `message` below the field, and «Test Connection» and `locked` (Next or Save) are disabled; the
// same address without the login (`plain_url`) enables «Test Connection» first.
int check_rest_login_form(QQuickWindow* w, const char* prefix, const char* page, QObject* locked,
    const QString& plain_url, const QString& login_url, const QString& message, const FormCheckCodes& fc) {
    const QByteArray field_name = QByteArray(prefix) + "LocationField";
    const QByteArray error_name = QByteArray(prefix) + "LocationError";
    const QByteArray test_name = QByteArray(prefix) + "TestButton";
    QQuickItem* field = lookup(w, field_name.constData());
    QQuickItem* test = lookup(w, test_name.constData());
    CHECK2(fc.c_fields, field != nullptr, test != nullptr, "address field or «Test Connection» missing");
    field->setProperty("text", plain_url);
    CHECK(fc.c_enabled, wait_until([&] { return test->isEnabled(); }, 2000), "«Test Connection» not enabled without a login");
    CHECK(fc.c_no_err, m3::count_visible(w, error_name.constData()) == 0, "address error shown without a login");
    field->setProperty("text", login_url);
    QQuickItem* error = lookup(w, error_name.constData());
    CHECK(fc.c_err_vis, wait_until([&] { return error && error->isVisible(); }, 2000), "(a) no message below the address");
    CHECK_EQ(fc.c_err_txt, error->property("text").toString(), message, "(a) the message of the daemon");
    CHECK(fc.c_test_dis, !test->isEnabled(), "(b) «Test Connection» enabled");
    CHECK(fc.c_lock_dis, locked != nullptr && !locked->property("enabled").toBool(), "(b) «Next» or «Save» enabled");
    show_on_page(w, page, error);
    return 0;
}

int rest_login_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString login_url = qEnvironmentVariable("KESTIC_SMOKE_REST_LOGIN_URL");
    const QString plain_url = qEnvironmentVariable("KESTIC_SMOKE_REST_URL");
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    CHECK(1800, !login_url.isEmpty() && !plain_url.isEmpty() && !dest_id.isEmpty(), "KESTIC_SMOKE_* not set");
    const QString message = m3::loc(lang,
        "The address must not contain a user name or password. Enter them in the ‘Username’ and ‘Server password’ fields.",
        "Benutzername und Passwort gehören nicht in die Adresse, sondern in die Felder «Benutzername» und «Server-Passwort».");

    QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QStringLiteral("init")));
    QQuickItem* card = nullptr;
    CHECK(1801, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (card = lookup(w, "wizDestTypeCard_rest")) != nullptr;
    }, 3000), "REST card missing");
    show_on_page(w, "addDestinationWizard", card);
    CHECK(1802, click_ui_item(w, card, "REST card"), "click on the REST card failed");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(1803, wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» not enabled after choosing REST");
    CHECK(1804, click_ui_item(w, next, "Next"), "click on «Next» failed");
    CHECK(1805, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "wizDestLocationField") == 1;
    }, 2000), "REST form did not open");
    lookup(w, "wizDestNameField")->setProperty("text", QStringLiteral("NAS"));
    CHECK_RC(check_rest_login_form(w, "wizDest", "addDestinationWizard", next, plain_url, login_url, message,
        { 1810, 1811, 1812, 1813, 1814, 1815, 1816 }));
    CHECK_RC(shot(w, out_path, 1820));
    QMetaObject::invokeMethod(w, "closeWizardLayer");
    wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 2000);

    QMetaObject::invokeMethod(w, "openDestinationEditPage", Q_ARG(QVariant, dest_id));
    CHECK(1821, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "destEditLocationField") == 1;
    }, 3000), "edit page did not open");
    QObject* save = lookup<QObject>(w, "saveDestinationAction");
    CHECK_RC(check_rest_login_form(w, "destEdit", "destinationEditPage", save, plain_url, login_url, message,
        { 1830, 1831, 1832, 1833, 1834, 1835, 1836 }));
    return shot(w, other_shot(out_path, "-wizard-", "-edit-"), 1840);
}

// AC-M6-19-2 in the SFTP form `prefix` (`wizDest` or `destEdit`): the path `parent_path` shows
// `message` below the path field, and «Test Connection» and `locked` (Next or Save) are disabled;
// a path with `..` inside a folder name (`dotted_path`) enables «Test Connection» first.
int check_sftp_parent_form(QQuickWindow* w, const char* prefix, const char* page, QObject* locked,
    const QString& dotted_path, const QString& parent_path, const QString& message, const FormCheckCodes& fc) {
    const QByteArray field_name = QByteArray(prefix) + "SftpPathField";
    const QByteArray error_name = QByteArray(prefix) + "SftpPathError";
    const QByteArray test_name = QByteArray(prefix) + "TestButton";
    QQuickItem* field = lookup(w, field_name.constData());
    QQuickItem* test = lookup(w, test_name.constData());
    CHECK2(fc.c_fields, field != nullptr, test != nullptr, "path field or «Test Connection» missing");
    field->setProperty("text", dotted_path);
    CHECK(fc.c_enabled, wait_until([&] { return test->isEnabled(); }, 2000), "«Test Connection» not enabled for a name with '..' in it");
    CHECK(fc.c_no_err, m3::count_visible(w, error_name.constData()) == 0, "path error shown for a name with '..' in it");
    field->setProperty("text", parent_path);
    QQuickItem* error = lookup(w, error_name.constData());
    CHECK(fc.c_err_vis, wait_until([&] { return error && error->isVisible(); }, 2000), "(a) no message below the path");
    CHECK_EQ(fc.c_err_txt, error->property("text").toString(), message, "(a) the message");
    CHECK(fc.c_test_dis, !test->isEnabled(), "(b) «Test Connection» enabled");
    CHECK(fc.c_lock_dis, locked != nullptr && !locked->property("enabled").toBool(), "(b) «Next» or «Save» enabled");
    show_on_page(w, page, error);
    return 0;
}

int sftp_parent_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    CHECK(1900, !dest_id.isEmpty(), "KESTIC_SMOKE_DEST_ID not set");
    const QString dotted_path = QStringLiteral("/srv/a..b/repo");
    const QString parent_path = QStringLiteral("/srv/x/../repo");
    const QString message = m3::loc(lang,
        "The path must not contain ‘..’ as a folder name. Enter the path to the repository without it.",
        "Der Pfad darf «..» nicht als Ordnernamen enthalten. Den Pfad zum Repository ohne «..» angeben.");

    QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QStringLiteral("init")));
    QQuickItem* card = nullptr;
    CHECK(1901, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (card = lookup(w, "wizDestTypeCard_sftp")) != nullptr;
    }, 3000), "SFTP card missing");
    show_on_page(w, "addDestinationWizard", card);
    CHECK(1902, click_ui_item(w, card, "SFTP card"), "click on the SFTP card failed");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(1903, wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» not enabled after choosing SFTP");
    CHECK(1904, click_ui_item(w, next, "Next"), "click on «Next» failed");
    CHECK(1905, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "wizDestSftpPathField") == 1;
    }, 2000), "SFTP form did not open");
    lookup(w, "wizDestNameField")->setProperty("text", QStringLiteral("Server"));
    lookup(w, "wizDestHostField")->setProperty("text", QStringLiteral("backup.invalid"));
    lookup(w, "wizDestSftpUserField")->setProperty("text", QStringLiteral("anna"));
    CHECK_RC(check_sftp_parent_form(w, "wizDest", "addDestinationWizard", next, dotted_path, parent_path, message,
        { 1910, 1911, 1912, 1913, 1914, 1915, 1916 }));
    QQuickItem* wiz_err = lookup(w, "wizDestSftpPathError");
    wait_until([&] { return wiz_err && wiz_err->property("opacity").toDouble() >= 0.99; }, 2000);
    show_on_page(w, "addDestinationWizard", wiz_err);
    CHECK_RC(shot(w, out_path, 1920));
    QMetaObject::invokeMethod(w, "closeWizardLayer");
    wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 2000);

    QMetaObject::invokeMethod(w, "openDestinationEditPage", Q_ARG(QVariant, dest_id));
    CHECK(1921, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "destEditSftpPathField") == 1;
    }, 3000), "edit page did not open");
    QObject* save = lookup<QObject>(w, "saveDestinationAction");
    CHECK_RC(check_sftp_parent_form(w, "destEdit", "destinationEditPage", save, dotted_path, parent_path, message,
        { 1930, 1931, 1932, 1933, 1934, 1935, 1936 }));
    QQuickItem* edit_err = lookup(w, "destEditSftpPathError");
    wait_until([&] { return edit_err && edit_err->property("opacity").toDouble() >= 0.99; }, 2000);
    show_on_page(w, "destinationEditPage", edit_err);
    return shot(w, other_shot(out_path, "-wizard-", "-edit-"), 1940);
}

double scene_left(QQuickItem* item) {
    return item->mapToScene(QPointF(0, 0)).x();
}

double scene_top(QQuickItem* item) {
    return item->mapToScene(QPointF(0, 0)).y();
}

// The text item below `root` that shows `text`.
QQuickItem* text_showing(QQuickItem* root, const QString& text) {
    QList<QQuickItem*> items;
    collect_visual_descendants(root, items);
    for (QQuickItem* it : std::as_const(items)) {
        if (it->inherits("QQuickText") && it->isVisible() && it->property("text").toString() == text) {
            return it;
        }
    }
    return nullptr;
}

// The edit page of the destination `KESTIC_SMOKE_DEST_ID` after a connection test that leads to
// the other repository at `KESTIC_SMOKE_OTHER_PATH`: its result and «Add as New Destination…»
// are shown.
int open_edit_page_with_result(QQuickWindow* w, QQuickItem** test, QQuickItem** banner, QQuickItem** add_new) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString other_path = qEnvironmentVariable("KESTIC_SMOKE_OTHER_PATH");
    CHECK(2000, !dest_id.isEmpty() && !other_path.isEmpty(), "KESTIC_SMOKE_* not set");
    QMetaObject::invokeMethod(w, "openDestinationEditPage", Q_ARG(QVariant, dest_id));
    CHECK(2001, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "destEditLocationField") == 1;
    }, 3000), "edit page did not open");
    lookup(w, "destEditLocationField")->setProperty("text", other_path);
    *test = lookup(w, "destEditTestButton");
    CHECK(2002, wait_until([&] { return *test && (*test)->isEnabled(); }, 2000), "«Test Connection» not enabled");
    show_on_page(w, "destinationEditPage", *test);
    CHECK(2003, click_ui_item(w, *test, "Test Connection"), "click on «Test Connection» failed");
    *banner = lookup(w, "destEditFeedbackBanner");
    CHECK(2004, wait_until([&] { return *banner && (*banner)->isVisible() && !(*banner)->property("text").toString().isEmpty(); }, 15000),
          "no result after the connection test");
    *add_new = lookup(w, "destEditAddAsNewButton");
    CHECK(2005, wait_until([&] {
        return *add_new && (*add_new)->isVisible() && (*add_new)->height() > 0.0
            && (*banner)->property("opacity").toDouble() >= 0.99;
    }, 3000), "«Add as New Destination…» missing");
    return 0;
}

// AC-M6-30-1 (a): the label column of the form starts at the left edge of the message and of
// «Add as New Destination…».
int form_edges_checks(QQuickWindow* w, const QString& out_path) {
    QQuickItem *test = nullptr, *banner = nullptr, *add_new = nullptr;
    CHECK_RC(open_edit_page_with_result(w, &test, &banner, &add_new));
    QQuickItem* page = lookup(w, "destinationEditPage");
    QQuickItem* name = lookup(w, "destEditNameField");
    QQuickItem* name_label = text_showing(page, QStringLiteral("Name:"));
    CHECK2(2010, name != nullptr, name_label != nullptr, "name field or label missing");
    CHECK(2011, std::abs(scene_left(name_label) - scene_left(banner)) <= 2.0,
          qPrintable(QStringLiteral("(a) the label starts at %1, the message at %2").arg(scene_left(name_label)).arg(scene_left(banner))));
    if (scene_top(name) > scene_top(name_label)) {
        CHECK(2012, std::abs(scene_left(name) - scene_left(banner)) <= 2.0,
              qPrintable(QStringLiteral("(a) the field starts at %1, the message at %2").arg(scene_left(name)).arg(scene_left(banner))));
    } else {
        CHECK(2017, scene_left(name) > scene_left(name_label),
              qPrintable(QStringLiteral("(a) the field (%1) is not right of its label (%2)").arg(scene_left(name)).arg(scene_left(name_label))));
    }
    CHECK(2013, std::abs(scene_left(add_new) - scene_left(banner)) <= 2.0, "(a) «Add as New Destination…» starts elsewhere than the message");
    show_on_page(w, "destinationEditPage", banner);
    CHECK_RC(shot(w, out_path, 2014));
    // Widening the edit page to 1400 px must not flip the form into 2-column wideMode.
    w->resize(1400, 740);
    wait_until([&] {
        return w->width() == 1400 && std::abs(scene_left(name_label) - scene_left(banner)) <= 2.0;
    }, 1000);
    CHECK(2015, std::abs(scene_left(name_label) - scene_left(banner)) <= 2.0,
          qPrintable(QStringLiteral("(a) at 1400 px the label starts at %1, the message at %2").arg(scene_left(name_label)).arg(scene_left(banner))));
    CHECK(2016, scene_top(name) > scene_top(name_label) && std::abs(scene_left(name) - scene_left(banner)) <= 2.0,
          qPrintable(QStringLiteral("(a) at 1400 px the field moved or indented (%1 vs %2)").arg(scene_left(name)).arg(scene_left(banner))));
    return 0;
}

// AC-M6-30-2 (a): the result of the connection test stands right below «Test Connection».
int form_result_checks(QQuickWindow* w, const QString& out_path) {
    QQuickItem *test = nullptr, *banner = nullptr, *add_new = nullptr;
    CHECK_RC(open_edit_page_with_result(w, &test, &banner, &add_new));
    const double test_bottom = scene_top(test) + test->height();
    const double gap = scene_top(banner) - test_bottom;
    CHECK(2020, gap >= 0.0, qPrintable(QStringLiteral("(a) the result is above «Test Connection» (gap %1)").arg(gap)));
    CHECK(2021, gap <= 24.0, qPrintable(QStringLiteral("(a) the result is %1 px below «Test Connection»").arg(gap)));
    show_on_page(w, "destinationEditPage", banner);
    return shot(w, out_path, 2022);
}

// AC-M6-30-5 (a): the header «Name»/«Value» of the variables sits right above the first row.
int form_variables_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QStringLiteral("init")));
    QQuickItem* card = nullptr;
    CHECK(2030, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (card = lookup(w, "wizDestTypeCard_cloud")) != nullptr;
    }, 3000), "cloud card missing");
    show_on_page(w, "addDestinationWizard", card);
    CHECK(2031, click_ui_item(w, card, "cloud card"), "click on the cloud card failed");
    QQuickItem* b2 = nullptr;
    CHECK(2032, wait_until([&] { return (b2 = lookup(w, "wizDestCloudService_b2")) != nullptr && b2->isVisible(); }, 2000), "B2 choice missing");
    show_on_page(w, "addDestinationWizard", b2);
    CHECK(2033, click_ui_item(w, b2, "Backblaze B2"), "click on «Backblaze B2» failed");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(2034, wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» not enabled");
    CHECK(2035, click_ui_item(w, next, "Next"), "click on «Next» failed");
    CHECK(2036, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "wizDestUrlField") == 1;
    }, 2000), "generic form did not open");
    QQuickItem* add = lookup(w, "wizDestEnvAdd");
    show_on_page(w, "addDestinationWizard", add);
    CHECK(2037, click_ui_item(w, add, "Add Variable"), "click on «Add Variable» failed");
    QQuickItem* value = nullptr;
    CHECK(2038, wait_until([&] {
        value = lookup(w, "wizDestEnvValue_0");
        QQuickItem* r0 = lookup(w, "wizDestEnvRow_0");
        return value && value->isVisible() && r0 && r0->height() > 0.0;
    }, 2000), "variable row missing");
    QQuickItem* row0 = lookup(w, "wizDestEnvRow_0");
    QQuickItem* header = text_showing(lookup(w, "addDestinationWizard"), m3::loc(lang, "Value", "Wert"));
    CHECK(2039, header != nullptr && row0 != nullptr, "header «Value» or row 0 missing");
    QObject* units = create_in_window(w, "import QtQuick\nimport org.kde.kirigami as Kirigami\nQtObject { property int small: Kirigami.Units.smallSpacing }");
    CHECK(2040, units != nullptr, "units unavailable");
    const double small = units->property("small").toInt();
    auto gap_fn = [&]() {
        return scene_top(row0) - (scene_top(header) + header->height());
    };
    CHECK(2041, wait_until([&] { const double g = gap_fn(); return g >= 0.0 && g <= small + 0.5; }, 2000),
          qPrintable(QStringLiteral("(a) the header sits %1 px above the first row (limit %2)").arg(gap_fn()).arg(small)));
    show_on_page(w, "addDestinationWizard", header);
    // In a wide window the wizard keeps its 2-column form layout (label beside field).
    if (w->width() >= 900) {
        QQuickItem* url_field = lookup(w, "wizDestUrlField");
        QQuickItem* url_label = text_showing(lookup(w, "addDestinationWizard"), m3::loc(lang, "Repository URL*:", "Repository-URL*:"));
        CHECK(2043, url_field != nullptr && url_label != nullptr, "URL field or label missing");
        CHECK(2044, scene_top(url_label) + url_label->height() > scene_top(url_field),
              "the wide wizard collapsed into a 1-column form");
    }
    CHECK_RC(shot(w, out_path, 2042));
    // When EnvError widens the column layout, the «Value» header must stay aligned over EnvValue_0.
    QQuickItem* env_name0 = lookup(w, "wizDestEnvName_0");
    CHECK(2045, env_name0 != nullptr, "wizDestEnvName_0 missing");
    env_name0->setProperty("text", QStringLiteral("PATH"));
    QQuickItem* env_err = lookup(w, "wizDestEnvError");
    CHECK(2046, wait_until([&] { return env_err && env_err->isVisible(); }, 2000), "wizDestEnvError did not appear");
    CHECK(2047, wait_until([&] { return std::abs(scene_left(header) - scene_left(value)) <= 2.0; }, 2000),
          qPrintable(QStringLiteral("(a) «Value» header (%1) drifted from EnvValue_0 (%2) when EnvError appeared")
              .arg(scene_left(header)).arg(scene_left(value))));
    return 0;
}

// AC-M6-30-6: the fingerprint of an unknown SSH server by keyboard.
int form_host_key_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString port = qEnvironmentVariable("KESTIC_SMOKE_SFTP_PORT");
    const QString user = qEnvironmentVariable("KESTIC_SMOKE_SFTP_USER");
    const QString path = qEnvironmentVariable("KESTIC_SMOKE_SFTP_PATH");
    const QString fingerprint = qEnvironmentVariable("KESTIC_SMOKE_SFTP_FINGERPRINT");
    CHECK(2050, !port.isEmpty() && !user.isEmpty() && !path.isEmpty() && !fingerprint.isEmpty(), "KESTIC_SMOKE_SFTP_* not set");
    QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QStringLiteral("init")));
    QQuickItem* card = nullptr;
    CHECK(2051, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (card = lookup(w, "wizDestTypeCard_sftp")) != nullptr;
    }, 3000), "SFTP card missing");
    show_on_page(w, "addDestinationWizard", card);
    CHECK(2052, click_ui_item(w, card, "SFTP card"), "click on the SFTP card failed");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(2053, wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» not enabled");
    CHECK(2054, click_ui_item(w, next, "Next"), "click on «Next» failed");
    CHECK(2055, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "wizDestHostField") == 1;
    }, 2000), "SFTP form did not open");
    lookup(w, "wizDestNameField")->setProperty("text", QStringLiteral("NAS"));
    lookup(w, "wizDestHostField")->setProperty("text", QStringLiteral("127.0.0.1"));
    lookup(w, "wizDestPortField")->setProperty("text", port);
    lookup(w, "wizDestSftpPathField")->setProperty("text", path);
    lookup(w, "wizDestSftpUserField")->setProperty("text", user);
    QQuickItem* test = lookup(w, "wizDestTestButton");
    CHECK(2056, wait_until([&] { return test && test->isEnabled(); }, 2000), "«Test Connection» not enabled");
    show_on_page(w, "addDestinationWizard", test);
    CHECK(2057, click_ui_item(w, test, "Test Connection"), "click on «Test Connection» failed");
    QObject* dialog = lookup<QObject>(w, "wizDestHostKeyDialog");
    CHECK(2058, wait_until([&] { return is_open(dialog); }, 15000), "«Trust This Server?» did not open");
    wait_until([&] { return dialog->property("opacity").toDouble() >= 0.99; }, 1000);
    QQuickItem* print = nullptr;
    for (int i = 0; i < 40; ++i) {
        QQuickItem* focus = w->activeFocusItem();
        if (focus && focus->objectName() == QLatin1String("wizDestHostKeyFingerprint")) {
            print = focus;
            break;
        }
        press_tab(w);
    }
    CHECK(2059, print != nullptr, qPrintable(QStringLiteral("(a) Tab does not reach the fingerprint: ") + describe_focus_item(w->activeFocusItem())));
    send_key(w, Qt::Key_A, Qt::ControlModifier, QStringLiteral("a"));
    CHECK_EQ(2060, print->property("selectedText").toString(), fingerprint, "(b) Ctrl+A does not select the fingerprint");
    send_key(w, Qt::Key_C, Qt::ControlModifier, QStringLiteral("c"));
    CHECK_EQ(2061, QGuiApplication::clipboard()->text(), fingerprint, "(b) Ctrl+C does not copy the fingerprint");
    CHECK(2062, m3::accessible_name(print).contains(fingerprint), "(c) the fingerprint is not in its accessible name");
    CHECK_EQ(2063, print->property("text").toString(), fingerprint, "the fingerprint is shown unchanged");
    // Tab leaves the read-only text area cleanly; Shift+Tab returns to it.
    press_tab(w);
    CHECK(2065, w->activeFocusItem() != print, "Tab stayed trapped inside the fingerprint area");
    send_key(w, Qt::Key_Backtab, Qt::ShiftModifier);
    CHECK(2066, w->activeFocusItem() == print, "Shift+Tab did not return to the fingerprint area");
    (void)lang;
    return shot(w, out_path, 2064);
}

// The folder dialog `dialog_name` after a click on «Choose» (`button_name`) on the page
// `page_name`: `*start` gets the folder it opens at; the dialog is closed again. Each click
// creates a dialog of its own, which closing destroys.
struct DialogCodes {
    int c_missing;
    int c_inside;
    int c_click;
    int c_opened;
    int c_closed;
    int c_start;
};

int folder_dialog_start_of(QQuickWindow* w, const char* page_name, const char* button_name,
    const char* dialog_name, QUrl* start, const DialogCodes& dc) {
    QQuickItem* button = lookup(w, button_name);
    CHECK2(dc.c_missing, button != nullptr, lookup<QObject>(w, dialog_name) == nullptr, "«Choose» missing or a folder dialog left over");
    show_on_page(w, page_name, button);
    // The form may still be laying out for the narrow window.
    CHECK(dc.c_inside, wait_until([&] {
        const QPointF top_left = button->mapToScene(QPointF(0, 0));
        return button->isVisible() && top_left.x() >= 0.0 && top_left.y() >= 0.0
            && top_left.x() + button->width() <= w->width() && top_left.y() + button->height() <= w->height();
    }, 2000), "«Choose» is not inside the window");
    CHECK(dc.c_click, click_ui_item(w, button, "Choose"), "click on «Choose» failed");
    QPointer<QObject> dialog;
    CHECK(dc.c_opened, wait_until([&] {
        dialog = lookup<QObject>(w, dialog_name);
        return dialog && dialog->property("visible").toBool();
    }, 3000), "the folder dialog did not open");
    *start = dialog->property("currentFolder").toUrl();
    QMetaObject::invokeMethod(dialog, "reject");
    // `destroy()` deletes later; the nested waits of the scene do not deliver that on their own.
    CHECK(dc.c_closed, wait_until([&] {
        QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
        return dialog.isNull();
    }, 3000), "the folder dialog was not closed and destroyed");
    return 0;
}

// Checks that the folder dialog behind `button_name` opens at the local folder `expected`.
int check_dialog_start(QQuickWindow* w, const char* page_name, const char* button_name,
    const char* dialog_name, const QString& expected, const DialogCodes& dc, const char* what) {
    QUrl start;
    CHECK_RC(folder_dialog_start_of(w, page_name, button_name, dialog_name, &start, dc));
    CHECK_EQ(dc.c_start, start.toString(), QUrl::fromLocalFile(expected).toString(), what);
    return 0;
}

// Moves from the step «destination type» of «Add Destination» with the card `card` to the
// step «destination details».
struct DetailsCodes {
    int c_card;
    int c_click;
    int c_next;
    int c_next_click;
    int c_opened;
};

int open_destination_details(QQuickWindow* w, const char* card_name, const DetailsCodes& oc) {
    QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QStringLiteral("init")));
    QQuickItem* card = nullptr;
    CHECK(oc.c_card, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (card = lookup(w, card_name)) != nullptr;
    }, 3000), "destination type card missing");
    show_on_page(w, "addDestinationWizard", card);
    CHECK(oc.c_click, click_ui_item(w, card, card_name), "click on the card failed");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(oc.c_next, wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» not enabled after choosing the card");
    CHECK(oc.c_next_click, click_ui_item(w, next, "Next"), "click on «Next» failed");
    CHECK(oc.c_opened, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "wizDestNameField") == 1;
    }, 2000), "step «destination details» did not open");
    return 0;
}

void close_wizard(QQuickWindow* w) {
    QMetaObject::invokeMethod(w, "closeWizardLayer");
    wait_until([&] { return !w->property("inWizardLayer").toBool(); }, 2000);
}

// AC-M6-31-1: «External Drive / USB» with the drive at `KESTIC_SMOKE_DRIVE_MOUNT` chosen, the
// folder dialog of the repository path (a) opens at the mount point; (b) on the edit page of the
// destination `KESTIC_SMOKE_DEST_ID` it opens at its path `KESTIC_SMOKE_DEST_PATH`.
int folder_drive_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    const QString mount = qEnvironmentVariable("KESTIC_SMOKE_DRIVE_MOUNT");
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString dest_path = qEnvironmentVariable("KESTIC_SMOKE_DEST_PATH");
    CHECK(2100, !mount.isEmpty() && !dest_id.isEmpty() && !dest_path.isEmpty(), "KESTIC_SMOKE_* not set");
    CHECK_RC(open_destination_details(w, "wizDestTypeCard_drive", { 2101, 2102, 2103, 2104, 2105 }));
    QQuickItem* drive = nullptr;
    CHECK(2106, wait_until([&] { return (drive = lookup(w, "wizDestDrive_0")) != nullptr && drive->isVisible(); }, 3000),
          "the drive is not offered");
    show_on_page(w, "addDestinationWizard", drive);
    CHECK(2107, click_ui_item(w, drive, "drive"), "click on the drive failed");
    QQuickItem* location = lookup(w, "wizDestLocationField");
    CHECK(2108, wait_until([&] { return location && location->property("text").toString() == mount; }, 2000),
          "choosing the drive did not set the path");
    CHECK_RC(check_dialog_start(w, "addDestinationWizard", "wizDestChooseFolderButton", "wizDestFolderDialog", mount, { 2110, 2111, 2112, 2113, 2114, 2115 },
        "(a) the folder dialog does not open at the mount point of the drive"));
    show_on_page(w, "addDestinationWizard", location);
    CHECK_RC(shot(w, out_path, 2119));
    close_wizard(w);

    QMetaObject::invokeMethod(w, "openDestinationEditPage", Q_ARG(QVariant, dest_id));
    CHECK(2116, wait_until([&] {
        finish_incubation(w);
        QQuickItem* field = lookup(w, "destEditLocationField");
        return !pages_moving(w) && field && field->isVisible() && field->property("text").toString() == dest_path;
    }, 3000), "edit page did not open with the path of the destination");
    CHECK_RC(check_dialog_start(w, "destinationEditPage", "destEditChooseFolderButton", "destEditFolderDialog", dest_path, { 2120, 2121, 2122, 2123, 2124, 2125 },
        "(b) the folder dialog does not open at the current path"));
    return 0;
}

// AC-M6-31-2 (a) for the folder dialog behind `button_name` that fills `field_name`: with the
// field empty it opens in the home folder, with `folder` in the field at `folder`.
int check_empty_then_set(QQuickWindow* w, const char* page_name, const char* field_name, const char* button_name,
    const char* dialog_name, const QString& folder, int c_field, const DialogCodes& empty, const DialogCodes& set) {
    const QString home = qEnvironmentVariable("HOME");
    QQuickItem* field = lookup(w, field_name);
    CHECK(c_field, field != nullptr, "the field of the folder is missing");
    field->setProperty("text", QString());
    CHECK_RC(check_dialog_start(w, page_name, button_name, dialog_name, home, empty,
        "(a) without a value the folder dialog does not open in the home folder"));
    field->setProperty("text", folder);
    return check_dialog_start(w, page_name, button_name, dialog_name, folder, set,
        "(a) the folder dialog does not open at the current value");
}

// AC-M6-31-2: the folder dialogs of the «Folder» destination, of the source folder in «New
// Backup» and on the source page of the backup `KESTIC_SMOKE_BACKUP_ID` (source
// `KESTIC_SMOKE_SOURCE`) open (a) at the current value, else in the home folder
// (`KESTIC_SMOKE_FOLDER` is another existing folder).
int folder_current_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    const QString folder = qEnvironmentVariable("KESTIC_SMOKE_FOLDER");
    const QString backup_id = qEnvironmentVariable("KESTIC_SMOKE_BACKUP_ID");
    const QString source = qEnvironmentVariable("KESTIC_SMOKE_SOURCE");
    CHECK(2130, !folder.isEmpty() && !backup_id.isEmpty() && !source.isEmpty() && !qEnvironmentVariable("HOME").isEmpty(),
          "KESTIC_SMOKE_* or HOME not set");
    CHECK_RC(open_destination_details(w, "wizDestTypeCard_folder", { 2131, 2132, 2133, 2134, 2135 }));
    CHECK_RC(check_empty_then_set(w, "addDestinationWizard", "wizDestLocationField", "wizDestChooseFolderButton",
        "wizDestFolderDialog", folder, 2140,
        { 2150, 2151, 2152, 2153, 2154, 2155 }, { 2160, 2161, 2162, 2163, 2164, 2165 }));
    close_wizard(w);

    QMetaObject::invokeMethod(w, "openNewBackupWizard", Q_ARG(QVariant, false));
    CHECK(2170, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && m3::count_visible(w, "wizBackupSourceField") == 1;
    }, 3000), "«New Backup» did not open");
    CHECK_RC(check_empty_then_set(w, "newBackupWizard", "wizBackupSourceField", "wizBackupChooseSourceButton",
        "wizBackupSourceDialog", folder, 2171,
        { 2181, 2182, 2183, 2184, 2185, 2186 }, { 2191, 2192, 2193, 2194, 2195, 2196 }));
    close_wizard(w);

    QMetaObject::invokeMethod(w, "openBackupSourcePage", Q_ARG(QVariant, backup_id));
    CHECK(2202, wait_until([&] {
        finish_incubation(w);
        QQuickItem* field = lookup(w, "sourcePathField");
        return !pages_moving(w) && field && field->isVisible() && field->property("text").toString() == source;
    }, 3000), "the source page did not open with the source of the backup");
    CHECK_RC(check_dialog_start(w, "backupSourceEditPage", "chooseSourceFolderButton", "sourceFolderDialog", source, { 2203, 2204, 2205, 2206, 2207, 2208 },
        "(a) the folder dialog does not open at the source of the backup"));
    CHECK_RC(shot(w, out_path, 2210));
    return check_empty_then_set(w, "backupSourceEditPage", "sourcePathField", "chooseSourceFolderButton",
        "sourceFolderDialog", folder, 2211,
        { 2221, 2222, 2223, 2224, 2225, 2226 }, { 2231, 2232, 2233, 2234, 2235, 2236 });
}

// M6-S28: the edit pages at the default window size and the window size between starts.

// The rules of the retention table, as their objectName prefixes, row by row.
const char* const kCountRules[] = { "keepLast", "keepHourly", "keepDaily", "keepWeekly", "keepMonthly", "keepYearly" };
const char* const kWithinRules[] = { "withinAll", "withinHourly", "withinDaily", "withinWeekly", "withinMonthly", "withinYearly" };

QQuickItem* named(QQuickWindow* w, const QString& name) {
    return lookup(w, name.toUtf8().constData());
}

// Opens the editor behind the row `row` of the detail page of the backup
// `KESTIC_SMOKE_BACKUP_ID`, like a user would, and waits until `page_name` stands still.
QQuickItem* open_backup_editor(QQuickWindow* w, const char* row_name, const char* page_name) {
    const QString backup_id = qEnvironmentVariable("KESTIC_SMOKE_BACKUP_ID");
    if (backup_id.isEmpty()) {
        return nullptr;
    }
    wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 5000);
    // The page open before must be complete when it closes now.
    finish_incubation(w);
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, backup_id));
    QQuickItem* row = nullptr;
    wait_until([&] {
        finish_incubation(w);
        row = find_visual_item(w, QString::fromLatin1(row_name));
        return row && row->isVisible() && row->width() > 0.0 && !pages_moving(w);
    }, 5000);
    if (!row) {
        return nullptr;
    }
    show_on_page(w, "backupDetailPage", row);
    if (!click_ui_item(w, row, row_name)) {
        return nullptr;
    }
    QQuickItem* page = nullptr;
    wait_until([&] {
        finish_incubation(w);
        page = lookup(w, page_name);
        return page && page->isVisible() && !pages_moving(w);
    }, 5000);
    return page;
}

// Lays the scene out now: grabbing a frame polishes every item, so sizes and positions are
// current.
void lay_out(QQuickWindow* w) {
    w->grabWindow();
}

QQuickItem* flickable_of(QQuickItem* page) {
    return page ? qvariant_cast<QQuickItem*>(page->property("flickable")) : nullptr;
}

// The height of the page's content and of its viewport, for messages.
QString heights(QQuickItem* flick) {
    return QStringLiteral("content %1 px, page %2 px")
        .arg(flick->property("contentHeight").toDouble()).arg(flick->height());
}

// `item` lies inside the viewport of `flick` without scrolling.
bool inside_viewport(QQuickItem* flick, QQuickItem* item) {
    if (!item || !item->isVisible() || item->height() <= 0.0) {
        return false;
    }
    const QPointF top = item->mapToItem(flick, QPointF(0, 0));
    return top.y() >= -0.5 && top.y() + item->height() <= flick->height() + 0.5
        && top.x() >= -0.5 && top.x() + item->width() <= flick->width() + 0.5;
}

double left_of(QQuickItem* item) { return item->mapToScene(QPointF(0, 0)).x(); }
double top_of(QQuickItem* item) { return item->mapToScene(QPointF(0, 0)).y(); }
double middle_of(QQuickItem* item) { return item->mapToScene(QPointF(0, item->height() / 2)).y(); }

// AC-M6-28-1: at the default size the retention page shows every rule of both kinds (a) in its
// viewport, (b) as one table: a row per unit with its label, the count rule and the time rule
// side by side under the column headers, and (c) its content fits the page.
int retention_table_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    CHECK(2800, w->width() == 1180 && w->height() == 740, "the window does not have the default size");
    QQuickItem* page = open_backup_editor(w, "editRetentionRow", "backupRetentionPage");
    QQuickItem* flick = flickable_of(page);
    CHECK(2801, flick != nullptr, "the retention page did not open");
    QQuickItem* grid = named(w, QStringLiteral("retentionRulesGrid"));
    CHECK(2802, grid && !grid->property("stacked").toBool(), "(b) the rule groups are stacked at the default size");
    QQuickItem* first_count = named(w, QStringLiteral("keepLastCheck"));
    QQuickItem* first_within = named(w, QStringLiteral("withinAllCheck"));
    // The grid lays itself out once its rows exist.
    wait_until([&] {
        return first_count && first_within && left_of(first_within) > left_of(first_count)
            && std::abs(middle_of(first_count) - middle_of(first_within)) <= 2.0;
    }, 3000);
    CHECK_RC(shot(w, out_path, 2803));
    for (int r = 0; r < 6; ++r) {
        for (const QString& suffix : { QStringLiteral("Check"), QStringLiteral("Spin"), QStringLiteral("UnlimitedCheck") }) {
            QQuickItem* cell = named(w, QLatin1String(kCountRules[r]) + suffix);
            CHECK(2810, inside_viewport(flick, cell),
                  qPrintable(QStringLiteral("(a) %1%2 is not visible without scrolling").arg(QLatin1String(kCountRules[r]), suffix)));
        }
        for (const QString& suffix : { QStringLiteral("Check"), QStringLiteral("Spin"), QStringLiteral("UnitCombo") }) {
            QQuickItem* cell = named(w, QLatin1String(kWithinRules[r]) + suffix);
            CHECK(2811, inside_viewport(flick, cell),
                  qPrintable(QStringLiteral("(a) %1%2 is not visible without scrolling").arg(QLatin1String(kWithinRules[r]), suffix)));
        }
    }
    QQuickItem* count_header = named(w, QStringLiteral("countNumberHeader"));
    QQuickItem* all_header = named(w, QStringLiteral("countAllHeader"));
    QQuickItem* amount_header = named(w, QStringLiteral("withinAmountHeader"));
    QQuickItem* unit_header = named(w, QStringLiteral("withinUnitHeader"));
    CHECK4(2820, inside_viewport(flick, count_header), inside_viewport(flick, all_header),
           inside_viewport(flick, amount_header), inside_viewport(flick, unit_header),
           "(b) a column header of the table is not visible");
    QQuickItem* count_heading = named(w, QStringLiteral("countRulesHeading"));
    QQuickItem* within_heading = named(w, QStringLiteral("withinRulesHeading"));
    CHECK(2828, count_heading && within_heading && std::abs(top_of(count_heading) - top_of(within_heading)) <= 1.0
              && top_of(count_heading) + count_heading->height() <= top_of(count_header) + 0.5
              && std::abs(left_of(count_heading) - left_of(count_header)) <= 1.0
              && std::abs(left_of(within_heading) - left_of(amount_header)) <= 1.0,
          "(b) «By count» and «By time period» do not head their column groups");
    CHECK(2821, std::abs(top_of(count_header) - top_of(amount_header)) <= 1.0
              && left_of(all_header) > left_of(count_header) && left_of(amount_header) > left_of(all_header)
              && left_of(unit_header) > left_of(amount_header),
          "(b) the column headers are not one row «Count, All, Amount, Unit»");
    double previous_middle = -1.0;
    for (int r = 0; r < 6; ++r) {
        QQuickItem* label = named(w, QLatin1String(kCountRules[r]) + QStringLiteral("Label"));
        QQuickItem* count = named(w, QLatin1String(kCountRules[r]) + QStringLiteral("Check"));
        QQuickItem* all = named(w, QLatin1String(kCountRules[r]) + QStringLiteral("UnlimitedCheck"));
        QQuickItem* within = named(w, QLatin1String(kWithinRules[r]) + QStringLiteral("Check"));
        QQuickItem* unit = named(w, QLatin1String(kWithinRules[r]) + QStringLiteral("UnitCombo"));
        QQuickItem* within_label = named(w, QLatin1String(kWithinRules[r]) + QStringLiteral("Label"));
        CHECK(2822, inside_viewport(flick, label), "(b) the unit of a row is not visible");
        CHECK(2823, std::abs(middle_of(label) - middle_of(count)) <= 2.0 && std::abs(middle_of(count) - middle_of(within)) <= 2.0
                  && std::abs(middle_of(within) - middle_of(unit)) <= 2.0,
              qPrintable(QStringLiteral("(b) the rules of row %1 are not on one line").arg(r)));
        CHECK(2824, left_of(label) < left_of(count) && left_of(count) < left_of(all) && left_of(all) < left_of(within)
                  && left_of(within) < left_of(unit),
              qPrintable(QStringLiteral("(b) row %1 is not «unit, count rule, time rule» from left to right").arg(r)));
        CHECK(2825, std::abs(left_of(all) - left_of(all_header)) <= 1.0 && std::abs(left_of(unit) - left_of(unit_header)) <= 1.0,
              qPrintable(QStringLiteral("(b) row %1 is not under the column headers").arg(r)));
        CHECK(2826, within_label && !within_label->isVisible(), "(b) the unit stands twice in a row");
        CHECK(2827, middle_of(label) > previous_middle, "(b) the units are not one row each, top to bottom");
        previous_middle = middle_of(label);
    }
    CHECK(2830, flick->property("contentHeight").toDouble() <= flick->height() + 0.5,
          qPrintable(QStringLiteral("(c) the page scrolls: %1").arg(heights(flick))));
    return 0;
}

// AC-M6-28-2: in the narrow window the retention page (a) stacks the time rules below the count
// rules, each group with the same columns, and (b) shows every label of the table whole.
int retention_narrow_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    CHECK(2840, w->property("narrowMode").toBool(), "the window is not narrow");
    QQuickItem* page = open_backup_editor(w, "editRetentionRow", "backupRetentionPage");
    QQuickItem* flick = flickable_of(page);
    CHECK(2841, flick != nullptr, "the retention page did not open");
    QQuickItem* grid = named(w, QStringLiteral("retentionRulesGrid"));
    CHECK(2842, grid && grid->property("stacked").toBool(), "(a) the rule groups are side by side in the narrow window");
    QStringList labels = { QStringLiteral("countRulesHeading"), QStringLiteral("withinRulesHeading"),
        QStringLiteral("countNumberHeader"), QStringLiteral("countAllHeader"),
        QStringLiteral("withinAmountHeader"), QStringLiteral("withinUnitHeader") };
    for (int r = 0; r < 6; ++r) {
        labels << QLatin1String(kCountRules[r]) + QStringLiteral("Label") << QLatin1String(kWithinRules[r]) + QStringLiteral("Label");
    }
    auto right_in_page = [&](QQuickItem* item) { return item->mapToItem(flick, QPointF(item->width(), 0)).x(); };
    QQuickItem* last_count = named(w, QStringLiteral("keepYearlyUnlimitedCheck"));
    QQuickItem* within_heading = named(w, QStringLiteral("withinRulesHeading"));
    // The grid lays itself out again once it has stacked and its children are in reading order.
    wait_until([&] {
        if (!last_count || !within_heading || top_of(within_heading) <= top_of(last_count)) {
            return false;
        }
        for (const QString& name : std::as_const(labels)) {
            QQuickItem* label = named(w, name);
            if (!label || right_in_page(label) > flick->width() + 0.5) {
                return false;
            }
        }
        return true;
    }, 3000);
    CHECK_RC(shot(w, out_path, 2849));
    CHECK(2843, last_count && within_heading && top_of(within_heading) >= top_of(last_count) + last_count->height(),
          "(a) «By time period» does not start below the count rules");
    for (int r = 0; r < 6; ++r) {
        QQuickItem* count = named(w, QLatin1String(kCountRules[r]) + QStringLiteral("Check"));
        QQuickItem* within = named(w, QLatin1String(kWithinRules[r]) + QStringLiteral("Check"));
        QQuickItem* count_label = named(w, QLatin1String(kCountRules[r]) + QStringLiteral("Label"));
        QQuickItem* within_label = named(w, QLatin1String(kWithinRules[r]) + QStringLiteral("Label"));
        CHECK(2844, count && within && std::abs(left_of(count) - left_of(within)) <= 1.0 && top_of(within) > top_of(within_heading),
              qPrintable(QStringLiteral("(a) the time rule of row %1 is not in the stacked group").arg(r)));
        CHECK(2845, within_label && within_label->isVisible() && std::abs(left_of(within_label) - left_of(count_label)) <= 1.0,
              qPrintable(QStringLiteral("(a) the time rules of row %1 have no unit of their own").arg(r)));
    }
    for (const QString& name : std::as_const(labels)) {
        QQuickItem* label = named(w, name);
        CHECK(2846, label && label->isVisible(), qPrintable(QStringLiteral("(b) %1 is missing").arg(name)));
        CHECK(2847, !label->property("truncated").toBool() && label->property("implicitWidth").toDouble() <= label->width() + 0.5,
              qPrintable(QStringLiteral("(b) %1 is cut: needs %2 px, has %3 px")
                  .arg(name).arg(label->property("implicitWidth").toDouble()).arg(label->width())));
        CHECK(2848, right_in_page(label) <= flick->width() + 0.5,
              qPrintable(QStringLiteral("(b) %1 reaches past the page: %2 > %3").arg(name).arg(right_in_page(label)).arg(flick->width())));
    }
    show_on_page(w, "backupRetentionPage", named(w, QStringLiteral("withinYearlyUnitCombo")));
    return shot(w, other_shot(out_path, "m6-retention-narrow", "m6-retention-narrow-end"), 2850);
}

// AC-M6-28-2 (b) just above the narrow break: the window is wide, its columns are narrow, so
// the rules stack by the width of the page; no rule, field or label reaches past the page.
int retention_between_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    // The minimum width is 26 grid units, the narrow break 35.
    const int width = static_cast<int>(std::ceil(w->minimumWidth() / 26.0 * 35.0)) + 2;
    w->resize(width, 740);
    CHECK(2852, wait_until([&] { return w->width() == width && !w->property("narrowMode").toBool(); }, 2000),
          "the window did not become wide just above the break");
    QQuickItem* flick = flickable_of(open_backup_editor(w, "editRetentionRow", "backupRetentionPage"));
    CHECK(2853, flick != nullptr, "the retention page did not open");
    QStringList cells = { QStringLiteral("retentionPresetCombo"), QStringLiteral("countRulesHeading"),
        QStringLiteral("withinRulesHeading"), QStringLiteral("countNumberHeader"), QStringLiteral("countAllHeader"),
        QStringLiteral("withinAmountHeader"), QStringLiteral("withinUnitHeader") };
    for (int r = 0; r < 6; ++r) {
        for (const char* suffix : { "Label", "Check", "Spin", "UnlimitedCheck" }) {
            cells << QLatin1String(kCountRules[r]) + QLatin1String(suffix);
        }
        for (const char* suffix : { "Label", "Check", "Spin", "UnitCombo" }) {
            cells << QLatin1String(kWithinRules[r]) + QLatin1String(suffix);
        }
    }
    auto right_in_page = [&](QQuickItem* item) { return item->mapToItem(flick, QPointF(item->width(), 0)).x(); };
    lay_out(w);
    CHECK_RC(shot(w, out_path, 2854));
    for (const QString& name : std::as_const(cells)) {
        QQuickItem* cell = named(w, name);
        CHECK(2855, cell && cell->isVisible(), qPrintable(QStringLiteral("(b) %1 is missing").arg(name)));
        CHECK(2856, right_in_page(cell) <= flick->width() + 0.5,
              qPrintable(QStringLiteral("(b) %1 reaches past the page: %2 > %3").arg(name).arg(right_in_page(cell)).arg(flick->width())));
        CHECK(2857, !cell->property("truncated").toBool(), qPrintable(QStringLiteral("(b) %1 is cut").arg(name)));
    }
    return 0;
}

// The objectName of the control that holds the focus (a SpinBox gives it to its text field).
QString focus_name(QQuickWindow* w) {
    for (QQuickItem* it = w->activeFocusItem(); it; it = it->parentItem()) {
        if (!it->objectName().isEmpty()) {
            return it->objectName();
        }
    }
    return QString();
}

// AC-M6-28-3: with every rule switched on, Tab walks the retention table (a) in the order the
// eye reads it: row by row and left to right side by side, group by group when stacked.
int retention_tab_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    QQuickItem* page = open_backup_editor(w, "editRetentionRow", "backupRetentionPage");
    CHECK(2860, page != nullptr, "the retention page did not open");
    for (int r = 0; r < 6; ++r) {
        page->setProperty((QLatin1String(kCountRules[r]) + QStringLiteral("On")).toUtf8().constData(), true);
        page->setProperty((QLatin1String(kCountRules[r]) + QStringLiteral("All")).toUtf8().constData(), false);
        page->setProperty((QLatin1String(kWithinRules[r]) + QStringLiteral("On")).toUtf8().constData(), true);
    }
    const bool stacked = w->property("narrowMode").toBool();
    QStringList expected;
    auto count_row = [&](int r) {
        expected << QLatin1String(kCountRules[r]) + QStringLiteral("Check") << QLatin1String(kCountRules[r]) + QStringLiteral("Spin")
                 << QLatin1String(kCountRules[r]) + QStringLiteral("UnlimitedCheck");
    };
    auto within_row = [&](int r) {
        expected << QLatin1String(kWithinRules[r]) + QStringLiteral("Check") << QLatin1String(kWithinRules[r]) + QStringLiteral("Spin")
                 << QLatin1String(kWithinRules[r]) + QStringLiteral("UnitCombo");
    };
    if (stacked) {
        expected << QStringLiteral("countRulesHelpButton");
        for (int r = 0; r < 6; ++r) count_row(r);
        expected << QStringLiteral("withinRulesHelpButton");
        for (int r = 0; r < 6; ++r) within_row(r);
    } else {
        expected << QStringLiteral("countRulesHelpButton") << QStringLiteral("withinRulesHelpButton");
        for (int r = 0; r < 6; ++r) {
            count_row(r);
            within_row(r);
        }
    }
    CHECK(2861, tab_until_object(w, QStringLiteral("retentionPresetCombo"), 40) != nullptr, "Tab did not reach the preset");
    QStringList walked;
    for (int i = 0; i < expected.size(); ++i) {
        press_tab(w);
        walked << focus_name(w);
    }
    CHECK_EQ(2862, walked.join(QStringLiteral(", ")), expected.join(QStringLiteral(", ")), "(a) Tab order of the retention table");
    return shot(w, out_path, 2863);
}

// AC-M6-28-5: at the default size the schedule and run-conditions pages (a) show all their fields
// without scrolling; the exclude rules (a growing list) only get a screenshot.
// The content of the page in `flick` is no higher than the page.
bool fits(QQuickItem* flick) {
    return flick->property("contentHeight").toDouble() <= flick->height() + 0.5;
}

int edit_pages_height_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    CHECK(2870, w->width() == 1180 && w->height() == 740, "the window does not have the default size");

    QQuickItem* flick = flickable_of(open_backup_editor(w, "editConditionsRow", "backupConditionsEditPage"));
    CHECK(2871, flick != nullptr, "the run conditions did not open");
    QQuickItem* network = lookup(w, "requireNetworkCheck");
    CHECK(2872, network && network->isVisible() && lookup(w, "knownNetworkCheck_OfficeWifi"),
          "(a) the run conditions show no network conditions");
    CHECK(2873, fits(flick), qPrintable(QStringLiteral("(a) the run conditions scroll: %1").arg(heights(flick))));
    CHECK_RC(shot(w, other_shot(out_path, "m6-edit-pages-height", "m6-edit-pages-conditions"), 2874));
    finish_incubation(w);

    flick = flickable_of(open_backup_editor(w, "editExcludesRow", "backupExcludesEditPage"));
    CHECK(2875, flick != nullptr, "the exclude rules did not open");
    CHECK_RC(shot(w, other_shot(out_path, "m6-edit-pages-height", "m6-edit-pages-excludes"), 2876));
    finish_incubation(w);

    QQuickItem* page = open_backup_editor(w, "editScheduleRow", "backupScheduleEditPage");
    flick = flickable_of(page);
    CHECK(2877, flick != nullptr, "the schedule did not open");
    // Every frequency, with the global overdue threshold and with one of its own (one more row).
    for (const bool global_overdue : { true, false }) {
        page->setProperty("useGlobalOverdue", global_overdue);
        for (const char* kind : { "daily", "specific_weekdays", "every_n_days", "manual_only" }) {
            page->setProperty("scheduleKind", QString::fromLatin1(kind));
            lay_out(w);
            CHECK(2878, fits(flick), qPrintable(QStringLiteral("(a) the schedule «%1» (global overdue threshold: %2) scrolls: %3")
                .arg(QLatin1String(kind)).arg(global_overdue).arg(heights(flick))));
        }
    }
    page->setProperty("useGlobalOverdue", true);
    page->setProperty("scheduleKind", QStringLiteral("daily"));
    lay_out(w);
    return shot(w, out_path, 2879);
}

// The text of the saved window geometry (empty without a file).
QString window_file_text() {
    QFile file(qEnvironmentVariable("XDG_STATE_HOME") + QStringLiteral("/kestic/window.toml"));
    return file.open(QIODevice::ReadOnly) ? QString::fromUtf8(file.readAll()) : QString();
}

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

int form_edges_scene(QQuickWindow* w, const QString&, const QString& out_path) { return form_edges_checks(w, out_path); }
int form_result_scene(QQuickWindow* w, const QString&, const QString& out_path) { return form_result_checks(w, out_path); }

} // namespace

void run_rest_login_scene(QQuickWindow* window, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    if (const int rc = rest_login_checks(window, lang, out_path)) {
        smoke_fail("M6", rc, QStringLiteral("AC-M6-18-2 failed with code %1, see stderr").arg(rc));
        return;
    }
    smoke_finish("M6", warnings.get());
}

void run_sftp_parent_scene(QQuickWindow* window, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    if (const int rc = sftp_parent_checks(window, lang, out_path)) {
        smoke_fail("M6", rc, QStringLiteral("AC-M6-19-2 failed with code %1, see stderr").arg(rc));
        return;
    }
    smoke_finish("M6", warnings.get());
}

void run_form_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, const QString&, const QString&)> kScenarios[] = {
        { "m6-form-edges", form_edges_scene },
        { "m6-form-result", form_result_scene },
        { "m6-form-variables", form_variables_checks },
        { "m6-form-host-key", form_host_key_checks },
        { "m6-form-folder-drive", folder_drive_checks },
        { "m6-form-folder-current", folder_current_checks },
    };
    int rc = -1;
    if (auto* fn = find_scenario(kScenarios, scene)) {
        rc = fn(window, lang, out_path);
    }
    exit_scenario("M6", scene, rc, 2099, *warnings);
}

void run_layout_scene(QQuickWindow* window, const QString& scene, const std::shared_ptr<QStringList>& warnings,
    const QString& out_path, const QString& lang) {
    static const NamedScenario<int (*)(QQuickWindow*, const QString&, const QString&)> kScenarios[] = {
        { "m6-retention-table", retention_table_checks },
        { "m6-retention-narrow", retention_narrow_checks },
        { "m6-retention-between", retention_between_checks },
        { "m6-retention-tab", retention_tab_checks },
        { "m6-edit-pages-height", edit_pages_height_checks },
        { "m6-window-size", window_size_checks },
    };
    int rc = -1;
    if (auto* fn = find_scenario(kScenarios, scene)) {
        rc = fn(window, lang, out_path);
    }
    exit_scenario("M6", scene, rc, 2899, *warnings);
}

} // namespace kestic::smoke
