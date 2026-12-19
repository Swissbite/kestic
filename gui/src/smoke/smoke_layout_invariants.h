// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

// Reusable programmatic layout-invariant checks for offscreen QML smoke tests:
// viewport bounds, vertical scrollbar clearance, text paintedWidth/truncation,
// horizontal scroll exemptions, and control minimum-width checks.

#pragma once

#include "src/smoke/smoke_common.h"
#include <QList>
#include <QQuickItem>
#include <QQuickWindow>
#include <QString>
#include <QStringList>
#include <memory>

namespace kestic::smoke {

struct LayoutInvariantOptions {
    QString screen_name;
    QString layout_mode;
    QString lang;
    double tolerance_px = 1.0;
    bool check_left_edge = true;
    bool check_right_edge = true;
    bool check_scrollbar_clearance = true;
    bool check_text_painted_width = true;
    bool check_truncation = true;
    bool check_control_min_width = true;
    // Explicit opt-outs matched by item (or ancestor) objectName.
    // QML items may also set dynamic properties:
    //   - `smokeAllowElide: true`
    //   - `smokeAllowLayoutOverflow: true`
    //   - `smokeSkipLayoutCheck: true`
    QStringList allow_elide_objects;
    QStringList allow_overflow_objects;
    QStringList skip_subtree_objects;
};

struct LayoutViolation {
    QString screen_name;
    QString layout_mode;
    QString lang;
    QString object_name;
    QString class_name;
    QString text_sample;
    QString rule;
    QString detail;

    QString format() const;
};

// Waits for incubation, page transitions, and a polish/layout pass before measuring geometry.
void settle_for_layout(QQuickWindow* window, QQuickItem* root = nullptr);

// Returns the horizontal viewport item for a page (its `flickable` for ScrollablePage, else
// `contentItem` or the page itself).
QQuickItem* active_page_viewport(QQuickItem* page);

// Returns the topmost open popup/dialog item (`QQuickPopupItem`) on `window`'s overlay, or nullptr.
QQuickItem* active_open_dialog_item(QQuickWindow* window);

// Returns the currently visible active page(s) of `window` (wizard layer if open, else visible
// columns of `pageStack`, else `window->contentItem()` for secondary windows).
QList<QQuickItem*> visible_active_pages(QQuickWindow* window);

// Walks `root` against `viewport` and collects all layout-invariant violations.
QList<LayoutViolation> check_page_layout_invariants(
    QQuickWindow* window,
    QQuickItem* root,
    QQuickItem* viewport,
    const LayoutInvariantOptions& opts
);

// Checks `root` against `viewport`, prints diagnostics on failure, and returns 0 or `fail_code`.
int assert_page_layout_invariants(
    QQuickWindow* window,
    QQuickItem* root,
    QQuickItem* viewport,
    const LayoutInvariantOptions& opts,
    int fail_code
);

// Automatically scopes to the topmost open dialog (if any) or active page(s) of `window` and
// checks layout invariants.
QList<LayoutViolation> check_window_layout_invariants(
    QQuickWindow* window,
    const LayoutInvariantOptions& opts
);

// Convenience wrapper around `check_window_layout_invariants`; prints diagnostics and returns 0
// or `fail_code`.
int assert_window_layout_invariants(
    QQuickWindow* window,
    const LayoutInvariantOptions& opts,
    int fail_code
);

// Self-check on a throwaway overlay verifying that real violations fail and opt-outs/horizontal
// scroll views pass. Returns empty string on success, or an error description.
QString layout_invariants_self_check(QQuickWindow* window);

// Dispatches layout-invariant sweep smoke scenarios (`m8-729-*`).
void run_layout_sweep_scene(
    QQuickWindow* window,
    QObject* backend,
    const QString& scene,
    const std::shared_ptr<QStringList>& warnings,
    const QString& out_path,
    const QString& lang
);

} // namespace kestic::smoke
