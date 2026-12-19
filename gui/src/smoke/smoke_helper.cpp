// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_helper.h"
#include "src/smoke/smoke_common.h"

#include <QCoreApplication>
#include <QDir>
#include <QElapsedTimer>
#include <QEventLoop>
#include <QFileInfo>
#include <QGuiApplication>
#include <QImage>
#include <QKeyEvent>
#include <QMetaObject>
#include <QMetaProperty>
#include <QMouseEvent>
#include <QPointer>
#include <QQmlComponent>
#include <QQmlContext>
#include <QQmlEngine>
#include <QQmlError>
#include <QQmlExpression>
#include <QQmlIncubationController>
#include <QQmlListReference>
#include <QQuickItem>
#include <QQuickWindow>
#include <QStringList>
#include <QTimer>
#include <QUrl>
#include <QVariant>
#include <algorithm>
#include <chrono>
#include <cstdio>
#include <memory>
#include <qtestkeyboard.h>
#include <qtestmouse.h>


namespace kestic::smoke {

using namespace std::chrono_literals;

// The window point of `scene` for QTest, inside `window`: rounding may reach its width or height,
// where QTest warns. QTest sends an event at (0,0) to the middle of the window instead, so that
// point moves by one pixel.
QPoint window_point(const QWindow* window, QPointF scene) {
    const QPoint point(
        qBound(0, qRound(scene.x()), qMax(0, window->width() - 1)),
        qBound(0, qRound(scene.y()), qMax(0, window->height() - 1)));
    return point.isNull() ? QPoint(1, 1) : point;
}

void collect_visual_descendants(QQuickItem* root, QList<QQuickItem*>& out) {
    if (!root) {
        return;
    }
    const QList<QQuickItem*> children = root->childItems();
    for (QQuickItem* child : children) {
        out.append(child);
        collect_visual_descendants(child, out);
    }
}

QQuickItem* find_visual_item(QQuickWindow* window, const QString& object_name) {
    if (!window) {
        return nullptr;
    }
    QList<QQuickItem*> items;
    collect_visual_descendants(window->contentItem(), items);
    for (QQuickItem* it : std::as_const(items)) {
        if (it->objectName() == object_name && it->isVisible()) {
            return it;
        }
    }
    for (QQuickItem* it : std::as_const(items)) {
        if (it->objectName() == object_name) {
            return it;
        }
    }
    return nullptr;
}

QQuickItem* action_button(QQuickWindow* window, const QString& action_name) {
    if (!window) {
        return nullptr;
    }
    QList<QQuickItem*> items;
    collect_visual_descendants(window->contentItem(), items);
    for (QQuickItem* it : std::as_const(items)) {
        auto* act = it->property("action").value<QObject*>();
        if (act && act->objectName() == action_name && it->isVisible() && it->width() > 0.0
            && it->inherits("QQuickAbstractButton")) {
            return it;
        }
    }
    return nullptr;
}

void collect_all_qobjects(QObject* root, QList<QObject*>& out) {
    if (!root) {
        return;
    }
    out.append(root);
    for (QObject* child : root->children()) {
        collect_all_qobjects(child, out);
    }
}

bool verify_tab_bar_labels(
    QQuickItem* nav_bar,
    int expected_tabs,
    const QStringList& required_labels
) {
    QList<QQuickItem*> items;
    collect_visual_descendants(nav_bar, items);
    int checked_labels = 0;
    QStringList seen_labels;
    for (QQuickItem* item : std::as_const(items)) {
        const QVariant truncated_var = item->property("truncated");
        const QVariant text_var = item->property("text");
        if (!truncated_var.isValid() || !text_var.isValid()) {
            continue;
        }
        const QString text = text_var.toString();
        if (text.isEmpty() || !item->isVisible()) {
            continue;
        }
        checked_labels += 1;
        seen_labels << text;
        if (truncated_var.toBool()) {
            std::fprintf(
                stderr,
                "QML smoke failed: tab label %s is truncated at width=%f\n",
                qPrintable(text),
                item->width()
            );
            return false;
        }
        if (item->property("lineCount").toInt() > 1) {
            std::fprintf(
                stderr,
                "QML smoke failed: tab label %s breaks onto %d lines at width=%f\n",
                qPrintable(text),
                item->property("lineCount").toInt(),
                item->width()
            );
            return false;
        }
    }
    if (checked_labels < expected_tabs) {
        std::fprintf(
            stderr,
            "QML smoke failed: expected at least %d visible tab labels, checked %d\n",
            expected_tabs,
            checked_labels
        );
        return false;
    }
    for (const QString& req : required_labels) {
        if (!seen_labels.contains(req)) {
            std::fprintf(
                stderr,
                "QML smoke failed: expected localized tab label '%s', saw [%s]\n",
                qPrintable(req),
                qPrintable(seen_labels.join(QStringLiteral(", ")))
            );
            return false;
        }
    }
    return true;
}

namespace {

// Kirigami's page row moves and crossfades pages in the narrow layout; a screenshot taken
// meanwhile shows the page below shining through the new one.
bool page_rows_moving(QQuickWindow* window) {
    QList<QQuickItem*> items;
    collect_visual_descendants(window->contentItem(), items);
    for (QQuickItem* it : std::as_const(items)) {
        const QVariant moving = it->property("moving");
        if (moving.isValid() && moving.toBool()
            && QString::fromLatin1(it->metaObject()->className()).contains(QLatin1String("ColumnView"))) {
            return true;
        }
    }
    return false;
}

bool inherits_inline_message(const QObject* obj) {
    for (const QMetaObject* meta = obj->metaObject(); meta != nullptr; meta = meta->superClass()) {
        if (QLatin1String(meta->className()).contains(QLatin1String("InlineMessage"))) {
            return true;
        }
    }
    return false;
}

bool inline_messages_fading(QQuickWindow* window) {
    QList<QQuickItem*> items;
    collect_visual_descendants(window->contentItem(), items);
    for (QQuickItem* it : std::as_const(items)) {
        if (!it->isVisible() || it->width() <= 0.0 || it->height() <= 0.0 || !inherits_inline_message(it)) {
            continue;
        }
        if (it->opacity() < 1.0) {
            return true;
        }
        if (auto* content = it->property("contentItem").value<QQuickItem*>()) {
            if (content->opacity() < 1.0) {
                return true;
            }
        }
    }
    return false;
}

// The offscreen platform renders with the software scene graph, which repaints only the
// regions that changed. Pixels an earlier frame left outside a clip stay (the background of a
// Kirigami card below the visible part of a page, over the tab bar). A frame at another window
// size makes the next frame repaint the whole window, as the desktop shows it.
void repaint_whole_window(QQuickWindow* window) {
    const QSize size = window->size();
    window->resize(size.width(), size.height() + 1);
    (void)window->grabWindow();
    window->resize(size);
    // quiet window: one frame at the restored size
    wait_ms(40);
}

} // namespace

bool save_screenshot(QQuickWindow* window, const QString& out_path) {
    if (out_path.isEmpty()) {
        return true;
    }
    const QFileInfo fi(out_path);
    QDir().mkpath(fi.absolutePath());
    if (window) {
        if (!wait_until([&] { return !page_rows_moving(window); }, 3000)) {
            std::fprintf(
                stderr,
                "QML smoke failed: pages still moving after 3 s, no screenshot %s\n",
                qPrintable(out_path)
            );
            return false;
        }
        if (!wait_until([&] { return !inline_messages_fading(window); }, 3000)) {
            std::fprintf(
                stderr,
                "QML smoke failed: inline message still fading after 3 s, no screenshot %s\n",
                qPrintable(out_path)
            );
            return false;
        }
        repaint_whole_window(window);
    }
    QImage img;
    for (int attempt = 0; attempt < 5; ++attempt) {
        if (window) {
            window->requestUpdate();
        }
        // quiet window: one frame before grabbing the window image
        wait_ms(40);
        img = window ? window->grabWindow() : QImage();
        if (!img.isNull() && img.width() > 0 && img.height() > 0) {
            break;
        }
    }
    const QString tmp_path = out_path + QStringLiteral(".tmp.%1").arg(QCoreApplication::applicationPid());
    QFile::remove(tmp_path);
    if (img.isNull() || !img.save(tmp_path, "PNG")) {
        QFile::remove(tmp_path);
        std::fprintf(
            stderr,
            "QML smoke failed: could not save screenshot to %s\n",
            qPrintable(out_path)
        );
        return false;
    }
    const QFileInfo tmp_fi(tmp_path);
    if (!tmp_fi.exists() || tmp_fi.size() <= 2048) {
        QFile::remove(tmp_path);
        std::fprintf(
            stderr,
            "QML smoke failed: saved screenshot %s was empty or too small (%lld bytes)\n",
            qPrintable(out_path),
            static_cast<long long>(tmp_fi.size())
        );
        return false;
    }
    QFile::remove(out_path);
    if (!QFile::rename(tmp_path, out_path)) {
        QFile::remove(tmp_path);
        std::fprintf(
            stderr,
            "QML smoke failed: could not rename screenshot %s\n",
            qPrintable(out_path)
        );
        return false;
    }
    const QString manifest_path = qEnvironmentVariable("KESTIC_SMOKE_MANIFEST");
    if (!manifest_path.isEmpty()) {
        QFile mf(manifest_path);
        if (mf.open(QIODevice::WriteOnly | QIODevice::Append | QIODevice::Text)) {
            mf.write(out_path.toUtf8());
            mf.write("\n");
        }
    }
    return true;
}

QQuickItem* find_visible_item_by_text(
    QQuickItem* root,
    const QStringList& candidate_texts,
    bool button_only
) {
    if (!root) {
        return nullptr;
    }
    QList<QQuickItem*> items;
    collect_visual_descendants(root, items);
    QQuickItem* preferred = nullptr;
    QQuickItem* fallback = nullptr;
    for (QQuickItem* it : std::as_const(items)) {
        if (!it->isVisible() || it->width() <= 0.0 || it->height() <= 0.0) {
            continue;
        }
        const QString cls = QString::fromLatin1(it->metaObject()->className());
        if (cls.contains(QLatin1String("KQuickStyleItem"))) {
            continue;
        }
        if (button_only && !cls.contains(QLatin1String("Button"))) {
            continue;
        }
        QString txt = it->property("text").toString();
        txt.remove(QLatin1Char('&'));
        if (txt.isEmpty()) {
            continue;
        }
        for (const QString& target : candidate_texts) {
            if (txt.contains(target)) {
                if (cls.contains(QLatin1String("Button"))
                    && !cls.contains(QLatin1String("PrivateActionToolButton"))) {
                    preferred = it;
                } else if (!fallback) {
                    fallback = it;
                }
                break;
            }
        }
    }
    return preferred ? preferred : fallback;
}

bool has_visible_text(QQuickItem* root, const QString& needle) {
    return find_visible_item_by_text(root, QStringList { needle }, false) != nullptr;
}

namespace {

// The popup layer of `window`: Qt Quick's overlay item, a child of the content item.
QQuickItem* overlay_of(QQuickWindow* window) {
    const auto children = window->contentItem()->childItems();
    for (QQuickItem* child : children) {
        if (child->inherits("QQuickOverlay")) {
            return child;
        }
    }
    return nullptr;
}

// The item a press at scene point `at` goes to first, found the way Qt Quick delivers it:
// children in reverse paint order, hidden and disabled items skipped, nothing outside an item
// that clips. The overlay itself (Kirigami keeps it visible for its passive notifications), a
// text or label (it takes only presses on links) and a list or flickable that does not scroll
// by pointer let a press through; the items of open popups on the overlay do not. The clicked
// `target` itself always counts, also when it is a label. Null when no item takes the button.
QQuickItem* press_item_at(QQuickItem* item, QPointF at, const QQuickItem* target) {
    const QPointF local = item->mapFromScene(at);
    if (item->clip() && !item->contains(local)) {
        return nullptr;
    }
    QList<QQuickItem*> children = item->childItems();
    std::stable_sort(children.begin(), children.end(), [](QQuickItem* a, QQuickItem* b) { return a->z() < b->z(); });
    for (auto it = children.crbegin(); it != children.crend(); ++it) {
        if (!(*it)->isVisible() || !(*it)->isEnabled()) {
            continue;
        }
        if (QQuickItem* hit = press_item_at(*it, at, target)) {
            return hit;
        }
    }
    const bool passes_press = item != target
        && (item->inherits("QQuickOverlay") || item->inherits("QQuickText")
            || (item->inherits("QQuickFlickable") && !item->property("interactive").toBool()));
    if (!passes_press && (item->acceptedMouseButtons() & Qt::LeftButton) && item->contains(local)) {
        return item;
    }
    return nullptr;
}

// The child of `overlay` that holds `item` (the item of the popup it is in), or null.
QQuickItem* popup_layer_of(QQuickItem* overlay, QQuickItem* item) {
    for (QQuickItem* it = item; it; it = it->parentItem()) {
        if (it->parentItem() == overlay) {
            return it;
        }
    }
    return nullptr;
}

// The children of `overlay` in paint order (later is on top).
QList<QQuickItem*> paint_order(QQuickItem* overlay) {
    QList<QQuickItem*> children = overlay->childItems();
    std::stable_sort(children.begin(), children.end(), [](QQuickItem* a, QQuickItem* b) { return a->z() < b->z(); });
    return children;
}

// An open or closing modal popup above `item`: it takes every press outside of it. The item of
// a popup is a child of the overlay, and the popup is its QObject parent.
QObject* modal_popup_above(QQuickItem* overlay, QQuickItem* item) {
    if (!overlay) {
        return nullptr;
    }
    const QList<QQuickItem*> layers = paint_order(overlay);
    const qsizetype own_index = layers.indexOf(popup_layer_of(overlay, item));
    for (qsizetype i = own_index + 1; i < layers.size(); ++i) {
        QQuickItem* layer = layers.at(i);
        QObject* popup = layer->parent();
        if (layer->inherits("QQuickPopupItem") && layer->isVisible() && popup && popup->property("modal").toBool()) {
            return popup;
        }
    }
    return nullptr;
}

// A popup with its object name, title (Kirigami dialogs often have only that) and place.
QString describe_popup(QObject* popup) {
    return QStringLiteral("%1[obj='%2' title='%3' modal=%4 rect=(%5,%6 %7x%8)]")
        .arg(QString::fromLatin1(popup->metaObject()->className()), popup->objectName(),
             popup->property("title").toString())
        .arg(popup->property("modal").toBool() ? 1 : 0)
        .arg(popup->property("x").toDouble(), 0, 'f', 0)
        .arg(popup->property("y").toDouble(), 0, 'f', 0)
        .arg(popup->property("width").toDouble(), 0, 'f', 0)
        .arg(popup->property("height").toDouble(), 0, 'f', 0);
}

// The visible popups on `overlay`, for the message of a press that went elsewhere.
QString visible_popups(QQuickItem* overlay) {
    QStringList popups;
    const QList<QQuickItem*> layers = overlay ? paint_order(overlay) : QList<QQuickItem*>();
    for (QQuickItem* layer : layers) {
        if (layer->inherits("QQuickPopupItem") && layer->isVisible() && layer->parent()) {
            popups << describe_popup(layer->parent());
        }
    }
    return popups.isEmpty() ? QStringLiteral("none") : popups.join(QStringLiteral(", "));
}

// Why a press at the middle of `item` would not reach it now, or an empty string. An item that
// takes no mouse button itself (a label in a button) only has to be visible and in the window.
QString not_clickable_reason(QQuickWindow* window, QQuickItem* item, QPointF scene) {
    if (!item->isVisible() || !item->isEnabled() || item->width() <= 0.0 || item->height() <= 0.0) {
        return QStringLiteral("item not clickable (vis=%1 en=%2 w=%3 h=%4)")
            .arg(item->isVisible() ? 1 : 0)
            .arg(item->isEnabled() ? 1 : 0)
            .arg(item->width(), 0, 'f', 1)
            .arg(item->height(), 0, 'f', 1);
    }
    if (scene.x() < 0.0 || scene.y() < 0.0 || scene.x() >= window->width() || scene.y() >= window->height()) {
        return QStringLiteral("scene center (%1,%2) outside window (%3x%4)")
            .arg(scene.x(), 0, 'f', 1)
            .arg(scene.y(), 0, 'f', 1)
            .arg(window->width())
            .arg(window->height());
    }
    if (!(item->acceptedMouseButtons() & Qt::LeftButton)) {
        return QString();
    }
    QQuickItem* overlay = overlay_of(window);
    if (QObject* modal = modal_popup_above(overlay, item)) {
        return QStringLiteral("covered by %1").arg(describe_popup(modal));
    }
    QQuickItem* hit = press_item_at(window->contentItem(), scene, item);
    if (hit != item && !(hit && (item->isAncestorOf(hit) || hit->isAncestorOf(item)))) {
        return hit ? QStringLiteral("covered by %1").arg(describe_focus_item(hit))
                   : QStringLiteral("clipped: no item takes a press at (%1,%2)").arg(scene.x(), 0, 'f', 1).arg(scene.y(), 0, 'f', 1);
    }
    return QString();
}

// Lets `window` render one frame, which first applies pending layout (polish), and handles the
// events up to it. Waits at most `timeout_ms` for the frame.
void next_frame(QQuickWindow* window, int timeout_ms) {
    QEventLoop loop;
    QTimer::singleShot(timeout_ms, &loop, &QEventLoop::quit);
    const auto swapped = QObject::connect(window, &QQuickWindow::frameSwapped, &loop, &QEventLoop::quit, Qt::QueuedConnection);
    window->update();
    loop.exec();
    QObject::disconnect(swapped);
}

QRectF scene_rect(QQuickItem* item) {
    return item->mapRectToScene(QRectF(0.0, 0.0, item->width(), item->height()));
}

// A target must keep its place over this many frames and this long before it is clicked: an
// animation that was just started may not have moved it in the first frames.
constexpr int kStableFrames = 3;
constexpr qint64 kStableMs = 50;

// Waits until `item` kept its scene place over the last frames and, when `clickable`, a press
// at its middle reaches it. Returns why not after `timeout_ms`, or an empty string.
QString settle(QQuickWindow* window, QQuickItem* item, int timeout_ms, bool clickable) {
    if (!window || !item) {
        return QStringLiteral("null item or window");
    }
    QElapsedTimer clock;
    clock.start();
    QPointer<QQuickItem> target(item);
    QRectF last = scene_rect(item);
    QRectF moved_from = last;
    int still_frames = 0;
    qint64 still_since = 0;
    QString reason;
    while (true) {
        next_frame(window, 100);
        if (!target) {
            return QStringLiteral("item was destroyed while waiting for it");
        }
        const QRectF now = scene_rect(item);
        if (now == last) {
            still_frames += 1;
        } else {
            still_frames = 0;
            still_since = clock.elapsed();
            moved_from = last;
        }
        last = now;
        reason = clickable ? not_clickable_reason(window, item, now.center()) : QString();
        if (reason.isEmpty() && still_frames >= kStableFrames && clock.elapsed() - still_since >= kStableMs) {
            return QString();
        }
        if (clock.elapsed() > timeout_ms) {
            break;
        }
    }
    if (reason.isEmpty()) {
        return QStringLiteral("item still moving after %1 ms (from %2,%3 to %4,%5)")
            .arg(timeout_ms)
            .arg(moved_from.x(), 0, 'f', 1)
            .arg(moved_from.y(), 0, 'f', 1)
            .arg(last.x(), 0, 'f', 1)
            .arg(last.y(), 0, 'f', 1);
    }
    return reason + QStringLiteral(" (after %1 ms)").arg(timeout_ms);
}

}  // namespace

QString wait_settled(QQuickWindow* window, QQuickItem* item, int timeout_ms) {
    return settle(window, item, timeout_ms, false);
}

QString wait_click_ready(QQuickWindow* window, QQuickItem* item, int timeout_ms) {
    return settle(window, item, timeout_ms, true);
}

QString click_failure(QQuickWindow* window, QQuickItem* item, int timeout_ms) {
    QElapsedTimer clock;
    clock.start();
    QPointer<QQuickItem> target(item);
    QPoint at;
    if (!window || !item) {
        return QStringLiteral("null item or window");
    }
    // The pointer leaves the item clicked before: a tooltip it keeps open may cover the target.
    QTest::mouseMove(window, window_point(window, scene_rect(item).center()), 20);
    while (true) {
        if (!target) {
            return QStringLiteral("item was destroyed by the hover");
        }
        const QString not_ready = wait_click_ready(window, item, std::max(0, timeout_ms - static_cast<int>(clock.elapsed())));
        if (!not_ready.isEmpty()) {
            return not_ready;
        }
        // The pointer moves over the item first, as a real one does. The hover may change the
        // layout (a highlight, a message above the item); then the item settles again before
        // the press. Nothing runs between reading the place and the press.
        const QRectF settled = scene_rect(item);
        QTest::mouseMove(window, window_point(window, settled.center()), 20);
        if (!target) {
            return QStringLiteral("item was destroyed by the hover");
        }
        if (scene_rect(item) == settled && not_clickable_reason(window, item, settled.center()).isEmpty()) {
            at = window_point(window, settled.center());
            break;
        }
        if (clock.elapsed() > timeout_ms) {
            return QStringLiteral("item moved on hover and did not settle within %1 ms").arg(timeout_ms);
        }
    }
    QTest::mousePress(window, Qt::LeftButton, Qt::NoModifier, at, 20);
    const QPointer<QQuickItem> grabber(window->mouseGrabberItem());
    QCoreApplication::processEvents();
    const QVariant pressed_prop = target ? item->property("pressed") : QVariant();
    const bool hit_pressed = pressed_prop.isValid() && pressed_prop.toBool();
    // Without a delay QTest waits a double-click interval after the release, so the next click
    // counts as a click of its own.
    QTest::mouseRelease(window, Qt::LeftButton, Qt::NoModifier, at);
    QCoreApplication::processEvents();
    if (pressed_prop.isValid() && !hit_pressed) {
        return QStringLiteral("window press at (%1,%2) did not hit target item; it went to %3; visible popups: %4")
            .arg(at.x())
            .arg(at.y())
            .arg(grabber ? describe_focus_item(grabber) : QStringLiteral("<no item or destroyed>"),
                 visible_popups(overlay_of(window)));
    }
    return QString();
}

namespace {

// Records when the first mouse move and the first press reach a window. Qt sends a move of its
// own right before a press at a new position, with the press's timestamp, so only a move with
// an earlier timestamp is one the helper sent.
class MouseEventLog : public QObject {
public:
    qint64 first_move = -1;
    qint64 first_press = -1;

