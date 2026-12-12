// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// M5 GUI smoke scenarios for destination types, drives, S3/SFTP/generic/rclone forms, and
// editing a destination to another repository.

#include "src/smoke/smoke_m5_util.h"

#include <QFont>
#include <QFontInfo>
#include <algorithm>

namespace kestic::smoke {

namespace {

using namespace m3;
using m5::scene_y;
using m5::set_text;

QByteArray card_name(const char* card) {
    return QByteArray("wizDestTypeCard_") + card;
}

QQuickItem* card_item(QQuickWindow* w, const char* card) {
    return item_named(w, card_name(card).constData());
}

// The text item below `root` (itself included) that shows `text`; nullptr if there is none.
QQuickItem* text_item_showing(QQuickItem* root, const QString& text) {
    if (root->inherits("QQuickText") && root->property("text").toString() == text) {
        return root;
    }
    const auto children = root->childItems();
    for (QQuickItem* child : children) {
        if (QQuickItem* found = text_item_showing(child, text)) {
            return found;
        }
    }
    return nullptr;
}

// The pixel size of the font of the text item below `root` that shows `text`; -1 if there is none.
int text_pixel_size(QQuickItem* root, const QString& text) {
    QQuickItem* item = text_item_showing(root, text);
    return item ? QFontInfo(item->property("font").value<QFont>()).pixelSize() : -1;
}

// Whether the title of the title-and-subtitle row `row` is drawn in a font at least as large as its
// subtitle.
bool title_not_smaller_than_subtitle(QQuickItem* row) {
    const int title = text_pixel_size(row, row->property("text").toString());
    const int subtitle = text_pixel_size(row, row->property("subtitle").toString());
    return title > 0 && subtitle > 0 && title >= subtitle;
}

// Scrolls the page `page_name` so that `item` is in view (the narrow window does not show all of
// it).
void scroll_into_view_in(QQuickWindow* w, const char* page_name, QQuickItem* item) {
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

// Scrolls the wizard page so that `item` is in view.
void scroll_into_view(QQuickWindow* w, QQuickItem* item) {
    scroll_into_view_in(w, "addDestinationWizard", item);
}

// Opens «Add Destination» on its first step, the destination type.
int open_destination_types(QQuickWindow* w) {
    QMetaObject::invokeMethod(w, "openAddDestinationWizard", Q_ARG(QVariant, QVariant()), Q_ARG(QVariant, QStringLiteral("init")));
    CHECK(5001, wait_until([&] { return lookup(w, "addDestinationWizard") != nullptr; }, 3000), "addDestinationWizard did not open");
    CHECK(5002, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && card_item(w, "drive") != nullptr;
    }, 3000), "destination type cards missing");
    return 0;
}

// Clicks the rclone entry and waits for its install panel.
int open_rclone_entry(QQuickWindow* w) {
    QQuickItem* rclone = card_item(w, "rclone");
    CHECK(5010, rclone != nullptr, "rclone card missing");
    scroll_into_view(w, rclone);
    CHECK(5011, click_ui_item(w, rclone, "rclone card"), "click on the rclone card failed");
    CHECK(5012, wait_until([&] {
        QQuickItem* again = lookup(w, "wizDestCheckAgainButton");
        return count_visible(w, "wizDestInstallPanel") == 1 && again && again->isVisible() && again->height() > 0.0;
    }, 2000), "install panel did not open");
    scroll_into_view(w, rclone);
    return 0;
}

// AC-M5-04-1 (GUI) and AC-M5-04-3: with `ssh` and without `rclone` in the daemon's PATH, the five
// ready cards stand under «Ready» before «Needs Installation» with rclone; the opened rclone entry
// shows the package and `sudo apt install rclone` but no «Open in Discover» (rclone has no
// AppStream component).
int scenario_destination_types(const Ctx& c) {
    QQuickWindow* w = c.window;
    CHECK_RC(open_destination_types(w));

    QQuickItem* ready_header = lookup(w, "wizDestReadySection");
    QQuickItem* needs_header = lookup(w, "wizDestNeedsInstallationSection");
    CHECK2(5020, ready_header != nullptr, ready_header->isVisible(), "«Ready» section missing");
    CHECK2(5021, needs_header != nullptr, needs_header->isVisible(), "«Needs Installation» section missing");
    CHECK_EQ(5022, ready_header->property("text").toString(), loc(c.lang, "Ready", "Bereit"), "ready section title");
    CHECK_EQ(5023, needs_header->property("text").toString(), loc(c.lang, "Needs Installation", "Braucht Installation"), "needs installation section title");

    QQuickItem* rclone = card_item(w, "rclone");
    CHECK2(5024, rclone != nullptr, rclone->isVisible(), "rclone card missing");
    // (b) rclone sits under «Needs Installation».
    CHECK(5025, scene_y(rclone) > scene_y(needs_header), "AC-M5-04-1 (b): rclone card is not under «Needs Installation»");
    CHECK(5026, !rclone->property("checkable").toBool(), "AC-M5-04-1 (b): rclone card is a ready card");
    struct ReadyCard { const char* name; int c_vis; int c_above; int c_chk; int c_before; };
    const ReadyCard ready_cards[] = {
        { "drive", 5030, 5031, 5032, 5033 },
        { "folder", 5034, 5035, 5036, 5037 },
        { "sftp", 5038, 5039, 5040, 5041 },
        { "rest", 5042, 5043, 5044, 5045 },
        { "cloud", 5046, 5047, 5048, 5049 },
    };
    for (const ReadyCard& rc : ready_cards) {
        QQuickItem* card = card_item(w, rc.name);
        CHECK2(rc.c_vis, card != nullptr, card->isVisible(), card_name(rc.name).constData());
        // (a) under «Ready».
        CHECK(rc.c_above, scene_y(card) > scene_y(ready_header), "AC-M5-04-1 (a): ready card above the «Ready» section");
        CHECK(rc.c_chk, card->property("checkable").toBool(), "AC-M5-04-1 (a): card is not a ready card");
        // (c) before every card that needs installation.
        CHECK(rc.c_before, scene_y(card) < scene_y(needs_header), "AC-M5-04-1 (c): ready card after «Needs Installation»");
    }
    CHECK_EQ(5060, card_item(w, "sftp")->property("text").toString(), loc(c.lang, "NAS / Server via SSH", "NAS / Server per SSH"), "sftp card title");
    CHECK_EQ(5061, rclone->property("text").toString(), loc(c.lang, "Cloud Services via rclone", "Cloud-Dienste über rclone"), "rclone card title");
    for (const char* each : {"drive", "folder", "sftp", "rest", "cloud", "rclone"}) {
        CHECK(5062, title_not_smaller_than_subtitle(card_item(w, each)), card_name(each).constData());
    }
    QQuickItem* chosen = card_item(w, "folder");
    CHECK(5063, chosen->property("checked").toBool(), "the folder card is not chosen");

    CHECK_RC(open_rclone_entry(w));
    QQuickItem* package = lookup(w, "wizDestInstallPackageLabel");
    QQuickItem* command = lookup(w, "wizDestInstallCommandField");
    // AC-M5-04-3 (a)
    CHECK2(5070, package != nullptr, package->isVisible(), "AC-M5-04-3 (a): package label missing");
    CHECK_EQ(5071, package->property("text").toString(), loc(c.lang, "Package: rclone", "Paket: rclone"), "AC-M5-04-3 (a): package");
    // AC-M5-04-3 (b)
    // The same lookup finds the button «Check Again» of the panel, so it would find a Discover one.
    CHECK(5073, visible_button(w->contentItem(), "Check Again|Erneut prüfen") != nullptr, "button lookup finds «Check Again»");
    CHECK(5072, visible_button(w->contentItem(), "Open in Discover|In Discover öffnen") == nullptr,
          "AC-M5-04-3 (b): rclone has no AppStream component, but «Open in Discover» is shown");
    // AC-M5-04-3 (c)
    CHECK2(5075, command != nullptr, command->isVisible(), "AC-M5-04-3 (c): install command missing");
    CHECK_EQ(5076, command->property("text").toString(), QStringLiteral("sudo apt install rclone"), "AC-M5-04-3 (c): command");
    QQuickItem* again = lookup(w, "wizDestCheckAgainButton");
    CHECK2(5077, again != nullptr, again->isVisible(), "«Check Again» missing");

    const QString unnamed = first_unnamed(w, {
        QStringLiteral("wizDestTypeCard_folder"),
        QStringLiteral("wizDestTypeCard_rclone"),
        QStringLiteral("wizDestInstallCommandField"),
        QStringLiteral("wizDestCopyInstallCommandButton"),
        QStringLiteral("wizDestCheckAgainButton"),
    });
    CHECK_EQ(5079, unnamed, QString(), "control without accessible name");
    CHECK_EQ(5080, accessible_name(lookup(w, "wizDestCopyInstallCommandButton")), loc(c.lang, "Copy", "Kopieren"), "accessible name of «Copy»");
    return shot(w, c.out_path, 5078);
}

// AC-M5-04-4 (GUI): rclone is put into the daemon's PATH while its entry is open; «Check Again»
// moves it under «Ready».
int scenario_check_again(const Ctx& c) {
    QQuickWindow* w = c.window;
    CHECK_RC(open_destination_types(w));
    QQuickItem* rclone_card = card_item(w, "rclone");
    CHECK2(5100, rclone_card != nullptr, !rclone_card->property("checkable").toBool(), "precondition: rclone needs installation");
    CHECK_RC(open_rclone_entry(w));

    const QString dir = qEnvironmentVariable("KESTIC_SMOKE_PROGRAM_DIR");
    CHECK(12060, !dir.isEmpty(), "KESTIC_SMOKE_PROGRAM_DIR not set");
    QFile rclone_file(dir + QStringLiteral("/rclone"));
    CHECK(12061, rclone_file.open(QIODevice::WriteOnly), "cannot write the fake rclone");
    rclone_file.write("#!/bin/sh\nexit 0\n");
    rclone_file.close();
    CHECK(12062, rclone_file.setPermissions(QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner), "cannot make the fake rclone executable");

    QQuickItem* again = lookup(w, "wizDestCheckAgainButton");
    CHECK(12063, again != nullptr, "«Check Again» missing");
    scroll_into_view(w, again);
    CHECK(12064, click_ui_item(w, again, "Check Again"), "click on «Check Again» failed");
    // (a) rclone is ready now: a ready card, below «Ready», and no section «Needs Installation».
    CHECK(12065, wait_until([&] {
        QQuickItem* card = card_item(w, "rclone");
        return card && card->property("checkable").toBool();
    }, 3000), "AC-M5-04-4 (a): rclone did not become ready");
    QQuickItem* needs_header = lookup(w, "wizDestNeedsInstallationSection");
    QQuickItem* ready_header = lookup(w, "wizDestReadySection");
    CHECK2(5111, needs_header != nullptr, ready_header != nullptr, "section headers missing");
    CHECK(12066, wait_until([&] { return !needs_header->isVisible(); }, 2000), "AC-M5-04-4 (a): «Needs Installation» still shown");
    CHECK(12067, scene_y(card_item(w, "rclone")) > scene_y(ready_header), "AC-M5-04-4 (a): rclone not under «Ready»");
    CHECK(12068, count_visible(w, "wizDestInstallPanel") == 0, "AC-M5-04-4 (a): install panel still open");

    return shot(w, c.out_path, 12069);
}

// Chooses the ready card `card` and moves on to the step «destination details».
int open_details_of(QQuickWindow* w, const char* card) {
    CHECK_RC(open_destination_types(w));
    QQuickItem* item = card_item(w, card);
    CHECK2(5200, item != nullptr, item->isVisible(), card_name(card).constData());
    scroll_into_view(w, item);
    CHECK(12070, click_ui_item(w, item, card), "click on the card failed");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(12071, wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» not enabled after choosing the card");
    CHECK(12072, click_ui_item(w, next, "Next"), "click on «Next» failed");
    CHECK(12073, wait_until([&] {
        finish_incubation(w);
        QQuickItem* name = lookup(w, "wizDestNameField");
        return !pages_moving(w) && name && name->isVisible();
    }, 2000), "step «destination details» did not open");
    return 0;
}

// AC-M5-05-1 (GUI): with the UDisks2 fake reporting the drive «USB-Disk» on
// /media/user/USB-Disk, the type «External Drive / USB» offers it with name and mount point;
// choosing it puts the mount point into the path.
int scenario_drive_list(const Ctx& c) {
    QQuickWindow* w = c.window;
    CHECK_RC(open_details_of(w, "drive"));
    CHECK(12074, wait_until([&] { return count_visible(w, "wizDestDrive_0") == 1; }, 3000), "AC-M5-05-1 (a): the drive is not offered");
    QQuickItem* drive = lookup(w, "wizDestDrive_0");
    CHECK_EQ(12075, drive->property("text").toString(), QStringLiteral("USB-Disk"), "AC-M5-05-1 (a): name");
    CHECK_EQ(12076, drive->property("subtitle").toString(), QStringLiteral("/media/user/USB-Disk"), "AC-M5-05-1 (a): mount point");
    CHECK(12077, count_visible(w, "wizDestDrive_1") == 0, "only the removable drive is offered");
    CHECK(12078, count_visible(w, "wizDestNoDriveMessage") == 0, "«no drive» message shown next to a drive");
    CHECK(12079, title_not_smaller_than_subtitle(drive), "drive name drawn smaller than its mount point");
    QQuickItem* drive_title = text_item_showing(drive, QStringLiteral("USB-Disk"));
    CHECK(12080, drive_title != nullptr && drive_title->property("textFormat").toInt() == Qt::PlainText,
          "a drive label could be read as markup");
    CHECK(12081, click_ui_item(w, drive, "drive"), "click on the drive failed");
    QQuickItem* location = lookup(w, "wizDestLocationField");
    CHECK(12082, wait_until([&] { return location && location->property("text").toString() == QLatin1String("/media/user/USB-Disk"); }, 2000),
          "choosing the drive did not set the path");
    CHECK(12083, drive->property("checked").toBool(), "chosen drive is not marked");
    const QString unnamed = first_unnamed(w, {
        QStringLiteral("wizDestDrive_0"),
        QStringLiteral("wizDestDrivesCheckAgainButton"),
    });
    CHECK_EQ(12084, unnamed, QString(), "control without accessible name");
    return shot(w, c.out_path, 12085);
}

// Whether `item` is `ancestor` or lies below it.
bool lies_in(QQuickItem* item, QQuickItem* ancestor) {
    for (QQuickItem* it = item; it; it = it->parentItem()) {
        if (it == ancestor) {
            return true;
        }
    }
    return false;
}

// The index of the row of `list` that holds the keyboard focus; -1 when the focus is elsewhere.
int focused_row_of(QQuickWindow* w, QQuickItem* list) {
    auto* content = list->property("contentItem").value<QQuickItem*>();
    for (QQuickItem* it = w->activeFocusItem(); it; it = it->parentItem()) {
        if (it->parentItem() == content) {
            return it->property("index").toInt();
        }
    }
    return -1;
}

// AC-M4-01-7 for the removable drives of «External Drive / USB» (two drives from the UDisks2
// fake): the list is one Tab stop. (a) Tab enters it on the first drive, (b) Down moves to the
// second, which Space chooses (a second Space keeps it chosen), Home and End move to the first
// and the last drive, (c) the next Tab leaves the list to «Check Again», Shift+Tab comes back to
// the second drive and the next Shift+Tab leaves the list to the control before it, and (d) no
// drive is a Tab stop of its own.
int scenario_drive_list_keys(const Ctx& c) {
    QQuickWindow* w = c.window;
    CHECK_RC(open_details_of(w, "drive"));
    CHECK(12086, wait_until([&] { return count_visible(w, "wizDestDrive_1") == 1; }, 3000), "the two drives are not offered");
    QQuickItem* list = lookup(w, "wizDestDriveList");
    CHECK(12087, list != nullptr && list->isVisible(), "the drives are no list");
    for (int i = 0; i < 40 && !lies_in(w->activeFocusItem(), list); ++i) {
        press_tab(w);
    }
    CHECK(12088, focused_row_of(w, list) == 0,
          qPrintable(QStringLiteral("(a) Tab enters the drives on the first one: ") + describe_focus_item(w->activeFocusItem())));
    CHECK(5233, press_until(w, Qt::Key_Down, [&] { return focused_row_of(w, list) == 1; }, 500),
          qPrintable(QStringLiteral("(b) Down moves to the second drive: ") + describe_focus_item(w->activeFocusItem())));
    send_key(w, Qt::Key_Space, Qt::NoModifier, QStringLiteral(" "));
    QQuickItem* location = lookup(w, "wizDestLocationField");
    QQuickItem* second = lookup(w, "wizDestDrive_1");
    CHECK(5234, wait_until([&] { return location && location->property("text").toString() == QLatin1String("/media/user/USB-Disk"); }, 2000),
          "(b) Space on the second drive does not choose it");
    send_key(w, Qt::Key_Space, Qt::NoModifier, QStringLiteral(" "));
    // quiet window: verify a second Space does not uncheck the chosen drive or clear the path
    wait_ms(80);
    CHECK_EQ(12089, location->property("text").toString(), QStringLiteral("/media/user/USB-Disk"), "(b) a second Space keeps the path");
    CHECK(12090, second->property("checked").toBool(), "(b) a second Space unchecks the chosen drive");
    CHECK(12091, press_until(w, Qt::Key_Home, [&] { return focused_row_of(w, list) == 0; }, 500),
          qPrintable(QStringLiteral("(b) Home moves to the first drive: ") + describe_focus_item(w->activeFocusItem())));
    CHECK(12092, press_until(w, Qt::Key_End, [&] { return focused_row_of(w, list) == 1; }, 500),
          qPrintable(QStringLiteral("(b) End moves to the last drive: ") + describe_focus_item(w->activeFocusItem())));
    press_tab(w);
    CHECK_EQ(5235, w->activeFocusItem() ? w->activeFocusItem()->objectName() : QString(),
             QStringLiteral("wizDestDrivesCheckAgainButton"), "(c) the next Tab leaves the drives to «Check Again»");
    QQuickItem* check_again = w->activeFocusItem();
    send_key(w, Qt::Key_Backtab, Qt::ShiftModifier);
    CHECK(5236, focused_row_of(w, list) == 1,
          qPrintable(QStringLiteral("(c) Shift+Tab comes back to the second drive: ") + describe_focus_item(w->activeFocusItem())));
    send_key(w, Qt::Key_Backtab, Qt::ShiftModifier);
    QQuickItem* before = w->activeFocusItem();
    CHECK(12093, before && !lies_in(before, list) && before != check_again,
          qPrintable(QStringLiteral("(c) the next Shift+Tab leaves the drives to the control before them: ") + describe_focus_item(before)));
    auto* content = list->property("contentItem").value<QQuickItem*>();
    QList<QQuickItem*> items;
    collect_visual_descendants(content, items);
    int rows = 0;
    for (QQuickItem* it : std::as_const(items)) {
        CHECK(5237, !(it->isVisible() && it->activeFocusOnTab()),
              qPrintable(QStringLiteral("(d) a drive is a Tab stop: ") + describe_focus_item(it)));
        rows += it->objectName().startsWith(QLatin1String("wizDestDrive_")) ? 1 : 0;
    }
    CHECK(5238, rows == 2, qPrintable(QStringLiteral("(d) drives checked: %1").arg(rows)));
    return shot(w, c.out_path, 5239);
}

// AC-M5-05-2 (GUI): a folder on a CIFS mount (mountinfo fake); after «Test Connection» Kestic
// (a) warns that restic advises against repositories on CIFS/SMB shares, «Next» stays disabled
// until the warning is confirmed, and (b) the destination can be saved after the confirmation.
int scenario_cifs_note(const Ctx& c) {
    QQuickWindow* w = c.window;
    const QString dir = qEnvironmentVariable("KESTIC_SMOKE_CIFS_DIR");
    CHECK(5300, !dir.isEmpty(), "KESTIC_SMOKE_CIFS_DIR not set");
    CHECK_RC(open_details_of(w, "folder"));
    lookup(w, "wizDestNameField")->setProperty("text", QStringLiteral("NAS share"));
    lookup(w, "wizDestLocationField")->setProperty("text", dir);
    QQuickItem* test = lookup(w, "wizDestTestButton");
    CHECK(5301, wait_until([&] { return test && test->isEnabled(); }, 2000), "«Test Connection» not enabled");
    CHECK(5302, click_ui_item(w, test, "Test Connection"), "click on «Test Connection» failed");
    QQuickItem* note = lookup(w, "wizDestNoteBanner");
    QQuickItem* confirm = lookup(w, "wizDestNoteConfirmCheck");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    // (a)
    CHECK(5303, wait_until([&] { return note && note->isVisible(); }, 5000), "AC-M5-05-2 (a): no warning after the connection test");
    CHECK_EQ(5304, note->property("text").toString(),
             loc(c.lang,
                 "This folder is on a CIFS/SMB network share. restic advises against repositories on such shares. Use ‘NAS / Server via SSH’ instead.",
                 "Dieser Ordner liegt auf einer CIFS/SMB-Netzwerkfreigabe. restic rät von Repositorys auf solchen Freigaben ab. Verwenden Sie stattdessen «NAS / Server per SSH»."),
             "AC-M5-05-2 (a): warning text");
    CHECK2(5305, confirm != nullptr, confirm->isVisible(), "AC-M5-05-2 (b): confirmation missing");
    CHECK(12094, !next->isEnabled(), "AC-M5-05-2: «Next» enabled before the confirmation");
    CHECK_EQ(12095, accessible_name(confirm), loc(c.lang, "Use this folder anyway", "Diesen Ordner trotzdem verwenden"), "confirmation text");
    wait_until([&] { return note->property("opacity").toDouble() >= 0.99; }, 2000);
    CHECK_RC(shot(w, c.out_path, 12096));
    // (b)
    CHECK(12097, click_ui_item(w, confirm, "confirm"), "click on the confirmation failed");
    CHECK(12098, wait_until([&] { return next->isEnabled(); }, 2000), "AC-M5-05-2 (b): «Next» disabled after the confirmation");
    CHECK(12099, click_ui_item(w, next, "Next"), "click on «Next» failed");
    QQuickItem* pw = lookup(w, "wizDestPasswordField");
    CHECK(12100, wait_until([&] { return pw && pw->isVisible(); }, 2000), "step «password» did not open");
    pw->setProperty("text", QStringLiteral("correct horse battery"));
    lookup(w, "wizDestPasswordConfirmField")->setProperty("text", QStringLiteral("correct horse battery"));
    CHECK(12101, wait_until([&] { return next->isEnabled(); }, 2000), "«Next» not enabled on the password step");
    CHECK(12102, click_ui_item(w, next, "Next"), "click on «Next» of the password step failed");
    QQuickItem* stored = nullptr;
    CHECK(16103, wait_until([&] { return (stored = lookup(w, "wizDestStoredCheck")) && stored->isVisible(); }, 15000),
        "the kit step did not open");
    CHECK(16104, click_ui_item(w, stored, "stored"), "click on the kit confirmation failed");
    CHECK(16105, wait_until([&] { return next->isEnabled(); }, 2000), "«Save Destination» not enabled");
    CHECK(16106, click_ui_item(w, next, "Save Destination"), "click on «Save Destination» failed");
    CHECK(12103, wait_until([&] { return count_visible(w, "addDestinationWizard") == 0; }, 15000),
          "AC-M5-05-2 (b): the wizard did not close after saving");
    return 0;
}

// Fills the S3 form with the server of KESTIC_SMOKE_S3_* and the secret key `secret`, then
// runs «Test Connection» and waits for its banner.
int test_s3_connection(QQuickWindow* w, const QString& secret, int c_en, int c_click, int c_ban) {
    lookup(w, "wizDestSecretKeyField")->setProperty("text", secret);
    QQuickItem* test = lookup(w, "wizDestTestButton");
    CHECK(c_en, wait_until([&] { return test && test->isEnabled(); }, 2000), "«Test Connection» not enabled");
    scroll_into_view(w, test);
    CHECK(c_click, click_ui_item(w, test, "Test Connection"), "click on «Test Connection» failed");
    QQuickItem* banner = lookup(w, "wizDestFeedbackBanner");
    CHECK(c_ban, wait_until([&] { return banner && banner->isVisible(); }, 15000), "no result after the connection test");
    return 0;
}

// M5-S02 (GUI): the card «Cloud Storage» offers «S3-Compatible Storage» and opens the S3 form
// (endpoint, bucket, path, region, access key, secret key). With a wrong secret key the
// connection test (AC-M5-02-3 a) shows what to do and the action «Check Keys», which puts the
// focus into the secret key; with the right key the test passes and «Next» is enabled.
int scenario_s3_form(const Ctx& c) {
    QQuickWindow* w = c.window;
    const QString endpoint = qEnvironmentVariable("KESTIC_SMOKE_S3_ENDPOINT");
    const QString access = qEnvironmentVariable("KESTIC_SMOKE_S3_ACCESS_KEY");
    const QString secret = qEnvironmentVariable("KESTIC_SMOKE_S3_SECRET_KEY");
    CHECK(5400, !endpoint.isEmpty() && !access.isEmpty() && !secret.isEmpty(), "KESTIC_SMOKE_S3_* not set");
    CHECK_RC(open_destination_types(w));
    QQuickItem* cloud = card_item(w, "cloud");
    CHECK2(5401, cloud != nullptr, cloud->isVisible(), "cloud card missing");
    scroll_into_view(w, cloud);
    CHECK(5402, click_ui_item(w, cloud, "cloud"), "click on the cloud card failed");
    QQuickItem* s3_choice = lookup(w, "wizDestCloudService_s3");
    CHECK(5403, wait_until([&] { return s3_choice && s3_choice->isVisible(); }, 2000), "«S3-Compatible Storage» not offered");
    CHECK(5404, s3_choice->property("checked").toBool(), "«S3-Compatible Storage» not chosen");
    CHECK_EQ(5405, s3_choice->property("text").toString(), loc(c.lang, "S3-Compatible Storage", "S3-kompatibler Speicher"), "S3 choice text");
    wait_until([&] { return s3_choice->height() > 0.0; }, 1000);
    scroll_into_view(w, s3_choice);
    if (!c.out_path.isEmpty()) {
        QString choice_shot = c.out_path;
        choice_shot.replace(QStringLiteral("s3-form-wrong-key"), QStringLiteral("s3-type-choice"));
        CHECK_RC(shot(w, choice_shot, 5398));
    }
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(5406, wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» not enabled after choosing S3");
    CHECK(5407, click_ui_item(w, next, "Next"), "click on «Next» failed");
    CHECK(5408, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && count_visible(w, "wizDestEndpointField") == 1;
    }, 2000), "S3 form did not open");
    struct FieldCode { const char* name; int code; };
    const FieldCode s3_fields[] = {
        { "wizDestBucketField", 5410 },
        { "wizDestS3PathField", 5411 },
        { "wizDestRegionField", 5412 },
        { "wizDestAccessKeyField", 5413 },
        { "wizDestSecretKeyField", 5414 },
    };
    for (const FieldCode& fc : s3_fields) {
        CHECK(fc.code, count_visible(w, fc.name) == 1, fc.name);
    }
    CHECK(12104, count_visible(w, "wizDestLocationField") == 0, "the path field is shown for S3");
    // The path in the bucket has no spaces, quotes, #, ? or %; the form says so.
    CHECK(12105, count_visible(w, "wizDestS3PathError") == 0, "path hint shown for an empty path");
    CHECK(5397, count_visible(w, "wizDestKeysError") == 1, "no hint for the empty keys");
    lookup(w, "wizDestS3PathField")->setProperty("text", QStringLiteral("my backup"));
    QQuickItem* path_error = lookup(w, "wizDestS3PathError");
    CHECK(12106, wait_until([&] { return path_error && path_error->isVisible(); }, 2000), "no hint for a path with a space");
    CHECK_EQ(12107, path_error->property("text").toString(),
             loc(c.lang, "Use no spaces, quotes, #, ? or %, and no empty, . or .. parts.",
                 "Verwenden Sie keine Leerzeichen, Anführungszeichen, #, ? oder % und keine leeren, «.»- oder «..»-Teile."),
             "path hint text");
    scroll_into_view(w, path_error);
    wait_until([&] { return path_error->property("opacity").toDouble() >= 0.99; }, 2000);
    if (!c.out_path.isEmpty()) {
        QString hint_shot = c.out_path;
        hint_shot.replace(QStringLiteral("wrong-key"), QStringLiteral("path-hint"));
        CHECK_RC(shot(w, hint_shot, 5399));
    }
    // AC-M6-45-6 (a): the form says what the user needs.
    QQuickItem* need = lookup(w, "wizDestWhatYouNeed");
    CHECK(13101, need != nullptr && need->isVisible(), "AC-M6-45-6 (a): no «What you need» line");
    CHECK_EQ(13102, need->property("text").toString(),
                 loc(c.lang, "The access data of your provider. More in the manual.", "Die Zugangsdaten Ihres Anbieters. Mehr im Handbuch."),
                 "AC-M6-45-6 (a): S3 needs the access data of the provider");
    lookup(w, "wizDestS3PathField")->setProperty("text", QString());
    CHECK(12108, wait_until([&] { return !path_error->isVisible(); }, 2000), "path hint stays for an empty path");

    lookup(w, "wizDestNameField")->setProperty("text", QStringLiteral("Cloud"));
    lookup(w, "wizDestEndpointField")->setProperty("text", endpoint);
    lookup(w, "wizDestBucketField")->setProperty("text", QStringLiteral("kestic-") + c.lang);
    lookup(w, "wizDestAccessKeyField")->setProperty("text", access);
    // A wrong secret key: the right one reversed.
    QString wrong_secret = secret;
    std::reverse(wrong_secret.begin(), wrong_secret.end());
    CHECK_RC(test_s3_connection(w, wrong_secret, 5420, 5421, 5422));
    QQuickItem* banner = lookup(w, "wizDestFeedbackBanner");
    // AC-M5-02-3 (a)
    CHECK_EQ(5430, banner->property("plainText").toString(),
             loc(c.lang,
                 "The destination rejected the login. Check the access data and test again.",
                 "Das Ziel hat die Anmeldung abgelehnt. Prüfen Sie die Zugangsdaten und testen Sie erneut."),
             "AC-M5-02-3 (a): message with what to do");
    QObject* check_keys = lookup<QObject>(w, "wizDestCheckKeysAction");
    CHECK2(5431, check_keys != nullptr, check_keys->property("visible").toBool(), "AC-M5-02-3 (a): action «Check Keys» missing");
    CHECK(5432, !next->isEnabled(), "«Next» enabled after a failed test");
    CHECK(5396, count_visible(w, "wizDestKeysError") == 0, "key hint stays with both keys entered");
    // Like the other password fields of the form, the secret key field reports no accessible
    // name through Qt's interface, so it is not in this list.
    const QString unnamed = first_unnamed(w, {
        QStringLiteral("wizDestEndpointField"),
        QStringLiteral("wizDestBucketField"),
        QStringLiteral("wizDestS3PathField"),
        QStringLiteral("wizDestRegionField"),
        QStringLiteral("wizDestAccessKeyField"),
    });
    CHECK_EQ(5433, unnamed, QString(), "control without accessible name");
    scroll_into_view(w, banner);
    wait_until([&] { return banner->property("opacity").toDouble() >= 0.99; }, 2000);
    CHECK_RC(shot(w, c.out_path, 5434));
    QMetaObject::invokeMethod(check_keys, "trigger");
    CHECK(5435, wait_until([&] { return lookup(w, "wizDestSecretKeyField")->hasActiveFocus(); }, 2000),
          "AC-M5-02-3 (a): «Check Keys» does not lead to the secret key");

    CHECK_RC(test_s3_connection(w, secret, 5440, 5441, 5442));
    CHECK(5450, wait_until([&] { return next->isEnabled(); }, 2000), "«Next» disabled after a passed test");
    // The bucket of the scenario does not exist yet: the result names it.
    CHECK_EQ(5451, banner->property("plainText").toString(),
             loc(c.lang,
                 "No backup here yet – Kestic will create a new one.\nBucket ‘kestic-en’ does not exist yet. Kestic creates it when the destination is added.",
                 "Hier liegt noch kein Backup – Kestic legt ein neues an.\nBucket «kestic-de» gibt es noch nicht; Kestic legt ihn beim Anlegen des Ziels an."),
             "result of the passed test names the missing bucket");
    CHECK(5452, count_visible(w, "wizDestNoteConfirmCheck") == 0, "the missing bucket needs no confirmation");
    scroll_into_view(w, banner);
    wait_until([&] { return banner->property("opacity").toDouble() >= 0.99; }, 2000);
    if (!c.out_path.isEmpty()) {
        QString bucket_shot = c.out_path;
        bucket_shot.replace(QStringLiteral("wrong-key"), QStringLiteral("missing-bucket"));
        CHECK_RC(shot(w, bucket_shot, 5453));
    }
    return 0;
}

QByteArray env_name(const char* field, int row) {
    return QByteArray("wizDestEnv") + field + "_" + QByteArray::number(row);
}

// Adds a variable row named `name` with `value`; returns the row's «Geheim» switch.
QQuickItem* add_variable(QQuickWindow* w, int row, const QString& name, const QString& value) {
    QQuickItem* add = item_named(w, "wizDestEnvAdd");
    if (!add) {
        return nullptr;
    }
    scroll_into_view(w, add);
    if (!click_ui_item(w, add, "Add Variable")) {
        return nullptr;
    }
    if (!wait_until([&] { return item_named(w, env_name("Name", row).constData()) != nullptr; }, 2000)) {
        return nullptr;
    }
    set_text(w, env_name("Name", row).constData(), name);
    set_text(w, env_name("Value", row).constData(), value);
    return item_named(w, env_name("Secret", row).constData());
}

// M5-S01 (GUI parts of AC-M5-01-1 and AC-M5-01-4 a): the card «NAS / Server via SSH» opens the
// SFTP form (host, port, user, path and the hint on the SSH key and ssh-agent). The connection
// test against an unknown server asks «Trust This Server?» with key type and SHA256 fingerprint;
// «Trust Server» tests again, the server answers and «Next» is enabled. Screenshots of the form
// with the dialog and of the passed test.
int scenario_sftp_form(const Ctx& c) {
    QQuickWindow* w = c.window;
    const QString port = qEnvironmentVariable("KESTIC_SMOKE_SFTP_PORT");
    const QString user = qEnvironmentVariable("KESTIC_SMOKE_SFTP_USER");
    const QString path = qEnvironmentVariable("KESTIC_SMOKE_SFTP_PATH");
    const QString fingerprint = qEnvironmentVariable("KESTIC_SMOKE_SFTP_FINGERPRINT");
    CHECK(5600, !port.isEmpty() && !user.isEmpty() && !path.isEmpty() && !fingerprint.isEmpty(), "KESTIC_SMOKE_SFTP_* not set");
    CHECK_RC(open_destination_types(w));
    QQuickItem* sftp = card_item(w, "sftp");
    CHECK2(5601, sftp != nullptr, sftp->isVisible(), "sftp card missing");
    scroll_into_view(w, sftp);
    CHECK(5602, click_ui_item(w, sftp, "sftp"), "click on the sftp card failed");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(5603, wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» not enabled after choosing SFTP");
    CHECK(5604, click_ui_item(w, next, "Next"), "click on «Next» failed");
    CHECK(5605, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && count_visible(w, "wizDestHostField") == 1;
    }, 2000), "SFTP form did not open");
    // AC-M6-45-6 (a): SFTP needs an SSH key on the server.
    QQuickItem* sftp_need = lookup(w, "wizDestWhatYouNeed");
    CHECK(13105, sftp_need != nullptr && sftp_need->isVisible(), "AC-M6-45-6 (a): no «What you need» line");
    CHECK_EQ(13106, sftp_need->property("text").toString(),
                 loc(c.lang, "An SSH key on the server. More in the manual.", "Ein SSH-Schlüssel auf dem Server. Mehr im Handbuch."),
                 "AC-M6-45-6 (a): SFTP needs an SSH key");
    struct FieldCode { const char* name; int code; };
    const FieldCode sftp_fields[] = {
        { "wizDestPortField", 5606 },
        { "wizDestSftpUserField", 5607 },
        { "wizDestSftpPathField", 5608 },
        { "wizDestSshKeyHint", 5609 },
    };
    for (const FieldCode& fc : sftp_fields) {
        CHECK(fc.code, count_visible(w, fc.name) == 1, fc.name);
    }
    CHECK(12109, count_visible(w, "wizDestLocationField") == 0, "the local path field is shown for SFTP");
    CHECK_EQ(12110, lookup(w, "wizDestPortField")->property("text").toString(), QStringLiteral("22"), "default port");
    CHECK_EQ(12111, lookup(w, "wizDestSshKeyHint")->property("text").toString(),
             loc(c.lang,
                 "With your SSH key or the ssh-agent. Copy your public key to the server first, for example with ssh-copy-id.",
                 "Mit Ihrem SSH-Schlüssel oder dem ssh-agent. Kopieren Sie Ihren öffentlichen Schlüssel zuerst auf den Server, zum Beispiel mit ssh-copy-id."),
             "hint on the SSH key and ssh-agent");
    set_text(w, "wizDestNameField", QStringLiteral("NAS"));
    set_text(w, "wizDestHostField", QStringLiteral("127.0.0.1"));
    set_text(w, "wizDestPortField", port);
    set_text(w, "wizDestSftpPathField", path);
    // A user name with a character a shell reads is refused in the form, as in core.
    set_text(w, "wizDestSftpUserField", QStringLiteral("anna;id"));
    QQuickItem* user_error = lookup(w, "wizDestSftpUserError");
    CHECK(5631, wait_until([&] { return user_error && user_error->isVisible(); }, 2000), "no hint for the user name «anna;id»");
    CHECK_EQ(5632, user_error->property("text").toString(),
             loc(c.lang, "Enter the user name on the server: only letters, digits, ‘.’, ‘_’ and ‘-’.",
                 "Geben Sie den Benutzernamen auf dem Server ein: nur Buchstaben, Ziffern, «.», «_» und «-»."),
             "hint for the user name");
    CHECK(5633, !lookup(w, "wizDestTestButton")->isEnabled(), "«Test Connection» enabled for «anna;id»");
    // The hint wraps within the form's width (the German text is longer than a narrow window).
    QQuickItem* user_field = lookup(w, "wizDestSftpUserField");
    const double hint_right = user_error->mapToScene(QPointF(user_error->width(), 0)).x();
    const double field_right = user_field->mapToScene(QPointF(user_field->width(), 0)).x();
    CHECK(5636, hint_right <= field_right + 1.0, "the user name hint is wider than the form");
    CHECK(5637, user_error->property("wrapMode").toInt() != 0, "the user name hint does not wrap");
    if (!c.out_path.isEmpty()) {
        scroll_into_view(w, user_error);
        wait_until([&] { return user_error->property("opacity").toDouble() >= 0.99; }, 2000);
        QString hint_shot = c.out_path;
        hint_shot.replace(QStringLiteral("sftp-form"), QStringLiteral("sftp-user-hint"));
        CHECK_RC(shot(w, hint_shot, 5635));
    }
    set_text(w, "wizDestSftpUserField", QStringLiteral("anna€"));
    CHECK(5638, wait_until([&] { return user_error->isVisible(); }, 2000), "no hint for the user name «anna€»");
    set_text(w, "wizDestSftpUserField", QStringLiteral("jörg.müller"));
    CHECK(5639, wait_until([&] { return !user_error->isVisible(); }, 2000), "hint for the user name «jörg.müller»");
    set_text(w, "wizDestSftpUserField", QStringLiteral("a・b"));
    CHECK(5640, wait_until([&] { return user_error->isVisible(); }, 2000), "no hint for the user name «a・b»");
    set_text(w, "wizDestSftpUserField", QStringLiteral("علي"));
    CHECK(5641, wait_until([&] { return !user_error->isVisible(); }, 2000), "hint for the user name «علي»");
    set_text(w, "wizDestSftpUserField", user);
    CHECK(5634, wait_until([&] { return !user_error->isVisible(); }, 2000), "hint stays for a valid user name");
    const QString unnamed = first_unnamed(w, {
        QStringLiteral("wizDestHostField"),
        QStringLiteral("wizDestPortField"),
        QStringLiteral("wizDestSftpUserField"),
        QStringLiteral("wizDestSftpPathField"),
    });
    CHECK_EQ(5613, unnamed, QString(), "control without accessible name");

