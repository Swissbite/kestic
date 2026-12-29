// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Qt helpers the product needs from Rust: clipboard, KI18n substitution, local UTC offset and
// the global keyboard handling and the focus of dialogs in the main and settings windows.

#include "src/qt_bridge.h"

#include <KLocalizedString>
#include <QClipboard>
#include <QCoreApplication>
#include <QDateTime>
#include <QDesktopServices>
#include <QGuiApplication>
#include <QHash>
#include <QHoverEvent>
#include <QKeyEvent>
#include <QLocale>
#include <QMetaObject>
#include <QMouseEvent>
#include <QPointer>
#include <QQuickItem>
#include <QQuickWindow>
#include <QStringList>
#include <QTimer>
#include <QUrl>
#include <QVariant>

namespace kestic::bridge {

namespace {

rust::String to_rust_string(const QString& text) {
    const QByteArray utf8 = text.toUtf8();
    return rust::String(utf8.constData(), static_cast<size_t>(utf8.size()));
}

// A page adds its header after its content, so the Tab chain ran through the content before
// the header above it. Stacking the header before the content makes it follow the visible order.
void stack_header_before_content(QQuickItem* page) {
    auto* header = page->property("header").value<QQuickItem*>();
    auto* content = page->property("contentItem").value<QQuickItem*>();
    if (!header || !content || header->parentItem() != page || content->parentItem() != page) {
        return;
    }
    const QList<QQuickItem*> children = page->childItems();
    if (children.indexOf(header) > children.indexOf(content)) {
        header->stackBefore(content);
    }
}

// Stacks the parts of the pages below `item` so that the Tab chain follows the visible order.
void stack_pages_in_visible_order(QQuickItem* item) {
    if (item->inherits("QQuickPage")) {
        stack_header_before_content(item);
        return;
    }
    const QList<QQuickItem*> children = item->childItems();
    for (QQuickItem* child : children) {
        stack_pages_in_visible_order(child);
    }
}

// The item of `popup` that lies directly in the window's overlay, or nullptr.
QQuickItem* overlay_child_of(QObject* popup) {
    auto* item = popup->property("contentItem").value<QQuickItem*>();
    while (item && item->parentItem() && !item->parentItem()->inherits("QQuickOverlay")) {
        item = item->parentItem();
    }
    return item && item->parentItem() ? item : nullptr;
}

void collect_open_popups(QObject* root, QList<QObject*>& out) {
    for (QObject* child : root->children()) {
        if (child->inherits("QQuickPopup") && !child->inherits("QQuickToolTip")
            && child->property("opened").toBool()) {
            out << child;
        }
        collect_open_popups(child, out);
    }
}

// The open popup drawn on top of all others in `win` (the overlay draws its children by z, then
// in order), or nullptr.
QObject* topmost_open_popup(QQuickWindow* win) {
    QList<QObject*> open;
    collect_open_popups(win, open);
    QObject* top = nullptr;
    QQuickItem* top_item = nullptr;
    for (QObject* popup : std::as_const(open)) {
        QQuickItem* item = overlay_child_of(popup);
        if (!item) {
            continue;
        }
        if (!top_item || item->z() > top_item->z()
            || (item->z() == top_item->z()
                && item->parentItem()->childItems().indexOf(item)
                    > top_item->parentItem()->childItems().indexOf(top_item))) {
            top = popup;
            top_item = item;
        }
    }
    return top;
}

// The popup of `win` whose item contains `item`, open or closing, or nullptr.
QObject* popup_containing(QQuickItem* item) {
    QQuickWindow* win = item ? item->window() : nullptr;
    QQuickItem* top = item;
    while (top && top->parentItem() && !top->parentItem()->inherits("QQuickOverlay")) {
        top = top->parentItem();
    }
    if (!win || !top || !top->parentItem()) {
        return nullptr;
    }
    QList<QObject*> popups = win->findChildren<QObject*>();
    for (QObject* popup : std::as_const(popups)) {
        if (!popup->inherits("QQuickPopup") || popup->inherits("QQuickToolTip")) {
            continue;
        }
        QQuickItem* root = overlay_child_of(popup);
        if (root && (root == item || root->isAncestorOf(item))) {
            return popup;
        }
    }
    return nullptr;
}

bool takes_tab_focus(const QQuickItem* item) {
    return item->isVisible() && item->isEnabled() && item->activeFocusOnTab();
}

// The first control below `item` that Tab reaches, in the order of its children, or nullptr.
QQuickItem* first_tab_stop(QQuickItem* item) {
    if (!item || !item->isVisible()) {
        return nullptr;
    }
    if (takes_tab_focus(item)) {
        return item;
    }
    const auto children = item->childItems();
    for (QQuickItem* child : children) {
        if (QQuickItem* found = first_tab_stop(child)) {
            return found;
        }
    }
    return nullptr;
}

// The button below `item` that rejects its dialog box («Cancel»), or nullptr.
QQuickItem* reject_button(QQuickItem* item) {
    if (!item) {
        return nullptr;
    }
    constexpr int reject_role = 1;
    for (QObject* child : item->children()) {
        if (child->inherits("QQuickDialogButtonBoxAttached") && child->property("buttonRole").toInt() == reject_role
            && takes_tab_focus(item)) {
            return item;
        }
    }
    const auto children = item->childItems();
    for (QQuickItem* child : children) {
        if (QQuickItem* found = reject_button(child)) {
            return found;
        }
    }
    return nullptr;
}

// The shown footer button below `item` that triggers `action`.
QQuickItem* button_of_action(QQuickItem* item, QObject* action) {
    if (!item || !action) {
        return nullptr;
    }
    if (item->property("action").value<QObject*>() == action && takes_tab_focus(item)) {
        return item;
    }
    const auto children = item->childItems();
    for (QQuickItem* child : children) {
        if (QQuickItem* found = button_of_action(child, action)) {
            return found;
        }
    }
    return nullptr;
}

// Where the focus goes when `dialog` opens: its `initialFocusItem`, «Cancel» when it sets
// `cancelTakesFocus` (a prompt that removes or discards something), else its first control.
QQuickItem* initial_focus_of(QObject* dialog) {
    if (auto* own = dialog->property("initialFocusItem").value<QQuickItem*>(); own && takes_tab_focus(own)) {
        return own;
    }
    auto* footer = dialog->property("footer").value<QQuickItem*>();
    if (dialog->property("cancelTakesFocus").toBool()) {
        if (QQuickItem* cancel = reject_button(footer)) {
            return cancel;
        }
        // A dialog without a standard «Cancel» names the action that cancels.
        if (QQuickItem* cancel = button_of_action(footer, dialog->property("cancelAction").value<QObject*>())) {
            return cancel;
        }
    }
    if (QQuickItem* first = first_tab_stop(dialog->property("contentItem").value<QQuickItem*>())) {
        return first;
    }
    return first_tab_stop(footer);
}

// Puts the focus into a dialog when it opens and back on the control that opened it when it
// closes, so that a screen reader and the keyboard stay where the user works.
class DialogFocus : public QObject {
public:
    explicit DialogFocus(QObject* parent) : QObject(parent) {}

