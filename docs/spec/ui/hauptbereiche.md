# GUI Main Areas

Part of [index.md](index.md) (§7). Normative status, reference dataset (§0.2), and notation (§0.3): [index.md](index.md). Images are mockups, not normative. Page titles, breadcrumbs, and hamburger menu per §4.1.

## 7. Main Areas

### 7.1 Overview

![overview light](assets/kestic-overview-light.png)
![overview dark](assets/kestic-overview-dark.png)
![overview running dark](assets/kestic-overview-running-dark.png)

Layout:
- Column header bar: no title; action `[▶ Back Up All Now]`, to its left when not all backups can start, the reason "Only 1 of 3 backups can start now." (in narrow layout in the bottom bar) (`☰` is in the same place on all pages, [struktur.md](struktur.md) §4.1).
- `InlineMessage` (Warning): "There is no recovery kit for destination 'S3'. Without a kit, data cannot be read if the password is lost." `[Create Kit…]` (disabled in dataset, note "Update saved password first", §8.2) `[Later]` `×`.
- Heading (`Heading 1`): status icon + overall status "1 backup failed"; for warnings of any kind "1 backup needs attention" / "%1 backups need attention" ([zustaende.md](zustaende.md) §6.2); subtitle "Home folder backed up 2 hours ago · Photos waiting".
- Cards, one per backup: icon by source type, name, "Source → Destination", status line (icon + text, §6.2), "Next backup: …", primary button, `⋮`. In the dataset:
  - Home folder · `~ → NAS` · Backed up · 2 hours ago · Next backup: tomorrow 12:00 · `[▶ Back Up Now]`
  - Photos · `/media/fotos → USB-Disk` · Waiting: source unavailable · Next backup: once plugged in · `[▶ Back Up Now]` disabled (reason shown in status line, §7.2). If a backup has multiple waiting reasons, each appears as its own text line below the status line, not in a tooltip; if "Back Up Now" is disabled and no line states the reason, it appears as a text line below
  - Projects · `~/Projekte → S3` · Failed: password rejected · Next backup: Mon 11-16 20:00 · `[Update Saved Password…]`

Rules:
- Cards (`Kirigami.Card`/`CardsLayout`) only here: heterogeneous info + action per backup. Everywhere else, lists.
- When a backup is running: card shows `ProgressBar`, "42% · 1.2 GB of 3 GB · about 4 minutes remaining" (P5) and `[■ Cancel]` instead of "Back Up Now". Remaining time is shown only when restic provides it.
- While restic is searching files (phase `scanning`, [restic-integration.md](../restic-integration.md) "Progress During Backup"): indeterminate progress bar on card and in backup detail, below it the scanned amount "247.6 GB · 142,032 files so far", no percentage. The heading reads "Home folder: backing up · looking through files", the subtitle next to errors "Currently running: Home folder". Once scanning finishes, the display switches to percentage and stays there; the percentage never drops. If a run finishes before scanning ends, the display stays without percentage until the end. When restic reports per-file errors while running, the card, backup detail, heading, subtitle, and System Tray append "1 error" / "n errors" («n Fehler») next to the progress (AC-M9-155-3).
- **No duplicate notices:** A backup's error or overdue state appears only on its card (status line + action button); the heading summarizes. `InlineMessage`s only for topics without a card: kit missing (7-day snooze on `[Later]`/`×`), recovery-kit test reminder (`Information`, `[Test Recovery Kit…]` `[Later]` `×`, 30-day client-side snooze in `kit-test-reminder-later.json`, never raises overall status); post-MVP with FR-51 also restic update available (Information, `[Update…]`, F20); blocking states in the status bar (§6.1).
- Removable destinations (`#708`): when connected, not running, and the last run finished `Ok` (`card.lastRunOk`), a backup card shows `[Safely Remove]` (`overviewSafelyRemoveButton`) triggering `EjectDestination`; when unplugged (without UUID mismatch), the card shows calm `"Drive not plugged in"` with `drive-removable-media` and `text` color (never `"overdue"`), hiding `[Safely Remove]`.
- **Persistent error** (e.g. Exit 12, F2): The action button from FR-37 replaces "Back Up Now" on the card and in detail ("Update Saved Password…"); "Back Up Now Anyway" remains in the `⋮` menu.
- **"Back Up All Now"** starts all backups that can run and skips the others with a notice (`showPassiveNotification`, also in history): "2 backups skipped: Photos (source unavailable; connect source), Projects (saved password does not match; choose 'Update Saved Password…' on the card)", per backup reason and remedial action; the notice also appears as an `InlineMessage` (Information) above the heading until dismissed by the user. Same in tray.
- Kit notice: "Later" and "×" hide it for 7 days, then it returns; in destination detail it remains permanently visible.
- Empty: Welcome page (§9.1).

