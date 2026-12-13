// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M6-S40b smoke scenes: highlighted rows, headings and buttons, help texts, messages and banners,
// dialogs, toasts and the name check of the destination form, and the times on the card.

#include "src/smoke/smoke_common.h"
#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_m3_util.h"
#include "src/smoke/smoke_m6.h"
#include "src/smoke/smoke_m6_a11y.h"
#include <cstdlib>
#include <QColor>
#include <QFile>
#include <QFont>
#include <QImage>
#include <QRect>
#include <QMetaObject>
#include <QQmlContext>
#include <QQmlEngine>
#include <QQmlExpression>
#include <QQuickItem>
#include <QRectF>
#include <QStringList>
#include <qtestmouse.h>
#include <QVariant>

namespace kestic::smoke {

namespace {

using a11y::settle;

// `expr` evaluated in the QML context of `obj`, with `obj` as its scope.
QVariant eval(QObject* obj, const QString& expr) {
    QQmlExpression e(qmlContext(obj), obj, expr);
    return e.evaluate();
}

bool inherits_name(const QObject* obj, const char* part) {
    for (const QMetaObject* meta = obj->metaObject(); meta != nullptr; meta = meta->superClass()) {
        if (QLatin1String(meta->className()).contains(QLatin1String(part))) {
            return true;
        }
    }
    return false;
}

QList<QQuickItem*> descendants(QQuickItem* root) {
    QList<QQuickItem*> all;
    collect_visual_descendants(root, all);
    return all;
}

QQuickItem* inside(QQuickItem* root, const char* name) {
    const auto item_list = descendants(root);
    for (QQuickItem* item : item_list) {
        if (item->objectName() == QLatin1String(name)) {
            return item;
        }
    }
    return nullptr;
}

// The shown row called `name` that is highlighted, or nullptr.
QQuickItem* highlighted_row(QQuickWindow* w, const char* name) {
    const auto o_list = objects_named(w, name);
    for (QObject* o : o_list) {
        auto* item = qobject_cast<QQuickItem*>(o);
        if (item != nullptr && item->isVisible() && item->property("highlighted").toBool()) {
            return item;
        }
    }
    return nullptr;
}

QRectF scene_rect(QQuickItem* item) {
    return item->mapRectToScene(QRectF(0, 0, item->width(), item->height()));
}

qreal large_spacing(QQuickWindow* w) {
    return eval(w, QStringLiteral("Kirigami.Units.largeSpacing")).toReal();
}

int distance(const QColor& a, const QColor& b) {
    return std::abs(a.red() - b.red()) + std::abs(a.green() - b.green()) + std::abs(a.blue() - b.blue());
}

// The drawn colour of the icon `icon` on the background `background`: of its rendered pixels the
// one that differs most from the background.
QColor chevron_ink(QQuickItem* icon, const QColor& background) {
    QQuickWindow* w = icon->window();
    // Offscreen, a grab may return the last frame; a size change makes the window draw anew.
    const QSize size = w->size();
    w->resize(size.width(), size.height() + 1);
    (void)w->grabWindow();
    w->resize(size);
    const QImage image = w->grabWindow();
    const qreal ratio = image.width() / qreal(w->width());
    const QRect area = QRectF(scene_rect(icon).topLeft() * ratio, scene_rect(icon).size() * ratio).toAlignedRect();
    QColor ink = background;
    for (int y = area.top(); y <= area.bottom(); ++y) {
        for (int x = area.left(); x <= area.right(); ++x) {
            const QColor pixel = image.pixelColor(x, y);
            if (distance(pixel, background) > distance(ink, background)) {
                ink = pixel;
            }
        }
    }
    return ink;
}

// AC-M6-40-2 on the highlighted row `row`: (a) the chevron `chevron` (if the row has one) in the
// colour of highlighted text, (b) the icon `icon` (if any) without a backdrop and drawn selected,
// (c) the title `title` in bold. Returns what breaks, one entry per statement, or nothing.
QStringList row_problems(QQuickItem* row, const char* title, const char* chevron, const char* icon) {
    QStringList problems;
    if (row == nullptr) {
        return { QStringLiteral("no highlighted row") };
    }
    const QString name = row->objectName() + QStringLiteral(": ");
    if (chevron != nullptr) {
        QQuickItem* c = inside(row, chevron);
        if (c == nullptr || !c->isVisible()) {
            problems << name + QStringLiteral("no chevron");
        } else {
            const QColor highlighted = eval(c, QStringLiteral("Kirigami.Theme.highlightedTextColor")).value<QColor>();
            const QColor colour = c->property("color").value<QColor>();
            if (colour != highlighted) {
                problems << name + QStringLiteral("(a) the chevron colour is %1, not %2").arg(colour.name(), highlighted.name());
            }
            const QColor text = eval(c, QStringLiteral("Kirigami.Theme.textColor")).value<QColor>();
            const QColor ink = chevron_ink(c, eval(c, QStringLiteral("Kirigami.Theme.highlightColor")).value<QColor>());
            if (distance(ink, highlighted) >= distance(ink, text)) {
                problems << name + QStringLiteral("(a) the chevron is drawn in %1, not in the colour of highlighted text").arg(ink.name());
            }
        }
    }
    if (icon != nullptr) {
        QQuickItem* i = inside(row, icon);
        if (i == nullptr || !i->isVisible()) {
            problems << name + QStringLiteral("no icon");
        } else {
            bool backdrop = false;
            const auto d_list = descendants(i);
            for (QQuickItem* d : d_list) {
                backdrop = backdrop || (d->isVisible() && inherits_name(d, "QQuickRectangle"));
            }
            if (backdrop) {
                problems << name + QStringLiteral("(b) a backdrop lies behind the icon");
            }
            QQuickItem* image = inside(row, (QByteArray(icon) + "Image").constData());
            if (image == nullptr || !image->property("selected").toBool()) {
                problems << name + QStringLiteral("(b) the icon is not drawn selected");
            }
        }
    }
    QQuickItem* t = inside(row, title);
    if (t == nullptr) {
        problems << name + QStringLiteral("no title");
    } else if (!t->property("font").value<QFont>().bold()) {
        problems << name + QStringLiteral("(c) the title is not bold");
    }
    return problems;
}

bool wait_for_list(QQuickWindow* w, const char* list) {
    return wait_until([&] {
        finish_incubation(w);
        QQuickItem* view = lookup(w, list);
        return view != nullptr && view->isVisible() && view->property("count").toInt() > 0 && !pages_moving(w);
    }, 15000);
}

// AC-M6-40-2: highlighted rows of «Backups» and of the restore area (backup, group, snapshot).
int rows_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    a11y::switch_tab(w, 1);
    CHECK(14900, wait_for_list(w, "backupsListView"), "the backups list stays empty");
    lookup(w, "backupsListPage")->setProperty("selectedBackupId", backup_id_at(w, 0));
    settle(w);
    QQuickItem* backup = highlighted_row(w, "backupListItem");
    CHECK(14901, backup != nullptr, "no backup row is highlighted");
    QStringList problems;
    problems = row_problems(backup, "backupRowTitle", nullptr, "backupRowSourceIcon");
    CHECK(14902, problems.isEmpty(), qPrintable(problems.join(QStringLiteral("; "))));

