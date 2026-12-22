// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_m3_util.h"

namespace kestic::smoke {

namespace {

using namespace m3;

// AC-M3-08-3: three backups (ok / waiting / overdue) with status, reason and next slot.
// The screenshot is taken while schedules are NOT paused.
int scenario_status_rows(const Ctx& c) {
    QQuickWindow* w = c.window;
    QQuickItem* ov = lookup(w, "overviewContent");
    CHECK2(3001, ov, ov->isVisible(), "overviewContent must be visible");
    QAbstractItemModel* bm = model_named(w, "backupsModel");
    CHECK2(3002, bm, bm->rowCount() == 3, "backupsModel must hold exactly 3 backups");
    CHECK(3003, !c.backend->property("global_paused").toBool(), "schedules must not be paused");
    QQuickItem* banner = lookup(w, "globalPauseBanner");
    CHECK2(3004, banner, !banner->isVisible(), "globalPauseBanner must be hidden while not paused");

    const int ok = row_by_name(bm, QStringLiteral("Docs OK"));
    const int pending = row_by_name(bm, QStringLiteral("Docs Pending"));
    const int overdue = row_by_name(bm, QStringLiteral("Docs Overdue"));
    CHECK3(3005, ok >= 0, pending >= 0, overdue >= 0, "rows Docs OK / Docs Pending / Docs Overdue missing");

    const QString next_prefix = loc(c.lang, "Next backup: ", "Nächstes Backup: ");

    // (a) status of every row
    const QString ok_status = role_value(bm, ok, "statusText").toString();
    const QString pending_status = role_value(bm, pending, "statusText").toString();
    const QString overdue_status = role_value(bm, overdue, "statusText").toString();
    CHECK_STARTS(3010, ok_status, loc(c.lang, "Backed up · ", "Gesichert · "), "ok row status");
    CHECK_EQ(3011, pending_status, loc(c.lang, "Waiting: AC power", "Wartet: Netzstrom"), "pending row status");
    CHECK_STARTS(3012, overdue_status, loc(c.lang, "Overdue (", "Überfällig ("), "overdue row status");
    // AC-M6-42-2 (b): the overdue card names that the backup never succeeded.
    CHECK(
        3023,
        overdue_status.endsWith(loc(c.lang, " · Never backed up successfully", " · Noch nie erfolgreich gesichert")),
        "overdue row status must name the last success"
    );

    // (b) reason: waiting row names its reason, ok row has none, overdue row names missed slots
    CHECK_EQ(
        3013,
        role_value(bm, pending, "pendingPrimaryReason").toString(),
        loc(c.lang, "Waiting: AC power", "Wartet: Netzstrom"),
        "pending row reason"
    );
    CHECK(3014, role_value(bm, ok, "pendingPrimaryReason").toString().isEmpty(), "ok row must have no waiting reason");
    CHECK(3015, role_value(bm, overdue, "isOverdue").toBool(), "overdue row must be flagged overdue");
    CHECK(3016, !role_value(bm, ok, "isOverdue").toBool(), "ok row must not be overdue");

    // (c) next slot of every row
    CHECK_STARTS(3017, role_value(bm, ok, "nextScheduledAtText").toString(), next_prefix, "ok row next slot");
    CHECK_STARTS(3018, role_value(bm, pending, "nextScheduledAtText").toString(), next_prefix, "pending row next slot");
    CHECK_STARTS(3019, role_value(bm, overdue, "nextScheduledAtText").toString(), next_prefix, "overdue row next slot");

    // All three are really rendered on the cards.
    QQuickItem* content = w->contentItem();
    CHECK(3020, has_visible_text(content, ok_status), "ok status not rendered on its card");
    CHECK(3021, has_visible_text(content, pending_status), "pending status not rendered on its card");
    CHECK(3022, has_visible_text(content, overdue_status), "overdue status not rendered on its card");

    // «Back Up All Now»: hint BEFORE the click that not all backups can be backed up now.
    // The hint stands in the header bar by the button, or in the footer of a narrow window.
    const char* hint_name = w->property("narrowMode").toBool() ? "backUpAllHintLabelNarrow" : "backUpAllHintLabel";
    QQuickItem* hint = lookup(w, hint_name);
    CHECK2(3030, hint, hint->isVisible(), "the hint by «Back Up All Now» must be visible");
    CHECK_EQ(
        3031,
        hint->property("text").toString(),
        loc(c.lang, "Only 2 of 3 backups can start now.", "Nur 2 von 3 Backups können jetzt starten."),
        "back up all hint"
    );
    // Pause button while NOT paused offers pausing.
    QObject* pause_act = lookup<QObject>(w, "pauseSchedulesAction");
    CHECK(3032, pause_act != nullptr, "pauseSchedulesAction missing");
    CHECK_EQ(
        3033,
        pause_act->property("text").toString(),
        loc(c.lang, "Pause Schedules\u00a0▾", "Zeitpläne pausieren\u00a0▾"),
        "pause button text"
    );

    return shot(w, c.out_path, 3040);
}

// AC-M3-14-4 (global), AC-M3-08-6, pause line format and pause/resume button.
int scenario_pause(const Ctx& c) {
    QQuickWindow* w = c.window;
    QQuickItem* ov = lookup(w, "overviewContent");
    CHECK2(3101, ov, ov->isVisible(), "overviewContent must be visible");

    // AC-M3-14-4 (a)+(b global): four pause choices with their labels.
    struct Entry { const char* object; const char* en; const char* de; int c_null; int c_eq; };
    const Entry entries[] = {
        { "pauseGlobal1hItem", "1 Hour", "1 Stunde", 3110, 3111 },
        { "pauseGlobal3hItem", "3 Hours", "3 Stunden", 3112, 3113 },
        { "pauseGlobalTomorrowItem", "Until Tomorrow", "Bis morgen", 3114, 3115 },
        { "pauseGlobalIndefiniteItem", "Until I Resume", "Bis ich fortsetze", 3116, 3117 },
    };
    for (const Entry& e : entries) {
        QObject* item = lookup<QObject>(w, e.object);
        CHECK(e.c_null, item != nullptr, "global pause menu item missing");
        CHECK_EQ(e.c_eq, item->property("text").toString(), loc(c.lang, e.en, e.de), e.object);
    }

    QObject* pause_1h = lookup<QObject>(w, "pauseGlobal1hItem");
    QMetaObject::invokeMethod(pause_1h, "triggered");
    CHECK(3120, wait_until([&] { return c.backend->property("global_paused").toBool(); }, 3000), "pauseGlobal1hItem did not pause");
    QQuickItem* banner = lookup(w, "globalPauseBanner");
    CHECK2(3121, banner, wait_until([&] { return banner->isVisible(); }, 1000), "globalPauseBanner must be visible while paused");
    const QString line = c.backend->property("global_paused_line").toString();
    CHECK_STARTS(3122, line, loc(c.lang, "Paused since ", "Pausiert seit "), "pause line language");
    CHECK_EQ(3123, banner->property("plainText").toString(), line, "banner text equals pause line");
    CHECK(3124, line.contains(QLatin1String("(")), "pause line must name the end of the pause");

    // Headline must be in the GUI language (daemon text is never passed through).
    const QString headline = c.backend->property("overall_headline").toString();
    CHECK_EQ(
        3125,
        headline,
        loc(c.lang, "1 backup failed", "1 Backup fehlgeschlagen"),
        "overview headline language"
    );

    // Pause button turns into «Resume Schedules».
    QObject* pause_act = lookup<QObject>(w, "pauseSchedulesAction");
    CHECK(3126, pause_act != nullptr, "pauseSchedulesAction missing");
    CHECK_EQ(
        3127,
        pause_act->property("text").toString(),
        loc(c.lang, "Resume Schedules", "Zeitpläne fortsetzen"),
        "pause button text while paused"
    );
    CHECK_RC(shot(w, c.out_path, 3128));

    // Resume through the same button.
    QMetaObject::invokeMethod(pause_act, "trigger");
    CHECK(3130, wait_until([&] { return !c.backend->property("global_paused").toBool(); }, 3000), "pause button did not resume");
    CHECK(3131, wait_until([&] { return !banner->isVisible(); }, 1000), "globalPauseBanner must disappear after resume");
    CHECK_EQ(
        3132,
        pause_act->property("text").toString(),
        loc(c.lang, "Pause Schedules\u00a0▾", "Zeitpläne pausieren\u00a0▾"),
        "pause button text after resume"
    );

    return 0;
}

// AC-M3-08-6 (b): «Back Up All Now» names both skipped backups with their reason.
int scenario_start_all(const Ctx& c) {
    QQuickWindow* w = c.window;
    QObject* back_up_all = lookup<QObject>(w, "backUpAllAction");
    CHECK(3140, back_up_all != nullptr, "backUpAllAction missing");
    QMetaObject::invokeMethod(back_up_all, "trigger");
    CHECK(3141, wait_until([&] { return !c.backend->property("start_all_skipped_message").toString().isEmpty(); }, 5000), "no start-all message");
    QQuickItem* skipped = lookup(w, "startAllSkippedBanner");
    CHECK2(3142, skipped, wait_until([&] { return skipped->isVisible(); }, 1000), "startAllSkippedBanner must be visible");
    const QString msg = skipped->property("plainText").toString();
    CHECK_STARTS(3143, msg, loc(c.lang, "2 backups skipped: ", "2 Backups übersprungen: "), "message must count 2 skipped backups");
    CHECK(3144, msg.contains(QStringLiteral("Offline Media (") + loc(c.lang, "Source unavailable", "Quelle nicht verfügbar") + QStringLiteral("; ")),
        "message must name Offline Media with reason");
    CHECK(3145, msg.contains(QStringLiteral("Locked Docs (") + loc(c.lang, "Permanent error, needs fixing", "Dauerhafter Fehler, muss behoben werden") + QStringLiteral("; ")),
        "message must name Locked Docs with reason");
    return shot(w, c.out_path, 3146);
}

// AC-M3-08-5 (overview + detail) and manual override of unmet run conditions.
int scenario_exit12_and_override(const Ctx& c) {
    QQuickWindow* w = c.window;
    const QString bid_err = backup_id_at(w, 0);
    const QString bid_cond = backup_id_at(w, 1);
    CHECK2(3201, !bid_err.isEmpty(), !bid_cond.isEmpty(), "expected 2 backups");

    // Overview: (a) «Update Saved Password…» replaces «Back Up Now» on the Exit-12 card.
    CHECK(3202, count_visible(w, "overviewUpdatePasswordButton") == 1, "exactly one card must show «Update Saved Password…»");
    CHECK(3203, count_visible(w, "overviewBackUpNowButton") == 1, "exactly one card must keep «Back Up Now»");
    const auto buttons = objects_named(w, "overviewUpdatePasswordButton");
    for (QObject* o : buttons) {
        auto* it = qobject_cast<QQuickItem*>(o);
        if (it && it->isVisible()) {
            CHECK_EQ(
                3204,
                it->property("text").toString(),
                loc(c.lang, "Update Saved Password…", "Gespeichertes Passwort aktualisieren…"),
                "overview update password button text"
            );
        }
    }
    // Overview: (b) «Back Up Now Anyway» in the ⋮ menu of the Exit-12 card only.
    int anyway = 0;
    int plain = 0;
    const QString anyway_text = loc(c.lang, "Back Up Now Anyway", "Trotzdem jetzt sichern");
    const QString plain_text = loc(c.lang, "Back Up Now", "Jetzt sichern");
    const auto menu_items = objects_named(w, "overviewCardBackUpMenuItem");
    for (QObject* mi : menu_items) {
        const QString t = mi->property("text").toString();
        anyway += (t == anyway_text) ? 1 : 0;
        plain += (t == plain_text) ? 1 : 0;
    }
    CHECK(3205, anyway == 1, "exactly one ⋮ menu must offer «Back Up Now Anyway»");
    CHECK(3206, plain == 1, "the other ⋮ menu must offer plain «Back Up Now»");

    // Detail: (a)+(b)
    CHECK(3209, open_backup_detail(w, bid_err), "backupDetailPage of the failed backup did not open");
    QQuickItem* detail_run = action_button(w, QStringLiteral("detailBackupNowAction"));
    QObject* anyway_act = lookup<QObject>(w, "backupDetailBackUpAnywayAction");
    CHECK2(3210, detail_run, anyway_act, "BackupDetailPage Exit 12 controls missing");
    CHECK(3211, !has_visible_text(w->contentItem(), plain_text), "detail: «Back Up Now» must be replaced");
    CHECK_EQ(3212, detail_run->property("text").toString().remove(QLatin1Char('&')),
        loc(c.lang, "Update Saved Password…", "Gespeichertes Passwort aktualisieren…"),
        "detail: «Update Saved Password…» must be shown");
    CHECK(3213, anyway_act->property("visible").toBool(), "detail: «Back Up Now Anyway» must be in the ⋮ menu");
    CHECK_EQ(3214, anyway_act->property("text").toString(), anyway_text, "detail anyway action text");

    // Unmet run conditions -> confirmation dialog (AC-M3-02-5, AC-M3-03-7).
    CHECK(3219, open_backup_detail(w, bid_cond), "backupDetailPage of the conditional backup did not open");
    QAbstractItemModel* bm = model_named(w, "backupsModel");
    const QString code_text = role_value(bm, 1, "pendingPrimaryCode").toString();
    CHECK_EQ(3220, code_text, QStringLiteral("on_battery"), "pending code of battery backup");
    CHECK(3221, !role_value(bm, 1, "pendingReasonsText").toString().isEmpty(), "pending reasons tooltip must not be empty");
    QQuickItem* run_btn = action_button(w, QStringLiteral("detailBackupNowAction"));
    CHECK3(3222, run_btn, run_btn->isVisible(), run_btn->isEnabled(), "Back Up Now must be enabled to allow override");
    CHECK(3223, click_ui_item(w, run_btn, "Back Up Now (on battery)"), "failed to click Back Up Now");
    QObject* override_dlg = lookup<QObject>(w, "conditionOverrideDialog");
    CHECK(3224, wait_until([&] { return is_open(override_dlg); }, 3000), "conditionOverrideDialog did not open");
    QObject* override_act = lookup<QObject>(w, "confirmConditionOverrideAction");
    CHECK(3225, override_act != nullptr, "confirmConditionOverrideAction missing");
    CHECK_RC(shot(w, c.out_path, 3226));
    QMetaObject::invokeMethod(override_act, "trigger");
    CHECK(3227, wait_until([&] { return is_closed(override_dlg); }, 3000), "dialog did not close after Run Anyway");
    return 0;
}

// A running backup «Docs» on the overview: while restic still finds files the card shows a bar
// without end point and the amount looked through; afterwards percentage and time left.
int scenario_backup_progress(const Ctx& c, bool scanning) {
    QQuickWindow* w = c.window;
    QAbstractItemModel* bm = model_named(w, "backupsModel");
    CHECK(3860, bm != nullptr, "backupsModel missing");
    CHECK(3878, bm->rowCount() == 1, "backupsModel must hold exactly 1 backup");
    CHECK(3861, role_value(bm, 0, "isRunning").toBool(), "backup must be running");

    const QString status = role_value(bm, 0, "statusText").toString();
    const QString line = role_value(bm, 0, "activeProgressText").toString();
    const QString headline = c.backend->property("overall_headline").toString();
    // Sizes QML gets as numbers go through the same formatting as the models' texts.
    QString qml_size;
    QMetaObject::invokeMethod(c.backend, "formatBytes", Q_RETURN_ARG(QString, qml_size), Q_ARG(double, 1500000000.0));
    CHECK_EQ(3890, qml_size, loc_variant(c.lang, "1.5 GB", "1,5 GB", "1.5 GB"), "formatBytes uses the locale's decimal separator");
    QQuickItem* bar = lookup(w, "backupCardProgressBar");
    CHECK(3862, bar != nullptr, "card progress bar missing");
    CHECK(3879, bar->isVisible(), "card progress bar must be visible");
    // The bar is drawn: its background has a height (a 0 px background draws neither groove nor fill).
    auto* bar_background = bar->property("background").value<QQuickItem*>();
    CHECK2(3880, bar_background != nullptr, bar_background->height() > 0.0, "card progress bar has no visible height");

    if (scanning) {
        // (a) status line, (b) amount looked through, (c) headline, (d) bar without end point
        CHECK_EQ(3863, status, loc(c.lang, "Backing up · looking through files", "Sichert · Dateien werden durchgesehen"), "status while scanning");
        CHECK_STARTS(3864, line, loc_variant(c.lang, "4.9 GB · ", "4,9 GB · ", "4.9 GB · "), "amount looked through");
        CHECK(3865, line.endsWith(loc(c.lang, " files so far", " Dateien bisher")), "number of files looked through");
        CHECK(3866, !line.contains(QLatin1Char('%')), "no percentage while scanning");
        CHECK_EQ(3867, headline, loc(c.lang, "Docs: backing up · looking through files", "Docs: sichert · Dateien werden durchgesehen"), "headline while scanning");
        CHECK(3868, bar->property("indeterminate").toBool(), "bar must have no end point while scanning");
        CHECK(3869, role_value(bm, 0, "activeScanning").toBool(), "activeScanning role");
    } else {
        // Standard German puts a no-break space before the percent sign; English and de_CH do not.
        CHECK_EQ(3870, status, loc_variant(c.lang, "Backing up · 25%", "Sichert · 25\u00a0%", "Sichert · 25%"), "status after the scan");
        CHECK_EQ(3871, line, loc_variant(c.lang, "25% · 1.0 MB of 4.2 MB · about 30 s left", "25\u00a0% · 1,0 MB von 4,2 MB · noch etwa 30 s", "25% · 1.0 MB von 4.2 MB · noch etwa 30 s"), "percentage, amount and time left");
        CHECK_EQ(3872, headline, loc_variant(c.lang, "Docs: backing up · 25%", "Docs: sichert · 25\u00a0%", "Docs: sichert · 25%"), "headline after the scan");
        CHECK(3873, !bar->property("indeterminate").toBool(), "bar must have an end point after the scan");
        CHECK(3874, !role_value(bm, 0, "activeScanning").toBool(), "activeScanning role");
    }
    // The card's content keeps the card's padding at the top and the same space below.
    QQuickItem* card = lookup(w, "overviewBackupCard");
    auto* card_content = card ? card->property("contentItem").value<QQuickItem*>() : nullptr;
    CHECK(3881, card_content != nullptr, "backup card content missing");
    const qreal card_top = card->mapToScene(QPointF(0, 0)).y();
    const qreal content_top = card_content->mapToScene(QPointF(0, 0)).y();
    const qreal space_above = content_top - card_top;
    const qreal space_below = card_top + card->height() - (content_top + card_content->height());
    CHECK(3883, space_above + 0.5 >= card->property("topPadding").toReal(), "card content touches the top border");
    CHECK(3882, qAbs(space_below - space_above) <= 1.0, "card has more space below its content than above");
    QQuickItem* content = w->contentItem();
    CHECK(3875, has_visible_text(content, status), "status not rendered on the card");
    CHECK(3876, has_visible_text(content, line), "progress line not rendered on the card");
    return shot(w, c.out_path, 3877);
}

int scenario_progress_scanning(const Ctx& c) { return scenario_backup_progress(c, true); }
int scenario_progress_percent(const Ctx& c) { return scenario_backup_progress(c, false); }

// AC-M9-155-3 (b, c, e): running backup with 3 live stderr errors on the Overview card and
// headline in EN and DE, wide and narrow.
int scenario_progress_errors(const Ctx& c) {
    QQuickWindow* w = c.window;
    QAbstractItemModel* bm = model_named(w, "backupsModel");
    CHECK(15501, bm != nullptr && bm->rowCount() == 1, "backupsModel must hold 1 backup");
    CHECK(15502, role_value(bm, 0, "isRunning").toBool(), "backup must be running");
    const QString status = role_value(bm, 0, "statusText").toString();
    const QString headline = c.backend->property("overall_headline").toString();
    CHECK_EQ(15503, status,
        loc_variant(c.lang, "Backing up · 25% · 3 errors", "Sichert · 25\u00a0% · 3 Fehler", "Sichert · 25% · 3 Fehler"),
        "AC-M9-155-3 (c) backup status includes live error count");
    CHECK_EQ(15504, headline,
        loc_variant(c.lang, "Docs: backing up · 25% · 3 errors", "Docs: sichert · 25\u00a0% · 3 Fehler", "Docs: sichert · 25% · 3 Fehler"),
        "AC-M9-155-3 (b) overall headline includes live error count");
    QQuickItem* content = w->contentItem();
    CHECK(15505, has_visible_text(content, status), "status with error count rendered on card");
    CHECK(15506, has_visible_text(content, headline), "headline with error count rendered");
    QQuickItem* card = lookup(w, "overviewBackupCard");
    QQuickItem* status_label = lookup(w, "cardStatusLabel");
    QQuickItem* headline_label = lookup(w, "overallHeadlineLabel");
    CHECK2(15507, card != nullptr, status_label != nullptr && headline_label != nullptr,
        "card, status label, and headline label exist");
    const QRectF card_rect = card->mapRectToScene(QRectF(0, 0, card->width(), card->height()));
    const QRectF lbl_rect = status_label->mapRectToScene(QRectF(0, 0, status_label->width(), status_label->height()));
    const qreal status_painted = status_label->property("paintedWidth").toReal();
    const qreal headline_painted = headline_label->property("paintedWidth").toReal();
    CHECK(15508, lbl_rect.right() <= card_rect.right() + 0.5 && lbl_rect.left() >= card_rect.left() - 0.5
        && status_painted <= status_label->width() + 0.5 && headline_painted <= headline_label->width() + 0.5,
        "AC-M9-155-3 (e) status and headline labels stay inside their bounds without overflow");
    return shot(w, c.out_path, 15509);
}

// #652: In a tall narrow window (both min-width and just below narrowMode threshold) without
// a vertical scrollbar and with >=2 backups, the overview stays 1-column and
// `cardActiveProgressLabel` wraps inside its card without overflowing; in a compact 2-column
// window (~680x900) with unequal card path lengths both cards keep uniform column widths >=
// minimumColumnWidth and the long progress text wraps across multiple lines inside the card.
int scenario_narrow_progress(const Ctx& c) {
    QQuickWindow* w = c.window;
    QQuickItem* page = lookup(w, "overviewPage");
    auto* flick = page ? qvariant_cast<QQuickItem*>(page->property("flickable")) : nullptr;
    CHECK(65210, flick != nullptr, "overviewPage flickable missing");
    QQuickItem* cards_layout = lookup(w, "overviewCardsLayout");
    CHECK(65211, cards_layout != nullptr, "overviewCardsLayout missing");

    QAbstractItemModel* bm = model_named(w, "backupsModel");
    CHECK2(65212, bm != nullptr, bm->rowCount() >= 2, "backupsModel must hold at least 2 backups");
    CHECK(65213, role_value(bm, 0, "isRunning").toBool(), "backup 0 must be running");
    CHECK(65214, !role_value(bm, 0, "activeProgressText").toString().isEmpty(), "activeProgressText must not be empty");

    const int narrow_w = qMax(450, w->minimumWidth());
    w->resize(narrow_w, 900);
    CHECK(65215, wait_until([&] {
        finish_incubation(w);
        return w->width() == narrow_w && w->height() == 900 && w->property("narrowMode").toBool();
    }, 3000), "window did not resize to tall narrow dimensions");
    w->grabWindow();
    finish_incubation(w);
    CHECK(65216, wait_settled(w, cards_layout).isEmpty(), "overviewCardsLayout did not settle in tall narrow view");

    CHECK(65217, flick->property("contentHeight").toDouble() <= flick->height() + 0.5,
        qPrintable(QStringLiteral("tall narrow overview must not need vertical scroll: content=%1, height=%2")
            .arg(flick->property("contentHeight").toDouble()).arg(flick->height())));

    QList<QQuickItem*> cards;
    const QList<QObject*> card_objects = objects_named(w, "overviewBackupCard");
    for (QObject* obj : card_objects) {
        if (auto* item = qobject_cast<QQuickItem*>(obj); item && item->isVisible() && item->width() > 0.0) {
            cards.append(item);
        }
    }
    CHECK(65218, cards.size() == 2, "expected exactly 2 visible overviewBackupCards");
    std::sort(cards.begin(), cards.end(), [](const QQuickItem* a, const QQuickItem* b) {
        return a->mapToScene(QPointF(0.0, 0.0)).y() < b->mapToScene(QPointF(0.0, 0.0)).y();
    });
    const QRectF c0_rect = cards.at(0)->mapRectToScene(QRectF(0.0, 0.0, cards.at(0)->width(), cards.at(0)->height()));
    const QRectF c1_rect = cards.at(1)->mapRectToScene(QRectF(0.0, 0.0, cards.at(1)->width(), cards.at(1)->height()));
    CHECK(65219, cards_layout->property("columns").toInt() == 1,
        qPrintable(QStringLiteral("(a) expected 1 column in tall narrow overview, got %1")
            .arg(cards_layout->property("columns").toInt())));
    CHECK(65220, qAbs(c0_rect.x() - c1_rect.x()) <= 1.5,
        qPrintable(QStringLiteral("(a) cards not aligned in 1 column: x0=%1 x1=%2").arg(c0_rect.x()).arg(c1_rect.x())));
    CHECK(65221, c1_rect.y() >= c0_rect.bottom() - 0.5,
        qPrintable(QStringLiteral("(a) second card not stacked below first: c0.bottom=%1 c1.y=%2")
            .arg(c0_rect.bottom()).arg(c1_rect.y())));

    QQuickItem* progress_label = lookup(w, "cardActiveProgressLabel");
    CHECK2(65222, progress_label != nullptr, progress_label->isVisible(), "cardActiveProgressLabel missing or not visible");
    CHECK(65223, progress_label->property("wrapMode").toInt() == 1, "cardActiveProgressLabel must set wrapMode: Text.WordWrap");
    CHECK(65224, progress_label->property("textFormat").toInt() == 0, "cardActiveProgressLabel must set textFormat: Text.PlainText");
    QQuickItem* owning_card = nullptr;
    for (QQuickItem* p = progress_label->parentItem(); p != nullptr; p = p->parentItem()) {
        if (p->objectName() == QLatin1String("overviewBackupCard")) {
            owning_card = p;
            break;
        }
    }
    CHECK(65225, owning_card != nullptr, "could not find owning overviewBackupCard for cardActiveProgressLabel");
    const QRectF label_rect = progress_label->mapRectToScene(QRectF(0.0, 0.0, progress_label->width(), progress_label->height()));
    const QRectF card_rect = owning_card->mapRectToScene(QRectF(0.0, 0.0, owning_card->width(), owning_card->height()));
    const qreal painted_w = progress_label->property("paintedWidth").toReal();
    CHECK(65226, painted_w > 0.0, "cardActiveProgressLabel paintedWidth must be positive");
    CHECK(65227, label_rect.right() <= card_rect.right() + 0.5,
        qPrintable(QStringLiteral("(b) narrow progress label rect overflows card: label_right=%1 card_right=%2")
            .arg(label_rect.right()).arg(card_rect.right())));
    CHECK(65228, label_rect.left() + painted_w <= card_rect.right() + 0.5,
        qPrintable(QStringLiteral("(b) narrow progress label paintedWidth overflows card: left+painted=%1 card_right=%2")
            .arg(label_rect.left() + painted_w).arg(card_rect.right())));

    CHECK_RC(shot(w, c.out_path, 65229));

    // Also verify tall narrow width just below the 35-gridUnit narrowMode threshold (~34.5 gridUnits).
    const int upper_narrow_w = qRound(w->minimumWidth() * (34.5 / 26.0));
    w->resize(upper_narrow_w, 900);
    CHECK(65230, wait_until([&] {
        finish_incubation(w);
        return w->width() == upper_narrow_w && w->height() == 900 && w->property("narrowMode").toBool();
    }, 3000), "window did not resize to upper narrow threshold");
    w->grabWindow();
    finish_incubation(w);
    CHECK(65231, wait_settled(w, cards_layout).isEmpty(), "overviewCardsLayout did not settle at upper narrow width");
    CHECK(65232, cards_layout->property("columns").toInt() == 1,
        qPrintable(QStringLiteral("(a) expected 1 column at upper narrow width (%1 px), got %2")
            .arg(upper_narrow_w).arg(cards_layout->property("columns").toInt())));

    w->resize(680, 900);
    CHECK(65233, wait_until([&] {
        finish_incubation(w);
        return w->width() == 680 && w->height() == 900 && cards_layout->property("columns").toInt() == 2;
    }, 3000), "window did not switch to 2 columns at 680x900");
    w->grabWindow();
    finish_incubation(w);
    CHECK(65234, wait_settled(w, cards_layout).isEmpty(), "overviewCardsLayout did not settle in compact 2-column view");
    const qreal min_col_w = cards_layout->property("minimumColumnWidth").toReal();
    const qreal c0_w_2col = cards.at(0)->width();
    const qreal c1_w_2col = cards.at(1)->width();
    CHECK(65235, c0_w_2col >= min_col_w - 1.0 && c1_w_2col >= min_col_w - 1.0,
        qPrintable(QStringLiteral("(c) 2-column cards shrank below minimumColumnWidth (%1): c0=%2 c1=%3")
            .arg(min_col_w).arg(c0_w_2col).arg(c1_w_2col)));
    CHECK(65236, qAbs(c0_w_2col - c1_w_2col) <= 2.0,
        qPrintable(QStringLiteral("(c) 2-column card widths unequal: c0=%1 c1=%2")
            .arg(c0_w_2col).arg(c1_w_2col)));
    const QRectF label_rect_2col = progress_label->mapRectToScene(QRectF(0.0, 0.0, progress_label->width(), progress_label->height()));
    const QRectF card_rect_2col = owning_card->mapRectToScene(QRectF(0.0, 0.0, owning_card->width(), owning_card->height()));
    const qreal painted_w_2col = progress_label->property("paintedWidth").toReal();
    const int line_count_2col = progress_label->property("lineCount").toInt();
    CHECK(65237, line_count_2col >= 2,
        qPrintable(QStringLiteral("(c) compact 2-column progress label must wrap (>=2 lines), got %1").arg(line_count_2col)));
    CHECK(65238, painted_w_2col <= progress_label->width() + 0.5,
        qPrintable(QStringLiteral("(c) compact 2-column paintedWidth (%1) exceeds label width (%2)")
            .arg(painted_w_2col).arg(progress_label->width())));
    CHECK(65239, label_rect_2col.left() + painted_w_2col <= card_rect_2col.right() + 0.5,
        qPrintable(QStringLiteral("(c) compact 2-column progress label overflows card: left+painted=%1 card_right=%2")
            .arg(label_rect_2col.left() + painted_w_2col).arg(card_rect_2col.right())));
    return 0;
}

} // namespace

int run_m3_editor_scenario(const m3::Ctx& ctx, const QString& scen, bool* handled);
int run_m3_pages_scenario(const m3::Ctx& ctx, const QString& scen, bool* handled);
int run_main_menu_scenario(const m3::Ctx& ctx, const QString& scen, bool* handled);

void run_m3_smoke_scenario(
    QQmlApplicationEngine& engine,
    QQuickWindow* window,
    QObject* backend,
    const std::shared_ptr<QStringList>& warnings,
    const QString& scen,
    const QString& out_path,
    const QString& lang
) {
    (void)engine;
    const Ctx ctx { window, backend, out_path, lang };
    static const NamedScenario<int (*)(const Ctx&)> kScenarios[] = {
        { "m3-overview-status-rows", scenario_status_rows },
        { "m3-overview-pause", scenario_pause },
        { "m3-overview-start-all", scenario_start_all },
        { "m3-overview-progress-scanning", scenario_progress_scanning },
        { "m3-overview-progress-percent", scenario_progress_percent },
        { "m3-overview-progress-errors", scenario_progress_errors },
        { "m3-overview-narrow-progress", scenario_narrow_progress },
        { "m3-exit12-and-condition-override", scenario_exit12_and_override },
    };
    int rc = 0;
    bool handled = true;
    if (auto* fn = find_scenario(kScenarios, scen)) {
        rc = fn(ctx);
    } else {
        rc = run_m3_pages_scenario(ctx, scen, &handled);
        if (!handled) {
            rc = run_m3_editor_scenario(ctx, scen, &handled);
        }
        if (!handled) {
            rc = run_main_menu_scenario(ctx, scen, &handled);
        }
        if (!handled) {
            rc = -1;
        }
    }
    exit_scenario("M3", scen, rc, 399, *warnings);
}

} // namespace kestic::smoke
