// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#include "src/smoke/smoke_layout_invariants.h"
#include "src/smoke/smoke_m6.h"
#include <QCoreApplication>
#include <QQmlListReference>
#include <QRectF>
#include <algorithm>
#include <cmath>
#include <cstdio>
#include <utility>

namespace kestic::smoke {

QString LayoutViolation::format() const {
    const QString name_part = object_name.isEmpty() ? QStringLiteral("<unnamed>") : object_name;
    const QString text_part = text_sample.isEmpty()
        ? QString()
        : QStringLiteral(" text='%1'").arg(text_sample);
    return QStringLiteral("[%1 | %2 | %3] %4: item='%5' (%6)%7 — %8")
        .arg(screen_name, layout_mode, lang, rule, name_part, class_name, text_part, detail);
}

namespace {

constexpr double kMinVisibleOpacity = 0.01;
constexpr int kFlickVerticalOnly = 2;
constexpr int kScrollBarAlwaysOff = 1;
constexpr int kGridFlowTopToBottom = 2;

QString item_identifier(const QQuickItem* item, const QQuickItem* root) {
    if (!item) {
        return QStringLiteral("<null>");
    }
    if (!item->objectName().isEmpty()) {
        return item->objectName();
    }
    for (const QQuickItem* p = item->parentItem(); p && p != root; p = p->parentItem()) {
        if (!p->objectName().isEmpty()) {
            return QStringLiteral("<unnamed in %1>").arg(p->objectName());
        }
    }
    return QStringLiteral("<unnamed>");
}

QString sample_text(const QQuickItem* item) {
    if (!item) {
        return QString();
    }
    QString txt = item->property("text").toString();
    if (txt.isEmpty()) {
        txt = item->property("displayText").toString();
    }
    txt = txt.simplified();
    if (txt.size() > 48) {
        txt = txt.left(45) + QStringLiteral("...");
    }
    return txt;
}

bool has_named_opt_out(const QQuickItem* item, const QStringList& allowlist) {
    return item && !item->objectName().isEmpty() && allowlist.contains(item->objectName());
}

bool has_bool_prop(const QObject* obj, const char* prop) {
    const QVariant v = obj ? obj->property(prop) : QVariant();
    return v.isValid() && v.toBool();
}

double real_prop(const QObject* obj, const char* prop) {
    const QVariant v = obj ? obj->property(prop) : QVariant();
    return v.isValid() ? v.toDouble() : 0.0;
}

QQuickItem* overlay_item_of(QQuickWindow* window) {
    if (!window || !window->contentItem()) {
        return nullptr;
    }
    const QList<QQuickItem*> children = window->contentItem()->childItems();
    for (QQuickItem* child : children) {
        if (child->inherits("QQuickOverlay")) {
            return child;
        }
    }
    return nullptr;
}

bool is_open_dialog_layer(QQuickItem* layer) {
    if (!layer || !layer->inherits("QQuickPopupItem") || !layer->isVisible()
        || layer->opacity() <= kMinVisibleOpacity || layer->width() <= 0.0 || layer->height() <= 0.0) {
        return false;
    }
    QObject* popup = layer->parent();
    if (!popup) {
        return false;
    }
    // Exclude transient tooltips and menus so they never mask active page checks.
    if (popup->inherits("QQuickToolTip") || popup->inherits("QQuickMenu")) {
        return false;
    }
    if (!popup->inherits("QQuickDialog") && !popup->property("modal").toBool()) {
        return false;
    }
    const QVariant opened = popup->property("opened");
    if (opened.isValid() && !opened.toBool()) {
        return false;
    }
    return true;
}

// Finds a visible vertical QQuickScrollBar overlaying `flick` on its right side, and returns
// its left x-coordinate in `flick`'s coordinates (or `flick->width()` when no scrollbar overlaps).
double vertical_scrollbar_left_in(QQuickItem* flick) {
    if (!flick) {
        return 0.0;
    }
    const double vp_w = flick->width();
    if (!flick->inherits("QQuickFlickable")) {
        return vp_w;
    }
    const double content_h = flick->property("contentHeight").toDouble();
    if (content_h <= flick->height() + 0.5) {
        return vp_w;
    }

    double min_bar_left = vp_w;
    auto inspect_candidate = [&](QQuickItem* cand) {
        if (!cand || !cand->inherits("QQuickScrollBar") || !cand->isVisible()
            || cand->opacity() <= kMinVisibleOpacity || cand->width() <= 0.0 || cand->height() <= 0.0) {
            return;
        }
        if (cand->property("orientation").toInt() != static_cast<int>(Qt::Vertical)) {
            return;
        }
        const double size_ratio = cand->property("size").toDouble();
        if (size_ratio >= 0.999) {
            return;
        }
        const double bar_left = cand->mapToItem(flick, QPointF(0.0, 0.0)).x();
        const double bar_right = cand->mapToItem(flick, QPointF(cand->width(), 0.0)).x();
        if (bar_left >= vp_w * 0.5 && bar_left < min_bar_left && bar_right <= vp_w + 2.0) {
            min_bar_left = bar_left;
        }
    };

    const QList<QQuickItem*> flick_children = flick->childItems();
    for (QQuickItem* child : flick_children) {
        inspect_candidate(child);
    }
    if (QQuickItem* parent = flick->parentItem()) {
        const QList<QQuickItem*> siblings = parent->childItems();
        for (QQuickItem* sib : siblings) {
            if (sib != flick) {
                inspect_candidate(sib);
            }
        }
    }
    return min_bar_left;
}

// True when `container` explicitly disables horizontal scrolling via `ScrollBar.horizontal.policy`.
bool horizontal_scrollbar_disabled(QQuickItem* container, QQuickItem* inner_flick) {
    auto check_children = [](QQuickItem* parent) {
        if (!parent) {
            return false;
        }
        const QList<QQuickItem*> children = parent->childItems();
        for (QQuickItem* child : children) {
            if (child->inherits("QQuickScrollBar")
                && child->property("orientation").toInt() == static_cast<int>(Qt::Horizontal)
                && child->property("policy").toInt() == kScrollBarAlwaysOff) {
                return true;
            }
        }
        return false;
    };
    return check_children(container) || check_children(inner_flick);
}

bool flickable_scrolls_horizontally(QQuickItem* flick) {
    if (!flick || !flick->inherits("QQuickFlickable")) {
        return false;
    }
    if (flick->inherits("QQuickListView")) {
        if (flick->property("orientation").toInt() != static_cast<int>(Qt::Horizontal)) {
            return false;
        }
    } else if (flick->inherits("QQuickGridView")) {
        if (flick->property("flow").toInt() != kGridFlowTopToBottom) {
            return false;
        }
    }
    const int dir = flick->property("flickableDirection").toInt();
    const double cw = flick->property("contentWidth").toDouble();
    return dir != kFlickVerticalOnly && cw > flick->width() + 1.0;
}

bool is_horizontally_scrollable_container(QQuickItem* item, QQuickItem* current_viewport) {
    if (!item || item == current_viewport) {
        return false;
    }
    if (item->inherits("QQuickScrollView")) {
        auto* content = item->property("contentItem").value<QQuickItem*>();
        if (!content || !content->inherits("QQuickFlickable")) {
            return false;
        }
        if (horizontal_scrollbar_disabled(item, content)) {
            return false;
        }
        return flickable_scrolls_horizontally(content);
    }
    if (item->inherits("QQuickFlickable")) {
        QQuickItem* scroll_parent = (item->parentItem() && item->parentItem()->inherits("QQuickScrollView"))
            ? item->parentItem()
            : nullptr;
        if (horizontal_scrollbar_disabled(item, scroll_parent)) {
            return false;
        }
        return flickable_scrolls_horizontally(item);
    }
    return false;
}

bool is_descendant_of_class(const QQuickItem* item, const QQuickItem* stop_at, const char* class_name) {
    for (const QQuickItem* p = item ? item->parentItem() : nullptr; p && p != stop_at; p = p->parentItem()) {
        if (p->inherits(class_name)) {
            return true;
        }
    }
    return false;
}

bool is_page_container(const QQuickItem* item) {
    if (!item) {
        return false;
    }
    const QLatin1String cls(item->metaObject()->className());
    return cls.contains(QLatin1String("ColumnView")) || item->inherits("QQuickSwipeView")
        || item->inherits("QQuickStackView");
}

// Skips only items scrolled completely out vertically (e.g. recycled ListView rows) or hidden
// off-screen in a page container. Horizontal push-off inside a regular `clip: true` box is
// intentionally NOT skipped so clipping overflows are still caught.
bool is_clipped_completely_outside_ancestor(
    const QQuickItem* item,
    const QQuickItem* root,
    const QQuickItem* viewport
) {
    for (const QQuickItem* anc = item->parentItem(); anc; anc = anc->parentItem()) {
        if (anc->clip() && anc != viewport) {
            const QRectF mapped = item->mapRectToItem(anc, QRectF(0.0, 0.0, item->width(), item->height()));
            const QRectF anc_rect(0.0, 0.0, anc->width(), anc->height());
            if (is_page_container(anc)) {
                if (!mapped.intersects(anc_rect)) {
                    return true;
                }
            } else if (mapped.bottom() <= 0.0 || mapped.top() >= anc_rect.height()) {
                return true;
            }
        }
        if (anc == root) {
            break;
        }
    }
    return false;
}

bool is_inactive_column_page(const QQuickItem* item, const QQuickItem* root) {
    if (!item || item == root) {
        return false;
    }
    if (item->inherits("QQuickPage") && !item->isEnabled()) {
        const QQuickItem* p = item->parentItem();
        if (p && QLatin1String(p->metaObject()->className()).contains(QLatin1String("ColumnView"))) {
            return true;
        }
    }
    return false;
}

bool is_squash_checked_control(const QQuickItem* item) {
    if (!item) {
        return false;
    }
    return item->inherits("QQuickButton") || item->inherits("QQuickTabButton")
        || item->inherits("QQuickSpinBox");
}

struct WalkContext {
    const LayoutInvariantOptions& opts;
    QQuickItem* root = nullptr;
    QQuickItem* viewport = nullptr;
    double viewport_width = 0.0;
    double usable_right = 0.0;
    bool has_overlapping_scrollbar = false;
    QList<LayoutViolation> violations;

