// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S05 adopt-backups smoke scenes: adoptable backup list, confirmation dialog, and busy
// indicator states while taking backups over.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m4_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"
#include <QCoreApplication>
#include <QQuickItem>
#include <QSignalSpy>
#include <qtestmouse.h>

namespace kestic::smoke {

namespace {

using a11y::call;
using a11y::settle;

// AC-M6-05-3, AC-M6-05-4, AC-M6-05-10 on «Take Backups Over» of the first destination: the
// backup `KESTIC_SMOKE_ADOPT_RECENT` (3 days old, from computer «alt») names host and time and
// warns; `KESTIC_SMOKE_ADOPT_OLD` (8 days old) does not. «Take Over Selected» asks with the number
// of snapshots of both (`KESTIC_SMOKE_ADOPT_SNAPSHOTS`); Escape and Cancel close it and take
// nothing over (the Rust test checks the daemon state afterwards). A backup of this computer
// (`KESTIC_SMOKE_ADOPT_OWN`, 3 days old) does not warn; one whose description cannot be read
// (`KESTIC_SMOKE_ADOPT_UNREADABLE`) cannot be ticked; the orphaned backup has its line.
int adopt_page_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const bool de = lang == QLatin1String("de");
    const QString recent = qEnvironmentVariable("KESTIC_SMOKE_ADOPT_RECENT");
    const QString old = qEnvironmentVariable("KESTIC_SMOKE_ADOPT_OLD");
    const int snapshots = qEnvironmentVariableIntValue("KESTIC_SMOKE_ADOPT_SNAPSHOTS");
    const QString own = qEnvironmentVariable("KESTIC_SMOKE_ADOPT_OWN");
    const QString unreadable = qEnvironmentVariable("KESTIC_SMOKE_ADOPT_UNREADABLE");
    wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000);
    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, destination_id_at(w, 0)));
    CHECK(16400, wait_until([&] { return lookup(w, "destinationDetailPage") != nullptr; }, 5000), "no destination detail");
    settle(w);
    QQuickItem* adopt_row = lookup(w, "adoptBackupsRow");
    m4::scroll_into_view(adopt_row);
    settle(w);
    CHECK(16401, click_ui_item(w, adopt_row, "Take backups over"), "the row «Take backups over» takes no click");
    CHECK(16402, wait_until([&] { return lookup(w, "adoptBackupsPage") != nullptr; }, 5000), "no page «Take Backups Over»");
    const QByteArray recent_latest = QStringLiteral("adoptLatest_%1").arg(recent).toUtf8();
    const QByteArray old_latest = QStringLiteral("adoptLatest_%1").arg(old).toUtf8();
    CHECK(16403, wait_until([&] { return lookup(w, recent_latest.constData()) && lookup(w, old_latest.constData()); }, 20000),
        "the two backups of computer «alt» are not listed");
    settle(w);

    const QString recent_text = lookup(w, recent_latest.constData())->property("text").toString();
    const QString recent_expected = de ? QStringLiteral("Letzter Snapshot vor 3 Tagen von Rechner „alt“")
                                       : QStringLiteral("Last snapshot 3 days ago from computer ‘alt’");
    CHECK_EQ(16404, recent_text, recent_expected, "AC-M6-05-3 (a) host and time of the young backup");
    QQuickItem* recent_warning = lookup(w, QStringLiteral("adoptWarning_%1").arg(recent).toUtf8().constData());
    CHECK(16405, recent_warning && recent_warning->isVisible(), "AC-M6-05-3 (b) no warning on the young backup");
    const QString warning_phrase = de ? QStringLiteral("Übernehmen heißt: Der andere Rechner soll dieses Backup nicht mehr ausführen")
                                      : QStringLiteral("Taking it over means: the other computer should no longer run this backup");
    CHECK(16406, recent_warning->property("text").toString().contains(warning_phrase),
        qPrintable(QStringLiteral("AC-M6-05-3 (b) the warning: %1").arg(recent_warning->property("text").toString())));
    CHECK(16473, recent_warning->property("plainText").toString().contains(warning_phrase)
        && recent_warning->property("text").toString().startsWith(QStringLiteral("<span>")),
        "V-06: adoptWarning must use LiteralMessage");
    QQuickItem* adopt_err = lookup(w, "adoptErrorMessage");
    CHECK(16474, adopt_err && adopt_err->property("plainText").isValid()
        && adopt_err->property("text").toString().startsWith(QStringLiteral("<span>")),
        "V-06: adoptErrorMessage must use LiteralMessage");

    const QString old_text = lookup(w, old_latest.constData())->property("text").toString();
    const QString old_expected = de ? QStringLiteral("Letzter Snapshot vor 8 Tagen von Rechner „alt“")
                                    : QStringLiteral("Last snapshot 8 days ago from computer ‘alt’");
    CHECK_EQ(16407, old_text, old_expected, "AC-M6-05-4 the old backup names its time");
    QQuickItem* old_warning = lookup(w, QStringLiteral("adoptWarning_%1").arg(old).toUtf8().constData());
    CHECK(16408, old_warning && !old_warning->isVisible(), "AC-M6-05-4 a warning on the 8 days old backup");

    QQuickItem* own_latest = lookup(w, QStringLiteral("adoptLatest_%1").arg(own).toUtf8().constData());
    QQuickItem* own_warning = lookup(w, QStringLiteral("adoptWarning_%1").arg(own).toUtf8().constData());
    CHECK2(16420, own_latest && own_latest->property("text").toString().contains(de ? QStringLiteral("vor 3 Tagen") : QStringLiteral("3 days ago")),
        own_warning && !own_warning->isVisible(), "AC-M6-05-4 a 3 days old backup of this computer warns");
    QQuickItem* unreadable_check = lookup(w, QStringLiteral("adoptCheck_%1").arg(unreadable).toUtf8().constData());
    CHECK(16421, unreadable_check && !unreadable_check->property("enabled").toBool(),
        "AC-M6-05-10 (a) a backup whose description cannot be read can be ticked");
    QQuickItem* unreadable_line = lookup(w, QStringLiteral("adoptUnreadable_%1").arg(unreadable).toUtf8().constData());
    CHECK_EQ(16423, unreadable_line ? unreadable_line->property("text").toString() : QString(),
        de ? QStringLiteral("Die Beschreibung lässt sich nicht lesen.") : QStringLiteral("The description cannot be read."),
        "the unreadable backup shows the raw reason instead of one translated sentence");
    QQuickItem* orphaned = lookup(w, "adoptOrphanedLine");
    CHECK(16422, orphaned && orphaned->isVisible() && orphaned->property("text").toString().startsWith(de ? QStringLiteral("Verwaist: 1 Backup") : QStringLiteral("Orphaned: 1 backup")),
        "no line for the orphaned backup");

    QObject* action = lookup<QObject>(w, "adoptSelectedAction");
    CHECK(16409, action && !action->property("enabled").toBool(), "«Take Over Selected» enabled with nothing selected");
    for (const QString& id : { recent, old }) {
        QQuickItem* check = lookup(w, QStringLiteral("adoptCheck_%1").arg(id).toUtf8().constData());
        m4::scroll_into_view(check);
        settle(w);
        CHECK(16410, click_ui_item(w, check, "backup checkbox"), "a backup checkbox takes no click");
    }
    CHECK(16411, wait_until([&] { return action->property("enabled").toBool(); }, 2000), "«Take Over Selected» stays disabled");
    m4::scroll_into_view(lookup(w, recent_latest.constData()));
    settle(w);
    CHECK_RC(shot(w, out_path, 16412));

    QObject* dialog = lookup<QObject>(w, "confirmAdoptDialog");
    trigger(action);
    CHECK(16413, wait_until([&] { return is_open(dialog); }, 2000), "AC-M6-05-10 no confirmation");
    settle(w);
    const QString count_text = de ? QStringLiteral("%1 Snapshots erhalten neue IDs.").arg(snapshots)
                                  : QStringLiteral("%1 snapshots get new IDs.").arg(snapshots);
    CHECK_EQ(16414, dialog->property("subtitle").toString(), count_text, "AC-M6-05-10 (a) the number of snapshots");
    CHECK_RC(shot(w, QString(out_path).replace(QStringLiteral(".png"), QStringLiteral("-confirm.png")), 16415));

    send_key(w, Qt::Key_Escape);
    CHECK(16416, wait_until([&] { return is_closed(dialog); }, 2000), "AC-M6-05-10 (b) Escape leaves the confirmation open");
    trigger(action);
    CHECK(16417, wait_until([&] { return is_open(dialog); }, 2000), "the confirmation does not open again");
    QMetaObject::invokeMethod(dialog, "reject");
    CHECK(16418, wait_until([&] { return is_closed(dialog); }, 2000), "AC-M6-05-10 (b) Cancel leaves the confirmation open");
    settle(w);
    QQuickItem* waiting_ind = lookup(w, "adoptWaitingIndicator");
    CHECK(16419, lookup(w, "adoptBackupsPage") && m3::count_visible(w, "adoptWaitingMessage") == 0
        && waiting_ind && !waiting_ind->isVisible() && !waiting_ind->property("running").toBool(),
        "AC-M6-05-10 (b) the page waits for a run after Cancel");
    return 0;
}