    a11y::switch_tab(w, 4);
    CHECK(14910, wait_for_list(w, "restoreBackupsListView"), "the restore area lists no backup");
    QQuickItem* first = lookup(w, "restoreBackupListItem");
    CHECK(14911, click_ui_item(w, first, "restore backup row"), "click on the backup row failed");
    CHECK(14912, wait_for_list(w, "restoreSnapshotsListView"), "the backup lists no snapshot");
    QQuickItem* restore_backup = highlighted_row(w, "restoreBackupListItem");
    CHECK(14913, restore_backup != nullptr, "no backup row of the restore area is highlighted");
    problems = row_problems(restore_backup, "restoreBackupTitle", "restoreBackupChevron", nullptr);
    CHECK(14914, problems.isEmpty(), qPrintable(problems.join(QStringLiteral("; "))));
    lookup(w, "restoreSnapshotsListView")->setProperty("currentIndex", 0);
    settle(w);
    QQuickItem* snapshot = highlighted_row(w, "restoreSnapshotListItem");
    CHECK(14921, snapshot != nullptr, "no snapshot row is highlighted");
    problems = row_problems(snapshot, "restoreSnapshotTitle", "restoreSnapshotChevron", nullptr);
    CHECK(14922, problems.isEmpty(), qPrintable(problems.join(QStringLiteral("; "))));