    void focus_in(QQuickItem* item) {
        QObject* popup = popup_containing(item);
        if (!popup && takes_tab_focus(item)) {
            last_handoff_ = {};
        }
        if (popup && popup->inherits("QQuickDialog") && !open_.contains(popup)) {
            enter(popup);
        }
        last_ = item;
    }

private:
    struct Opener {
        QPointer<QQuickItem> item;
        // The control that opened the menu `item` lies in; it takes the focus once the menu is gone.
        QPointer<QQuickItem> menu_button;
        QMetaObject::Connection closing;
        QMetaObject::Connection gone;
    };

    void enter(QObject* dialog) {
        Opener opener;
        opener.item = last_;
        if (auto* menu = last_ ? last_->property("menu").value<QObject*>() : nullptr) {
            opener.menu_button = menu->property("parent").value<QQuickItem*>();
        }
        QObject* last_popup = last_ ? popup_containing(last_) : nullptr;
        const bool from_other_dialog = last_popup && last_popup != dialog;
        const bool from_fallback_focus = !last_ || !last_->isVisible() || !takes_tab_focus(last_);
        if (!opener.menu_button && from_fallback_focus) {
            if (from_other_dialog && open_.contains(last_popup)) {
                const Opener& prev = open_.value(last_popup);
                opener.item = prev.item;
                opener.menu_button = prev.menu_button;
            } else if (!open_.isEmpty()) {
                for (auto it = open_.constBegin(); it != open_.constEnd(); ++it) {
                    if (it.key() != dialog && (it.value().item || it.value().menu_button)) {
                        opener.item = it.value().item;
                        opener.menu_button = it.value().menu_button;
                        break;
                    }
                }
            } else if (last_handoff_.item || last_handoff_.menu_button) {
                opener.item = last_handoff_.item;
                opener.menu_button = last_handoff_.menu_button;
                last_handoff_ = {};
            }
        }
        QPointer<QQuickItem> root(overlay_child_of(dialog));
        if (!root) {
            return;
        }
        QPointer<QObject> guard(dialog);
        opener.closing = connect(root, &QQuickItem::visibleChanged, this, [this, guard, root] {
            if (root && !root->isVisible()) {
                // The popup hands the focus back to the window after it hid its item.
                const Opener closed = open_.take(guard.data());
                disconnect(closed.closing);
                disconnect(closed.gone);
                if (closed.item || closed.menu_button) {
                    last_handoff_.item = closed.item;
                    last_handoff_.menu_button = closed.menu_button;
                }
                QTimer::singleShot(0, this, [this, guard, closed, root] { leave(guard, closed, root); });
            }
        });
        opener.gone = connect(dialog, &QObject::destroyed, this, [this](QObject* gone) { open_.remove(gone); });
        open_.insert(dialog, opener);
        QPointer<QQuickItem> stale_focus(root->window() ? root->window()->activeFocusItem() : nullptr);
        focus_inside(guard, root, stale_focus, 40);
    }