    QQuickItem* test = lookup(w, "wizDestTestButton");
    CHECK(12112, wait_until([&] { return test && test->isEnabled(); }, 2000), "«Test Connection» not enabled");
    scroll_into_view(w, test);
    CHECK(5615, click_ui_item(w, test, "Test Connection"), "click on «Test Connection» failed");
    QObject* dialog = lookup<QObject>(w, "wizDestHostKeyDialog");
    CHECK(5616, wait_until([&] { return is_open(dialog); }, 15000), "AC-M5-01-4 (a): «Trust This Server?» did not open");
    CHECK_EQ(5617, dialog->property("title").toString(), loc(c.lang, "Trust This Server?", "Diesem Server vertrauen?"), "dialog title");
    QObject* type = lookup<QObject>(w, "wizDestHostKeyType");
    QObject* print = lookup<QObject>(w, "wizDestHostKeyFingerprint");
    CHECK2(5618, type != nullptr, print != nullptr, "key type or fingerprint missing");
    CHECK_EQ(5619, type->property("text").toString(), QStringLiteral("ssh-ed25519"), "AC-M5-01-4 (a): key type");
    CHECK_EQ(5620, print->property("text").toString(), fingerprint, "AC-M5-01-4 (a): SHA256 fingerprint");
    CHECK(5621, !next->isEnabled(), "«Next» enabled before the server is trusted");
    // AC-M6-45-6 (c): the dialog says where to find the fingerprint.
    QObject* where = lookup<QObject>(w, "wizDestHostKeyWhere");
    CHECK(13103, where != nullptr, "AC-M6-45-6 (c): no hint where to find the fingerprint");
    CHECK_EQ(13104, where->property("text").toString(),
             loc(c.lang, "The operator of the server, or the NAS interface under SSH, shows the fingerprint.",
                 "Den Fingerprint zeigt der Betreiber des Servers bzw. die Oberfläche des NAS unter SSH."),
             "AC-M6-45-6 (c): fingerprint hint");
    // Cancelling keeps the shown key; the result line offers the dialog again.
    QMetaObject::invokeMethod(dialog, "close");
    CHECK(5628, wait_until([&] { return is_closed(dialog); }, 2000), "the dialog does not close");
    QObject* reopen = lookup<QObject>(w, "wizDestShowHostKeyAction");
    CHECK2(5629, reopen != nullptr, reopen->property("visible").toBool(), "«Trust Server…» missing after Cancel");
    QMetaObject::invokeMethod(reopen, "trigger");
    CHECK(5630, wait_until([&] { return is_open(dialog); }, 2000), "«Trust Server…» does not open the dialog");
    wait_until([&] { return dialog->property("opacity").toDouble() >= 0.99; }, 1000);
    if (!c.out_path.isEmpty()) {
        QString dialog_shot = c.out_path;
        dialog_shot.replace(QStringLiteral("sftp-form"), QStringLiteral("sftp-trust-dialog"));
        CHECK_RC(shot(w, dialog_shot, 5622));
    }
    QObject* trust = lookup<QObject>(w, "wizDestTrustHostKeyAction");
    CHECK(5623, trust != nullptr, "«Trust Server» missing");
    QMetaObject::invokeMethod(trust, "trigger");
    QQuickItem* banner = lookup(w, "wizDestFeedbackBanner");
    CHECK(5624, wait_until([&] { return next->isEnabled(); }, 15000), "«Next» not enabled after trusting the server");
    CHECK_EQ(5625, banner->property("plainText").toString(), loc(c.lang, "No backup here yet – Kestic will create a new one.", "Hier liegt noch kein Backup – Kestic legt ein neues an."), "result after trusting the server");
    CHECK(5626, wait_until([&] { return is_closed(dialog); }, 2000), "the dialog stays open");
    scroll_into_view(w, banner);
    wait_until([&] { return banner->property("opacity").toDouble() >= 0.99; }, 2000);
    return shot(w, c.out_path, 5627);
}