    QQuickItem* group = lookup(w, "restoreGroupListItem");
    CHECK(14930, group != nullptr && group->isVisible(), "the restore area lists no group");
    if (group->property("group").toString() == QLatin1String("check_overview")) {
        CHECK(19261, click_ui_item(w, group, "check_overview row"), "click on check_overview row failed");
        QObject* backend = child_object(w, "appBackend");
        CHECK(19262, wait_until([&] {
            finish_incubation(w);
            QQuickItem* g = lookup(w, "restoreGroupListItem");
            return backend && !backend->property("restore_overview_loading").toBool()
                && g != nullptr && g->isVisible()
                && g->property("group").toString() != QLatin1String("check_overview");
        }, 20000), "overview groups did not load after clicking check_overview");
        group = lookup(w, "restoreGroupListItem");
    }
    CHECK(14931, click_ui_item(w, group, "restore group row"), "click on the group row failed");
    CHECK(14932, wait_until([&] {
        finish_incubation(w);
        return highlighted_row(w, "restoreGroupListItem") != nullptr && !pages_moving(w);
    }, 10000), "the group row is not highlighted");
    problems = row_problems(highlighted_row(w, "restoreGroupListItem"), "restoreGroupTitle", "restoreGroupChevron",
                        "restoreGroupIcon");
    CHECK(14933, problems.isEmpty(), qPrintable(problems.join(QStringLiteral("; "))));
    CHECK(14940, wait_for_list(w, "restoreSnapshotsListView"), "the group lists no snapshot");
    lookup(w, "restoreSnapshotsListView")->setProperty("currentIndex", 0);
    settle(w);
    QQuickItem* foreign = highlighted_row(w, "restoreSnapshotListItem");
    CHECK(14941, foreign != nullptr, "no snapshot row of the group is highlighted");
    problems = row_problems(foreign, "restoreSnapshotTitle", "restoreSnapshotChevron", "restoreSnapshotHintIcon");
    CHECK(14942, problems.isEmpty(), qPrintable(problems.join(QStringLiteral("; "))));
    return shot(w, out_path, 14949);
}

// The visible headings on the page `page_name` that break the order (level 3 for a section with
// a large gap above it, level 4 below), or nothing.
QStringList heading_problems(QQuickWindow* w, const char* page_name, int& seen) {
    QQuickItem* page = lookup(w, page_name);
    if (page == nullptr) {
        return { QStringLiteral("%1 did not open").arg(QLatin1String(page_name)) };
    }
    QStringList out;
    const qreal gap = large_spacing(w);
    const auto item_list = descendants(page);
    for (QQuickItem* item : item_list) {
        if (!item->isVisible() || !inherits_name(item, "Heading")) {
            continue;
        }
        ++seen;
        const int level = item->property("level").toInt();
        const QString text = item->property("text").toString();
        // Level 5 are the labels of the form fields, which the form draws itself.
        if (level == 5) {
            --seen;
        } else if (level != 3 && level != 4) {
            out << QStringLiteral("%1: «%2» has level %3").arg(QLatin1String(page_name), text).arg(level);
        } else if (level == 3 && eval(item, QStringLiteral("Layout.topMargin")).toReal() < gap) {
            out << QStringLiteral("%1: «%2» has no large gap above").arg(QLatin1String(page_name), text);
        }
    }
    return out;
}

// Opens the page `page_name` with the window function `function` and the id `id`.
bool open_page(QQuickWindow* w, const char* function, const QString& id, const char* page_name) {
    QMetaObject::invokeMethod(w, function, Q_ARG(QVariant, id));
    return wait_until([&] {
        finish_incubation(w);
        QQuickItem* page = lookup(w, page_name);
        return page != nullptr && page->isVisible() && !pages_moving(w);
    }, 10000);
}

// The text of the action or button `name`.
QString text_of_named(QQuickWindow* w, const char* name) {
    QObject* o = lookup<QObject>(w, name);
    return o == nullptr ? QStringLiteral("<%1 missing>").arg(QLatin1String(name)) : o->property("text").toString();
}

// AC-M6-40-3 (a), (c) to (e): the order of the headings, ▾ on the menu buttons, «…» on the buttons
// that open a dialog or an assistant, and chevrons without «…» on the navigation rows.
int headings_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    wait_until([&] { return !backup_id_at(w, 0).isEmpty() && !run_id_at(w, 0).isEmpty(); }, 10000);
    const QString backup = backup_id_at(w, 0);
    int seen = 0;
    QStringList problems;
    struct Page { const char* function; const char* name; };
    const Page backup_pages[] = {
        { "openBackupDetailById", "backupDetailPage" },
        { "openBackupSchedulePage", "backupScheduleEditPage" },
        { "openBackupRetentionPage", "backupRetentionPage" },
        { "openBackupExcludesPage", "backupExcludesEditPage" },
        { "openBackupFullConfigPage", "backupFullConfigPage" },
    };
    for (const Page& p : backup_pages) {
        QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, backup));
        CHECK(14950, open_page(w, p.function, backup, p.name), p.name);
        problems << heading_problems(w, p.name, seen);
    }
    CHECK(14951, open_page(w, "openDestinationDetailById", destination_id_at(w, 0), "destinationDetailPage"),
          "the destination detail did not open");
    problems << heading_problems(w, "destinationDetailPage", seen);

    // (e) The navigation rows of both detail pages: a chevron and no «…».
    int nav_rows = 0;
    const auto nav_problems = [&](const char* page_name) {
        QStringList out;
        const auto item_list = descendants(lookup(w, page_name));
        for (QQuickItem* item : item_list) {
            if (!item->isVisible() || !item->metaObject()->className()
                || !QLatin1String(item->metaObject()->className()).startsWith(QLatin1String("NavRow"))) {
                continue;
            }
            ++nav_rows;
            const QString label = item->property("labelText").toString();
            bool chevron = false;
            const auto d_list = descendants(item);
            for (QQuickItem* d : d_list) {
                chevron = chevron || (d->isVisible() && d->property("source").toString() == QLatin1String("go-next-symbolic"));
            }
            if (label.endsWith(QChar(0x2026))) {
                out << QStringLiteral("«%1» ends with …").arg(label);
            }
            if (!chevron) {
                out << QStringLiteral("«%1» has no chevron").arg(label);
            }
        }
        return out;
    };
    const QStringList destination_nav = nav_problems("destinationDetailPage");
    CHECK(14952, destination_nav.isEmpty(), qPrintable(QStringLiteral("(e) ") + destination_nav.join(QStringLiteral("; "))));
    CHECK(14953, open_page(w, "openRunDetailById", run_id_at(w, 0), "runDetailPage"), "the run detail did not open");
    problems << heading_problems(w, "runDetailPage", seen);
    CHECK(14954, problems.isEmpty(), qPrintable(QStringLiteral("(a) ") + problems.join(QStringLiteral("; "))));
    CHECK(14955, seen >= 8, "(a) fewer than eight headings were seen, so the pages did not open");

    CHECK(14956, open_page(w, "openBackupDetailById", backup, "backupDetailPage"), "the backup detail did not open");
    const QStringList backup_nav = nav_problems("backupDetailPage");
    CHECK(14957, backup_nav.isEmpty(), qPrintable(QStringLiteral("(e) ") + backup_nav.join(QStringLiteral("; "))));
    CHECK(14958, nav_rows >= 8, "(e) fewer than eight navigation rows were seen");

    // (c) The buttons that open a menu of durations carry ▾.
    const QString arrow = QStringLiteral(" ▾");
    const QString pause_backup = text_of_named(w, "backupDetailPauseAction");
    CHECK(14960, pause_backup.endsWith(arrow), qPrintable(QStringLiteral("(c) «%1» has no ▾").arg(pause_backup)));
    a11y::switch_tab(w, 0);
    settle(w);
    const QString pause_all = text_of_named(w, "pauseSchedulesAction");
    CHECK(14961, pause_all.endsWith(arrow), qPrintable(QStringLiteral("(c) «%1» has no ▾").arg(pause_all)));

    // (d) The buttons that open a dialog or an assistant end with «…».
    a11y::switch_tab(w, 1);
    settle(w);
    a11y::switch_tab(w, 2);
    settle(w);
    QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, backup));
    CHECK(14962, open_page(w, "openBackupRetentionPage", backup, "backupRetentionPage"), "the retention page did not open");
    struct Opener { const char* name; const char* opens; };
    const Opener openers[] = {
        { "setupFirstBackupButton", "the assistant «New Backup»" },
        { "newBackupHeaderAction", "the assistant «New Backup»" },
        { "addDestinationHeaderAction", "the assistant «Add Destination»" },
        { "backupDetailRenameAction", "the dialog «Rename»" },
        { "backupDetailRemoveAction", "the dialog «Remove»" },
        { "retentionShowExampleButton", "the dialog of the examples" },
    };
    for (const Opener& o : openers) {
        const QString text = text_of_named(w, o.name);
        CHECK(14963, text.endsWith(QChar(0x2026)),
              qPrintable(QStringLiteral("(d) «%1» opens %2 but has no …").arg(text, QString::fromUtf8(o.opens))));
    }
    return shot(w, out_path, 14967);
}

