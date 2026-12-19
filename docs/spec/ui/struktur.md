# GUI Structure

Part of [index.md](index.md) (§4–§5). Normative status, reference dataset, and notation: [index.md](index.md) §0. Images are mockups, not normative.

## 4. Information Architecture

### 4.1 Navigation (K3)

- **Tab bar:** five non-linear destinations as `Kirigami.NavigationTabBar` above content (desktop), below content in narrow window.
- **Within a destination:** `pageStack` list → detail (columns side-by-side when space allows; otherwise stacked with "Back").
- **Hamburger menu:** button `☰` (`application-menu`, accessible name "Main Menu" for screen readers) at the right end of the topmost header row, in the same position on all pages: wide right next to the tab bar, narrow (tabs at bottom) at the right end of the breadcrumb row, on a main page (without breadcrumb) alone in a row at the same position; hidden in wizards. Clicking, Space, or Enter opens the menu below; arrow keys select, Esc closes. Kirigami's own menu button (`GlobalDrawer` with `isMenu`) only appears in the page header of the first page, which Kestic hides in favor of the tab bar and breadcrumb; hence a dedicated button with `Controls.Menu` (AC-M1-13-8).
- **Page actions:** In a wide window, each column whose page has visible actions carries a header bar at the top with those actions, right-aligned, text next to icon, the rest behind `⋮`. The header bar has no title; the title appears in the breadcrumb per the "Page titles" rules. A page without visible actions has no header bar, and no column has an action bar at the bottom. In a narrow window, actions sit in the footer below the page (text below icon). Selection bars in "Snapshots" (snapshots selected for comparison, files selected for restore) are not page actions and remain at the bottom.
- **Status bar** (§6.1) above the tabs, only when needed.
- **Page titles:** The five main pages have none (Guideline 7). Detail pages next to a list carry the object name ("Home folder"). Deeper subpages show the breadcrumb in the header instead of a title ("Backups › Home folder › Retention"), never both. Wizards carry their name as title.
- **Window title** always "Kestic" (even with subpages and wizards); settings window "Configure Kestic", dialog window "About Kestic".
- **Separators:** "›" only in breadcrumbs and for paths in Snapshots; "·" only between items in subtitles and status lines; "–" and "—" never appear in UI titles.
- **Tab badges** (`emblem-important`): on "Backups" when a backup has an error or is overdue; on "Destinations" when a destination has a problem (kit missing, saved password does not match, maintenance failed, stale lock). Identical on all pages; no numbers without an action.

Window layout from top to bottom: title bar ("Kestic") · status bar (optional) · tab bar with `☰` at the right end · breadcrumb (from the second level) · columns (list │ detail), each with the header bar of its actions and `⋮`. Narrow: one row with `☰` at the right end (from the second level the breadcrumb) · one column · footer with the page's actions · tab bar.

**Hamburger menu** (static, ≤ 15 entries, inapplicable ones disabled, entries without an implemented target omitted, no "Quit" — only the tray quits the daemon, §9.5): Configure Kestic… (Ctrl+Shift+,) · Handbook (F1) · Export Diagnostics… · About Kestic

The shortcut is attached to the menu action (or globally via `Qt.ApplicationShortcut` for `F1`) and works even when the menu is closed. "Export Configuration as Script…" (FR-24) and "Configure Shortcuts…" are deferred post-MVP ([nach-mvp.md](../milestones/nach-mvp.md)) and do not appear. "Pause Schedules" is not in the menu, but in Overview actions next to "Back Up All Now" and in the tray (Guideline 7).

No duplicate labels (Guideline 7): "Back Up All Now" appears only in Overview, "New Backup…" (Ctrl+N) only in the "Backups" list header, "Add Destination…" only in the "Destinations" list header; Ctrl+N works everywhere.

| Destination | Icon | Content | FR |
| --- | --- | --- | --- |
| **Overview** (start view) | `dashboard-show` | overall status, card per backup, notices | FR-12, FR-13a |
| **Snapshots** | `document-revert` | Backup → Snapshot → Browse/Search → Restore; unassigned and orphaned snapshots | FR-06, FR-07, FR-10, FR-36, P20 |
| **Backups** | `folder-sync` | list → backup detail → editors | FR-02–05, FR-13, FR-17, FR-28, FR-29, FR-31 |
| **Destinations** | `network-server` | list → destination detail (connection, maintenance, kit, take over) | FR-01, FR-11, FR-15, FR-19, FR-35, FR-45, FR-49 |
| **History** | `view-history` | all runs → run detail (result, log, commands) | FR-18, FR-34, FR-37, F4 |

### 4.2 Page Hierarchy