    // Focuses the initial control of `dialog` once it has opened (its footer is disabled while
    // it opens), unless a control inside already has the focus (for `cancelTakesFocus` dialogs,
    // stale focus remembered from a previous open is still reset to «Cancel»); tries `tries` more times.
    void focus_inside(const QPointer<QObject>& dialog, const QPointer<QQuickItem>& root,
        const QPointer<QQuickItem>& stale_focus, int tries) {
        QTimer::singleShot(0, this, [this, dialog, root, stale_focus, tries] {
            if (!dialog || !root || !root->isVisible()) {
                return;
            }
            QQuickItem* now = root->window() ? root->window()->activeFocusItem() : nullptr;
            const bool allow_stale_reset = dialog->property("cancelTakesFocus").toBool() && now == stale_focus;
            if (!allow_stale_reset
                && now && now != root && root->isAncestorOf(now) && takes_tab_focus(now)) {
                return;
            }
            QQuickItem* first = dialog->property("opened").toBool() ? initial_focus_of(dialog.data()) : nullptr;
            if (first) {
                first->forceActiveFocus(Qt::TabFocusReason);
            } else if (tries > 0) {
                QTimer::singleShot(25, this, [this, dialog, root, stale_focus, tries] {
                    focus_inside(dialog, root, stale_focus, tries - 1);
                });
            }
        });
    }

    void leave(const QPointer<QObject>& dialog, const Opener& opener, const QPointer<QQuickItem>& root) const {
        if (!root) {
            return;
        }
        QQuickWindow* win = root->window();
        QObject* top = win ? topmost_open_popup(win) : nullptr;
        QQuickItem* target = opener.item;
        if (!target || !target->isVisible() || !target->isEnabled()) {
            target = opener.menu_button;
        }
        if (top && top != dialog.data()) {
            // A nested dialog only restores focus when its opener lives inside the still-open top popup.
            if (!target || popup_containing(target) != top) {
                return;
            }
        } else if (!open_.isEmpty()) {
            return;
        }
        QQuickItem* now = win ? win->activeFocusItem() : nullptr;
        // A control the user or the page focused after the dialog keeps the focus.
        const bool moved_on = now && takes_tab_focus(now) && !root->isAncestorOf(now) && now != root;
        if (target && target->isVisible() && target->isEnabled() && !moved_on) {
            target->forceActiveFocus(Qt::OtherFocusReason);
        }
    }