// AC-M6-40-4 (a), (b), (d) to (f): small help texts, the action of the message without a drive,
// the progress bar of a running restore, «Resume» once and the icons of the overview's actions.
int messages_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    wait_until([&] { return !backup_id_at(w, 0).isEmpty(); }, 10000);
    const QString backup = backup_id_at(w, 0);
    QObject* backend = child_object(w, "appBackend");
    CHECK(14970, backend != nullptr, "appBackend missing");

    // (a) Lasting help is a small text.
    struct Help { const char* function; const char* page; const char* help; };
    const Help helps[] = {
        { "openBackupRetentionPage", "backupRetentionPage", "retentionSemanticsInfo" },
        { "openBackupSchedulePage", "backupScheduleEditPage", "scheduleManualOnlyHint" },
        { "openBackupExcludesPage", "backupExcludesEditPage", "expertRulesReadonlyInfo" },
    };
    for (const Help& h : helps) {
        QMetaObject::invokeMethod(w, "openBackupDetailById", Q_ARG(QVariant, backup));
        CHECK(14971, open_page(w, h.function, backup, h.page), h.page);
        QQuickItem* help = lookup(w, h.help);
        CHECK(14972, help != nullptr, h.help);
        CHECK(14973, !inherits_name(help, "InlineMessage"), qPrintable(QStringLiteral("(a) %1 is a message").arg(QLatin1String(h.help))));
        CHECK(14974, inherits_name(help, "QQuickLabel"), qPrintable(QStringLiteral("(a) %1 is no label").arg(QLatin1String(h.help))));
        // The theme's small font. Without Plasma its size is not settled (the label and the theme
        // report different sizes), but its family differs from the default font's.
        const QFont small = eval(help, QStringLiteral("Kirigami.Theme.smallFont")).value<QFont>();
        const QFont fallback = eval(help, QStringLiteral("Kirigami.Theme.defaultFont")).value<QFont>();
        CHECK(14968, small.family() != fallback.family(), "(a) the small font cannot be told from the default font");
        CHECK_EQ(14969, help->property("font").value<QFont>().family(), small.family(),
                 qPrintable(QStringLiteral("(a) %1 is not in the small font").arg(QLatin1String(h.help))));
        if (QLatin1String(h.help) == QLatin1String("retentionSemanticsInfo")) {
            QQuickItem* example = lookup(w, "retentionShowExampleButton");
            CHECK(14975, example != nullptr && example->isVisible() && inherits_name(example, "Button"),
                  "(a) the examples have no button of their own");
        }
    }

    // (e) Paused, the backup detail offers «Resume» once: in its actions, not in the banner.
    QMetaObject::invokeMethod(backend, "pauseBackup", Q_ARG(QString, backup), Q_ARG(QString, QStringLiteral("1h")));
    CHECK(14976, open_page(w, "openBackupDetailById", backup, "backupDetailPage"), "the backup detail did not open");
    QQuickItem* banner = lookup(w, "backupDetailPausedBanner");
    CHECK(14977, wait_until([&] { return banner != nullptr && banner->isVisible(); }, 10000), "the paused banner is not shown");
    CHECK_EQ(14978, eval(banner, QStringLiteral("actions.length")).toString(), QStringLiteral("0"), "(e) the paused banner carries actions");
    const QString resume = eval(w, QStringLiteral("Texts.label('resume')")).toString();
    CHECK_EQ(14979, text_of_named(w, "backupDetailPauseAction"), resume, "(e) the page action is not «Resume»");

    // (f) Paused, «Resume Schedules» and «Back Up All Now» show different icons.
    QMetaObject::invokeMethod(backend, "pauseGlobal", Q_ARG(QString, QStringLiteral("1h")));
    a11y::switch_tab(w, 0);
    CHECK(14980, wait_until([&] { return backend->property("global_paused").toBool(); }, 10000), "the schedules did not pause");
    settle(w);
    QObject* resume_all = lookup<QObject>(w, "pauseSchedulesAction");
    QObject* back_up_all = lookup<QObject>(w, "backUpAllAction");
    CHECK2(14981, resume_all != nullptr, back_up_all != nullptr, "the overview's actions are missing");
    const QString resume_icon = eval(resume_all, QStringLiteral("icon.name")).toString();
    CHECK(14982, resume_icon != eval(back_up_all, QStringLiteral("icon.name")).toString(),
          qPrintable(QStringLiteral("(f) both actions show «%1»").arg(resume_icon)));

    // (d) A running restore shows a progress bar in its banner.
    QObject* restore = lookup<QObject>(w, "restorePreviewModel");
    CHECK(14983, restore != nullptr, "restorePreviewModel missing");
    restore->setProperty("run_text", m3::loc(lang, "Restoring…", "Wird wiederhergestellt…"));
    restore->setProperty("run_percent", -1.0);
    restore->setProperty("run_state", QStringLiteral("running"));
    QQuickItem* progress = nullptr;
    const bool shown = wait_until([&] {
        settle(w);
        progress = lookup(w, "restoreRunProgress");
        return progress != nullptr && progress->isVisible();
    }, 3000);
    CHECK(14984, shown && inherits_name(progress, "ProgressBar"),
          "(d) the banner of the running restore shows no progress bar");
    CHECK(14985, progress->property("indeterminate").toBool(), "(d) the bar shows a share while nothing is counted");
    restore->setProperty("run_percent", 40.0);
    settle(w);
    CHECK(14986, !progress->property("indeterminate").toBool(), "(d) the bar shows no share");
    CHECK_EQ(14987, QString::number(progress->property("value").toReal()), QStringLiteral("40"), "(d) the share of the bar");
    QQuickItem* run_banner = lookup(w, "restoreRunBanner");
    // The banner fades in, grows to make room for the bar, then fades its content in.
    auto* banner_content = run_banner->property("contentItem").value<QQuickItem*>();
    const bool inside_banner = wait_until([&] {
        settle(w);
        return banner_content != nullptr && banner_content->opacity() >= 1.0
            && scene_rect(run_banner).contains(scene_rect(progress));
    }, 3000);
    CHECK2(14988, inside_banner, eval(progress, QStringLiteral("background.height")).toReal() > 0,
           "(d) the bar lies outside the banner or has no height");
    if (const int rc = shot(w, out_path, 14989)) {
        return rc;
    }
    restore->setProperty("run_state", QString());
    settle(w);

    // (b) Without a drive, «Check Again» is the action of the message, with no button beside it.
    QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QVariant()));
    QObject* wizard = nullptr;
    CHECK(14990, wait_until([&] {
        finish_incubation(w);
        wizard = lookup<QObject>(w, "addDestinationWizard");
        return wizard != nullptr && !pages_moving(w);
    }, 5000), "«Add Destination» did not open");
    auto* draft = wizard->property("draft").value<QObject*>();
    CHECK(14991, draft != nullptr, "the wizard's draft missing");
    draft->setProperty("typeCard", QStringLiteral("drive"));
    wizard->setProperty("step", 2);
    QQuickItem* none = nullptr;
    CHECK(14992, wait_until([&] {
        finish_incubation(w);
        none = lookup(w, "wizDestNoDriveMessage");
        return none != nullptr && none->isVisible();
    }, 10000), "the message without a drive is not shown");
    CHECK_EQ(14993, eval(none, QStringLiteral("actions.length")).toString(), QStringLiteral("1"), "(b) the message's actions");
    CHECK_EQ(14994, eval(none, QStringLiteral("actions[0].text")).toString(), eval(w, QStringLiteral("Texts.label('check_again')")).toString(),
             "(b) the message's action");
    QQuickItem* separate = lookup(w, "wizDestDrivesCheckAgainButton");
    CHECK(14995, separate != nullptr && !separate->isVisible(), "(b) «Check Again» stands beside the message as well");
    QMetaObject::invokeMethod(w, "closeWizardLayer");
    settle(w);
    return 0;
}