### 7.2 Backups: List and Detail

![backups light](assets/kestic-backups-light.png)
![backups dark](assets/kestic-backups-dark.png)

List layout (left column, no header title):
- `InlineViewHeader`: "3 Backups" `[+ New Backup…]`.
- Row per backup: icon by source type (`user-home`, `folder`, `drive-harddisk`), name, status text as second line, status icon; context menu (right-click, Menu key) = `⋮` items.

Detail layout (right column), title "Home folder" in breadcrumb, actions in column header bar `[▶ Back Up Now]` `[⏸ Pause ▾]` `⋮` ("Back Up Now" only there, not duplicated in content):
- Status line "Backed up · 2 hours ago · 312 MB new"; below it "Next backup tomorrow at 12:00 · only on AC power and with network".
- Section **Snapshots:** the 2 newest snapshots ("Today 12:00 · 312 MB new ›", "Yesterday 12:00 · 45 MB new ›" — clicking opens the snapshot browser directly at `Snapshots › <Backup> › <Date>`), below them "Show All 46 Snapshots ›" (switches directly to the **Snapshots** tab with the backup preselected and snapshot list open, §7.6 and §8.12; no separate duplicate snapshot list under "Backups"). Quiet loading indicator while fetching; on error or offline state, silent fallback to "Show All Snapshots ›".
- Section **Settings** (each row value + `›`): Source "~ (Folder)" (§8.10) · Exclude Rules "3 folders, 2 presets" (§7.3) · Schedule "daily 12:00 · on AC power, with network" (§7.4) · Retention "7 daily, 4 weekly, 12 monthly" (§7.5) · Destination "NAS (REST Server)" (§8.8) · "Show Full Configuration" (§8.11).
- **Danger Zone** (FR-48, P3): separated section at the bottom of the page with negative background, `[Delete Backup Completely…]`; never in the `⋮` menu.

Rules:
- **`⋮`:** "Preview: What Would Be Backed Up?" (FR-17), "Rename…" (`PromptDialog` with text field), "Show Command" (FR-34), "Remove from Kestic…" (§12.3).
- Error → `InlineMessage` (Error) with text from FR-37 and action, e.g. "Update Saved Password…" (§8.4), "Retry", "Release Lock…" (§8.5).
- Removable destinations (`#708`): when connected and not running, the header bar exposes `[Safely Remove]` (`backupDetailSafelyRemoveAction`), disabled while the destination is busy or the daemon is unusable.
- Nested sources (FR-31) → `InlineMessage` (Warning) in both backups, notice only (P9).
- **Pause ▾:** "1 hour", "3 hours", "Until tomorrow", "Until I resume" (FR-13a). Paused → `[▶ Resume]`, status "Paused since … (until …)".
- **"Back Up Now" when run conditions are unmet** (FR-13b): `PromptDialog` "Back Up Now Anyway?" – "Condition not met: on AC power (battery 34%)." `[Back Up Anyway]` `[Cancel]`.
- **Source or destination unavailable** (FR-30, FR-29 refers to it): "Back Up Now" is **disabled** everywhere (card, detail, tray); the reason is visibly stated in the status line ("Waiting: source unavailable") and additionally in the tooltip (HIG: never tooltip only). If the state changes between display and click, Kestic notifies immediately (event `ManualRunBlocked`). Basis is the availability state in the daemon: source via mount and UDisks2 events, destination via the last pre-check; refreshed on network change and when opening window or tray menu, at most every 60 seconds (AC-M3-04-11).

### 7.3 Exclude Rules (FR-02, F12, M2)

![excludes light](assets/kestic-excludes-light.png)