// Issue #479: while AdoptBackupsPage waits on an adoption run, `adoptWaitingMessage` shows a
// running `BusyIndicator` (`smallMedium`, `Accessible.name` = status text) alongside the status
// label, disables selection controls, keeps Tab/Escape clean, and disappears once adoption ends.
int adopt_waiting_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString first_id = qEnvironmentVariable("KESTIC_SMOKE_ADOPT_FIRST");
    const QString old_id = qEnvironmentVariable("KESTIC_SMOKE_ADOPT_OLD");
    const QString recent_id = qEnvironmentVariable("KESTIC_SMOKE_ADOPT_RECENT");
    const QString hold_file = qEnvironmentVariable("KESTIC_SMOKE_HOLD_FILE");
    CHECK(16430, !dest_id.isEmpty() && !first_id.isEmpty() && !old_id.isEmpty()
        && !recent_id.isEmpty() && !hold_file.isEmpty(),
        "adopt-waiting env vars missing");
    QAbstractItemModel* backups_model = model_named(w, "backupsModel");
    CHECK(16431, backups_model != nullptr && wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000),
        "models did not load");
    const int initial_backups = backups_model->rowCount();

    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    CHECK(16432, wait_until([&] { return lookup(w, "destinationDetailPage") != nullptr; }, 5000),
        "no destination detail");
    settle(w);
    QQuickItem* adopt_row = lookup(w, "adoptBackupsRow");
    m4::scroll_into_view(adopt_row);
    settle(w);
    CHECK(16433, click_ui_item(w, adopt_row, "Take backups over"), "Take backups over row takes no click");
    QQuickItem* adopt_page = nullptr;
    CHECK(16434, wait_until([&] { return (adopt_page = lookup(w, "adoptBackupsPage")) != nullptr; }, 5000),
        "no AdoptBackupsPage");
    const QByteArray old_check_name = QStringLiteral("adoptCheck_%1").arg(old_id).toUtf8();
    const QByteArray recent_check_name = QStringLiteral("adoptCheck_%1").arg(recent_id).toUtf8();
    const QByteArray old_row_name = QStringLiteral("adoptRow_%1").arg(old_id).toUtf8();
    const QByteArray recent_row_name = QStringLiteral("adoptRow_%1").arg(recent_id).toUtf8();
    CHECK(16435, wait_until([&] {
        return lookup(w, old_row_name.constData()) && lookup(w, recent_row_name.constData());
    }, 20000), "adoptable backups did not load");
    settle(w);

    QQuickItem* waiting_row = lookup(w, "adoptWaitingMessage");
    QQuickItem* waiting_ind = lookup(w, "adoptWaitingIndicator");
    QQuickItem* waiting_lbl = lookup(w, "adoptWaitingLabel");
    QQuickItem* adopt_list = lookup(w, "adoptBackupsList");
    CHECK(16436, waiting_row && !waiting_row->isVisible()
        && waiting_ind && !waiting_ind->isVisible() && !waiting_ind->property("running").toBool()
        && adopt_list && adopt_list->isEnabled(),
        "AdoptBackupsPage: waiting indicator hidden/stopped and list enabled when idle");

    // Scroll down to the bottom row and click the row itself so `old_row` holds focus, then
    // trigger the action without moving focus (matching Alt+T mnemonic activation) so
    // `DialogFocus::leave` is tested against scrolling `adoptWaitingMessage` back out of view.
    QQuickItem* old_row = lookup(w, old_row_name.constData());
    m4::scroll_into_view(old_row);
    settle(w);
    auto* flick = adopt_page->property("flickable").value<QQuickItem*>();
    CHECK(16437, flick && flick->property("contentY").toReal() > 0.0
        && click_ui_item(w, old_row, "bottom backup row"),
        "list did not scroll to bottom row or bottom row takes no click");
    QObject* action = lookup<QObject>(w, "adoptSelectedAction");
    CHECK(16438, action && wait_until([&] { return action->property("enabled").toBool(); }, 2000),
        "Take Over Selected stays disabled");
    trigger(action);
    QObject* dialog = lookup<QObject>(w, "confirmAdoptDialog");
    CHECK(16440, dialog && wait_until([&] { return is_open(dialog); }, 2000), "confirmation dialog did not open");
    settle(w);

    HoldGate hold(hold_file);
    QQuickItem* confirm_btn = action_button(w, QStringLiteral("confirmAdoptAction"));
    CHECK(16441, confirm_btn && click_ui_item(w, confirm_btn, "Take Over"), "Take Over button takes no click");
    CHECK(16442, wait_until([&] {
        QQuickItem* oc = lookup(w, old_check_name.constData());
        QQuickItem* rc = lookup(w, recent_check_name.constData());
        return is_closed(dialog) && waiting_row->isVisible() && waiting_ind->isVisible()
            && waiting_ind->property("running").toBool()
            && waiting_ind->width() > 0.0 && waiting_ind->height() > 0.0
            && !action->property("enabled").toBool() && !adopt_list->isEnabled()
            && oc && !oc->isEnabled() && rc && !rc->isEnabled()
            && m3::count_visible(w, "adoptEmptyMessage") == 0;
    }, 5000), "AdoptBackupsPage: busy indicator visible/running/sized and list disabled while waiting");

    const QString expected_text = m3::loc(lang,
        "Taking backups over\u2026", "Backups werden \u00fcbernommen\u2026");
    CHECK_EQ(16443, waiting_lbl ? waiting_lbl->property("text").toString() : QString(), expected_text,
        "AdoptBackupsPage: waiting label text");
    CHECK_EQ(16444, m3::accessible_name(waiting_ind), expected_text,
        "AdoptBackupsPage: BusyIndicator Accessible.name");
    CHECK_EQ(16445, m3::accessible_name(waiting_lbl), expected_text,
        "AdoptBackupsPage: waiting label Accessible.name");

    settle(w);
    CHECK(16446, wait_until([&] {
        const qreal top = waiting_row->mapToItem(flick, QPointF(0, 0)).y();
        const qreal bottom = waiting_row->mapToItem(flick, QPointF(0, waiting_row->height())).y();
        return waiting_row->height() > 0.0 && top >= -1.0 && bottom <= flick->height() + 1.0;
    }, 3000), "AdoptBackupsPage: busy indicator stays in viewport after DialogFocus::leave");

    CHECK_RC(shot(w, out_path, 16448));

    // Clicking a visible row or Tabbing around the page while waiting must never focus `adoptBackupsList`.
    const QByteArray first_row_name = QStringLiteral("adoptRow_%1").arg(first_id).toUtf8();
    QQuickItem* first_row = lookup(w, first_row_name.constData());
    CHECK(16458, first_row && first_row->isVisible(), "first backup row visible below waiting indicator");
    const QPointF first_center = first_row->mapToScene(QPointF(first_row->width() / 2.0, first_row->height() / 2.0));
    QTest::mouseClick(w, Qt::LeftButton, Qt::NoModifier, first_center.toPoint());
    QCoreApplication::processEvents();
    CHECK(16459, !adopt_list->hasActiveFocus()
        && !first_row->hasActiveFocus() && !first_row->property("highlighted").toBool(),
        "AdoptBackupsPage: clicking a row while waiting must not focus or highlight it");
    for (int step = 0; step < 8; ++step) {
        send_key(w, Qt::Key_Tab);
        QCoreApplication::processEvents();
        CHECK(16447, lookup(w, "adoptBackupsPage") == adopt_page && waiting_ind->property("running").toBool()
            && !adopt_list->hasActiveFocus()
            && w->activeFocusItem() != nullptr && w->activeFocusItem()->isEnabled(),
            "AdoptBackupsPage: Tab navigation skips disabled list and stays clean while waiting");
    }

    hold.release();
    CHECK(16449, wait_until([&] {
        QQuickItem* rc = lookup(w, recent_check_name.constData());
        return !waiting_row->isVisible() && !waiting_ind->isVisible()
            && !waiting_ind->property("running").toBool()
            && adopt_list->isEnabled()
            && lookup(w, old_row_name.constData()) == nullptr && rc && rc->isEnabled();
    }, 60000), "AdoptBackupsPage: busy indicator disappears and list reloads once adoption completes");

    // Second adoption: verify Escape leaves AdoptBackupsPage cleanly while waiting and the run
    // still completes in the daemon without warnings.
    QQuickItem* recent_check = lookup(w, recent_check_name.constData());
    m4::scroll_into_view(recent_check);
    settle(w);
    CHECK(16450, click_ui_item(w, recent_check, "recent backup checkbox"), "recent backup checkbox takes no click");
    CHECK(16451, wait_until([&] { return action->property("enabled").toBool(); }, 2000),
        "Take Over Selected stays disabled for second backup");
    CHECK(16452, click_ui_item(w, action_button(w, QStringLiteral("adoptSelectedAction")), "Take Over Selected"),
        "Take Over Selected button takes no click for second backup");
    CHECK(16453, wait_until([&] { return is_open(dialog); }, 2000), "second confirmation did not open");
    settle(w);

    HoldGate hold_esc(hold_file);
    confirm_btn = action_button(w, QStringLiteral("confirmAdoptAction"));
    CHECK(16454, confirm_btn && click_ui_item(w, confirm_btn, "Take Over"), "second Take Over takes no click");
    CHECK(16455, wait_until([&] {
        return is_closed(dialog) && waiting_row->isVisible() && waiting_ind->isVisible()
            && waiting_ind->property("running").toBool();
    }, 5000), "AdoptBackupsPage: busy indicator visible before Escape");

    send_key(w, Qt::Key_Escape);
    CHECK(16456, wait_until([&] {
        return lookup(w, "adoptBackupsPage") == nullptr && lookup(w, "destinationDetailPage") != nullptr;
    }, 3000), "AdoptBackupsPage: Escape closes page cleanly while waiting");
    hold_esc.release();
    CHECK(16457, wait_until([&] { return backups_model->rowCount() >= initial_backups + 2; }, 60000),
        "AdoptBackupsPage: adoption run finishes after closing the page via Escape");
    return 0;
}