// The gap between the title of the open dialog `dialog_title` and its content `content`.
qreal title_gap(QQuickWindow* w, const QString& dialog_title, QQuickItem* content) {
    const auto item_list = descendants(w->contentItem());
    for (QQuickItem* item : item_list) {
        if (item->isVisible() && inherits_name(item, "Heading") && item->property("text").toString() == dialog_title) {
            return scene_rect(content).top() - scene_rect(item).bottom();
        }
    }
    return -1;
}

// AC-M6-40-10 (a): a gap between title and text in «Add to Exclude Rules?» and «Trust This
// Server?»; (d) the action of the run detail's banner opens the exclude rules.
int run_dialog_checks(QQuickWindow* w, const QString& lang) {
    const QString run_id = qEnvironmentVariable("KESTIC_SMOKE_RUN_ID");
    CHECK(15000, !run_id.isEmpty(), "KESTIC_SMOKE_RUN_ID not set");
    CHECK(15001, open_page(w, "openRunDetailById", run_id, "runDetailPage"), "the run detail did not open");
    QObject* backend = child_object(w, "appBackend");
    CHECK(15002, wait_until([&] {
        finish_incubation(w);
        return backend->property("selected_run_id").toString() == run_id
            && backend->property("selected_run_error_action").toString() == QLatin1String("add_to_excludes");
    }, 10000), "the run detail did not load the warning");
    settle(w);
    const QString open_rules = lang == QLatin1String("de") ? QStringLiteral("Ausschluss-Regeln öffnen…") : QStringLiteral("Open Exclude Rules…");
    CHECK_EQ(15003, text_of_named(w, "runFixAction"), open_rules, "(d) the banner's action");
    const QString add = eval(w, QStringLiteral("appBackend.recoveryActionLabel('add_to_excludes')")).toString();
    int adds = 0;
    const auto item_list = descendants(lookup(w, "runDetailPage"));
    for (QQuickItem* item : item_list) {
        adds += item->isVisible() && inherits_name(item, "AbstractButton") && item->property("text").toString() == add ? 1 : 0;
    }
    CHECK_EQ(15004, QString::number(adds), QStringLiteral("1"), "(d) «Add to Exclude Rules…» on the run detail");

    const qreal gap = large_spacing(w);
    QQuickItem* list_row = lookup(w, "addUnreadableExcludeButton");
    CHECK(15005, list_row != nullptr && click_ui_item(w, list_row, "Add to Exclude Rules…"), "click on the row's button failed");
    QObject* dialog = lookup<QObject>(w, "addExcludePromptDialog");
    CHECK(15006, wait_until([&] { return is_open(dialog) && dialog->property("opacity").toDouble() >= 0.99; }, 10000),
          "«Add to Exclude Rules?» did not open");
    settle(w);
    const qreal exclude_gap = title_gap(w, dialog->property("title").toString(), lookup(w, "addExcludeDialogText"));
    CHECK(15007, exclude_gap >= gap, qPrintable(QStringLiteral("(a) «Add to Exclude Rules?»: %1 px between title and text").arg(exclude_gap)));
    QMetaObject::invokeMethod(dialog, "close");
    wait_until([&] { return is_closed(dialog); }, 3000);
    return 0;
}