    void add_violation(const QQuickItem* item, const QString& rule, const QString& detail) {
        violations.append(LayoutViolation {
            opts.screen_name,
            opts.layout_mode,
            opts.lang,
            item_identifier(item, root),
            QString::fromLatin1(item->metaObject()->className()),
            sample_text(item),
            rule,
            detail,
        });
    }

    void check_horizontal_bounds(const QQuickItem* item, double left, double right) {
        const double tol = opts.tolerance_px;
        if (opts.check_left_edge && left < -tol) {
            add_violation(
                item,
                QStringLiteral("left-overflow"),
                QStringLiteral("left=%1 < 0 (viewport=[0, %2], tol=%3)")
                    .arg(left, 0, 'f', 1)
                    .arg(viewport_width, 0, 'f', 1)
                    .arg(tol, 0, 'f', 1)
            );
        }
        if (opts.check_right_edge && right > usable_right + tol) {
            const bool scrollbar_issue = has_overlapping_scrollbar && right <= viewport_width + tol;
            add_violation(
                item,
                scrollbar_issue ? QStringLiteral("scrollbar-overlap") : QStringLiteral("right-overflow"),
                scrollbar_issue
                    ? QStringLiteral("right=%1 > scrollbarLeft=%2 (viewport=%3, tol=%4)")
                          .arg(right, 0, 'f', 1)
                          .arg(usable_right, 0, 'f', 1)
                          .arg(viewport_width, 0, 'f', 1)
                          .arg(tol, 0, 'f', 1)
                    : QStringLiteral("right=%1 > viewport=%2 (tol=%3)")
                          .arg(right, 0, 'f', 1)
                          .arg(usable_right, 0, 'f', 1)
                          .arg(tol, 0, 'f', 1)
            );
        }
    }