    QPointer<QQuickItem> last_;
    Opener last_handoff_;
    QHash<QObject*, Opener> open_;
};

} // namespace

class KesticKeyNavFilter : public QObject {
public:
    explicit KesticKeyNavFilter(QObject* parent = nullptr) : QObject(parent), dialog_focus_(new DialogFocus(this)) {}

    bool eventFilter(QObject* watched, QEvent* event) override {
        const QEvent::Type et = event->type();
        if (et == QEvent::MouseMove || et == QEvent::HoverMove || et == QEvent::Leave) {
            if (auto* win = qobject_cast<QQuickWindow*>(watched)) {
                forward_pointer_event(win, event);
            }
            return QObject::eventFilter(watched, event);
        }
        if (et == QEvent::FocusIn) {
            if (auto* item = qobject_cast<QQuickItem*>(watched)) {
                dialog_focus_->focus_in(item);
            }
            return QObject::eventFilter(watched, event);
        }
        if (et != QEvent::ShortcutOverride && et != QEvent::KeyPress) {
            return QObject::eventFilter(watched, event);
        }

        auto* ke = static_cast<QKeyEvent*>(event);
        if (et == QEvent::KeyPress && (ke->key() == Qt::Key_Tab || ke->key() == Qt::Key_Backtab)) {
            if (auto* win = qobject_cast<QQuickWindow*>(watched)) {
                stack_pages_in_visible_order(win->contentItem());
            }
        }
        const Qt::KeyboardModifiers mods = ke->modifiers() & ~Qt::KeypadModifier;
        if (mods != Qt::NoModifier) {
            return QObject::eventFilter(watched, event);
        }

        const int key = ke->key();
        if (key == Qt::Key_Tab || key == Qt::Key_Backtab) {
            if (et == QEvent::KeyPress) {
                if (auto* win = qobject_cast<QQuickWindow*>(watched)) {
                    if (win->objectName() == QLatin1String("kesticMainWindow")) {
                        QMetaObject::invokeMethod(win, "cancelFocusRestoreTimer", Qt::DirectConnection);
                    }
                }
            }
            return QObject::eventFilter(watched, event);
        }
        if (key != Qt::Key_Escape && key != Qt::Key_Return && key != Qt::Key_Enter) {
            return QObject::eventFilter(watched, event);
        }

        QQuickWindow* win = qobject_cast<QQuickWindow*>(watched);
        QQuickWindow* target_win = win;
        if (!target_win) {
            if (auto* item = qobject_cast<QQuickItem*>(watched)) {
                target_win = item->window();
            }
        }
        if (!target_win) {
            return QObject::eventFilter(watched, event);
        }
        const QString obj_name = target_win->objectName();
        if (obj_name != QLatin1String("kesticMainWindow")
            && obj_name != QLatin1String("settingsWindow")
            && obj_name != QLatin1String("excludeFolderPickerDialog")
            && obj_name != QLatin1String("wizExcludeFolderPickerDialog")) {
            return QObject::eventFilter(watched, event);
        }

        // Prevent Qt/Kirigami internal Escape shortcuts from hijacking or cycling Escape
        // before KeyPress reaches our handler.
        if (et == QEvent::ShortcutOverride) {
            if (key == Qt::Key_Escape) {
                ke->accept();
                return true;
            }
            return QObject::eventFilter(watched, event);
        }

        // Only handle top-level QQuickWindow delivery on KeyPress so each keypress fires once.
        if (!win || ke->isAutoRepeat()) {
            return QObject::eventFilter(watched, event);
        }

        if (key == Qt::Key_Escape) {
            QVariant handled = false;
            if (obj_name == QLatin1String("settingsWindow")
                || obj_name == QLatin1String("excludeFolderPickerDialog")
                || obj_name == QLatin1String("wizExcludeFolderPickerDialog")) {
                QMetaObject::invokeMethod(
                    win,
                    "handleEscape",
                    Qt::DirectConnection,
                    Q_RETURN_ARG(QVariant, handled)
                );
            } else {
                QVariant menu_focused = false;
                QMetaObject::invokeMethod(
                    win,
                    "isMenuPopupFocused",
                    Qt::DirectConnection,
                    Q_RETURN_ARG(QVariant, menu_focused)
                );
                if (menu_focused.toBool()) {
                    return false;
                }
                QMetaObject::invokeMethod(
                    win,
                    "handleGlobalEscape",
                    Qt::DirectConnection,
                    Q_RETURN_ARG(QVariant, handled),
                    Q_ARG(QVariant, QVariant::fromValue(topmost_open_popup(win)))
                );
            }
            if (handled.toBool()) {
                ke->accept();
                return true;
            }
            return false;
        }

        // Key_Return / Key_Enter: activate focused control if appropriate.
        QVariant can_activate = false;
        QMetaObject::invokeMethod(
            win,
            "canActivateFocusedControlWithReturn",
            Qt::DirectConnection,
            Q_RETURN_ARG(QVariant, can_activate)
        );
        if (can_activate.toBool()) {
            QMetaObject::invokeMethod(
                win,
                "activateFocusedControlWithReturn",
                Qt::DirectConnection
            );
            ke->accept();
            return true;
        }
        return false;
    }

private:
    QObject* pointer_tracker_for(QQuickWindow* win) {
        if (!win) {
            return nullptr;
        }
        if (auto it = pointer_trackers_.constFind(win); it != pointer_trackers_.constEnd() && it.value()) {
            return it.value().data();
        }
        QObject* tracker = nullptr;
        if (QQuickItem* content = win->contentItem()) {
            const QList<QQuickItem*> layers = content->childItems();
            for (QQuickItem* layer : layers) {
                if (!layer->inherits("QQuickOverlay")) {
                    continue;
                }
                const QList<QQuickItem*> overlay_kids = layer->childItems();
                for (QQuickItem* kid : overlay_kids) {
                    if (kid->objectName() == QLatin1String("kesticToolTipPointerTracker")) {
                        tracker = kid;
                        break;
                    }
                }
                if (tracker) {
                    break;
                }
            }
        }
        if (tracker) {
            if (!pointer_trackers_.contains(win)) {
                connect(win, &QObject::destroyed, this, [this, win] { pointer_trackers_.remove(win); });
            }
            pointer_trackers_.insert(win, tracker);
        }
        return tracker;
    }