// Closes the open assistant; closing takes one call per layer of the assistant.
bool close_wizard(QQuickWindow* w) {
    const bool closed = wait_until([&] {
        QMetaObject::invokeMethod(w, "closeWizardLayer");
        return !w->property("inWizardLayer").toBool();
    }, 5000);
    settle(w);
    return closed;
}

// Opens «Add Destination» anew and goes on to the form of a folder; `name`, `error` and `next`
// are the name field, its error and «Next» of that form.
int open_folder_form(QQuickWindow* w, QQuickItem*& name, QQuickItem*& error, QQuickItem*& next) {
    QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QVariant()));
    QQuickItem* wizard = nullptr;
    QQuickItem* card = nullptr;
    CHECK(15021, wait_until([&] {
        finish_incubation(w);
        wizard = eval(w, QStringLiteral("wizardPageStack.currentItem")).value<QQuickItem*>();
        card = wizard != nullptr ? inside(wizard, "wizDestTypeCard_folder") : nullptr;
        return !pages_moving(w) && card != nullptr && card->isVisible();
    }, 5000), "the folder card is missing");
    CHECK(15022, click_ui_item(w, card, "folder card"), "click on the folder card failed");
    next = inside(wizard, "wizDestNextButton");
    CHECK(15023, wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» not enabled");
    CHECK(15024, click_ui_item(w, next, "Next"), "click on «Next» failed");
    CHECK(15025, wait_until([&] {
        finish_incubation(w);
        QQuickItem* top = eval(w, QStringLiteral("wizardPageStack.currentItem")).value<QQuickItem*>();
        name = top != nullptr ? inside(top, "wizDestNameField") : nullptr;
        error = top != nullptr ? inside(top, "wizDestNameError") : nullptr;
        return !pages_moving(w) && name != nullptr && name->isVisible() && error != nullptr;
    }, 3000), "the folder form did not open");
    name->setProperty("text", QString());
    settle(w);
    return 0;
}

// AC-M6-40-10 (a) in «Trust This Server?», (c) «Name is required.» only after an edit or a try to
// go on.
int name_and_host_key_checks(QQuickWindow* w) {
    QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QVariant()));
    QQuickItem* card = nullptr;
    CHECK(15010, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && (card = lookup(w, "wizDestTypeCard_folder")) != nullptr && card->isVisible();
    }, 5000), "the folder card is missing");
    CHECK(15011, click_ui_item(w, card, "folder card"), "click on the folder card failed");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(15012, wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» not enabled");
    CHECK(15013, click_ui_item(w, next, "Next"), "click on «Next» failed");
    QQuickItem* name = nullptr;
    CHECK(15014, wait_until([&] {
        finish_incubation(w);
        name = lookup(w, "wizDestNameField");
        return !pages_moving(w) && name != nullptr && name->isVisible();
    }, 3000), "the folder form did not open");
    name->setProperty("text", QString());
    settle(w);
    QQuickItem* error = lookup(w, "wizDestNameError");
    CHECK(15015, error != nullptr && !error->isVisible(), "(c) «Name is required.» before any edit");
    name->forceActiveFocus(Qt::TabFocusReason);
    send_key(w, Qt::Key_X, Qt::NoModifier, QStringLiteral("x"));
    settle(w);
    CHECK(15016, !error->isVisible(), "(c) «Name is required.» while a name is there");
    send_key(w, Qt::Key_Backspace, Qt::NoModifier, QString());
    settle(w);
    CHECK(15017, error->isVisible(), "(c) no «Name is required.» after the name was erased");

    QObject* dialog = lookup<QObject>(w, "wizDestHostKeyDialog");
    CHECK(15018, dialog != nullptr, "wizDestHostKeyDialog missing");
    QMetaObject::invokeMethod(dialog, "open");
    CHECK(15019, wait_until([&] { return is_open(dialog) && dialog->property("opacity").toDouble() >= 0.99; }, 5000),
          "«Trust This Server?» did not open");
    settle(w);
    const qreal host_gap = title_gap(w, dialog->property("title").toString(), lookup(w, "wizDestHostKeyContent"));
    CHECK(15020, host_gap >= large_spacing(w),
          qPrintable(QStringLiteral("(a) «Trust This Server?»: %1 px between title and content").arg(host_gap)));
    QMetaObject::invokeMethod(dialog, "close");
    wait_until([&] { return is_closed(dialog); }, 3000);
    CHECK(15028, close_wizard(w), "«Add Destination» did not close");

    // A try to go on with an empty name shows the error as well: Return in the field, or a click
    // on the locked «Next».
    for (const bool by_click : {false, true}) {
        CHECK_RC(open_folder_form(w, name, error, next));
        CHECK(15026, !error->isVisible(), "(c) «Name is required.» before the try");
        if (by_click) {
            CHECK(15029, !next->isEnabled(), "(c) «Next» is not locked with an empty name");
            QTest::mouseClick(w, Qt::LeftButton, Qt::NoModifier, scene_rect(next).center().toPoint());
        } else {
            name->forceActiveFocus(Qt::TabFocusReason);
            send_key(w, Qt::Key_Return, Qt::NoModifier, QStringLiteral("\r"));
        }
        settle(w);
        CHECK(15027, error->isVisible(),
              by_click ? "(c) no «Name is required.» after a click on the locked «Next»"
                       : "(c) no «Name is required.» after Return in the field");
        CHECK(15036, close_wizard(w), "«Add Destination» did not close");
    }
    return 0;
}