Layout, breadcrumb "Backups › Home folder › Exclude Rules", actions `[Preview]` `[Save]`:
- `InlineViewHeader` "Exclude These Folders" `[+ Add Folder…]`; list with `[🗑]` per row: `~/Downloads`, `~/.cache`, `~/Videos/Raw`. Missing folders on reachable sources show an inline warning (`Folder no longer exists`, calm when the source or drive is disconnected). When eligible anchored folder paths exist in Expert Rules, `[Import Folders from Expert Rules…]` (`ImportExcludeFoldersDialog`, `AC-M8-550-3`) appears here in both Simple and Expert mode; when any excluded folder or anchored Expert Rule path is missing on disk, `[Clean Up Missing Folders…]` (`CleanupMissingExcludesDialog`, `AC-M8-551-3`) appears here in both modes.
- Section **Presets:** `[✓]` Exclude cache folders (with CACHEDIR.TAG) · `[✓]` Exclude Trash · `[ ]` This filesystem only (`--one-file-system`; helper line "Other drives and mount points below the source will not be backed up.") · `[ ]` Exclude files larger than `[2]` `[GB ▾]`. Presets are also available in simple mode.
- Simple mode: line "ⓘ 3 more rules in restic syntax. Enable expert mode to edit…".
- **Expert mode** (additional section on the same page, K2): "Rules in restic syntax (globs, `**`, `!` exception, `$VAR`; no regex)" ⓘ; code input with line numbers, example: 1 `$HOME/.var` · 2 `!$HOME/.var/app/org.darktable.Darktable` · 3 `.git`; missing-folder count notice with `[Clean Up Missing Folders…]` action when anchored paths in Expert Rules no longer exist (`AC-M8-551-3`); linter warnings (`InlineMessage` Warning with line number and one-click fix action `Use ‘…’` or `Remove line`, `AC-M8-709-3`) for ineffective `!` negations (`M2-S03`), missing `$` before `HOME/…` (`missing_env_prefix`), and duplicate/redundant rules (`duplicate_rule`) — also surfaced on `BackupDetailPage` with `[Review Exclude Rules…]`; `[✓]` Ignore case (`--iexclude`); `[✓]` Exclude folders containing file '.nobackup' (`--exclude-if-present`); `[Test Path]`.

Rules:
- Warnings as `InlineMessage` (Warning) with line number; notice only, saving remains possible (P9). Linter rules (`FR-27`, `AC-M8-709-3`) use the same slot and offer one-click fixes (`Use ‘…’` / `Remove line`).
- "Enable expert mode…" → `PromptDialog` (K2), then the section appears.
- "Preview" = Dry-run (FR-17) as subpage: file count, size, largest excluded folders; cancellable. If mount points lie below the source, a list "Mount points below the source" appears below with "Will be backed up", "Will not be backed up (this filesystem only)", or "Will not be backed up (excluded)" per row (AC-M6-47-2, AC-M6-47c-1). Authoritative is the dry-run file list, not a separate rule evaluation.
- "Test Path": enter path → "will be backed up" / "excluded by line n". The test checks only the rules; if marker files, cache folders, the size rule, or "This filesystem only" are enabled, the result names them in a sentence "This test does not check: …" (AC-M6-47-3).
- Folder rules are written as absolute, anchored paths (P8).
- **Explicit saving** (U18): Backup editors have `[Save]`; intermediate state lives only in the GUI; saving = D-Bus call `UpdateBackup` (F14), validation in `core`. Leaving with unsaved changes → `PromptDialog` "Save changes?" `[Save]` `[Discard]` `[Cancel]`. `[Save]` and `[Close]` sit only in the page actions (wide in the column header bar, narrow in the footer, [struktur.md](struktur.md) §4.1), not duplicated inside the form (Decision 2026-11-20).

### 7.4 Schedule and Run Conditions (FR-03, FR-13, F1)

![schedule light](assets/kestic-schedule-light.png)

Layout (`FormLayout`, right-aligned labels), breadcrumb "Backups › Projects › Schedule", action `[Save]`:
- Frequency: `[On specific weekdays ▾]` · Days: `[Mon]`…`[Sun]` · Time: `[20:00]` · Next slots: "Mon 11-16 20:00 · Wed 11-18 20:00 · …".
- Section **Run Conditions** – "Back up only when:" `[✓]` on AC power · `[✓]` connected to network · `[ ]` no metered connection (e.g. hotspot) · `[ ]` on these networks: `[Home-WiFi ✕]` `[+ Network…]`; note "If the destination is unreachable, Kestic waits and tries again later."
- Section **Monitoring** – "Report overdue after: `[2]` missed slots".