    void walk(QQuickItem* item, bool in_horiz_scroll, bool ancestor_allow_elide, bool ancestor_allow_overflow) {
        if (!item || !item->isVisible() || item->opacity() <= kMinVisibleOpacity
            || item->width() <= 0.0 || item->height() <= 0.0) {
            return;
        }
        if (has_bool_prop(item, "smokeSkipLayoutCheck") || has_named_opt_out(item, opts.skip_subtree_objects)) {
            return;
        }
        if (item->inherits("QQuickScrollBar")) {
            return;
        }
        if (item != root && item->inherits("QQuickPopupItem")) {
            return;
        }
        if (is_inactive_column_page(item, root)) {
            return;
        }
        if (item != root && is_clipped_completely_outside_ancestor(item, root, viewport)) {
            return;
        }

        const bool allow_elide = ancestor_allow_elide || has_bool_prop(item, "smokeAllowElide")
            || has_named_opt_out(item, opts.allow_elide_objects);
        const bool allow_overflow = ancestor_allow_overflow || has_bool_prop(item, "smokeAllowLayoutOverflow")
            || has_named_opt_out(item, opts.allow_overflow_objects);

        const double tol = opts.tolerance_px;
        const double left = item->mapToItem(viewport, QPointF(0.0, 0.0)).x();
        const double right = item->mapToItem(viewport, QPointF(item->width(), 0.0)).x();

        const bool starts_horiz_scroll = !in_horiz_scroll && is_horizontally_scrollable_container(item, viewport);
        if (starts_horiz_scroll && !allow_overflow) {
            check_horizontal_bounds(item, left, right);
        }

        if (!in_horiz_scroll && !starts_horiz_scroll) {
            const bool is_control = item->inherits("QQuickAbstractButton")
                || item->inherits("QQuickTextField")
                || item->inherits("QQuickSpinBox")
                || item->inherits("QQuickComboBox");

            if (is_control) {
                if (!allow_overflow) {
                    check_horizontal_bounds(item, left, right);
                }
                if (opts.check_control_min_width && !allow_elide && !allow_overflow
                    && is_squash_checked_control(item)) {
                    const double imp_w = item->implicitWidth();
                    if (imp_w > 0.0 && item->width() < imp_w - tol) {
                        add_violation(
                            item,
                            QStringLiteral("control-squashed"),
                            QStringLiteral("width=%1 < implicitWidth=%2 (tol=%3)")
                                .arg(item->width(), 0, 'f', 1)
                                .arg(imp_w, 0, 'f', 1)
                                .arg(tol, 0, 'f', 1)
                        );
                    }
                }
            } else if (item->inherits("QQuickTextEdit")) {
                if (!allow_overflow) {
                    check_horizontal_bounds(item, left, right);
                    if (opts.check_text_painted_width) {
                        const double cw = item->property("contentWidth").toDouble();
                        const double lpad = real_prop(item, "leftPadding");
                        const double rpad = real_prop(item, "rightPadding");
                        const double avail_w = std::max(0.0, item->width() - lpad - rpad);
                        if (cw > avail_w + tol || left + lpad + cw > usable_right + tol) {
                            add_violation(
                                item,
                                QStringLiteral("text-edit-overflow"),
                                QStringLiteral("contentWidth=%1 availWidth=%2 left+pad+cw=%3 viewport=%4 (tol=%5)")
                                    .arg(cw, 0, 'f', 1)
                                    .arg(avail_w, 0, 'f', 1)
                                    .arg(left + lpad + cw, 0, 'f', 1)
                                    .arg(usable_right, 0, 'f', 1)
                                    .arg(tol, 0, 'f', 1)
                            );
                        }
                    }
                }
            } else if (item->inherits("QQuickText")) {
                const bool inside_text_input = is_descendant_of_class(item, root, "QQuickTextField")
                    || is_descendant_of_class(item, root, "QQuickSpinBox");
                const QString text = item->property("text").toString();
                if (!inside_text_input && !text.isEmpty()) {
                    if (!allow_overflow) {
                        check_horizontal_bounds(item, left, right);
                        const int elide = item->property("elide").toInt();
                        if (opts.check_text_painted_width && elide == static_cast<int>(Qt::ElideNone)) {
                            const double pw = item->property("paintedWidth").toDouble();
                            const double lpad = real_prop(item, "leftPadding");
                            const double rpad = real_prop(item, "rightPadding");
                            const double avail_w = std::max(0.0, item->width() - lpad - rpad);
                            if (pw > avail_w + tol || left + lpad + pw > usable_right + tol) {
                                add_violation(
                                    item,
                                    QStringLiteral("painted-width-overflow"),
                                    QStringLiteral("paintedWidth=%1 availWidth=%2 left+pad+pw=%3 viewport=%4 (tol=%5)")
                                        .arg(pw, 0, 'f', 1)
                                        .arg(avail_w, 0, 'f', 1)
                                        .arg(left + lpad + pw, 0, 'f', 1)
                                        .arg(usable_right, 0, 'f', 1)
                                        .arg(tol, 0, 'f', 1)
                                );
                            }
                        }
                    }
                    if (opts.check_truncation && !allow_elide && !allow_overflow
                        && item->property("truncated").toBool()) {
                        add_violation(
                            item,
                            QStringLiteral("text-truncated"),
                            QStringLiteral("truncated=true itemWidth=%1 implicitWidth=%2")
                                .arg(item->width(), 0, 'f', 1)
                                .arg(item->implicitWidth(), 0, 'f', 1)
                        );
                    }
                }
            }
        }

        const bool child_horiz_scroll = in_horiz_scroll || starts_horiz_scroll;
        const QList<QQuickItem*> children = item->childItems();
        for (QQuickItem* child : children) {
            walk(child, child_horiz_scroll, allow_elide, allow_overflow);
        }
    }
};

QList<LayoutViolation> run_page_check_settled(
    QQuickItem* root,
    QQuickItem* viewport,
    const LayoutInvariantOptions& opts
) {
    QList<LayoutViolation> empty;
    if (!root) {
        return empty;
    }
    QQuickItem* vp = viewport ? viewport : root;
    const double vp_w = vp->width();
    if (vp_w <= 0.0) {
        return empty;
    }
    const double sb_left = opts.check_scrollbar_clearance ? vertical_scrollbar_left_in(vp) : vp_w;
    WalkContext ctx {
        opts,
        root,
        vp,
        vp_w,
        std::min(vp_w, sb_left),
        sb_left < vp_w - 0.5,
        {},
    };
    ctx.walk(root, false, false, false);
    return ctx.violations;
}

QQuickItem* unwrap_dialog_content_viewport(QQuickItem* content) {
    if (!content) {
        return nullptr;
    }
    if (content->inherits("QQuickScrollView")) {
        if (auto* flick = qvariant_cast<QQuickItem*>(content->property("contentItem"));
            flick && flick->inherits("QQuickFlickable") && flick->width() > 0.0) {
            return flick;
        }
    }
    return content;
}

} // namespace

void settle_for_layout(QQuickWindow* window, QQuickItem* root) {
    if (!window) {
        return;
    }
    (void)wait_until([&] {
        return finish_incubation(window) && !pages_moving(window);
    }, 3000);
    // Two polish/layout passes let async FormLayout / Kirigami relayouts converge.
    (void)window->grabWindow();
    QCoreApplication::processEvents(QEventLoop::AllEvents, 50);
    (void)finish_incubation(window);
    QQuickItem* target = root;
    if (!target) {
        target = active_open_dialog_item(window);
    }
    if (!target) {
        const QList<QQuickItem*> active = visible_active_pages(window);
        if (!active.isEmpty()) {
            target = active.constFirst();
        }
    }
    if (target && target->isVisible()) {
        (void)wait_settled(window, target, 1500);
    }
    (void)window->grabWindow();
    QCoreApplication::processEvents(QEventLoop::AllEvents, 20);
}

QQuickItem* active_page_viewport(QQuickItem* page) {
    if (!page) {
        return nullptr;
    }
    if (auto* flick = qvariant_cast<QQuickItem*>(page->property("flickable"))) {
        if (flick->width() > 0.0) {
            return flick;
        }
    }
    if (auto* content = qvariant_cast<QQuickItem*>(page->property("contentItem"))) {
        if (content->width() > 0.0) {
            return content;
        }
    }
    return page;
}

QQuickItem* active_open_dialog_item(QQuickWindow* window) {
    QQuickItem* overlay = overlay_item_of(window);
    if (!overlay) {
        return nullptr;
    }
    QList<QQuickItem*> layers = overlay->childItems();
    std::stable_sort(layers.begin(), layers.end(), [](const QQuickItem* a, const QQuickItem* b) {
        return a->z() < b->z();
    });
    for (auto it = layers.crbegin(); it != layers.crend(); ++it) {
        if (is_open_dialog_layer(*it)) {
            return *it;
        }
    }
    return nullptr;
}

QList<QQuickItem*> visible_active_pages(QQuickWindow* window) {
    QList<QQuickItem*> pages;
    if (!window) {
        return pages;
    }

    auto collect_from_stack = [&](QObject* stack, bool single_column) {
        if (!stack) {
            return;
        }
        const int depth = stack->property("depth").toInt();
        if (depth <= 0) {
            return;
        }
        const QQmlListReference items(stack, "items");
        if (single_column) {
            int idx = stack->property("currentIndex").toInt();
            if (idx < 0 || idx >= items.count()) {
                idx = items.count() - 1;
            }
            if (auto* pg = qobject_cast<QQuickItem*>(items.at(idx)); pg && pg->isVisible()) {
                pages.append(pg);
            }
            return;
        }
        const QRectF win_rect(0.0, 0.0, window->width(), window->height());
        for (int i = 0; i < items.count(); ++i) {
            auto* pg = qobject_cast<QQuickItem*>(items.at(i));
            if (!pg || !pg->isVisible() || !pg->isEnabled() || pg->width() <= 0.0 || pg->height() <= 0.0) {
                continue;
            }
            const QRectF r = scene_rect(pg);
            if (r.intersects(win_rect)) {
                pages.append(pg);
            }
        }
    };

    if (window->property("inWizardLayer").toBool()) {
        if (QQuickItem* wiz_stack = lookup(window, "wizardPageStack")) {
            collect_from_stack(wiz_stack, true);
            if (!pages.isEmpty()) {
                return pages;
            }
        }
    }

    if (QObject* stack = page_stack(window)) {
        const bool narrow = window->property("narrowMode").toBool();
        collect_from_stack(stack, narrow);
        if (!pages.isEmpty()) {
            return pages;
        }
    }

    if (QQuickItem* content = window->contentItem()) {
        pages.append(content);
    }
    return pages;
}

QList<LayoutViolation> check_page_layout_invariants(
    QQuickWindow* window,
    QQuickItem* root,
    QQuickItem* viewport,
    const LayoutInvariantOptions& opts
) {
    if (!window || !root) {
        return {};
    }
    settle_for_layout(window, root);
    return run_page_check_settled(root, viewport, opts);
}

int assert_page_layout_invariants(
    QQuickWindow* window,
    QQuickItem* root,
    QQuickItem* viewport,
    const LayoutInvariantOptions& opts,
    int fail_code
) {
    const QList<LayoutViolation> violations = check_page_layout_invariants(window, root, viewport, opts);
    for (const LayoutViolation& v : violations) {
        std::fprintf(stderr, "LAYOUT VIOLATION: %s\n", qPrintable(v.format()));
    }
    return violations.isEmpty() ? 0 : fail_code;
}

QList<LayoutViolation> check_window_layout_invariants(
    QQuickWindow* window,
    const LayoutInvariantOptions& opts
) {
    QList<LayoutViolation> all;
    if (!window) {
        return all;
    }
    settle_for_layout(window);

    if (QQuickItem* dialog_item = active_open_dialog_item(window)) {
        QObject* popup = dialog_item->parent();
        const QRectF dlg_rect = scene_rect(dialog_item);
        const double tol = opts.tolerance_px;
        const QString dlg_name = popup && !popup->objectName().isEmpty()
            ? popup->objectName()
            : item_identifier(dialog_item, window->contentItem());
        const QString dlg_class = QString::fromLatin1(
            (popup ? popup->metaObject() : dialog_item->metaObject())->className()
        );
        if (opts.check_left_edge && dlg_rect.left() < -tol) {
            all.append(LayoutViolation {
                opts.screen_name,
                opts.layout_mode,
                opts.lang,
                dlg_name,
                dlg_class,
                popup ? popup->property("title").toString() : QString(),
                QStringLiteral("left-overflow"),
                QStringLiteral("dialog left=%1 < 0 (window=%2, tol=%3)")
                    .arg(dlg_rect.left(), 0, 'f', 1)
                    .arg(window->width())
                    .arg(tol, 0, 'f', 1),
            });
        }
        if (opts.check_right_edge && dlg_rect.right() > window->width() + tol) {
            all.append(LayoutViolation {
                opts.screen_name,
                opts.layout_mode,
                opts.lang,
                dlg_name,
                dlg_class,
                popup ? popup->property("title").toString() : QString(),
                QStringLiteral("right-overflow"),
                QStringLiteral("dialog right=%1 > window=%2 (tol=%3)")
                    .arg(dlg_rect.right(), 0, 'f', 1)
                    .arg(window->width())
                    .arg(tol, 0, 'f', 1),
            });
        }

        auto* content = popup ? qvariant_cast<QQuickItem*>(popup->property("contentItem")) : nullptr;
        auto* header = popup ? qvariant_cast<QQuickItem*>(popup->property("header")) : nullptr;
        auto* footer = popup ? qvariant_cast<QQuickItem*>(popup->property("footer")) : nullptr;
        if (content) {
            QQuickItem* content_vp = unwrap_dialog_content_viewport(content);
            QQuickItem* content_root = content_vp;
            if (content_vp && content_vp->inherits("QQuickFlickable")) {
                if (auto* flick_content = qvariant_cast<QQuickItem*>(content_vp->property("contentItem"))) {
                    content_root = flick_content;
                }
            }
            all.append(run_page_check_settled(content_root, content_vp, opts));
        } else {
            all.append(run_page_check_settled(dialog_item, dialog_item, opts));
        }
        if (header && header->isVisible() && header->width() > 0.0) {
            all.append(run_page_check_settled(header, dialog_item, opts));
        }
        if (footer && footer->isVisible() && footer->width() > 0.0) {
            all.append(run_page_check_settled(footer, dialog_item, opts));
        }
        return all;
    }

    const QList<QQuickItem*> pages = visible_active_pages(window);
    for (QQuickItem* page : pages) {
        QQuickItem* vp = active_page_viewport(page);
        QQuickItem* content_root = vp;
        if (vp && vp->inherits("QQuickFlickable")) {
            if (auto* flick_content = qvariant_cast<QQuickItem*>(vp->property("contentItem"))) {
                content_root = flick_content;
            }
        }
        all.append(run_page_check_settled(content_root, vp, opts));
        if (auto* header = qvariant_cast<QQuickItem*>(page->property("header"));
            header && header->isVisible() && header->width() > 0.0) {
            all.append(run_page_check_settled(header, page, opts));
        }
        if (auto* footer = qvariant_cast<QQuickItem*>(page->property("footer"));
            footer && footer->isVisible() && footer->width() > 0.0) {
            all.append(run_page_check_settled(footer, page, opts));
        }
    }
    return all;
}

int assert_window_layout_invariants(
    QQuickWindow* window,
    const LayoutInvariantOptions& opts,
    int fail_code
) {
    const QList<LayoutViolation> violations = check_window_layout_invariants(window, opts);
    for (const LayoutViolation& v : violations) {
        std::fprintf(stderr, "LAYOUT VIOLATION: %s\n", qPrintable(v.format()));
    }
    return violations.isEmpty() ? 0 : fail_code;
}

QString layout_invariants_self_check(QQuickWindow* window) {
    if (!window) {
        return QStringLiteral("null window");
    }
    const char* const kProbeQml = R"QML(
        import QtQuick
        import QtQuick.Controls as Controls
        Item {
            id: probe
            width: 300
            height: 240
            z: 9999

            Item {
                id: cleanBox
                objectName: "probeCleanBox"
                width: 300
                height: 240
                Controls.Label {
                    objectName: "probeCleanLabel"
                    x: 8; y: 8; width: 280
                    text: "Short label"
                    textFormat: Text.PlainText
                }
                Controls.Button {
                    objectName: "probeCleanButton"
                    x: 8; y: 40
                    text: "OK"
                }
                Controls.Label {
                    objectName: "probeHiddenOverflow"
                    x: 280; y: 80; width: 200
                    opacity: 0.0
                    text: "Hidden overflowing text"
                    textFormat: Text.PlainText
                }
                Controls.Label {
                    objectName: "probeOptOutElide"
                    property bool smokeAllowElide: true
                    x: 8; y: 110; width: 40
                    elide: Text.ElideRight
                    text: "Very long intentionally elided path /home/user/documents"
                    textFormat: Text.PlainText
                }
                Controls.ScrollView {
                    objectName: "probeHorizScroll"
                    x: 8; y: 140; width: 280; height: 40
                    Controls.TextArea {
                        objectName: "probeHorizTextArea"
                        wrapMode: TextEdit.NoWrap
                        text: "0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_long"
                    }
                }
                ListView {
                    objectName: "probeHorizListView"
                    x: 8; y: 190; width: 120; height: 22
                    orientation: ListView.Horizontal
                    clip: true
                    model: 4
                    delegate: Controls.Label {
                        width: 80; height: 20
                        text: "Item"
                        textFormat: Text.PlainText
                    }
                }
                GridView {
                    objectName: "probeHorizGridView"
                    x: 140; y: 190; width: 120; height: 40
                    flow: GridView.FlowTopToBottom
                    cellWidth: 80; cellHeight: 20
                    clip: true
                    model: 6
                    delegate: Controls.Label {
                        width: 80; height: 20
                        text: "Cell"
                        textFormat: Text.PlainText
                    }
                }
            }

            Item {
                id: badBox
                objectName: "probeBadBox"
                width: 200
                height: 360
                Controls.Label {
                    objectName: "probeOverflowRight"
                    x: 150; y: 8; width: 120
                    text: "Overflow"
                    textFormat: Text.PlainText
                }
                Controls.Label {
                    objectName: "probePaintedOverflow"
                    x: 8; y: 36; width: 40
                    elide: Text.ElideNone
                    text: "UnwrappedTextWiderThanFortyPixels"
                    textFormat: Text.PlainText
                }
                Controls.Label {
                    objectName: "probePaddedOverflow"
                    x: 8; y: 60; width: 96
                    leftPadding: 24; rightPadding: 24
                    elide: Text.ElideNone
                    text: "WidePaddedText"
                    textFormat: Text.PlainText
                }
                Controls.Label {
                    objectName: "probeUnexpectedTrunc"
                    x: 8; y: 86; width: 40
                    elide: Text.ElideRight
                    text: "Unexpectedly truncated label"
                    textFormat: Text.PlainText
                }
                Controls.Button {
                    objectName: "probeSquashedBtn"
                    x: 8; y: 112; width: 24
                    text: "Long Action Button"
                }
                TextEdit {
                    objectName: "probeTextEditOverflow"
                    x: 8; y: 146; width: 40; height: 24
                    wrapMode: TextEdit.NoWrap
                    text: "TextEditContentMuchWiderThanFortyPixels"
                }
                Item {
                    objectName: "probeClipBox"
                    x: 0; y: 176; width: 200; height: 36
                    clip: true
                    Controls.Button {
                        objectName: "probeClippedOffRight"
                        x: 210; y: 2; width: 80
                        text: "Lost"
                    }
                }
                Controls.ScrollView {
                    objectName: "probeScrollAlwaysOff"
                    x: 0; y: 216; width: 120; height: 40
                    Controls.ScrollBar.horizontal.policy: Controls.ScrollBar.AlwaysOff
                    Controls.TextArea {
                        objectName: "probeAlwaysOffTextArea"
                        wrapMode: TextEdit.NoWrap
                        text: "AlwaysOffTextAreaContentMuchWiderThanContainer"
                    }
                }
                Controls.ScrollView {
                    objectName: "probeScrollHiddenTextEdit"
                    x: 0; y: 260; width: 120; height: 44
                    Item {
                        width: 120; height: 44
                        TextEdit {
                            visible: false
                            wrapMode: TextEdit.NoWrap
                            text: "HiddenNoWrapTextEditMustNotMaskSiblings"
                        }
                        Controls.Button {
                            objectName: "probeHiddenMaskBtn"
                            x: 110; y: 4; width: 120
                            text: "Overflow"
                        }
                    }
                }
                GridView {
                    objectName: "probeVertGrid"
                    x: 0; y: 310; width: 120; height: 44
                    cellWidth: 220; cellHeight: 36
                    model: 1
                    delegate: Controls.Button {
                        objectName: "probeVertGridBtn"
                        width: 220
                        text: "GridOverflow"
                    }
                }
            }

            Flickable {
                id: sbFlick
                objectName: "probeScrollbarFlick"
                width: 200
                height: 100
                contentWidth: 200
                contentHeight: 300
                clip: true
                Controls.ScrollBar.vertical: Controls.ScrollBar {
                    policy: Controls.ScrollBar.AlwaysOn
                    width: 16
                    x: 184
                }
                Controls.Button {
                    objectName: "probeUnderScrollbarBtn"
                    x: 120; y: 8; width: 76
                    text: "Hit"
                }
            }

            Controls.ToolTip {
                id: probeTooltip
                objectName: "probeTooltip"
                text: "Hover tip"
            }

            Controls.Dialog {
                id: probeOversizedDialog
                objectName: "probeOversizedDialog"
                modal: true
                x: 0; y: 0
                width: 1400
                height: 180
                title: "Oversized"
                contentItem: Controls.Label {
                    text: "Body"
                    textFormat: Text.PlainText
                }
                footer: Item {
                    width: 1500; height: 40
                    Controls.Button {
                        objectName: "probeDialogWideFooterBtn"
                        x: 1410; y: 4; width: 80
                        text: "Far"
                    }
                }
            }
        }
    )QML";