    void forward_pointer_event(QQuickWindow* win, QEvent* event) {
        const QEvent::Type et = event->type();
        if (et == QEvent::MouseMove) {
            auto* me = static_cast<QMouseEvent*>(event);
            if (me->source() == Qt::MouseEventSynthesizedBySystem
                || me->source() == Qt::MouseEventSynthesizedByQt) {
                return;
            }
            notify_window_pointer_switch(win);
            if (QObject* tracker = pointer_tracker_for(win)) {
                const QPointF pos = me->position();
                QMetaObject::invokeMethod(
                    tracker, "recordMove", Qt::DirectConnection,
                    Q_ARG(QVariant, pos.x()), Q_ARG(QVariant, pos.y()));
            }
        } else if (et == QEvent::HoverMove) {
            notify_window_pointer_switch(win);
            if (QObject* tracker = pointer_tracker_for(win)) {
                auto* he = static_cast<QHoverEvent*>(event);
                const QPointF pos = he->position();
                QMetaObject::invokeMethod(
                    tracker, "recordMove", Qt::DirectConnection,
                    Q_ARG(QVariant, pos.x()), Q_ARG(QVariant, pos.y()));
            }
        } else if (et == QEvent::Leave) {
            if (last_pointer_window_ == win) {
                last_pointer_window_.clear();
            }
            if (QObject* tracker = pointer_tracker_for(win)) {
                QMetaObject::invokeMethod(tracker, "recordLeave", Qt::DirectConnection);
            }
        }
    }

