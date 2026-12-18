// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Main menu (☰ in the header) and «About Kestic»: the button is visible and works with the
// mouse and with the keyboard alone; the About page names version and build commit of the
// GUI and of the background service. The Rust tests are in `daemon/tests/m3_gui_smoke.rs`.

#include "src/smoke/smoke_m3_util.h"

#include <QClipboard>
#include <QFileInfo>
#include <QGuiApplication>

namespace kestic::smoke {

namespace {

using namespace m3;

/// The screenshot next to `c.out_path` called `m3-<name>-<layout>-<lang>.png`.
QString sibling_shot(const Ctx& c, const char* name) {
    const QString layout = c.window->property("narrowMode").toBool() ? QStringLiteral("narrow") : QStringLiteral("wide");
    return QFileInfo(c.out_path).absolutePath() + QStringLiteral("/m3-") + QLatin1String(name) + QLatin1Char('-')
        + layout + QLatin1Char('-') + c.lang + QStringLiteral(".png");
}

/// The window that shows «About Kestic», or nullptr while it is not open.
QQuickWindow* about_window(QQuickWindow* w) {
    auto* about = qobject_cast<QQuickWindow*>(object_named(w, "aboutWindow"));
    const bool open = about && wait_until([&] { return about->isVisible(); }, 3000);
    return open ? about : nullptr;
}

/// Presses Escape in the About window; true once it is closed again.
bool escape_about(QQuickWindow* w) {
    QQuickWindow* about = about_window(w);
    if (!about) {
        return false;
    }
    about->requestActivate();
    wait_until([&] { return about->isActive(); }, 1000);
    return press_until(about, Qt::Key_Escape, [&] { return !about->isVisible(); }, 2000);
}

/// In German, the texts Kirigami adds to the About page (list of libraries) are German too.
int check_kirigami_texts_translated(const Ctx& c, QQuickWindow* about, int code_en, int code_de) {
    if (c.lang != QLatin1String("de")) {
        return 0;
    }
    CHECK(code_en, !has_visible_text(about->contentItem(), QStringLiteral("built against")), "Kirigami text «built against» in English");
    CHECK(code_de, has_visible_text(about->contentItem(), QStringLiteral("kompiliert gegen")), "Kirigami text «kompiliert gegen» missing");
    return 0;
}

/// The four entries of the open menu: text and accessible name.
int check_menu_entries(const Ctx& c) {
    struct Entry {
        const char* name;
        const char* en;
        const char* de;
        int c_null;
        int c_vis;
        int c_eq;
        int c_en;
        int c_acc;
    };
    const Entry entries[] = {
        { "configureKesticMenuItem", "Configure Kestic…", "Kestic einrichten…", 5110, 5111, 5112, 5113, 5114 },
        { "handbookMenuItem", "Handbook", "Handbuch", 5122, 5123, 5124, 5125, 5126 },
        { "exportDiagnosticsMenuItem", "Export Diagnostics…", "Diagnose exportieren…", 173001, 173002, 173003, 173004, 173005 },
        { "aboutKesticMenuItem", "About Kestic", "Über Kestic", 5115, 5116, 5117, 5118, 5119 },
    };
    for (const Entry& e : entries) {
        QQuickItem* item = lookup(c.window, e.name);
        CHECK(e.c_null, item != nullptr, e.name);
        CHECK(e.c_vis, item->isVisible(), e.name);
        CHECK_EQ(e.c_eq, item->property("text").toString(), loc(c.lang, e.en, e.de), e.name);
        CHECK(e.c_en, item->isEnabled(), e.name);
        CHECK(e.c_acc, !accessible_name(item).isEmpty(), e.name);
    }
    auto* menu = qobject_cast<QQuickItem*>(lookup<QObject>(c.window, "hamburgerMenu")->property("contentItem").value<QObject*>());
    CHECK(5120, menu != nullptr, "menu content missing");
    CHECK(5121, menu->property("count").toInt() == 4, "the menu has other entries than the four");
    return 0;
}

/// «About Kestic» opens in a window of its own titled «About Kestic» (not as a column of the
/// main window) and shows the running build for the GUI and the background service (the same
/// binary here, so the same build) without a hint about different builds.
int check_about_page(const Ctx& c, int depth_before) {
    QQuickWindow* about = about_window(c.window);
    CHECK(5133, about != nullptr, "About Kestic did not open");
    CHECK(5134, about != c.window, "About Kestic opened inside the main window");
    CHECK(5135, about->isVisible(), "About window not visible");
    CHECK_EQ(5136, about->title(), loc(c.lang, "About Kestic", "Über Kestic"), "About window title");
    auto* stack = c.window->property("pageStack").value<QObject*>();
    CHECK(5137, stack->property("depth").toInt() == depth_before, "About Kestic added a column");
    const QString version = qEnvironmentVariable("KESTIC_SMOKE_VERSION");
    const QString commit = qEnvironmentVariable("KESTIC_SMOKE_COMMIT");
    CHECK2(5138, !version.isEmpty(), !commit.isEmpty(), "KESTIC_SMOKE_VERSION and KESTIC_SMOKE_COMMIT must be set");
    wait_until([&] {
        finish_incubation(about);
        QQuickItem* row = lookup(c.window, "appBuildRow");
        return row && has_visible_text(row, version);
    }, 2000);
    QQuickItem* app_row = lookup(c.window, "appBuildRow");
    QQuickItem* daemon_row = lookup(c.window, "daemonBuildRow");
    CHECK2(5139, app_row, daemon_row, "build rows missing");
    CHECK(5140, has_visible_text(app_row, version), "GUI version not shown");
    CHECK(5141, has_visible_text(app_row, commit), "GUI commit not shown");
    CHECK(5142, has_visible_text(daemon_row, version), "background service version not shown");
    CHECK(5165, has_visible_text(daemon_row, commit), "background service commit not shown");
    QObject* hint = lookup<QObject>(c.window, "buildsDifferMessage");
    CHECK2(5166, hint, !hint->property("visible").toBool(), "hint about different builds shown for the same build");
    CHECK(5167, !has_visible_text(about->contentItem(), QStringLiteral("david@")), "author e-mail shown");
    return check_kirigami_texts_translated(c, about, 5170, 5171);
}

/// (a) The ☰ button is visible at the right end of the header and has an accessible name;
/// (b) a mouse click opens the menu with the four expected entries («Configure Kestic…»,
/// «Handbook», «Export Diagnostics…», and «About Kestic»); (c) a
/// click on «About Kestic» opens it in a window of its own; (d) Tab reaches the button, Space
/// opens the menu, the arrow keys reach «About Kestic» and Return opens it; (e) Escape closes
/// the open menu and the focus stays on the button; (f) Ctrl+Shift+, opens the settings while
/// the menu is closed; (g) Escape closes the About window and the focus returns to the button.
int scenario_main_menu(const Ctx& c) {
    QQuickWindow* w = c.window;
    QQuickItem* button = lookup(w, "mainMenuButton");
    QObject* menu = lookup<QObject>(w, "hamburgerMenu");
    CHECK2(12210, button, menu, "main menu button or menu missing");
    CHECK(12211, button->isVisible(), "(a) button not visible");
    CHECK2(12212, button->width() > 0.0, button->height() > 0.0, "(a) button has no size");
    const QPointF top_left = button->mapToScene(QPointF(0.0, 0.0));
    const qreal right_gap = w->width() - (top_left.x() + button->width());
    CHECK2(12213, right_gap >= 0.0, right_gap <= 24.0, "(a) button not at the right end of the window");
    auto* header = w->property("header").value<QQuickItem*>();
    CHECK(12214, header != nullptr, "window header missing");
    CHECK(12215, top_left.y() + button->height() <= header->mapToScene(QPointF(0.0, 0.0)).y() + header->height(),
          "(a) button not in the window header");
    CHECK_EQ(12216, accessible_name(button), loc(c.lang, "Main Menu", "Hauptmenü"), "(a) accessible name");

    // (f) before the menu was ever opened: its action carries the shortcut from the start.
    auto* settings = qobject_cast<QQuickWindow*>(lookup<QObject>(w, "settingsWindow"));
    CHECK2(5151, settings, !settings->isVisible(), "settings window missing or already open");
    w->requestActivate();
    wait_until([&] { return w->isActive(); }, 1000);
    send_key(w, Qt::Key_Comma, Qt::ControlModifier | Qt::ShiftModifier);
    CHECK(5152, wait_until([&] { return settings->isVisible(); }, 2000), "(f) Ctrl+Shift+, did not open the settings");
    settings->close();
    CHECK(5154, wait_until([&] { return !settings->isVisible(); }, 1000), "(f) settings window did not close");

    const int depth = w->property("pageStack").value<QObject*>()->property("depth").toInt();
    CHECK(12217, click_ui_item(w, button, "main menu button"), "(b) click on the button failed");
    CHECK(12218, wait_until([&] { return is_open(menu); }, 1000), "(b) menu did not open on click");
    CHECK_RC(check_menu_entries(c));
    CHECK_RC(shot(w, c.out_path, 5130));

    QQuickItem* about_item = lookup(w, "aboutKesticMenuItem");
    CHECK(5131, click_ui_item(w, about_item, "About Kestic"), "(c) click on About Kestic failed");
    CHECK(5132, wait_until([&] { return is_closed(menu); }, 1000), "(c) menu stayed open");
    CHECK_RC(check_about_page(c, depth));
    CHECK_RC(shot(about_window(w), sibling_shot(c, "about"), 5160));
    CHECK(5161, escape_about(w), "Escape did not close About Kestic");

    QQuickItem* focused = tab_to(w, "mainMenuButton", 60);
    CHECK(5143, focused == button, "(d) Tab does not reach the main menu button");
    CHECK(5144, press_until(w, Qt::Key_Space, [&] { return is_open(menu); }, 1000), "(d) Space did not open the menu");
    for (int i = 0; i < 4 && !about_item->hasActiveFocus(); ++i) {
        press_until(w, Qt::Key_Down, [&] { return about_item->hasActiveFocus(); }, 200);
    }
    CHECK(5145, about_item->hasActiveFocus(), "(d) arrow keys do not reach About Kestic");
    CHECK(5146, press_until(w, Qt::Key_Return, [&] { return is_closed(menu); }, 1000), "(d) menu stayed open after Return");
    CHECK(5147, about_window(w) != nullptr, "(d) Return did not open About Kestic");
    CHECK(5162, escape_about(w), "(g) Escape did not close About Kestic");
    CHECK(5163, wait_until([&] { return w->isActive(); }, 1000), "(g) main window not active again");
    CHECK(5164, button->hasActiveFocus(), "(g) focus did not return to the main menu button");

    CHECK(5149, press_until(w, Qt::Key_Space, [&] { return is_open(menu); }, 1000), "(e) Space did not open the menu");
    CHECK(5150, press_until(w, Qt::Key_Escape, [&] { return is_closed(menu); }, 1000), "(e) Escape did not close the menu");
    CHECK(5153, button->hasActiveFocus(), "(e) focus did not return to the main menu button");
    return 0;
}

/// Over the overview of a configured Kestic (three backups), (a) the overview shows the backups,
/// not the welcome screen, and (b) a click on ☰ opens the same static menu with its four entries.
int scenario_main_menu_configured(const Ctx& c) {
    QQuickWindow* w = c.window;
    QAbstractItemModel* backups = model_named(w, "backupsModel");
    CHECK(12219, backups != nullptr, "backupsModel missing");
    CHECK(12220, wait_until([&] { return backups->rowCount() == 3; }, 5000), "(a) expected three backups");
    QQuickItem* overview = lookup(w, "overviewContent");
    CHECK(12221, overview != nullptr, "(a) overviewContent missing");
    CHECK(12222, wait_until([&] { return overview->isVisible(); }, 3000), "(a) overview with backups not shown");
    QQuickItem* welcome = lookup(w, "welcomeView");
    CHECK2(12223, welcome != nullptr, !welcome->isVisible(), "(a) welcome screen shown");
    QQuickItem* button = lookup(w, "mainMenuButton");
    QObject* menu = lookup<QObject>(w, "hamburgerMenu");
    CHECK2(12224, button, menu, "main menu button or menu missing");
    CHECK(12225, click_ui_item(w, button, "main menu button"), "(b) click on the button failed");
    CHECK(12226, wait_until([&] { return is_open(menu); }, 1000), "(b) menu did not open on click");
    CHECK_RC(check_menu_entries(c));
    // quiet window: menu popup settle before screenshot
    wait_ms(200);
    CHECK_RC(shot(w, c.out_path, 12227));
    return 0;
}

/// Simulates a background service 9.9.9 at `commit` until `shown` holds (at most 3 s). Opening
/// the About window makes the main window inactive; the GUI reports that and fetches the real
/// state again, which may overwrite a value set only once.
bool simulate_daemon(const Ctx& c, const char* commit, const std::function<bool()>& shown) {
    return wait_until([&] {
        c.backend->setProperty("daemon_version", QStringLiteral("9.9.9"));
        c.backend->setProperty("daemon_build_commit", QString::fromLatin1(commit));
        return shown();
    }, 3000);
}

/// With a background service of another build: (a) the hint to reopen Kestic shows; (b) a
/// clean commit links to its GitHub page; (c) a `-dirty` commit shows as text without a link.
int scenario_about_builds_differ(const Ctx& c) {
    QQuickWindow* w = c.window;
    QMetaObject::invokeMethod(w, "openAboutPage");
    CHECK(12228, about_window(w) != nullptr, "About Kestic did not open");
    QObject* hint = lookup<QObject>(w, "buildsDifferMessage");
    QObject* link = lookup<QObject>(w, "daemonBuildRowCommitLink");
    QObject* text = lookup<QObject>(w, "daemonBuildRowCommitText");
    CHECK3(12229, hint, link, text, "hint, commit link or commit text missing");
    CHECK(12230, simulate_daemon(c, "0123abc", [&] { return hint->property("visible").toBool(); }),
          "(a) hint about different builds not shown");
    CHECK_EQ(12231, hint->property("text").toString(),
             loc(c.lang, "The background service runs another version. Close and reopen Kestic to load the new version.",
                 "Der Hintergrunddienst läuft in einer anderen Version. Kestic schließen und neu öffnen, um die neue Version zu laden."),
             "(a) hint text");
    CHECK(12232, link->property("visible").toBool(), "(b) clean commit without link");
    CHECK_EQ(12233, link->property("url").toString(), QStringLiteral("https://github.com/Swissbite/kestic/commit/0123abc"), "(b) commit link");
    CHECK(12234, !text->property("visible").toBool(), "(b) clean commit also shown as text");
    // The screenshot must show the simulated build too, so it is taken while it holds.
    QQuickWindow* about = about_window(w);
    // The hint slides open; it is open once its height is above zero and stays the same.
    auto* hint_item = qobject_cast<QQuickItem*>(hint);
    qreal last_height = -1.0;
    CHECK(12235, simulate_daemon(c, "0123abc", [&] {
        const qreal height = hint_item->height();
        const bool opened = hint_item->isVisible() && height > 0.0 && height == last_height;
        last_height = height;
        return opened && save_screenshot(about, c.out_path) && hint_item->isVisible();
    }), "screenshot with the hint failed");

    CHECK(12236, simulate_daemon(c, "0123abc-dirty", [&] { return !link->property("visible").toBool(); }),
          "(c) dirty commit with link");
    CHECK(12237, text->property("visible").toBool(), "(c) dirty commit not shown");
    CHECK_EQ(12238, text->property("text").toString(), QStringLiteral("0123abc-dirty"), "(c) dirty commit text");
    return 0;
}

/// Started with `--show-about` (from the tray), Kestic opens the «About Kestic» window, in
/// German with Kirigami's own texts in German.
int scenario_show_about_on_start(const Ctx& c) {
    QQuickWindow* about = about_window(c.window);
    CHECK(12239, about != nullptr, "About Kestic not open after the start");
    CHECK(12240, about != c.window, "About Kestic opened inside the main window");
    wait_until([&] {
        finish_incubation(about);
        return has_visible_text(about->contentItem(),
            c.lang == QLatin1String("de") ? QStringLiteral("kompiliert gegen") : QStringLiteral("Kestic"));
    }, 2000);
    CHECK_RC(check_kirigami_texts_translated(c, about, 12241, 12242));
    // AC-M6-52-1 (a): About Kestic explains the name in shortDescription (below title) and keeps
    // only the independent-project affiliation notice under Copyright in the window language.
    const QString desc_prefix = loc(
        c.lang,
        "Encrypted backup manager for Plasma powered by restic",
        "Verschlüsselte Backup-Verwaltung für Plasma auf Basis von restic");
    const QString name_text = loc(
        c.lang,
        "The name combines KDE and restic.",
        "Der Name verbindet KDE und restic.");
    const QString affiliation_text = loc(
        c.lang,
        "Kestic is an independent project and is not affiliated with KDE e.V. or the restic project.",
        "Kestic ist ein unabhängiges Projekt und steht in keiner offiziellen Verbindung zu KDE e.V. oder dem restic-Projekt.");
    QQuickItem* short_desc_item = nullptr;
    QQuickItem* affiliation_item = nullptr;
    CHECK(65201, wait_until([&] {
        finish_incubation(about);
        short_desc_item = find_visible_item_by_text(about->contentItem(), { name_text }, false);
        affiliation_item = find_visible_item_by_text(about->contentItem(), { affiliation_text }, false);
        return short_desc_item != nullptr && affiliation_item != nullptr;
    }, 2000), "(AC-M6-52-1) About Kestic does not show separate name and affiliation texts in window language");
    const QString short_desc_actual = short_desc_item->property("text").toString();
    const QString affiliation_actual = affiliation_item->property("text").toString();
    CHECK2(65202, short_desc_actual.contains(desc_prefix), !short_desc_actual.contains(affiliation_text),
        "(AC-M6-52-1) shortDescription must combine description + name sentence without affiliation text");
    CHECK3(65203, affiliation_item != short_desc_item, affiliation_actual == affiliation_text,
        !affiliation_actual.contains(name_text),
        "(AC-M6-52-1) Copyright otherText must contain only the affiliation notice");
    CHECK_RC(shot(about, c.out_path, 12243));
    return 0;
}

QStringList read_url_log(const QString& log_path) {
    QFile f(log_path);
    if (!f.open(QIODevice::ReadOnly | QIODevice::Text)) {
        return {};
    }
    QStringList lines;
    while (!f.atEnd()) {
        const QString line = QString::fromUtf8(f.readLine()).trimmed();
        if (!line.isEmpty()) {
            lines.append(line);
        }
    }
    return lines;
}

/// AC-M6-13-3: (a) Main Menu «Handbook» and F1 open the resolved URL (offline HTML or web
/// fallback); (b) F1 works the same on every tab, settings/about windows, and wizard; (c) without
/// a browser (`KESTIC_SMOKE_URL_FAIL=1`), the fallback dialog shows the URL to copy in the active
/// window and never stacks on top of an already-open modal dialog.
int scenario_handbook_f1(const Ctx& c) {
    QQuickWindow* w = c.window;
    const QString log_path = qEnvironmentVariable("KESTIC_SMOKE_URL_LOG");
    const QString expected_url = qEnvironmentVariable("KESTIC_SMOKE_EXPECTED_URL");
    const bool fail_mode = qEnvironmentVariable("KESTIC_SMOKE_URL_FAIL") == QLatin1String("1");
    CHECK3(18050, !log_path.isEmpty(), !expected_url.isEmpty(), true,
           "KESTIC_SMOKE_URL_LOG and KESTIC_SMOKE_EXPECTED_URL must be set");

    if (fail_mode) {
        w->requestActivate();
        wait_until([&] { return w->isActive(); }, 1000);
        send_key(w, Qt::Key_F1);
        QObject* dlg = lookup<QObject>(w, "handbookUrlDialog");
        CHECK(18051, dlg != nullptr, "(c) handbookUrlDialog missing");
        CHECK(18052, wait_until([&] { return dlg->property("opened").toBool(); }, 2000),
              "(c) handbookUrlDialog did not open on F1 without browser");
        QQuickItem* area = lookup(w, "handbookUrlTextArea");
        CHECK(18053, area != nullptr, "(c) handbookUrlTextArea missing");
        CHECK_EQ(18054, area->property("text").toString(), expected_url, "(c) shown URL");
        CHECK_RC(shot(w, c.out_path, 18055));
        QObject* copy_action = lookup<QObject>(w, "handbookUrlCopyAction");
        CHECK(18056, copy_action != nullptr, "(c) handbookUrlCopyAction missing");
        CHECK(18057, QMetaObject::invokeMethod(copy_action, "trigger"), "(c) copy action trigger failed");
        CHECK_EQ(18058, QGuiApplication::clipboard()->text(), expected_url, "(c) clipboard URL");
        CHECK(18059, press_until(w, Qt::Key_Escape, [&] { return !dlg->property("opened").toBool(); }, 1000),
              "(c) Escape did not close handbookUrlDialog");

        // Never stack handbookUrlDialog on top of an already-open modal dialog.
        QObject* quit_dlg = lookup<QObject>(w, "quitConfirmDialog");
        CHECK(18093, quit_dlg != nullptr, "(c) quitConfirmDialog missing");
        QMetaObject::invokeMethod(quit_dlg, "open");
        CHECK(18094, wait_until([&] { return quit_dlg->property("opened").toBool(); }, 1000),
              "(c) quitConfirmDialog did not open");
        QGuiApplication::clipboard()->clear();
        send_key(w, Qt::Key_F1);
        CHECK(18095, wait_until([&] { return QGuiApplication::clipboard()->text() == expected_url; }, 2000),
              "(c) F1 over modal dialog did not copy fallback URL");
        CHECK(18096, !dlg->property("opened").toBool(),
              "(c) handbookUrlDialog stacked on top of open modal dialog");
        CHECK(18097, press_until(w, Qt::Key_Escape, [&] { return !quit_dlg->property("opened").toBool(); }, 1000),
              "(c) Escape did not close quitConfirmDialog");

        // F1 without browser inside Settings window opens settingsHandbookUrlDialog.
        auto* settings = qobject_cast<QQuickWindow*>(lookup<QObject>(w, "settingsWindow"));
        CHECK(18098, settings != nullptr, "settingsWindow missing");
        send_key(w, Qt::Key_Comma, Qt::ControlModifier | Qt::ShiftModifier);
        CHECK(18099, wait_until([&] { return settings->isVisible(); }, 2000), "(c) settings did not open");
        finish_incubation(settings);
        settings->requestActivate();
        wait_until([&] { return settings->isActive(); }, 1000);
        send_key(settings, Qt::Key_F1);
        QObject* settings_dlg = lookup<QObject>(settings, "settingsHandbookUrlDialog");
        CHECK(18100, settings_dlg != nullptr && wait_until([&] { return settings_dlg->property("opened").toBool(); }, 2000),
              "(c) settingsHandbookUrlDialog did not open on F1");
        QQuickItem* settings_area = lookup(settings, "settingsHandbookUrlTextArea");
        CHECK(18101, settings_area != nullptr, "(c) settingsHandbookUrlTextArea missing");
        CHECK_EQ(18102, settings_area->property("text").toString(), expected_url, "(c) settings URL");
        CHECK(18103, press_until(settings, Qt::Key_Escape, [&] { return !settings_dlg->property("opened").toBool(); }, 1000),
              "(c) Escape did not close settingsHandbookUrlDialog");

        // Never stack settingsHandbookUrlDialog on top of resticSourceDialog.
        QObject* restic_src_dlg = lookup<QObject>(settings, "resticSourceDialog");
        CHECK(18135, restic_src_dlg != nullptr, "(c) resticSourceDialog missing");
        QMetaObject::invokeMethod(restic_src_dlg, "open");
        CHECK(18136, wait_until([&] { return restic_src_dlg->property("opened").toBool(); }, 1000),
              "(c) resticSourceDialog did not open");
        QGuiApplication::clipboard()->clear();
        send_key(settings, Qt::Key_F1);
        CHECK(18137, wait_until([&] { return QGuiApplication::clipboard()->text() == expected_url; }, 2000),
              "(c) F1 over resticSourceDialog did not copy fallback URL");
        CHECK(18138, !settings_dlg->property("opened").toBool(),
              "(c) settingsHandbookUrlDialog stacked on top of resticSourceDialog");
        CHECK(18139, press_until(settings, Qt::Key_Escape, [&] { return !restic_src_dlg->property("opened").toBool(); }, 1000),
              "(c) Escape did not close resticSourceDialog");

        settings->close();
        CHECK(18104, wait_until([&] { return !settings->isVisible(); }, 1000), "(c) settings did not close");
        finish_incubation(w);

        // F1 without browser inside About window opens aboutHandbookUrlDialog.
        QMetaObject::invokeMethod(w, "openAboutPage");
        QQuickWindow* about = about_window(w);
        CHECK(18105, about != nullptr, "(c) aboutWindow did not open");
        finish_incubation(about);
        about->requestActivate();
        wait_until([&] { return about->isActive(); }, 1000);
        send_key(about, Qt::Key_F1);
        QObject* about_dlg = lookup<QObject>(about, "aboutHandbookUrlDialog");
        CHECK(18106, about_dlg != nullptr && wait_until([&] { return about_dlg->property("opened").toBool(); }, 2000),
              "(c) aboutHandbookUrlDialog did not open on F1");
        QQuickItem* about_area = lookup(about, "aboutHandbookUrlTextArea");
        CHECK(18107, about_area != nullptr, "(c) aboutHandbookUrlTextArea missing");
        CHECK_EQ(18108, about_area->property("text").toString(), expected_url, "(c) about URL");
        CHECK(18109, press_until(about, Qt::Key_Escape, [&] { return !about_dlg->property("opened").toBool() && !about_dlg->property("visible").toBool(); }, 2000),
              "(c) Escape did not close aboutHandbookUrlDialog");
        about->requestActivate();
        wait_until([&] { return about->isActive(); }, 1000);
        CHECK(18110, escape_about(w), "(c) Escape did not close aboutWindow");
        finish_incubation(w);
        return 0;
    }

    int expected_count = read_url_log(log_path).size();
    QQuickItem* button = lookup(w, "mainMenuButton");
    QObject* menu = lookup<QObject>(w, "hamburgerMenu");
    CHECK2(18060, button, menu, "main menu button or menu missing");
    CHECK(18061, click_ui_item(w, button, "main menu button"), "(a) click main menu failed");
    CHECK(18062, wait_until([&] { return is_open(menu); }, 1000), "(a) menu did not open");
    QQuickItem* handbook_item = lookup(w, "handbookMenuItem");
    CHECK(18063, click_ui_item(w, handbook_item, "Handbook"), "(a) click Handbook failed");
    CHECK(18133, wait_until([&] { return is_closed(menu); }, 1000), "(a) menu did not close");
    expected_count += 1;
    CHECK(18064, wait_until([&] { return read_url_log(log_path).size() == expected_count; }, 2000),
          "(a) Handbook menu item did not open URL");
    CHECK_EQ(18065, read_url_log(log_path).constLast(), expected_url, "(a) Handbook menu URL");

    // (b) F1 on all 5 tabs (Overview=0, Restore=4, Backups=1, Destinations=2, History=3),
    // Settings window, About window, and New Backup Wizard.
    w->requestActivate();
    wait_until([&] { return w->isActive(); }, 1000);
    struct TabStep { int key_num; int active_tab; };
    const TabStep tabs[] = { { 1, 0 }, { 2, 4 }, { 3, 1 }, { 4, 2 }, { 5, 3 } };
    for (const TabStep& step : tabs) {
        send_key(w, static_cast<Qt::Key>(Qt::Key_0 + step.key_num), Qt::AltModifier);
        CHECK(18076, wait_until([&] { return w->property("activeTab").toInt() == step.active_tab; }, 2000),
              "(b) Alt+N did not switch to expected tab");
        finish_incubation(w);
        send_key(w, Qt::Key_F1);
        expected_count += 1;
        CHECK(18066, wait_until([&] { return read_url_log(log_path).size() == expected_count; }, 2000),
              "(b) F1 did not trigger on tab");
        CHECK_EQ(18067, read_url_log(log_path).constLast(), expected_url, "(b) F1 tab URL");
    }

    // Settings window
    auto* settings = qobject_cast<QQuickWindow*>(lookup<QObject>(w, "settingsWindow"));
    CHECK(18068, settings != nullptr, "settingsWindow missing");
    send_key(w, Qt::Key_Comma, Qt::ControlModifier | Qt::ShiftModifier);
    CHECK(18069, wait_until([&] { return settings->isVisible(); }, 2000), "(b) settings did not open");
    finish_incubation(settings);
    settings->requestActivate();
    wait_until([&] { return settings->isActive(); }, 1000);
    send_key(settings, Qt::Key_F1);
    expected_count += 1;
    CHECK(18070, wait_until([&] { return read_url_log(log_path).size() == expected_count; }, 2000),
          "(b) F1 did not trigger in Settings window");
    CHECK_EQ(18071, read_url_log(log_path).constLast(), expected_url, "(b) F1 Settings URL");
    settings->close();
    CHECK(18072, wait_until([&] { return !settings->isVisible(); }, 1000), "(b) settings did not close");
    finish_incubation(w);

    // About window
    w->requestActivate();
    wait_until([&] { return w->isActive(); }, 1000);
    QMetaObject::invokeMethod(w, "openAboutPage");
    QQuickWindow* about = about_window(w);
    CHECK(18077, about != nullptr, "(b) aboutWindow did not open");
    finish_incubation(about);
    about->requestActivate();
    wait_until([&] { return about->isActive(); }, 1000);
    send_key(about, Qt::Key_F1);
    expected_count += 1;
    CHECK(18078, wait_until([&] { return read_url_log(log_path).size() == expected_count; }, 2000),
          "(b) F1 did not trigger in About window");
    CHECK_EQ(18079, read_url_log(log_path).constLast(), expected_url, "(b) F1 About URL");
    CHECK(18111, escape_about(w), "(b) Escape did not close About window");
    finish_incubation(w);

    // New Backup Wizard
    w->requestActivate();
    wait_until([&] { return w->isActive(); }, 1000);
    send_key(w, Qt::Key_N, Qt::ControlModifier);
    CHECK(18073, wait_until([&] { return w->property("inWizardLayer").toBool(); }, 2000),
          "(b) New Backup Wizard did not open");
    finish_incubation(w);
    send_key(w, Qt::Key_F1);
    expected_count += 1;
    CHECK(18074, wait_until([&] { return read_url_log(log_path).size() == expected_count; }, 2000),
          "(b) F1 did not trigger in New Backup Wizard");
    CHECK_EQ(18075, read_url_log(log_path).constLast(), expected_url, "(b) F1 Wizard URL");
    finish_incubation(w);
    CHECK_RC(shot(w, c.out_path, 18112));
    finish_incubation(w);
    return 0;
}

/// AC-M6-13-5 (c): Error banners on RunDetailPage, BackupDetailPage (Error + Exit 3 Warning),
/// and DestinationDetailsForm (AddDestinationWizard) open the matching troubleshooting anchor or
/// custom-certificate guide via their UI Help actions.
int scenario_error_help_actions(const Ctx& c) {
    QQuickWindow* w = c.window;
    const QString log_path = qEnvironmentVariable("KESTIC_SMOKE_URL_LOG");
    const QString expected_base = qEnvironmentVariable("KESTIC_SMOKE_EXPECTED_BASE");
    CHECK2(18080, !log_path.isEmpty(), !expected_base.isEmpty(),
           "KESTIC_SMOKE_URL_LOG and KESTIC_SMOKE_EXPECTED_BASE must be set");

    const QString expected_incomplete = expected_base + QStringLiteral("troubleshooting/#incomplete_snapshot");
    const QString expected_cert = expected_base + QStringLiteral("guides/custom-certificate/");
    const QString expected_unreachable = expected_base + QStringLiteral("troubleshooting/#destination_unreachable");
    int expected_count = read_url_log(log_path).size();

    if (qEnvironmentVariable("KESTIC_SMOKE_URL_FAIL") != QLatin1String("1")) {
    // 1. RunDetailPage help action (AC-M6-11-1: Exit 3 incomplete_snapshot, latest run)
    QAbstractItemModel* runs = model_named(w, "runsModel");
    CHECK(18081, runs != nullptr && wait_until([&] { return runs->rowCount() >= 2; }, 5000),
          "runsModel missing runs");
    send_key(w, Qt::Key_5, Qt::AltModifier);
    CHECK(18134, wait_until([&] { return w->property("activeTab").toInt() == 3; }, 2000),
          "Alt+5 did not switch to History");
    QObject* run_help = nullptr;
    CHECK(18082, wait_until([&] {
        run_help = lookup<QObject>(w, "runHelpAction");
        return run_help != nullptr && run_help->property("visible").toBool();
    }, 5000), "runHelpAction not visible on RunDetailPage");
    CHECK(18083, QMetaObject::invokeMethod(run_help, "trigger"), "trigger runHelpAction failed");
    expected_count += 1;
    CHECK(18084, wait_until([&] { return read_url_log(log_path).size() == expected_count; }, 2000),
          "runHelpAction did not log URL");
    CHECK_EQ(18085, read_url_log(log_path).constLast(), expected_incomplete, "runHelpAction URL");

    // 2. BackupDetailPage help action for Exit 3 Warning AND CertificateUntrusted (AC-M6-11-4)
    send_key(w, Qt::Key_3, Qt::AltModifier);
    CHECK(18113, wait_until([&] { return w->property("activeTab").toInt() == 1; }, 2000),
          "Alt+3 did not switch to Backups");
    QObject* backup_help = nullptr;
    CHECK(18086, wait_until([&] {
        backup_help = lookup<QObject>(w, "backupHelpAction");
        return backup_help != nullptr && backup_help->property("visible").toBool();
    }, 5000), "backupHelpAction not visible on BackupDetailPage");
    CHECK(18087, QMetaObject::invokeMethod(backup_help, "trigger"), "trigger backupHelpAction failed");
    expected_count += 1;
    CHECK(18088, wait_until([&] { return read_url_log(log_path).size() == expected_count; }, 2000),
          "backupHelpAction did not log URL");
    QQuickItem* backups_list = lookup(w, "backupsListView");
    CHECK(18114, backups_list != nullptr, "backupsListView missing");
    QList<QQuickItem*> backup_rows;
    CHECK(18129, wait_until([&] {
        backup_rows.clear();
        if (auto* content = backups_list->property("contentItem").value<QQuickItem*>()) {
            const auto children = content->childItems();
            for (QQuickItem* child : children) {
                if (child->objectName() == QLatin1String("backupListItem") && child->isVisible()) {
                    backup_rows.append(child);
                }
            }
        }
        return backup_rows.size() >= 2;
    }, 5000), "expected at least 2 backup rows");
    const QString first_url = read_url_log(log_path).constLast();
    CHECK(18130, click_ui_item(w, backup_rows.at(1), "second backup row"), "click second backup row failed");
    expected_count += 1;
    CHECK(18115, wait_until([&] {
        backup_help = lookup<QObject>(w, "backupHelpAction");
        return backup_help != nullptr && backup_help->property("visible").toBool();
    }, 5000), "second backupHelpAction not visible");
    CHECK(18116, QMetaObject::invokeMethod(backup_help, "trigger"), "trigger second backupHelpAction failed");
    CHECK(18117, wait_until([&] { return read_url_log(log_path).size() == expected_count; }, 2000),
          "second backupHelpAction did not log URL");
    const QString second_url = read_url_log(log_path).constLast();
    const bool saw_both = (first_url == expected_cert && second_url == expected_incomplete)
        || (first_url == expected_incomplete && second_url == expected_cert);
    CHECK(18089, saw_both, "BackupDetailPage did not open both custom-certificate and #incomplete_snapshot");
    }

    // 3. DestinationDetailsForm HelpAction via AddDestinationWizard connection test failure
    send_key(w, Qt::Key_4, Qt::AltModifier);
    CHECK(18118, wait_until([&] { return w->property("activeTab").toInt() == 2; }, 2000),
          "Alt+4 did not switch to Destinations");
    QObject* add_dest_action = lookup<QObject>(w, "addDestinationHeaderAction");
    CHECK(18119, add_dest_action != nullptr, "addDestinationHeaderAction missing");
    CHECK(18120, QMetaObject::invokeMethod(add_dest_action, "trigger"), "trigger addDestinationHeaderAction failed");
    CHECK(18121, wait_until([&] { return w->property("inWizardLayer").toBool(); }, 2000),
          "AddDestinationWizard did not open");
    QQuickItem* rest_card = nullptr;
    CHECK(18122, wait_until([&] {
        return (rest_card = lookup(w, "wizDestTypeCard_rest")) != nullptr && rest_card->isVisible();
    }, 3000), "wizDestTypeCard_rest card missing");
    CHECK(18123, click_ui_item(w, rest_card, "REST Server"), "click rest card failed");
    QQuickItem* next_btn = lookup(w, "wizDestNextButton");
    CHECK(18131, wait_until([&] { return next_btn != nullptr && next_btn->isEnabled(); }, 2000),
          "wizDestNextButton not enabled");
    CHECK(18132, click_ui_item(w, next_btn, "Next"), "click wizDestNextButton failed");
    QQuickItem* loc_field = nullptr;
    CHECK(18124, wait_until([&] {
        loc_field = lookup(w, "wizDestLocationField");
        return loc_field != nullptr && loc_field->isVisible();
    }, 3000), "wizDestLocationField not visible");
    loc_field->setProperty("text", QStringLiteral("https://127.0.0.1:1"));
    QQuickItem* test_btn = lookup(w, "wizDestTestButton");
    CHECK(18125, test_btn != nullptr, "wizDestTestButton missing");
    CHECK(18126, click_ui_item(w, test_btn, "Test Connection"), "click Test Connection failed");
    QObject* form_help = nullptr;
    CHECK(18090, wait_until([&] {
        form_help = lookup<QObject>(w, "wizDestHelpAction");
        return form_help != nullptr && form_help->property("visible").toBool();
    }, 10000), "wizDestHelpAction not visible after failed connection test");
    CHECK(18091, QMetaObject::invokeMethod(form_help, "trigger"), "trigger wizDestHelpAction failed");
    if (qEnvironmentVariable("KESTIC_SMOKE_URL_FAIL") == QLatin1String("1")) {
        QObject* dlg = lookup<QObject>(w, "handbookUrlDialog");
        CHECK(18140, dlg != nullptr && wait_until([&] { return dlg->property("opened").toBool(); }, 2000),
              "wizDestHelpAction without browser did not open handbookUrlDialog");
        QQuickItem* area = lookup(w, "handbookUrlTextArea");
        CHECK(18141, area != nullptr, "handbookUrlTextArea missing after wizDestHelpAction");
        CHECK_EQ(18142, area->property("text").toString(), expected_unreachable, "wizDestHelpAction fallback URL");
        CHECK_RC(shot(w, c.out_path, 18144));
        CHECK(18143, press_until(w, Qt::Key_Escape, [&] { return !dlg->property("opened").toBool(); }, 1000),
              "Escape did not close handbookUrlDialog after wizDestHelpAction");
        return 0;
    }
    expected_count += 1;
    CHECK(18092, wait_until([&] { return read_url_log(log_path).size() == expected_count; }, 2000),
          "addDestHelpAction did not log URL");
    CHECK_EQ(18127, read_url_log(log_path).constLast(), expected_unreachable,
             "addDestHelpAction URL");
    CHECK_RC(shot(w, c.out_path, 18128));
    return 0;
}

/// Opens Export Diagnostics… from ☰, verifies async report load, saves to `KESTIC_SMOKE_DIAG_OUT`
/// (with `<b>diag</b> & test`), checks `LiteralMessage` HTML escaping, refuses overwrite of
/// `KESTIC_SMOKE_DIAG_EXISTS`, and returns focus to `mainMenuButton` on Escape.
int scenario_diagnostic_export(const Ctx& c) {
    QQuickWindow* w = c.window;
    const QString diag_out = qEnvironmentVariable("KESTIC_SMOKE_DIAG_OUT");
    const QString diag_exists = qEnvironmentVariable("KESTIC_SMOKE_DIAG_EXISTS");
    CHECK2(173009, !diag_out.isEmpty(), !diag_exists.isEmpty(),
           "KESTIC_SMOKE_DIAG_OUT and KESTIC_SMOKE_DIAG_EXISTS must be set");

    QQuickItem* button = lookup(w, "mainMenuButton");
    QObject* menu = lookup<QObject>(w, "hamburgerMenu");
    CHECK2(173010, button, menu, "main menu button or menu missing");
    CHECK(173011, click_ui_item(w, button, "main menu button"), "click on main menu button failed");
    CHECK(173012, wait_until([&] { return is_open(menu); }, 1000), "main menu did not open");

    QQuickItem* export_item = lookup(w, "exportDiagnosticsMenuItem");
    CHECK(173013, export_item != nullptr, "exportDiagnosticsMenuItem missing");
    CHECK(173014, click_ui_item(w, export_item, "Export Diagnostics…"), "click on Export Diagnostics… failed");

    QObject* dlg = lookup<QObject>(w, "diagnosticExportDialog");
    CHECK(173015, dlg != nullptr, "diagnosticExportDialog missing");
    CHECK(173016, wait_until([&] { return is_open(dlg); }, 2000), "diagnosticExportDialog did not open");
    CHECK(173017, wait_until([&] {
        return !dlg->property("loading").toBool() && !dlg->property("reportText").toString().isEmpty();
    }, 5000), "diagnostic report did not finish loading");

    const QString filename = dlg->property("suggestedFilename").toString();
    CHECK2(173018, filename.startsWith(QLatin1String("kestic-diagnostics-")),
           filename.endsWith(QLatin1String(".txt")), "suggestedFilename format invalid");

    // Save to path containing HTML metacharacters and `&` to verify V-06 LiteralMessage rendering.
    CHECK(173020, QMetaObject::invokeMethod(dlg, "saveTo", Q_ARG(QVariant, QUrl::fromLocalFile(diag_out).toString())),
          "saveTo invocation failed");
    QObject* status = lookup<QObject>(w, "diagnosticExportStatusMessage");
    CHECK2(173021, status != nullptr, wait_until([&] { return status->property("visible").toBool(); }, 2000),
           "saved status message did not become visible");
    CHECK(173022, status->property("plainText").toString().contains(QStringLiteral("<b>diag & test.txt")),
          qPrintable(QStringLiteral("saved status message missing literal special characters: '%1'").arg(status->property("plainText").toString())));
    CHECK(173023, status->property("text").toString().contains(QStringLiteral("&lt;b&gt;diag &amp; test.txt")),
          "LiteralMessage did not HTML-escape saved path");
    finish_incubation(w);
    // quiet window: status message settle before screenshot
    wait_ms(200);
    CHECK_RC(shot(w, c.out_path, 173019));

    // Existing file must be refused and report an error without clearing or overwriting.
    CHECK(173024, QMetaObject::invokeMethod(dlg, "saveTo", Q_ARG(QVariant, QUrl::fromLocalFile(diag_exists).toString())),
          "second saveTo invocation failed");
    CHECK(173025, !dlg->property("saveError").toString().isEmpty(), "overwrite refusal did not set saveError");
    CHECK(173026, dlg->property("savedMessage").toString().isEmpty(), "overwrite refusal kept savedMessage");

    CHECK(173027, press_until(w, Qt::Key_Escape, [&] { return is_closed(dlg); }, 2000),
          "Escape did not close diagnosticExportDialog");
    CHECK(173028, wait_until([&] { return button->hasActiveFocus(); }, 1000),
          "focus did not return to mainMenuButton after Escape");
    return 0;
}

/// Opens Export Diagnostics… while the daemon delays its answer, closes via Escape mid-call,
/// and verifies the delayed answer arrives later without reopening or writing anything.
int scenario_diagnostic_export_cancel(const Ctx& c) {
    QQuickWindow* w = c.window;
    QQuickItem* button = lookup(w, "mainMenuButton");
    QObject* menu = lookup<QObject>(w, "hamburgerMenu");
    CHECK2(173030, button, menu, "main menu button or menu missing");
    CHECK(173031, click_ui_item(w, button, "main menu button"), "click on main menu button failed");
    CHECK(173032, wait_until([&] { return is_open(menu); }, 1000), "main menu did not open");

    QQuickItem* export_item = lookup(w, "exportDiagnosticsMenuItem");
    CHECK(173033, export_item != nullptr && click_ui_item(w, export_item, "Export Diagnostics…"),
          "click on Export Diagnostics… failed");

    QObject* dlg = lookup<QObject>(w, "diagnosticExportDialog");
    CHECK2(173034, dlg != nullptr, wait_until([&] { return is_open(dlg); }, 2000),
           "diagnosticExportDialog did not open");
    CHECK2(173035, dlg->property("loading").toBool(), dlg->property("reportText").toString().isEmpty(),
           "dialog was not still loading while daemon delayed ExportDiagnostics");

    CHECK(173036, press_until(w, Qt::Key_Escape, [&] { return is_closed(dlg); }, 2000),
          "Escape did not close diagnosticExportDialog mid-call");
    CHECK(173037, wait_until([&] { return button->hasActiveFocus(); }, 1000),
          "focus did not return to mainMenuButton");

    // quiet window: let the delayed daemon response finish and deliver over DaemonAnswer.
    wait_ms(1200);
    CHECK2(173038, is_closed(dlg), !dlg->property("loading").toBool(),
           "dialog reopened or stayed loading after late reply");
    CHECK2(173039, dlg->property("reportText").toString().isEmpty(), dlg->property("fetchError").toString().isEmpty(),
           "forgotten ExportDiagnostics reply mutated closed dialog state");
    CHECK_RC(shot(w, c.out_path, 173040));
    return 0;
}

} // namespace

int run_main_menu_scenario(const m3::Ctx& ctx, const QString& scen, bool* handled) {
    static const NamedScenario<int (*)(const Ctx&)> kScenarios[] = {
        { "m3-main-menu", scenario_main_menu },
        { "m3-main-menu-configured", scenario_main_menu_configured },
        { "m3-about-builds-differ", scenario_about_builds_differ },
        { "m3-show-about-on-start", scenario_show_about_on_start },
        { "m3-handbook-f1", scenario_handbook_f1 },
        { "m3-error-help-actions", scenario_error_help_actions },
        { "m7-diagnostic-export", scenario_diagnostic_export },
        { "m7-diagnostic-export-cancel", scenario_diagnostic_export_cancel },
    };
    if (auto* fn = find_scenario(kScenarios, scen)) {
        *handled = true;
        return fn(ctx);
    }
    *handled = false;
    return 0;
}

} // namespace kestic::smoke