    QObject* created = create_in_window(window, kProbeQml);
    auto* probe = qobject_cast<QQuickItem*>(created);
    if (!probe) {
        delete created;
        return QStringLiteral("failed to instantiate layout self-check probe");
    }
    probe->setParentItem(window->contentItem());
    settle_for_layout(window, probe);

    auto cleanup = [&]() {
        if (QObject* dlg = child_object(probe, "probeOversizedDialog")) {
            QMetaObject::invokeMethod(dlg, "close");
        }
        if (QObject* tip = child_object(probe, "probeTooltip")) {
            QMetaObject::invokeMethod(tip, "close");
        }
        probe->setParentItem(nullptr);
        delete probe;
        QCoreApplication::processEvents();
    };

    LayoutInvariantOptions opts;
    opts.screen_name = QStringLiteral("self-check");
    opts.layout_mode = QStringLiteral("probe");
    opts.lang = QStringLiteral("en");

    // 1. Clean box (hidden overflow, smokeAllowElide, horizontal ScrollView, horizontal ListView).
    auto* clean = child_item(probe, "probeCleanBox");
    const auto clean_v = check_page_layout_invariants(window, clean, clean, opts);
    if (!clean_v.isEmpty()) {
        const QString msg = QStringLiteral("clean probe reported unexpected violation: %1").arg(clean_v.first().format());
        cleanup();
        return msg;
    }