// AC-M6-40-10 (c) in «New Backup» without a destination yet: «Name is required.» shows only
// after a click on the locked «Next» of the destination's details.
int new_backup_name_checks(QQuickWindow* w) {
    eval(w, QStringLiteral("wizardPageStack.push(newBackupWizardComponent.createObject(wizardPageStack, "
                           "{ integratedDestFlow: true }))"));
    QQuickItem* wizard = nullptr;
    CHECK(15042, wait_until([&] {
        finish_incubation(w);
        wizard = eval(w, QStringLiteral("wizardPageStack.currentItem")).value<QQuickItem*>();
        return !pages_moving(w) && wizard != nullptr && wizard->objectName() == QLatin1String("newBackupWizard");
    }, 5000), "«New Backup» did not open");
    wizard->setProperty("stepIndex", 1);
    QQuickItem* card = nullptr;
    CHECK(15043, wait_until([&] {
        finish_incubation(w);
        card = inside(wizard, "wizBackupDestTypeCard_folder");
        return card != nullptr && card->isVisible();
    }, 3000), "the folder card of «New Backup» is missing");
    CHECK(15044, click_ui_item(w, card, "folder card"), "click on the folder card failed");
    wizard->setProperty("stepIndex", 2);
    QQuickItem* name = nullptr;
    QQuickItem* error = nullptr;
    CHECK(15045, wait_until([&] {
        finish_incubation(w);
        name = inside(wizard, "wizBackupDestNameField");
        error = inside(wizard, "wizBackupDestNameError");
        return name != nullptr && name->isVisible() && error != nullptr;
    }, 3000), "the destination's details of «New Backup» did not open");
    name->setProperty("text", QString());
    settle(w);
    QQuickItem* next = inside(wizard, "wizBackupNextButton");
    CHECK(15046, !error->isVisible(), "(c) «Name is required.» in «New Backup» before the try");
    CHECK(15047, next != nullptr && next->isVisible() && !next->isEnabled(),
          "(c) «Next» of «New Backup» is not locked with an empty name");
    QTest::mouseClick(w, Qt::LeftButton, Qt::NoModifier, scene_rect(next).center().toPoint());
    settle(w);
    CHECK(15048, error->isVisible(), "(c) no «Name is required.» after a click on the locked «Next» of «New Backup»");
    CHECK(15049, close_wizard(w), "«New Backup» did not close");
    return 0;
}

// AC-M6-40-10 (b): toasts stand above the bottom bars and do not overlap.
int toast_checks(QQuickWindow* w, const QString& lang) {
    a11y::switch_tab(w, 0);
    settle(w);
    QQuickItem* footer = nullptr;
    const auto o_list = objects_named(w, "pageActionsFooter");
    for (QObject* o : o_list) {
        auto* item = qobject_cast<QQuickItem*>(o);
        footer = item != nullptr && item->isVisible() ? item : footer;
    }
    CHECK(15030, footer != nullptr, "the overview shows no action bar at its bottom");
    QQuickItem* nav = lookup(w, "bottomNavBar");
    CHECK(15031, nav != nullptr && nav->isVisible(), "the tab bar at the bottom is not shown");
    QMetaObject::invokeMethod(w, "showToast", Q_ARG(QVariant, m3::loc(lang, "Schedule saved", "Zeitplan gespeichert")));
    QMetaObject::invokeMethod(w, "showToast", Q_ARG(QVariant, m3::loc(lang, "Backup «Photos» renamed", "Backup «Photos» umbenannt")));
    QQuickItem* a = nullptr;
    QQuickItem* b = nullptr;
    CHECK(15032, wait_until([&] {
        a = lookup(w, "toast_0");
        b = lookup(w, "toast_1");
        return a != nullptr && b != nullptr && a->isVisible() && b->isVisible() && a->height() > 0 && b->height() > 0;
    }, 3000), "the two toasts are not shown");
    settle(w);
    const QRectF ra = scene_rect(a);
    const QRectF rb = scene_rect(b);
    const qreal bar_top = scene_rect(footer).top();
    const qreal nav_top = scene_rect(nav).top();
    for (const QRectF& r : { ra, rb }) {
        CHECK(15033, r.bottom() <= bar_top, qPrintable(QStringLiteral("(b) a toast reaches %1 below the action bar at %2").arg(r.bottom()).arg(bar_top)));
        CHECK(15034, r.bottom() <= nav_top, qPrintable(QStringLiteral("(b) a toast reaches %1 below the tab bar at %2").arg(r.bottom()).arg(nav_top)));
    }
    CHECK(15035, !ra.intersects(rb), "(b) the toasts overlap");
    return 0;
}