// M5-S03 (GUI): «Cloud Storage» offers Backblaze B2, Azure, Google Cloud and Swift beside S3;
// B2 opens the generic form with `b2:` filled in. An unknown scheme (AC-M5-03-1 c) and a reserved
// variable (AC-M5-03-7 b) show `core`'s message and keep «Test Connection», and so adding the
// destination, locked. «Geheim» starts on for `B2_ACCOUNT_KEY`, off for `RESTIC_HOST`, and can be
// switched (AC-M5-03-4). Screenshots of the filled form and of the refused variable.
int scenario_generic_form(const Ctx& c) {
    QQuickWindow* w = c.window;
    CHECK_RC(open_destination_types(w));
    QQuickItem* cloud = card_item(w, "cloud");
    CHECK2(5500, cloud != nullptr, cloud->isVisible(), "cloud card missing");
    scroll_into_view(w, cloud);
    CHECK(5501, click_ui_item(w, cloud, "cloud"), "click on the cloud card failed");
    struct ServiceCode { const char* name; int code; };
    const ServiceCode services[] = {
        { "s3", 5502 },
        { "b2", 5503 },
        { "azure", 5504 },
        { "gs", 5505 },
        { "swift", 5506 },
    };
    for (const ServiceCode& sc : services) {
        const QByteArray radio = QByteArray("wizDestCloudService_") + sc.name;
        CHECK(sc.code, wait_until([&] { return count_visible(w, radio.constData()) == 1; }, 2000), radio.constData());
    }
    QQuickItem* b2 = lookup(w, "wizDestCloudService_b2");
    CHECK_EQ(5507, b2->property("text").toString(), QStringLiteral("Backblaze B2"), "B2 choice text");
    wait_until([&] { return b2->height() > 0.0; }, 1000);
    scroll_into_view(w, b2);
    CHECK(5508, click_ui_item(w, b2, "Backblaze B2"), "click on «Backblaze B2» failed");
    QQuickItem* next = lookup(w, "wizDestNextButton");
    CHECK(12113, wait_until([&] { return next && next->isEnabled(); }, 2000), "«Next» not enabled after choosing B2");
    CHECK(12114, click_ui_item(w, next, "Next"), "click on «Next» failed");
    CHECK(12115, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && count_visible(w, "wizDestUrlField") == 1;
    }, 2000), "generic form did not open");
    QQuickItem* url = lookup(w, "wizDestUrlField");
    CHECK_EQ(12116, url->property("text").toString(), QStringLiteral("b2:"), "scheme filled in");
    CHECK(12117, count_visible(w, "wizDestEndpointField") == 0, "S3 fields shown for B2");
    CHECK(12118, count_visible(w, "wizDestLocationField") == 0, "path field shown for B2");

    QQuickItem* test = lookup(w, "wizDestTestButton");
    QQuickItem* error = lookup(w, "wizDestGenericError");
    set_text(w, "wizDestNameField", QStringLiteral("Cloud"));
    // AC-M5-03-1 (c)
    set_text(w, "wizDestUrlField", QStringLiteral("ftp:host:/x"));
    CHECK(5520, wait_until([&] { return error && error->isVisible(); }, 2000), "AC-M5-03-1 (c): no message for an unknown scheme");
    CHECK_EQ(5521, error->property("text").toString(),
             loc(c.lang,
                 "The repository URL must start with b2:, azure:, gs:, swift: or rclone:.",
                 "Die Repository-URL muss mit b2:, azure:, gs:, swift: oder rclone: beginnen."),
             "AC-M5-03-1 (c): message");
    CHECK(5522, !test->isEnabled(), "AC-M5-03-1 (c): «Test Connection» enabled with an unknown scheme");
    set_text(w, "wizDestUrlField", QStringLiteral("b2:kestic-bucket:laptop"));
    CHECK(5523, wait_until([&] { return !error->isVisible(); }, 2000), "message stays for a known scheme");

    // AC-M5-03-4
    QQuickItem* key_secret = add_variable(w, 0, QStringLiteral("B2_ACCOUNT_KEY"), QStringLiteral("K0012abcdefg"));
    CHECK(5530, key_secret != nullptr, "variable row 0 missing");
    CHECK(5531, key_secret->property("checked").toBool(), "AC-M5-03-4 (a): «Geheim» off for B2_ACCOUNT_KEY");
    QQuickItem* key_value = lookup(w, env_name("Value", 0).constData());
    CHECK(5532, key_value->property("echoMode").toInt() == 2, "the secret value is not hidden");
    QQuickItem* host_secret = add_variable(w, 1, QStringLiteral("RESTIC_HOST"), QStringLiteral("laptop"));
    CHECK(5533, host_secret != nullptr, "variable row 1 missing");
    CHECK(5534, !host_secret->property("checked").toBool(), "AC-M5-03-4 (b): «Geheim» on for RESTIC_HOST");
    scroll_into_view(w, host_secret);
    CHECK(5535, click_ui_item(w, host_secret, "Secret"), "click on «Geheim» failed");
    CHECK(5536, wait_until([&] { return host_secret->property("checked").toBool(); }, 2000), "AC-M5-03-4 (c): «Geheim» not switchable");
    CHECK(5537, click_ui_item(w, host_secret, "Secret"), "second click on «Geheim» failed");
    CHECK(5538, wait_until([&] { return !host_secret->property("checked").toBool(); }, 2000), "AC-M5-03-4 (c): «Geheim» not switchable back");
    CHECK(5539, wait_until([&] { return test->isEnabled(); }, 2000), "«Test Connection» disabled with valid fields");
    // A value typed before the name: a secret name still switches «Geheim» on.
    QQuickItem* add = lookup(w, "wizDestEnvAdd");
    scroll_into_view(w, add);
    CHECK(5542, click_ui_item(w, add, "Add Variable"), "click on «Add Variable» failed");
    CHECK(5543, wait_until([&] { return lookup(w, env_name("Name", 2).constData()) != nullptr; }, 2000), "variable row 2 missing");
    set_text(w, env_name("Value", 2).constData(), QStringLiteral("t0ken-value"));
    set_text(w, env_name("Name", 2).constData(), QStringLiteral("MY_TOKEN"));
    CHECK(5544, lookup(w, env_name("Secret", 2).constData())->property("checked").toBool(), "AC-M5-03-4 (a): «Geheim» off for MY_TOKEN typed after its value");
    QQuickItem* remove_token = lookup(w, env_name("Remove", 2).constData());
    scroll_into_view(w, remove_token);
    CHECK(5545, click_ui_item(w, remove_token, "Remove Variable"), "click on «Remove Variable» failed");
    CHECK(5546, wait_until([&] { return lookup(w, env_name("Name", 2).constData()) == nullptr; }, 2000), "variable row 2 not removed");
    const QString unnamed = first_unnamed(w, {
        QStringLiteral("wizDestUrlField"),
        env_name("Name", 0),
        env_name("Value", 1),
        env_name("Secret", 0),
        env_name("Remove", 0),
        QStringLiteral("wizDestEnvAdd"),
    });
    CHECK_EQ(5540, unnamed, QString(), "control without accessible name");
    scroll_into_view(w, url);
    CHECK_RC(shot(w, c.out_path, 5541));

    // AC-M5-03-7 (b)
    QQuickItem* env_error = lookup(w, "wizDestEnvError");
    QQuickItem* preload = add_variable(w, 2, QStringLiteral("LD_PRELOAD"), QStringLiteral("/tmp/x.so"));
    CHECK(5550, preload != nullptr, "variable row 2 missing");
    CHECK(5551, wait_until([&] { return env_error && env_error->isVisible(); }, 2000), "AC-M5-03-7 (b): no message for LD_PRELOAD");
    CHECK(5552, env_error->property("text").toString().contains(QStringLiteral("LD_PRELOAD")), "AC-M5-03-7 (b): the message names the variable");
    CHECK(5557, !error->isVisible(), "the variable's message stands at the URL");
    CHECK(5553, !test->isEnabled(), "AC-M5-03-7 (b): «Test Connection» enabled with a reserved variable");
    if (!c.out_path.isEmpty()) {
        scroll_into_view(w, env_error);
        wait_until([&] { return env_error->property("opacity").toDouble() >= 0.99; }, 2000);
        QString reserved_shot = c.out_path;
        reserved_shot.replace(QStringLiteral("generic-form"), QStringLiteral("generic-reserved"));
        CHECK_RC(shot(w, reserved_shot, 5554));
    }
    QQuickItem* remove = lookup(w, env_name("Remove", 2).constData());
    scroll_into_view(w, remove);
    CHECK(5555, click_ui_item(w, remove, "Remove Variable"), "click on «Remove Variable» failed");
    CHECK(5556, wait_until([&] { return !env_error->isVisible() && test->isEnabled(); }, 2000), "removing the variable does not unlock the test");

    // AC-M5-03-8 (a): an `azure:` or `gs:` destination without its credential variable keeps
    // «Test Connection», and so adding it, locked, and the message names the variables.
    set_text(w, "wizDestUrlField", QStringLiteral("azure:kestic-container:/laptop"));
    CHECK(5590, wait_until([&] { return env_error->isVisible() && !test->isEnabled(); }, 2000), "AC-M5-03-8 (a): azure: without a credential variable accepted");
    CHECK_EQ(5591, env_error->property("text").toString(),
             loc(c.lang,
                 "Enter one of these variables in this destination: AZURE_ACCOUNT_KEY, AZURE_ACCOUNT_SAS, AZURE_FORCE_CLI_CREDENTIAL=true. Kestic uses no other access data.",
                 "Tragen Sie in diesem Ziel eine dieser Variablen ein: AZURE_ACCOUNT_KEY, AZURE_ACCOUNT_SAS, AZURE_FORCE_CLI_CREDENTIAL=true. Kestic verwendet keine anderen Zugangsdaten."),
             "AC-M5-03-8 (a): message for azure:");
    if (!c.out_path.isEmpty()) {
        scroll_into_view(w, env_error);
        wait_until([&] { return env_error->property("opacity").toDouble() >= 0.99; }, 2000);
        QString credentials_shot = c.out_path;
        credentials_shot.replace(QStringLiteral("generic-form"), QStringLiteral("generic-credentials"));
        CHECK_RC(shot(w, credentials_shot, 5592));
    }
    set_text(w, "wizDestUrlField", QStringLiteral("gs:kestic-bucket:/laptop"));
    CHECK(5593, wait_until([&] { return env_error->property("text").toString().contains(QStringLiteral("GOOGLE_ACCESS_TOKEN, GOOGLE_APPLICATION_CREDENTIALS")); }, 2000), "AC-M5-03-8 (a): the message for gs: names its variables");
    CHECK(5594, !test->isEnabled(), "AC-M5-03-8 (a): gs: without a credential variable accepted");
    set_text(w, "wizDestUrlField", QStringLiteral("azure:kestic-container:/laptop"));
    QQuickItem* cli_secret = add_variable(w, 2, QStringLiteral("AZURE_FORCE_CLI_CREDENTIAL"), QStringLiteral("true"));
    CHECK(5595, cli_secret != nullptr, "variable row 2 missing");
    CHECK(5596, wait_until([&] { return !env_error->isVisible() && test->isEnabled(); }, 2000), "AC-M5-03-8 (a): AZURE_FORCE_CLI_CREDENTIAL=true does not unlock the test");

    // AC-M5-03-8 (a), editing: an empty secret row keeps a saved value only when the edited
    // destination has one saved under its name, not when the row was added while editing.
    QQuickItem* wizard = lookup(w, "addDestinationWizard");
    QObject* draft = wizard ? qvariant_cast<QObject*>(wizard->property("draft")) : nullptr;
    CHECK(5597, draft != nullptr, "wizard draft missing");
    draft->setProperty("destinationId", QStringLiteral("smoke-edited"));
    set_text(w, env_name("Name", 2).constData(), QStringLiteral("AZURE_ACCOUNT_KEY"));
    set_text(w, env_name("Value", 2).constData(), QString());
    CHECK(5598, wait_until([&] { return env_error->isVisible() && !test->isEnabled(); }, 2000),
          "AC-M5-03-8 (a): an empty secret row added while editing counts as saved");
    draft->setProperty("storedSecretNames", QVariantList{QStringLiteral("AZURE_ACCOUNT_KEY")});
    CHECK(5599, wait_until([&] { return !env_error->isVisible(); }, 2000),
          "AC-M5-03-8 (a): a saved AZURE_ACCOUNT_KEY left empty while editing does not count");
    draft->setProperty("destinationId", QString());
    return 0;
}