    // 2. Bad box must catch every defect category and bypass case.
    auto* bad = child_item(probe, "probeBadBox");
    const auto bad_v = check_page_layout_invariants(window, bad, bad, opts);
    auto has_rule = [&](const QList<LayoutViolation>& list, const char* obj, const char* rule) {
        const QString o = QString::fromLatin1(obj);
        const QString r = QString::fromLatin1(rule);
        for (const LayoutViolation& v : list) {
            if (v.object_name == o && v.rule == r) {
                return true;
            }
        }
        return false;
    };
    const std::pair<const char*, const char*> required_bad[] = {
        { "probeOverflowRight", "right-overflow" },
        { "probePaintedOverflow", "painted-width-overflow" },
        { "probePaddedOverflow", "painted-width-overflow" },
        { "probeUnexpectedTrunc", "text-truncated" },
        { "probeSquashedBtn", "control-squashed" },
        { "probeTextEditOverflow", "text-edit-overflow" },
        { "probeClippedOffRight", "right-overflow" },
        { "probeAlwaysOffTextArea", "text-edit-overflow" },
        { "probeHiddenMaskBtn", "right-overflow" },
        { "probeVertGridBtn", "right-overflow" },
    };
    for (const auto& [obj, rule] : required_bad) {
        if (!has_rule(bad_v, obj, rule)) {
            const QString msg = QStringLiteral("self-check missed %1 on %2")
                .arg(QLatin1String(rule), QLatin1String(obj));
            cleanup();
            return msg;
        }
    }

