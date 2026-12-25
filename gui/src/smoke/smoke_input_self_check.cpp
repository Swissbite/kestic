// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_common.h"

#include <QInputEvent>
#include <QQmlComponent>

namespace kestic::smoke {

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

QString input_self_check(QQuickWindow* window) {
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

} // namespace

// AC-M6-36-5 (c): QTest click-helper self-checks, run once in isolation.
void run_input_self_check_scenario(
    QQuickWindow* window,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path
) {
    const QString input_check = input_self_check(window);
    SMOKE_CHECK("M6", 290, input_check.isEmpty(), "click helper: " + input_check);
    const QString moving_check = moving_target_self_check(window);
    SMOKE_CHECK("M6", 292, moving_check.isEmpty(), "click helper: " + moving_check);
    const QString modal_check = modal_popup_self_check(window);
    SMOKE_CHECK("M6", 293, modal_check.isEmpty(), "click helper: " + modal_check);
    const QString closing_check = closing_popup_self_check(window);
    SMOKE_CHECK("M6", 294, closing_check.isEmpty(), "click helper: " + closing_check);
    const QString label_check = label_target_self_check(window);
    SMOKE_CHECK("M6", 295, label_check.isEmpty(), "click helper: " + label_check);
    smoke_finish("M6", warnings.get(), window, out_path);
}

} // namespace kestic::smoke