// Verifies on an empty destination that (a) a `ListAdoptableBackups` reply arriving while
// `page.waiting` is true is ignored (`loading` stays true, `adoptEmptyMessage` and
// `adoptLoadingIndicator` stay hidden), (b) when `AdoptBackups` fails, the busy indicator hides
// and `adoptRunErrorMessage` appears, and (c) when `page.waiting` turns true on an already-empty
// loaded page, `adoptEmptyMessage` hides alongside `adoptWaitingMessage`.
int adopt_empty_waiting_checks(QQuickWindow* w, const QString& /*lang*/, const QString& out_path) {
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString hold_file = qEnvironmentVariable("KESTIC_SMOKE_HOLD_FILE");
    const QString list_hold_file = qEnvironmentVariable("KESTIC_SMOKE_LIST_HOLD_FILE");
    CHECK(16460, !dest_id.isEmpty() && !hold_file.isEmpty() && !list_hold_file.isEmpty(),
        "adopt-empty-waiting env vars missing");
    CHECK(16461, wait_until([&] { return !destination_id_at(w, 0).isEmpty(); }, 5000), "models did not load");

    QMetaObject::invokeMethod(w, "openDestinationDetailById", Q_ARG(QVariant, dest_id));
    CHECK(16462, wait_until([&] { return lookup(w, "destinationDetailPage") != nullptr; }, 5000),
        "no destination detail");
    settle(w);
    QQuickItem* adopt_row = lookup(w, "adoptBackupsRow");
    m4::scroll_into_view(adopt_row);
    settle(w);

    HoldGate hold_list(list_hold_file);
    CHECK(16463, click_ui_item(w, adopt_row, "Take backups over"), "Take backups over row takes no click");
    QQuickItem* adopt_page = nullptr;
    CHECK(16464, wait_until([&] { return (adopt_page = lookup(w, "adoptBackupsPage")) != nullptr; }, 5000),
        "no AdoptBackupsPage");
    QQuickItem* waiting_row = lookup(w, "adoptWaitingMessage");
    QQuickItem* waiting_ind = lookup(w, "adoptWaitingIndicator");
    QQuickItem* loading_ind = lookup(w, "adoptLoadingIndicator");
    auto* backend = adopt_page->property("appBackend").value<QObject*>();
    CHECK(16465, waiting_row && waiting_ind && loading_ind && backend
        && wait_until([&] {
            return adopt_page->property("loading").toBool()
                && adopt_page->property("listRequest").toInt() > 0 && loading_ind->isVisible();
        }, 3000),
        "AdoptBackupsPage: loading indicator visible while initial ListAdoptableBackups is held");
    const int list_req = adopt_page->property("listRequest").toInt();
    const QMetaObject* backend_meta = backend->metaObject();
    QSignalSpy answers(backend, backend_meta->method(backend_meta->indexOfSignal("daemonCallDone(int,bool,QString)")));

    // Enter waiting before the held ListAdoptableBackups resolves.
    HoldGate hold_adopt(hold_file);
    QMetaObject::invokeMethod(adopt_page, "takeOver");
    CHECK(16466, wait_until([&] {
        return waiting_row->isVisible() && waiting_ind->isVisible()
            && waiting_ind->property("running").toBool() && !loading_ind->isVisible();
    }, 5000), "AdoptBackupsPage: waiting indicator replaces centered loading indicator");

    hold_list.release();
    CHECK(16467, wait_until([&] {
        for (const QList<QVariant>& answer : answers) {
            if (answer.at(0).toInt() == list_req) {
                return true;
            }
        }
        return false;
    }, 10000), "held ListAdoptableBackups answer did not arrive");
    settle(w);
    CHECK(16468, adopt_page->property("loading").toBool() && m3::count_visible(w, "adoptEmptyMessage") == 0
        && waiting_row->isVisible() && !loading_ind->isVisible(),
        "AdoptBackupsPage: stale ListAdoptableBackups reply ignored while waiting");

    // Releasing AdoptBackups fails (empty confirmIds): waiting clears and run error is shown.
    hold_adopt.release();
    CHECK(16469, wait_until([&] {
        return !waiting_row->isVisible() && !waiting_ind->isVisible()
            && !waiting_ind->property("running").toBool()
            && m3::count_visible(w, "adoptRunErrorMessage") == 1
            && !adopt_page->property("loading").toBool()
            && m3::count_visible(w, "adoptEmptyMessage") == 1;
    }, 10000), "AdoptBackupsPage: failed AdoptBackups clears busy indicator, shows error and reloads empty state");
    QQuickItem* run_err = lookup(w, "adoptRunErrorMessage");
    CHECK(16475, run_err && !run_err->property("plainText").toString().isEmpty()
        && run_err->property("text").toString().startsWith(QStringLiteral("<span>")),
        "V-06: adoptRunErrorMessage must use LiteralMessage");

    // Entering waiting from an already-empty loaded page must hide adoptEmptyMessage.
    HoldGate hold_adopt2(hold_file);
    QMetaObject::invokeMethod(adopt_page, "takeOver");
    CHECK(16470, wait_until([&] {
        return waiting_row->isVisible() && waiting_ind->isVisible()
            && waiting_ind->property("running").toBool()
            && m3::count_visible(w, "adoptEmptyMessage") == 0;
    }, 5000), "AdoptBackupsPage: adoptEmptyMessage hidden while waiting on empty page");

    hold_adopt2.release();
    CHECK(16471, wait_until([&] {
        return !waiting_row->isVisible() && !waiting_ind->isVisible()
            && !waiting_ind->property("running").toBool()
            && m3::count_visible(w, "adoptEmptyMessage") == 1;
    }, 10000), "AdoptBackupsPage: adoptEmptyMessage returns after waiting ends");
    return shot(w, out_path, 16472);
}

} // namespace

int adopt_scene_checks(QQuickWindow* w, const QString& scene, const QString& lang, const QString& out_path) {
    static const NamedScenario<int (*)(QQuickWindow*, const QString&, const QString&)> kScenarios[] = {
        { "m6-forms-adopt-page", adopt_page_checks },
        { "m6-forms-adopt-waiting", adopt_waiting_checks },
        { "m6-forms-adopt-empty-waiting", adopt_empty_waiting_checks },
    };
    if (auto* fn = find_scenario(kScenarios, scene)) {
        return fn(w, lang, out_path);
    }
    return -1;
}

} // namespace kestic::smoke