```mermaid
flowchart LR
  UE[Overview]
  WH[Snapshots] --> SN["Snapshots (Backup)"] --> DU[Browse] --> RD["Dialog 'Restore Selection'"]
  SN --> VG["Compare (2 Snapshots)"]
  WH --> NZ["Unassigned Snapshots §8.14"] --> SN
  WH --> VW["Orphaned Snapshots §8.14"] --> SN
  BA[Backups] --> BD[Backup Detail]
  BA --> NB["Wizard 'New Backup' §9.2"]
  BD --> QU["Source §8.10"]
  BD --> AR[Exclude Rules] --> AV["Preview (Dry-Run)"]
  BD --> ZP[Schedule and Run Conditions]
  BD --> AB[Retention] --> FV["Preview (forget --dry-run)"]
  BD -. "All Snapshots (Tab switch)" .-> SN
  BD --> ZW["Destination → Assign Backup to Another Destination §8.8"]
  BD --> GK["Full Configuration §8.11"]
  BD --> GB["Danger Zone (Section at page bottom, P3)"]
  ZI[Destinations] --> ZD[Destination Detail]
  ZI --> ZH["Wizard 'Add Destination' §9.3"]
  ZD --> VB["Edit Connection §8.9"]
  ZD --> WA["Edit Maintenance §8.1"]
  ZD --> KI["Recovery Kit §8.2"]
  ZD --> UB["Take Over Backups §8.3"]
  VL[History] --> LD["Run Detail: Result │ Log §8.13 │ Commands"]
```

Dedicated breadcrumb row (`breadcrumbToolBar` in `gui/src/window/MainHeaderArea.qml`) above the columns from the second level (hidden in wizards and on the snapshot placeholder page); Kirigami's own `pageStack.globalToolBar` is hidden at height 0 (U4).

### 4.3 Window Sizes

![narrow light](assets/kestic-narrow-light.png)
![narrow dark](assets/kestic-narrow-dark.png)

- Default size approx. 65 × 41 `gridUnit` (≈ 1180 × 740 px), so that German labels and two-column views have generous space and no label is truncated (HIG). Minimum size approx. 26 × 24 `gridUnit`; tab labels must not be truncated even there (§15).
- **Wide:** list + detail side by side. **Narrow:** one column, tab bar at bottom, "Back" in header. A single breakpoint (35 grid units) switches both at once: tab bar and columns (AC-M4-01-9).
- Window size is saved under `~/.local/state/kestic/` and restored on start; position only where the platform allows it (not on Wayland); without a saved value the default size applies (AC-M6-28-4). F13 governs only storage location there. Kestic does not remember the active tab or active destination: it always starts on Overview, `window.toml` holds only size and position (Decision 2026-11-30, #223).

## 5. Components

| Purpose | Component | Note |
| --- | --- | --- |
| Window | `Kirigami.ApplicationWindow` | `pageStack`; tab bar and status bar in `header` or `footer` |
| Navigation | `Kirigami.NavigationTabBar` with `Kirigami.Action`s | K3 |
| Pages | `Kirigami.ScrollablePage` | title per §4.1 |
| Page actions | `Kirigami.Page.actions` | primary action first, with icon + text; overflow `⋮` automatic; dedicated bar of the page (`Kirigami.ActionToolBar`): wide in `header`, narrow in `footer` of the page; Kirigami's own sidebars are off (§4.1) |
| Forms | **`Kirigami.FormLayout`** (sections via `Kirigami.FormData.isSection`) | HIG; no FormCard (U2) |
| Date/time | Kirigami Addons `dateandtime` | U2 |
| Tables | Kirigami Addons `tableview` | compare, previews, file browser (U2) |
| Lists | `ListView` with Kirigami delegates, `section` for date groups | add button in `Kirigami.InlineViewHeader` |
| Empty states | `Kirigami.PlaceholderMessage` with `helpfulAction` | every list (§6.5) |
| In-page notices | `Kirigami.InlineMessage` (page-wide: `position: Header`) | states requiring action |
| Brief feedback | `showPassiveNotification()` | confirmation |
| Dialogs | `Kirigami.Dialog`, `Kirigami.PromptDialog`, `Kirigami.MenuDialog` | never stack two Kestic dialogs |
| Search | `Kirigami.SearchField` | snapshot search (`find`), history |
| Filters | `Kirigami.Chip` (checkable) | history |
| Text | `Kirigami.Heading` (level), `QQC2.Label` | no `QtQuick.Text` |
| Progress | `QQC2.ProgressBar` or `Kirigami.LoadingPlaceholder` | from 1 s duration; determinate when known |
| File/folder picker | `QtQuick.Dialogs` `FolderDialog`/`FileDialog` → KDE dialog or portal `FileChooser` | local paths only ([architecture.md](../architecture.md) ("Onboarding and Destination Types")) |
| Code input | `QQC2.TextArea` with `Kirigami.Theme.fixedWidthFont`; optional `org.kde.syntaxhighlighting` | exclude rules in expert mode |
| About | `Kirigami.AboutPage` (included in Kirigami **[verified: reference system]**) | data from `KAboutData` |

No `org.kde.plasma.*` components (belong to the shell).
