// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

// ScrollablePage whose actions live in PageActionsBar (header in wide mode, footer in narrow
// mode) instead of Kirigami's global toolbar.
Kirigami.ScrollablePage {
    id: actionPage

    required property var rootWindow
    readonly property var activeActionsBar: rootWindow.narrowMode ? footerActionsBar : headerActionsBar

    // The page shows its actions in its own bars (PageActionsBar.qml), not in Kirigami's.
    globalToolBarStyle: Kirigami.ApplicationHeaderStyle.None

    header: PageActionsBar {
        id: headerActionsBar
        ownerPage: actionPage
        narrow: actionPage.rootWindow.narrowMode
    }

    footer: PageActionsBar {
        id: footerActionsBar
        ownerPage: actionPage
        narrow: actionPage.rootWindow.narrowMode
        atBottom: true
    }
}