| Frequency (ComboBox) | Fields |
| --- | --- |
| Daily | time |
| On specific weekdays | days (toggle buttons, at least one), time |
| Every n days | "Every [n] days" (SpinBox 2–365), "starting [date]" (date picker, default today), time |
| Every n hours | "Every [n] hours" (SpinBox 1–23, default 1; summary "Hourly" for 1, "Every N hours" for 2–23) |
| Manual only | none; note "Kestic never reports 'overdue'" |
| When drive is connected (removable destinations only, `#708`) | "Minimum interval:" SpinBox (hours, 1–720, default 24; invalid value disables `[Save]` and shows invalid border); hidden on non-removable destinations. On removable destinations, any non-`manual_only` schedule also shows "Unplugged drive:" checkbox and days SpinBox (1–365, calm reminder without overdue) |

- ComboBox instead of four radios (HIG ≤ 3).
- Network list from NetworkManager (known connections).

### 7.5 Retention (FR-05, M2-S06)

![retention light](assets/kestic-retention-light.png)

Layout, breadcrumb "Backups › Home folder › Retention", actions `[Preview]` `[Save]`:
- Preset: `[Standard ▾]`, below it "7 daily, 4 weekly, 12 monthly snapshots".
- Section **By count: "keep the last n …"** – SpinBoxes snapshots, hourly, daily `[7]`, weekly `[4]`, monthly `[12]`, yearly (+ `[ ]` all); with preset "Standard", read-only with those values.
- Section **By time period: "keep all … of the last duration"** – all `[ ]` `[Days ▾]`, daily `[ ]` `[Months ▾]`, etc.
- `InlineMessage` (Information): "'The last 7 daily' = the 7 most recent days with a snapshot, even with gaps. 'Daily of the last 7 days' = only within the last 7 days."

| Field | Flag | Input |
| --- | --- | --- |
| Snapshots (count) | `--keep-last n` | SpinBox, empty = unset |
| hourly / daily / weekly / monthly / yearly (count) | `--keep-hourly/-daily/-weekly/-monthly/-yearly n` | SpinBox + checkbox "all" = `unlimited` |
| all (time period) | `--keep-within <duration>` | number + unit (hours, days, months, years) → `48h`, `30d`, `6m`, `2y` |
| hourly / daily / … (time period) | `--keep-within-hourly/-daily/-weekly/-monthly/-yearly <duration>` | same as above |

| Preset | Rules |
| --- | --- |
| Standard (default) | `--keep-daily 7 --keep-weekly 4 --keep-monthly 12` |
| Minimal | `--keep-daily 7 --keep-weekly 4` |
| Long | `--keep-daily 7 --keep-weekly 4 --keep-monthly 12 --keep-yearly unlimited` |
| Custom Rules | free |

- Preset ≠ "Custom Rules" → fields read-only with the preset's values; editing a field switches to "Custom Rules".
- Validation: at least one rule, otherwise `InlineMessage` (Error) and `[Save]` disabled.
- **Preview** (`forget --dry-run`): table Snapshot · Result ("Keep" `emblem-ok-symbolic` / "Remove" `edit-delete`) · Reason ("daily", "monthly", "latest").
- **Confirmation on save** (P10): if the preview would remove snapshots, `PromptDialog` "n snapshots will be permanently removed on the next run" with list; if the preview cannot start or fails and Kestic does not know that the backup has no snapshots, `Kirigami.Dialog` "Could not check which snapshots will be removed" naming the reason with `[Try Again]`, `[Save Anyway]`, and `[Cancel]` (default focus, `AC-M19-873-1..5`); if the preview succeeds without removing snapshots (or fails when Kestic knows the backup has no snapshots), save without a dialog.

### 7.6 Snapshots (FR-06, FR-07, FR-10, FR-36, F5, F6, P18–P20)

![restore select light](assets/kestic-restore-select-light.png)
![restore light](assets/kestic-restore-light.png)
![restore overwrite dark](assets/kestic-restore-overwrite-dark.png)
![compare light](assets/kestic-compare-light.png)
![restore search light](assets/kestic-restore-search-light.png)
![restore states light](assets/kestic-restore-states-light.png)