// M5-S03 (GUI): with `rclone` installed the rclone card is ready and opens the generic form that
// asks for the rclone remote only; the repository URL becomes `rclone:<remote>`.
int scenario_rclone_form(const Ctx& c) {
    QQuickWindow* w = c.window;
    CHECK_RC(open_details_of(w, "rclone"));
    QQuickItem* url = lookup(w, "wizDestUrlField");
    CHECK2(5560, url != nullptr, url->isVisible(), "rclone form did not open");
    CHECK_EQ(5561, url->property("text").toString(), QString(), "remote empty, without the scheme");
    CHECK_EQ(5562, url->property("placeholderText").toString(), QStringLiteral("myremote:backups/laptop"), "remote placeholder");
    set_text(w, "wizDestNameField", QStringLiteral("Drive"));
    set_text(w, "wizDestUrlField", QStringLiteral("gdrive:backup"));
    QQuickItem* error = lookup(w, "wizDestGenericError");
    QQuickItem* test = lookup(w, "wizDestTestButton");
    // `gdrive:` is no scheme of its own: the form accepts it only as `rclone:gdrive:backup`.
    CHECK(5563, wait_until([&] { return !error->isVisible() && test->isEnabled(); }, 2000), "the remote is not put after rclone:");
    return shot(w, c.out_path, 5564);
}