// AC-M6-40-10 (a) to (d).
int findings_checks(QQuickWindow* w, const QString& lang, const QString& out_path) {
    if (w->width() < 600) {
        CHECK_RC(toast_checks(w, lang));
        return shot(w, out_path, 15039);
    }
    CHECK_RC(run_dialog_checks(w, lang));
    CHECK_RC(name_and_host_key_checks(w));
    CHECK_RC(new_backup_name_checks(w));
    QQuickItem* banner = lookup(w, "runDetailErrorMessage");
    auto* content = banner != nullptr ? banner->property("contentItem").value<QQuickItem*>() : nullptr;
    CHECK(15041, wait_until([&] { return content != nullptr && content->opacity() >= 1.0; }, 5000),
          "the run detail's banner did not finish fading in");
    settle(w);
    return shot(w, out_path, 15040);
}

// Whether a visible text item in the window, the tooltip in the overlay included, reads `text`.
bool shows_text(QQuickWindow* w, const QString& text) {
    const auto item_list = descendants(w->contentItem());
    for (QQuickItem* item : item_list) {
        if (item->isVisible() && item->property("text").toString() == text) {
            return true;
        }
    }
    return false;
}

// The card's next-backup line and the tooltips with the exact time. Writes the
// card's texts to `KESTIC_SMOKE_TEXT_DUMP` (one per line: next backup, its tooltip, status, its
// tooltip), so the test compares them with the tray of the same daemon.
int times_card_checks(QQuickWindow* w, const QString&, const QString& out_path) {
    CHECK(15200, wait_until([&] {
        finish_incubation(w);
        QQuickItem* label = lookup(w, "cardNextScheduledLabel");
        return label != nullptr && label->isVisible() && !pages_moving(w);
    }, 15000), "the card shows no next backup");
    QQuickItem* next = lookup(w, "cardNextScheduledLabel");
    QQuickItem* status = lookup(w, "cardStatusLabel");
    CHECK(15201, status != nullptr && status->isVisible(), "the card shows no status line");
    QAbstractItemModel* model = model_named(w, "backupsModel");
    CHECK(15202, model != nullptr && model->rowCount() > 0, "no backup in the model");
    const QString next_tip = role_value(model, 0, "nextScheduledAtTooltip").toString();
    const QString status_tip = role_value(model, 0, "statusTooltip").toString();
    CHECK(15203, !next_tip.isEmpty(), "the next backup has no tooltip");
    CHECK(15204, !status_tip.isEmpty(), "the status line has no tooltip");

    const QFile::OpenMode mode = QIODevice::WriteOnly | QIODevice::Truncate | QIODevice::Text;
    QFile dump(qEnvironmentVariable("KESTIC_SMOKE_TEXT_DUMP"));
    CHECK(15205, dump.open(mode), "cannot write the text dump");
    const QStringList lines {
        next->property("text").toString(), next_tip, status->property("text").toString(), status_tip,
    };
    dump.write((lines.join(QLatin1Char('\n')) + QLatin1Char('\n')).toUtf8());
    dump.close();

    // Hovering shows the exact time.
    const QPointF centre = next->mapToScene(QPointF(next->width() / 2, next->height() / 2));
    QTest::mouseMove(w, centre.toPoint(), 20);
    CHECK(15206, wait_until([&] { return shows_text(w, next_tip); }, 5000),
          qPrintable(QStringLiteral("hovering the next backup does not show «%1»").arg(next_tip)));
    QTest::mouseMove(w, QPoint(2, w->height() - 2), 20);
    CHECK(15207, wait_until([&] { return !shows_text(w, next_tip); }, 5000), "the tooltip stays after hovering");

    // Keyboard focus on the card opens one tooltip, the next backup's.
    QQuickItem* card = lookup(w, "overviewBackupCard");
    CHECK(15208, card != nullptr, "no backup card");
    card->forceActiveFocus(Qt::TabFocusReason);
    CHECK(15209, wait_until([&] { return shows_text(w, next_tip); }, 5000),
          "keyboard focus on the card does not show the next backup's tooltip");
    CHECK(15210, !shows_text(w, status_tip), "keyboard focus on the card also shows the status tooltip");
    return shot(w, out_path, 15211);
}

} // namespace

int present_scene_checks(QQuickWindow* w, const QString& scene, const QString& lang, const QString& out_path) {
    if (scene == QLatin1String("m6-forms-rows")) {
        return rows_checks(w, lang, out_path);
    }
    if (scene == QLatin1String("m6-forms-headings")) {
        return headings_checks(w, lang, out_path);
    }
    if (scene == QLatin1String("m6-forms-messages")) {
        return messages_checks(w, lang, out_path);
    }
    if (scene == QLatin1String("m6-forms-findings")) {
        return findings_checks(w, lang, out_path);
    }
    if (scene == QLatin1String("m6-forms-times-card")) {
        return times_card_checks(w, lang, out_path);
    }
    return -1;
}

} // namespace kestic::smoke
