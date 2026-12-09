// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S33 slow-query/stale-answer scenes and shared M6 smoke helpers.

#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include <QAbstractItemModel>
#include <QJSValue>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QPointer>
#include <QQmlComponent>
#include <QQmlContext>
#include <QQmlEngine>
#include <QQmlExpression>
#include <QUrl>
#include <chrono>

namespace kestic::smoke {

using namespace std::chrono_literals;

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
            // The filtered list and the page the hit asked for are in (> 2x SLOW_REPLY).
            if (!list || list->property("count").toInt() >= 200 || settle->elapsed() < 5000) return;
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
    auto largest_gap = watch_main_thread_gaps(window, stop);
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
            if (since_done->elapsed() < 3000) return;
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


// Scrolls the page `page_name` so that `item` is in view (the narrow window does not show all of
// it).
void show_on_page(QQuickWindow* w, const char* page_name, QQuickItem* item) {
    QQuickItem* page = lookup(w, page_name);
    auto* flick = page ? qvariant_cast<QQuickItem*>(page->property("flickable")) : nullptr;
    auto* content = flick ? qvariant_cast<QQuickItem*>(flick->property("contentItem")) : nullptr;
    if (!content || !item) {
        return;
    }
    // A list or form still being laid out moves the item after it was scrolled into view.
    wait_settled(w, item);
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
    wait_settled(w, item);
}

// The other screenshot of a scene: `out_path` with `from` replaced by `to`.
QString other_shot(const QString& out_path, const char* from, const char* to) {
    QString shot_path = out_path;
    shot_path.replace(QLatin1String(from), QLatin1String(to));
    return shot_path;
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

} // namespace kestic::smoke