**Choose snapshot** (two columns):
- When opening the tab via the navigation bar: with exactly 1 configured backup (or 0 backups with configured destinations), the overview is loaded and a single backup is directly preselected. With 2 or more configured backups, no backup is selected initially on tab switch and no `restic snapshots` calls are triggered; on the left, each backup shows its destination name instead of a snapshot count until fetched, and below it "Other Snapshots" offers "Scan Destinations for More Snapshots" ("Unassigned, orphaned, or backups from other computers") next to `[Refresh]` in the header. On the right in the wide view stands a quiet placeholder ("Select a backup" / "Choose a backup on the left to view its snapshots.") without a breadcrumb bar. Only clicking or pressing `Return` on a backup loads its snapshots and opens them on the right (a direct jump via `Backups › <Backup> › Show All Snapshots` still selects the requested backup immediately).
- Left "From Which Backup?": per backup name · snapshot count (or destination name before fetch) · `›` (Home folder 46, Photos 12, Projects 30); section "Other Snapshots": "Unassigned (FR-36) · 8 ›", "Orphaned (FR-49, P20) · 2 ›" (§8.14).
- Right title "Home folder", action `[Compare…]`: search field "Search file or folder" (P18; screen-reader description: "Search in snapshots of this backup") fixed in the page header, outside the scrolling content (Return starts search, Ctrl+F focuses it). As on every page, a control receiving focus (Tab, Shift+Tab, Ctrl+F, or programmatically) scrolls into the visible part of its page. Snapshots grouped by date (Today 12:00 · 312 MB new; Yesterday 12:00 · 45 MB new; This Week: Mon 11-09 12:00 …).