// M5-S09 (GUI parts of AC-M5-05-7): the edit page of a local destination whose path is changed
// to a folder with another repository. The connection test says «There is another backup
// destination at this address.», «Save» stays disabled (a, b), and «Add as New Destination…»
// opens the wizard «Add Destination» at its details with the entered type, path and name, without
// the edited destination's ID or any password (c). Screenshots of the message and of the wizard.
int scenario_edit_other_repository(const Ctx& c) {
    QQuickWindow* w = c.window;
    const QString dest_id = qEnvironmentVariable("KESTIC_SMOKE_DEST_ID");
    const QString dest_name = qEnvironmentVariable("KESTIC_SMOKE_DEST_NAME");
    const QString other_path = qEnvironmentVariable("KESTIC_SMOKE_OTHER_PATH");
    CHECK(5700, !dest_id.isEmpty() && !dest_name.isEmpty() && !other_path.isEmpty(), "KESTIC_SMOKE_* not set");
    QMetaObject::invokeMethod(w, "openDestinationEditPage", Q_ARG(QVariant, dest_id));
    CHECK(12119, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && count_visible(w, "destEditLocationField") == 1;
    }, 3000), "edit page did not open");
    set_text(w, "destEditLocationField", other_path);
    QQuickItem* test = lookup(w, "destEditTestButton");
    CHECK(5702, wait_until([&] { return test && test->isEnabled(); }, 2000), "«Test Connection» not enabled");
    scroll_into_view_in(w, "destinationEditPage", test);
    CHECK(5703, click_ui_item(w, test, "Test Connection"), "click on «Test Connection» failed");
    QQuickItem* banner = lookup(w, "destEditFeedbackBanner");
    const QString message = loc(c.lang, "There is a different repository at this address (ID ",
        "Unter dieser Adresse liegt ein anderes Repository (ID ");
    CHECK(5704, wait_until([&] { return banner && banner->property("plainText").toString().startsWith(message); }, 15000),
          "AC-M5-05-7 (b): no message «another backup destination»");
    QObject* save = lookup<QObject>(w, "saveDestinationAction");
    CHECK(5705, save != nullptr && !save->property("enabled").toBool(), "AC-M5-05-7 (a): «Save» enabled");
    QQuickItem* add_as_new = lookup(w, "destEditAddAsNewButton");
    CHECK2(12120, add_as_new != nullptr, add_as_new->isVisible(),
           "AC-M5-05-7 (c): «Add as New Destination…» missing");
    CHECK_EQ(5707, add_as_new->property("text").toString(),
             loc(c.lang, "Add as New Destination…", "Als neues Ziel hinzufügen…"), "action text");
    // The action has its own row below the message, which keeps its whole width for the text
    // (once the «Testing the connection…» line has gone and the message has opened).
    CHECK(5719, wait_until([&] {
        return banner->height() > 0.0 && scene_y(add_as_new) >= scene_y(banner) + banner->height();
    }, 2000), "the action is not below the message");
    scroll_into_view_in(w, "destinationEditPage", banner);
    wait_until([&] { return banner->property("opacity").toDouble() >= 0.99; }, 2000);
    CHECK_RC(shot(w, c.out_path, 5708));

    CHECK(12121, click_ui_item(w, add_as_new, "Add as New Destination"), "click on «Add as New Destination…» failed");
    CHECK(5709, wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w) && count_visible(w, "wizDestLocationField") == 1;
    }, 3000), "AC-M5-05-7 (c): the wizard did not open at its details");
    QQuickItem* wizard = lookup(w, "addDestinationWizard");
    CHECK(12122, wizard != nullptr, "wizard missing");
    QObject* draft = qvariant_cast<QObject*>(wizard->property("draft"));
    CHECK(5711, draft != nullptr, "wizard draft missing");
    CHECK_EQ(5712, lookup(w, "wizDestLocationField")->property("text").toString(), other_path, "AC-M5-05-7 (c): entered path");
    CHECK_EQ(12123, lookup(w, "wizDestNameField")->property("text").toString(), dest_name, "AC-M5-05-7 (c): entered name");
    CHECK_EQ(12124, draft->property("kind").toString(), QStringLiteral("local"), "AC-M5-05-7 (c): destination type");
    CHECK_EQ(12125, draft->property("destinationId").toString(), QString(), "AC-M5-05-7 (c): no ID of the edited destination");
    CHECK_EQ(12126, draft->property("repoPassword").toString(), QString(), "AC-M5-05-7 (c): no password carried over");
    CHECK(12127, wizard->property("step").toInt() == 2, "AC-M5-05-7 (c): the wizard is not at its details");
    QString wizard_shot = c.out_path;
    wizard_shot.replace(QStringLiteral("edit-other-repository"), QStringLiteral("edit-add-as-new"));
    return shot(w, wizard_shot, 5718);
}


} // namespace

m3::ScenarioFn find_m5_destinations_scenario(const QString& scen) {
    static const NamedScenario<m3::ScenarioFn> kScenarios[] = {
        { "m5-destination-types", scenario_destination_types },
        { "m5-destination-types-check-again", scenario_check_again },
        { "m5-drive-list", scenario_drive_list },
        { "m5-drive-list-keys", scenario_drive_list_keys },
        { "m5-cifs-note", scenario_cifs_note },
        { "m5-s3-form", scenario_s3_form },
        { "m5-generic-form", scenario_generic_form },
        { "m5-rclone-form", scenario_rclone_form },
        { "m5-sftp-form", scenario_sftp_form },
        { "m5-edit-other-repository", scenario_edit_other_repository },
    };
    return find_scenario(kScenarios, scen);
}

} // namespace kestic::smoke