    // 3. Object-name allowlist opt-out must silence probeUnexpectedTrunc.
    LayoutInvariantOptions opt_out_opts = opts;
    opt_out_opts.allow_elide_objects << QStringLiteral("probeUnexpectedTrunc");
    const auto opt_v = check_page_layout_invariants(window, bad, bad, opt_out_opts);
    if (has_rule(opt_v, "probeUnexpectedTrunc", "text-truncated")) {
        cleanup();
        return QStringLiteral("allow_elide_objects failed to opt out probeUnexpectedTrunc");
    }

    // 4. Vertical scrollbar overlap must be caught.
    auto* sb_flick = child_item(probe, "probeScrollbarFlick");
    auto* sb_content = sb_flick ? qvariant_cast<QQuickItem*>(sb_flick->property("contentItem")) : nullptr;
    if (!sb_flick || !sb_content) {
        cleanup();
        return QStringLiteral("probeScrollbarFlick or its contentItem missing");
    }
    const auto sb_v = check_page_layout_invariants(window, sb_content, sb_flick, opts);
    if (!has_rule(sb_v, "probeUnderScrollbarBtn", "scrollbar-overlap")) {
        cleanup();
        return QStringLiteral("self-check missed scrollbar-overlap on probeUnderScrollbarBtn");
    }