    bool eventFilter(QObject* watched, QEvent* event) override {
        const auto* input = dynamic_cast<QInputEvent*>(event);
        if (input && event->type() == QEvent::MouseMove && first_move < 0) {
            first_move = static_cast<qint64>(input->timestamp());
        }
        if (input && event->type() == QEvent::MouseButtonPress && first_press < 0) {
            first_press = static_cast<qint64>(input->timestamp());
        }
        return QObject::eventFilter(watched, event);
    }
};

}  // namespace

namespace {

// Creates the throwaway QML item `qml` over the whole content of `window`; null with `error` set
// when that fails. The item is taken out of the window again when the pointer goes.
std::unique_ptr<QQuickItem, void (*)(QQuickItem*)> self_check_overlay(
    QQuickWindow* window,
    const QByteArray& qml,
    QString* error
) {
    auto remove = [](QQuickItem* item) {
        item->setParentItem(nullptr);
        delete item;
    };
    std::unique_ptr<QQuickItem, void (*)(QQuickItem*)> none(nullptr, remove);
    QQmlEngine* engine = qmlEngine(window);
    if (!engine) {
        engine = qmlEngine(window->contentItem());
    }
    if (!engine) {
        *error = QStringLiteral("no QML engine");
        return none;
    }
    QQmlComponent component(engine);
    component.setData(qml, QUrl());
    QObject* created = component.create();
    auto* item = qobject_cast<QQuickItem*>(created);
    if (!item) {
        delete created;
        *error = QStringLiteral("self-check overlay not created: %1").arg(component.errorString());
        return none;
    }
    item->setParentItem(window->contentItem());
    QCoreApplication::processEvents();
    return { item, remove };
}

}  // namespace

QString input_self_check(QQuickWindow* window) {
    // A target centred on (0,0) that counts clicks, double clicks and hovers, and a target under
    // another mouse area.
    QString error;
    const auto overlay = self_check_overlay(
        window,
        QByteArrayLiteral(
            "import QtQuick\n"
            "Item {\n"
            "  anchors.fill: parent; z: 100000\n"
            "  property int clicks: 0; property int doubleClicks: 0; property int entered: 0\n"
            "  MouseArea { objectName: 'selfCheckCorner'; x: -10; y: -10; width: 20; height: 20;"
            "    hoverEnabled: true; onClicked: parent.clicks += 1;"
            "    onDoubleClicked: parent.doubleClicks += 1; onEntered: parent.entered += 1 }\n"
            "  MouseArea { objectName: 'selfCheckCovered'; x: 100; y: 100; width: 40; height: 40 }\n"
            "  MouseArea { objectName: 'selfCheckCover'; x: 90; y: 90; width: 60; height: 60 }\n"
            "}\n"
        ),
        &error
    );
    if (!overlay) {
        return error;
    }
    auto* corner = overlay->findChild<QQuickItem*>(QStringLiteral("selfCheckCorner"));
    auto* covered = overlay->findChild<QQuickItem*>(QStringLiteral("selfCheckCovered"));
    MouseEventLog log;
    window->installEventFilter(&log);
    const QString first = click_failure(window, corner);
    window->removeEventFilter(&log);
    const QString second = click_failure(window, corner);
    if (!first.isEmpty() || !second.isEmpty()) {
        return QStringLiteral("a click on the item centred on (0,0) failed: %1 %2").arg(first, second);
    }
    if (log.first_move < 0 || log.first_press < 0 || log.first_move >= log.first_press
        || overlay->property("entered").toInt() < 1) {
        return QStringLiteral("the pointer did not move over the item before the press");
    }
    if (overlay->property("clicks").toInt() != 2 || overlay->property("doubleClicks").toInt() != 0) {
        return QStringLiteral("two clicks gave %1 clicks and %2 double clicks")
            .arg(overlay->property("clicks").toInt())
            .arg(overlay->property("doubleClicks").toInt());
    }
    const QString covered_failure = covered ? click_failure(window, covered, kSelfCheckWaitMs) : QString();
    if (!covered_failure.contains(QStringLiteral("covered by")) || !covered_failure.contains(QStringLiteral("selfCheckCover'"))) {
        return QStringLiteral("a click on a covered item did not fail naming the cover: %1").arg(covered_failure);
    }
    return QString();
}

QString moving_target_self_check(QQuickWindow* window) {
    // A target that slides down for 300 ms and remembers where it was clicked.
    QString error;
    const auto overlay = self_check_overlay(
        window,
        QByteArrayLiteral(
            "import QtQuick\n"
            "Item {\n"
            "  anchors.fill: parent; z: 100000\n"
            "  MouseArea { objectName: 'selfCheckMoving'; x: 200; y: 40; width: 40; height: 40\n"
            "    property int clicks: 0; property real clickedAtY: -1\n"
            "    onClicked: { clicks += 1; clickedAtY = y }\n"
            "    NumberAnimation on y { id: slider; from: 40; to: 200; duration: 300; running: false }\n"
            "    function slide() { slider.start() } }\n"
            "}\n"
        ),
        &error
    );
    if (!overlay) {
        return error;
    }
    auto* moving = overlay->findChild<QQuickItem*>(QStringLiteral("selfCheckMoving"));
    if (!moving) {
        return QStringLiteral("no moving target");
    }
    QMetaObject::invokeMethod(moving, "slide");
    const QString failure = click_failure(window, moving);
    if (!failure.isEmpty()) {
        return QStringLiteral("a click on a moving target failed: %1").arg(failure);
    }
    if (moving->property("clicks").toInt() != 1 || moving->property("clickedAtY").toDouble() != 200.0) {
        return QStringLiteral("the target got %1 clicks, the click at y=%2 instead of where it stopped (200)")
            .arg(moving->property("clicks").toInt())
            .arg(moving->property("clickedAtY").toDouble());
    }
    return QString();
}

QString modal_popup_self_check(QQuickWindow* window) {
    // A target outside an open modal popup.
    QString error;
    const auto overlay = self_check_overlay(
        window,
        QByteArrayLiteral(
            "import QtQuick\n"
            "import QtQuick.Controls\n"
            "Item {\n"
            "  anchors.fill: parent; z: 100000\n"
            "  MouseArea { objectName: 'selfCheckOutside'; x: 20; y: 20; width: 40; height: 40 }\n"
            "  Popup { objectName: 'selfCheckModal'; modal: true; x: 300; y: 300; width: 40; height: 40 }\n"
            "}\n"
        ),
        &error
    );
    if (!overlay) {
        return error;
    }
    auto* outside = overlay->findChild<QQuickItem*>(QStringLiteral("selfCheckOutside"));
    QObject* popup = overlay->findChild<QObject*>(QStringLiteral("selfCheckModal"));
    if (!outside || !popup) {
        return QStringLiteral("no target or popup");
    }
    QMetaObject::invokeMethod(popup, "open");
    wait_until([&] { return is_open(popup); }, 2000);
    const QString failure = click_failure(window, outside, kSelfCheckWaitMs);
    QMetaObject::invokeMethod(popup, "close");
    wait_until([&] { return is_closed(popup); }, 2000);
    if (!failure.contains(QStringLiteral("covered by")) || !failure.contains(QStringLiteral("selfCheckModal"))) {
        return QStringLiteral("a click outside an open modal popup did not fail naming it: %1").arg(failure);
    }
    return QString();
}

QString closing_popup_self_check(QQuickWindow* window) {
    // A target under a label, outside a modal popup that fades out for 200 ms.
    QString error;
    const auto overlay = self_check_overlay(
        window,
        QByteArrayLiteral(
            "import QtQuick\n"
            "import QtQuick.Controls\n"
            "Item {\n"
            "  anchors.fill: parent; z: 100000\n"
            "  MouseArea { objectName: 'selfCheckUnder'; x: 20; y: 20; width: 80; height: 40\n"
            "    property int clicks: 0; onClicked: clicks += 1 }\n"
            "  Text { x: 20; y: 20; width: 80; height: 40; text: 'label over the target' }\n"
            "  Popup { objectName: 'selfCheckClosing'; modal: true; x: 300; y: 300; width: 40; height: 40\n"
            "    exit: Transition { NumberAnimation { property: 'opacity'; from: 1; to: 0; duration: 200 } } }\n"
            "}\n"
        ),
        &error
    );
    if (!overlay) {
        return error;
    }
    auto* under = overlay->findChild<QQuickItem*>(QStringLiteral("selfCheckUnder"));
    QObject* popup = overlay->findChild<QObject*>(QStringLiteral("selfCheckClosing"));
    if (!under || !popup) {
        return QStringLiteral("no target or popup");
    }
    QMetaObject::invokeMethod(popup, "open");
    wait_until([&] { return is_open(popup); }, 2000);
    QMetaObject::invokeMethod(popup, "close");
    if (!popup->property("visible").toBool()) {
        return QStringLiteral("the popup closed without its exit transition");
    }
    const QString failure = click_failure(window, under);
    if (!failure.isEmpty()) {
        return QStringLiteral("a click while a modal popup closes failed: %1").arg(failure);
    }
    if (under->property("clicks").toInt() != 1) {
        return QStringLiteral("the target under the label got %1 clicks once the popup closed")
            .arg(under->property("clicks").toInt());
    }
    return QString();
}

QString label_target_self_check(QQuickWindow* window) {
    // A label as the target, over a mouse area beside it that gets the press.
    QString error;
    const auto overlay = self_check_overlay(
        window,
        QByteArrayLiteral(
            "import QtQuick\n"
            "Item {\n"
            "  anchors.fill: parent; z: 100000\n"
            "  MouseArea { objectName: 'selfCheckHeader'; x: 20; y: 100; width: 120; height: 30\n"
            "    property int clicks: 0; onClicked: clicks += 1 }\n"
            "  Text { objectName: 'selfCheckHeading'; x: 30; y: 105; width: 60; height: 20; text: 'Name' }\n"
            "}\n"
        ),
        &error
    );
    if (!overlay) {
        return error;
    }
    auto* heading = overlay->findChild<QQuickItem*>(QStringLiteral("selfCheckHeading"));
    auto* header = overlay->findChild<QQuickItem*>(QStringLiteral("selfCheckHeader"));
    if (!heading || !header) {
        return QStringLiteral("no label or mouse area");
    }
    // The label must take part in the hit test, otherwise the check proves nothing.
    if (!(heading->acceptedMouseButtons() & Qt::LeftButton)) {
        return QStringLiteral("the label takes no left button");
    }
    const QString failure = click_failure(window, heading);
    if (!failure.isEmpty()) {
        return QStringLiteral("a click on a label over a mouse area failed: %1").arg(failure);
    }
    if (header->property("clicks").toInt() != 1) {
        return QStringLiteral("the mouse area under the label got %1 clicks").arg(header->property("clicks").toInt());
    }
    return QString();
}

bool click_ui_item(QQuickWindow* window, QQuickItem* item, const char* label) {
    const QString failure = click_failure(window, item);
    if (!failure.isEmpty()) {
        std::fprintf(stderr, "UI click failed (%s): %s\n", label, qPrintable(failure));
        return false;
    }
    return true;
}

bool enter_text_field(QQuickWindow* window, QQuickItem* field, const QString& text, const char* label) {
    if (!window || !field || !field->isVisible() || !field->isEnabled()
        || field->width() <= 0.0 || field->height() <= 0.0) {
        std::fprintf(stderr, "UI text entry failed (%s): field unavailable\n", label);
        return false;
    }
    const QPointF center(field->width() / 2.0, field->height() / 2.0);
    const QPointF scene = field->mapToScene(center);
    // A field scrolled out of the window gets the focus without the click.
    if (scene.x() >= 0.0 && scene.y() >= 0.0 && scene.x() < window->width() && scene.y() < window->height()) {
        QTest::mouseClick(window, Qt::LeftButton, Qt::NoModifier, window_point(window, scene));
    }
    field->forceActiveFocus(Qt::MouseFocusReason);
    QCoreApplication::processEvents();

    QTest::keyClick(window, Qt::Key_A, Qt::ControlModifier);
    QTest::keyClick(window, Qt::Key_Backspace);
    // Key code 0 with the text: any character arrives, also a tab or one outside ASCII.
    const auto code_points = text.toUcs4();
    for (const char32_t code_point : code_points) {
        const QString s = QString::fromUcs4(&code_point, 1);
        QTest::sendKeyEvent(QTest::Press, window, Qt::Key(0), s, Qt::NoModifier);
        QTest::sendKeyEvent(QTest::Release, window, Qt::Key(0), s, Qt::NoModifier);
    }
    QCoreApplication::processEvents();
    const QString actual = field->property("text").toString();
    if (actual != text) {
        const QVariant echo_mode = field->property("echoMode");
        const bool is_password = echo_mode.isValid() && echo_mode.toInt() != 0;
        if (is_password) {
            // Never print the text of a password field, only its length.
            std::fprintf(
                stderr,
                "UI text entry failed (%s): password field holds %lld characters, expected %lld\n",
                label,
                static_cast<long long>(actual.size()),
                static_cast<long long>(text.size())
            );
        } else {
            std::fprintf(
                stderr,
                "UI text entry failed (%s): expected '%s', got '%s'\n",
                label,
                qPrintable(text),
                qPrintable(actual)
            );
        }
        return false;
    }
    return true;
}

QString describe_focus_item(QQuickItem* it) {
    if (!it) {
        return QStringLiteral("<null>");
    }
    const QString cls = QString::fromLatin1(it->metaObject()->className());
    const QString obj = it->objectName();
    QString txt = it->property("text").toString();
    txt.remove(QLatin1Char('&'));
    txt.replace(QLatin1Char('\n'), QLatin1Char(' '));
    if (txt.size() > 40) {
        txt = txt.left(40) + QStringLiteral("...");
    }
    const QPointF sc = it->mapToScene(QPointF(0, 0));
    const bool vf = it->property("visualFocus").toBool();
    const bool af = it->hasActiveFocus();
    return QStringLiteral("%1[obj='%2' text='%3' vis=%4 en=%5 vf=%6 af=%7 rect=(%8,%9 %10x%11)]")
        .arg(cls, obj, txt)
        .arg(it->isVisible() ? 1 : 0)
        .arg(it->isEnabled() ? 1 : 0)
        .arg(vf ? 1 : 0)
        .arg(af ? 1 : 0)
        .arg(sc.x(), 0, 'f', 0)
        .arg(sc.y(), 0, 'f', 0)
        .arg(it->width(), 0, 'f', 0)
        .arg(it->height(), 0, 'f', 0);
}

void wait_ms(int ms) {
    QEventLoop loop;
    QTimer::singleShot(ms, &loop, &QEventLoop::quit);
    loop.exec();
}

void send_mouse(QWindow* window, QPointF scene, Qt::MouseButton button, QEvent::Type type, int delta_ms) {
    const QPoint at = window_point(window, scene);
    switch (type) {
    case QEvent::MouseButtonPress:
        QTest::mousePress(window, button, Qt::NoModifier, at, delta_ms);
        break;
    case QEvent::MouseButtonRelease:
        QTest::mouseRelease(window, button, Qt::NoModifier, at, delta_ms);
        break;
    default:
        QTest::mouseMove(window, at, delta_ms);
        break;
    }
    QCoreApplication::processEvents();
}

void send_key(QWindow* window, int key, Qt::KeyboardModifiers mods, const QString& text) {
    QTest::sendKeyEvent(QTest::Press, window, Qt::Key(key), text, mods);
    QTest::sendKeyEvent(QTest::Release, window, Qt::Key(key), text, mods);
    QCoreApplication::processEvents();
}

QQuickItem* tab_until_object(QQuickWindow* window, const QString& obj_name, int max_steps) {
    window->requestActivate();
    QCoreApplication::processEvents();
    auto matches_focus = [&obj_name](QQuickItem* cur) -> QQuickItem* {
        QQuickItem* it = cur;
        while (it) {
            if (it->objectName() == obj_name) {
                return it;
            }
            if (!it->hasActiveFocus()) {
                break;
            }
            it = it->parentItem();
        }
        return nullptr;
    };
    if (QQuickItem* matched = matches_focus(window->activeFocusItem())) {
        return matched;
    }
    for (int i = 0; i < max_steps; ++i) {
        send_key(window, Qt::Key_Tab, Qt::NoModifier, QStringLiteral("\t"));
        if (QQuickItem* matched = matches_focus(window->activeFocusItem())) {
            return matched;
        }
    }
    std::fprintf(
        stderr,
        "Keyboard navigation failed: Tab did not reach objectName='%s' within %d steps (last focus=%s)\n",
        qPrintable(obj_name),
        max_steps,
        qPrintable(describe_focus_item(window->activeFocusItem()))
    );
    return nullptr;
}

QQuickItem* tab_until_text(QQuickWindow* window, const QString& text_needle, int max_steps) {
    window->requestActivate();
    QCoreApplication::processEvents();
    for (int i = 0; i < max_steps; ++i) {
        send_key(window, Qt::Key_Tab, Qt::NoModifier, QStringLiteral("\t"));
        QQuickItem* cur = window->activeFocusItem();
        if (cur) {
            QString txt = cur->property("text").toString();
            txt.remove(QLatin1Char('&'));
            if (txt.contains(text_needle)) {
                return cur;
            }
        }
    }
    std::fprintf(
        stderr,
        "Keyboard navigation failed: Tab did not reach text='%s' within %d steps (last focus=%s)\n",
        qPrintable(text_needle),
        max_steps,
        qPrintable(describe_focus_item(window->activeFocusItem()))
    );
    return nullptr;
}

bool finish_incubation(QQmlEngine* engine) {
    QQmlIncubationController* controller = engine ? engine->incubationController() : nullptr;
    if (!controller) {
        return true;
    }
    QElapsedTimer elapsed;
    elapsed.start();
    int quiet_passes = 0;
    while (quiet_passes < 3 && elapsed.elapsed() < 5000) {
        while (controller->incubatingObjectCount() > 0 && elapsed.elapsed() < 5000) {
            controller->incubateFor(20);
        }
        QCoreApplication::processEvents(QEventLoop::AllEvents, 50);
        if (controller->incubatingObjectCount() == 0) {
            ++quiet_passes;
        } else {
            quiet_passes = 0;
        }
    }
    return controller->incubatingObjectCount() == 0;
}

bool finish_incubation(QQuickWindow* window) {
    return finish_incubation(qmlEngine(window));
}

void finish_incubation_on_quit(QQmlApplicationEngine& engine) {
    QObject::connect(QCoreApplication::instance(), &QCoreApplication::aboutToQuit, &engine, [&engine]() {
        finish_incubation(&engine);
    });
}

void shutdown_smoke_engine(QQmlApplicationEngine& engine) {
    // Drain any asynchronous QML incubators while the main QQuickWindow and its
    // QQuickWindowIncubationController are still alive.
    finish_incubation(&engine);
    // Hide top-level windows via guarded pointers without sending QCloseEvent (which would
    // trigger Main.qml's onClosing dirty-navigation dialog after the event loop already exited).
    const QWindowList windows = QGuiApplication::topLevelWindows();
    QList<QPointer<QWindow>> win_guards;
    win_guards.reserve(windows.size());
    for (QWindow* win : windows) {
        if (win) {
            win_guards.append(QPointer<QWindow>(win));
        }
    }
    for (const QPointer<QWindow>& win : win_guards) {
        if (auto* quick_win = qobject_cast<QQuickWindow*>(win.data())) {
            while (QQuickItem* focused = quick_win->activeFocusItem()) {
                focused->setFocus(false);
                if (quick_win->activeFocusItem() == focused) {
                    break;
                }
            }
        }
        if (win) {
            win->hide();
        }
    }
    QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
    QCoreApplication::processEvents(QEventLoop::AllEvents, 50);
    finish_incubation(&engine);
    // Delete root objects explicitly via QPointer guards so ListView/Loader destructors run before
    // ~QQmlApplicationEngine(), then unconditionally flush DeferredDelete and drain any remaining
    // incubation controller across multiple passes.
    const QList<QObject*> roots = engine.rootObjects();
    QList<QPointer<QObject>> guards;
    guards.reserve(roots.size());
    for (QObject* root : roots) {
        guards.append(QPointer<QObject>(root));
    }
    for (const QPointer<QObject>& root : guards) {
        if (root) {
            delete root.data();
        }
    }
    for (int pass = 0; pass < 3; ++pass) {
        QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
        QCoreApplication::processEvents(QEventLoop::AllEvents, 50);
        if (engine.incubationController()) {
            finish_incubation(&engine);
        }
    }
}

bool wait_until(const std::function<bool()>& pred, int timeout_ms) {
    for (int waited = 0; waited <= timeout_ms; waited += 40) {
        if (pred()) {
            return true;
        }
        wait_ms(40);
    }
    return pred();
}

namespace {
bool g_smoke_failed = false;

void run_steps_from(QObject* context, const std::shared_ptr<std::vector<SmokeStep>>& steps, size_t index) {
    if (index >= steps->size() || g_smoke_failed) {
        return;
    }
    auto run = [context, steps, index]() {
        if (g_smoke_failed) {
            return;
        }
        (*steps)[index].run();
        run_steps_from(context, steps, index + 1);
    };
    if ((*steps)[index].delay_ms <= 0) {
        run();
    } else {
        QTimer::singleShot((*steps)[index].delay_ms, context, run);
    }
}
} // namespace

void run_steps(QObject* context, std::vector<SmokeStep> steps) {
    run_steps_from(context, std::make_shared<std::vector<SmokeStep>>(std::move(steps)), 0);
}

bool backup_run_finished(QQuickWindow* window, bool* has_error) {
    QAbstractItemModel* backups = model_named(window, "backupsModel");
    QAbstractItemModel* runs = model_named(window, "runsModel");
    const bool has_backup = backups && backups->rowCount() == 1;
    const bool running = has_backup && role_value(backups, 0, "isRunning").toBool();
    *has_error = has_backup && role_value(backups, 0, "hasError").toBool();
    return has_backup && !running && runs && runs->rowCount() >= 1;
}

void poll_backup_run(
    QQuickWindow* window,
    const char* tag,
    int error_code,
    int timeout_code,
    const std::function<void()>& on_finished
) {
    auto* timer = new QTimer(window);
    auto ticks = std::make_shared<int>(0);
    QObject::connect(timer, &QTimer::timeout, window, [=]() {
        bool has_error = false;
        if (backup_run_finished(window, &has_error)) {
            timer->stop();
            if (has_error) {
                smoke_fail(tag, error_code, QStringLiteral("backup run finished with error"));
                return;
            }
            on_finished();
        } else if (++*ticks >= 75) {
            timer->stop();
            smoke_fail(tag, timeout_code, QStringLiteral("timed out waiting for the real restic backup run"));
        }
    });
    timer->start(200ms);
}

bool pages_moving(QQuickWindow* window) {
    return page_rows_moving(window);
}

void smoke_fail(const char* tag, int code, const QString& msg) {
    g_smoke_failed = true;
    std::fprintf(stderr, "%s smoke failed (%d): %s\n", tag, code, qPrintable(msg));
    QCoreApplication::exit(code);
}

QList<QObject*> objects_named(QQuickWindow* window, const char* name) {
    const QString n = QString::fromLatin1(name);
    QSet<QObject*> seen;
    QList<QObject*> out;
    auto add = [&](QObject* o) {
        if (!seen.contains(o)) {
            seen.insert(o);
            out.append(o);
        }
    };
    const auto named_objects = window->findChildren<QObject*>(n);
    for (QObject* o : named_objects) {
        add(o);
    }
    QList<QQuickItem*> visual;
    collect_visual_descendants(window->contentItem(), visual);
    for (QQuickItem* it : std::as_const(visual)) {
        if (it->objectName() == n) {
            add(it);
        }
        const auto named_children = it->findChildren<QObject*>(n);
        for (QObject* o : named_children) {
            add(o);
        }
    }
    return out;
}

void exit_scenario(const char* tag, const QString& scen, int rc, int unknown_code, const QStringList& warnings) {
    if (rc < 0) {
        std::fprintf(stderr, "%s smoke failed (%d): unknown smoke scenario %s\n", tag, unknown_code, qPrintable(scen));
        QCoreApplication::exit(unknown_code);
        return;
    }
    if (rc != 0) {
        std::fprintf(stderr, "%s smoke `%s` failed with code %d\n", tag, qPrintable(scen), rc);
        QCoreApplication::exit(rc);
        return;
    }
    if (!warnings.isEmpty()) {
        for (const auto& w : warnings) {
            std::fprintf(stderr, "%s QML warning: %s\n", tag, qPrintable(w));
        }
        QCoreApplication::exit(3);
        return;
    }
    QCoreApplication::exit(0);
}

void smoke_finish(
    const char* tag,
    const QStringList* warnings,
    QQuickWindow* shot,
    const QString& out_path
) {
    if (warnings && !warnings->isEmpty()) {
        for (const auto& w : *warnings) {
            std::fprintf(stderr, "%s QML warning: %s\n", tag, qPrintable(w));
        }
        QCoreApplication::exit(3);
        return;
    }
    if (shot && !save_screenshot(shot, out_path)) {
        QCoreApplication::exit(10);
        return;
    }
    QCoreApplication::exit(0);
}

QQuickItem* page_at(QQuickWindow* w, int index) {
    const QQmlListReference pages(page_stack(w), "items");
    return index >= 0 && index < pages.count() ? qobject_cast<QQuickItem*>(pages.at(index)) : nullptr;
}

void settle_pages(QQuickWindow* w) {
    wait_until([&] {
        finish_incubation(w);
        return !pages_moving(w);
    }, 5000);
    if (QQuickItem* top = top_page(w)) {
        wait_settled(w, top);
    }
    finish_incubation(w);
}

void switch_tab(QQuickWindow* w, int tab) {
    QMetaObject::invokeMethod(w, "switchTab", Q_ARG(QVariant, tab));
    wait_until([&] { return w->property("activeTab").toInt() == tab; }, 3000);
    settle_pages(w);
}

QQuickItem* visible_item(QQuickWindow* w, const char* name) {
    const QList<QObject*> objects = objects_named(w, name);
    for (QObject* o : objects) {
        auto* it = qobject_cast<QQuickItem*>(o);
        if (it && it->isVisible()) {
            return it;
        }
    }
    return nullptr;
}

QList<QQuickWindow*> visible_windows() {
    QList<QQuickWindow*> out;
    const auto windows = QGuiApplication::topLevelWindows();
    for (QWindow* win : windows) {
        if (auto* quick = qobject_cast<QQuickWindow*>(win); quick && quick->isVisible()) {
            out << quick;
        }
    }
    return out;
}

int focused_row_of(QQuickWindow* w, QQuickItem* list) {
    auto* content = list->property("contentItem").value<QQuickItem*>();
    for (QQuickItem* it = w->activeFocusItem(); it; it = it->parentItem()) {
        if (it->parentItem() == content) {
            return it->property("index").toInt();
        }
    }
    return -1;
}

int model_row(QQuickWindow* w, const char* model_name, const char* id_role, const QString& id) {
    QAbstractItemModel* model = model_named(w, model_name);
    for (int row = 0; model && row < model->rowCount(); ++row) {
        if (role_value(model, row, id_role).toString() == id) {
            return row;
        }
    }
    return -1;
}

QVariant eval_qml(QObject* obj, const QString& expr) {
    QQmlExpression e(qmlContext(obj), obj, expr);
    return e.evaluate();
}

qreal large_spacing(QQuickWindow* w) {
    return eval_qml(w, QStringLiteral("Kirigami.Units.largeSpacing")).toReal();
}

QQuickWindow* open_settings(QQuickWindow* w, const char* wait_item) {
    QMetaObject::invokeMethod(w, "openSettingsWindow");
    auto* sw = w->findChild<QQuickWindow*>(QStringLiteral("settingsWindow"));
    if (!sw || !wait_until([&] { return sw->isVisible(); }, 3000)) {
        return nullptr;
    }
    finish_incubation(sw);
    if (wait_item) {
        wait_until([&] {
            QQuickItem* item = lookup(sw, wait_item);
            return item && item->height() > 0.0;
        }, 2000);
    }
    return sw;
}

bool wizard_closed(QQuickWindow* w) {
    QCoreApplication::sendPostedEvents(nullptr, QEvent::DeferredDelete);
    return !w->property("inWizardLayer").toBool() && lookup(w, "addDestinationWizard") == nullptr;
}

QStringList secret_holders(QQuickWindow* w, const QString& secret) {
    QList<QObject*> objects = w->findChildren<QObject*>();
    QList<QQuickItem*> items = { w->contentItem() };
    while (!items.isEmpty()) {
        QQuickItem* item = items.takeLast();
        objects.append(item);
        const auto children = item->childItems();
        items.append(children);
    }
    QStringList found;
    for (QObject* o : std::as_const(objects)) {
        const QMetaObject* meta = o->metaObject();
        for (int i = 0; i < meta->propertyCount(); ++i) {
            const QMetaProperty prop = meta->property(i);
            const QVariant value = prop.read(o);
            if (value.typeId() == QMetaType::QString && value.toString().contains(secret)) {
                found.append(QStringLiteral("%1.%2").arg(o->objectName(), QLatin1String(prop.name())));
            }
        }
    }
    found.removeDuplicates();
    return found;
}

} // namespace kestic::smoke