**Browse** (list with breadcrumb like Dolphin's details view, no tree view — HIG, U8), breadcrumb in header bar "Snapshots › Home folder › 2026-11-15 12:00", action `[Restore Selection…]`:
- Path bar "⌂ › home › user › Documents" + "Filter" field.
- Table: Checkbox · Name · Size · Modified (e.g. `[✓]` Taxes · – · 2026-11-03; `[ ]` Resume.odt · 48 KB · 2026-10-12). In the table header to the left of "Name" is a tri-state "Select all" checkbox (none / some / all selected), plus Ctrl+A: selects all entries of the shown folder, including not-yet-loaded ones, or matching ones when a filter is active; clicking when "all" clears the folder's selection (AC-M4-03-8). Size and Modified are sized to their longest text so Name has space in a narrow column.
- Selection bar "3 items selected (2 here, 1 in 'Pictures') · [Show Selection] · [Clear Selection]".
- Selection persists when changing folders; "Show Selection" lists them. `[Restore Selection…]` is disabled without selection (tooltip "Select files or folders first"). If every entry of the snapshot's top-level folder is selected and nothing outside, the action is labeled `[Restore All…]` and restores the entire snapshot like "Restore…" in the context menu (AC-M4-05-26); thus the context menu is not the only way to do so.

**Dialog "Restore 3 Items"** (`Kirigami.Dialog`, single level; preview inline, no further dialog):
- "Where to": `(•)` To a new folder `[~/Restored/Home folder 2026-11-15 12-00]` `[Choose…]` (if the chosen folder is non-empty: "To a folder") · `( )` To original location (`/home/user/…`) with "Existing files: `[Never overwrite ▾]`" (Never · If older · If changed · Always).
- Preview (runs automatically, mandatory for original location or non-empty folder): e.g. "117 new files · 3 existing files will not be overwritten" `[List ▾]`.
  If mount points of another filesystem lie below the paths the restore writes to, the preview names them as a warning, e.g. "Another filesystem is mounted below '~/NAS'. The restore will also write there." The warning does not block anything (AC-M6-59-1).
- Footer: `[Restore Now]` `[Cancel]`; in the header, the dialog's close button ✕ (Kirigami standard; Cancel, ✕, and Esc close). Tab order follows the screen, with the close button last after "Restore Now" (AC-M4-05-27).

Rules:
- Default new folder (F5); no dry-run there because nothing is overwritten (the preview only provides target suggestion and check). For "To original location" or a non-empty chosen folder, the preview (`--dry-run`) **always** runs (AC-M4-05-4); the daemon enforces it (AC-M4-05-14); the button is active only after the preview. Preview text matches the mode: "will not be overwritten" for "Never" (term per AC-M4-05-3), "will be overwritten" otherwise; when overwriting, the button is labeled "Overwrite and Restore" (negative style, Cancel is default, notice "cannot be undone").
- The overwrite mode applies only to this restore; the dialog always starts with "Never overwrite" (P19b).
- Different username (F6): suggestion mapped to the user's home folder (e.g. `/home/<new>/…`), notice "Original: `/home/<old>/…`". If the mapped folder does not exist, "To original location" is possible only after choosing a folder; Kestic does not create any folder unasked (P19a).
- Folder selection via system file dialog (portal; no Kestic dialog); local folders only. If it returns a network folder (`smb://`, `sftp://`), the previous folder remains and the dialog says "Network folders like smb:// cannot be chosen directly. Mount the folder first or choose a local folder." (AC-M4-05-28; directly to network: [nach-mvp.md](../milestones/nach-mvp.md)).
- If the preview rejects the folder (AC-M4-05-25), the error offers "To a new folder" instead of "Retry", which selects the new folder; the rejection would recur on a retry. For a selection that restic cannot match (non-UTF-8 names) or that is too large, it offers "Restore Folder" with the parent folder.
- **Execution:** Restore is a run (tray, progress view, history). The page shows an `InlineMessage` (Information, icon `document-revert`) with progress, speed (from the delta of `bytes_restored`, AC-M4-05-30), live error count ("1 error" / "n errors" / «n Fehler» once restic reports stderr `error` lines, AC-M9-155-3), and `[Cancel]`; cancelled → `InlineMessage` (Information, icon `process-stop`) "Restore cancelled", interrupted → Information with icon `state-offline` (AC-M4-05-29); finished → `InlineMessage` (Positive) "120 files restored to ~/Restored/Home folder 2026-11-15 12-00" `[Open Folder]` (a long path is middle-elided, at most 60 characters) (Dolphin via `Qt.openUrlExternally`); error → `InlineMessage` (Error) per §9.4. If the restore finishes while the window is in the background, additionally a system notification (long task, HIG exception).
- **Compare:** "Compare…" switches the snapshot list into a selection mode (checkboxes, exactly two; bar "2 of 2 selected" + `[Show Differences]` + `[Cancel]`); additionally in a snapshot's context menu "Compare with Previous". Result: table with column "Change" (icon + text: added / modified / removed, plus "type changed" and "content changed, metadata unchanged" for restic letters `T` and `?`) and path (restic reports no size per change); filter chips by kind with count.
- **Delete…** (#385, FR-16, FR-48, NFR-08): With configured backups, "Delete…" switches the snapshot list into a multi-select mode on one destination (mutually exclusive with "Compare…"; bar "n selected" + `[Delete…]` + `[Cancel]`; `Esc` exits); additionally in a snapshot's context menu "Delete Snapshot…" (both disabled on `read_only` or busy destination). The confirmation dialog loads the preview first (affected snapshots, estimated freed space, extra warning if all remaining snapshots of a backup would be removed), states snapshot count and irreversible removal, and puts default focus on "Cancel" (NFR-08).
- **Search** (`find`, P18): result list with path relative to the snapshot's source ("Documents/report.pdf") and snapshot date (flat, one row per file and snapshot), without its own search field: searching uses only the snapshot list's search field. The header shows in one row next to "Filter" the search text ("Search for 'report'"), and once matches arrive, their count ("14 matches for 'report' in 7 snapshots"), elided if space is tight; it has the same height as the header with the search field next to it. While the search is running, a loading placeholder with `[Cancel]` replaces the results; nothing is drawn over old results. `[Show]` opens the folder in the snapshot and highlights the match (known limit: only within the first 2,200 entries of the folder). `[Restore…]` next to it opens the restore dialog for that match; via keyboard, the match's context menu (Menu key, Shift+F10, right-click) offers "Show" and "Restore…". Below the list stands the hint "Finding a deleted file: search by part of its name or by its folder. The newest snapshot is at the top; its match is the most recently backed-up version." The search text is matched literally as a case-insensitive substring of the path ("tax" finds "Documents/Taxes" and entries inside it); `*`, `?`, `[`, `\`, and `!` are not wildcards, a leading `/` starts a path segment. Searching covers the backup's snapshots on the current destination. Known limit: text typed in NFC does not match a name in NFD (rule: [dbus-api.md](../dbus-api.md), `find`).
- **Large lists** (folder contents, search matches, differences, preview `[List ▾]`): load page by page while scrolling, never truncated. The "Filter" field filters by text in the path, the chips in Compare and Preview by kind. Filtering happens in the daemon; the count is always exact ("12 of 25,000"). If a list is too large to hold, instead of it appears "Too many entries to display (n). Choose a subfolder or search more narrowly."; the counts above remain complete (`dbus-api.md`, memory limit).
- **Mount as Folder…** (#552, #627): In `RestoreSnapshotsPage` (context menu and page action in `⋮` menu) as well as `RestoreBrowsePage`, "Mount as Folder…" is available (`MountDestination`); if the destination is already mounted, the label switches to "Open in Folder" (visible in `RestoreBrowsePage` next to "Restore Selection…" and "Show Command") and opens the snapshot folder directly in Dolphin. An active mount appears as a banner (`ActiveMountBanner`) with `[Open Folder]` (`snapshots/` overview in Dolphin via `Qt.openUrlExternally`), `[Show Command]`, and `[Unmount]`, as well as in the System Tray; if FUSE is missing, an error message explains the missing system component (`fuse3`).

### 7.7 Destinations (FR-01, FR-11, FR-15, FR-19, FR-35, FR-45, FR-49)

![destinations light](assets/kestic-destinations-light.png)

List layout: `InlineViewHeader` "3 Destinations" `[+ Add Destination…]`; per destination icon by type (drive `drive-removable-media`, folder `folder`, SFTP/REST `network-server`, cloud `folder-cloud`), name, state as second line (§6.4): NAS "Reachable · 1 backup", USB-Disk "Drive not plugged in", S3 "Saved password does not match · no kit".

Detail layout, title "NAS", actions `[Test Connection]` `[Safely Remove]` (only on connected removable destinations, `destSafelyRemoveAction`, `#708`) `⋮`:
- Status line "Reachable · REST Server · rest:https://…" (or calm `"Drive not plugged in"` with `drive-removable-media` and `text` color for disconnected removable destinations without UUID mismatch).
- When `pendingForgetCount > 0`, an amber warning `InlineMessage` (`destPendingForgetBanner`) offers `[Apply Retention Now…]` (opening `RunMaintenanceDialog`, `AC-M15-747-1`) and `[Show Command]`.
- Row "Repository ‹ID› · Format version 2": the ID appears even when the destination is unreachable; the format version only when reachable (AC-M6-51-1).
- **Backups on this destination:** "Home folder · Backed up ›".
- **Maintenance:** "Edit maintenance schedule" ("Clean up · Sundays 12:00 · last today 12:30 ›", "Verify · first Sunday of month · last 11-01 ›", in expert mode "Clean up (prune)" and "Verify (check)", §8.1), permanent `[Run Maintenance Now…]` button (`runDestinationMaintenanceButton`, disabled when read-only, busy, unlocking, or daemon unusable; `AC-M15-747-1`), and "Clean up foreign snapshots" (`ForeignCleanupDialog`, `AC-M8-547-6`).
- **Security:** "Recovery Kit · created on 2026-11-01 ›" (§8.2), "Update Saved Password…" ("The password was changed on another computer.", §8.4), "Change Repository Password…" ("Set a new password. Other computers will need it too.", `FR-41a`, `#386`, with visible disabled reason when read-only, using `password_via_env`, password rejected, blocked, unlocking, or removing a pending daily key), and a pending old-daily-key warning banner when `daily_key_pending_removal` is set.
- **More:** "Take over backups from this destination ›" (§8.3).

Rules:
- `⋮`: "Edit Connection…" (§8.9), "Show Command" (FR-34), "Copy Shell Environment" (comment line "Paste into a new terminal session of its own.", then `unset` and `export` lines for restic in a dedicated shell, confirmation as toast "Shell environment copied to clipboard", FR-34, M6-S60), "Remove Destination…" (§12.3; disabled with tooltip as long as backups point to it, §8.8).
- `[Run Maintenance Now…]` and `[Apply Retention Now…]` open `RunMaintenanceDialog` (`Kirigami.Dialog`, `AC-M15-747-1`): automatically runs `PreviewDestinationMaintenance` (`prune --dry-run --no-lock`) showing data blocks to remove/keep and space to free, consequence notice ("cannot be undone"), pending retention count and current schedule summary, `[Show Command]`, `[Run Maintenance]` (disabled until preview settles cleanly), and `[Cancel]` (default focus, NFR-08).
- In expert mode, "Maintenance" shows the restic terms in parentheses (`prune`, `check`) and expert options (FR-47, P2).

### 7.8 History (FR-18, FR-34, F4)

![history light](assets/kestic-history-light.png)

List layout: Filter `[All Backups ▾]` + checkable `Kirigami.Chip`s "Problems", "Maintenance"; search field; runs grouped by day, row = status icon · time · backup or "Maintenance ‹Destination›" · second line duration or short status (Today: 12:30 Maintenance NAS · 18 minutes; 12:00 Home folder · 3 minutes. Yesterday: 12:00 Home folder · Backed up – except 2 files that Kestic could not read. Friday, 11-13: 20:05 Projects · password rejected).

Detail layout, title "Run from 2026-11-14, 12:00", actions `⋮`:
- Status line "Backed up – except 2 files that Kestic could not read. · 4 minutes 12 seconds"; below it "Home folder · 45 MB added". No second summary.
- Fixed tabs (`QQC2.TabBar`, not closable or movable by the user, HIG "immutable tabs"):
  - **Result:** "1,248 new · 312 changed · …"; "Unreadable files" with `[Add to Exclude Rules…]` per file (`~/.local/share/…/lock`, `~/VM/disk.qcow2`).
  - **Log** (§8.13).
  - **Commands** (FR-34, for everyone): invocation, e.g. `nice -n 10 ionice -c 3 /usr/bin/restic backup …`, "2026-11-14, 12:00 · Exited with code 3 · 4 minutes 12 seconds" (start time · exit code · duration, AC-M6-50-1), `[Copy]`.

Run kinds ([glossary.md](../glossary.md)), same page with fixed tabs Result · Log · Commands:

| Run kind | List row / Title | Status line | "Result" tab |
| --- | --- | --- | --- |
| Backup | "12:00 Home folder" / "Run from 2026-11-14, 12:00" | backup state (§6.2) + duration; below it backup · added data amount | new · changed · unchanged; unreadable files with `[Add to Exclude Rules…]` |
| Maintenance | "12:30 Maintenance NAS" / "Maintenance from 2026-11-15, 12:30" | "Cleaned up and verified" or "Cleaned up" / "Verified" (depending on executed steps), otherwise "Completed" (pending `forget` only or older run without saved result) · 18 minutes, or error (§6.4); below it the destination (title states only the date) | removed snapshots per backup ("Home folder: 2 snapshots removed"), freed space ("Clean up: 1.3 MB freed", only if restic reports it; plus Blobs/Size summary table `runCleanUpTable` when restic 0.20+ `prune --json` stats are present), verification result ("Verify: no errors found") |
| Restore | "14:10 Restore Home folder" or without backup reference (unassigned or orphaned snapshot) "14:10 Restore from NAS" / "Restore from 2026-11-15, 14:10" | "120 files restored · 2 minutes" or error | restore folder `[Open Folder]`, counts new / overwritten / not overwritten |
| Metadata | "Backup description saved" / "Description from …" | "Saved" or "pending" (FR-49) | affected backup and destination |

Rules:
- **Recovery actions (`AC-M15-735-1`, `#735`):** Error/warning banners on `RunDetailPage` (and `--show-run <id> --fix` from notifications) resolve the destination via `selected_run_destination_id` / `selected_run_destination_name` so `Update Saved Password…` (`UpdatePasswordDialog`) and `Release Lock…` (`DestinationDetailPage`, hidden on `read_only` destinations) work not only for Backup runs, but also for Maintenance runs (`Error` or `Warning` forget-only failure on `Locked`/`WrongPassword`) and unassigned Restore runs (`backup_id: None`). When no recovery action is available (e.g. if the destination was removed or `unlock_repository` is unavailable on a `read_only` destination), `RunDetailPage` stays on the Result tab and focuses the run status line (`AC-M6-25-5`).
- **"Add to Exclude Rules…"** (F4) → `PromptDialog`: shows the resulting rule (folder → folder rule; file → expert rule with absolute path, also visible without expert mode as "additional rule"), consequence "Will no longer be backed up starting with the next backup. Existing snapshots remain unchanged." `[Add and Save]` `[Cancel]` (saves immediately = `UpdateBackup`).