    // 5. A visible ToolTip must not be treated as an open modal dialog.
    if (QObject* tip = child_object(probe, "probeTooltip")) {
        QMetaObject::invokeMethod(tip, "open");
        if (!wait_until([&] { return tip->property("visible").toBool(); }, 1000)) {
            cleanup();
            return QStringLiteral("probeTooltip did not become visible");
        }
        if (active_open_dialog_item(window) != nullptr) {
            cleanup();
            return QStringLiteral("ToolTip was misclassified as an active open dialog");
        }
        QMetaObject::invokeMethod(tip, "close");
    }

    // 6. An oversized Dialog and overflowing dialog footer must be caught against window/dialog.
    if (QObject* dlg = child_object(probe, "probeOversizedDialog")) {
        QMetaObject::invokeMethod(dlg, "open");
        if (!wait_until([&] { return is_open(dlg); }, 2000)) {
            cleanup();
            return QStringLiteral("probeOversizedDialog did not open");
        }
        const auto dlg_v = check_window_layout_invariants(window, opts);
        QMetaObject::invokeMethod(dlg, "close");
        if (!has_rule(dlg_v, "probeOversizedDialog", "right-overflow")) {
            cleanup();
            return QStringLiteral("self-check missed dialog right-overflow against window");
        }
        if (!has_rule(dlg_v, "probeDialogWideFooterBtn", "right-overflow")) {
            cleanup();
            return QStringLiteral("self-check missed dialog footer right-overflow against dialog");
        }
    }

    cleanup();
    return QString();
}

} // namespace kestic::smoke
