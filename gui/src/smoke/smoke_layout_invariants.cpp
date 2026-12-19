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

bool is_open_popup_layer(QQuickItem* layer) {
    if (!layer || !layer->inherits("QQuickPopupItem") || !layer->isVisible()
        || layer->opacity() <= kMinVisibleOpacity || layer->width() <= 0.0 || layer->height() <= 0.0) {
        return false;
    }
    QObject* popup = layer->parent();
    if (!popup) {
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
        // Qt::Vertical == 2.
        if (cand->property("orientation").toInt() != Qt::Vertical) {
            return;
        }
        // Ignore non-interactive or zero-size-thumb scrollbars.
        const double size_ratio = cand->property("size").toDouble();
        if (size_ratio >= 0.999) {
            return;
        }
        const double bar_left = cand->mapToItem(flick, QPointF(0.0, 0.0)).x();
        const double bar_right = cand->mapToItem(flick, QPointF(cand->width(), 0.0)).x();
        // Only treat scrollbars positioned inside the right half of `flick` as overlapping content.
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

bool is_horizontally_scrollable_container(QQuickItem* item, QQuickItem* current_viewport) {
    if (!item || item == current_viewport) {
        return false;
    }
    if (item->inherits("QQuickScrollView")) {
        auto* content = item->property("contentItem").value<QQuickItem*>();
        if (content && content->inherits("QQuickFlickable")) {
            const double cw = content->property("contentWidth").toDouble();
            if (cw > content->width() + 1.0) {
                return true;
            }
        }
        // Also treat a ScrollView whose explicit horizontal policy is not AlwaysOff and whose
        // child is a non-wrapping TextEdit as horizontally scrollable.
        QList<QQuickItem*> children;
        collect_visual_descendants(item, children);
        for (QQuickItem* child : std::as_const(children)) {
            if (child->inherits("QQuickTextEdit") && child->property("wrapMode").toInt() == 0) {
                return true;
            }
        }
        return false;
    }
    if (item->inherits("QQuickFlickable")) {
        // ListView/GridView only scroll horizontally when orientation == Qt.Horizontal (0).
        if (item->inherits("QQuickListView") || item->inherits("QQuickGridView")) {
            const QVariant orient = item->property("orientation");
            if (orient.isValid() && orient.toInt() != 0) {
                return false;
            }
        }
        const int dir = item->property("flickableDirection").toInt();
        const double cw = item->property("contentWidth").toDouble();
        if (dir != kFlickVerticalOnly && cw > item->width() + 1.0) {
            return true;
        }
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

bool is_clipped_completely_outside_ancestor(
    const QQuickItem* item,
    const QQuickItem* root,
    const QQuickItem* viewport
) {
    for (const QQuickItem* anc = item->parentItem(); anc; anc = anc->parentItem()) {
        if (anc->clip() && anc != viewport) {
            const QRectF mapped = item->mapRectToItem(anc, QRectF(0.0, 0.0, item->width(), item->height()));
            const QRectF anc_rect(0.0, 0.0, anc->width(), anc->height());
            if (!mapped.intersects(anc_rect)) {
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
        if (p && QString::fromLatin1(p->metaObject()->className()).contains(QLatin1String("ColumnView"))) {
            return true;
        }
    }
    return false;
}

bool is_squash_checked_control(const QQuickItem* item) {
    if (!item) {
        return false;
    }
    // Push buttons (Button, ToolButton, RoundButton), TabButton, and SpinBox should not be
    // squashed below their implicitWidth. CheckBox/RadioButton/Switch/ItemDelegate wrap text
    // across lines while keeping an unwrapped implicitWidth; their inner QQuickText is checked
    // directly for overflow and truncation.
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

        // Check a horizontally scrollable container's own outer box before skipping its children.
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
                        if (cw > item->width() + tol || left + cw > usable_right + tol) {
                            add_violation(
                                item,
                                QStringLiteral("text-edit-overflow"),
                                QStringLiteral("contentWidth=%1 itemWidth=%2 left+cw=%3 viewport=%4 (tol=%5)")
                                    .arg(cw, 0, 'f', 1)
                                    .arg(item->width(), 0, 'f', 1)
                                    .arg(left + cw, 0, 'f', 1)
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
                            if (pw > item->width() + tol || left + pw > usable_right + tol) {
                                add_violation(
                                    item,
                                    QStringLiteral("painted-width-overflow"),
                                    QStringLiteral("paintedWidth=%1 itemWidth=%2 left+pw=%3 viewport=%4 (tol=%5)")
                                        .arg(pw, 0, 'f', 1)
                                        .arg(item->width(), 0, 'f', 1)
                                        .arg(left + pw, 0, 'f', 1)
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

} // namespace

void settle_for_layout(QQuickWindow* window, QQuickItem* root) {
    if (!window) {
        return;
    }
    wait_until([&] {
        finish_incubation(window);
        return !pages_moving(window);
    }, 3000);
    // Two polish/layout passes let async FormLayout / Kirigami relayouts converge.
    (void)window->grabWindow();
    QCoreApplication::processEvents(QEventLoop::AllEvents, 50);
    finish_incubation(window);
    QQuickItem* target = root ? root : top_page(window);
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
        if (is_open_popup_layer(*it)) {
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
        auto* content = popup ? qvariant_cast<QQuickItem*>(popup->property("contentItem")) : nullptr;
        auto* header = popup ? qvariant_cast<QQuickItem*>(popup->property("header")) : nullptr;
        auto* footer = popup ? qvariant_cast<QQuickItem*>(popup->property("footer")) : nullptr;
        if (content) {
            all.append(run_page_check_settled(content, content, opts));
        } else {
            all.append(run_page_check_settled(dialog_item, dialog_item, opts));
        }
        if (header && header->isVisible() && header->width() > 0.0) {
            all.append(run_page_check_settled(header, header, opts));
        }
        if (footer && footer->isVisible() && footer->width() > 0.0) {
            all.append(run_page_check_settled(footer, footer, opts));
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
                    x: 8; y: 140; width: 280; height: 60
                    Controls.TextArea {
                        objectName: "probeHorizTextArea"
                        wrapMode: TextEdit.NoWrap
                        text: "0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_long"
                    }
                }
            }

            Item {
                id: badBox
                objectName: "probeBadBox"
                width: 200
                height: 240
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
                    objectName: "probeUnexpectedTrunc"
                    x: 8; y: 64; width: 40
                    elide: Text.ElideRight
                    text: "Unexpectedly truncated label"
                    textFormat: Text.PlainText
                }
                Controls.Button {
                    objectName: "probeSquashedBtn"
                    x: 8; y: 96; width: 24
                    text: "Long Action Button"
                }
                TextEdit {
                    objectName: "probeTextEditOverflow"
                    x: 8; y: 140; width: 40; height: 24
                    wrapMode: TextEdit.NoWrap
                    text: "TextEditContentMuchWiderThanFortyPixels"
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
        probe->setParentItem(nullptr);
        delete probe;
        QCoreApplication::processEvents();
    };

    LayoutInvariantOptions opts;
    opts.screen_name = QStringLiteral("self-check");
    opts.layout_mode = QStringLiteral("probe");
    opts.lang = QStringLiteral("en");

    // 1. Clean box (including hidden overflow, smokeAllowElide, and horizontal ScrollView) must pass.
    auto* clean = child_item(probe, "probeCleanBox");
    const auto clean_v = check_page_layout_invariants(window, clean, clean, opts);
    if (!clean_v.isEmpty()) {
        const QString msg = QStringLiteral("clean probe reported unexpected violation: %1").arg(clean_v.first().format());
        cleanup();
        return msg;
    }

    // 2. Bad box must report all five defect categories.
    auto* bad = child_item(probe, "probeBadBox");
    const auto bad_v = check_page_layout_invariants(window, bad, bad, opts);
    auto has_rule = [&](const char* obj, const char* rule) {
        const QString o = QString::fromLatin1(obj);
        const QString r = QString::fromLatin1(rule);
        for (const LayoutViolation& v : bad_v) {
            if (v.object_name == o && v.rule == r) {
                return true;
            }
        }
        return false;
    };
    if (!has_rule("probeOverflowRight", "right-overflow")) {
        cleanup();
        return QStringLiteral("self-check missed right-overflow on probeOverflowRight");
    }
    if (!has_rule("probePaintedOverflow", "painted-width-overflow")) {
        cleanup();
        return QStringLiteral("self-check missed painted-width-overflow on probePaintedOverflow");
    }
    if (!has_rule("probeUnexpectedTrunc", "text-truncated")) {
        cleanup();
        return QStringLiteral("self-check missed text-truncated on probeUnexpectedTrunc");
    }
    if (!has_rule("probeSquashedBtn", "control-squashed")) {
        cleanup();
        return QStringLiteral("self-check missed control-squashed on probeSquashedBtn");
    }
    if (!has_rule("probeTextEditOverflow", "text-edit-overflow")) {
        cleanup();
        return QStringLiteral("self-check missed text-edit-overflow on probeTextEditOverflow");
    }

    // 3. Object-name allowlist opt-out must silence probeUnexpectedTrunc.
    LayoutInvariantOptions opt_out_opts = opts;
    opt_out_opts.allow_elide_objects << QStringLiteral("probeUnexpectedTrunc");
    const auto opt_v = check_page_layout_invariants(window, bad, bad, opt_out_opts);
    for (const LayoutViolation& v : opt_v) {
        if (v.object_name == QLatin1String("probeUnexpectedTrunc") && v.rule == QLatin1String("text-truncated")) {
            cleanup();
            return QStringLiteral("allow_elide_objects failed to opt out probeUnexpectedTrunc");
        }
    }

    // 4. Vertical scrollbar overlap must be caught.
    auto* sb_flick = child_item(probe, "probeScrollbarFlick");
    auto* sb_content = qvariant_cast<QQuickItem*>(sb_flick->property("contentItem"));
    const auto sb_v = check_page_layout_invariants(window, sb_content, sb_flick, opts);
    bool caught_sb = false;
    for (const LayoutViolation& v : sb_v) {
        if (v.object_name == QLatin1String("probeUnderScrollbarBtn")
            && v.rule == QLatin1String("scrollbar-overlap")) {
            caught_sb = true;
            break;
        }
    }
    if (!caught_sb) {
        cleanup();
        return QStringLiteral("self-check missed scrollbar-overlap on probeUnderScrollbarBtn");
    }

    cleanup();
    return QString();
}

} // namespace kestic::smoke