    void notify_window_pointer_switch(QQuickWindow* win) {
        if (last_pointer_window_ && last_pointer_window_ != win) {
            if (QObject* prev_tracker = pointer_tracker_for(last_pointer_window_)) {
                QMetaObject::invokeMethod(prev_tracker, "recordLeave", Qt::DirectConnection);
            }
        }
        last_pointer_window_ = win;
    }

    DialogFocus* dialog_focus_;
    QHash<QQuickWindow*, QPointer<QObject>> pointer_trackers_;
    QPointer<QQuickWindow> last_pointer_window_;
};

void copy_to_clipboard(rust::Str text) {
    const QString qtext = QString::fromUtf8(text.data(), static_cast<qsizetype>(text.size()));
    if (QClipboard* clipboard = QGuiApplication::clipboard()) {
        clipboard->setText(qtext);
    }
}

bool open_external_url(rust::Str url) {
    const QString qurl = QString::fromUtf8(url.data(), static_cast<qsizetype>(url.size()));
    const QUrl parsed(qurl, QUrl::StrictMode);
    if (!parsed.isValid()
        || (parsed.scheme() != QStringLiteral("https")
            && parsed.scheme() != QStringLiteral("file"))) {
        return false;
    }
    return QDesktopServices::openUrl(parsed);
}

bool has_open_popup_in_active_window() {
    QWindow* active = QGuiApplication::focusWindow();
    auto* win = qobject_cast<QQuickWindow*>(active);
    return win && topmost_open_popup(win) != nullptr;
}

rust::String i18n_subs(rust::Str msgid, rust::Slice<const rust::Str> args) {
    const QByteArray raw(msgid.data(), static_cast<qsizetype>(msgid.size()));
    KLocalizedString localized = ki18n(raw.constData());
    for (const rust::Str& arg : args) {
        localized = localized.subs(QString::fromUtf8(arg.data(), static_cast<qsizetype>(arg.size())));
    }
    return to_rust_string(localized.toString());
}

rust::String i18np_subs(rust::Str singular, rust::Str plural, std::int64_t n, rust::Slice<const rust::Str> args) {
    const QByteArray raw_singular(singular.data(), static_cast<qsizetype>(singular.size()));
    const QByteArray raw_plural(plural.data(), static_cast<qsizetype>(plural.size()));
    KLocalizedString localized = ki18np(raw_singular.constData(), raw_plural.constData());
    localized = localized.subs(static_cast<qlonglong>(n));
    for (const rust::Str& arg : args) {
        localized = localized.subs(QString::fromUtf8(arg.data(), static_cast<qsizetype>(arg.size())));
    }
    return to_rust_string(localized.toString());
}

rust::String format_count(std::int64_t n) {
    return to_rust_string(QLocale().toString(static_cast<qlonglong>(n)));
}

rust::String format_decimal(double value, std::int32_t decimals) {
    return to_rust_string(QLocale().toString(value, 'f', decimals));
}

rust::String format_date(std::int32_t year, std::int32_t month, std::int32_t day, bool long_format) {
    const QLocale::FormatType type = long_format ? QLocale::LongFormat : QLocale::ShortFormat;
    return to_rust_string(QLocale().toString(QDate(year, month, day), type));
}

std::int32_t local_offset_seconds(std::int64_t unix_secs) {
    const QDateTime dt = QDateTime::fromSecsSinceEpoch(static_cast<qint64>(unix_secs)).toLocalTime();
    return static_cast<std::int32_t>(dt.offsetFromUtc());
}

rust::Vec<rust::String> ui_languages() {
    rust::Vec<rust::String> out;
    const QStringList langs = QLocale().uiLanguages();
    out.reserve(static_cast<size_t>(langs.size()));
    for (const QString& lang : langs) {
        out.push_back(to_rust_string(lang));
    }
    return out;
}

void install_keyboard_handlers(QQmlApplicationEngine& engine) {
    if (QCoreApplication* app = QCoreApplication::instance()) {
        app->installEventFilter(new KesticKeyNavFilter(&engine));
    }
}

} // namespace kestic::bridge
